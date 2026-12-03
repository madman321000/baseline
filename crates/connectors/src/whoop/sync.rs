//! WHOOP sync: workouts, main sleeps and recoveries over resumable 30-day windows.
//!
//! Collections are sorted newest first and paged with `nextToken`, so (as for Strava) the run walks
//! `[from, now)` in windows, oldest first, pages each window fully for every resource, and only then
//! advances the cursor (`sync_cursor[whoop, through]`). Each run re-reads [`OVERLAP_DAYS`] before the
//! cursor: WHOOP scores workouts/sleeps/recoveries after the strap uploads (which can be days late when
//! the phone is away), and `PENDING_SCORE` records are stored without scores until then. A collection
//! 404, a repeating `nextToken` or more than [`MAX_PAGES`] pages is an error, never an empty window.
//!
//! A recovery belongs to the night's sleep: its day is that sleep's wake-up date in the sleep's own
//! offset. Sleeps and recoveries of a window are read together so the sleep is usually at hand; if not,
//! the recovery's `created_at` date in the most recent sleep offset seen (kept across runs) is used.
//! Several main sleeps waking on the same date (a broken night) are summed; the performance % is the
//! longest one's.

use std::collections::{BTreeMap, HashMap, HashSet};

use baseline_core::model::Source;
use baseline_store::Store;
use chrono::{DateTime, Duration, NaiveDate, Utc};

use super::client::WhoopClient;
use super::parse::{local_date, parse_recovery, parse_sleep, parse_workout};
use crate::error::{ConnectorError, Result};

pub const CURSOR: &str = "through";
pub const MAX_HR_SETTING: &str = "whoop.max_hr";
pub const WINDOW_DAYS: i64 = 30;
pub const OVERLAP_DAYS: i64 = 14;
/// Sleeps are read this far before a run's start, so the first night in the window is seen whole.
pub const SLEEP_LOOKBACK_H: i64 = 48;
/// More pages than this in one 30-day window (25 records each) means paging is broken.
pub const MAX_PAGES: usize = 200;
/// The most recent sleep's `timezone_offset`, for dating recoveries whose sleep isn't at hand.
pub const OFFSET_SETTING: &str = "whoop.last_offset";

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
    let mut seen = HashSet::new();
    for _ in 0..MAX_PAGES {
        let page = client.page(path, from, to, token.as_deref()).await?;
        out.extend(page.records);
        match page.next_token.filter(|t| !t.is_empty()) {
            None => return Ok(out),
            Some(t) if !seen.insert(t.clone()) => return Err(ConnectorError::Pagination("whoop")),
            Some(t) => token = Some(t),
        }
    }
    Err(ConnectorError::Pagination("whoop"))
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

    // A cursor ahead of the clock (clock was fast, then corrected) is clamped to now.
    let through = store
        .get_cursor(Source::Whoop, CURSOR)
        .await?
        .and_then(|c| c.parse::<DateTime<Utc>>().ok())
        .map(|t| t.min(opts.now));
    let mut from = match through {
        Some(t) => (t - Duration::days(OVERLAP_DAYS)).max(opts.backfill_from.min(t)),
        None => opts.backfill_from,
    };
    let mut last_offset: Option<String> = store.get_setting(OFFSET_SETTING).await?;
    // Sleeps by wake date, deduplicated by id across windows: (asleep s, perf %, duration s).
    type Night = HashMap<String, (Option<f64>, Option<f64>, f64)>;
    let mut nights: BTreeMap<NaiveDate, Night> = BTreeMap::new();
    // Sleeps are read from [`SLEEP_LOOKBACK_H`] before the run's start so a night split into several
    // sleeps is seen whole; a date whose night could have begun before that is not written (it was
    // written whole by an earlier run).
    let sleep_floor = from - Duration::hours(SLEEP_LOOKBACK_H);
    let complete = |d: NaiveDate| {
        (d - chrono::Days::new(1))
            .and_hms_opt(0, 0, 0)
            .is_some_and(|m| m.and_utc() - Duration::hours(14) >= sleep_floor)
    };
    let mut first = true;
    while from < opts.now {
        let to = (from + Duration::days(WINDOW_DAYS)).min(opts.now);
        let sleep_from = if first { sleep_floor } else { from };
        first = false;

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
        let mut touched = Vec::new();
        let mut newest: Option<(DateTime<Utc>, String)> = None;
        for v in all_pages(client, SLEEPS, sleep_from, to).await? {
            let start = v
                .get("start")
                .and_then(|t| t.as_str())
                .and_then(|t| t.parse::<DateTime<Utc>>().ok());
            let end = v
                .get("end")
                .and_then(|t| t.as_str())
                .and_then(|t| t.parse::<DateTime<Utc>>().ok());
            let tz = v
                .get("timezone_offset")
                .and_then(|t| t.as_str())
                .filter(|t| valid_offset(t));
            if let (Some(e), Some(tz)) = (end, tz) {
                if newest.as_ref().is_none_or(|(t, _)| e > *t) {
                    newest = Some((e, tz.to_string()));
                }
            }
            let Some((id, date, asleep_s, perf)) = parse_sleep(&v) else {
                continue;
            };
            sleep_day.insert(id.clone(), date);
            let dur = match (start, end) {
                (Some(a), Some(b)) => (b - a).num_seconds() as f64,
                _ => 0.0,
            };
            nights
                .entry(date)
                .or_default()
                .insert(id, (asleep_s, perf, dur));
            touched.push(date);
        }
        if let Some((_, tz)) = newest {
            last_offset = Some(tz);
        }
        touched.sort();
        touched.dedup();
        for date in touched {
            if !complete(date) {
                continue;
            }
            let Some(n) = nights.get(&date) else { continue };
            let asleep: Vec<f64> = n.values().filter_map(|x| x.0).collect();
            let asleep_s = (!asleep.is_empty()).then(|| asleep.iter().sum::<f64>());
            // Performance of the longest *scored* sleep.
            let perf = n
                .values()
                .filter(|x| x.1.is_some())
                .max_by(|a, b| a.2.total_cmp(&b.2))
                .and_then(|x| x.1);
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

        if let Some(tz) = &last_offset {
            store.set_setting(OFFSET_SETTING, tz).await?;
        }
        store
            .set_cursor(Source::Whoop, CURSOR, &baseline_store::ts(to))
            .await?;
        from = to;
    }
    Ok(())
}

/// A WHOOP `timezone_offset` like `"-05:00"`.
fn valid_offset(tz: &str) -> bool {
    format!("2000-01-01T00:00:00{tz}")
        .parse::<DateTime<chrono::FixedOffset>>()
        .is_ok()
}
