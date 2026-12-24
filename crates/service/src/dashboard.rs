//! Dashboard queries: store rows + `core` metrics → DTOs for the UI. The UI renders these as-is.

use std::collections::BTreeMap;

use baseline_connectors::strava::parse::{ActivityStreams, STREAM_KIND};
use baseline_core::dedup::pick_daily;
use baseline_core::metrics::fuel::{fuel_day, weight_change_7d, weight_trend, FuelDay};
use baseline_core::metrics::readiness::{compare_to_baseline, trend_arrow, Arrow, BaselineCompare};
use baseline_core::metrics::running::{weekly_running, RunInput, WeeklyRunning};
use baseline_core::metrics::trimp::{default_hr, HrParams};
use baseline_core::metrics::weekly_zones::{weekly_zones, WeeklyZones};
use baseline_core::metrics::weight_goal::{weight_goal, WeightGoal, MONTH_DAYS};
use baseline_core::metrics::{acwr_band, daily_load, pmc, AcwrBand, LoadPoint};
use baseline_core::model::{metric, Activity, Source, SportFamily};
use baseline_store::{ActivityRow, Store};
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};
use serde::Serialize;

use crate::settings::Settings;
use crate::Result;

/// Days of history before the shown range used to warm up ATL/CTL and the weight trend.
pub const WARMUP_DAYS: i64 = 180;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct DayValue {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub date: NaiveDate,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Vital {
    pub compare: BaselineCompare,
    pub arrow: Option<Arrow>,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Today {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub date: NaiveDate,
    pub recovery_score: Option<f64>,
    pub hrv: Option<Vital>,
    pub rhr: Option<Vital>,
    pub sleep_s: Option<f64>,
    pub sleep_perf: Option<f64>,
    pub load: Option<LoadPoint>,
    pub acwr_band: Option<AcwrBand>,
    pub fuel: FuelDay,
    pub weight_trend_kg: Option<f64>,
    pub weight_change_7d_kg: Option<f64>,
    pub activities: Vec<Activity>,
    pub hr: HrParams,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct WeekCell {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub week_start: NaiveDate,
    /// 0 = Monday.
    pub weekday: u32,
    pub load: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct TrainingLoad {
    pub points: Vec<LoadPoint>,
    /// WHOOP strain per activity (shown beside TRIMP, never mixed into load).
    pub strain: Vec<DayValue>,
    pub weeks: Vec<WeekCell>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct RunPoint {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub date: NaiveDate,
    pub distance_m: f64,
    pub pace_s_per_km: f64,
    pub avg_hr: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Running {
    pub weeks: Vec<WeeklyRunning>,
    pub zones_runs: Vec<WeeklyZones>,
    pub zones_all: Vec<WeeklyZones>,
    pub runs: Vec<RunPoint>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct RecoveryDay {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub date: NaiveDate,
    pub score: Option<f64>,
    pub hrv_ms: Option<f64>,
    pub rhr: Option<f64>,
    pub sleep_s: Option<f64>,
    pub sleep_perf: Option<f64>,
    /// Training load of the previous day (for load → next-day HRV).
    pub prev_load: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct FuelPoint {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub date: NaiveDate,
    pub fuel: FuelDay,
    pub weight_kg: Option<f64>,
    pub weight_trend_kg: Option<f64>,
}

/// One value per day for `metric` (one source by precedence, see `core::dedup::pick_daily`).
pub async fn series(
    store: &Store,
    m: &str,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<BTreeMap<NaiveDate, (f64, Source)>> {
    let rows = store.daily_metrics(m, from, to).await?;
    Ok(pick_daily(&rows)
        .into_iter()
        .map(|r| (r.date_local, (r.value, r.source)))
        .collect())
}

fn values(s: &BTreeMap<NaiveDate, (f64, Source)>) -> BTreeMap<NaiveDate, f64> {
    s.iter().map(|(d, (v, _))| (*d, *v)).collect()
}

/// UTC instant of local midnight starting `d` in the user's zone.
fn day_start(s: &Settings, d: NaiveDate) -> DateTime<Utc> {
    let naive = d.and_hms_opt(0, 0, 0).unwrap_or_default();
    s.tz()
        .from_local_datetime(&naive)
        .earliest()
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or_else(|| Utc.from_utc_datetime(&naive))
}

/// Canonical activities whose local date is in `[from, to]`.
pub async fn activities_on(
    store: &Store,
    s: &Settings,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<ActivityRow>> {
    // Pad by a day: date_local uses the zone at merge time.
    let rows = store
        .activities_between(
            day_start(s, from) - Duration::days(1),
            day_start(s, to) + Duration::days(2),
        )
        .await?;
    Ok(rows
        .into_iter()
        .filter(|r| (from..=to).contains(&r.activity.date_local))
        .collect())
}

/// HR parameters for TRIMP: Settings overrides, else derived defaults.
pub async fn hr_params(store: &Store, s: &Settings, today: NaiveDate) -> Result<HrParams> {
    let whoop_max = store
        .get_setting(baseline_connectors::whoop::sync::MAX_HR_SETTING)
        .await?
        .and_then(|v| v.parse::<f64>().ok());
    let observed = store
        .activities_between(
            day_start(s, today) - Duration::days(365),
            day_start(s, today) + Duration::days(1),
        )
        .await?
        .iter()
        .filter_map(|r| r.activity.max_hr)
        .filter(|h| h.is_finite() && (100.0..=240.0).contains(h))
        .reduce(f64::max);
    let rhr = rhr_series(store, today - Duration::days(30), today - Duration::days(1)).await?;
    let rhr: Vec<f64> = rhr.values().map(|(v, _)| *v).collect();
    let (max, rest) = default_hr(whoop_max, observed, &rhr);
    Ok(HrParams {
        hr_max: s.hr_max.unwrap_or(max),
        hr_rest: s.hr_rest.unwrap_or(rest),
        sex: s.sex,
    })
}

/// Resting HR / HRV per day: WHOOP recovery first, else Apple Health (one source per day).
async fn vital_series(
    store: &Store,
    from: NaiveDate,
    to: NaiveDate,
    m: &str,
    pick: fn(&baseline_core::model::Recovery) -> Option<f64>,
) -> Result<BTreeMap<NaiveDate, (f64, Source)>> {
    let mut out = series(store, m, from, to).await?;
    for r in store.recoveries(from, to).await? {
        if let Some(v) = pick(&r.recovery).filter(|v| v.is_finite()) {
            let take = match out.get(&r.date_local) {
                None => true,
                Some((_, src)) => r.source == Source::Whoop || *src != Source::Whoop,
            };
            if take {
                out.insert(r.date_local, (v, r.source));
            }
        }
    }
    Ok(out)
}

async fn rhr_series(
    store: &Store,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<BTreeMap<NaiveDate, (f64, Source)>> {
    vital_series(store, from, to, metric::RESTING_HR, |r| r.rhr).await
}

async fn hrv_series(
    store: &Store,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<BTreeMap<NaiveDate, (f64, Source)>> {
    vital_series(store, from, to, metric::HRV_MS, |r| r.hrv_ms).await
}

fn vital(series: &BTreeMap<NaiveDate, (f64, Source)>, d: NaiveDate) -> Option<Vital> {
    let (_, src) = series.get(&d)?;
    let compare = compare_to_baseline(&values(series), d)?;
    Some(Vital {
        arrow: trend_arrow(compare.z7),
        compare,
        source: *src,
    })
}

async fn loads(
    store: &Store,
    s: &Settings,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<BTreeMap<NaiveDate, f64>> {
    let rows = activities_on(store, s, from, to).await?;
    Ok(daily_load(rows.iter().filter_map(|r| {
        r.activity.trimp.map(|t| (r.activity.date_local, t))
    })))
}

/// ATL/CTL/TSB for `[to − days + 1, to]`, warmed up over [`WARMUP_DAYS`].
pub async fn training_load(
    store: &Store,
    s: &Settings,
    to: NaiveDate,
    days: i64,
) -> Result<TrainingLoad> {
    let days = days.clamp(7, 3 * 365);
    let from = to - Duration::days(days - 1);
    let warm = from - Duration::days(WARMUP_DAYS);
    let l = loads(store, s, warm, to).await?;
    let points: Vec<LoadPoint> = pmc(&l, warm, to, (0.0, 0.0))
        .into_iter()
        .filter(|p| p.date >= from)
        .collect();
    let mut strain: Vec<DayValue> = activities_on(store, s, from, to)
        .await?
        .iter()
        .filter_map(|r| {
            r.activity.strain.map(|v| DayValue {
                date: r.activity.date_local,
                value: v,
            })
        })
        .collect();
    strain.sort_by(|a, b| a.date.cmp(&b.date).then(a.value.total_cmp(&b.value)));
    let weeks = points
        .iter()
        .map(|p| WeekCell {
            week_start: baseline_core::metrics::stats::iso_week_start(p.date),
            weekday: p.date.weekday().num_days_from_monday(),
            load: p.load,
        })
        .collect();
    Ok(TrainingLoad {
        points,
        strain,
        weeks,
    })
}

pub async fn today(store: &Store, s: &Settings, d: NaiveDate) -> Result<Today> {
    let hrv = hrv_series(store, d - Duration::days(31), d).await?;
    let rhr = rhr_series(store, d - Duration::days(31), d).await?;
    let rec = store.recoveries(d, d).await?;
    let rec = rec
        .iter()
        .find(|r| r.source == Source::Whoop)
        .or(rec.first());
    let sleep = series(store, metric::SLEEP_S, d, d).await?;
    let load = training_load(store, s, d, 7).await?.points.pop();
    let fuel = fuel(store, s, d, 1).await?.pop();
    let trend = weight_trend_series(store, d - Duration::days(7), d).await?;
    Ok(Today {
        date: d,
        recovery_score: rec.and_then(|r| r.recovery.score),
        hrv: vital(&hrv, d),
        rhr: vital(&rhr, d),
        sleep_s: rec
            .and_then(|r| r.recovery.sleep_s)
            .or(sleep.get(&d).map(|(v, _)| *v)),
        sleep_perf: rec.and_then(|r| r.recovery.sleep_perf),
        acwr_band: load.as_ref().and_then(|p| p.acwr).and_then(acwr_band),
        load,
        fuel: fuel
            .map(|f| f.fuel)
            .unwrap_or_else(|| fuel_day(None, None, None, None, None, s.protein_g_per_kg)),
        weight_trend_kg: trend.last().map(|(_, v)| *v),
        weight_change_7d_kg: weight_change_7d(&trend),
        activities: activities_on(store, s, d, d)
            .await?
            .into_iter()
            .map(|r| r.activity)
            .collect(),
        hr: hr_params(store, s, d).await?,
    })
}

async fn weight_trend_series(
    store: &Store,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<(NaiveDate, f64)>> {
    let w = values(
        &series(
            store,
            metric::WEIGHT_KG,
            from - Duration::days(WARMUP_DAYS),
            to,
        )
        .await?,
    );
    Ok(
        weight_trend(&w, from - Duration::days(WARMUP_DAYS), to, None)
            .into_iter()
            .filter(|(d, _)| *d >= from)
            .collect(),
    )
}

pub async fn weight_goal_progress(
    store: &Store,
    s: &Settings,
    to: NaiveDate,
) -> Result<Option<WeightGoal>> {
    let Some(goal_kg) = s.weight_goal_kg else {
        return Ok(None);
    };
    let from = to - Duration::days(MONTH_DAYS);
    let weights = values(&series(store, metric::WEIGHT_KG, from, to).await?);
    let trend = weight_trend_series(store, from, to).await?;
    Ok(Some(weight_goal(goal_kg, &weights, &trend, to)))
}

/// Daily fuel for `[to − days + 1, to]`.
pub async fn fuel(store: &Store, s: &Settings, to: NaiveDate, days: i64) -> Result<Vec<FuelPoint>> {
    let from = to - Duration::days(days.clamp(1, 3 * 365) - 1);
    let get = |m: &'static str| series(store, m, from, to);
    let (ein, act, bas, pro, wt) = (
        values(&get(metric::DIETARY_ENERGY_KCAL).await?),
        values(&get(metric::ACTIVE_ENERGY_KCAL).await?),
        values(&get(metric::BASAL_ENERGY_KCAL).await?),
        values(&get(metric::PROTEIN_G).await?),
        values(&get(metric::WEIGHT_KG).await?),
    );
    let trend: BTreeMap<NaiveDate, f64> = weight_trend_series(store, from, to)
        .await?
        .into_iter()
        .collect();
    Ok(from
        .iter_days()
        .take_while(|d| *d <= to)
        .map(|d| {
            let t = trend.get(&d).copied();
            FuelPoint {
                date: d,
                fuel: fuel_day(
                    ein.get(&d).copied(),
                    act.get(&d).copied(),
                    bas.get(&d).copied(),
                    pro.get(&d).copied(),
                    t,
                    s.protein_g_per_kg,
                ),
                weight_kg: wt.get(&d).copied(),
                weight_trend_kg: t,
            }
        })
        .collect())
}

/// Weekly running, zones and per-run points for the last `weeks` ISO weeks up to `to`.
pub async fn running(store: &Store, s: &Settings, to: NaiveDate, weeks: i64) -> Result<Running> {
    let from = baseline_core::metrics::stats::iso_week_start(to)
        - Duration::weeks(weeks.clamp(1, 260) - 1);
    let rows = activities_on(store, s, from, to).await?;
    let mut inputs = Vec::new();
    let mut runs = Vec::new();
    for r in rows
        .iter()
        .filter(|r| r.activity.sport_family == SportFamily::Run)
    {
        let a = &r.activity;
        let (Some(dist), Some(mov)) = (a.distance_m, a.moving_s) else {
            continue;
        };
        let mut best = None;
        for id in &r.raw_ids {
            if let Some(st) = store
                .get_stream_json::<ActivityStreams>(*id, STREAM_KIND)
                .await?
            {
                best = st.best_km_s();
                break;
            }
        }
        inputs.push(RunInput {
            date_local: a.date_local,
            distance_m: dist,
            moving_s: mov,
            zone_time: a.zone_time,
            best_km_s: best,
        });
        if dist > 0.0 && mov > 0.0 {
            runs.push(RunPoint {
                date: a.date_local,
                distance_m: dist,
                pace_s_per_km: mov / dist * 1000.0,
                avg_hr: a.avg_hr,
            });
        }
    }
    runs.sort_by(|a, b| {
        a.date
            .cmp(&b.date)
            .then(a.distance_m.total_cmp(&b.distance_m))
    });
    let zt: Vec<_> = rows
        .iter()
        .filter_map(|r| {
            r.activity
                .zone_time
                .map(|z| (r.activity.date_local, r.activity.sport_family, z))
        })
        .collect();
    Ok(Running {
        weeks: weekly_running(&inputs),
        zones_runs: weekly_zones(&zt, true),
        zones_all: weekly_zones(&zt, false),
        runs,
    })
}

/// Recovery trends for `[to − days + 1, to]`.
pub async fn recovery(
    store: &Store,
    s: &Settings,
    to: NaiveDate,
    days: i64,
) -> Result<Vec<RecoveryDay>> {
    let from = to - Duration::days(days.clamp(7, 3 * 365) - 1);
    let hrv = hrv_series(store, from, to).await?;
    let rhr = rhr_series(store, from, to).await?;
    let sleep = series(store, metric::SLEEP_S, from, to).await?;
    let l = loads(store, s, from - Duration::days(1), to).await?;
    let rec: BTreeMap<NaiveDate, _> = {
        let mut m = BTreeMap::new();
        for r in store.recoveries(from, to).await? {
            if r.source == Source::Whoop || !m.contains_key(&r.date_local) {
                m.insert(r.date_local, r.recovery);
            }
        }
        m
    };
    Ok(from
        .iter_days()
        .take_while(|d| *d <= to)
        .map(|d| {
            let r = rec.get(&d);
            RecoveryDay {
                date: d,
                score: r.and_then(|r| r.score),
                hrv_ms: hrv.get(&d).map(|(v, _)| *v),
                rhr: rhr.get(&d).map(|(v, _)| *v),
                sleep_s: r.and_then(|r| r.sleep_s).or(sleep.get(&d).map(|(v, _)| *v)),
                sleep_perf: r.and_then(|r| r.sleep_perf),
                prev_load: l.get(&(d - Duration::days(1))).copied().unwrap_or(0.0),
            }
        })
        .collect())
}

/// One source record behind a canonical activity (Activities screen, merge/unmerge).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct RawSummary {
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: i64,
    pub source: Source,
    pub source_app: Option<String>,
    pub sport_raw: String,
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub start_utc: DateTime<Utc>,
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub end_utc: DateTime<Utc>,
    pub distance_m: Option<f64>,
    pub avg_hr: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct ActivityItem {
    pub activity: Activity,
    pub load_method: Option<String>,
    pub raws: Vec<RawSummary>,
}

/// Canonical activities with local date in `[from, to]`, newest first, with their source records.
pub async fn activities(
    store: &Store,
    s: &Settings,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<ActivityItem>> {
    let mut out = Vec::new();
    for r in activities_on(store, s, from, to).await? {
        let mut raws = Vec::with_capacity(r.raw_ids.len());
        for id in &r.raw_ids {
            if let Some(row) = store.raw_activity(*id).await? {
                let x = row.raw;
                raws.push(raw_summary(row.id, x));
            }
        }
        out.push(ActivityItem {
            activity: r.activity,
            load_method: r.load_method,
            raws,
        });
    }
    Ok(out)
}

fn raw_summary(id: i64, x: baseline_core::model::RawActivity) -> RawSummary {
    RawSummary {
        id,
        source: x.source,
        source_app: x.source_app,
        sport_raw: x.sport_raw,
        start_utc: x.start_utc,
        end_utc: x.end_utc,
        distance_m: x.distance_m,
        avg_hr: x.avg_hr,
    }
}

/// Records in `[from, to]` that belong to no activity and are not mirrors: held back next to a
/// user-locked activity (or left by an unmerge). The Activities screen asks the user to place them.
pub async fn unlinked_records(
    store: &Store,
    s: &Settings,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<RawSummary>> {
    let (lo, hi) = (day_start(s, from), day_start(s, to) + Duration::days(1));
    let mut out = Vec::new();
    for id in store.unlinked_raw_ids().await? {
        let Some(row) = store.raw_activity(id).await? else {
            continue;
        };
        if baseline_core::dedup::is_mirror(&row.raw)
            || row.raw.start_utc < lo
            || row.raw.start_utc >= hi
        {
            continue;
        }
        out.push(raw_summary(row.id, row.raw));
    }
    out.sort_by_key(|r| std::cmp::Reverse(r.start_utc));
    Ok(out)
}
