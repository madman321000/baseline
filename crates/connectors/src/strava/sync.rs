//! Strava sync: resumable windowed backfill + incremental refresh, then stream backfill (newest first).
//!
//! Listing walks `[from, now)` in 30-day windows, oldest first. Each window is paged until Strava returns
//! an **empty** page (its docs warn that a short page need not be the last). The cursor
//! (`sync_cursor[strava, activities_through]`) only advances past a window once every page of it is
//! stored, so an interruption (rate limit, crash, offline) resumes at the first unfinished window.
//!
//! Strava can't list "changed since", so activities uploaded or edited late are caught by re-listing:
//! every run re-lists the last [`OVERLAP_DAYS`] before the cursor, and once a day the last
//! [`RESCAN_DAYS`] (about one request per 100 activities). Older late uploads are only seen by a reset.
//!
//! Moving the backfill start earlier walks the new range backwards from `backfilled_from`.

use baseline_core::model::{HrDetail, Source};
use baseline_core::zones::HrZones;
use baseline_store::Store;
use chrono::{DateTime, Duration, Utc};

use super::client::StravaClient;
use super::parse::{parse_activity, parse_streams, parse_zones, ActivityStreams, STREAM_KIND};
use crate::error::{ConnectorError, Result};

pub const CURSOR: &str = "activities_through";
/// Lowest start time listed contiguously up to [`CURSOR`].
pub const BACKFILLED_CURSOR: &str = "backfilled_from";
/// When the daily deep re-list last completed.
pub const RESCAN_CURSOR: &str = "rescanned_at";
pub const ZONES_SETTING: &str = "strava.hr_zones";
/// When zones were last fetched (they are fetched at most daily).
pub const ZONES_FETCHED_SETTING: &str = "strava.hr_zones_fetched_at";
/// The zones that stored zone times were computed with.
pub const ZONES_APPLIED_SETTING: &str = "strava.hr_zones_applied";
/// Stream kind marking a failed stream request (value: when), to back off for a day.
pub const STREAM_ERROR_KIND: &str = "streams_error";
pub const WINDOW_DAYS: i64 = 30;
pub const OVERLAP_DAYS: i64 = 7;
pub const RESCAN_DAYS: i64 = 60;

#[derive(Debug, Clone)]
pub struct SyncOptions {
    /// Where a first sync starts (from the backfill setting).
    pub backfill_from: DateTime<Utc>,
    pub now: DateTime<Utc>,
    /// At most this many stream requests per run.
    pub max_streams: usize,
    /// Zones to compute time-in-zone with (the user's setting). `None` → Strava's athlete zones.
    pub zones: Option<HrZones>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncReport {
    pub activities: usize,
    pub streams: usize,
    /// UTC span of the activities written (for incremental re-merge).
    pub window: Option<(DateTime<Utc>, DateTime<Utc>)>,
    /// Raw ids whose zone time changed from streams.
    pub zone_updated: Vec<i64>,
    /// Set when the run stopped early for the rate limit; call again after this time.
    pub paused_until: Option<DateTime<Utc>>,
    /// Stream requests that failed (marked `streams_error`, retried after a day).
    pub stream_errors: usize,
}

impl SyncReport {
    fn widen(&mut self, a: DateTime<Utc>, b: DateTime<Utc>) {
        self.window = Some(match self.window {
            Some((lo, hi)) => (lo.min(a), hi.max(b)),
            None => (a, b),
        });
    }
}

pub async fn sync(client: &StravaClient, store: &Store, opts: &SyncOptions) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    match run(client, store, opts, &mut report).await {
        Ok(()) => {}
        Err(ConnectorError::RateLimited(until)) => report.paused_until = Some(until),
        Err(e) => return Err(e),
    }
    Ok(report)
}

async fn cursor(store: &Store, name: &str) -> Result<Option<DateTime<Utc>>> {
    Ok(store
        .get_cursor(Source::Strava, name)
        .await?
        .and_then(|c| c.parse::<DateTime<Utc>>().ok()))
}

/// List and store every activity starting in `[from, to)`.
async fn list_window(
    client: &StravaClient,
    store: &Store,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    report: &mut SyncReport,
) -> Result<()> {
    // Overlap by a second: Strava's after/before may be exclusive.
    let after = from - Duration::seconds(1);
    let mut page = 1;
    loop {
        let items = client.list_activities(after, to, page).await?;
        if items.is_empty() {
            return Ok(());
        }
        for v in &items {
            let Some((raw, json)) = parse_activity(v) else {
                continue;
            };
            store.upsert_raw_activity(&raw, &json).await?;
            report.activities += 1;
            report.widen(raw.start_utc, raw.end_utc);
        }
        page += 1;
    }
}

async fn run(
    client: &StravaClient,
    store: &Store,
    opts: &SyncOptions,
    report: &mut SyncReport,
) -> Result<()> {
    let now = opts.now;
    // A cursor ahead of the clock (the clock was fast, then corrected) is clamped to now.
    let through = cursor(store, CURSOR).await?.map(|t| t.min(now));

    // 1. Forward from the cursor (minus the re-list overlap) — first, so new activities are never
    //    delayed by a rescan or an extended backfill being paused by the rate limit.
    let mut from = match through {
        Some(t) => (t - Duration::days(OVERLAP_DAYS)).max(opts.backfill_from.min(t)),
        None => opts.backfill_from,
    };
    let overlap_from = from;
    while from < now {
        let to = (from + Duration::days(WINDOW_DAYS)).min(now);
        list_window(client, store, from, to, report).await?;
        // Never lower the cursor.
        if through.is_none_or(|t| to > t) {
            store
                .set_cursor(Source::Strava, CURSOR, &baseline_store::ts(to))
                .await?;
        }
        if through.is_none() {
            store
                .set_cursor(
                    Source::Strava,
                    BACKFILLED_CURSOR,
                    &baseline_store::ts(opts.backfill_from),
                )
                .await?;
        }
        from = to;
    }

    // 2. Once a day, re-list the [`RESCAN_DAYS`] before the overlap (late uploads, edits). Its own pass:
    //    it never moves `activities_through`; interrupted, it is simply redone next run.
    let rescan_due = cursor(store, RESCAN_CURSOR)
        .await?
        .is_none_or(|t| now - t >= Duration::days(1) || t > now);
    if rescan_due && opts.backfill_from < now {
        if through.is_some() {
            let mut from = (now - Duration::days(RESCAN_DAYS)).max(opts.backfill_from);
            while from < overlap_from {
                let to = (from + Duration::days(WINDOW_DAYS)).min(overlap_from);
                list_window(client, store, from, to, report).await?;
                from = to;
            }
        }
        store
            .set_cursor(Source::Strava, RESCAN_CURSOR, &baseline_store::ts(now))
            .await?;
    }

    // 3. Streams → time in zone. Newest activities first, skipping any that failed in the last day
    //    (so persistent failures never starve older activities). Nothing to do → no requests.
    let mut missing = Vec::new();
    for (raw_id, strava_id) in store
        .raw_ids_missing_stream(Source::Strava, STREAM_KIND, i64::MAX)
        .await?
    {
        if missing.len() >= opts.max_streams {
            break;
        }
        let failed: Option<DateTime<Utc>> =
            store.get_stream_json(raw_id, STREAM_ERROR_KIND).await?;
        if failed.is_some_and(|t| t <= now && now - t < Duration::days(1)) {
            continue;
        }
        missing.push((raw_id, strava_id));
    }
    let zones = match opts.zones {
        Some(z) => Some(z),
        None => {
            let unapplied = store.get_setting(ZONES_APPLIED_SETTING).await?.is_none();
            athlete_zones(client, store, now, !missing.is_empty() || unapplied).await?
        }
    };
    if let Some(z) = zones {
        reapply_zones(store, &z, report).await?;
    }
    for (raw_id, strava_id) in missing {
        let streams = match client.streams(&strava_id).await {
            Ok(s) => s.map(|s| parse_streams(&s)).unwrap_or_default(),
            Err(e @ (ConnectorError::RateLimited(_) | ConnectorError::Unauthorized)) => {
                return Err(e)
            }
            Err(e) => {
                // Skip this one for a day so it doesn't block older activities.
                tracing::warn!(strava_id, "Strava streams failed, skipping for a day: {e}");
                store
                    .put_stream_json(raw_id, STREAM_ERROR_KIND, &now)
                    .await?;
                report.stream_errors += 1;
                continue;
            }
        };
        // Stored even when empty, so activities without streams aren't requested again.
        store.put_stream_json(raw_id, STREAM_KIND, &streams).await?;
        report.streams += 1;
        if let Some(zt) = zones.and_then(|z| streams.zone_time(&z)) {
            store
                .set_raw_zone_time(raw_id, &zt, HrDetail::Stream)
                .await?;
            report.zone_updated.push(raw_id);
        }
    }

    // 4. The backfill start moved earlier: walk the new range newest first, recording progress.
    //    Last, so a long (rate-limited) walk never delays new activities or their streams.
    if let Some(t) = through {
        let lo = match cursor(store, BACKFILLED_CURSOR).await? {
            Some(lo) => lo,
            None => {
                // A database from before this cursor existed: what the old setting covered is
                // unknown, so walk everything before `activities_through` once (upserts are idempotent).
                store
                    .set_cursor(Source::Strava, BACKFILLED_CURSOR, &baseline_store::ts(t))
                    .await?;
                t
            }
        };
        let mut hi = lo;
        while opts.backfill_from < hi {
            let from = (hi - Duration::days(WINDOW_DAYS)).max(opts.backfill_from);
            list_window(client, store, from, hi, report).await?;
            store
                .set_cursor(Source::Strava, BACKFILLED_CURSOR, &baseline_store::ts(from))
                .await?;
            hi = from;
        }
    }

    Ok(())
}

/// If `zones` differ from the ones stored zone times were computed with (zones arrived late, or
/// changed), recompute zone time for every stored stream. Local only, no requests.
async fn reapply_zones(store: &Store, zones: &HrZones, report: &mut SyncReport) -> Result<()> {
    let key = serde_json::to_string(zones)?;
    if store.get_setting(ZONES_APPLIED_SETTING).await?.as_deref() == Some(key.as_str()) {
        return Ok(());
    }
    for raw_id in store
        .raw_ids_with_stream(Source::Strava, STREAM_KIND)
        .await?
    {
        let Some(st) = store
            .get_stream_json::<ActivityStreams>(raw_id, STREAM_KIND)
            .await?
        else {
            continue;
        };
        if let Some(zt) = st.zone_time(zones) {
            store
                .set_raw_zone_time(raw_id, &zt, HrDetail::Stream)
                .await?;
            report.zone_updated.push(raw_id);
        }
    }
    store.set_setting(ZONES_APPLIED_SETTING, &key).await?;
    Ok(())
}

/// Strava athlete HR zones, cached in settings. Fetched (one request) at most daily, and only when
/// `needed`; a failure falls back to the cache.
async fn athlete_zones(
    client: &StravaClient,
    store: &Store,
    now: DateTime<Utc>,
    needed: bool,
) -> Result<Option<HrZones>> {
    let fresh = store
        .get_setting(ZONES_FETCHED_SETTING)
        .await?
        .and_then(|s| s.parse::<DateTime<Utc>>().ok())
        .is_some_and(|t| t <= now && now - t < Duration::days(1));
    if needed && !fresh {
        let res = client.zones().await;
        // Counts as fetched once Strava answered (even with an error such as a missing scope, so a
        // 401 isn't refreshed on every run); a rate limit or network failure is retried next run.
        if !matches!(
            res,
            Err(ConnectorError::RateLimited(_) | ConnectorError::Http(_))
        ) {
            store
                .set_setting(ZONES_FETCHED_SETTING, &baseline_store::ts(now))
                .await?;
        }
        match res {
            Ok(Some(z)) => {
                if let Some(hz) = parse_zones(&z) {
                    store
                        .set_setting(ZONES_SETTING, &serde_json::to_string(&hz)?)
                        .await?;
                    return Ok(Some(hz));
                }
            }
            Ok(None) => {}
            Err(ConnectorError::RateLimited(t)) => return Err(ConnectorError::RateLimited(t)),
            Err(e) => tracing::warn!("could not fetch Strava zones, using cached: {e}"),
        }
    }
    Ok(store
        .get_setting(ZONES_SETTING)
        .await?
        .and_then(|s| serde_json::from_str(&s).ok()))
}

/// Re-read a stored stream (for best-effort and zone recomputation).
pub async fn stored_streams(store: &Store, raw_id: i64) -> Result<Option<ActivityStreams>> {
    Ok(store.get_stream_json(raw_id, STREAM_KIND).await?)
}
