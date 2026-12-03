//! WHOOP re-sync regression tests: broken nights at the overlap edge, pagination, offsets, recoveries.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use baseline_connectors::oauth::{Auth, MemoryTokenStore, OAuthConfig, TokenSet, TokenStore};
use baseline_connectors::whoop::{self, SyncOptions, WhoopClient};
use baseline_store::Store;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde_json::{json, Value};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn t(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}
fn d(m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, m, day).unwrap()
}
fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .set_body_json(body)
        .insert_header("X-RateLimit-Remaining", "90")
        .insert_header("X-RateLimit-Reset", "30")
}
fn empty() -> Value {
    json!({"records": [], "next_token": null})
}

fn client(server: &MockServer, tokens: Arc<MemoryTokenStore>) -> WhoopClient {
    let cfg = OAuthConfig {
        token_url: format!("{}/oauth/oauth2/token", server.uri()),
        ..whoop::oauth_config(
            "cid",
            "secret",
            "http://127.0.0.1:8766/oauth/callback/whoop",
        )
    };
    let auth = Arc::new(Auth::new(reqwest::Client::new(), cfg, tokens));
    WhoopClient::new(
        reqwest::Client::new(),
        auth,
        format!("{}/developer", server.uri()),
    )
}
fn tokens(access: &str) -> Arc<MemoryTokenStore> {
    let t = Arc::new(MemoryTokenStore::default());
    t.save(
        "whoop",
        &TokenSet {
            access_token: access.into(),
            refresh_token: Some("R1".into()),
            expires_at: Utc::now() + Duration::hours(1),
            scope: None,
        },
    )
    .unwrap();
    t
}
fn opts() -> SyncOptions {
    SyncOptions {
        backfill_from: t("2026-11-25T00:00:00Z"),
        now: t("2026-12-02T12:00:00Z"),
    }
}
async fn mount(server: &MockServer, p: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/developer{p}")))
        .respond_with(ok(body))
        .mount(server)
        .await;
}
async fn body404(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/developer/v2/user/measurement/body"))
        .respond_with(ResponseTemplate::new(404))
        .mount(server)
        .await;
}
fn sleep(id: &str, start: &str, end: &str, tz: &str, score: Option<Value>) -> Value {
    let mut s = json!({"id": id, "start": start, "end": end, "timezone_offset": tz, "nap": false,
        "score_state": if score.is_some() {"SCORED"} else {"PENDING_SCORE"}});
    if let Some(sc) = score {
        s["score"] = sc;
    }
    s
}
fn stages(light: f64) -> Value {
    json!({"stage_summary": {"total_light_sleep_time_milli": light, "total_slow_wave_sleep_time_milli": 0,
        "total_rem_sleep_time_milli": 0}, "sleep_performance_percentage": 90})
}
// ---------- pagination ----------

/// Serves `records` filtered like WHOOP: records intersecting [start, end).
struct Filtered(Vec<Value>);
impl Respond for Filtered {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let q: std::collections::HashMap<String, String> =
            req.url.query_pairs().into_owned().collect();
        let s: DateTime<Utc> = q["start"].parse().unwrap();
        let e: DateTime<Utc> = q["end"].parse().unwrap();
        let recs: Vec<Value> = self
            .0
            .iter()
            .filter(|r| {
                let rs: DateTime<Utc> = r["start"].as_str().unwrap().parse().unwrap();
                let re: DateTime<Utc> = r["end"].as_str().unwrap().parse().unwrap();
                re > s && rs < e
            })
            .cloned()
            .collect();
        ok(json!({"records": recs, "next_token": null}))
    }
}

async fn base(server: &MockServer, sleeps: Vec<Value>) {
    body404(server).await;
    mount(server, "/v2/activity/workout", empty()).await;
    mount(server, "/v2/recovery", empty()).await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/sleep"))
        .respond_with(Filtered(sleeps))
        .mount(server)
        .await;
}

fn broken_night() -> Vec<Value> {
    vec![
        sleep(
            "B",
            "2026-12-01T04:00:00Z",
            "2026-12-01T07:00:00Z",
            "+00:00",
            Some(stages(3.0 * 3600e3)),
        ),
        sleep(
            "A",
            "2026-11-30T22:00:00Z",
            "2026-12-01T01:00:00Z",
            "+00:00",
            Some(stages(2.0 * 3600e3)),
        ),
    ]
}

/// Run 1 sums the night correctly; run 2's overlap boundary (cursor - 14 d) falls between A and B,
/// so only B is re-read and the night is overwritten with a partial sum - permanently, once both age out.
#[tokio::test]
async fn broken_night_clobbered_at_overlap_edge() {
    let server = MockServer::start().await;
    base(&server, broken_night()).await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    let o1 = SyncOptions {
        backfill_from: t("2026-11-01T00:00:00Z"),
        now: t("2026-12-15T03:00:00Z"),
    };
    whoop::sync(&c, &store, &o1).await.unwrap();
    let r1 = store.recoveries(d(12, 1), d(12, 1)).await.unwrap()[0]
        .recovery
        .sleep_s;
    assert_eq!(r1, Some(5.0 * 3600.0), "run 1");
    let o2 = SyncOptions {
        now: t("2026-12-15T04:00:00Z"),
        ..o1
    };
    whoop::sync(&c, &store, &o2).await.unwrap();
    let r2 = store.recoveries(d(12, 1), d(12, 1)).await.unwrap()[0]
        .recovery
        .sleep_s;
    println!("after run 2: {r2:?}");
    assert_eq!(
        r2,
        Some(5.0 * 3600.0),
        "run 2 overwrote the broken night with a partial sum"
    );
}

/// Same night split across two windows of one run (boundary between A and B): final value correct.
#[tokio::test]
async fn broken_night_across_windows_same_run() {
    let server = MockServer::start().await;
    base(&server, broken_night()).await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    // windows: [11-01T02, 12-01T02), [12-01T02, ...)
    let o = SyncOptions {
        backfill_from: t("2026-11-01T02:00:00Z"),
        now: t("2026-12-05T00:00:00Z"),
    };
    let r = whoop::sync(&c, &store, &o).await.unwrap();
    let v = store.recoveries(d(12, 1), d(12, 1)).await.unwrap()[0]
        .recovery
        .sleep_s;
    println!("sleeps counted {} -> {v:?}", r.sleeps);
    assert_eq!(v, Some(5.0 * 3600.0));
}

/// Sleep straddling the window boundary is returned in both windows: not double counted.
#[tokio::test]
async fn straddling_sleep_not_double_counted() {
    let server = MockServer::start().await;
    base(
        &server,
        vec![sleep(
            "X",
            "2026-11-30T23:00:00Z",
            "2026-12-01T06:00:00Z",
            "+00:00",
            Some(stages(6.0 * 3600e3)),
        )],
    )
    .await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    let o = SyncOptions {
        backfill_from: t("2026-11-01T02:00:00Z"),
        now: t("2026-12-05T00:00:00Z"),
    };
    whoop::sync(&c, &store, &o).await.unwrap();
    let v = store.recoveries(d(12, 1), d(12, 1)).await.unwrap()[0]
        .recovery
        .sleep_s;
    assert_eq!(v, Some(6.0 * 3600.0));
}

/// Longest sleep of the night still PENDING: perf written as NULL although the other sleep has one.
#[tokio::test]
async fn perf_from_pending_longest_sleep() {
    let server = MockServer::start().await;
    base(
        &server,
        vec![
            sleep(
                "long",
                "2026-12-01T00:00:00Z",
                "2026-12-01T07:00:00Z",
                "+00:00",
                None,
            ),
            sleep(
                "short",
                "2026-11-30T21:00:00Z",
                "2026-11-30T23:00:00Z",
                "+00:00",
                Some(stages(2.0 * 3600e3)),
            ),
        ],
    )
    .await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    whoop::sync(&c, &store, &opts()).await.unwrap();
    let rows = store.recoveries(d(11, 30), d(12, 1)).await.unwrap();
    for r in &rows {
        println!(
            "{} sleep_s={:?} perf={:?}",
            r.date_local, r.recovery.sleep_s, r.recovery.sleep_perf
        );
    }
}

/// Window with no sleeps keeps the stored offset; a run with no sleeps at all writes nothing.
#[tokio::test]
async fn last_offset_persistence() {
    let server = MockServer::start().await;
    // Only sleep is in window 1 of a two-window run.
    base(
        &server,
        vec![sleep(
            "S",
            "2026-11-05T13:00:00Z",
            "2026-11-05T21:00:00Z",
            "+10:00",
            None,
        )],
    )
    .await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    let o = SyncOptions {
        backfill_from: t("2026-11-01T00:00:00Z"),
        now: t("2026-12-15T00:00:00Z"),
    };
    whoop::sync(&c, &store, &o).await.unwrap();
    assert_eq!(
        store
            .get_setting(whoop::sync::OFFSET_SETTING)
            .await
            .unwrap()
            .as_deref(),
        Some("+10:00")
    );
    // Next run: overlap window has no sleeps -> unchanged.
    let o2 = SyncOptions {
        now: t("2026-12-20T00:00:00Z"),
        ..o
    };
    whoop::sync(&c, &store, &o2).await.unwrap();
    assert_eq!(
        store
            .get_setting(whoop::sync::OFFSET_SETTING)
            .await
            .unwrap()
            .as_deref(),
        Some("+10:00")
    );

    let server2 = MockServer::start().await;
    base(&server2, vec![]).await;
    let c2 = client(&server2, tokens("A"));
    let store2 = Store::open_in_memory().await.unwrap();
    whoop::sync(&c2, &store2, &o).await.unwrap();
    assert_eq!(
        store2
            .get_setting(whoop::sync::OFFSET_SETTING)
            .await
            .unwrap(),
        None
    );
}

/// Unknown/garbage offset is persisted as-is and later silently treated as UTC.
#[tokio::test]
async fn garbage_offset_persisted() {
    let server = MockServer::start().await;
    base(
        &server,
        vec![sleep(
            "S",
            "2026-11-05T13:00:00Z",
            "2026-11-05T21:00:00Z",
            "bogus",
            None,
        )],
    )
    .await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    whoop::sync(&c, &store, &opts()).await.unwrap();
    println!(
        "stored offset: {:?}",
        store
            .get_setting(whoop::sync::OFFSET_SETTING)
            .await
            .unwrap()
    );
}

#[test]
fn non_training_coverage() {
    for s in [
        "Percussive Massage",
        "Public Speaking",
        "Stretching",
        "Dedicated Parenting",
        "Commuting",
        "Musical Performance",
        "Stage Performance",
        "Babywearing",
        "ice-bath",
        "Ice Bath",
    ] {
        println!("{s:>22} -> skipped={}", whoop::parse::is_non_training(s));
    }
}
