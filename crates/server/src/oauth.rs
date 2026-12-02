//! `GET /oauth/callback/{provider}` — receives the authorization code for a pending `connect()`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use tokio::sync::oneshot;

use crate::ServerState;

/// What the provider sent back to the redirect URI.
#[derive(Debug, Clone, PartialEq)]
pub struct OAuthCallback {
    pub provider: String,
    pub code: Option<String>,
    pub scope: Option<String>,
    pub error: Option<String>,
}

/// Pending OAuth flows, keyed by `state`.
#[derive(Clone, Default)]
pub struct OAuthWaiters(Arc<Mutex<HashMap<String, oneshot::Sender<OAuthCallback>>>>);

impl OAuthWaiters {
    /// Register a flow; the receiver resolves when the browser hits the callback with this `state`.
    pub fn register(&self, state: &str) -> oneshot::Receiver<OAuthCallback> {
        let (tx, rx) = oneshot::channel();
        self.lock().insert(state.to_string(), tx);
        rx
    }

    pub fn cancel(&self, state: &str) {
        self.lock().remove(state);
    }

    fn complete(&self, state: &str, cb: OAuthCallback) -> bool {
        match self.lock().remove(state) {
            Some(tx) => tx.send(cb).is_ok(),
            None => false,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, oneshot::Sender<OAuthCallback>>> {
        match self.0.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    scope: Option<String>,
    error: Option<String>,
}

pub fn router(state: ServerState) -> Router {
    Router::new()
        .route("/oauth/callback/{provider}", get(callback))
        .with_state(state)
}

fn page(status: StatusCode, title: &str, msg: &str) -> Response {
    let html = format!(
        "<!doctype html><meta charset=utf-8><title>Baseline</title>\
         <body style=\"font-family:-apple-system,system-ui;background:#0b0d12;color:#e6e8ef;display:grid;place-items:center;height:100vh;margin:0\">\
         <div style=\"text-align:center\"><h2 style=\"color:#5eead4\">{title}</h2><p>{msg}</p></div>"
    );
    (status, Html(html)).into_response()
}

async fn callback(
    State(state): State<ServerState>,
    Path(provider): Path<String>,
    Query(q): Query<CallbackQuery>,
) -> Response {
    let Some(st) = q.state.as_deref() else {
        return page(
            StatusCode::BAD_REQUEST,
            "Missing state",
            "Start the connection again from Baseline.",
        );
    };
    let failed = q.error.is_some() || q.code.is_none();
    let cb = OAuthCallback {
        provider: provider.clone(),
        code: q.code,
        scope: q.scope,
        error: q.error,
    };
    if !state.oauth.complete(st, cb) {
        return page(
            StatusCode::BAD_REQUEST,
            "Link expired",
            "This sign-in isn't pending any more. Start again from Baseline.",
        );
    }
    if failed {
        page(
            StatusCode::OK,
            "Not connected",
            "Access was not granted. You can close this tab.",
        )
    } else {
        page(
            StatusCode::OK,
            "Connected",
            &format!("{provider} is connected to Baseline. You can close this tab."),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{body_string, state};
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    async fn delivers_code_to_waiter_once() {
        let (s, _rx) = state("t").await;
        let rx = s.oauth.register("abcd1234");
        let app = router(s.clone());
        let uri = "/oauth/callback/strava?state=abcd1234&code=XYZ&scope=read,activity:read_all";
        let r = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert!(body_string(r).await.contains("Connected"));
        let cb = rx.await.unwrap();
        assert_eq!(cb.provider, "strava");
        assert_eq!(cb.code.as_deref(), Some("XYZ"));
        // Replaying the same state fails.
        let r = app
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn denied_and_unknown_state() {
        let (s, _rx) = state("t").await;
        let rx = s.oauth.register("s1");
        let app = router(s.clone());
        let r = app
            .clone()
            .oneshot(
                Request::get("/oauth/callback/whoop?state=s1&error=access_denied")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(body_string(r).await.contains("Not connected"));
        assert_eq!(rx.await.unwrap().error.as_deref(), Some("access_denied"));
        let r = app
            .oneshot(
                Request::get("/oauth/callback/whoop?code=x")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    }
}
