//! OAuth 2 authorization-code flow shared by Strava and WHOOP, and an access-token cache that refreshes
//! under a lock (WHOOP invalidates the old pair on refresh, so refreshes must never race).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::{excerpt, ConnectorError, Result};

/// Static OAuth settings for one provider. `client_secret` comes from the Keychain at runtime.
/// `Debug` redacts the secret.
#[derive(Clone)]
pub struct OAuthConfig {
    pub provider: &'static str,
    pub authorize_url: String,
    pub token_url: String,
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
    pub scopes: Vec<String>,
    /// Strava joins scopes with ",", WHOOP with " ".
    pub scope_sep: &'static str,
    /// Extra fixed query params for the authorize URL (e.g. Strava's `approval_prompt=auto`).
    pub extra_authorize_params: Vec<(String, String)>,
}

/// Persisted token pair. `Debug` redacts the tokens.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenSet {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: DateTime<Utc>,
    pub scope: Option<String>,
}

impl std::fmt::Debug for TokenSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenSet")
            .field("access_token", &"<redacted>")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("expires_at", &self.expires_at)
            .field("scope", &self.scope)
            .finish()
    }
}

impl std::fmt::Debug for OAuthConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthConfig")
            .field("provider", &self.provider)
            .field("authorize_url", &self.authorize_url)
            .field("token_url", &self.token_url)
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("redirect_uri", &self.redirect_uri)
            .field("scopes", &self.scopes)
            .finish_non_exhaustive()
    }
}

impl TokenSet {
    /// True if the access token expires within `margin`.
    pub fn expires_within(&self, now: DateTime<Utc>, margin: Duration) -> bool {
        self.expires_at <= now + margin
    }
}

/// Where tokens are kept: the macOS Keychain in the app, memory in tests.
pub trait TokenStore: Send + Sync {
    fn load(&self, provider: &str) -> Result<Option<TokenSet>>;
    fn save(&self, provider: &str, tokens: &TokenSet) -> Result<()>;
    fn delete(&self, provider: &str) -> Result<()>;
}

/// In-memory [`TokenStore`] (tests, dev sandbox).
#[derive(Default, Clone)]
pub struct MemoryTokenStore(Arc<Mutex<HashMap<String, TokenSet>>>);

impl MemoryTokenStore {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, TokenSet>> {
        match self.0.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }
}

impl TokenStore for MemoryTokenStore {
    fn load(&self, provider: &str) -> Result<Option<TokenSet>> {
        Ok(self.map().get(provider).cloned())
    }
    fn save(&self, provider: &str, tokens: &TokenSet) -> Result<()> {
        self.map().insert(provider.to_string(), tokens.clone());
        Ok(())
    }
    fn delete(&self, provider: &str) -> Result<()> {
        self.map().remove(provider);
        Ok(())
    }
}

/// The browser URL that starts the flow.
pub fn authorize_url(cfg: &OAuthConfig, state: &str) -> Result<Url> {
    let mut u = Url::parse(&cfg.authorize_url)?;
    {
        let mut q = u.query_pairs_mut();
        q.append_pair("client_id", &cfg.client_id)
            .append_pair("redirect_uri", &cfg.redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", &cfg.scopes.join(cfg.scope_sep))
            .append_pair("state", state);
        for (k, v) in &cfg.extra_authorize_params {
            q.append_pair(k, v);
        }
    }
    Ok(u)
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    /// Strava: absolute epoch seconds.
    expires_at: Option<i64>,
    /// Both: lifetime in seconds.
    expires_in: Option<i64>,
    scope: Option<String>,
}

impl TokenResponse {
    fn into_set(self, now: DateTime<Utc>, previous_refresh: Option<String>) -> TokenSet {
        let expires_at = self
            .expires_at
            .and_then(|e| Utc.timestamp_opt(e, 0).single())
            .or_else(|| self.expires_in.map(|s| now + Duration::seconds(s)))
            // Unknown lifetime: assume short, so we refresh early rather than fail.
            .unwrap_or(now + Duration::minutes(30));
        TokenSet {
            access_token: self.access_token,
            // Keep the old refresh token if the provider didn't rotate it.
            refresh_token: self.refresh_token.or(previous_refresh),
            expires_at,
            scope: self.scope,
        }
    }
}

async fn token_request(
    http: &reqwest::Client,
    cfg: &OAuthConfig,
    form: &[(&str, &str)],
    previous_refresh: Option<String>,
) -> Result<TokenSet> {
    let resp = http.post(&cfg.token_url).form(form).send().await?;
    let status = resp.status();
    let body = resp.text().await?;
    if status.as_u16() == 400 || status.as_u16() == 401 {
        tracing::warn!(provider = cfg.provider, %status, "token endpoint rejected the grant");
        return Err(ConnectorError::Unauthorized);
    }
    if !status.is_success() {
        return Err(ConnectorError::Status {
            provider: cfg.provider,
            status: status.as_u16(),
            body: excerpt(&body),
        });
    }
    let t: TokenResponse = serde_json::from_str(&body)?;
    Ok(t.into_set(Utc::now(), previous_refresh))
}

/// Exchange an authorization code for tokens.
pub async fn exchange_code(
    http: &reqwest::Client,
    cfg: &OAuthConfig,
    code: &str,
) -> Result<TokenSet> {
    token_request(
        http,
        cfg,
        &[
            ("client_id", &cfg.client_id),
            ("client_secret", &cfg.client_secret),
            ("code", code),
            ("grant_type", "authorization_code"),
            ("redirect_uri", &cfg.redirect_uri),
        ],
        None,
    )
    .await
}

/// Use a refresh token. The provider may rotate it; the returned set always holds the one to keep.
pub async fn refresh(
    http: &reqwest::Client,
    cfg: &OAuthConfig,
    refresh_token: &str,
) -> Result<TokenSet> {
    let scope = cfg.scopes.join(cfg.scope_sep);
    let mut form = vec![
        ("client_id", cfg.client_id.as_str()),
        ("client_secret", cfg.client_secret.as_str()),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
    ];
    if cfg.provider == "whoop" {
        // WHOOP requires `scope=offline` on refresh to get a new refresh token.
        form.push(("scope", "offline"));
    } else if !scope.is_empty() && cfg.provider != "strava" {
        form.push(("scope", &scope));
    }
    token_request(http, cfg, &form, Some(refresh_token.to_string())).await
}

/// Refresh this long before expiry.
pub const REFRESH_MARGIN_S: i64 = 120;

/// Hands out a valid access token, refreshing (once, under a lock) when it is about to expire.
pub struct Auth {
    http: reqwest::Client,
    cfg: OAuthConfig,
    store: Arc<dyn TokenStore>,
    lock: tokio::sync::Mutex<()>,
}

impl Auth {
    pub fn new(http: reqwest::Client, cfg: OAuthConfig, store: Arc<dyn TokenStore>) -> Auth {
        Auth {
            http,
            cfg,
            store,
            lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn config(&self) -> &OAuthConfig {
        &self.cfg
    }

    pub fn is_connected(&self) -> Result<bool> {
        Ok(self.store.load(self.cfg.provider)?.is_some())
    }

    /// Complete a flow: exchange `code` and persist the tokens.
    pub async fn connect(&self, code: &str) -> Result<TokenSet> {
        let _g = self.lock.lock().await;
        let t = exchange_code(&self.http, &self.cfg, code).await?;
        self.store.save(self.cfg.provider, &t)?;
        Ok(t)
    }

    pub fn disconnect(&self) -> Result<()> {
        self.store.delete(self.cfg.provider)
    }

    /// A token valid for at least [`REFRESH_MARGIN_S`].
    pub async fn access_token(&self) -> Result<String> {
        self.token(false).await
    }

    /// After a 401 on a token we believed valid: refresh regardless of expiry.
    pub async fn force_refresh(&self, rejected: &str) -> Result<String> {
        let _g = self.lock.lock().await;
        let t = self
            .store
            .load(self.cfg.provider)?
            .ok_or(ConnectorError::NotConnected)?;
        if t.access_token != rejected {
            // Someone else already refreshed while we waited.
            return Ok(t.access_token);
        }
        self.do_refresh(t).await
    }

    async fn token(&self, force: bool) -> Result<String> {
        let _g = self.lock.lock().await;
        let t = self
            .store
            .load(self.cfg.provider)?
            .ok_or(ConnectorError::NotConnected)?;
        if !force && !t.expires_within(Utc::now(), Duration::seconds(REFRESH_MARGIN_S)) {
            return Ok(t.access_token);
        }
        self.do_refresh(t).await
    }

    async fn do_refresh(&self, t: TokenSet) -> Result<String> {
        let rt = t
            .refresh_token
            .as_deref()
            .ok_or(ConnectorError::Unauthorized)?;
        let new = refresh(&self.http, &self.cfg, rt).await?;
        // Persist before use: with rotating refresh tokens the old one is now dead.
        self.store.save(self.cfg.provider, &new)?;
        tracing::info!(provider = self.cfg.provider, "access token refreshed");
        Ok(new.access_token)
    }
}

/// Random 8-character state (WHOOP requires exactly 8; fine for Strava too).
pub fn new_state() -> String {
    use rand::distributions::Alphanumeric;
    use rand::Rng;
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(8)
        .map(char::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    pub(crate) fn cfg(server: &str, provider: &'static str) -> OAuthConfig {
        OAuthConfig {
            provider,
            authorize_url: format!("{server}/oauth/authorize"),
            token_url: format!("{server}/oauth/token"),
            client_id: "123".into(),
            client_secret: "shh".into(),
            redirect_uri: "http://127.0.0.1:8766/oauth/callback/strava".into(),
            scopes: vec!["read".into(), "activity:read_all".into()],
            scope_sep: ",",
            extra_authorize_params: vec![("approval_prompt".into(), "auto".into())],
        }
    }

    #[test]
    fn authorize_url_has_params() {
        let u = authorize_url(&cfg("https://x.test", "strava"), "abcd1234").unwrap();
        let q: HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(q["scope"], "read,activity:read_all");
        assert_eq!(q["state"], "abcd1234");
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["approval_prompt"], "auto");
        assert_eq!(new_state().len(), 8);
    }

    #[tokio::test]
    async fn refreshes_once_and_persists_rotated_token() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/oauth/token"))
            .and(body_string_contains("grant_type=refresh_token"))
            .and(body_string_contains("refresh_token=old-r"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "new-a", "refresh_token": "new-r", "expires_in": 3600
            })))
            .expect(1)
            .mount(&server)
            .await;
        let store = Arc::new(MemoryTokenStore::default());
        store
            .save(
                "strava",
                &TokenSet {
                    access_token: "old-a".into(),
                    refresh_token: Some("old-r".into()),
                    expires_at: Utc::now() + Duration::seconds(30),
                    scope: None,
                },
            )
            .unwrap();
        let auth = Arc::new(Auth::new(
            reqwest::Client::new(),
            cfg(&server.uri(), "strava"),
            store.clone(),
        ));
        // Concurrent callers: only one refresh hits the server.
        let (a, b) = tokio::join!(auth.access_token(), auth.access_token());
        assert_eq!(a.unwrap(), "new-a");
        assert_eq!(b.unwrap(), "new-a");
        let saved = store.load("strava").unwrap().unwrap();
        assert_eq!(saved.refresh_token.as_deref(), Some("new-r"));
        // A 401 on the old token after someone refreshed doesn't refresh again.
        assert_eq!(auth.force_refresh("old-a").await.unwrap(), "new-a");
    }

    #[tokio::test]
    async fn rejected_grant_is_unauthorized() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/oauth/token"))
            .respond_with(
                ResponseTemplate::new(400).set_body_string("{\"message\":\"Bad Request\"}"),
            )
            .mount(&server)
            .await;
        let r = exchange_code(
            &reqwest::Client::new(),
            &cfg(&server.uri(), "strava"),
            "bad",
        )
        .await;
        assert!(matches!(r, Err(ConnectorError::Unauthorized)));
    }

    #[test]
    fn strava_expires_at_wins_and_refresh_kept() {
        let now = Utc.timestamp_opt(1_000, 0).unwrap();
        let t = TokenResponse {
            access_token: "a".into(),
            refresh_token: None,
            expires_at: Some(5_000),
            expires_in: Some(10),
            scope: None,
        }
        .into_set(now, Some("keep".into()));
        assert_eq!(t.expires_at.timestamp(), 5_000);
        assert_eq!(t.refresh_token.as_deref(), Some("keep"));
    }

    #[test]
    fn debug_redacts_secrets() {
        let t = TokenSet {
            access_token: "ACCESS-SECRET".into(),
            refresh_token: Some("REFRESH-SECRET".into()),
            expires_at: Utc::now(),
            scope: None,
        };
        let cfg = crate::strava::oauth_config("id", "CLIENT-SECRET", "http://x");
        let out = format!("{t:?} {cfg:?}");
        for secret in ["ACCESS-SECRET", "REFRESH-SECRET", "CLIENT-SECRET"] {
            assert!(!out.contains(secret), "{out}");
        }
    }
}
