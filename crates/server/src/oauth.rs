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

/// Providers with a callback route (and their display names); anything else is 404.
pub const PROVIDERS: [(&str, &str); 2] = [("strava", "Strava"), ("whoop", "WHOOP")];

type Pending = HashMap<String, (&'static str, oneshot::Sender<OAuthCallback>)>;

/// Pending OAuth flows, keyed by `state`, each bound to the provider it was started for.
#[derive(Clone, Default)]
pub struct OAuthWaiters(Arc<Mutex<Pending>>);

impl OAuthWaiters {
    /// Register a flow; the receiver resolves when the browser hits `provider`'s callback with this
    /// `state`. Callers must time out (the user may never finish in the browser) and then
    /// [`OAuthWaiters::cancel`].
    pub fn register(
        &self,
        provider: &'static str,
        state: &str,
    ) -> oneshot::Receiver<OAuthCallback> {
        let (tx, rx) = oneshot::channel();
        self.lock().insert(state.to_string(), (provider, tx));
        rx
    }

    pub fn cancel(&self, state: &str) {
        self.lock().remove(state);
    }

    /// Deliver to the waiter for `state`, only if it was started for the same provider.
    fn complete(&self, state: &str, cb: OAuthCallback) -> bool {
        let mut map = self.lock();
        if !matches!(map.get(state), Some((p, _)) if *p == cb.provider) {
            return false;
        }
        match map.remove(state) {
            Some((_, tx)) => tx.send(cb).is_ok(),
            None => false,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Pending> {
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

/// Only fixed strings are interpolated (never request data), so no escaping is needed.
fn page(status: StatusCode, title: &'static str, msg: &str) -> Response {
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
    let Some(&(provider, name)) = PROVIDERS.iter().find(|(p, _)| *p == provider) else {
        return page(
            StatusCode::NOT_FOUND,
            "Unknown provider",
            "This link isn't for Baseline.",
        );
    };
    let Some(st) = q.state.as_deref() else {
        return page(
            StatusCode::BAD_REQUEST,
            "Missing state",
            "Start the connection again from Baseline.",
        );
    };
    let failed = q.error.is_some() || q.code.is_none();
    let cb = OAuthCallback {
        provider: provider.to_string(),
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
            &format!("{name} is connected to Baseline. You can close this tab."),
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
        let rx = s.oauth.register("strava", "abcd1234");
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
        let rx = s.oauth.register("whoop", "s1");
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

    #[tokio::test]
    async fn provider_allowlisted_and_bound_to_state() {
        let (s, _rx) = state("t").await;
        let mut rx = s.oauth.register("strava", "s2");
        let app = router(s.clone());
        let get = |uri: &str| Request::get(uri).body(Body::empty()).unwrap();
        let r = app
            .clone()
            .oneshot(get("/oauth/callback/%3Cimg%20src%3Dx%3E?state=s2&code=x"))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        assert!(!body_string(r).await.contains("<img"));
        // WHOOP's callback can't complete Strava's flow.
        let r = app
            .clone()
            .oneshot(get("/oauth/callback/whoop?state=s2&code=x"))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
        assert!(rx.try_recv().is_err());
        let r = app
            .oneshot(get("/oauth/callback/strava?state=s2&code=x"))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(rx.await.unwrap().code.as_deref(), Some("x"));
    }
}
