//! Strava client + sync against a wiremock server serving the synthetic fixtures.
#![allow(clippy::unwrap_used)] // test helpers outside #[test] fns

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use baseline_connectors::oauth::{Auth, MemoryTokenStore, OAuthConfig, TokenSet, TokenStore};
use baseline_connectors::strava::parse::{parse_activity, ActivityStreams, STREAM_KIND};
use baseline_connectors::strava::{self, StravaClient, SyncOptions};
use baseline_core::model::{HrDetail, Source};
use baseline_store::Store;
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use wiremock::matchers::{header, method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn fixture(name: &str) -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/strava")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn t(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn rate_headers(r: ResponseTemplate, read_used: u32) -> ResponseTemplate {
    r.insert_header("X-RateLimit-Limit", "200,2000")
        .insert_header(
            "X-RateLimit-Usage",
            format!("{read_used},{read_used}").as_str(),
        )
        .insert_header("X-ReadRateLimit-Limit", "100,1000")
        .insert_header(
            "X-ReadRateLimit-Usage",
            format!("{read_used},{read_used}").as_str(),
        )
}

/// Serves `/athlete/activities` like Strava: filters by after/before (exclusive), newest first, paged.
/// After `fail_after` list calls it answers 429 (until `fail_after` is raised).
struct Activities {
    items: Vec<Value>,
    calls: Arc<AtomicUsize>,
    fail_after: Arc<AtomicUsize>,
}

impl Respond for Activities {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        if n >= self.fail_after.load(Ordering::SeqCst) {
            return rate_headers(ResponseTemplate::new(429), 100);
        }
        let q: std::collections::HashMap<String, String> =
            req.url.query_pairs().into_owned().collect();
        let num = |k: &str, d: i64| q.get(k).and_then(|v| v.parse().ok()).unwrap_or(d);
        let (after, before) = (num("after", i64::MIN), num("before", i64::MAX));
        let (page, per) = (num("page", 1) as usize, num("per_page", 30) as usize);
        let mut hits: Vec<&Value> = self
            .items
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
            .collect();
        hits.sort_by_key(|v| std::cmp::Reverse(v["start_date"].as_str().unwrap().to_string()));
        let page_items: Vec<&Value> = hits.into_iter().skip((page - 1) * per).take(per).collect();
        rate_headers(ResponseTemplate::new(200).set_body_json(page_items), 10)
    }
}

struct Env {
    server: MockServer,
    client: StravaClient,
    store: Store,
    tokens: Arc<MemoryTokenStore>,
    calls: Arc<AtomicUsize>,
    fail_after: Arc<AtomicUsize>,
}

async fn env(items: Vec<Value>) -> Env {
    let server = MockServer::start().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let fail_after = Arc::new(AtomicUsize::new(usize::MAX));
    Mock::given(method("GET"))
        .and(path("/api/v3/athlete/activities"))
        .and(header("authorization", "Bearer A1"))
        .respond_with(Activities {
            items,
            calls: calls.clone(),
            fail_after: fail_after.clone(),
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/athlete/zones"))
        .respond_with(rate_headers(
            ResponseTemplate::new(200).set_body_json(fixture("zones.synthetic.json")),
            10,
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/activities/1000000001/streams"))
        .respond_with(rate_headers(
            ResponseTemplate::new(200).set_body_json(fixture("streams.synthetic.json")),
            10,
        ))
        .mount(&server)
        .await;
    // Other activities have no streams (manual/virtual): 404.
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/v3/activities/\d+/streams$"))
        .respond_with(rate_headers(ResponseTemplate::new(404), 10))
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
    let cfg = OAuthConfig {
        token_url: format!("{}/oauth/token", server.uri()),
        ..strava::oauth_config(
            "123",
            "secret",
            "http://127.0.0.1:8766/oauth/callback/strava",
        )
    };
    let auth = Arc::new(Auth::new(reqwest::Client::new(), cfg, tokens.clone()));
    let client = StravaClient::new(
        reqwest::Client::new(),
        auth,
        format!("{}/api/v3", server.uri()),
    );
    let store = Store::open_in_memory().await.unwrap();
    Env {
        server,
        client,
        store,
        tokens,
        calls,
        fail_after,
    }
}

fn opts(now: &str) -> SyncOptions {
    SyncOptions {
        backfill_from: t("2026-10-01T00:00:00Z"),
        now: t(now),
        max_streams: 10,
        zones: None,
    }
}

#[test]
fn parse_fixture_snapshot() {
    let items = fixture("activities.synthetic.json");
    let raws: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|v| parse_activity(v).unwrap().0)
        .collect();
    insta::assert_json_snapshot!(raws);
}

#[tokio::test]
async fn backfill_streams_and_zones() {
    let e = env(fixture("activities.synthetic.json")
        .as_array()
        .unwrap()
        .clone())
    .await;
    let r = strava::sync(&e.client, &e.store, &opts("2026-12-02T12:00:00Z"))
        .await
        .unwrap();
    assert_eq!(r.activities, 3);
    assert_eq!(r.paused_until, None);
    assert_eq!(
        r.streams, 3,
        "streams requested once per activity, 404s stored as empty"
    );
    assert_eq!(
        r.window,
        Some((t("2026-10-15T17:00:00Z"), t("2026-11-30T07:54:41Z")))
    );
    // 2026-10-01 → 12-02 in 30-day windows, each paged until an empty page: 3 × 2 list calls.
    assert_eq!(e.calls.load(Ordering::SeqCst), 6);
    let raws = e
        .store
        .raw_activities_between(t("2026-10-01T00:00:00Z"), t("2026-12-03T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(raws.len(), 3);
    let run = raws
        .iter()
        .find(|r| r.raw.source_id == "1000000001")
        .unwrap();
    assert_eq!(run.raw.hr_detail, HrDetail::Stream);
    let zt = run.raw.zone_time.unwrap();
    // 180 ten-second intervals, 3 of them not moving → 1770 s in zones (HR 105..155: Z1..Z3).
    assert!((zt.total_seconds() - 1770.0).abs() < 1e-9, "{zt:?}");
    let s: ActivityStreams = e
        .store
        .get_stream_json(run.id, STREAM_KIND)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(s.time.len(), 181);
    assert!(s.best_km_s().is_some());
    // Second run: only the 7-day overlap is re-listed (one page + the empty page): the 11-30 run is
    // seen again (an upsert), no stream requests.
    let before = e.calls.load(Ordering::SeqCst);
    let r2 = strava::sync(&e.client, &e.store, &opts("2026-12-02T13:00:00Z"))
        .await
        .unwrap();
    assert_eq!(e.calls.load(Ordering::SeqCst) - before, 2);
    assert_eq!(r2.streams, 0);
    assert_eq!(r2.activities, 1);
}

#[tokio::test]
async fn rate_limit_pauses_and_resumes_without_gaps() {
    // 240 activities, one every 6 h from 2026-10-01: windows need several pages each.
    let base = t("2026-10-01T06:00:00Z");
    let items: Vec<Value> = (0..240)
        .map(|i| {
            serde_json::json!({
                "id": 5_000_000 + i, "sport_type": "Run", "type": "Run",
                "start_date": (base + Duration::hours(6 * i)).to_rfc3339(),
                "distance": 5000.0, "moving_time": 1500, "elapsed_time": 1600, "has_heartrate": false
            })
        })
        .collect();
    let e = env(items).await;
    e.fail_after.store(2, Ordering::SeqCst);
    let mut o = opts("2026-12-02T12:00:00Z");
    o.max_streams = 0;
    let r = strava::sync(&e.client, &e.store, &o).await.unwrap();
    assert!(r.paused_until.is_some());
    assert!(r.activities >= 100);
    // The cursor never passes an unfinished window.
    let cursor = e
        .store
        .get_cursor(Source::Strava, strava::sync::CURSOR)
        .await
        .unwrap();
    assert!(cursor.is_none() || cursor.unwrap().as_str() <= "2026-10-31T00:00:00Z");
    // Rate limit lifts: resume and get everything exactly once.
    e.fail_after.store(usize::MAX, Ordering::SeqCst);
    let client2 = StravaClient::new(
        reqwest::Client::new(),
        Arc::new(Auth::new(
            reqwest::Client::new(),
            OAuthConfig {
                token_url: format!("{}/oauth/token", e.server.uri()),
                ..strava::oauth_config("123", "secret", "http://x")
            },
            e.tokens.clone(),
        )),
        format!("{}/api/v3", e.server.uri()),
    );
    let r2 = strava::sync(&client2, &e.store, &o).await.unwrap();
    assert_eq!(r2.paused_until, None);
    let raws = e
        .store
        .raw_activities_between(t("2026-09-01T00:00:00Z"), t("2027-01-01T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(raws.len(), 240);
}

#[tokio::test]
async fn expired_token_refreshes_once() {
    let e = env(fixture("activities.synthetic.json")
        .as_array()
        .unwrap()
        .clone())
    .await;
    let mut tok = e.tokens.load("strava").unwrap().unwrap();
    tok.access_token = "STALE".into();
    tok.expires_at = Utc::now() - Duration::minutes(1);
    e.tokens.save("strava", &tok).unwrap();
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "token_type": "Bearer", "access_token": "A1", "refresh_token": "R2",
            "expires_at": (Utc::now() + Duration::hours(6)).timestamp(), "expires_in": 21600
        })))
        .expect(1)
        .mount(&e.server)
        .await;
    let r = strava::sync(&e.client, &e.store, &opts("2026-12-02T12:00:00Z"))
        .await
        .unwrap();
    assert_eq!(r.activities, 3);
    assert_eq!(
        e.tokens
            .load("strava")
            .unwrap()
            .unwrap()
            .refresh_token
            .as_deref(),
        Some("R2")
    );
}

#[tokio::test]
async fn revoked_token_is_unauthorized() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    let tokens = Arc::new(MemoryTokenStore::default());
    tokens
        .save(
            "strava",
            &TokenSet {
                access_token: "A".into(),
                refresh_token: Some("R".into()),
                expires_at: Utc::now() + Duration::hours(1),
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
    let store = Store::open_in_memory().await.unwrap();
    let r = strava::sync(&client, &store, &opts("2026-12-02T12:00:00Z")).await;
    assert!(
        matches!(r, Err(baseline_connectors::ConnectorError::Unauthorized)),
        "{r:?}"
    );
}
