//! WHOOP sync: workouts, main sleeps and recoveries over resumable 30-day windows.
//!
//! Collections are sorted newest first and paged with `nextToken`, so (as for Strava) the run walks
//! `[from, now)` in windows, oldest first, pages each window fully for every resource, and only then
//! advances the cursor (`sync_cursor[whoop, through]`). Each run re-reads 2 days before the cursor:
//! WHOOP scores workouts/sleeps/recoveries some time after they end, and `PENDING_SCORE` records are
//! stored without scores until then.
//!
//! A recovery belongs to the night's sleep: its day is that sleep's wake-up date in the sleep's own
//! offset. Sleeps and recoveries of a window are read together so the sleep is usually at hand; if not,
//! the recovery's `created_at` date in the most recent offset seen is used.

use std::collections::HashMap;

use baseline_core::model::Source;
use baseline_store::Store;
use chrono::{DateTime, Duration, NaiveDate, Utc};

use super::client::WhoopClient;
use super::parse::{local_date, parse_recovery, parse_sleep, parse_workout};
use crate::error::{ConnectorError, Result};

pub const CURSOR: &str = "through";
pub const MAX_HR_SETTING: &str = "whoop.max_hr";
pub const WINDOW_DAYS: i64 = 30;
pub const OVERLAP_DAYS: i64 = 2;

pub const WORKOUTS: &str = "/v2/activity/workout";
pub const SLEEPS: &str = "/v2/activity/sleep";
pub const RECOVERIES: &str = "/v2/recovery";

#[derive(Debug, Clone)]
pub struct SyncOptions {
    pub backfill_from: DateTime<Utc>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncReport {
    pub workouts: usize,
    pub sleeps: usize,
    pub recoveries: usize,
    /// UTC span of the workouts written (for incremental re-merge).
    pub window: Option<(DateTime<Utc>, DateTime<Utc>)>,
    pub paused_until: Option<DateTime<Utc>>,
}

pub async fn sync(client: &WhoopClient, store: &Store, opts: &SyncOptions) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    match run(client, store, opts, &mut report).await {
        Ok(()) => {}
        Err(ConnectorError::RateLimited(until)) => report.paused_until = Some(until),
        Err(e) => return Err(e),
    }
    Ok(report)
}

async fn all_pages(
    client: &WhoopClient,
    path: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<Vec<serde_json::Value>> {
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let page = client.page(path, from, to, token.as_deref()).await?;
        out.extend(page.records);
        match page.next_token.filter(|t| !t.is_empty()) {
            // Defend against a server repeating the same token forever.
            Some(t) if Some(&t) != token.as_ref() => token = Some(t),
            _ => break,
        }
    }
    Ok(out)
}

async fn run(
    client: &WhoopClient,
    store: &Store,
    opts: &SyncOptions,
    report: &mut SyncReport,
) -> Result<()> {
    // Max HR from the body measurement (feeds TRIMP defaults). One request per run; failure is not fatal.
    match client.body_measurement().await {
        Ok(Some(b)) => {
            if let Some(hr) = b
                .max_heart_rate
                .filter(|v| v.is_finite() && (100.0..=250.0).contains(v))
            {
                store.set_setting(MAX_HR_SETTING, &hr.to_string()).await?;
            }
        }
        Ok(None) => {}
        Err(ConnectorError::RateLimited(t)) => return Err(ConnectorError::RateLimited(t)),
        Err(e) => tracing::warn!("could not read WHOOP body measurement: {e}"),
    }

    let through = store
        .get_cursor(Source::Whoop, CURSOR)
        .await?
        .and_then(|c| c.parse::<DateTime<Utc>>().ok());
    let mut from = match through {
        Some(t) => (t - Duration::days(OVERLAP_DAYS)).max(opts.backfill_from.min(t)),
        None => opts.backfill_from,
    };
    let mut last_offset: Option<String> = None;
    while from < opts.now {
        let to = (from + Duration::days(WINDOW_DAYS)).min(opts.now);

        for v in all_pages(client, WORKOUTS, from, to).await? {
            let Some((raw, json)) = parse_workout(&v) else {
                continue;
            };
            store.upsert_raw_activity(&raw, &json).await?;
            report.workouts += 1;
            report.window = Some(match report.window {
                Some((lo, hi)) => (lo.min(raw.start_utc), hi.max(raw.end_utc)),
                None => (raw.start_utc, raw.end_utc),
            });
        }

        let mut sleep_day: HashMap<String, NaiveDate> = HashMap::new();
        for v in all_pages(client, SLEEPS, from, to).await? {
            if let Some(tz) = v.get("timezone_offset").and_then(|t| t.as_str()) {
                last_offset = Some(tz.to_string());
            }
            let Some((id, date, asleep_s, perf)) = parse_sleep(&v) else {
                continue;
            };
            sleep_day.insert(id, date);
            if asleep_s.is_some() || perf.is_some() {
                store
                    .set_recovery_sleep(date, Source::Whoop, asleep_s, perf)
                    .await?;
                report.sleeps += 1;
            }
        }

        for v in all_pages(client, RECOVERIES, from, to).await? {
            let Some((sleep_id, created, rec)) = parse_recovery(&v) else {
                continue;
            };
            let date = sleep_id
                .and_then(|id| sleep_day.get(&id).copied())
                .or_else(|| created.map(|c| local_date(c, last_offset.as_deref())));
            let Some(date) = date else { continue };
            store.set_recovery_scores(date, Source::Whoop, &rec).await?;
            report.recoveries += 1;
        }

        store
            .set_cursor(Source::Whoop, CURSOR, &baseline_store::ts(to))
            .await?;
        from = to;
    }
    Ok(())
}
