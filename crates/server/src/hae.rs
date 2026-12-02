//! `POST /hae/ingest` — Health Auto Export receiver.

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use baseline_connectors::hae::{parse_export, HaeParsed};
use baseline_core::model::Source;
use baseline_store::IngestLogEntry;
use chrono::{DateTime, Duration, NaiveTime, Utc};
use serde_json::json;

use crate::{ct_eq, ServerEvent, ServerState, MAX_BODY_BYTES, TOKEN_HEADER};

/// Stream kind under which a HAE workout's HR samples are stored (gzip JSON `[(t_s, bpm)]`).
pub const HR_SAMPLES_STREAM: &str = "hr_samples";

pub fn router(state: ServerState) -> Router {
    Router::new()
        .route("/hae/ingest", post(ingest))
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

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "ok": false, "error": msg.into() }))).into_response()
}

async fn ingest(State(state): State<ServerState>, headers: HeaderMap, body: Bytes) -> Response {
    if !authorized(&state, &headers) {
        tracing::warn!("HAE ingest rejected: missing or wrong {TOKEN_HEADER}");
        return err(
            StatusCode::UNAUTHORIZED,
            format!("missing or wrong {TOKEN_HEADER} header"),
        );
    }
    let bytes = body.len() as i64;
    let received_at = Utc::now();
    // Parsing a large historical export is CPU-bound: keep it off the async workers.
    let parsed = match tokio::task::spawn_blocking(move || parse_export(&body)).await {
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
    match store_parsed(&state, &parsed).await {
        Ok(()) => {}
        Err(e) => {
            tracing::error!("HAE ingest store error: {e}");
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
            return err(StatusCode::INTERNAL_SERVER_ERROR, "could not store data");
        }
    }
    let (metrics, workouts) = (parsed.daily.len(), parsed.workouts.len());
    let detail = (parsed.bad_points > 0 || !parsed.skipped_metrics.is_empty()).then(|| {
        format!(
            "{} unparseable points; skipped metrics: {}",
            parsed.bad_points,
            parsed.skipped_metrics.join(", ")
        )
    });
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
        window: window(&parsed),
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
        })),
    )
        .into_response()
}

async fn store_parsed(state: &ServerState, p: &HaeParsed) -> baseline_store::Result<()> {
    state.store.upsert_daily_metrics(&p.daily).await?;
    for w in &p.workouts {
        let id = state
            .store
            .upsert_raw_activity(&w.raw, &w.payload_json)
            .await?;
        if !w.hr_samples.is_empty() {
            state
                .store
                .put_stream_json(id, HR_SAMPLES_STREAM, &w.hr_samples)
                .await?;
        }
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

/// UTC window covering every workout and every daily-metric date (dates widened by a day each side,
/// since a local day can straddle two UTC days).
fn window(p: &HaeParsed) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let mut lo: Option<DateTime<Utc>> = None;
    let mut hi: Option<DateTime<Utc>> = None;
    let mut add = |a: DateTime<Utc>, b: DateTime<Utc>| {
        lo = Some(lo.map_or(a, |x| x.min(a)));
        hi = Some(hi.map_or(b, |x| x.max(b)));
    };
    for w in &p.workouts {
        add(w.raw.start_utc, w.raw.end_utc);
    }
    for m in &p.daily {
        let midnight = m.date_local.and_time(NaiveTime::MIN).and_utc();
        add(midnight - Duration::days(1), midnight + Duration::days(2));
    }
    lo.zip(hi)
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
}
