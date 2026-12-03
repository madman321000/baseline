//! WHOOP edge cases from the M5 verification (paging, scoring, recovery dates, rate limits).
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use baseline_connectors::oauth::{Auth, MemoryTokenStore, OAuthConfig, TokenSet, TokenStore};
use baseline_connectors::whoop::{self, parse, SyncOptions, WhoopClient};
use baseline_core::model::{HrDetail, Source};
use baseline_store::Store;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde_json::{json, Value};
use wiremock::matchers::{header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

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
fn workout(id: &str, scored: bool) -> Value {
    let mut w = json!({"id": id, "start": "2026-12-01T07:00:00.123Z", "end": "2026-12-01T08:00:00.456Z",
        "timezone_offset": "+01:00", "sport_name": "running",
        "score_state": if scored {"SCORED"} else {"PENDING_SCORE"}});
    if scored {
        w["score"] = json!({"strain": 12.0, "average_heart_rate": 150, "max_heart_rate": 180,
            "kilojoule": 2500.0, "distance_meter": 10000.0,
            "zone_durations": {"zone_zero_milli": 0, "zone_one_milli": 600000, "zone_two_milli": 600000,
              "zone_three_milli": 600000, "zone_four_milli": 600000, "zone_five_milli": 600000}});
    }
    w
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
fn recovery(sleep_id: &str, created: &str, score: f64) -> Value {
    json!({"cycle_id": 1, "sleep_id": sleep_id, "created_at": created, "score_state": "SCORED",
        "score": {"recovery_score": score, "resting_heart_rate": 50, "hrv_rmssd_milli": 60.0,
                  "spo2_percentage": 96.0, "skin_temp_celsius": 33.0}})
}

// ---------- pagination ----------

#[tokio::test]
async fn repeated_next_token_terminates() {
    let server = MockServer::start().await;
    body404(&server).await;
    mount(
        &server,
        "/v2/activity/workout",
        json!({"records": [workout("w1", true)], "next_token": "SAME"}),
    )
    .await;
    mount(&server, "/v2/activity/sleep", empty()).await;
    mount(&server, "/v2/recovery", empty()).await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    let r = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        whoop::sync(&c, &store, &opts()),
    )
    .await
    .expect("loop must terminate");
    // A repeating token is broken paging: an error, and the window is not marked synced.
    assert!(
        matches!(r, Err(baseline_connectors::ConnectorError::Pagination(_))),
        "{r:?}"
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
async fn empty_string_next_token_terminates() {
    let server = MockServer::start().await;
    body404(&server).await;
    mount(
        &server,
        "/v2/activity/workout",
        json!({"records": [workout("w1", true)], "next_token": ""}),
    )
    .await;
    mount(&server, "/v2/activity/sleep", empty()).await;
    mount(&server, "/v2/recovery", empty()).await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    let r = whoop::sync(&c, &store, &opts()).await.unwrap();
    assert_eq!(r.workouts, 1);
}

/// A -> B -> A token cycle: the "same token as last time" guard only compares with the previous token.
#[tokio::test]
async fn alternating_next_token_cycle_terminates() {
    let server = MockServer::start().await;
    body404(&server).await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/workout"))
        .and(query_param("nextToken", "B"))
        .respond_with(ok(json!({"records": [], "next_token": "A"})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/workout"))
        .respond_with(ok(json!({"records": [], "next_token": "B"})))
        .mount(&server)
        .await;
    mount(&server, "/v2/activity/sleep", empty()).await;
    mount(&server, "/v2/recovery", empty()).await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    let res = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        whoop::sync(&c, &store, &opts()),
    )
    .await;
    assert!(
        res.is_ok(),
        "pagination loop did not terminate on an A->B->A token cycle"
    );
    assert!(matches!(
        res.unwrap(),
        Err(baseline_connectors::ConnectorError::Pagination(_))
    ));
}

#[tokio::test]
async fn server_error_mid_pagination_keeps_cursor() {
    let server = MockServer::start().await;
    body404(&server).await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/workout"))
        .and(query_param("nextToken", "P2"))
        .respond_with(ResponseTemplate::new(503).set_body_string("upstream"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/workout"))
        .and(query_param_is_missing("nextToken"))
        .respond_with(ok(
            json!({"records": [workout("w1", true)], "next_token": "P2"}),
        ))
        .mount(&server)
        .await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    let e = whoop::sync(&c, &store, &opts()).await.unwrap_err();
    assert!(e.to_string().contains("503"), "{e}");
    assert_eq!(
        store
            .get_cursor(Source::Whoop, whoop::sync::CURSOR)
            .await
            .unwrap(),
        None
    );
    // A window is buffered whole before writing: nothing is written, the next run re-reads it.
    let raws = store
        .raw_activities_between(t("2026-11-01T00:00:00Z"), t("2026-12-03T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(raws.len(), 0);
}

/// A 404 on a collection is an error; the cursor doesn't move past the window.
#[tokio::test]
async fn collection_404_advances_cursor() {
    let server = MockServer::start().await;
    body404(&server).await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/workout"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    mount(&server, "/v2/activity/sleep", empty()).await;
    mount(&server, "/v2/recovery", empty()).await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    assert!(
        whoop::sync(&c, &store, &opts()).await.is_err(),
        "a collection 404 is an error"
    );
    let cur = store
        .get_cursor(Source::Whoop, whoop::sync::CURSOR)
        .await
        .unwrap();
    assert_eq!(
        cur, None,
        "404 on a collection advanced the cursor to {cur:?}"
    );
}

// ---------- scoring ----------

#[tokio::test]
async fn unscored_then_scored_workout_upgrades() {
    let server = MockServer::start().await;
    body404(&server).await;
    mount(&server, "/v2/activity/sleep", empty()).await;
    mount(&server, "/v2/recovery", empty()).await;
    let pending = Mock::given(method("GET"))
        .and(path("/developer/v2/activity/workout"))
        .respond_with(ok(
            json!({"records": [workout("w1", false)], "next_token": null}),
        ))
        .mount_as_scoped(&server)
        .await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    whoop::sync(&c, &store, &opts()).await.unwrap();
    drop(pending);
    mount(
        &server,
        "/v2/activity/workout",
        json!({"records": [workout("w1", true)], "next_token": null}),
    )
    .await;
    let mut o = opts();
    o.now = t("2026-12-02T18:00:00Z");
    let r = whoop::sync(&c, &store, &o).await.unwrap();
    assert_eq!(r.workouts, 1);
    let raws = store
        .raw_activities_between(t("2026-11-01T00:00:00Z"), t("2026-12-03T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(raws.len(), 1);
    let w = &raws[0].raw;
    assert_eq!(w.hr_detail, HrDetail::Zones);
    assert_eq!(w.strain, Some(12.0));
    assert_eq!(w.zone_time.unwrap().seconds, [600.0; 5]);
    // sub-second start truncated by the store
    assert_eq!(w.start_utc, t("2026-12-01T07:00:00Z"));
}

#[test]
fn recovery_without_score_or_null_score() {
    assert!(parse::parse_recovery(
        &json!({"sleep_id": "s", "created_at": "2026-12-01T06:00:00Z",
        "score_state": "PENDING_SCORE"})
    )
    .is_none());
    assert!(parse::parse_recovery(
        &json!({"sleep_id": "s", "created_at": "2026-12-01T06:00:00Z",
        "score_state": "SCORED", "score": null})
    )
    .is_none());
    // SCORED, user_calibrating, every field null: skipped, so it can't blank a good row.
    assert!(
        parse::parse_recovery(&json!({"sleep_id": "s", "score_state": "SCORED", "score": {}}))
            .is_none()
    );
}

#[test]
fn sleep_missing_stage_summary() {
    let v = sleep(
        "s1",
        "2026-11-30T22:00:00Z",
        "2026-12-01T06:00:00Z",
        "+01:00",
        Some(json!({"sleep_performance_percentage": 80})),
    );
    let (_, date, asleep, perf) = parse::parse_sleep(&v).unwrap();
    assert_eq!((date, asleep, perf), (d(12, 1), None, Some(80.0)));
    // nap omitted entirely (field required by spec) -> defaults to false
    let mut v2 = v.clone();
    v2.as_object_mut().unwrap().remove("nap");
    assert!(parse::parse_sleep(&v2).is_some());
}

#[test]
fn timezone_offsets() {
    let u = t("2026-12-01T20:00:00Z");
    assert_eq!(parse::local_date(u, Some("Z")), d(12, 1));
    assert_eq!(parse::local_date(u, Some("+05:30")), d(12, 2));
    // Non-TZD forms (not in the spec, but worth knowing what happens)
    println!("+0530 -> {}", parse::local_date(u, Some("+0530")));
    println!("+05 -> {}", parse::local_date(u, Some("+05")));
    println!("'' -> {}", parse::local_date(u, Some("")));
    println!("+14:00 -> {}", parse::local_date(u, Some("+14:00")));
}

// ---------- recovery date mapping ----------

/// Two non-nap sleeps waking the same local date: the second write (older, pages are newest first) wins.
#[tokio::test]
async fn two_main_sleeps_same_wake_date_overwrite() {
    let server = MockServer::start().await;
    body404(&server).await;
    mount(&server, "/v2/activity/workout", empty()).await;
    mount(&server, "/v2/recovery", empty()).await;
    mount(&server, "/v2/activity/sleep", json!({"records": [
        sleep("late", "2026-12-01T04:00:00Z", "2026-12-01T07:00:00Z", "+00:00", Some(stages(3.0 * 3600e3))),
        sleep("early", "2026-11-30T22:00:00Z", "2026-12-01T01:00:00Z", "+00:00", Some(stages(2.0 * 3600e3))),
    ], "next_token": null})).await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    let r = whoop::sync(&c, &store, &opts()).await.unwrap();
    let rec = store.recoveries(d(12, 1), d(12, 1)).await.unwrap();
    println!(
        "sleeps written {} -> sleep_s {:?}",
        r.sleeps, rec[0].recovery.sleep_s
    );
    assert_eq!(
        rec[0].recovery.sleep_s,
        Some(5.0 * 3600.0),
        "split night not summed"
    );
}

/// Fallback with no sleeps in the window: the offset carried from an earlier run is used.
#[tokio::test]
async fn recovery_fallback_uses_offset_from_earlier_run() {
    let server = MockServer::start().await;
    body404(&server).await;
    mount(&server, "/v2/activity/workout", empty()).await;
    mount(&server, "/v2/activity/sleep", empty()).await;
    // Woke 07:30 on Dec 2 in +10:00 -> created_at 2026-12-01T21:30Z
    mount(
        &server,
        "/v2/recovery",
        json!({"records": [recovery("gone", "2026-12-01T21:30:00Z", 66.0)],
        "next_token": null}),
    )
    .await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    store
        .set_setting(whoop::sync::OFFSET_SETTING, "+10:00")
        .await
        .unwrap();
    whoop::sync(&c, &store, &opts()).await.unwrap();
    let rec = store.recoveries(d(11, 1), d(12, 31)).await.unwrap();
    assert_eq!(rec[0].date_local, d(12, 2));
}

/// "most recent offset seen" is actually the oldest sleep's offset (pages are newest first).
#[tokio::test]
async fn fallback_offset_is_oldest_not_most_recent() {
    let server = MockServer::start().await;
    body404(&server).await;
    mount(&server, "/v2/activity/workout", empty()).await;
    mount(
        &server,
        "/v2/activity/sleep",
        json!({"records": [
        sleep("new", "2026-12-01T13:00:00Z", "2026-12-01T21:00:00Z", "+10:00", None), // just flew to Sydney
        sleep("old", "2026-11-26T06:00:00Z", "2026-11-26T14:00:00Z", "-08:00", None),
    ], "next_token": null}),
    )
    .await;
    mount(
        &server,
        "/v2/recovery",
        json!({"records": [recovery("missing", "2026-12-01T21:30:00Z", 66.0)],
        "next_token": null}),
    )
    .await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    store
        .set_setting(whoop::sync::OFFSET_SETTING, "+10:00")
        .await
        .unwrap();
    whoop::sync(&c, &store, &opts()).await.unwrap();
    let rec = store.recoveries(d(11, 1), d(12, 31)).await.unwrap();
    assert_eq!(
        rec[0].date_local,
        d(12, 2),
        "used the oldest sleep's -08:00 offset"
    );
}

/// Sleep in window 1 (straddles the boundary), recovery listed only in window 2 -> fallback path.
#[tokio::test]
async fn recovery_and_sleep_in_different_windows() {
    let server = MockServer::start().await;
    body404(&server).await;
    mount(&server, "/v2/activity/workout", empty()).await;
    let s = sleep(
        "s1",
        "2026-11-30T23:00:00Z",
        "2026-12-01T07:00:00Z",
        "-05:00",
        Some(stages(7.0 * 3600e3)),
    );
    // window 1 = [11-01, 12-01), window 2 = [12-01, 12-02T12)
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/sleep"))
        .and(query_param("start", "2026-11-01T00:00:00.000Z"))
        .respond_with(ok(json!({"records": [s], "next_token": null})))
        .mount(&server)
        .await;
    mount(&server, "/v2/activity/sleep", empty()).await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/recovery"))
        .and(query_param("start", "2026-12-01T00:00:00.000Z"))
        .respond_with(ok(
            json!({"records": [recovery("s1", "2026-12-01T12:10:00Z", 70.0)], "next_token": null}),
        ))
        .mount(&server)
        .await;
    mount(&server, "/v2/recovery", empty()).await;
    let c = client(&server, tokens("A"));
    let store = Store::open_in_memory().await.unwrap();
    let o = SyncOptions {
        backfill_from: t("2026-11-01T00:00:00Z"),
        now: t("2026-12-02T12:00:00Z"),
    };
    whoop::sync(&c, &store, &o).await.unwrap();
    let rec = store.recoveries(d(11, 1), d(12, 31)).await.unwrap();
    for r in &rec {
        println!(
            "{} sleep_s={:?} score={:?}",
            r.date_local, r.recovery.sleep_s, r.recovery.score
        );
    }
    assert_eq!(rec.len(), 1, "sleep and its recovery split over two days");
}

// ---------- auth / rate limit ----------

#[tokio::test]
async fn unauthorized_refresh_retry() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/oauth2/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "A2", "expires_in": 3600, "refresh_token": "R2", "token_type": "bearer"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(header("authorization", "Bearer A1"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/user/measurement/body"))
        .and(header("authorization", "Bearer A2"))
        .respond_with(ok(json!({"max_heart_rate": 190})))
        .mount(&server)
        .await;
    for p in ["/v2/activity/workout", "/v2/activity/sleep", "/v2/recovery"] {
        Mock::given(method("GET"))
            .and(path(format!("/developer{p}")))
            .and(header("authorization", "Bearer A2"))
            .respond_with(ok(empty()))
            .mount(&server)
            .await;
    }
    let toks = tokens("A1");
    let c = client(&server, toks.clone());
    let store = Store::open_in_memory().await.unwrap();
    whoop::sync(&c, &store, &opts()).await.unwrap();
    assert_eq!(
        toks.load("whoop")
            .unwrap()
            .unwrap()
            .refresh_token
            .as_deref(),
        Some("R2")
    );
    assert_eq!(
        store
            .get_setting(whoop::sync::MAX_HR_SETTING)
            .await
            .unwrap()
            .as_deref(),
        Some("190")
    );
}

#[tokio::test]
async fn refresh_rejected_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/oauth2/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let c = client(&server, tokens("A1"));
    let store = Store::open_in_memory().await.unwrap();
    let e = whoop::sync(&c, &store, &opts()).await.unwrap_err();
    println!("refresh rejected -> {e:?}");
}

/// Remaining hits the reserve on the first page: the run pauses before the next request.
#[tokio::test]
async fn reserve_pauses_before_429() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/user/measurement/body"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"max_heart_rate": 190}))
                .insert_header("X-RateLimit-Remaining", "2")
                .insert_header("X-RateLimit-Reset", "40"),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/workout"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    let c = client(&server, tokens("A1"));
    let store = Store::open_in_memory().await.unwrap();
    let r = whoop::sync(&c, &store, &opts()).await.unwrap();
    assert!(r.paused_until.is_some());
}

/// 429 with no headers at all -> 60 s default pause.
#[tokio::test]
async fn bare_429_defaults_to_60s() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;
    let c = client(&server, tokens("A1"));
    let store = Store::open_in_memory().await.unwrap();
    let before = Utc::now();
    let r = whoop::sync(&c, &store, &opts()).await.unwrap();
    let u = r.paused_until.unwrap();
    assert!(u >= before + Duration::seconds(59) && u <= Utc::now() + Duration::seconds(61));
}

#[test]
fn non_training_activities_are_not_ingested() {
    let mut w = workout("sauna1", true);
    w["sport_name"] = json!("Sauna");
    assert!(parse::parse_workout(&w).is_none());
    w["sport_name"] = json!("ice-bath");
    assert!(parse::parse_workout(&w).is_none());
    w["sport_name"] = json!("running");
    assert!(parse::parse_workout(&w).is_some());
}
