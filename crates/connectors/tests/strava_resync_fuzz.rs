//! Strava re-sync adversarial and randomised tests: future cursors, interrupted rescans, clock skew,
//! shrinking and extending the backfill, streams during a paused backward walk.

#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use baseline_connectors::oauth::{Auth, MemoryTokenStore, OAuthConfig, TokenSet, TokenStore};
use baseline_connectors::strava::sync::{BACKFILLED_CURSOR, CURSOR, RESCAN_CURSOR};
use baseline_connectors::strava::{self, StravaClient, SyncOptions};
use baseline_core::model::Source;
use baseline_store::Store;
use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn t(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn hdr(r: ResponseTemplate) -> ResponseTemplate {
    r.insert_header("X-RateLimit-Limit", "200,2000")
        .insert_header("X-RateLimit-Usage", "10,10")
        .insert_header("X-ReadRateLimit-Limit", "100,1000")
        .insert_header("X-ReadRateLimit-Usage", "10,10")
}

fn act(id: i64, start: DateTime<Utc>, hr: bool) -> Value {
    json!({"id": id, "sport_type": "Run", "type": "Run", "start_date": start.to_rfc3339(),
           "distance": 5000.0, "moving_time": 1500, "elapsed_time": 1600, "has_heartrate": hr,
           "average_heartrate": 150.0})
}

/// Strava-like list with a request budget: once `budget` reaches 0 it answers 429.
struct List {
    items: Arc<Mutex<Vec<Value>>>,
    budget: Arc<AtomicUsize>,
    calls: Arc<AtomicUsize>,
}

impl Respond for List {
    // `fetch_update` is deprecated for `try_update`, which needs Rust 1.95; MSRV is 1.92.
    #[allow(deprecated)]
    fn respond(&self, req: &Request) -> ResponseTemplate {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self
            .budget
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |b| b.checked_sub(1))
            .is_err()
        {
            return ResponseTemplate::new(429)
                .insert_header("X-ReadRateLimit-Limit", "100,1000")
                .insert_header("X-ReadRateLimit-Usage", "100,100");
        }
        let q: std::collections::HashMap<String, String> =
            req.url.query_pairs().into_owned().collect();
        let num = |k: &str, d: i64| q.get(k).and_then(|v| v.parse().ok()).unwrap_or(d);
        let (after, before) = (num("after", i64::MIN), num("before", i64::MAX));
        let (page, per) = (num("page", 1) as usize, num("per_page", 30) as usize);
        let items = self.items.lock().unwrap();
        let mut hits: Vec<Value> = items
            .iter()
            .filter(|v| {
                let s = v["start_date"]
                    .as_str()
                    .unwrap()
                    .parse::<DateTime<Utc>>()
                    .unwrap()
                    .timestamp();
                s > after && s < before
            })
            .cloned()
            .collect();
        hits.sort_by_key(|v| std::cmp::Reverse(v["start_date"].as_str().unwrap().to_string()));
        let page_items: Vec<Value> = hits.into_iter().skip((page - 1) * per).take(per).collect();
        hdr(ResponseTemplate::new(200).set_body_json(page_items))
    }
}

struct Counter(Arc<AtomicUsize>, ResponseTemplate, Arc<AtomicUsize>);
impl Respond for Counter {
    // counts calls; returns 429 while self.2 > 0 (decrementing), else self.1
    // `fetch_update` is deprecated for `try_update`, which needs Rust 1.95; MSRV is 1.92.
    #[allow(deprecated)]
    fn respond(&self, _: &Request) -> ResponseTemplate {
        self.0.fetch_add(1, Ordering::SeqCst);
        if self
            .2
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |b| b.checked_sub(1))
            .is_ok()
        {
            return ResponseTemplate::new(429);
        }
        self.1.clone()
    }
}

struct Env {
    server: MockServer,
    client: StravaClient,
    store: Store,
    items: Arc<Mutex<Vec<Value>>>,
    budget: Arc<AtomicUsize>,
    tokens: Arc<MemoryTokenStore>,
}

async fn env(items: Vec<Value>) -> Env {
    let server = MockServer::start().await;
    let items = Arc::new(Mutex::new(items));
    let budget = Arc::new(AtomicUsize::new(usize::MAX));
    let calls = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path("/api/v3/athlete/activities"))
        .respond_with(List {
            items: items.clone(),
            budget: budget.clone(),
            calls: calls.clone(),
        })
        .mount(&server)
        .await;
    let tokens = Arc::new(MemoryTokenStore::default());
    tokens
        .save(
            "strava",
            &TokenSet {
                access_token: "A1".into(),
                refresh_token: Some("R1".into()),
                expires_at: Utc::now() + Duration::hours(5),
                scope: None,
            },
        )
        .unwrap();
    let client = new_client(&server, tokens.clone());
    Env {
        server,
        client,
        store: Store::open_in_memory().await.unwrap(),
        items,
        budget,

        tokens,
    }
}

fn new_client(server: &MockServer, tokens: Arc<MemoryTokenStore>) -> StravaClient {
    let cfg = OAuthConfig {
        token_url: format!("{}/oauth/token", server.uri()),
        ..strava::oauth_config("1", "s", "http://x")
    };
    StravaClient::new(
        reqwest::Client::new(),
        Arc::new(Auth::new(reqwest::Client::new(), cfg, tokens)),
        format!("{}/api/v3", server.uri()),
    )
}

async fn count(store: &Store) -> usize {
    store
        .raw_activities_between(t("2000-01-01T00:00:00Z"), t("2100-01-01T00:00:00Z"))
        .await
        .unwrap()
        .len()
}

async fn cur(store: &Store, name: &str) -> Option<String> {
    store.get_cursor(Source::Strava, name).await.unwrap()
}

fn daily(from: &str, n: i64, id0: i64) -> Vec<Value> {
    (0..n)
        .map(|i| act(id0 + i, t(from) + Duration::hours(24 * i + 7), false))
        .collect()
}

async fn all_ids(store: &Store) -> Vec<String> {
    store
        .raw_activities_between(t("2000-01-01T00:00:00Z"), t("2100-01-01T00:00:00Z"))
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.raw.source_id)
        .collect()
}

async fn zones_404(s: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/api/v3/athlete/zones"))
        .respond_with(hdr(ResponseTemplate::new(404)))
        .mount(s)
        .await;
}

fn opts(bf: DateTime<Utc>, now: DateTime<Utc>, ms: usize) -> SyncOptions {
    SyncOptions {
        backfill_from: bf,
        now,
        max_streams: ms,
        zones: None,
    }
}

// R1. Cursor in the future (fast clock), then the Mac is off for 10 days: the 7-day overlap from the
// clamped cursor misses an activity; the daily rescan must find it.
#[tokio::test]
async fn future_cursor_with_gap_found_by_rescan() {
    let e = env(vec![]).await;
    zones_404(&e.server).await;
    let bf = t("2026-10-01T00:00:00Z");
    strava::sync(&e.client, &e.store, &opts(bf, t("2026-11-01T00:00:00Z"), 0))
        .await
        .unwrap();
    e.store
        .set_cursor(Source::Strava, CURSOR, "2026-12-31T00:00:00Z")
        .await
        .unwrap();
    e.items
        .lock()
        .unwrap()
        .push(act(1, t("2026-11-03T08:00:00Z"), false));
    strava::sync(&e.client, &e.store, &opts(bf, t("2026-11-12T00:00:00Z"), 0))
        .await
        .unwrap();
    assert_eq!(all_ids(&e.store).await, vec!["1"]);
    assert_eq!(
        cur(&e.store, CURSOR).await.as_deref(),
        Some("2026-12-31T00:00:00Z")
    );
}

// R2. Future cursor + 10-day gap + the rescan rate-limited on that run and every run until the clock
// passes ... : the activity is found once a rescan completes.
#[tokio::test]
async fn future_cursor_gap_rescan_interrupted() {
    let e = env(vec![]).await;
    zones_404(&e.server).await;
    let bf = t("2026-10-01T00:00:00Z");
    strava::sync(&e.client, &e.store, &opts(bf, t("2026-11-01T00:00:00Z"), 0))
        .await
        .unwrap();
    e.store
        .set_cursor(Source::Strava, CURSOR, "2026-12-31T00:00:00Z")
        .await
        .unwrap();
    e.items
        .lock()
        .unwrap()
        .push(act(1, t("2026-11-03T08:00:00Z"), false));
    for h in 0..3 {
        e.budget.store(2, Ordering::SeqCst); // forward pass only
        let c = new_client(&e.server, e.tokens.clone());
        let r = strava::sync(
            &c,
            &e.store,
            &opts(bf, t("2026-11-12T00:00:00Z") + Duration::hours(h), 0),
        )
        .await
        .unwrap();
        assert!(r.paused_until.is_some());
    }
    assert!(
        cur(&e.store, RESCAN_CURSOR).await.unwrap().as_str() < "2026-11-12",
        "rescan marked done while interrupted"
    );
    e.budget.store(usize::MAX, Ordering::SeqCst);
    let c = new_client(&e.server, e.tokens.clone());
    strava::sync(&c, &e.store, &opts(bf, t("2026-11-12T04:00:00Z"), 0))
        .await
        .unwrap();
    assert_eq!(all_ids(&e.store).await, vec!["1"]);
}

// R3. First sync interrupted, backfill shrunk past the cursor, then extended earlier than the original.
#[tokio::test]
async fn interrupted_first_sync_shrink_then_extend() {
    let e = env(daily("2025-10-01T00:00:00Z", 420, 1)).await; // to ~2026-11-24
    zones_404(&e.server).await;
    e.budget.store(4, Ordering::SeqCst); // first two windows of the first sync
    strava::sync(
        &e.client,
        &e.store,
        &opts(t("2026-01-01T00:00:00Z"), t("2026-11-25T00:00:00Z"), 0),
    )
    .await
    .unwrap();
    println!(
        "after interrupted first sync: through={:?} bf={:?}",
        cur(&e.store, CURSOR).await,
        cur(&e.store, BACKFILLED_CURSOR).await
    );
    e.budget.store(usize::MAX, Ordering::SeqCst);
    let c = new_client(&e.server, e.tokens.clone());
    // shrink to after the cursor
    strava::sync(
        &c,
        &e.store,
        &opts(t("2026-06-01T00:00:00Z"), t("2026-11-25T01:00:00Z"), 0),
    )
    .await
    .unwrap();
    // extend before the original start
    strava::sync(
        &c,
        &e.store,
        &opts(t("2025-10-01T00:00:00Z"), t("2026-11-25T02:00:00Z"), 0),
    )
    .await
    .unwrap();
    let want = e
        .items
        .lock()
        .unwrap()
        .iter()
        .filter(|v| v["start_date"].as_str().unwrap() < "2026-11-25T02")
        .count();
    println!(
        "bf={:?} stored={} want={want}",
        cur(&e.store, BACKFILLED_CURSOR).await,
        count(&e.store).await
    );
    assert_eq!(count(&e.store).await, want);
}

// R4. Clock goes backwards: rescanned_at / zones fetched_at / streams_error in the future.
#[tokio::test]
async fn clock_backwards_timestamps() {
    let e = env(vec![act(5, t("2026-11-20T08:00:00Z"), true)]).await;
    let zcalls = Arc::new(AtomicUsize::new(0));
    let zones = json!({"heart_rate": {"custom_zones": false, "zones": [
        {"min": 0, "max": 123}, {"min": 123, "max": 153}, {"min": 153, "max": 169},
        {"min": 169, "max": 184}, {"min": 184, "max": -1}]}});
    Mock::given(method("GET"))
        .and(path("/api/v3/athlete/zones"))
        .respond_with(Counter(
            zcalls.clone(),
            hdr(ResponseTemplate::new(200).set_body_json(zones)),
            Arc::new(AtomicUsize::new(0)),
        ))
        .mount(&e.server)
        .await;
    let scalls = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/v3/activities/\d+/streams$"))
        .respond_with(Counter(
            scalls.clone(),
            hdr(ResponseTemplate::new(500)),
            Arc::new(AtomicUsize::new(0)),
        ))
        .mount(&e.server)
        .await;
    let bf = t("2026-11-01T00:00:00Z");
    // Fast clock run (Dec 20), then the real clock (Nov 25).
    strava::sync(&e.client, &e.store, &opts(bf, t("2026-12-20T00:00:00Z"), 5))
        .await
        .unwrap();
    let r = strava::sync(&e.client, &e.store, &opts(bf, t("2026-11-25T00:00:00Z"), 5))
        .await
        .unwrap();
    println!(
        "after backwards clock: zone calls={} stream calls={} report={r:?} rescanned={:?}",
        zcalls.load(Ordering::SeqCst),
        scalls.load(Ordering::SeqCst),
        cur(&e.store, RESCAN_CURSOR).await
    );
    assert_eq!(
        scalls.load(Ordering::SeqCst),
        2,
        "future streams_error mark should not block a retry"
    );
}

// R5. A paused backward walk does not delay stream fetching of brand-new activities.
#[tokio::test]
async fn backward_walk_pause_delays_streams() {
    let e = env(daily("2023-01-01T00:00:00Z", 1420, 1)).await;
    zones_404(&e.server).await;
    let scalls = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/v3/activities/\d+/streams$"))
        .respond_with(Counter(
            scalls.clone(),
            hdr(ResponseTemplate::new(404)),
            Arc::new(AtomicUsize::new(0)),
        ))
        .mount(&e.server)
        .await;
    let all = e.items.lock().unwrap().clone();
    e.items
        .lock()
        .unwrap()
        .retain(|v| v["start_date"].as_str().unwrap() >= "2026-10-01");
    strava::sync(
        &e.client,
        &e.store,
        &opts(t("2026-10-01T00:00:00Z"), t("2026-11-20T00:00:00Z"), 1000),
    )
    .await
    .unwrap();
    *e.items.lock().unwrap() = all;
    let before = scalls.load(Ordering::SeqCst);
    e.budget.store(6, Ordering::SeqCst);
    let c = new_client(&e.server, e.tokens.clone());
    let r = strava::sync(
        &c,
        &e.store,
        &opts(t("2023-01-01T00:00:00Z"), t("2026-11-23T00:00:00Z"), 1000),
    )
    .await
    .unwrap();
    let new = e
        .store
        .raw_activities_between(t("2026-11-20T00:00:00Z"), t("2026-11-23T00:00:00Z"))
        .await
        .unwrap();
    println!(
        "paused={} new activities listed={} stream calls this run={}",
        r.paused_until.is_some(),
        new.len(),
        scalls.load(Ordering::SeqCst) - before
    );
    assert!(r.paused_until.is_some());
    assert!(
        scalls.load(Ordering::SeqCst) > before,
        "streams fetched before the walk paused"
    );
}

// R6. Randomised: interrupted runs, skewed clocks (incl. backwards), backfill changes, late uploads
// within 30 days. Invariants: activities_through never decreases; after two clean runs (a day apart)
// every activity in [final backfill, now) is stored.
#[tokio::test]
async fn fuzz_pass_order() {
    for seed in 1..=40u64 {
        let mut s = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let mut rnd = move |n: u64| {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (s >> 33) % n
        };
        let base = t("2025-01-01T00:00:00Z");
        let mut items: Vec<Value> = (0..700)
            .map(|i| {
                act(
                    i as i64 + 1,
                    base + Duration::hours(rnd(24 * 690) as i64),
                    false,
                )
            })
            .collect();
        // hold back 40 "late uploads" that appear later
        let late: Vec<Value> = items.split_off(660);
        let e = env(items).await;
        zones_404(&e.server).await;
        let mut real = t("2026-06-01T00:00:00Z");
        let mut bf = base + Duration::days(rnd(400) as i64);
        let mut last_cursor: Option<String> = None;
        let mut late_iter = late.into_iter();
        for step in 0..25 {
            real += Duration::hours(rnd(72) as i64 + 1);
            let skew = Duration::hours(rnd(120) as i64 - 48); // -2d..+3d
            let now = real + skew;
            if rnd(5) == 0 {
                bf = base + Duration::days(rnd(500) as i64);
            }
            // a late upload: start within 30 days before real now (only if it's after base)
            if rnd(2) == 0 {
                if let Some(mut v) = late_iter.next() {
                    let st = real - Duration::hours(rnd(24 * 30) as i64 + 1);
                    v["start_date"] = json!(st.to_rfc3339());
                    e.items.lock().unwrap().push(v);
                }
            }
            e.budget.store(
                if rnd(3) == 0 {
                    usize::MAX
                } else {
                    rnd(8) as usize
                },
                Ordering::SeqCst,
            );
            let c = new_client(&e.server, e.tokens.clone());
            strava::sync(&c, &e.store, &opts(bf, now, 0)).await.unwrap();
            let cnow = cur(&e.store, CURSOR).await;
            if let (Some(a), Some(b)) = (&last_cursor, &cnow) {
                assert!(b >= a, "seed {seed} step {step}: cursor lowered {a} -> {b}");
            }
            if cnow.is_some() {
                last_cursor = cnow;
            }
        }
        e.budget.store(usize::MAX, Ordering::SeqCst);
        let c = new_client(&e.server, e.tokens.clone());
        real += Duration::hours(1);
        strava::sync(&c, &e.store, &opts(bf, real, 0))
            .await
            .unwrap();
        real += Duration::days(1) + Duration::hours(1);
        strava::sync(&c, &e.store, &opts(bf, real, 0))
            .await
            .unwrap();
        let stored: std::collections::HashSet<String> =
            all_ids(&e.store).await.into_iter().collect();
        let missing: Vec<String> = e
            .items
            .lock()
            .unwrap()
            .iter()
            .filter(|v| {
                let st: DateTime<Utc> = v["start_date"].as_str().unwrap().parse().unwrap();
                st >= bf && st < real && !stored.contains(&v["id"].to_string())
            })
            .map(|v| format!("{}@{}", v["id"], v["start_date"].as_str().unwrap()))
            .collect();
        assert!(
            missing.is_empty(),
            "seed {seed}: bf={bf} missing {} e.g. {:?}",
            missing.len(),
            &missing[..missing.len().min(5)]
        );
    }
}
