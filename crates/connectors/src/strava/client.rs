//! Rate-limit-aware Strava HTTP client.

use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::model::{StreamSet, Zones};
use super::parse::STREAM_KEYS;
use super::rate::{next_quarter_hour, RateState};
use crate::error::{excerpt, ConnectorError, Result};
use crate::oauth::Auth;

pub const API_BASE: &str = "https://www.strava.com/api/v3";
/// Activities per list page. Strava's default is 30; larger pages save requests.
pub const PER_PAGE: u32 = 100;

pub struct StravaClient {
    http: reqwest::Client,
    auth: Arc<Auth>,
    base: String,
    rate: Mutex<RateState>,
}

impl StravaClient {
    pub fn new(http: reqwest::Client, auth: Arc<Auth>, base: impl Into<String>) -> StravaClient {
        StravaClient {
            http,
            auth,
            base: base.into(),
            rate: Mutex::new(RateState::default()),
        }
    }

    pub fn auth(&self) -> &Auth {
        &self.auth
    }

    pub fn rate_state(&self) -> RateState {
        *self.rate_lock()
    }

    fn rate_lock(&self) -> std::sync::MutexGuard<'_, RateState> {
        match self.rate.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    /// GET returning the body, or `Ok(None)` on 404. Handles rate limits and a single 401 refresh.
    async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Option<T>> {
        if let Some(until) = self.rate_lock().blocked_until(Utc::now()) {
            return Err(ConnectorError::RateLimited(until));
        }
        let url = format!("{}{}", self.base, path);
        let mut token = self.auth.access_token().await?;
        for attempt in 0..2 {
            let resp = self
                .http
                .get(&url)
                .bearer_auth(&token)
                .query(query)
                .send()
                .await?;
            let now = Utc::now();
            self.rate_lock().update(resp.headers(), now);
            match resp.status() {
                s if s.is_success() => {
                    let text = resp.text().await?;
                    return Ok(Some(serde_json::from_str(&text)?));
                }
                StatusCode::NOT_FOUND => return Ok(None),
                StatusCode::TOO_MANY_REQUESTS => {
                    let until = self
                        .rate_lock()
                        .blocked_until(now)
                        .unwrap_or(next_quarter_hour(now));
                    tracing::warn!(%until, "Strava rate limit hit");
                    return Err(ConnectorError::RateLimited(until));
                }
                StatusCode::UNAUTHORIZED if attempt == 0 => {
                    token = self.auth.force_refresh(&token).await?;
                }
                StatusCode::UNAUTHORIZED => return Err(ConnectorError::Unauthorized),
                s => {
                    let body = resp.text().await.unwrap_or_default();
                    return Err(ConnectorError::Status {
                        provider: "strava",
                        status: s.as_u16(),
                        body: excerpt(&body),
                    });
                }
            }
        }
        Err(ConnectorError::Unauthorized)
    }

    /// `GET /athlete/activities` for `[after, before)`, one page (1-based).
    pub async fn list_activities(
        &self,
        after: DateTime<Utc>,
        before: DateTime<Utc>,
        page: u32,
    ) -> Result<Vec<Value>> {
        let q = [
            ("after", after.timestamp().to_string()),
            ("before", before.timestamp().to_string()),
            ("page", page.to_string()),
            ("per_page", PER_PAGE.to_string()),
        ];
        Ok(self
            .get("/athlete/activities", &q)
            .await?
            .unwrap_or_default())
    }

    /// `GET /athlete/zones`.
    pub async fn zones(&self) -> Result<Option<Zones>> {
        self.get("/athlete/zones", &[]).await
    }

    /// `GET /activities/{id}/streams`; `None` if the activity has no streams (manual entries).
    pub async fn streams(&self, id: &str) -> Result<Option<StreamSet>> {
        let q = [
            ("keys", STREAM_KEYS.to_string()),
            ("key_by_type", "true".to_string()),
        ];
        self.get(&format!("/activities/{id}/streams"), &q).await
    }
}
