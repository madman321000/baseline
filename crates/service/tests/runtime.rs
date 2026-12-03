//! Runtime: WHOOP sync + re-merge against wiremock, and the OAuth connect flow through the real
//! callback server.
#![allow(clippy::unwrap_used)]

use std::sync::{Arc, RwLock};
use std::time::Duration as StdDuration;

use baseline_connectors::oauth::{TokenSet, TokenStore};
use baseline_server::oauth::OAuthWaiters;
use baseline_server::ServerState;
use baseline_service::secrets::{MemorySecrets, SecretTokens, Secrets};
use baseline_service::settings::Settings;
use baseline_service::{Endpoints, Provider, Runtime};
use baseline_store::Store;
use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn t(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn fixture(name: &str) -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/whoop")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .set_body_json(body)
        .insert_header("X-RateLimit-Remaining", "90")
        .insert_header("X-RateLimit-Reset", "30")
}

async fn runtime(server: &MockServer) -> (Runtime, Arc<MemorySecrets>) {
    let secrets = Arc::new(MemorySecrets::default());
    let endpoints = Endpoints {
        strava_api: format!("{}/api/v3", server.uri()),
        whoop_api: format!("{}/developer", server.uri()),
        strava_token: format!("{}/oauth/token", server.uri()),
        whoop_token: format!("{}/oauth/oauth2/token", server.uri()),
    };
    let rt = Runtime::new(
        Store::open_in_memory().await.unwrap(),
        secrets.clone(),
        endpoints,
    )
    .await
    .unwrap();
    (rt, secrets)
}

async fn configure(rt: &Runtime, p: Provider) {
    let s = rt.settings();
    rt.save_settings(Settings {
        strava_client_id: "sid".into(),
        whoop_client_id: "wid".into(),
        ..s
    })
    .await
    .unwrap();
    rt.set_client_secret(p, " secret ").unwrap();
}

#[tokio::test]
async fn whoop_sync_writes_merges_and_reports_status() {
    let server = MockServer::start().await;
    for (p, f) in [
        ("/developer/v2/activity/sleep", "sleeps.synthetic.json"),
        ("/developer/v2/recovery", "recoveries.synthetic.json"),
        ("/developer/v2/user/measurement/body", "body.synthetic.json"),
    ] {
        Mock::given(method("GET"))
            .and(path(p))
            .respond_with(ok(fixture(f)))
            .mount(&server)
            .await;
    }
    let mut workouts = fixture("workouts.page1.synthetic.json");
    workouts["next_token"] = Value::Null;
    Mock::given(method("GET"))
        .and(path("/developer/v2/activity/workout"))
        .respond_with(ok(workouts))
        .mount(&server)
        .await;
    let (rt, secrets) = runtime(&server).await;
    let now = t("2026-12-02T12:00:00Z");

    // Not set up / not connected: nothing happens.
    assert_eq!(rt.sync(Provider::Whoop, now).await.unwrap(), None);
    configure(&rt, Provider::Whoop).await;
    assert_eq!(rt.sync(Provider::Whoop, now).await.unwrap(), None);
    assert!(!rt.connection(Provider::Whoop).unwrap().connected);

    SecretTokens(secrets.clone())
        .save(
            "whoop",
            &TokenSet {
                access_token: "A".into(),
                refresh_token: Some("R".into()),
                expires_at: Utc::now() + Duration::hours(1),
                scope: None,
            },
        )
        .unwrap();
    let c = rt.connection(Provider::Whoop).unwrap();
    assert!(c.connected && c.has_client_secret);
    assert_eq!(c.redirect_uri, "http://127.0.0.1:8766/oauth/callback/whoop");
    assert_eq!(
        secrets.get("whoop.client_secret").unwrap().as_deref(),
        Some("secret")
    );

    let out = rt.sync(Provider::Whoop, now).await.unwrap().unwrap();
    assert!(out.records > 0);
    let merge = out.merge.unwrap();
    assert!(merge.activities > 0, "{merge:?}");
    let acts = rt
        .store
        .activities_between(t("2026-01-01T00:00:00Z"), now)
        .await
        .unwrap();
    assert_eq!(acts.len(), merge.activities);
    assert!(acts.iter().all(|a| a.activity.trimp.is_some()));
    let st = rt.status(Provider::Whoop);
    assert_eq!(
        (st.last_success, st.last_error, st.syncing),
        (Some(now), None, false)
    );
}

#[tokio::test]
async fn whoop_401_after_refresh_marks_reconnect() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/oauth/oauth2/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"})))
        .mount(&server)
        .await;
    let (rt, secrets) = runtime(&server).await;
    configure(&rt, Provider::Whoop).await;
    SecretTokens(secrets)
        .save(
            "whoop",
            &TokenSet {
                access_token: "A".into(),
                refresh_token: Some("R".into()),
                expires_at: Utc::now() + Duration::hours(1),
                scope: None,
            },
        )
        .unwrap();
    assert!(rt.sync(Provider::Whoop, Utc::now()).await.is_err());
    let st = rt.status(Provider::Whoop);
    assert!(st.last_error.is_some() && !st.syncing);
}

struct Flow {
    rt: Runtime,
    waiters: OAuthWaiters,
    callback: String,
    _server: MockServer,
    _running: baseline_server::RunningServer,
}

async fn flow(p: Provider) -> Flow {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains("code=THECODE"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "A1", "refresh_token": "R1", "expires_in": 21600,
            "expires_at": (Utc::now() + Duration::hours(6)).timestamp(), "token_type": "Bearer"
        })))
        .mount(&server)
        .await;
    let (rt, _) = runtime(&server).await;
    configure(&rt, p).await;
    let waiters = OAuthWaiters::default();
    let (tx, _rx) = tokio::sync::mpsc::channel(4);
    let running = baseline_server::start(
        ServerState {
            store: rt.store.clone(),
            hae_token: Arc::new(RwLock::new("tok".into())),
            events: tx,
            oauth: waiters.clone(),
        },
        0,
        0,
    )
    .await
    .unwrap();
    let callback = format!("http://{}/oauth/callback/{}", running.oauth_addr, p.id());
    Flow {
        rt,
        waiters,
        callback,
        _server: server,
        _running: running,
    }
}

/// An `open` that plays the browser: follows the authorize URL's state to our callback.
fn browser(callback: String, extra: &'static str) -> impl FnOnce(&str) -> Result<(), String> {
    move |url: &str| {
        let u = url::Url::parse(url).unwrap();
        let state = u
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1
            .to_string();
        tokio::spawn(async move {
            let _ = reqwest::get(format!("{callback}?state={state}{extra}")).await;
        });
        Ok(())
    }
}

#[tokio::test]
async fn connect_flow_exchanges_code() {
    let f = flow(Provider::Whoop).await;
    let c =
        f.rt.connect(
            Provider::Whoop,
            &f.waiters,
            browser(f.callback.clone(), "&code=THECODE"),
            StdDuration::from_secs(10),
        )
        .await
        .unwrap();
    assert!(c.connected);
}

#[tokio::test]
async fn strava_connect_requires_activity_read_all() {
    let f = flow(Provider::Strava).await;
    let err =
        f.rt.connect(
            Provider::Strava,
            &f.waiters,
            browser(
                f.callback.clone(),
                "&code=THECODE&scope=read,profile:read_all",
            ),
            StdDuration::from_secs(10),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("private activities"), "{err}");
    assert!(!f.rt.connection(Provider::Strava).unwrap().connected);
    let c =
        f.rt.connect(
            Provider::Strava,
            &f.waiters,
            browser(
                f.callback.clone(),
                "&code=THECODE&scope=read,activity:read_all,profile:read_all",
            ),
            StdDuration::from_secs(10),
        )
        .await
        .unwrap();
    assert!(c.connected);
}

#[tokio::test]
async fn connect_denied_timeout_and_unconfigured() {
    let f = flow(Provider::Whoop).await;
    let err =
        f.rt.connect(
            Provider::Whoop,
            &f.waiters,
            browser(f.callback.clone(), "&error=access_denied"),
            StdDuration::from_secs(10),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("refused"), "{err}");
    let err =
        f.rt.connect(
            Provider::Whoop,
            &f.waiters,
            |_: &str| Ok(()),
            StdDuration::from_millis(100),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("timed out"), "{err}");
    f.rt.set_client_secret(Provider::Strava, "").unwrap();
    let err =
        f.rt.connect(
            Provider::Strava,
            &f.waiters,
            |_: &str| Ok(()),
            StdDuration::from_millis(100),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not set up"), "{err}");
}

/// Verifier (M7): a connect that supersedes an earlier one for the same provider must stay
/// cancellable. The superseded call's cleanup removes `pending[p]` unconditionally, i.e. the new
/// call's state, so `cancel_connect` then does nothing and the new call waits for its timeout.
#[tokio::test]
async fn verify_m7_cancel_after_superseded_connect() {
    let f = flow(Provider::Whoop).await;
    let rt = Arc::new(f.rt);
    let w = f.waiters.clone();
    let (rt1, w1) = (rt.clone(), w.clone());
    let first = tokio::spawn(async move {
        rt1.connect(
            Provider::Whoop,
            &w1,
            |_: &str| Ok(()),
            StdDuration::from_secs(30),
        )
        .await
    });
    tokio::time::sleep(StdDuration::from_millis(100)).await;
    let (rt2, w2) = (rt.clone(), w.clone());
    let second = tokio::spawn(async move {
        rt2.connect(
            Provider::Whoop,
            &w2,
            |_: &str| Ok(()),
            StdDuration::from_secs(3),
        )
        .await
    });
    let e1 = first.await.unwrap().unwrap_err();
    assert!(e1.to_string().contains("cancelled"), "{e1}");
    rt.cancel_connect(Provider::Whoop, &w);
    let e2 = second.await.unwrap().unwrap_err();
    assert!(e2.to_string().contains("cancelled"), "{e2}");
}
