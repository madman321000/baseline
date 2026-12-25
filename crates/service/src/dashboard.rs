//! Dashboard queries: store rows + `core` metrics → DTOs for the UI. The UI renders these as-is.

use std::collections::BTreeMap;

use baseline_connectors::strava::parse::{ActivityStreams, STREAM_KIND};
use baseline_core::dedup::pick_daily;
use baseline_core::metrics::fuel::{fuel_day, weight_change_7d, weight_trend, FuelDay};
use baseline_core::metrics::readiness::{compare_to_baseline, trend_arrow, Arrow, BaselineCompare};
use baseline_core::metrics::running::{weekly_running, RunInput, WeeklyRunning};
use baseline_core::metrics::strength::{
    all_time_pr, best_per_workout, percent_change, relative_strength, series as lift_series,
    total_volume_kg, SetKind, StrengthSet, LONG_WINDOW_DAYS, SHORT_WINDOW_DAYS,
};
use baseline_core::metrics::trimp::{default_hr, HrParams};
use baseline_core::metrics::weekly_zones::{weekly_zones, WeeklyZones};
use baseline_core::metrics::weight_goal::{weight_goal, WeightGoal, MONTH_DAYS};
use baseline_core::metrics::{acwr_band, daily_load, pmc, AcwrBand, LoadPoint};
use baseline_core::model::{metric, Activity, Source, SportFamily};
use baseline_store::{ActivityRow, NewStrengthSet, Store};
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};
use serde::Serialize;

use crate::settings::{Settings, StrengthUnit};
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

const BODYWEIGHT_WINDOW_DAYS: i64 = 14;
const OTHER_MUSCLE: &str = "Other";

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct LiftStrength {
    pub exercise: String,
    pub is_main: bool,
    pub e1rm: Vec<DayValue>,
    pub pr: Option<f64>,
    pub change_28d_pct: Option<f64>,
    pub change_84d_pct: Option<f64>,
}

/// Best e1RM divided by bodyweight per workout; workouts without a bodyweight are left out.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct RelativeStrength {
    pub exercise: String,
    pub points: Vec<DayValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct MuscleVolume {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub week_start: NaiveDate,
    pub muscle: String,
    pub sets: u32,
    pub load_reps: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Strength {
    pub unit: StrengthUnit,
    pub lifts: Vec<LiftStrength>,
    pub relative: Vec<RelativeStrength>,
    pub weekly_volume: Vec<MuscleVolume>,
    /// Every ISO week the volume window covers, oldest first, ending at the week of `to`.
    #[cfg_attr(feature = "ts", ts(type = "Array<string>"))]
    pub volume_weeks: Vec<NaiveDate>,
}

struct Workout {
    date: NaiveDate,
    own_bodyweight: Option<f64>,
    sets: Vec<(StrengthSet, String)>,
    unloaded_sets: Vec<String>,
}

fn positive(v: Option<f64>) -> Option<f64> {
    v.filter(|v| v.is_finite() && *v > 0.0)
}

fn set_kind(name: &str) -> Option<SetKind> {
    match name {
        "normal" => Some(SetKind::Normal),
        "warmup" => Some(SetKind::Warmup),
        "dropset" => Some(SetKind::Dropset),
        _ => None,
    }
}

fn local_date(s: &Settings, at: DateTime<Utc>) -> NaiveDate {
    s.tz().from_utc_datetime(&at.naive_utc()).date_naive()
}

fn workouts(rows: Vec<NewStrengthSet>, s: &Settings, to: NaiveDate) -> Vec<Workout> {
    let catalog = s.lift_catalog();
    let mut by_start: BTreeMap<DateTime<Utc>, Workout> = BTreeMap::new();
    for row in rows {
        let date = local_date(s, row.workout_start);
        if date > to {
            continue;
        }
        let workout = by_start
            .entry(row.workout_start)
            .or_insert_with(|| Workout {
                date,
                own_bodyweight: None,
                sets: Vec::new(),
                unloaded_sets: Vec::new(),
            });
        workout.own_bodyweight = workout.own_bodyweight.or(positive(row.bodyweight_kg));
        let muscle = row
            .category
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .unwrap_or(OTHER_MUSCLE)
            .to_string();
        let reps = row
            .reps
            .and_then(|r| u32::try_from(r).ok())
            .filter(|r| *r > 0);
        let Some(kind) = set_kind(&row.set_type) else {
            continue;
        };
        let (Some(load_kg), Some(reps)) = (row.load_kg.filter(|l| l.is_finite()), reps) else {
            let timed = row.duration_s.is_some_and(|d| d > 0);
            if kind != SetKind::Warmup && (reps.is_some() || timed) {
                workout.unloaded_sets.push(muscle);
            }
            continue;
        };
        workout.sets.push((
            StrengthSet {
                exercise: catalog.canonical(&row.exercise),
                load_kg,
                reps,
                kind,
                workout_start: row.workout_start,
            },
            muscle,
        ));
    }
    by_start.into_values().collect()
}

fn nearest_within_window(by_day: &BTreeMap<NaiveDate, f64>, d: NaiveDate) -> Option<f64> {
    let lo = d - Duration::days(BODYWEIGHT_WINDOW_DAYS);
    let hi = d + Duration::days(BODYWEIGHT_WINDOW_DAYS);
    by_day
        .range(lo..=hi)
        .min_by_key(|(day, _)| ((**day - d).num_days().abs(), **day))
        .map(|(_, v)| *v)
}

fn bodyweight_for(
    w: &Workout,
    repcount: &BTreeMap<NaiveDate, f64>,
    apple: &BTreeMap<NaiveDate, f64>,
) -> Option<f64> {
    w.own_bodyweight
        .or_else(|| nearest_within_window(repcount, w.date))
        .or_else(|| nearest_within_window(apple, w.date))
}

async fn apple_body_mass(
    store: &Store,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<BTreeMap<NaiveDate, f64>> {
    let rows: Vec<_> = store
        .daily_metrics(metric::WEIGHT_KG, from, to)
        .await?
        .into_iter()
        .filter(|r| r.source == Source::AppleHealth)
        .collect();
    Ok(pick_daily(&rows)
        .into_iter()
        .filter_map(|r| positive(Some(r.value)).map(|v| (r.date_local, v)))
        .collect())
}

fn lift_order(s: &Settings) -> Vec<String> {
    let catalog = s.lift_catalog();
    let mut seen = std::collections::HashSet::new();
    s.main_lifts
        .iter()
        .chain(&s.tracked_lifts)
        .map(|l| catalog.canonical(l))
        .filter(|l| seen.insert(l.clone()))
        .collect()
}

/// e1RM, PRs, relative strength and weekly muscle volume up to `to`; volume covers the last
/// `weeks` ISO weeks. Computed in kg and converted to the strength unit at the end.
pub async fn strength(store: &Store, s: &Settings, to: NaiveDate, weeks: i64) -> Result<Strength> {
    let workouts = workouts(store.strength_sets().await?, s, to);
    let (first, last) = (
        workouts.first().map_or(to, |w| w.date),
        workouts.last().map_or(to, |w| w.date),
    );
    let apple = apple_body_mass(
        store,
        first - Duration::days(BODYWEIGHT_WINDOW_DAYS),
        last + Duration::days(BODYWEIGHT_WINDOW_DAYS),
    )
    .await?;
    let mut repcount = BTreeMap::new();
    for w in &workouts {
        if let Some(b) = w.own_bodyweight {
            repcount.entry(w.date).or_insert(b);
        }
    }

    let catalog = s.lift_catalog();
    let mut bests = Vec::new();
    let mut relative: BTreeMap<String, Vec<DayValue>> = BTreeMap::new();
    let mut volume: BTreeMap<(NaiveDate, String), (u32, f64)> = BTreeMap::new();
    let first_week = baseline_core::metrics::stats::iso_week_start(to)
        - Duration::weeks(weeks.clamp(1, 260) - 1);
    for w in &workouts {
        let bodyweight = bodyweight_for(w, &repcount, &apple);
        let sets: Vec<StrengthSet> = w.sets.iter().map(|(set, _)| set.clone()).collect();
        for best in best_per_workout(&sets, bodyweight) {
            if !catalog.is_tracked(&best.exercise) {
                continue;
            }
            if catalog.is_main(&best.exercise) {
                if let Some(v) = relative_strength(best.e1rm_kg, bodyweight) {
                    relative
                        .entry(best.exercise.clone())
                        .or_default()
                        .push(DayValue {
                            date: w.date,
                            value: v,
                        });
                }
            }
            bests.push(best);
        }
        let week = baseline_core::metrics::stats::iso_week_start(w.date);
        if week < first_week {
            continue;
        }
        let mut by_muscle: BTreeMap<&str, Vec<StrengthSet>> = BTreeMap::new();
        for (set, muscle) in &w.sets {
            if set.kind != SetKind::Warmup {
                by_muscle.entry(muscle).or_default().push(set.clone());
            }
        }
        for muscle in &w.unloaded_sets {
            volume.entry((week, muscle.clone())).or_default().0 += 1;
        }
        for (muscle, sets) in by_muscle {
            let slot = volume.entry((week, muscle.to_string())).or_default();
            slot.0 += u32::try_from(sets.len()).unwrap_or(u32::MAX);
            slot.1 += total_volume_kg(&sets, bodyweight);
        }
    }

    let now = day_start(s, to + Duration::days(1));
    let unit = s.strength_unit;
    let order = lift_order(s);
    let lifts = order
        .iter()
        .filter_map(|exercise| {
            let points = lift_series(&bests, exercise);
            if points.is_empty() {
                return None;
            }
            Some(LiftStrength {
                exercise: exercise.clone(),
                is_main: catalog.is_main(exercise),
                e1rm: points
                    .iter()
                    .map(|(at, v)| DayValue {
                        date: local_date(s, *at),
                        value: unit.from_kg(*v),
                    })
                    .collect(),
                pr: all_time_pr(&points).map(|v| unit.from_kg(v)),
                change_28d_pct: percent_change(&points, now, SHORT_WINDOW_DAYS),
                change_84d_pct: percent_change(&points, now, LONG_WINDOW_DAYS),
            })
        })
        .collect();
    let relative = order
        .into_iter()
        .filter_map(|exercise| {
            let points = relative.remove(&exercise)?;
            Some(RelativeStrength { exercise, points })
        })
        .collect();
    let weekly_volume = volume
        .into_iter()
        .map(|((week_start, muscle), (sets, kg_reps))| MuscleVolume {
            week_start,
            muscle,
            sets,
            load_reps: unit.from_kg(kg_reps),
        })
        .collect();
    let volume_weeks = (0..weeks.clamp(1, 260))
        .map(|i| first_week + Duration::weeks(i))
        .collect();
    Ok(Strength {
        unit,
        lifts,
        relative,
        weekly_volume,
        volume_weeks,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod strength_tests {
    use baseline_core::model::DailyMetric;
    use chrono::NaiveDate;

    use super::*;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn row(
        date: &str,
        exercise: &str,
        load: f64,
        reps: i64,
        kind: &str,
        category: &str,
        bodyweight: Option<f64>,
    ) -> NewStrengthSet {
        let start: DateTime<Utc> = format!("{date}T07:00:00Z").parse().unwrap();
        NewStrengthSet {
            row_hash: format!("{date}{exercise}{load}{reps}{kind}"),
            workout_start: start,
            workout_end: start + Duration::hours(1),
            exercise: exercise.into(),
            load_kg: Some(load),
            reps: Some(reps),
            duration_s: None,
            set_type: kind.into(),
            category: Some(category.into()),
            routine_name: None,
            bodyweight_kg: bodyweight,
            notes: String::new(),
        }
    }

    fn kg() -> Settings {
        Settings {
            strength_unit: StrengthUnit::Kg,
            ..Settings::default()
        }
    }

    async fn store_with(sets: &[NewStrengthSet]) -> Store {
        let store = Store::open_in_memory().await.unwrap();
        store
            .import_strength_sets("repcount", "a.csv", 1, sets, 0)
            .await
            .unwrap();
        store
    }

    async fn add_body_mass(store: &Store, date: &str, kg: f64) {
        store
            .upsert_daily_metric(&DailyMetric {
                date_local: d(date),
                source: Source::AppleHealth,
                metric: metric::WEIGHT_KG.into(),
                value: kg,
                unit: "kg".into(),
                source_app: String::new(),
            })
            .await
            .unwrap();
    }

    fn history() -> Vec<NewStrengthSet> {
        vec![
            row(
                "2026-09-01",
                "Bench Press",
                100.0,
                1,
                "normal",
                "Chest",
                Some(80.0),
            ),
            row(
                "2026-10-20",
                "Bench Press",
                120.0,
                1,
                "normal",
                "Chest",
                Some(80.0),
            ),
            row(
                "2026-11-20",
                "Bench Press",
                100.0,
                3,
                "normal",
                "Chest",
                None,
            ),
            row(
                "2026-11-27",
                "Bench Press",
                130.0,
                1,
                "normal",
                "Chest",
                Some(82.0),
            ),
            row(
                "2026-11-27",
                "Bench Press",
                100.0,
                5,
                "normal",
                "Chest",
                Some(82.0),
            ),
            row(
                "2026-11-27",
                "Bench Press",
                60.0,
                10,
                "warmup",
                "Chest",
                Some(82.0),
            ),
            row(
                "2026-11-27",
                "Pulldowns",
                50.0,
                10,
                "normal",
                "Back",
                Some(82.0),
            ),
            row(
                "2026-11-27",
                "Farmer Walk",
                40.0,
                10,
                "normal",
                "Back",
                Some(82.0),
            ),
        ]
    }

    #[tokio::test]
    async fn e1rm_series_pr_and_percent_changes() {
        let store = store_with(&history()).await;
        let out = strength(&store, &kg(), d("2026-12-04"), 8).await.unwrap();
        let bench = &out.lifts[0];
        assert_eq!(bench.exercise, "Bench Press");
        let values: Vec<_> = bench.e1rm.iter().map(|p| (p.date, p.value)).collect();
        assert_eq!(values[0], (d("2026-09-01"), 100.0));
        assert_eq!(values[1], (d("2026-10-20"), 120.0));
        assert!((values[2].1 - 110.0).abs() < 1e-9);
        assert_eq!(values[3], (d("2026-11-27"), 130.0));
        assert_eq!(bench.pr, Some(130.0));
        assert!((bench.change_28d_pct.unwrap() - 100.0 * 10.0 / 120.0).abs() < 1e-9);
        assert!((bench.change_84d_pct.unwrap() - 30.0).abs() < 1e-9);
    }

    #[tokio::test]
    async fn merged_names_make_one_lift_and_untracked_lifts_are_dropped() {
        let store = store_with(&history()).await;
        let out = strength(&store, &kg(), d("2026-12-04"), 8).await.unwrap();
        let names: Vec<_> = out.lifts.iter().map(|l| l.exercise.as_str()).collect();
        assert_eq!(names, ["Bench Press", "Lat pulldown"]);
        let pulldown = &out.lifts[1];
        assert!((pulldown.pr.unwrap() - 200.0 / 3.0).abs() < 1e-9);
    }

    #[tokio::test]
    async fn relative_strength_uses_own_then_nearest_repcount_bodyweight() {
        let store = store_with(&history()).await;
        let out = strength(&store, &kg(), d("2026-12-04"), 8).await.unwrap();
        assert_eq!(out.relative.len(), 1);
        let points: Vec<_> = out.relative[0].points.iter().map(|p| p.value).collect();
        assert_eq!(points.len(), 4);
        assert!((points[0] - 100.0 / 80.0).abs() < 1e-9);
        assert!((points[1] - 120.0 / 80.0).abs() < 1e-9);
        assert!((points[2] - 110.0 / 82.0).abs() < 1e-9);
    }

    #[tokio::test]
    async fn apple_health_body_mass_is_the_fallback_within_14_days() {
        let store = store_with(&[row(
            "2026-12-01",
            "Deadlift",
            100.0,
            1,
            "normal",
            "Back",
            None,
        )])
        .await;
        add_body_mass(&store, "2026-11-20", 90.0).await;
        add_body_mass(&store, "2026-12-10", 95.0).await;
        let out = strength(&store, &kg(), d("2026-12-04"), 8).await.unwrap();
        assert!((out.relative[0].points[0].value - 100.0 / 95.0).abs() < 1e-9);
    }

    #[tokio::test]
    async fn repcount_bodyweight_beats_apple_health() {
        let mut sets = vec![row(
            "2026-12-01",
            "Deadlift",
            100.0,
            1,
            "normal",
            "Back",
            None,
        )];
        sets.push(row(
            "2026-12-02",
            "Squat",
            50.0,
            1,
            "normal",
            "Legs",
            Some(80.0),
        ));
        let store = store_with(&sets).await;
        add_body_mass(&store, "2026-12-01", 90.0).await;
        let out = strength(&store, &kg(), d("2026-12-04"), 8).await.unwrap();
        assert!((out.relative[0].points[0].value - 100.0 / 80.0).abs() < 1e-9);
    }

    #[tokio::test]
    async fn no_bodyweight_within_14_days_leaves_relative_strength_out() {
        let store = store_with(&[row(
            "2026-12-01",
            "Deadlift",
            100.0,
            1,
            "normal",
            "Back",
            None,
        )])
        .await;
        add_body_mass(&store, "2026-11-10", 90.0).await;
        let out = strength(&store, &kg(), d("2026-12-04"), 8).await.unwrap();
        assert!(out.relative.is_empty());
        assert_eq!(out.lifts[0].pr, Some(100.0));
    }

    #[tokio::test]
    async fn weekly_volume_by_muscle_skips_warmups() {
        let store = store_with(&history()).await;
        let out = strength(&store, &kg(), d("2026-12-04"), 3).await.unwrap();
        let got: Vec<_> = out
            .weekly_volume
            .iter()
            .map(|v| (v.week_start, v.muscle.as_str(), v.sets, v.load_reps))
            .collect();
        assert_eq!(
            got,
            [
                (d("2026-11-16"), "Chest", 1, 300.0),
                (d("2026-11-23"), "Back", 2, 900.0),
                (d("2026-11-23"), "Chest", 2, 630.0),
            ]
        );
    }

    #[tokio::test]
    async fn volume_weeks_end_at_the_current_week_even_after_a_layoff() {
        let store = store_with(&history()).await;
        let out = strength(&store, &kg(), d("2026-12-24"), 3).await.unwrap();
        assert_eq!(
            out.volume_weeks,
            [d("2026-12-07"), d("2026-12-14"), d("2026-12-21")]
        );
        assert!(out.weekly_volume.is_empty());
    }

    #[tokio::test]
    async fn flags_main_lifts_apart_from_tracked_only_lifts() {
        let store = store_with(&[
            row(
                "2026-12-01",
                "Bench Press",
                100.0,
                1,
                "normal",
                "Chest",
                None,
            ),
            row(
                "2026-12-01",
                "Lat pulldown",
                50.0,
                1,
                "normal",
                "Back",
                None,
            ),
        ])
        .await;
        let out = strength(&store, &kg(), d("2026-12-04"), 4).await.unwrap();
        let flags: Vec<_> = out
            .lifts
            .iter()
            .map(|l| (l.exercise.as_str(), l.is_main))
            .collect();
        assert_eq!(flags, [("Bench Press", true), ("Lat pulldown", false)]);
    }

    #[tokio::test]
    async fn timed_and_unweighted_sets_count_as_sets_without_adding_load() {
        let mut plank = row("2026-11-24", "Plank", 0.0, 1, "normal", "Core", None);
        plank.load_kg = None;
        plank.reps = None;
        plank.duration_s = Some(60);
        let mut plank2 = plank.clone();
        plank2.row_hash = "plank2".into();
        let mut pullup = row("2026-11-24", "Pull Up", 0.0, 8, "normal", "Core", None);
        pullup.load_kg = None;
        let mut empty = plank.clone();
        empty.row_hash = "empty".into();
        empty.duration_s = None;
        let mut warm = plank.clone();
        warm.row_hash = "warm".into();
        warm.set_type = "warmup".into();
        let store = store_with(&[plank, plank2, pullup, empty, warm]).await;
        let out = strength(&store, &kg(), d("2026-12-04"), 3).await.unwrap();
        let got: Vec<_> = out
            .weekly_volume
            .iter()
            .map(|v| (v.week_start, v.muscle.as_str(), v.sets, v.load_reps))
            .collect();
        assert_eq!(got, [(d("2026-11-23"), "Core", 3, 0.0)]);
    }

    #[tokio::test]
    async fn values_convert_to_the_strength_unit_at_the_edge() {
        let store = store_with(&[row(
            "2026-12-01",
            "Bench Press",
            100.0,
            1,
            "normal",
            "Chest",
            Some(80.0),
        )])
        .await;
        let out = strength(&store, &Settings::default(), d("2026-12-04"), 4)
            .await
            .unwrap();
        assert_eq!(out.unit, StrengthUnit::Lb);
        assert!((out.lifts[0].pr.unwrap() - 220.462_262_185).abs() < 1e-6);
        assert!((out.weekly_volume[0].load_reps - 220.462_262_185).abs() < 1e-6);
        assert!((out.relative[0].points[0].value - 1.25).abs() < 1e-9);
    }
}
