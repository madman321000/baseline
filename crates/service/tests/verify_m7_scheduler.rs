//! Verifier (M7): the periodic Strava/WHOOP sync must still run when Health Auto Export pushes more
//! often than `sync_minutes`. `scheduler::run` re-creates its sleep on every command, so each
//! `Ingested` restarts the 30-minute timer and the periodic sync never fires.
#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use baseline_service::scheduler::{self, Changed, Command};
use baseline_service::secrets::MemorySecrets;
use baseline_service::{Endpoints, Runtime};
use baseline_store::Store;

async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn verify_m7_periodic_sync_survives_frequent_hae_ingests() {
    let rt = Arc::new(
        Runtime::new(
            Store::open_in_memory().await.unwrap(),
            Arc::new(MemorySecrets::default()),
            Endpoints::default(),
        )
        .await
        .unwrap(),
    );
    assert_eq!(rt.settings().sync_minutes, 30);
    // Everything below touches no database (no provider is set up), so a paused clock is safe.
    tokio::time::pause();
    let runs = Arc::new(AtomicUsize::new(0));
    let r = runs.clone();
    let notify: Arc<dyn Fn(Changed) + Send + Sync> = Arc::new(move |c| {
        if c == Changed::Status {
            r.fetch_add(1, Ordering::SeqCst);
        }
    });
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let h = tokio::spawn(scheduler::run(rt, rx, notify));
    settle().await;
    // Initial sync: two Status notifications per provider.
    let initial = runs.load(Ordering::SeqCst);
    assert_eq!(initial, 4);
    // HAE pushes every 10 minutes for 2 hours.
    for _ in 0..12 {
        tokio::time::advance(Duration::from_secs(600)).await;
        settle().await;
        tx.send(Command::Ingested(None)).await.unwrap();
        settle().await;
    }
    let after = runs.load(Ordering::SeqCst);
    assert!(
        after >= initial + 3 * 4,
        "expected ≥3 periodic syncs in 2 h at a 30 min interval; Status notifications {initial} → {after}"
    );
    drop(tx);
    h.await.unwrap();
}
