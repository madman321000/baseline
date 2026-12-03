//! HAE export → `MetricPoint`s and `RawActivity`s. Pure; snapshot-tested on fixtures.
//!
//! Metric samples are returned individually (not summed per day): the store keeps every sample and
//! recomputes each touched day, so a day delivered across several requests adds up correctly.

use std::collections::BTreeMap;

use baseline_core::aggregate::{aggregate, day_agg};
use baseline_core::model::{metric, DailyMetric, HrDetail, MetricPoint, RawActivity, Source};
use baseline_core::sport::sport_family;
use baseline_core::zones::HrSample;
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use serde::Serialize;
use serde_json::{Map, Value};

use super::model::{Export, Qty, Workout};

#[derive(Debug, thiserror::Error)]
pub enum HaeError {
    /// Only the error class and position are kept: serde messages can quote payload fragments.
    #[error(
        "not a Health Auto Export JSON payload ({kind} error at line {line}, column {column})"
    )]
    Json {
        kind: String,
        line: usize,
        column: usize,
    },
}

impl From<serde_json::Error> for HaeError {
    fn from(e: serde_json::Error) -> Self {
        HaeError::Json {
            kind: format!("{:?}", e.classify()).to_lowercase(),
            line: e.line(),
            column: e.column(),
        }
    }
}

/// A workout plus its HR samples (seconds from start), for zone-time computation once zones are known.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ParsedWorkout {
    pub raw: RawActivity,
    #[serde(skip)]
    pub payload_json: String,
    pub hr_samples: Vec<(f64, f64)>,
}

impl ParsedWorkout {
    pub fn hr_samples(&self) -> Vec<HrSample> {
        self.hr_samples
            .iter()
            .map(|(t_s, hr)| HrSample { t_s: *t_s, hr: *hr })
            .collect()
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct HaeParsed {
    pub points: Vec<MetricPoint>,
    pub workouts: Vec<ParsedWorkout>,
    /// Metric names we don't ingest (reported, not an error).
    pub skipped_metrics: Vec<String>,
    /// Workouts not ingested and why (e.g. export version 1 without ids).
    pub skipped_workouts: Vec<String>,
    /// Data points / workouts that could not be parsed or had impossible values.
    pub bad_points: usize,
    /// Metrics sent as individual readings while "Summarize Data" is set on: Baseline's setting likely
    /// doesn't match HAE's (a lone midnight bucket would then be taken for a whole day).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unsummarized: Vec<String>,
}

impl HaeParsed {
    /// What this payload alone says per day (for tests and previews; the store recomputes days from
    /// every stored sample).
    pub fn daily(&self) -> Vec<DailyMetric> {
        type Samples<'a> = (Vec<(DateTime<Utc>, f64)>, &'a str);
        let mut by: BTreeMap<(NaiveDate, &str, &str), Samples> = BTreeMap::new();
        for p in &self.points {
            by.entry((p.date_local, p.metric.as_str(), p.source_app.as_str()))
                .or_insert_with(|| (Vec::new(), p.unit.as_str()))
                .0
                .push((p.start_utc, p.value));
        }
        by.into_iter()
            .filter_map(|((date, m, app), (samples, unit))| {
                Some(DailyMetric {
                    date_local: date,
                    source: Source::AppleHealth,
                    metric: m.to_string(),
                    value: aggregate(day_agg(m), &samples)?,
                    unit: unit.to_string(),
                    source_app: app.to_string(),
                })
            })
            .collect()
    }

    /// UTC span covered by this payload's workouts and metric days (days widened by one each side,
    /// since a local day can straddle two UTC days).
    pub fn window(&self) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
        let mut span: Option<(DateTime<Utc>, DateTime<Utc>)> = None;
        let mut add = |a: DateTime<Utc>, b: DateTime<Utc>| {
            span = Some(span.map_or((a, b), |(lo, hi)| (lo.min(a), hi.max(b))));
        };
        for w in &self.workouts {
            add(w.raw.start_utc, w.raw.end_utc);
        }
        for p in &self.points {
            let midnight = p.date_local.and_time(chrono::NaiveTime::MIN).and_utc();
            add(
                midnight - chrono::Duration::days(1),
                midnight + chrono::Duration::days(2),
            );
        }
        span
    }
}

/// `yyyy-MM-dd HH:mm:ss Z`, e.g. `2024-02-06 14:30:00 -0800`. Also accepts RFC 3339.
pub fn parse_date(s: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M:%S %z")
        .ok()
        .or_else(|| DateTime::parse_from_rfc3339(s.trim()).ok())
}

/// HAE metric name (snake_case of the Health display name) → (canonical key, unit).
/// Several aliases are accepted where the exact identifier is UNVERIFIED (see docs/sources.md).
/// How a day's samples combine is `core::aggregate::day_agg`.
fn metric_spec(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "active_energy" | "active_energy_burned" => (metric::ACTIVE_ENERGY_KCAL, "kcal"),
        "basal_energy_burned" | "basal_energy" | "resting_energy" => {
            (metric::BASAL_ENERGY_KCAL, "kcal")
        }
        "step_count" | "steps" => (metric::STEPS, "count"),
        "resting_heart_rate" => (metric::RESTING_HR, "bpm"),
        "heart_rate_variability" | "heart_rate_variability_sdnn" => (metric::HRV_MS, "ms"),
        "vo2_max" => (metric::VO2_MAX, "ml/kg/min"),
        "weight_body_mass" | "body_mass" | "weight" => (metric::WEIGHT_KG, "kg"),
        "body_fat_percentage" => (metric::BODY_FAT_PCT, "%"),
        "dietary_energy" => (metric::DIETARY_ENERGY_KCAL, "kcal"),
        "protein" => (metric::PROTEIN_G, "g"),
        "carbohydrates" => (metric::CARBS_G, "g"),
        "total_fat" => (metric::FAT_G, "g"),
        "fiber" | "dietary_fiber" => (metric::FIBER_G, "g"),
        "dietary_water" | "water" => (metric::WATER_ML, "mL"),
        _ => return None,
    })
}

/// Convert `v` in `from` units to our canonical unit for `key`. `None` if the unit is unknown.
fn convert(key: &str, v: f64, from: &str) -> Option<f64> {
    let u = from.trim().to_ascii_lowercase();
    let energy = |v: f64| match u.as_str() {
        // HealthKit's "Cal" is the food calorie, i.e. kcal.
        "kcal" | "cal" | "" => Some(v),
        "kj" => Some(v / 4.184),
        _ => None,
    };
    match key {
        k if k == metric::ACTIVE_ENERGY_KCAL
            || k == metric::BASAL_ENERGY_KCAL
            || k == metric::DIETARY_ENERGY_KCAL =>
        {
            energy(v)
        }
        k if k == metric::WEIGHT_KG => match u.as_str() {
            "kg" | "" => Some(v),
            "lb" | "lbs" => Some(v * 0.453_592_37),
            "g" => Some(v / 1000.0),
            "st" => Some(v * 6.350_293_18),
            _ => None,
        },
        // HealthKit stores body fat as a fraction; HAE may export either form. Below 1 can only be a
        // fraction (no one has under 1% body fat).
        k if k == metric::BODY_FAT_PCT => Some(if v < 1.0 { v * 100.0 } else { v }),
        k if k == metric::PROTEIN_G
            || k == metric::CARBS_G
            || k == metric::FAT_G
            || k == metric::FIBER_G =>
        {
            match u.as_str() {
                "g" | "" => Some(v),
                "mg" => Some(v / 1000.0),
                "oz" => Some(v * 28.349_523_125),
                _ => None,
            }
        }
        k if k == metric::WATER_ML => match u.as_str() {
            "ml" | "" => Some(v),
            "l" => Some(v * 1000.0),
            "fl_oz_us" | "fl oz" | "floz" | "fl_oz" => Some(v * 29.573_529_562_5),
            "cup_us" => Some(v * 236.588_236_5),
            _ => None,
        },
        _ => Some(v),
    }
}

/// Plausible heart rate, bpm.
fn plausible_hr(v: f64) -> bool {
    (25.0..=250.0).contains(&v)
}

fn num(o: &Map<String, Value>, k: &str) -> Option<f64> {
    o.get(k).and_then(Value::as_f64)
}

fn date_of(o: &Map<String, Value>, k: &str) -> Option<DateTime<FixedOffset>> {
    o.get(k).and_then(Value::as_str).and_then(parse_date)
}

fn source_name(o: &Map<String, Value>) -> String {
    o.get("source")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

#[allow(clippy::too_many_arguments)] // private constructor; every field is distinct
fn point(
    key: &str,
    unit: &str,
    app: String,
    day: NaiveDate,
    start: DateTime<Utc>,
    end: Option<DateTime<Utc>>,
    value: f64,
    summary: bool,
) -> MetricPoint {
    MetricPoint {
        source: Source::AppleHealth,
        metric: key.to_string(),
        source_app: app,
        date_local: day,
        start_utc: start,
        end_utc: end,
        value,
        unit: unit.to_string(),
        summary,
    }
}

/// How HAE's automation is set up (Baseline's "Summarize Data" setting mirrors HAE's toggle).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseOptions {
    /// HAE "Summarize Data" is on: metrics arrive as one point per day at local midnight.
    pub summarized: bool,
}

impl Default for ParseOptions {
    fn default() -> ParseOptions {
        ParseOptions { summarized: true }
    }
}

/// HAE "Summarize Data" exports one point per day stamped at local midnight. With it on, a metric's
/// points from one app are day summaries when every one is at local 00:00:00 and no day has two;
/// otherwise (or with it off) they are individual readings. Decided per (metric, app), since apps are
/// independent. Never guessed with it off: a lone hourly bucket at 00:00 is a reading, not a summary.
/// (The store keeps one kind per day, so the two never add up.)
fn mark_summaries(
    points: &mut [MetricPoint],
    local_times: &[chrono::NaiveTime],
    opts: ParseOptions,
) -> bool {
    use std::collections::{BTreeMap, BTreeSet};
    let mut by_app: BTreeMap<String, (bool, BTreeSet<NaiveDate>)> = BTreeMap::new();
    for (p, t) in points.iter().zip(local_times) {
        let e = by_app
            .entry(p.source_app.clone())
            .or_insert((true, BTreeSet::new()));
        e.0 &= *t == chrono::NaiveTime::MIN && e.1.insert(p.date_local);
    }
    for p in points.iter_mut() {
        p.summary = opts.summarized && by_app.get(&p.source_app).is_some_and(|e| e.0);
    }
    opts.summarized && by_app.values().any(|e| !e.0)
}

/// [`parse_export_with`] with HAE's default setup (Summarize Data on).
pub fn parse_export(body: &[u8]) -> Result<HaeParsed, HaeError> {
    parse_export_with(body, ParseOptions::default())
}

pub fn parse_export_with(body: &[u8], opts: ParseOptions) -> Result<HaeParsed, HaeError> {
    let export: Export = serde_json::from_slice(body)?;
    let mut out = HaeParsed::default();

    let metrics = export
        .data
        .metrics
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let workouts = export
        .data
        .workouts
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !export.data.metrics.is_null() && !export.data.metrics.is_array() {
        out.bad_points += 1;
    }
    if !export.data.workouts.is_null() && !export.data.workouts.is_array() {
        out.bad_points += 1;
    }
    for m in metrics {
        let Some(mo) = m.as_object() else {
            out.bad_points += 1;
            continue;
        };
        let Some(name) = mo.get("name").and_then(Value::as_str) else {
            out.bad_points += 1;
            continue;
        };
        let units = mo.get("units").and_then(Value::as_str).unwrap_or("");
        let data = mo
            .get("data")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if name == "sleep_analysis" {
            parse_sleep(data, &mut out);
            continue;
        }
        let Some((key, unit)) = metric_spec(name) else {
            out.skipped_metrics.push(name.to_string());
            continue;
        };
        let mut pts: Vec<MetricPoint> = Vec::new();
        let mut local_times = Vec::new();
        for p in data {
            let Some(o) = p.as_object() else {
                out.bad_points += 1;
                continue;
            };
            let (Some(date), Some(q)) = (date_of(o, "date"), num(o, "qty")) else {
                out.bad_points += 1;
                continue;
            };
            let units = o.get("units").and_then(Value::as_str).unwrap_or(units);
            let v = convert(key, q, units).filter(|v| v.is_finite() && *v >= 0.0);
            let v = match v {
                Some(v) if key == metric::RESTING_HR && !plausible_hr(v) => None,
                v => v,
            };
            let Some(v) = v else {
                out.bad_points += 1;
                continue;
            };
            local_times.push(date.time());
            pts.push(point(
                key,
                unit,
                source_name(o),
                date.date_naive(),
                date.with_timezone(&Utc),
                None,
                v,
                false,
            ));
        }
        if mark_summaries(&mut pts, &local_times, opts) {
            out.unsummarized.push(name.to_string());
        }
        out.points.extend(pts);
    }

    for w in workouts {
        match serde_json::from_value::<Workout>(w.clone()) {
            Ok(wk) if wk.id.is_none() => out
                .skipped_workouts
                .push("workout without id (export version 1?) — use Export Version 2".into()),
            Ok(wk) => match parse_workout(&wk, w) {
                Some(p) => out.workouts.push(p),
                None => out.bad_points += 1,
            },
            Err(_) => out.bad_points += 1,
        }
    }
    out.points.sort_by(|a, b| {
        (a.date_local, &a.metric, &a.source_app, a.start_utc).cmp(&(
            b.date_local,
            &b.metric,
            &b.source_app,
            b.start_utc,
        ))
    });
    Ok(out)
}

/// One summarized sleep entry: (sleepStart if given, sleepEnd), hours.
type SleepEntry = ((Option<DateTime<Utc>>, DateTime<Utc>), f64);

/// Sleep: summarized (`totalSleep` hours per night) or per-segment (`value` + `qty` hours).
/// A night counts towards the local date it *ends* on (the wake-up day). Only asleep stages count.
fn parse_sleep(data: &[Value], out: &mut HaeParsed) {
    // (app, wake day) → (index of its point, the entries summed into it).
    let mut nights: std::collections::HashMap<(String, NaiveDate), (usize, Vec<SleepEntry>)> =
        std::collections::HashMap::new();
    for p in data {
        let Some(o) = p.as_object() else {
            out.bad_points += 1;
            continue;
        };
        let app = source_name(o);
        if let Some(total_h) = num(o, "totalSleep") {
            let end = date_of(o, "sleepEnd").or_else(|| date_of(o, "date"));
            // Keyed on the wake-up day (local midnight), not sleepStart: a re-export whose start moved
            // (late Watch samples merged by HealthKit) must replace the night, not add to it.
            match end {
                Some(e) if total_h.is_finite() && (0.0..=24.0).contains(&total_h) => {
                    let day = e.date_naive();
                    // Several summarized entries for one app and wake day (a night and a nap) add up;
                    // an entry overlapping one already seen (the same night re-sent) replaces it.
                    let start = date_of(o, "sleepStart").map(|t| t.with_timezone(&Utc));
                    let span = (start, e.with_timezone(&Utc));
                    if let Some((idx, entries)) = nights.get_mut(&(app.clone(), day)) {
                        let overlaps =
                            |a: &(Option<DateTime<Utc>>, DateTime<Utc>)| match (a.0, span.0) {
                                (Some(s1), Some(s2)) => s1 < span.1 && s2 < a.1,
                                _ => a.1 == span.1, // no start: only an identical end is the same night
                            };
                        // Every entry this one overlaps is the same night (or part of it): replace them all.
                        let before = entries.len();
                        entries.retain(|(sp, _)| !overlaps(sp));
                        out.bad_points += before - entries.len();
                        entries.push((span, total_h));
                        let sum: f64 = entries.iter().map(|(_, h)| h).sum();
                        if let Some(q) = out.points.get_mut(*idx) {
                            q.value = sum.min(24.0) * 3600.0;
                        }
                        continue;
                    }
                    nights.insert(
                        (app.clone(), day),
                        (out.points.len(), vec![(span, total_h)]),
                    );
                    let key = day
                        .and_time(chrono::NaiveTime::MIN)
                        .and_local_timezone(*e.offset());
                    let key = key
                        .single()
                        .map(|k| k.with_timezone(&Utc))
                        .unwrap_or(e.with_timezone(&Utc));
                    out.points.push(point(
                        metric::SLEEP_S,
                        "s",
                        app,
                        day,
                        key,
                        None,
                        total_h * 3600.0,
                        true,
                    ))
                }
                _ => out.bad_points += 1,
            }
        } else if let (Some(stage), Some(h)) =
            (o.get("value").and_then(Value::as_str), num(o, "qty"))
        {
            let asleep = matches!(stage, "Core" | "Deep" | "REM" | "Asleep" | "Unspecified");
            let start = date_of(o, "start").or_else(|| date_of(o, "startDate"));
            let end = date_of(o, "end").or_else(|| date_of(o, "endDate"));
            match (start, end) {
                (Some(s), Some(e)) if asleep && h.is_finite() && (0.0..=24.0).contains(&h) => {
                    out.points.push(point(
                        metric::SLEEP_S,
                        "s",
                        app,
                        e.date_naive(),
                        s.with_timezone(&Utc),
                        Some(e.with_timezone(&Utc)),
                        h * 3600.0,
                        false,
                    ))
                }
                (Some(_), Some(_)) if !asleep => {}
                _ => out.bad_points += 1,
            }
        } else {
            out.bad_points += 1;
        }
    }
}

fn distance_m(q: &Qty) -> Option<f64> {
    let v = q.value()?;
    let m = match q.units.trim().to_ascii_lowercase().as_str() {
        "m" => v,
        "km" => v * 1000.0,
        "mi" => v * 1609.344,
        "yd" => v * 0.9144,
        "ft" => v * 0.3048,
        _ => return None,
    };
    (m > 0.0).then_some(m)
}

/// Apple active energy is metabolic energy; stored as kJ.
fn energy_kj(q: &Qty) -> Option<f64> {
    let v = q.value()?;
    let kj = match q.units.trim().to_ascii_lowercase().as_str() {
        "kcal" | "cal" => v * 4.184,
        "kj" => v,
        _ => return None,
    };
    (kj >= 0.0).then_some(kj)
}

/// HAE groups workout HR by clock minute, so the first sample can be stamped up to a minute before
/// `start`; such samples are moved to offset 0 instead of dropped.
const EARLY_SAMPLE_S: f64 = 60.0;

fn hr_samples(data: Option<&Value>, start_utc: DateTime<Utc>, elapsed: f64) -> Vec<(f64, f64)> {
    let Some(points) = data.and_then(Value::as_array) else {
        return Vec::new();
    };
    points
        .iter()
        .filter_map(|p| {
            let o = p.as_object()?;
            let t = date_of(o, "date")?.with_timezone(&Utc);
            let bpm = num(o, "Avg")
                .or_else(|| num(o, "qty"))
                .filter(|v| plausible_hr(*v))?;
            let off = (t - start_utc).num_milliseconds() as f64 / 1000.0;
            if (-EARLY_SAMPLE_S..0.0).contains(&off) {
                return Some((0.0, bpm));
            }
            (off >= 0.0 && off <= elapsed).then_some((off, bpm))
        })
        .collect()
}

fn parse_workout(w: &Workout, raw_json: &Value) -> Option<ParsedWorkout> {
    let start = parse_date(w.start.as_deref()?)?;
    let end = parse_date(w.end.as_deref()?)?;
    if end <= start {
        return None;
    }
    let name = w.name.clone().unwrap_or_default();
    let start_utc: DateTime<Utc> = start.with_timezone(&Utc);
    let end_utc: DateTime<Utc> = end.with_timezone(&Utc);
    let elapsed = (end_utc - start_utc).num_milliseconds() as f64 / 1000.0;
    let source_app = match &w.source {
        Some(Value::Object(o)) => o.get("name").and_then(Value::as_str).map(str::to_string),
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    let hr = w.heart_rate.as_ref();
    let pick = |direct: &Option<Qty>, nested: Option<&Qty>| {
        direct
            .as_ref()
            .and_then(Qty::value)
            .or(nested.and_then(Qty::value))
            .filter(|v| plausible_hr(*v))
    };
    let avg_hr = pick(&w.avg_heart_rate, hr.and_then(|h| h.avg.as_ref()));
    let max_hr = pick(&w.max_heart_rate, hr.and_then(|h| h.max.as_ref()));
    let hr_samples = hr_samples(w.heart_rate_data.as_ref(), start_utc, elapsed);
    let hr_detail = if hr_samples.len() >= 2 {
        HrDetail::Samples
    } else if avg_hr.is_some() {
        HrDetail::Summary
    } else {
        HrDetail::None
    };
    let moving_s = w
        .duration
        .as_ref()
        .and_then(Value::as_f64)
        .filter(|d| d.is_finite() && *d > 0.0);
    // Drop bulky route data from the stored payload.
    let mut payload = raw_json.clone();
    if let Some(o) = payload.as_object_mut() {
        o.remove("route");
    }
    Some(ParsedWorkout {
        raw: RawActivity {
            source: Source::AppleHealth,
            source_id: w.id.clone()?,
            start_utc,
            end_utc,
            sport_family: sport_family(Source::AppleHealth, &name),
            sport_raw: name,
            distance_m: w.distance.as_ref().and_then(distance_m),
            moving_s,
            elapsed_s: Some(elapsed),
            avg_hr,
            max_hr,
            kj: w.active_energy_burned.as_ref().and_then(energy_kj),
            strain: None,
            zone_time: None,
            hr_detail,
            source_app,
        },
        payload_json: payload.to_string(),
        hr_samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let d = parse_date("2024-02-06 14:30:00 -0800").unwrap();
        assert_eq!(
            d.with_timezone(&Utc).to_rfc3339(),
            "2024-02-06T22:30:00+00:00"
        );
        assert!(parse_date("2024-02-06T14:30:00Z").is_some());
        assert!(parse_date("yesterday").is_none());
    }

    #[test]
    fn unit_conversion() {
        assert_eq!(
            convert(metric::WEIGHT_KG, 100.0, "lb").map(|v| (v * 1000.0).round()),
            Some(45359.0)
        );
        let kcal = convert(metric::DIETARY_ENERGY_KCAL, 418.4, "kJ").unwrap();
        assert!((kcal - 100.0).abs() < 1e-9);
        assert_eq!(convert(metric::BODY_FAT_PCT, 0.18, "%"), Some(18.0));
        assert_eq!(convert(metric::WATER_ML, 1.5, "L"), Some(1500.0));
        assert_eq!(convert(metric::PROTEIN_G, 1.0, "furlong"), None);
    }

    #[test]
    fn not_hae() {
        assert!(parse_export(b"{\"nope\":1}").is_err());
        let empty = parse_export(br#"{"data":{}}"#).unwrap();
        assert!(empty.points.is_empty() && empty.workouts.is_empty());
    }

    #[test]
    fn same_day_samples_aggregate_per_app() {
        let body = br#"{"data":{"metrics":[
          {"name":"protein","units":"g","data":[
            {"date":"2026-12-01 08:00:00 -0800","qty":30,"source":"MacroFactor"},
            {"date":"2026-12-01 13:00:00 -0800","qty":45.5,"source":"MacroFactor"},
            {"date":"2026-12-01 13:00:00 -0800","qty":10,"source":"Other"}]},
          {"name":"resting_heart_rate","units":"count/min","data":[
            {"date":"2026-12-01 00:00:00 -0800","qty":50,"source":"Apple Watch"},
            {"date":"2026-12-01 12:00:00 -0800","qty":54,"source":"Apple Watch"}]},
          {"name":"blood_pressure","units":"mmHg","data":[]}]}}"#;
        let p = parse_export(body).unwrap();
        let get = |k: &str, app: &str| {
            p.daily()
                .iter()
                .find(|m| m.metric == k && m.source_app == app)
                .map(|m| m.value)
        };
        assert_eq!(get(metric::PROTEIN_G, "MacroFactor"), Some(75.5));
        assert_eq!(get(metric::PROTEIN_G, "Other"), Some(10.0));
        assert_eq!(get(metric::RESTING_HR, "Apple Watch"), Some(52.0));
        assert_eq!(p.skipped_metrics, vec!["blood_pressure"]);
    }

    #[test]
    fn sleep_segments_sum_asleep_stages_on_wake_day() {
        let body = br#"{"data":{"metrics":[{"name":"sleep_analysis","units":"hr","data":[
          {"start":"2026-12-01 23:00:00 -0800","end":"2026-12-02 01:00:00 -0800","qty":2,"value":"Core","source":"Apple Watch"},
          {"start":"2026-12-02 01:00:00 -0800","end":"2026-12-02 01:30:00 -0800","qty":0.5,"value":"Awake","source":"Apple Watch"},
          {"start":"2026-12-02 01:30:00 -0800","end":"2026-12-02 03:00:00 -0800","qty":1.5,"value":"Deep","source":"Apple Watch"},
          {"start":"2026-12-01 22:30:00 -0800","end":"2026-12-02 06:00:00 -0800","qty":7.5,"value":"In Bed","source":"Apple Watch"}]}]}}"#;
        let p = parse_export(body).unwrap();
        assert_eq!(p.daily().len(), 1);
        assert_eq!(
            p.daily()[0].date_local,
            NaiveDate::from_ymd_opt(2026, 12, 2).unwrap()
        );
        assert_eq!(p.daily()[0].value, 3.5 * 3600.0);
    }

    #[test]
    fn last_is_latest_timestamp_not_array_order() {
        let body = br#"{"data":{"metrics":[{"name":"weight_body_mass","units":"kg","data":[
          {"date":"2026-12-01 20:00:00 -0800","qty":81,"source":"Scale"},
          {"date":"2026-12-01 07:00:00 -0800","qty":80,"source":"Scale"}]}]}}"#;
        assert_eq!(parse_export(body).unwrap().daily()[0].value, 81.0);
    }

    #[test]
    fn impossible_values_are_bad_points() {
        let body = br#"{"data":{"metrics":[
          {"name":"step_count","units":"count","data":[{"date":"2026-12-01 08:00:00 -0800","qty":-5000}]},
          {"name":"resting_heart_rate","units":"count/min","data":[{"date":"2026-12-01 08:00:00 -0800","qty":0}]},
          {"name":"protein","units":"g","data":{}},
          42],
          "workouts":[{"id":"w","name":"Outdoor Run","start":"2026-12-01 07:00:00 -0800","end":"2026-12-01 07:30:00 -0800",
            "activeEnergyBurned":{"qty":-100,"units":"kcal"},"avgHeartRate":{"qty":-1,"units":"bpm"},
            "maxHeartRate":{"units":"bpm"},"distance":{"units":"km"},
            "heartRateData":[{"Avg":150},{"date":"2026-12-01 06:59:30 -0800","Avg":120},{"date":"2026-12-01 07:10:00 -0800","Avg":140}]},
            {"name":"Running","start":"2026-12-01 07:00:00 -0800","end":"2026-12-01 07:30:00 -0800"}]}}"#;
        let p = parse_export(body).unwrap();
        assert!(p.points.is_empty());
        assert_eq!(
            p.bad_points, 3,
            "negative steps, 0 bpm RHR, non-object metric"
        );
        assert_eq!(
            p.workouts.len(),
            1,
            "odd optional fields don't drop the workout"
        );
        let w = &p.workouts[0];
        assert_eq!(
            (w.raw.kj, w.raw.avg_hr, w.raw.max_hr, w.raw.distance_m),
            (None, None, None, None)
        );
        // Undated sample skipped; the one 30 s before start is clamped to 0.
        assert_eq!(w.hr_samples, vec![(0.0, 120.0), (600.0, 140.0)]);
        assert_eq!(
            p.skipped_workouts.len(),
            1,
            "v1 workout without id is reported"
        );
    }

    #[test]
    fn json_error_does_not_echo_payload() {
        let e = parse_export(br#"{"data":"SECRET-FOOD"}"#)
            .unwrap_err()
            .to_string();
        assert!(!e.contains("SECRET"), "{e}");
    }

    #[test]
    fn summary_detection() {
        let body = br#"{"data":{"metrics":[
          {"name":"step_count","units":"count","data":[
            {"date":"2026-12-01 00:00:00 -0800","qty":9000,"source":"iPhone"},
            {"date":"2026-12-02 00:00:00 -0800","qty":8000,"source":"iPhone"}]},
          {"name":"protein","units":"g","data":[
            {"date":"2026-12-01 00:00:00 -0800","qty":30,"source":"MacroFactor"},
            {"date":"2026-12-01 12:00:00 -0800","qty":40,"source":"MacroFactor"}]}],
          "workouts":{"not":"an array"}}}"#;
        let p = parse_export(body).unwrap();
        let steps: Vec<bool> = p
            .points
            .iter()
            .filter(|x| x.metric == "steps")
            .map(|x| x.summary)
            .collect();
        let protein: Vec<bool> = p
            .points
            .iter()
            .filter(|x| x.metric == "protein_g")
            .map(|x| x.summary)
            .collect();
        assert_eq!(steps, vec![true, true]);
        assert_eq!(
            protein,
            vec![false, false],
            "a midnight reading among readings is a reading"
        );
        assert_eq!(p.bad_points, 1, "non-array workouts is counted, not fatal");
    }

    #[test]
    fn summary_detection_is_per_app_and_follows_the_setting() {
        // App A sends its day summary, app B a reading: A stays a summary (finding C).
        let body = br#"{"data":{"metrics":[{"name":"dietary_energy","units":"kcal","data":[
            {"date":"2026-12-01 00:00:00 -0800","qty":1200,"source":"A"},
            {"date":"2026-12-01 10:00:00 -0800","qty":300,"source":"B"}]}]}}"#;
        let p = parse_export(body).unwrap();
        let kinds: Vec<(&str, bool)> = p
            .points
            .iter()
            .map(|x| (x.source_app.as_str(), x.summary))
            .collect();
        assert_eq!(kinds, vec![("A", true), ("B", false)]);
        // With HAE's Summarize Data off, a lone 00:00 hourly bucket is a reading (finding B).
        let body = br#"{"data":{"metrics":[{"name":"step_count","units":"count","data":[
            {"date":"2026-12-02 00:00:00 -0800","qty":12,"source":"iPhone"}]}]}}"#;
        let off = parse_export_with(body, ParseOptions { summarized: false }).unwrap();
        assert!(!off.points[0].summary);
        assert!(parse_export(body).unwrap().points[0].summary);
    }

    #[test]
    fn readings_with_summarize_on_are_reported() {
        let body = br#"{"data":{"metrics":[{"name":"dietary_energy","units":"kcal","data":[
            {"date":"2026-12-01 00:00:00 -0800","qty":1200,"source":"A"},
            {"date":"2026-12-01 10:00:00 -0800","qty":300,"source":"B"}]}]}}"#;
        assert_eq!(
            parse_export(body).unwrap().unsummarized,
            vec!["dietary_energy"]
        );
        let off = parse_export_with(body, ParseOptions { summarized: false }).unwrap();
        assert!(off.unsummarized.is_empty());
    }

    #[test]
    fn night_and_nap_summaries_on_one_day_add_up() {
        let body = br#"{"data":{"metrics":[{"name":"sleep_analysis","units":"hr","data":[
            {"date":"2026-12-02 00:00:00 -0800","totalSleep":7.0,"sleepStart":"2026-12-01 23:00:00 -0800",
             "sleepEnd":"2026-12-02 06:30:00 -0800","source":"Apple Watch"},
            {"date":"2026-12-02 00:00:00 -0800","totalSleep":1.0,"sleepStart":"2026-12-02 13:00:00 -0800",
             "sleepEnd":"2026-12-02 14:10:00 -0800","source":"Apple Watch"}]}]}}"#;
        let p = parse_export(body).unwrap();
        let sleep: Vec<f64> = p
            .points
            .iter()
            .filter(|x| x.metric == metric::SLEEP_S)
            .map(|x| x.value)
            .collect();
        assert_eq!(sleep, vec![8.0 * 3600.0]);
    }
}
