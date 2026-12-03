//! Rate-limit-aware WHOOP HTTP client (100 requests/min, 10,000/day by default).

use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Utc};
use reqwest::header::HeaderMap;
use reqwest::StatusCode;
use serde::de::DeserializeOwned;

use super::model::{BodyMeasurement, Page};
use crate::error::{excerpt, ConnectorError, Result};
use crate::oauth::Auth;

pub const API_BASE: &str = "https://api.prod.whoop.com/developer";
/// WHOOP's maximum page size.
pub const PAGE_LIMIT: u32 = 25;
/// Requests kept in reserve in the current window.
pub const RESERVE: u32 = 2;

/// From `X-RateLimit-Remaining` (for the window closest to its limit) and `X-RateLimit-Reset` (seconds).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RateState {
    pub remaining: Option<u32>,
    pub reset_at: Option<DateTime<Utc>>,
}

impl RateState {
    pub fn update(&mut self, h: &HeaderMap, now: DateTime<Utc>) {
        let num = |k: &str| h.get(k)?.to_str().ok()?.trim().parse::<u32>().ok();
        if let (Some(rem), Some(reset)) = (num("x-ratelimit-remaining"), num("x-ratelimit-reset")) {
            self.remaining = Some(rem);
            self.reset_at = Some(now + Duration::seconds(reset as i64));
        }
    }

    pub fn blocked_until(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match (self.remaining, self.reset_at) {
            (Some(rem), Some(reset)) if rem <= RESERVE && reset > now => Some(reset),
            _ => None,
        }
    }
}

pub struct WhoopClient {
    http: reqwest::Client,
    auth: Arc<Auth>,
    base: String,
    rate: Mutex<RateState>,
}

impl WhoopClient {
    pub fn new(http: reqwest::Client, auth: Arc<Auth>, base: impl Into<String>) -> WhoopClient {
        WhoopClient {
            http,
            auth,
            base: base.into(),
            rate: Mutex::new(RateState::default()),
        }
    }

    pub fn auth(&self) -> &Auth {
        &self.auth
    }

    fn rate_lock(&self) -> std::sync::MutexGuard<'_, RateState> {
        match self.rate.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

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
                        .reset_at
                        .filter(|t| *t > now)
                        .unwrap_or(now + Duration::seconds(60));
                    tracing::warn!(%until, "WHOOP rate limit hit");
                    return Err(ConnectorError::RateLimited(until));
                }
                StatusCode::UNAUTHORIZED if attempt == 0 => {
                    token = self.auth.force_refresh(&token).await?;
                }
                StatusCode::UNAUTHORIZED => return Err(ConnectorError::Unauthorized),
                s => {
                    let body = resp.text().await.unwrap_or_default();
                    return Err(ConnectorError::Status {
                        provider: "whoop",
                        status: s.as_u16(),
                        body: excerpt(&body),
                    });
                }
            }
        }
        Err(ConnectorError::Unauthorized)
    }

    /// One page of a v2 collection (`/v2/activity/workout`, `/v2/recovery`, `/v2/activity/sleep`)
    /// for `[start, end)`.
    pub async fn page(
        &self,
        path: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        next_token: Option<&str>,
    ) -> Result<Page> {
        let mut q = vec![
            ("limit", PAGE_LIMIT.to_string()),
            (
                "start",
                start.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            ),
            (
                "end",
                end.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            ),
        ];
        if let Some(t) = next_token {
            q.push(("nextToken", t.to_string()));
        }
        // A collection never legitimately 404s: treat it as an error, so a window isn't marked synced empty.
        self.get(path, &q).await?.ok_or(ConnectorError::Status {
            provider: "whoop",
            status: 404,
            body: format!("{path} not found"),
        })
    }

    pub async fn body_measurement(&self) -> Result<Option<BodyMeasurement>> {
        self.get("/v2/user/measurement/body", &[]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_state() {
        let now: DateTime<Utc> = "2026-12-02T10:00:00Z".parse().unwrap();
        let mut s = RateState::default();
        let mut h = HeaderMap::new();
        h.insert(
            "X-RateLimit-Limit",
            "100, 100;window=60, 10000;window=86400".parse().unwrap(),
        );
        h.insert("X-RateLimit-Remaining", "2".parse().unwrap());
        h.insert("X-RateLimit-Reset", "13".parse().unwrap());
        s.update(&h, now);
        assert_eq!(s.blocked_until(now), Some(now + Duration::seconds(13)));
        assert_eq!(s.blocked_until(now + Duration::seconds(14)), None);
        h.insert("X-RateLimit-Remaining", "50".parse().unwrap());
        s.update(&h, now);
        assert_eq!(s.blocked_until(now), None);
    }
}
