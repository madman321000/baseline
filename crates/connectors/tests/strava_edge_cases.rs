//! Edge cases from the M4 verification (short pages, late uploads, stream errors, rate headers, …).
#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use baseline_connectors::oauth::{Auth, MemoryTokenStore, OAuthConfig, TokenSet, TokenStore};
use baseline_connectors::strava::parse::{parse_activity, STREAM_KIND};
use baseline_connectors::strava::rate::RateState;
use baseline_connectors::strava::{self, StravaClient, SyncOptions};
use baseline_connectors::ConnectorError;
use baseline_core::model::Source;
use baseline_store::Store;
use chrono::{DateTime, Duration, Utc};
use reqwest::header::HeaderMap;
use serde_json::{json, Value};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn t(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn hdr(r: ResponseTemplate, used: u32) -> ResponseTemplate {
    let u = format!("{used},{used}");
    r.insert_header("X-RateLimit-Limit", "200,2000")
        .insert_header("X-RateLimit-Usage", u.as_str())
        .insert_header("X-ReadRateLimit-Limit", "100,1000")
        .insert_header("X-ReadRateLimit-Usage", u.as_str())
}

fn act(id: i64, start: DateTime<Utc>) -> Value {
    json!({"id": id, "sport_type": "Run", "type": "Run", "start_date": start.to_rfc3339(),
           "distance": 5000.0, "moving_time": 1500, "elapsed_time": 1600, "has_heartrate": false})
}

/// Strava-like list: after/before exclusive, newest first. `cap` limits items per page below per_page
/// (Strava documents that pages may be short even when not the last).
struct List {
    items: Arc<Mutex<Vec<Value>>>,
    cap: usize,
}

impl Respond for List {
    fn respond(&self, req: &Request) -> ResponseTemplate {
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
        let page_items: Vec<Value> = hits
            .into_iter()
            .skip((page - 1) * per)
            .take(per.min(self.cap))
            .collect();
        hdr(ResponseTemplate::new(200).set_body_json(page_items), 10)
    }
}

struct Env {
    server: MockServer,
    client: StravaClient,
    store: Store,
    items: Arc<Mutex<Vec<Value>>>,
    token_posts: Arc<AtomicUsize>,
}

struct CountTok(Arc<AtomicUsize>, ResponseTemplate);
impl Respond for CountTok {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        self.0.fetch_add(1, Ordering::SeqCst);
        self.1.clone()
    }
}

async fn env(items: Vec<Value>, cap: usize, token_resp: ResponseTemplate, expired: bool) -> Env {
    let server = MockServer::start().await;
    let items = Arc::new(Mutex::new(items));
    Mock::given(method("GET"))
        .and(path("/api/v3/athlete/activities"))
        .respond_with(List {
            items: items.clone(),
            cap,
        })
        .mount(&server)
        .await;
    let token_posts = Arc::new(AtomicUsize::new(0));
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(CountTok(token_posts.clone(), token_resp))
        .mount(&server)
        .await;
    let tokens = Arc::new(MemoryTokenStore::default());
    tokens
        .save(
            "strava",
            &TokenSet {
                access_token: "A1".into(),
                refresh_token: Some("R1".into()),
                expires_at: if expired {
                    Utc::now() - Duration::minutes(1)
                } else {
                    Utc::now() + Duration::hours(5)
                },
                scope: None,
            },
        )
        .unwrap();
    let cfg = OAuthConfig {
        token_url: format!("{}/oauth/token", server.uri()),
        ..strava::oauth_config("1", "s", "http://x")
    };
    let client = StravaClient::new(
        reqwest::Client::new(),
        Arc::new(Auth::new(reqwest::Client::new(), cfg, tokens)),
        format!("{}/api/v3", server.uri()),
    );
    Env {
        server,
        client,
        store: Store::open_in_memory().await.unwrap(),
        items,
        token_posts,
    }
}

fn ok_token() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"access_token": "A1", "refresh_token": "R2",
        "expires_at": (Utc::now() + Duration::hours(6)).timestamp(), "expires_in": 21600}))
}

async fn zones_404(s: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/api/v3/athlete/zones"))
        .respond_with(hdr(ResponseTemplate::new(404), 10))
        .mount(s)
        .await;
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

// ---- 1. short page mid-window (Strava docs: "may be lower than the requested page size, even when
// that page is not the last ... prefer iterating until an empty page is returned").
#[tokio::test]
async fn probe_short_page_mid_window_skips_activities() {
    let base = t("2026-11-01T00:00:00Z");
    let items: Vec<Value> = (0..150)
        .map(|i| act(9_000 + i, base + Duration::hours(4 * i)))
        .collect();
    let e = env(items, 99, ok_token(), false).await;
    zones_404(&e.server).await;
    let r = strava::sync(
        &e.client,
        &e.store,
        &o("2026-11-01T00:00:00Z", "2026-11-30T00:00:00Z", 0),
    )
    .await
    .unwrap();
    let cur = e
        .store
        .get_cursor(Source::Strava, strava::sync::CURSOR)
        .await
        .unwrap();
    println!(
        "short page: report={} stored={} cursor={cur:?}",
        r.activities,
        count(&e.store).await
    );
    // The mock pages by offset and truncates each page to 99, so it never serves item 100 at all; every
    // item it does serve (149) must be stored, i.e. paging continues past the short page.
    assert_eq!(
        count(&e.store).await,
        149,
        "paging stopped at a short page; cursor passed the rest"
    );
}

// ---- 2. late upload: start older than cursor - 2 days.
#[tokio::test]
async fn probe_late_upload_beyond_overlap_is_never_fetched() {
    let e = env(
        vec![act(1, t("2026-11-20T08:00:00Z"))],
        1000,
        ok_token(),
        false,
    )
    .await;
    zones_404(&e.server).await;
    strava::sync(
        &e.client,
        &e.store,
        &o("2026-11-01T00:00:00Z", "2026-11-25T00:00:00Z", 0),
    )
    .await
    .unwrap();
    // Watch synced 3 days late: activity started 2026-11-22T06:00, uploaded on the 25th after the run.
    e.items
        .lock()
        .unwrap()
        .push(act(2, t("2026-11-22T06:00:00Z")));
    for d in 26..=30 {
        strava::sync(
            &e.client,
            &e.store,
            &o("2026-11-01T00:00:00Z", &format!("2026-11-{d}T00:00:00Z"), 0),
        )
        .await
        .unwrap();
    }
    assert_eq!(
        count(&e.store).await,
        2,
        "late upload (start < cursor-2d) never listed"
    );
}

// ---- 3. 429 on streams mid-run: progress kept, resumes.
#[tokio::test]
async fn probe_429_on_streams_keeps_progress() {
    let items = vec![
        act(11, t("2026-11-20T08:00:00Z")),
        act(12, t("2026-11-21T08:00:00Z")),
        act(13, t("2026-11-22T08:00:00Z")),
    ];
    let e = env(items, 1000, ok_token(), false).await;
    zones_404(&e.server).await;
    Mock::given(method("GET"))
        .and(path("/api/v3/activities/13/streams"))
        .respond_with(hdr(
            ResponseTemplate::new(200).set_body_json(json!({"time": {"data": [0, 1]}})),
            10,
        ))
        .mount(&e.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/activities/12/streams"))
        .respond_with(hdr(ResponseTemplate::new(429), 100))
        .up_to_n_times(1)
        .mount(&e.server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/v3/activities/\d+/streams$"))
        .respond_with(hdr(ResponseTemplate::new(404), 10))
        .mount(&e.server)
        .await;
    let r = strava::sync(
        &e.client,
        &e.store,
        &o("2026-11-01T00:00:00Z", "2026-11-25T00:00:00Z", 10),
    )
    .await
    .unwrap();
    println!("429 streams: {r:?}");
    assert!(r.paused_until.is_some());
    assert_eq!(r.activities, 3);
    assert_eq!(r.streams, 1);
    let cur = e
        .store
        .get_cursor(Source::Strava, strava::sync::CURSOR)
        .await
        .unwrap();
    assert_eq!(cur.as_deref(), Some("2026-11-25T00:00:00Z"));
    let missing = e
        .store
        .raw_ids_missing_stream(Source::Strava, STREAM_KIND, 10)
        .await
        .unwrap();
    assert_eq!(missing.len(), 2);
}

// ---- 4. transient/persistent 5xx on one activity's streams: aborts the run (Err, not paused), and
// as a poison pill blocks every older activity's streams on every run.
#[tokio::test]
async fn probe_streams_500_poison_pill() {
    let items = vec![
        act(21, t("2026-11-20T08:00:00Z")),
        act(22, t("2026-11-22T08:00:00Z")),
    ];
    let e = env(items, 1000, ok_token(), false).await;
    zones_404(&e.server).await;
    Mock::given(method("GET"))
        .and(path("/api/v3/activities/22/streams"))
        .respond_with(hdr(ResponseTemplate::new(500), 10))
        .mount(&e.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/activities/21/streams"))
        .respond_with(hdr(
            ResponseTemplate::new(200).set_body_json(json!({"time": {"data": [0]}})),
            10,
        ))
        .mount(&e.server)
        .await;
    let mut errs = 0;
    for _ in 0..3 {
        let r = strava::sync(
            &e.client,
            &e.store,
            &o("2026-11-01T00:00:00Z", "2026-11-25T00:00:00Z", 10),
        )
        .await;
        if let Err(e) = &r {
            println!("run error: {e}");
            errs += 1;
        }
    }
    println!("errors in 3 runs: {errs}");
    let missing = e
        .store
        .raw_ids_missing_stream(Source::Strava, STREAM_KIND, 10)
        .await
        .unwrap();
    assert!(
        !missing.iter().any(|(_, s)| s == "21"),
        "activity 21 never gets streams because 22 (newer) 500s first: {missing:?}"
    );
}

// ---- 5. stream body not a key_by_type object -> Json error aborts too.
#[tokio::test]
async fn probe_streams_array_body_aborts() {
    let e = env(
        vec![act(31, t("2026-11-20T08:00:00Z"))],
        1000,
        ok_token(),
        false,
    )
    .await;
    zones_404(&e.server).await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/v3/activities/\d+/streams$"))
        .respond_with(hdr(
            ResponseTemplate::new(200).set_body_json(json!([{"type": "time", "data": [0]}])),
            10,
        ))
        .mount(&e.server)
        .await;
    let r = strava::sync(
        &e.client,
        &e.store,
        &o("2026-11-01T00:00:00Z", "2026-11-25T00:00:00Z", 10),
    )
    .await;
    println!(
        "array streams body: {:?}",
        r.as_ref().err().map(|e| e.to_string())
    );
}

// ---- 6. header-less / malformed responses refresh seen_at while keeping stale usage.
#[test]
fn probe_rate_headerless_response_reblocks_new_quarter() {
    let mut s = RateState::default();
    let mut h = HeaderMap::new();
    h.insert("X-RateLimit-Limit", "200,2000".parse().unwrap());
    h.insert("X-RateLimit-Usage", "96,500".parse().unwrap());
    h.insert("X-ReadRateLimit-Limit", "100,1000".parse().unwrap());
    h.insert("X-ReadRateLimit-Usage", "96,500".parse().unwrap());
    s.update(&h, t("2026-12-02T10:14:00Z"));
    assert_eq!(
        s.blocked_until(t("2026-12-02T10:16:00Z")),
        None,
        "new quarter"
    );
    s.update(&HeaderMap::new(), t("2026-12-02T10:16:00Z"));
    assert_eq!(
        s.blocked_until(t("2026-12-02T10:16:01Z")),
        None,
        "a response without headers must not re-date the stale 96/100"
    );
}

#[test]
fn probe_rate_headerless_after_midnight_blocks_whole_day() {
    let mut s = RateState::default();
    let mut h = HeaderMap::new();
    h.insert("X-RateLimit-Limit", "200,2000".parse().unwrap());
    h.insert("X-RateLimit-Usage", "1,1000".parse().unwrap());
    h.insert("X-ReadRateLimit-Limit", "100,1000".parse().unwrap());
    h.insert("X-ReadRateLimit-Usage", "1,996".parse().unwrap());
    s.update(&h, t("2026-12-02T23:59:00Z"));
    let mut bad = HeaderMap::new();
    bad.insert("X-ReadRateLimit-Limit", "100,1000".parse().unwrap());
    bad.insert("X-ReadRateLimit-Usage", "garbage".parse().unwrap());
    s.update(&bad, t("2026-12-03T00:01:00Z"));
    assert_eq!(
        s.blocked_until(t("2026-12-03T00:01:01Z")),
        None,
        "stale 996/1000 from yesterday re-dated by a malformed header blocks until the next midnight"
    );
}

// ---- 7. refresh endpoint 500: error surfaces as Status (not Unauthorized), nothing written.
#[tokio::test]
async fn probe_refresh_500() {
    let e = env(
        vec![act(41, t("2026-11-20T08:00:00Z"))],
        1000,
        ResponseTemplate::new(500),
        true,
    )
    .await;
    let r = strava::sync(
        &e.client,
        &e.store,
        &o("2026-11-01T00:00:00Z", "2026-11-25T00:00:00Z", 0),
    )
    .await;
    println!("refresh 500: {:?}", r.as_ref().err().map(|e| e.to_string()));
    assert!(matches!(r, Err(ConnectorError::Status { status: 500, .. })));
    assert!(e
        .store
        .get_cursor(Source::Strava, strava::sync::CURSOR)
        .await
        .unwrap()
        .is_none());
}

// ---- 8. parse edge cases.
#[test]
fn probe_parse_edges() {
    let (r, _) = parse_activity(
        &json!({"id": 1, "sport_type": "Run", "start_date": "2026-11-20T08:00:00.734Z",
        "moving_time": 1500, "elapsed_time": 0}),
    )
    .unwrap();
    println!(
        "elapsed 0 moving 1500 -> elapsed_s={:?} dur={}",
        r.elapsed_s,
        r.duration_s()
    );
    assert_eq!(r.start_utc.timestamp_subsec_millis(), 734);
    assert_eq!(
        r.duration_s(),
        1500.0,
        "elapsed_time 0 should fall back to moving_time"
    );
}

// ---- 9. same item in two adjacent windows / overlap: stored once, report counts it twice.
#[tokio::test]
async fn probe_boundary_item_counted_twice() {
    // window 1 = [11-01, 12-01); item exactly at 12-01T00:00:00 is excluded by before= and included in window 2
    let e = env(
        vec![act(51, t("2026-12-01T00:00:00Z"))],
        1000,
        ok_token(),
        false,
    )
    .await;
    zones_404(&e.server).await;
    let r = strava::sync(
        &e.client,
        &e.store,
        &o("2026-11-01T00:00:00Z", "2026-12-02T00:00:00Z", 0),
    )
    .await
    .unwrap();
    let r2 = strava::sync(
        &e.client,
        &e.store,
        &o("2026-11-01T00:00:00Z", "2026-12-02T01:00:00Z", 0),
    )
    .await
    .unwrap();
    println!(
        "boundary: run1={} run2={} stored={}",
        r.activities,
        r2.activities,
        count(&e.store).await
    );
    // Accepted: re-listed overlap items are counted (and widen the re-merge window); stored once.
    assert_eq!(count(&e.store).await, 1);
}

// ---- 10. backfill_from moved earlier after a cursor exists: old range never fetched.
#[tokio::test]
async fn probe_backfill_extended_earlier_ignored() {
    let e = env(
        vec![
            act(61, t("2026-06-01T08:00:00Z")),
            act(62, t("2026-11-20T08:00:00Z")),
        ],
        1000,
        ok_token(),
        false,
    )
    .await;
    zones_404(&e.server).await;
    strava::sync(
        &e.client,
        &e.store,
        &o("2026-11-01T00:00:00Z", "2026-11-25T00:00:00Z", 0),
    )
    .await
    .unwrap();
    strava::sync(
        &e.client,
        &e.store,
        &o("2026-01-01T00:00:00Z", "2026-11-26T00:00:00Z", 0),
    )
    .await
    .unwrap();
    assert_eq!(
        count(&e.store).await,
        2,
        "extending backfill_from earlier has no effect"
    );
}

// ---- 11. first sync with backfill_from > now; cursor in the future (fast clock earlier).
#[tokio::test]
async fn probe_future_backfill_and_future_cursor() {
    let e = env(
        vec![act(71, t("2026-11-20T08:00:00Z"))],
        1000,
        ok_token(),
        false,
    )
    .await;
    zones_404(&e.server).await;
    let r = strava::sync(
        &e.client,
        &e.store,
        &o("2026-12-01T00:00:00Z", "2026-11-25T00:00:00Z", 0),
    )
    .await
    .unwrap();
    println!(
        "backfill>now: {r:?} cursor={:?}",
        e.store
            .get_cursor(Source::Strava, strava::sync::CURSOR)
            .await
            .unwrap()
    );
    // Cursor written 3 days in the future (clock was fast), activity at 11-21 uploaded after.
    e.store
        .set_cursor(Source::Strava, strava::sync::CURSOR, "2026-11-28T00:00:00Z")
        .await
        .unwrap();
    let r = strava::sync(
        &e.client,
        &e.store,
        &o("2026-11-01T00:00:00Z", "2026-11-25T00:00:00Z", 0),
    )
    .await
    .unwrap();
    println!("future cursor: {r:?}");
    assert_eq!(
        count(&e.store).await,
        1,
        "future cursor (>2d skew) hides activities"
    );
}

// ---- 12. 401 on /athlete/zones (profile:read_all unchecked): token POST every run.
#[tokio::test]
async fn probe_zones_401_refreshes_every_run() {
    let e = env(vec![], 1000, ok_token(), false).await;
    Mock::given(method("GET"))
        .and(path("/api/v3/athlete/zones"))
        .respond_with(hdr(ResponseTemplate::new(401), 10))
        .mount(&e.server)
        .await;
    for d in 20..23 {
        strava::sync(
            &e.client,
            &e.store,
            &o("2026-11-19T00:00:00Z", &format!("2026-11-{d}T00:00:00Z"), 1),
        )
        .await
        .unwrap();
    }
    println!(
        "token POSTs after 3 runs with zones 401: {}",
        e.token_posts.load(Ordering::SeqCst)
    );
}
