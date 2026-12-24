//! Sync orchestration: one [`Runtime`] owns the store, settings, OAuth clients and per-provider sync
//! status. The app wraps it in Tauri commands; the scheduler calls [`Runtime::sync`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration as StdDuration;

use baseline_connectors::oauth::{authorize_url, new_state, Auth, OAuthConfig};
use baseline_connectors::{strava, whoop, ConnectorError};
use baseline_core::model::Source;
use baseline_server::oauth::OAuthWaiters;
use baseline_store::{MergeReport, MergeSettings, Store};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::dashboard::hr_params;
use crate::secrets::{client_secret_account, SecretTokens, Secrets};
use crate::settings::{self, Settings};
use crate::{Result, ServiceError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Strava,
    Whoop,
}

impl Provider {
    pub const ALL: [Provider; 2] = [Provider::Strava, Provider::Whoop];
    pub fn id(self) -> &'static str {
        match self {
            Provider::Strava => strava::PROVIDER,
            Provider::Whoop => whoop::PROVIDER,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Provider::Strava => "Strava",
            Provider::Whoop => "WHOOP",
        }
    }
    pub fn source(self) -> Source {
        match self {
            Provider::Strava => Source::Strava,
            Provider::Whoop => Source::Whoop,
        }
    }
}

/// API and token endpoints (overridable for tests).
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub strava_api: String,
    pub whoop_api: String,
    pub strava_token: String,
    pub whoop_token: String,
}

impl Default for Endpoints {
    fn default() -> Endpoints {
        Endpoints {
            strava_api: strava::client::API_BASE.into(),
            whoop_api: whoop::client::API_BASE.into(),
            strava_token: strava::TOKEN_URL.into(),
            whoop_token: whoop::TOKEN_URL.into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct SyncStatus {
    pub syncing: bool,
    #[cfg_attr(feature = "ts", ts(type = "string | null"))]
    pub last_attempt: Option<DateTime<Utc>>,
    #[cfg_attr(feature = "ts", ts(type = "string | null"))]
    pub last_success: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    /// Rate limited until this time; the scheduler skips the provider until then.
    #[cfg_attr(feature = "ts", ts(type = "string | null"))]
    pub paused_until: Option<DateTime<Utc>>,
    /// The connection must be redone (refresh token rejected or scope missing).
    pub needs_reconnect: bool,
    /// Records written by the last run.
    pub last_count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Connection {
    pub provider: Provider,
    pub name: String,
    pub client_id: String,
    pub has_client_secret: bool,
    pub connected: bool,
    pub redirect_uri: String,
    pub status: SyncStatus,
}

/// What one sync run changed (for the UI's refresh and for logs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncOutcome {
    pub records: usize,
    pub merge: Option<MergeReport>,
    pub paused_until: Option<DateTime<Utc>>,
}

pub struct Runtime {
    pub store: Store,
    http: reqwest::Client,
    secrets: Arc<dyn Secrets>,
    endpoints: Endpoints,
    settings: RwLock<Settings>,
    auths: Mutex<HashMap<Provider, Arc<Auth>>>,
    status: Mutex<HashMap<Provider, SyncStatus>>,
    pending: Mutex<HashMap<Provider, String>>,
    /// One sync or recompute at a time (they write the same canonical rows).
    pub(crate) work: tokio::sync::Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match m.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// Max stream fetches per Strava run (each is one read request).
pub const MAX_STREAMS_PER_RUN: usize = 40;

impl Runtime {
    pub async fn new(
        store: Store,
        secrets: Arc<dyn Secrets>,
        endpoints: Endpoints,
    ) -> Result<Runtime> {
        let settings = settings::load(&store).await?;
        let http = reqwest::Client::builder()
            .user_agent(concat!("Baseline/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(StdDuration::from_secs(15))
            .timeout(StdDuration::from_secs(60))
            .build()
            .map_err(ConnectorError::Http)?;
        Ok(Runtime {
            store,
            http,
            secrets,
            endpoints,
            settings: RwLock::new(settings),
            auths: Mutex::default(),
            status: Mutex::default(),
            pending: Mutex::default(),
            work: tokio::sync::Mutex::new(()),
        })
    }

    pub fn settings(&self) -> Settings {
        match self.settings.read() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }

    pub fn secrets(&self) -> &dyn Secrets {
        self.secrets.as_ref()
    }

    /// Validate and persist. Changes to time zone or HR settings rebuild every automatic activity
    /// (their date and TRIMP depend on them). Returns the saved settings.
    pub async fn save_settings(&self, new: Settings) -> Result<Settings> {
        let new = new.validate()?;
        let old = self.settings();
        settings::save(&self.store, &new).await?;
        match self.settings.write() {
            Ok(mut g) => *g = new.clone(),
            Err(p) => *p.into_inner() = new.clone(),
        }
        if old.strava_client_id != new.strava_client_id
            || old.whoop_client_id != new.whoop_client_id
            || old.oauth_port != new.oauth_port
        {
            lock(&self.auths).clear();
        }
        if (old.timezone, old.hr_max, old.hr_rest, old.sex)
            != (new.timezone.clone(), new.hr_max, new.hr_rest, new.sex)
        {
            self.recompute_all().await?;
        }
        Ok(new)
    }

    pub fn redirect_uri(&self, p: Provider) -> String {
        format!(
            "http://127.0.0.1:{}/oauth/callback/{}",
            self.settings().oauth_port,
            p.id()
        )
    }

    fn config(&self, p: Provider) -> Result<Option<OAuthConfig>> {
        let s = self.settings();
        let id = match p {
            Provider::Strava => s.strava_client_id,
            Provider::Whoop => s.whoop_client_id,
        };
        let Some(secret) = self.secrets.get(&client_secret_account(p.id()))? else {
            return Ok(None);
        };
        if id.is_empty() || secret.is_empty() {
            return Ok(None);
        }
        let redirect = self.redirect_uri(p);
        Ok(Some(match p {
            Provider::Strava => OAuthConfig {
                token_url: self.endpoints.strava_token.clone(),
                ..strava::oauth_config(&id, &secret, &redirect)
            },
            Provider::Whoop => OAuthConfig {
                token_url: self.endpoints.whoop_token.clone(),
                ..whoop::oauth_config(&id, &secret, &redirect)
            },
        }))
    }

    /// The provider's OAuth client, or `None` until a client ID and secret are set.
    pub fn auth(&self, p: Provider) -> Result<Option<Arc<Auth>>> {
        if let Some(a) = lock(&self.auths).get(&p) {
            return Ok(Some(a.clone()));
        }
        let Some(cfg) = self.config(p)? else {
            return Ok(None);
        };
        let a = Arc::new(Auth::new(
            self.http.clone(),
            cfg,
            Arc::new(SecretTokens(self.secrets.clone())),
        ));
        lock(&self.auths).insert(p, a.clone());
        Ok(Some(a))
    }

    /// Store the OAuth client secret (Keychain); an empty string removes it.
    pub fn set_client_secret(&self, p: Provider, secret: &str) -> Result<()> {
        let acct = client_secret_account(p.id());
        let secret = secret.trim();
        if secret.is_empty() {
            self.secrets.delete(&acct)?;
        } else {
            self.secrets.set(&acct, secret)?;
        }
        lock(&self.auths).remove(&p);
        Ok(())
    }

    pub fn status(&self, p: Provider) -> SyncStatus {
        lock(&self.status).get(&p).cloned().unwrap_or_default()
    }

    fn update_status(&self, p: Provider, f: impl FnOnce(&mut SyncStatus)) {
        f(lock(&self.status).entry(p).or_default());
    }

    pub fn connection(&self, p: Provider) -> Result<Connection> {
        let s = self.settings();
        let auth = self.auth(p)?;
        Ok(Connection {
            provider: p,
            name: p.name().into(),
            client_id: match p {
                Provider::Strava => s.strava_client_id,
                Provider::Whoop => s.whoop_client_id,
            },
            has_client_secret: self.secrets.get(&client_secret_account(p.id()))?.is_some(),
            connected: match auth {
                Some(a) => a.is_connected()?,
                None => false,
            },
            redirect_uri: self.redirect_uri(p),
            status: self.status(p),
        })
    }

    /// Run the OAuth flow: `open` gets the authorize URL (open it in the browser); waits up to
    /// `timeout` for the callback, which the server delivers through `waiters`.
    pub async fn connect(
        &self,
        p: Provider,
        waiters: &OAuthWaiters,
        open: impl FnOnce(&str) -> std::result::Result<(), String>,
        timeout: StdDuration,
    ) -> Result<Connection> {
        let auth = self.auth(p)?.ok_or(ServiceError::NotConfigured(p.name()))?;
        let state = new_state();
        if let Some(old) = lock(&self.pending).insert(p, state.clone()) {
            waiters.cancel(&old);
        }
        let rx = waiters.register(p.id(), &state);
        let url = authorize_url(auth.config(), &state)?;
        let done = |s: &Runtime| {
            // Only clear our own entry: a newer connect for the same provider may have replaced it.
            let mut pending = lock(&s.pending);
            if pending.get(&p) == Some(&state) {
                pending.remove(&p);
            }
            drop(pending);
            waiters.cancel(&state);
        };
        if let Err(e) = open(url.as_str()) {
            done(self);
            return Err(ServiceError::Connect(
                p.name(),
                format!("could not open the browser: {e}"),
            ));
        }
        let cb = match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(cb)) => cb,
            Ok(Err(_)) => {
                done(self);
                return Err(ServiceError::Connect(p.name(), "cancelled".into()));
            }
            Err(_) => {
                done(self);
                return Err(ServiceError::Connect(
                    p.name(),
                    "timed out waiting for the browser".into(),
                ));
            }
        };
        done(self);
        if let Some(e) = cb.error {
            return Err(ServiceError::Connect(
                p.name(),
                format!("authorization refused ({e})"),
            ));
        }
        let code = cb
            .code
            .ok_or_else(|| ServiceError::Connect(p.name(), "no code in callback".into()))?;
        if p == Provider::Strava {
            let granted = cb.scope.unwrap_or_default();
            if !granted.split(',').any(|s| s.trim() == "activity:read_all") {
                return Err(ServiceError::Connect(
                    p.name(),
                    "tick “View data about your private activities” so all activities can be read"
                        .into(),
                ));
            }
        }
        auth.connect(&code).await?;
        self.update_status(p, |s| {
            s.needs_reconnect = false;
            s.last_error = None;
        });
        self.connection(p)
    }

    /// Abort a pending [`Runtime::connect`].
    pub fn cancel_connect(&self, p: Provider, waiters: &OAuthWaiters) {
        if let Some(state) = lock(&self.pending).remove(&p) {
            waiters.cancel(&state);
        }
    }

    /// Forget tokens. Data already synced stays.
    pub fn disconnect(&self, p: Provider) -> Result<()> {
        if let Some(a) = self.auth(p)? {
            a.disconnect()?;
        } else {
            SecretTokens(self.secrets.clone())
                .0
                .delete(&format!("{}.tokens", p.id()))?;
        }
        self.update_status(p, |s| *s = SyncStatus::default());
        Ok(())
    }

    async fn merge_settings(&self, today: chrono::NaiveDate) -> Result<MergeSettings> {
        let s = self.settings();
        Ok(MergeSettings {
            tz: s.tz(),
            hr: hr_params(&self.store, &s, today).await?,
        })
    }

    fn today(&self, now: DateTime<Utc>) -> chrono::NaiveDate {
        now.with_timezone(&self.settings().tz()).date_naive()
    }

    /// Re-merge activities over `[from, to]` (padded by the store).
    pub async fn recompute(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<MergeReport> {
        let _g = self.work.lock().await;
        let ms = self.merge_settings(self.today(now)).await?;
        Ok(self.store.recompute_merges(from, to, &ms).await?)
    }

    /// Rebuild every automatic activity.
    pub async fn recompute_all(&self) -> Result<MergeReport> {
        let from = DateTime::<Utc>::from_timestamp(0, 0).unwrap_or_default();
        let now = Utc::now();
        self.recompute(from, now + Duration::days(2), now).await
    }

    /// Manually merge activities (and unlinked records) into one locked activity; one record alone
    /// becomes its own locked activity ("keep separate").
    pub async fn merge_activities(&self, ids: &[i64], records: &[i64]) -> Result<i64> {
        let _g = self.work.lock().await;
        let ms = self.merge_settings(self.today(Utc::now())).await?;
        Ok(self.store.merge_activities(ids, records, &ms).await?)
    }

    /// Split an activity into one locked activity per source record.
    pub async fn unmerge_activity(&self, id: i64) -> Result<Vec<i64>> {
        let _g = self.work.lock().await;
        let ms = self.merge_settings(self.today(Utc::now())).await?;
        Ok(self.store.unmerge_activity(id, &ms).await?)
    }

    /// Drop a manual edit and let automatic merging rebuild the records.
    pub async fn reset_activity(&self, id: i64) -> Result<MergeReport> {
        let _g = self.work.lock().await;
        let ms = self.merge_settings(self.today(Utc::now())).await?;
        Ok(self.store.reset_activity(id, &ms).await?)
    }

    /// One sync run for `p`. Returns `Ok(None)` when not set up, not connected, or paused.
    pub async fn sync(&self, p: Provider, now: DateTime<Utc>) -> Result<Option<SyncOutcome>> {
        if self.status(p).paused_until.is_some_and(|t| t > now) {
            return Ok(None);
        }
        let Some(auth) = self.auth(p)? else {
            return Ok(None);
        };
        if !auth.is_connected()? {
            return Ok(None);
        }
        let _g = self.work.lock().await;
        self.update_status(p, |s| {
            s.syncing = true;
            s.last_attempt = Some(now);
        });
        let res = self.sync_inner(p, auth, now).await;
        self.update_status(p, |s| {
            s.syncing = false;
            match &res {
                Ok(o) => {
                    s.last_error = None;
                    s.paused_until = o.paused_until;
                    s.last_count = u32::try_from(o.records).unwrap_or(u32::MAX);
                    if o.paused_until.is_none() {
                        s.last_success = Some(now);
                    }
                }
                Err(e) => {
                    s.last_error = Some(e.to_string());
                    s.needs_reconnect =
                        matches!(e, ServiceError::Connector(ConnectorError::Unauthorized));
                }
            }
        });
        if let Err(e) = &res {
            tracing::warn!(provider = p.id(), "sync failed: {e}");
        }
        res.map(Some)
    }

    async fn sync_inner(
        &self,
        p: Provider,
        auth: Arc<Auth>,
        now: DateTime<Utc>,
    ) -> Result<SyncOutcome> {
        let s = self.settings();
        let backfill_from = now - Duration::days(i64::from(s.backfill_days));
        let (records, mut window, paused_until) = match p {
            Provider::Strava => {
                let c = strava::client::StravaClient::new(
                    self.http.clone(),
                    auth,
                    self.endpoints.strava_api.clone(),
                );
                let r = strava::sync::sync(
                    &c,
                    &self.store,
                    &strava::sync::SyncOptions {
                        backfill_from,
                        now,
                        max_streams: MAX_STREAMS_PER_RUN,
                        zones: None,
                    },
                )
                .await?;
                let mut w = r.window;
                for id in &r.zone_updated {
                    if let Some(row) = self.store.raw_activity(*id).await? {
                        let (a, b) = (row.raw.start_utc, row.raw.end_utc);
                        w = Some(w.map_or((a, b), |(lo, hi)| (lo.min(a), hi.max(b))));
                    }
                }
                (r.activities + r.streams, w, r.paused_until)
            }
            Provider::Whoop => {
                let c = whoop::client::WhoopClient::new(
                    self.http.clone(),
                    auth,
                    self.endpoints.whoop_api.clone(),
                );
                let r = whoop::sync::sync(
                    &c,
                    &self.store,
                    &whoop::sync::SyncOptions { backfill_from, now },
                )
                .await?;
                (
                    r.workouts + r.sleeps + r.recoveries,
                    r.window,
                    r.paused_until,
                )
            }
        };
        let merge = match window.take() {
            Some((a, b)) => {
                let ms = self.merge_settings(self.today(now)).await?;
                Some(self.store.recompute_merges(a, b, &ms).await?)
            }
            None => None,
        };
        Ok(SyncOutcome {
            records,
            merge,
            paused_until,
        })
    }
}
