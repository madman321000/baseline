//! WHOOP client + sync against a wiremock server serving the synthetic fixtures.
#![allow(clippy::unwrap_used)] // test helpers outside #[test] fns

use std::sync::Arc;

use baseline_connectors::oauth::{Auth, MemoryTokenStore, OAuthConfig, TokenSet, TokenStore};
use baseline_connectors::whoop::{self, parse::parse_workout, SyncOptions, WhoopClient};
use baseline_core::model::{HrDetail, Source};
use baseline_store::Store;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde_json::Value;
use wiremock::matchers::{body_string_contains, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixture(name: &str) -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/whoop")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn t(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .set_body_json(body)
        .insert_header(
            "X-RateLimit-Limit",
            "100, 100;window=60, 10000;window=86400",
        )
        .insert_header("X-RateLimit-Remaining", "90")
        .insert_header("X-RateLimit-Reset", "30")
}

async fn mount_all(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/workout"))
        .and(query_param("nextToken", "PAGE2"))
        .respond_with(ok(fixture("workouts.page2.synthetic.json")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/workout"))
        .and(query_param_is_missing("nextToken"))
        .and(query_param("limit", "25"))
        .respond_with(ok(fixture("workouts.page1.synthetic.json")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/sleep"))
        .respond_with(ok(fixture("sleeps.synthetic.json")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/recovery"))
        .respond_with(ok(fixture("recoveries.synthetic.json")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/user/measurement/body"))
        .respond_with(ok(fixture("body.synthetic.json")))
        .mount(server)
        .await;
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

fn tokens(access: &str, expires_in: Duration) -> Arc<MemoryTokenStore> {
    let t = Arc::new(MemoryTokenStore::default());
    t.save(
        "whoop",
        &TokenSet {
            access_token: access.into(),
            refresh_token: Some("R1".into()),
            expires_at: Utc::now() + expires_in,
            scope: None,
        },
    )
    .unwrap();
    t
}

fn opts() -> SyncOptions {
    SyncOptions {
        backfill_from: t("2026-11-15T00:00:00Z"),
        now: t("2026-12-02T12:00:00Z"),
    }
}

#[test]
fn parse_workouts_snapshot() {
    let mut raws = Vec::new();
    for f in [
        "workouts.page1.synthetic.json",
        "workouts.page2.synthetic.json",
    ] {
        for v in fixture(f)["records"].as_array().unwrap() {
            raws.push(parse_workout(v).unwrap().0);
        }
    }
    insta::assert_json_snapshot!(raws);
}

#[tokio::test]
async fn sync_workouts_sleep_recovery() {
    let server = MockServer::start().await;
    mount_all(&server).await;
    let c = client(&server, tokens("A1", Duration::hours(1)));
    let store = Store::open_in_memory().await.unwrap();
    let r = whoop::sync(&c, &store, &opts()).await.unwrap();
    assert_eq!(r.paused_until, None);
    assert_eq!((r.workouts, r.sleeps, r.recoveries), (3, 1, 2), "{r:?}");
    let raws = store
        .raw_activities_between(t("2026-11-01T00:00:00Z"), t("2026-12-03T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(raws.len(), 3);
    let run = raws.iter().find(|x| x.raw.sport_raw == "running").unwrap();
    assert_eq!(run.raw.hr_detail, HrDetail::Zones);
    // zone_one..five = 300, 1200, 1500, 150, 0 s (zone zero is below Z1, not counted)
    assert_eq!(
        run.raw.zone_time.unwrap().seconds,
        [300.0, 1200.0, 1500.0, 150.0, 0.0]
    );
    let pending = raws.iter().find(|x| x.raw.sport_raw == "cycling").unwrap();
    assert_eq!(
        (pending.raw.strain, pending.raw.hr_detail),
        (None, HrDetail::None)
    );

    let d = |m, day| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
    let rec = store.recoveries(d(11, 1), d(12, 31)).await.unwrap();
    assert_eq!(rec.len(), 2, "{rec:?}");
    // Night ending 2026-12-01 06:05Z (+01:00): asleep = 13.5M + 6.3M + 7.2M ms = 27000 s; nap ignored.
    let dec1 = rec.iter().find(|x| x.date_local == d(12, 1)).unwrap();
    assert_eq!(dec1.source, Source::Whoop);
    assert_eq!(dec1.recovery.sleep_s, Some(27000.0));
    assert_eq!(dec1.recovery.sleep_perf, Some(94.0));
    assert_eq!(dec1.recovery.score, Some(72.0));
    assert_eq!(dec1.recovery.hrv_ms, Some(71.25));
    // Recovery whose sleep isn't in the window: created_at 2026-11-29T23:30Z in +01:00 → 2026-11-30.
    let nov30 = rec.iter().find(|x| x.date_local == d(11, 30)).unwrap();
    assert_eq!(
        (nov30.recovery.score, nov30.recovery.sleep_s),
        (Some(55.0), None)
    );
    assert_eq!(
        store
            .get_setting(whoop::sync::MAX_HR_SETTING)
            .await
            .unwrap()
            .as_deref(),
        Some("191")
    );

    // Idempotent re-run.
    let mut o = opts();
    o.now = t("2026-12-02T13:00:00Z");
    whoop::sync(&c, &store, &o).await.unwrap();
    let raws = store
        .raw_activities_between(t("2026-11-01T00:00:00Z"), t("2026-12-03T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(raws.len(), 3);
    assert_eq!(
        store.recoveries(d(11, 1), d(12, 31)).await.unwrap().len(),
        2
    );
}

#[tokio::test]
async fn rate_limit_pauses_without_moving_cursor() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/workout"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("X-RateLimit-Remaining", "0")
                .insert_header("X-RateLimit-Reset", "42"),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/user/measurement/body"))
        .respond_with(ok(fixture("body.synthetic.json")))
        .mount(&server)
        .await;
    let c = client(&server, tokens("A1", Duration::hours(1)));
    let store = Store::open_in_memory().await.unwrap();
    let before = Utc::now();
    let r = whoop::sync(&c, &store, &opts()).await.unwrap();
    let until = r.paused_until.unwrap();
    assert!(
        until >= before + Duration::seconds(41) && until <= Utc::now() + Duration::seconds(43),
        "{until}"
    );
    assert_eq!(
        store
            .get_cursor(Source::Whoop, whoop::sync::CURSOR)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn refresh_sends_offline_scope_and_persists_rotation() {
    let server = MockServer::start().await;
    mount_all(&server).await;
    Mock::given(method("POST"))
        .and(path("/oauth/oauth2/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains("scope=offline"))
        .and(body_string_contains("refresh_token=R1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "A2", "expires_in": 3600, "refresh_token": "R2",
            "scope": "offline read:workout", "token_type": "bearer"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let toks = tokens("OLD", Duration::seconds(10));
    let c = client(&server, toks.clone());
    let store = Store::open_in_memory().await.unwrap();
    whoop::sync(&c, &store, &opts()).await.unwrap();
    let saved = toks.load("whoop").unwrap().unwrap();
    assert_eq!(
        (saved.access_token.as_str(), saved.refresh_token.as_deref()),
        ("A2", Some("R2"))
    );
}
