//! Strava rate-limit tracking from `X-RateLimit-*` / `X-ReadRateLimit-*` headers (each `"<15min>,<daily>"`).
//! 15-minute windows reset at :00/:15/:30/:45; the daily window at midnight UTC.

use chrono::{DateTime, Duration, DurationRound, Utc};
use reqwest::header::HeaderMap;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Usage {
    pub short_used: u32,
    pub short_limit: u32,
    pub daily_used: u32,
    pub daily_limit: u32,
}

fn pair(s: &str) -> Option<(u32, u32)> {
    let (a, b) = s.split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

impl Usage {
    pub fn parse(limit: &str, usage: &str) -> Option<Usage> {
        let (short_limit, daily_limit) = pair(limit)?;
        let (short_used, daily_used) = pair(usage)?;
        Some(Usage {
            short_used,
            short_limit,
            daily_used,
            daily_limit,
        })
    }
}

/// Last seen usage, overall and read ("non-upload").
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RateState {
    pub overall: Option<Usage>,
    pub read: Option<Usage>,
    /// Observed at (to know whether the 15-minute window has rolled over since).
    pub seen_at: Option<DateTime<Utc>>,
}

/// Requests kept in reserve in each window (for the user's own manual actions, retries).
pub const RESERVE: u32 = 5;

pub fn next_quarter_hour(now: DateTime<Utc>) -> DateTime<Utc> {
    let q = Duration::minutes(15);
    now.duration_trunc(q).map(|t| t + q).unwrap_or(now + q)
}

pub fn next_utc_midnight(now: DateTime<Utc>) -> DateTime<Utc> {
    let d = Duration::days(1);
    now.duration_trunc(d).map(|t| t + d).unwrap_or(now + d)
}

impl RateState {
    pub fn update(&mut self, headers: &HeaderMap, now: DateTime<Utc>) {
        let h = |k: &str| headers.get(k).and_then(|v| v.to_str().ok());
        if let (Some(l), Some(u)) = (h("x-ratelimit-limit"), h("x-ratelimit-usage")) {
            self.overall = Usage::parse(l, u).or(self.overall);
        }
        if let (Some(l), Some(u)) = (h("x-readratelimit-limit"), h("x-readratelimit-usage")) {
            self.read = Usage::parse(l, u).or(self.read);
        }
        self.seen_at = Some(now);
    }

    /// If another read request now would eat into the reserve, when to try again.
    pub fn blocked_until(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let seen = self.seen_at?;
        let same_quarter = next_quarter_hour(seen) > now;
        let same_day = next_utc_midnight(seen) > now;
        let mut until: Option<DateTime<Utc>> = None;
        for u in [self.overall, self.read].into_iter().flatten() {
            if same_day && u.daily_used + RESERVE >= u.daily_limit {
                until = until.max(Some(next_utc_midnight(now)));
            } else if same_quarter && u.short_used + RESERVE >= u.short_limit {
                until = until.max(Some(next_quarter_hour(now)));
            }
        }
        until
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn headers(limit: &str, usage: &str, rlimit: &str, rusage: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("X-RateLimit-Limit", limit.parse().unwrap());
        h.insert("X-RateLimit-Usage", usage.parse().unwrap());
        h.insert("X-ReadRateLimit-Limit", rlimit.parse().unwrap());
        h.insert("X-ReadRateLimit-Usage", rusage.parse().unwrap());
        h
    }

    #[test]
    fn windows() {
        assert_eq!(
            next_quarter_hour(t("2026-12-02T10:14:59Z")),
            t("2026-12-02T10:15:00Z")
        );
        assert_eq!(
            next_quarter_hour(t("2026-12-02T10:15:00Z")),
            t("2026-12-02T10:30:00Z")
        );
        assert_eq!(
            next_utc_midnight(t("2026-12-02T23:59:00Z")),
            t("2026-12-03T00:00:00Z")
        );
    }

    #[test]
    fn blocks_on_read_short_window_then_rolls_over() {
        let now = t("2026-12-02T10:07:00Z");
        let mut s = RateState::default();
        assert_eq!(s.blocked_until(now), None);
        s.update(&headers("200,2000", "20,300", "100,1000", "95,300"), now);
        assert_eq!(s.read.unwrap().short_used, 95);
        assert_eq!(s.blocked_until(now), Some(t("2026-12-02T10:15:00Z")));
        // After the quarter rolls over, the stale short-window usage no longer blocks.
        assert_eq!(s.blocked_until(t("2026-12-02T10:15:01Z")), None);
    }

    #[test]
    fn daily_limit_blocks_until_midnight() {
        let now = t("2026-12-02T10:07:00Z");
        let mut s = RateState::default();
        s.update(&headers("200,2000", "20,1996", "100,1000", "10,500"), now);
        assert_eq!(s.blocked_until(now), Some(t("2026-12-03T00:00:00Z")));
    }

    #[test]
    fn malformed_headers_ignored() {
        let mut s = RateState::default();
        s.update(
            &headers("x", "1,2", "100,1000", "1"),
            t("2026-12-02T10:00:00Z"),
        );
        assert_eq!(s.overall, None);
        assert_eq!(s.read, None);
    }
}
