//! Regression tests for Strava re-sync: cursor monotonicity, rescans, backward walks, zones and
//! stream-error backoff, request costs.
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
    calls: Arc<AtomicUsize>,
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
        calls,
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

fn o(from: &str, now: &str, max_streams: usize) -> SyncOptions {
    SyncOptions {
        backfill_from: t(from),
        now: t(now),
        max_streams,
        zones: None,
    }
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

// A. A rescan interrupted by a rate limit never moves activities_through backwards.
#[tokio::test]
async fn rescan_interrupted_moves_cursor_backwards() {
    let e = env(daily("2026-06-01T00:00:00Z", 180, 1)).await;
    strava::sync(
        &e.client,
        &e.store,
        &o("2026-06-01T00:00:00Z", "2026-11-25T00:00:00Z", 0),
    )
    .await
    .unwrap();
    println!(
        "after full sync: through={:?} rescanned={:?}",
        cur(&e.store, CURSOR).await,
        cur(&e.store, RESCAN_CURSOR).await
    );
    let mut log = vec![];
    for d in 0..4 {
        e.budget.store(2, Ordering::SeqCst); // one window (page + empty page) per run
        let c = new_client(&e.server, e.tokens.clone());
        let now = t("2026-11-26T12:00:00Z") + Duration::hours(d);
        let r = strava::sync(
            &c,
            &e.store,
            &SyncOptions {
                backfill_from: t("2026-06-01T00:00:00Z"),
                now,
                max_streams: 0,
                zones: None,
            },
        )
        .await
        .unwrap();
        log.push(format!(
            "run{d}: paused={:?} through={:?}",
            r.paused_until.is_some(),
            cur(&e.store, CURSOR).await
        ));
    }
    for l in &log {
        println!("{l}");
    }
    let last = cur(&e.store, CURSOR).await.unwrap();
    assert!(
        last.as_str() >= "2026-11-25T00:00:00Z",
        "cursor regressed to {last}"
    );
}

// B. A rate-limit pause during the backward walk keeps progress and does not starve forward sync.
#[tokio::test]
async fn backward_walk_pause_starves_forward() {
    let e = env(daily("2024-01-01T00:00:00Z", 1060, 1)).await; // daily from 2024-01-01 to ~2026-11-25
    e.items
        .lock()
        .unwrap()
        .retain(|v| v["start_date"].as_str().unwrap() >= "2026-10-01");
    strava::sync(
        &e.client,
        &e.store,
        &o("2026-10-01T00:00:00Z", "2026-11-20T00:00:00Z", 0),
    )
    .await
    .unwrap();
    // put old history back (as if it existed all along) and a new activity after the cursor
    *e.items.lock().unwrap() = daily("2024-01-01T00:00:00Z", 1060, 1);
    let before_calls = e.calls.load(Ordering::SeqCst);
    e.budget.store(6, Ordering::SeqCst);
    let c = new_client(&e.server, e.tokens.clone());
    let r = strava::sync(
        &c,
        &e.store,
        &o("2024-01-01T00:00:00Z", "2026-11-23T00:00:00Z", 0),
    )
    .await
    .unwrap();
    println!(
        "paused={:?} backfilled_from={:?} through={:?} stored={}",
        r.paused_until.is_some(),
        cur(&e.store, BACKFILLED_CURSOR).await,
        cur(&e.store, CURSOR).await,
        count(&e.store).await
    );
    let has_new = e
        .store
        .raw_activities_between(t("2026-11-20T00:00:00Z"), t("2026-11-23T00:00:00Z"))
        .await
        .unwrap()
        .len();
    println!("activities 11-20..11-23 stored while walk paused: {has_new}");
    // resume to completion
    e.budget.store(usize::MAX, Ordering::SeqCst);
    let c = new_client(&e.server, e.tokens.clone());
    strava::sync(
        &c,
        &e.store,
        &o("2024-01-01T00:00:00Z", "2026-11-23T00:00:00Z", 0),
    )
    .await
    .unwrap();
    let total_calls = e.calls.load(Ordering::SeqCst) - before_calls;
    let expect = e
        .items
        .lock()
        .unwrap()
        .iter()
        .filter(|v| v["start_date"].as_str().unwrap() < "2026-11-23")
        .count();
    println!(
        "after resume stored={} expected={} list calls for extension={}",
        count(&e.store).await,
        expect,
        total_calls
    );
    assert_eq!(count(&e.store).await, expect);
    assert!(
        has_new > 0,
        "forward sync starved while the backward walk is paused"
    );
}

// C. A rate-limited zones request is retried on the next run (zone time not delayed a day).
#[tokio::test]
async fn zones_429_not_retried_for_a_day() {
    let e = env(vec![
        act(77, t("2026-11-20T08:00:00Z"), true),
        act(78, t("2026-11-21T08:00:00Z"), true),
    ])
    .await;
    let zcalls = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(AtomicUsize::new(1));
    let zones = json!({"heart_rate": {"custom_zones": false, "zones": [
        {"min": 0, "max": 123}, {"min": 123, "max": 153}, {"min": 153, "max": 169},
        {"min": 169, "max": 184}, {"min": 184, "max": -1}]}});
    Mock::given(method("GET"))
        .and(path("/api/v3/athlete/zones"))
        .respond_with(Counter(
            zcalls.clone(),
            hdr(ResponseTemplate::new(200).set_body_json(zones)),
            fail.clone(),
        ))
        .mount(&e.server)
        .await;
    let st = json!({"time": {"data": [0, 10, 20]}, "heartrate": {"data": [150, 150, 150]}});
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/v3/activities/\d+/streams$"))
        .respond_with(hdr(ResponseTemplate::new(200).set_body_json(st)))
        .mount(&e.server)
        .await;
    let r1 = strava::sync(
        &e.client,
        &e.store,
        &o("2026-11-01T00:00:00Z", "2026-11-25T00:00:00Z", 10),
    )
    .await
    .unwrap();
    let c = new_client(&e.server, e.tokens.clone());
    let r2 = strava::sync(
        &c,
        &e.store,
        &o("2026-11-01T00:00:00Z", "2026-11-25T01:00:00Z", 10),
    )
    .await
    .unwrap();
    let zt = e
        .store
        .raw_activities_between(t("2026-11-01T00:00:00Z"), t("2026-12-01T00:00:00Z"))
        .await
        .unwrap()
        .iter()
        .filter(|r| r.raw.zone_time.is_some())
        .count();
    println!(
        "r1 paused={:?} r2 streams={} zone_updated={} zone calls={} activities with zone time={zt}",
        r1.paused_until.is_some(),
        r2.streams,
        r2.zone_updated.len(),
        zcalls.load(Ordering::SeqCst)
    );
    let r3 = strava::sync(
        &c,
        &e.store,
        &o("2026-11-01T00:00:00Z", "2026-11-26T02:00:00Z", 10),
    )
    .await
    .unwrap();
    println!(
        "next day: zone calls={} zone_updated={:?}",
        zcalls.load(Ordering::SeqCst),
        r3.zone_updated
    );
    assert_eq!(
        zt, 2,
        "streams stored without zone time for up to a day after a 429 on zones"
    );
}

// D. Persistently failing streams (>= max_streams) do not starve older activities.
#[tokio::test]
async fn persistent_stream_errors_starve_with_small_limit() {
    let e = env(vec![
        act(81, t("2026-11-18T08:00:00Z"), false),
        act(82, t("2026-11-20T08:00:00Z"), false),
        act(83, t("2026-11-22T08:00:00Z"), false),
    ])
    .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/athlete/zones"))
        .respond_with(hdr(ResponseTemplate::new(404)))
        .mount(&e.server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/v3/activities/8[23]/streams$"))
        .respond_with(hdr(ResponseTemplate::new(500)))
        .mount(&e.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/activities/81/streams"))
        .respond_with(hdr(
            ResponseTemplate::new(200).set_body_json(json!({"time": {"data": [0]}}))
        ))
        .mount(&e.server)
        .await;
    for h in 0..5 {
        let r = strava::sync(
            &e.client,
            &e.store,
            &o(
                "2026-11-01T00:00:00Z",
                &format!("2026-11-25T0{h}:00:00Z"),
                2,
            ),
        )
        .await
        .unwrap();
        println!("run{h}: streams={} errors={}", r.streams, r.stream_errors);
    }
    let missing = e
        .store
        .raw_ids_missing_stream(Source::Strava, "streams", 10)
        .await
        .unwrap();
    assert!(
        !missing.iter().any(|(_, s)| s == "81"),
        "81 starved: {missing:?}"
    );
}

// E. Request cost of list paging, overlap and the daily rescan stays bounded.
#[tokio::test]
async fn request_costs() {
    // ~1 activity/day for a year
    let e = env(daily("2025-11-25T00:00:00Z", 365, 1)).await;
    let c0 = e.calls.load(Ordering::SeqCst);
    strava::sync(
        &e.client,
        &e.store,
        &o("2025-11-25T00:00:00Z", "2026-11-25T00:00:00Z", 0),
    )
    .await
    .unwrap();
    let c1 = e.calls.load(Ordering::SeqCst);
    strava::sync(
        &e.client,
        &e.store,
        &o("2025-11-25T00:00:00Z", "2026-11-25T01:00:00Z", 0),
    )
    .await
    .unwrap();
    let c2 = e.calls.load(Ordering::SeqCst);
    strava::sync(
        &e.client,
        &e.store,
        &o("2025-11-25T00:00:00Z", "2026-11-26T01:00:00Z", 0),
    )
    .await
    .unwrap();
    let c3 = e.calls.load(Ordering::SeqCst);
    println!(
        "1-year backfill: {} list calls; hourly run: {}; daily-rescan run: {}",
        c1 - c0,
        c2 - c1,
        c3 - c2
    );
    assert!(c1 - c0 <= 30, "backfill cost {}", c1 - c0);
    assert_eq!(
        c2 - c1,
        2,
        "an hourly run lists one overlap window (page + empty page)"
    );
    assert!(c3 - c2 <= 8, "daily rescan cost {}", c3 - c2);
    // 500 activities in one window (17/day, 30 days) -> pages
    let e = env((0..500)
        .map(|i| {
            act(
                i,
                t("2026-10-26T00:00:00Z") + Duration::minutes(86 * i),
                false,
            )
        })
        .collect())
    .await;
    strava::sync(
        &e.client,
        &e.store,
        &o("2026-10-26T00:00:00Z", "2026-11-25T00:00:00Z", 0),
    )
    .await
    .unwrap();
    println!(
        "500 activities in one window: {} list calls",
        e.calls.load(Ordering::SeqCst)
    );
    assert_eq!(count(&e.store).await, 500);
}

// F. A database without `backfilled_from`: history before the old cursor is walked once.
#[tokio::test]
async fn upgrade_without_backfilled_cursor() {
    let e = env(vec![
        act(91, t("2026-06-01T08:00:00Z"), false),
        act(92, t("2026-11-20T08:00:00Z"), false),
    ])
    .await;
    e.store
        .set_cursor(Source::Strava, CURSOR, "2026-11-25T00:00:00Z")
        .await
        .unwrap();
    strava::sync(
        &e.client,
        &e.store,
        &o("2026-01-01T00:00:00Z", "2026-11-26T00:00:00Z", 0),
    )
    .await
    .unwrap();
    println!(
        "backfilled_from={:?} stored={}",
        cur(&e.store, BACKFILLED_CURSOR).await,
        count(&e.store).await
    );
    assert_eq!(
        count(&e.store).await,
        2,
        "history before the old cursor is walked once"
    );
    assert_eq!(
        cur(&e.store, BACKFILLED_CURSOR).await.as_deref(),
        Some("2026-01-01T00:00:00Z")
    );
}

// G. First sync, extend, shrink, extend further: all present, cursors consistent.
#[tokio::test]
async fn extend_shrink_extend() {
    let e = env(daily("2025-01-01T00:00:00Z", 690, 1)).await;
    let total = |upto: &str| {
        e.items
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["start_date"].as_str().unwrap() < upto)
            .count()
    };
    strava::sync(
        &e.client,
        &e.store,
        &o("2026-09-01T00:00:00Z", "2026-11-20T00:00:00Z", 0),
    )
    .await
    .unwrap();
    strava::sync(
        &e.client,
        &e.store,
        &o("2026-03-15T12:34:56Z", "2026-11-21T00:00:00Z", 0),
    )
    .await
    .unwrap();
    strava::sync(
        &e.client,
        &e.store,
        &o("2026-10-01T00:00:00Z", "2026-11-22T00:00:00Z", 0),
    )
    .await
    .unwrap();
    strava::sync(
        &e.client,
        &e.store,
        &o("2025-01-01T00:00:00Z", "2026-11-23T00:00:00Z", 0),
    )
    .await
    .unwrap();
    println!(
        "backfilled_from={:?} through={:?}",
        cur(&e.store, BACKFILLED_CURSOR).await,
        cur(&e.store, CURSOR).await
    );
    assert_eq!(count(&e.store).await, total("2026-11-23"));
}
