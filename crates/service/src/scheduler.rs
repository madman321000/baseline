//! Background loop: syncs Strava and WHOOP every `sync_minutes`, on demand ("Sync now"), when the
//! window gains focus (if the last attempt is stale), and wakes again when a rate-limit pause ends.
//! HAE ingests re-merge the window they touched.

use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use tokio::sync::mpsc;

use crate::runtime::{Provider, Runtime};

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    SyncNow,
    /// Sync providers whose last attempt is older than [`STALE_AFTER_MIN`].
    SyncIfStale,
    /// HAE wrote data in this UTC window.
    Ingested(Option<(DateTime<Utc>, DateTime<Utc>)>),
}

pub const STALE_AFTER_MIN: i64 = 5;

/// What the UI should refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    /// Sync status changed (syncing flag, errors).
    Status,
    /// Stored data changed.
    Data,
}

async fn scan_repcount(rt: &Runtime, now: DateTime<Utc>, notify: &(dyn Fn(Changed) + Send + Sync)) {
    match rt.scan_repcount_folder(now).await {
        Ok(Some(_)) => notify(Changed::Data),
        Ok(None) => {}
        Err(e) => {
            tracing::warn!("RepCount folder scan failed: {e}");
            notify(Changed::Status);
        }
    }
}

async fn sync_providers(rt: &Runtime, only_stale: bool, notify: &(dyn Fn(Changed) + Send + Sync)) {
    let now = Utc::now();
    scan_repcount(rt, now, notify).await;
    for p in Provider::ALL {
        if only_stale
            && rt
                .status(p)
                .last_attempt
                .is_some_and(|t| now - t < Duration::minutes(STALE_AFTER_MIN))
        {
            continue;
        }
        notify(Changed::Status);
        match rt.sync(p, now).await {
            Ok(Some(o)) if o.records > 0 || o.merge.is_some() => notify(Changed::Data),
            _ => {}
        }
        notify(Changed::Status);
    }
}

/// Time to the next run: the regular interval, or earlier when a rate-limit pause ends.
fn next_wait(rt: &Runtime, now: DateTime<Utc>) -> std::time::Duration {
    let every = Duration::minutes(i64::from(rt.settings().sync_minutes.max(5)));
    let mut wait = every;
    for p in Provider::ALL {
        if let Some(t) = rt.status(p).paused_until {
            let d = (t - now) + Duration::seconds(5);
            if d > Duration::zero() && d < wait {
                wait = d;
            }
        }
    }
    wait.to_std().unwrap_or(std::time::Duration::from_secs(60))
}

/// Runs until `rx` closes. Does an initial sync right away.
pub async fn run(
    rt: Arc<Runtime>,
    mut rx: mpsc::Receiver<Command>,
    notify: Arc<dyn Fn(Changed) + Send + Sync>,
) {
    sync_providers(&rt, false, notify.as_ref()).await;
    // One deadline that only a sync moves: HAE ingests (often more frequent than the interval) must
    // not keep pushing the periodic sync back.
    let due_after = |rt: &Runtime| tokio::time::Instant::now() + next_wait(rt, Utc::now());
    let mut due = due_after(&rt);
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(due) => {
                sync_providers(&rt, false, notify.as_ref()).await;
                due = due_after(&rt);
            }
            cmd = rx.recv() => match cmd {
                None => break,
                Some(Command::SyncNow) => {
                    sync_providers(&rt, false, notify.as_ref()).await;
                    due = due_after(&rt);
                }
                Some(Command::SyncIfStale) => {
                    sync_providers(&rt, true, notify.as_ref()).await;
                    due = due_after(&rt);
                }
                Some(Command::Ingested(w)) => {
                    if let Some((a, b)) = w {
                        if let Err(e) = rt.recompute(a, b, Utc::now()).await {
                            tracing::warn!("re-merge after HAE ingest failed: {e}");
                        }
                    }
                    notify(Changed::Data);
                }
            },
        }
    }
}
