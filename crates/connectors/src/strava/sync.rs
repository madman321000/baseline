//! Strava sync: resumable windowed backfill + incremental refresh, then stream backfill (newest first).
//!
//! Listing walks `[from, now)` in 30-day windows, oldest first, paging each window fully. The cursor
//! (`sync_cursor[strava, activities_through]`) only advances past a window once every page of it is
//! stored, so an interruption (rate limit, crash, offline) resumes at the first unfinished window and
//! never skips anything, regardless of the order Strava returns items in. Each run re-lists the last
//! two days before the cursor to pick up edits and late uploads; upserts make that harmless.

use baseline_core::model::{HrDetail, Source};
use baseline_core::zones::HrZones;
use baseline_store::Store;
use chrono::{DateTime, Duration, Utc};

use super::client::{StravaClient, PER_PAGE};
use super::parse::{parse_activity, parse_streams, parse_zones, ActivityStreams, STREAM_KIND};
use crate::error::{ConnectorError, Result};

pub const CURSOR: &str = "activities_through";
pub const ZONES_SETTING: &str = "strava.hr_zones";
pub const WINDOW_DAYS: i64 = 30;
pub const OVERLAP_DAYS: i64 = 2;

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

async fn run(
    client: &StravaClient,
    store: &Store,
    opts: &SyncOptions,
    report: &mut SyncReport,
) -> Result<()> {
    let through = store
        .get_cursor(Source::Strava, CURSOR)
        .await?
        .and_then(|c| c.parse::<DateTime<Utc>>().ok());
    let mut from = match through {
        Some(t) => (t - Duration::days(OVERLAP_DAYS)).max(opts.backfill_from.min(t)),
        None => opts.backfill_from,
    };
    while from < opts.now {
        let to = (from + Duration::days(WINDOW_DAYS)).min(opts.now);
        // Overlap by a second: Strava's after/before are exclusive.
        let after = from - Duration::seconds(1);
        let mut page = 1;
        loop {
            let items = client.list_activities(after, to, page).await?;
            for v in &items {
                let Some((raw, json)) = parse_activity(v) else {
                    continue;
                };
                store.upsert_raw_activity(&raw, &json).await?;
                report.activities += 1;
                report.widen(raw.start_utc, raw.end_utc);
            }
            if items.len() < PER_PAGE as usize {
                break;
            }
            page += 1;
        }
        store
            .set_cursor(Source::Strava, CURSOR, &baseline_store::ts(to))
            .await?;
        from = to;
    }

    // Streams → time in zone (and best efforts later). Newest activities first.
    let zones = match opts.zones {
        Some(z) => Some(z),
        None => athlete_zones(client, store).await?,
    };
    let missing = store
        .raw_ids_missing_stream(Source::Strava, STREAM_KIND, opts.max_streams as i64)
        .await?;
    for (raw_id, strava_id) in missing {
        let streams = client
            .streams(&strava_id)
            .await?
            .map(|s| parse_streams(&s))
            .unwrap_or_default();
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
    Ok(())
}

/// Strava athlete HR zones: fetched each run (one request), cached in settings for when the fetch fails.
async fn athlete_zones(client: &StravaClient, store: &Store) -> Result<Option<HrZones>> {
    match client.zones().await {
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
    Ok(store
        .get_setting(ZONES_SETTING)
        .await?
        .and_then(|s| serde_json::from_str(&s).ok()))
}

/// Re-read a stored stream (for best-effort and zone recomputation).
pub async fn stored_streams(store: &Store, raw_id: i64) -> Result<Option<ActivityStreams>> {
    Ok(store.get_stream_json(raw_id, STREAM_KIND).await?)
}
