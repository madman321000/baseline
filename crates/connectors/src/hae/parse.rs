//! HAE export → `DailyMetric`s and `RawActivity`s. Pure; snapshot-tested on fixtures.

use std::collections::BTreeMap;

use baseline_core::model::{metric, DailyMetric, HrDetail, RawActivity, Source};
use baseline_core::sport::sport_family;
use baseline_core::zones::HrSample;
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use serde::Serialize;
use serde_json::{Map, Value};

use super::model::{Export, Metric, Qty, Workout};

#[derive(Debug, thiserror::Error)]
pub enum HaeError {
    #[error("not a Health Auto Export JSON payload: {0}")]
    Json(#[from] serde_json::Error),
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
    pub daily: Vec<DailyMetric>,
    pub workouts: Vec<ParsedWorkout>,
    /// Metric names we don't ingest (reported, not an error).
    pub skipped_metrics: Vec<String>,
    /// Data points / workouts that could not be parsed (bad date, missing qty, …).
    pub bad_points: usize,
}

/// `yyyy-MM-dd HH:mm:ss Z`, e.g. `2024-02-06 14:30:00 -0800`. Also accepts RFC 3339.
pub fn parse_date(s: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M:%S %z")
        .ok()
        .or_else(|| DateTime::parse_from_rfc3339(s.trim()).ok())
}

/// How same-day samples of one metric are combined (per source app).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Agg {
    Sum,
    Mean,
    Last,
}

/// HAE metric name (snake_case of the Health display name) → (canonical key, unit, aggregation).
/// Several aliases are accepted where the exact identifier is UNVERIFIED (see docs/sources.md).
fn metric_spec(name: &str) -> Option<(&'static str, &'static str, Agg)> {
    Some(match name {
        "active_energy" | "active_energy_burned" => (metric::ACTIVE_ENERGY_KCAL, "kcal", Agg::Sum),
        "basal_energy_burned" | "basal_energy" | "resting_energy" => {
            (metric::BASAL_ENERGY_KCAL, "kcal", Agg::Sum)
        }
        "step_count" | "steps" => (metric::STEPS, "count", Agg::Sum),
        "resting_heart_rate" => (metric::RESTING_HR, "bpm", Agg::Mean),
        "heart_rate_variability" | "heart_rate_variability_sdnn" => {
            (metric::HRV_MS, "ms", Agg::Mean)
        }
        "vo2_max" => (metric::VO2_MAX, "ml/kg/min", Agg::Mean),
        "weight_body_mass" | "body_mass" | "weight" => (metric::WEIGHT_KG, "kg", Agg::Last),
        "body_fat_percentage" => (metric::BODY_FAT_PCT, "%", Agg::Last),
        "dietary_energy" => (metric::DIETARY_ENERGY_KCAL, "kcal", Agg::Sum),
        "protein" => (metric::PROTEIN_G, "g", Agg::Sum),
        "carbohydrates" => (metric::CARBS_G, "g", Agg::Sum),
        "total_fat" => (metric::FAT_G, "g", Agg::Sum),
        "fiber" | "dietary_fiber" => (metric::FIBER_G, "g", Agg::Sum),
        "dietary_water" | "water" => (metric::WATER_ML, "mL", Agg::Sum),
        _ => return None,
    })
}

/// Convert `v` in `from` units to our canonical unit for `key`. `None` if the unit is unknown.
fn convert(key: &str, v: f64, from: &str) -> Option<f64> {
    let u = from.trim().to_ascii_lowercase();
    let energy = |v: f64| match u.as_str() {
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
        k if k == metric::BODY_FAT_PCT => Some(if v <= 1.0 { v * 100.0 } else { v }),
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

fn num(o: &Map<String, Value>, k: &str) -> Option<f64> {
    o.get(k).and_then(Value::as_f64)
}

fn source_name(o: &Map<String, Value>) -> String {
    o.get("source")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

#[derive(Default)]
struct Acc {
    sum: f64,
    n: usize,
    last: f64,
}

pub fn parse_export(body: &[u8]) -> Result<HaeParsed, HaeError> {
    let export: Export = serde_json::from_slice(body)?;
    let mut out = HaeParsed::default();
    let mut acc: BTreeMap<(NaiveDate, &'static str, String), (Acc, Agg, &'static str)> =
        BTreeMap::new();

    for m in &export.data.metrics {
        if m.name == "sleep_analysis" {
            parse_sleep(m, &mut out);
            continue;
        }
        let Some((key, unit, agg)) = metric_spec(&m.name) else {
            out.skipped_metrics.push(m.name.clone());
            continue;
        };
        for p in &m.data {
            let Some(o) = p.as_object() else {
                out.bad_points += 1;
                continue;
            };
            let (Some(date), Some(q)) = (
                o.get("date").and_then(Value::as_str).and_then(parse_date),
                num(o, "qty"),
            ) else {
                out.bad_points += 1;
                continue;
            };
            let units = o.get("units").and_then(Value::as_str).unwrap_or(&m.units);
            let Some(v) = convert(key, q, units) else {
                out.bad_points += 1;
                continue;
            };
            let e = acc
                .entry((date.date_naive(), key, source_name(o)))
                .or_insert_with(|| (Acc::default(), agg, unit));
            e.0.sum += v;
            e.0.n += 1;
            e.0.last = v;
        }
    }
    for ((date, key, app), (a, agg, unit)) in acc {
        let value = match agg {
            Agg::Sum => a.sum,
            Agg::Mean => a.sum / a.n as f64,
            Agg::Last => a.last,
        };
        out.daily.push(DailyMetric {
            date_local: date,
            source: Source::AppleHealth,
            metric: key.to_string(),
            value,
            unit: unit.to_string(),
            source_app: app,
        });
    }

    for w in &export.data.workouts {
        match serde_json::from_value::<Workout>(w.clone()) {
            Ok(wk) => match parse_workout(&wk, w) {
                Some(p) => out.workouts.push(p),
                None => out.bad_points += 1,
            },
            Err(_) => out.bad_points += 1,
        }
    }
    out.daily.sort_by(|a, b| {
        (a.date_local, &a.metric, &a.source_app).cmp(&(b.date_local, &b.metric, &b.source_app))
    });
    Ok(out)
}

/// Sleep: summarized (`totalSleep` hours per day) or per-segment (`value` + `qty` hours).
/// Segments are attributed to the local date the segment *ends* (the wake-up day).
fn parse_sleep(m: &Metric, out: &mut HaeParsed) {
    let mut per_day: BTreeMap<(NaiveDate, String), f64> = BTreeMap::new();
    for p in &m.data {
        let Some(o) = p.as_object() else {
            out.bad_points += 1;
            continue;
        };
        let app = source_name(o);
        if let Some(total_h) = num(o, "totalSleep") {
            // summarized: `date` is the day; prefer sleepEnd's date when present
            let date = o
                .get("sleepEnd")
                .or_else(|| o.get("date"))
                .and_then(Value::as_str)
                .and_then(parse_date);
            match date {
                Some(d) => *per_day.entry((d.date_naive(), app)).or_insert(0.0) += total_h * 3600.0,
                None => out.bad_points += 1,
            }
        } else if let (Some(stage), Some(h)) =
            (o.get("value").and_then(Value::as_str), num(o, "qty"))
        {
            let asleep = matches!(stage, "Core" | "Deep" | "REM" | "Asleep");
            let end = o
                .get("end")
                .or_else(|| o.get("endDate"))
                .and_then(Value::as_str)
                .and_then(parse_date);
            match end {
                Some(e) if asleep => {
                    *per_day.entry((e.date_naive(), app)).or_insert(0.0) += h * 3600.0
                }
                Some(_) => {}
                None => out.bad_points += 1,
            }
        } else {
            out.bad_points += 1;
        }
    }
    for ((date, app), secs) in per_day {
        out.daily.push(DailyMetric {
            date_local: date,
            source: Source::AppleHealth,
            metric: metric::SLEEP_S.into(),
            value: secs,
            unit: "s".into(),
            source_app: app,
        });
    }
}

fn distance_m(q: &Qty) -> Option<f64> {
    match q.units.trim().to_ascii_lowercase().as_str() {
        "m" => Some(q.qty),
        "km" => Some(q.qty * 1000.0),
        "mi" => Some(q.qty * 1609.344),
        "yd" => Some(q.qty * 0.9144),
        "ft" => Some(q.qty * 0.3048),
        _ => None,
    }
}

fn energy_kj(q: &Qty) -> Option<f64> {
    match q.units.trim().to_ascii_lowercase().as_str() {
        "kcal" | "cal" => Some(q.qty * 4.184),
        "kj" => Some(q.qty),
        _ => None,
    }
}

fn parse_workout(w: &Workout, raw_json: &Value) -> Option<ParsedWorkout> {
    let start = parse_date(&w.start)?;
    let end = parse_date(&w.end)?;
    if end <= start {
        return None;
    }
    let start_utc: DateTime<Utc> = start.with_timezone(&Utc);
    let end_utc: DateTime<Utc> = end.with_timezone(&Utc);
    let elapsed = (end_utc - start_utc).num_seconds() as f64;
    let source_app = match &w.source {
        Some(Value::Object(o)) => o.get("name").and_then(Value::as_str).map(str::to_string),
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    let hr = w.heart_rate.as_ref();
    let avg_hr = w
        .avg_heart_rate
        .as_ref()
        .or(hr.and_then(|h| h.avg.as_ref()))
        .map(|q| q.qty);
    let max_hr = w
        .max_heart_rate
        .as_ref()
        .or(hr.and_then(|h| h.max.as_ref()))
        .map(|q| q.qty);
    let hr_samples: Vec<(f64, f64)> = w
        .heart_rate_data
        .iter()
        .filter_map(|p| {
            let t = parse_date(&p.date)?.with_timezone(&Utc);
            let bpm = p.avg.or(p.qty)?;
            let off = (t - start_utc).num_milliseconds() as f64 / 1000.0;
            (off >= 0.0 && off <= elapsed && bpm > 0.0).then_some((off, bpm))
        })
        .collect();
    let hr_detail = if hr_samples.len() >= 2 {
        HrDetail::Samples
    } else if avg_hr.is_some() {
        HrDetail::Summary
    } else {
        HrDetail::None
    };
    // Drop bulky route data from the stored payload.
    let mut payload = raw_json.clone();
    if let Some(o) = payload.as_object_mut() {
        o.remove("route");
    }
    Some(ParsedWorkout {
        raw: RawActivity {
            source: Source::AppleHealth,
            source_id: w.id.clone(),
            start_utc,
            end_utc,
            sport_raw: w.name.clone(),
            sport_family: sport_family(Source::AppleHealth, &w.name),
            distance_m: w
                .distance
                .as_ref()
                .and_then(distance_m)
                .filter(|d| *d > 0.0),
            moving_s: w.duration.filter(|d| *d > 0.0),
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
        assert!(empty.daily.is_empty() && empty.workouts.is_empty());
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
            p.daily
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
        assert_eq!(p.daily.len(), 1);
        assert_eq!(
            p.daily[0].date_local,
            NaiveDate::from_ymd_opt(2026, 12, 2).unwrap()
        );
        assert_eq!(p.daily[0].value, 3.5 * 3600.0);
    }
}
