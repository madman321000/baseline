//! `POST /hae/ingest` — Health Auto Export receiver.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use baseline_connectors::hae::{parse_export_with, HaeParsed, ParseOptions};
use baseline_core::model::Source;
use baseline_store::IngestLogEntry;
use chrono::{DateTime, Utc};
use serde_json::json;
use tokio::sync::Semaphore;

use crate::{ct_eq, ServerEvent, ServerState, MAX_BODY_BYTES, TOKEN_HEADER};

/// Stream kind under which a HAE workout's HR samples are stored (gzip JSON `[(t_s, bpm)]`).
pub const HR_SAMPLES_STREAM: &str = "hr_samples";
/// Requests processed at once; more get 503 (HAE retries). Bounds memory: each may buffer a large body.
pub const MAX_CONCURRENT_INGESTS: usize = 2;

#[derive(Clone)]
struct Gate {
    state: ServerState,
    slots: Arc<Semaphore>,
}

pub fn router(state: ServerState) -> Router {
    let gate = Gate {
        state: state.clone(),
        slots: Arc::new(Semaphore::new(MAX_CONCURRENT_INGESTS)),
    };
    Router::new()
        .route(
            "/hae/ingest",
            // The token is checked before the body is read, so unauthenticated clients on the LAN
            // can't make us buffer large bodies.
            post(ingest).route_layer(middleware::from_fn_with_state(gate, guard)),
        )
        .route("/health", get(|| async { "ok" }))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(state)
}

fn authorized(state: &ServerState, headers: &HeaderMap) -> bool {
    let Some(got) = headers.get(TOKEN_HEADER).map(|v| v.as_bytes()) else {
        return false;
    };
    let expected = match state.hae_token.read() {
        Ok(t) => t.clone(),
        Err(p) => p.into_inner().clone(),
    };
    !expected.is_empty() && ct_eq(got, expected.as_bytes())
}

async fn guard(State(g): State<Gate>, req: Request, next: Next) -> Response {
    if !authorized(&g.state, req.headers()) {
        tracing::warn!("HAE ingest rejected: missing or wrong {TOKEN_HEADER}");
        return err(
            StatusCode::UNAUTHORIZED,
            format!("missing or wrong {TOKEN_HEADER} header"),
        );
    }
    let declared = req
        .headers()
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    if declared.is_some_and(|n| n > MAX_BODY_BYTES) {
        return err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload too large; enable Batch Requests in HAE",
        );
    }
    let Ok(_permit) = g.slots.try_acquire() else {
        return err(StatusCode::SERVICE_UNAVAILABLE, "busy; retry shortly");
    };
    next.run(req).await
}

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "ok": false, "error": msg.into() }))).into_response()
}

/// HAE's "Since Last Sync" range sends partial days with Summarize on; per-day totals would then be
/// replaced by partial sums. Warn (we can't tell partial from complete summarized days).
fn settings_warning(headers: &HeaderMap) -> Option<String> {
    let period = headers.get("automation-period")?.to_str().ok()?;
    period.to_ascii_lowercase().contains("since").then(|| {
        "automation date range looks like 'Since Last Sync': use 'Default' or 'Previous 7 Days' so each \
         summarized day arrives complete"
            .to_string()
    })
}

/// Setting key mirroring HAE's "Summarize Data" toggle: `"on"` (default) or `"off"`.
pub const SUMMARIZE_SETTING: &str = "hae.summarize";

async fn summarize_setting(state: &ServerState) -> bool {
    match state.store.get_setting(SUMMARIZE_SETTING).await {
        Ok(v) => !v.is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "off" | "false" | "0" | "no"
            )
        }),
        Err(e) => {
            tracing::warn!("reading {SUMMARIZE_SETTING}: {e}");
            true
        }
    }
}

async fn ingest(State(state): State<ServerState>, headers: HeaderMap, body: Bytes) -> Response {
    let bytes = body.len() as i64;
    let received_at = Utc::now();
    let warning = settings_warning(&headers);
    let opts = ParseOptions {
        summarized: summarize_setting(&state).await,
    };
    // Parsing a large historical export is CPU-bound: keep it off the async workers.
    let parsed = match tokio::task::spawn_blocking(move || parse_export_with(&body, opts)).await {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => {
            log(
                &state,
                received_at,
                bytes,
                0,
                0,
                "error",
                Some(e.to_string()),
            )
            .await;
            return err(StatusCode::BAD_REQUEST, e.to_string());
        }
        Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    if let Err(e) = store_parsed(&state, &parsed).await {
        tracing::error!("HAE ingest store error: {e}");
        log(
            &state,
            received_at,
            bytes,
            0,
            0,
            "error",
            Some("database write failed".into()),
        )
        .await;
        return err(StatusCode::INTERNAL_SERVER_ERROR, "could not store data");
    }
    let (metrics, workouts) = (parsed.points.len(), parsed.workouts.len());
    let mut notes: Vec<String> = Vec::new();
    if !parsed.unsummarized.is_empty() {
        tracing::warn!(
            metrics = ?parsed.unsummarized,
            "HAE sent individual readings while Summarize Data is set on in Baseline; \
             match the setting to HAE's toggle"
        );
    }
    if parsed.bad_points > 0 {
        notes.push(format!(
            "{} unparseable or impossible points",
            parsed.bad_points
        ));
    }
    if !parsed.skipped_metrics.is_empty() {
        notes.push(format!(
            "skipped metrics: {}",
            parsed.skipped_metrics.join(", ")
        ));
    }
    notes.extend(parsed.skipped_workouts.iter().cloned());
    notes.extend(warning.iter().cloned());
    let detail = (!notes.is_empty()).then(|| notes.join("; "));
    log(
        &state,
        received_at,
        bytes,
        metrics as i64,
        workouts as i64,
        "ok",
        detail,
    )
    .await;
    let event = ServerEvent::HaeIngested {
        window: parsed.window(),
        metrics,
        workouts,
    };
    if state.events.try_send(event).is_err() {
        tracing::warn!("app event queue full; merge recompute will catch up on next sync");
    }
    tracing::info!(metrics, workouts, bytes, "HAE payload ingested");
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "metrics": metrics,
            "workouts": workouts,
            "bad_points": parsed.bad_points,
            "skipped_metrics": parsed.skipped_metrics,
            "skipped_workouts": parsed.skipped_workouts,
            "unsummarized": parsed.unsummarized,
            "warning": warning,
        })),
    )
        .into_response()
}

/// Metric samples are stored individually and their days recomputed; workouts and their HR samples
/// are written together. A re-sent workout without HR samples keeps the samples stored earlier
/// (HR detail never downgrades, as for every source).
async fn store_parsed(state: &ServerState, p: &HaeParsed) -> baseline_store::Result<()> {
    state.store.upsert_metric_points(&p.points).await?;
    for w in &p.workouts {
        let stream = (!w.hr_samples.is_empty()).then_some((HR_SAMPLES_STREAM, &w.hr_samples));
        state
            .store
            .upsert_raw_activity_with_stream(&w.raw, &w.payload_json, stream)
            .await?;
    }
    Ok(())
}

async fn log(
    state: &ServerState,
    received_at: DateTime<Utc>,
    bytes: i64,
    metrics: i64,
    workouts: i64,
    status: &str,
    detail: Option<String>,
) {
    let e = IngestLogEntry {
        received_at,
        bytes,
        metrics,
        workouts,
        status: status.into(),
        detail,
    };
    if let Err(e) = state.store.log_ingest(Source::AppleHealth, &e).await {
        tracing::warn!("could not write ingest log: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{body_string, state};
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    fn fixture(name: &str) -> Vec<u8> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/hae")
            .join(name);
        std::fs::read(p).unwrap()
    }

    fn req(token: Option<&str>, body: Vec<u8>) -> Request<Body> {
        let mut b = Request::post("/hae/ingest").header("content-type", "application/json");
        if let Some(t) = token {
            b = b.header("X-Baseline-Token", t);
        }
        b.body(Body::from(body)).unwrap()
    }

    #[tokio::test]
    async fn rejects_missing_or_wrong_token() {
        let (s, _rx) = state("secret").await;
        let app = router(s.clone());
        let r = app
            .clone()
            .oneshot(req(None, b"{}".to_vec()))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        let r = app
            .clone()
            .oneshot(req(Some("nope"), b"{}".to_vec()))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        // An empty configured token never authorizes.
        let (s2, _rx2) = state("").await;
        let r = router(s2)
            .oneshot(req(Some(""), b"{}".to_vec()))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        assert!(s
            .store
            .last_ingest(Source::AppleHealth)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn bad_json_is_400_and_logged() {
        let (s, _rx) = state("secret").await;
        let r = router(s.clone())
            .oneshot(req(Some("secret"), b"not json".to_vec()))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            s.store
                .last_ingest(Source::AppleHealth)
                .await
                .unwrap()
                .unwrap()
                .status,
            "error"
        );
    }

    #[tokio::test]
    async fn ingests_fixtures_idempotently() {
        let (s, mut rx) = state("secret").await;
        let app = router(s.clone());
        for _ in 0..2 {
            for f in ["metrics.synthetic.json", "workouts.synthetic.json"] {
                let r = app
                    .clone()
                    .oneshot(req(Some("secret"), fixture(f)))
                    .await
                    .unwrap();
                assert_eq!(r.status(), StatusCode::OK);
                let body = body_string(r).await;
                assert!(body.contains("\"ok\":true"), "{body}");
            }
        }
        // Re-sending the same payloads doesn't duplicate anything.
        let from = "2026-11-29T00:00:00Z".parse().unwrap();
        let to = "2026-12-03T00:00:00Z".parse().unwrap();
        let raws = s.store.raw_activities_between(from, to).await.unwrap();
        assert_eq!(raws.len(), 4);
        let d = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let kcal = s
            .store
            .daily_metrics("dietary_energy_kcal", d, d)
            .await
            .unwrap();
        assert_eq!(kcal.len(), 1);
        assert_eq!(kcal[0].source_app, "MacroFactor");
        // HR samples of the Apple Watch run are kept for zone computation.
        let watch = raws
            .iter()
            .find(|r| {
                r.raw.source_app.as_deref() == Some("Apple Watch")
                    && r.raw.sport_raw == "Outdoor Run"
            })
            .unwrap();
        let samples: Option<Vec<(f64, f64)>> = s
            .store
            .get_stream_json(watch.id, HR_SAMPLES_STREAM)
            .await
            .unwrap();
        assert_eq!(samples.map(|v| v.len()), Some(46));
        // Events carry a window.
        let ev = rx.recv().await.unwrap();
        let ServerEvent::HaeIngested {
            window, metrics, ..
        } = ev;
        assert!(metrics > 0 && window.is_some());
        let last = s
            .store
            .last_ingest(Source::AppleHealth)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(last.status, "ok");
        assert!(last.detail.unwrap().contains("1 unparseable"));
    }

    fn steps(date: &str, qty: f64) -> Vec<u8> {
        format!(
            r#"{{"data":{{"metrics":[{{"name":"step_count","units":"count","data":[{{"date":"{date}","qty":{qty},"source":"iPhone"}}]}}]}}}}"#
        )
        .into_bytes()
    }

    #[tokio::test]
    async fn samples_of_one_day_across_requests_add_up() {
        let (s, _rx) = state("secret").await;
        let app = router(s.clone());
        for body in [
            steps("2026-12-01 08:00:00 -0800", 1000.0),
            steps("2026-12-01 14:00:00 -0800", 500.0),
        ] {
            let r = app
                .clone()
                .oneshot(req(Some("secret"), body))
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
        }
        // Re-sending the first sample doesn't double count.
        app.clone()
            .oneshot(req(
                Some("secret"),
                steps("2026-12-01 08:00:00 -0800", 1000.0),
            ))
            .await
            .unwrap();
        let d = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let v = s.store.daily_metrics("steps", d, d).await.unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].value, 1500.0);
    }

    #[tokio::test]
    async fn since_last_sync_warns() {
        let (s, _rx) = state("secret").await;
        let mut r = req(Some("secret"), steps("2026-12-01 00:00:00 -0800", 1.0));
        r.headers_mut()
            .insert("automation-period", "Since Last Sync".parse().unwrap());
        let body = body_string(router(s).oneshot(r).await.unwrap()).await;
        assert!(body.contains("Since Last Sync"), "{body}");
    }

    #[tokio::test]
    async fn token_rotation_applies_immediately() {
        let (s, _rx) = state("old").await;
        let app = router(s.clone());
        *s.hae_token.write().unwrap() = "new".into();
        let r = app
            .clone()
            .oneshot(req(Some("old"), br#"{"data":{}}"#.to_vec()))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        let r = app
            .oneshot(req(Some("new"), br#"{"data":{}}"#.to_vec()))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }

    async fn steps_on(s: &ServerState, d: u32) -> Vec<f64> {
        let d = chrono::NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        s.store
            .daily_metrics("steps", d, d)
            .await
            .unwrap()
            .iter()
            .map(|m| m.value)
            .collect()
    }

    #[tokio::test]
    async fn resent_sample_in_another_zone_moves_day() {
        let (s, _rx) = state("secret").await;
        let app = router(s.clone());
        // Same instant, first in -08:00 (Dec 1, 23:30) then in +00:00 (Dec 2, 07:30).
        for body in [
            steps("2026-12-01 23:30:00 -0800", 400.0),
            steps("2026-12-02 07:30:00 +0000", 400.0),
        ] {
            assert_eq!(
                app.clone()
                    .oneshot(req(Some("secret"), body))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::OK
            );
        }
        assert_eq!(steps_on(&s, 1).await, Vec::<f64>::new(), "old day emptied");
        assert_eq!(steps_on(&s, 2).await, vec![400.0]);
    }

    #[tokio::test]
    async fn summaries_and_readings_never_add_up() {
        let (s, _rx) = state("secret").await;
        let app = router(s.clone());
        let send = |b: Vec<u8>| app.clone().oneshot(req(Some("secret"), b));
        send(steps("2026-12-01 00:00:00 -0800", 1500.0))
            .await
            .unwrap(); // Summarize on
        assert_eq!(steps_on(&s, 1).await, vec![1500.0]);
        send(steps("2026-12-01 08:00:00 -0800", 1000.0))
            .await
            .unwrap(); // readings replace the summary
        send(steps("2026-12-01 14:00:00 -0800", 500.0))
            .await
            .unwrap();
        assert_eq!(steps_on(&s, 1).await, vec![1500.0]);
        send(steps("2026-12-01 00:00:00 -0800", 1600.0))
            .await
            .unwrap(); // a summary replaces readings
        assert_eq!(steps_on(&s, 1).await, vec![1600.0]);
    }

    #[tokio::test]
    async fn summarized_sleep_reexport_replaces_night() {
        let (s, _rx) = state("secret").await;
        let app = router(s.clone());
        let night = |start: &str, h: f64| {
            format!(
                r#"{{"data":{{"metrics":[{{"name":"sleep_analysis","units":"hr","data":[{{"date":"2026-12-02 00:00:00 -0800","totalSleep":{h},"sleepStart":"{start}","sleepEnd":"2026-12-02 06:30:00 -0800","source":"Apple Watch"}}]}}]}}}}"#
            )
            .into_bytes()
        };
        app.clone()
            .oneshot(req(Some("secret"), night("2026-12-01 23:10:00 -0800", 7.0)))
            .await
            .unwrap();
        app.clone()
            .oneshot(req(Some("secret"), night("2026-12-01 22:55:00 -0800", 7.2)))
            .await
            .unwrap();
        let d = chrono::NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let v = s.store.daily_metrics("sleep_s", d, d).await.unwrap();
        assert_eq!(v.len(), 1);
        assert!((v[0].value - 7.2 * 3600.0).abs() < 1e-6, "{}", v[0].value);
    }

    #[tokio::test]
    async fn oversized_declared_body_is_413_before_reading() {
        let (s, _rx) = state("secret").await;
        let mut r = req(Some("secret"), b"{}".to_vec());
        r.headers_mut().insert(
            "content-length",
            (MAX_BODY_BYTES + 1).to_string().parse().unwrap(),
        );
        let resp = router(s).oneshot(r).await.unwrap();
        assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn summary_resent_in_another_zone_replaces_day() {
        let (s, _rx) = state("secret").await;
        let app = router(s.clone());
        let send = |b: Vec<u8>| app.clone().oneshot(req(Some("secret"), b));
        send(steps("2026-12-01 00:00:00 -0800", 9000.0))
            .await
            .unwrap();
        send(steps("2026-12-01 00:00:00 +0100", 9000.0))
            .await
            .unwrap();
        assert_eq!(steps_on(&s, 1).await, vec![9000.0]);

        let night = |date: &str, start: &str, end: &str| {
            format!(
                r#"{{"data":{{"metrics":[{{"name":"sleep_analysis","units":"hr","data":[{{"date":"{date}","totalSleep":7.0,"sleepStart":"{start}","sleepEnd":"{end}","source":"Apple Watch"}}]}}]}}}}"#
            )
            .into_bytes()
        };
        send(night(
            "2026-12-02 00:00:00 -0800",
            "2026-12-01 23:10:00 -0800",
            "2026-12-02 06:30:00 -0800",
        ))
        .await
        .unwrap();
        send(night(
            "2026-12-02 00:00:00 +0100",
            "2026-12-02 08:10:00 +0100",
            "2026-12-02 15:30:00 +0100",
        ))
        .await
        .unwrap();
        let d = chrono::NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let v = s.store.daily_metrics("sleep_s", d, d).await.unwrap();
        assert_eq!(v.len(), 1);
        assert!((v[0].value - 7.0 * 3600.0).abs() < 1e-6, "{}", v[0].value);
    }

    #[tokio::test]
    async fn summarize_off_keeps_midnight_bucket_as_reading() {
        let (s, _rx) = state("secret").await;
        s.store.set_setting(SUMMARIZE_SETTING, "off").await.unwrap();
        let app = router(s.clone());
        let send = |b: Vec<u8>| app.clone().oneshot(req(Some("secret"), b));
        send(steps("2026-12-02 08:00:00 -0800", 1000.0))
            .await
            .unwrap();
        send(steps("2026-12-02 14:00:00 -0800", 500.0))
            .await
            .unwrap();
        send(steps("2026-12-02 00:00:00 -0800", 12.0))
            .await
            .unwrap();
        assert_eq!(steps_on(&s, 2).await, vec![1512.0]);
    }

    #[tokio::test]
    async fn summarize_setting_off_is_parsed_leniently() {
        for v in [" Off", "OFF", "false", "0", "no"] {
            let (s, _rx) = state("secret").await;
            s.store.set_setting(SUMMARIZE_SETTING, v).await.unwrap();
            assert!(!summarize_setting(&s).await, "{v:?}");
        }
        let (s, _rx) = state("secret").await;
        assert!(summarize_setting(&s).await, "default on");
    }
}
