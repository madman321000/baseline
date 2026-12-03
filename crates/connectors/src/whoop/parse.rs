//! Pure conversion of WHOOP records to core models.

use baseline_core::model::{HrDetail, RawActivity, Recovery as CoreRecovery, Source, ZoneTime};
use baseline_core::sport::sport_family;
use chrono::{DateTime, FixedOffset, NaiveDate, Offset, Utc};
use serde_json::Value;

use super::model::{Recovery, Sleep, Workout};

fn scored(state: &Option<String>) -> bool {
    state.as_deref() == Some("SCORED")
}

fn fin(x: Option<f64>) -> Option<f64> {
    x.filter(|v| v.is_finite() && *v >= 0.0)
}

/// `"-05:00"` → offset. Unknown/missing → UTC.
pub fn offset(tz: Option<&str>) -> FixedOffset {
    tz.and_then(|s| {
        format!("2000-01-01T00:00:00{s}")
            .parse::<DateTime<FixedOffset>>()
            .ok()
    })
    .map(|d| *d.offset())
    .unwrap_or_else(|| Utc.fix())
}

/// Local calendar date of `t` in the record's own offset.
pub fn local_date(t: DateTime<Utc>, tz: Option<&str>) -> NaiveDate {
    t.with_timezone(&offset(tz)).date_naive()
}

/// A workout record → `RawActivity` (+ the JSON we keep). `None` if it doesn't parse or isn't scored
/// yet (it will be listed again once WHOOP scores it, thanks to the sync overlap).
pub fn parse_workout(v: &Value) -> Option<(RawActivity, String)> {
    let w: Workout = match serde_json::from_value(v.clone()) {
        Ok(w) => w,
        Err(e) => {
            tracing::warn!("skipping unparseable WHOOP workout: {e}");
            return None;
        }
    };
    if w.end <= w.start {
        return None;
    }
    let score = w.score.as_ref().filter(|_| scored(&w.score_state));
    let hr = |x: Option<f64>| x.filter(|v| v.is_finite() && (25.0..=250.0).contains(v));
    let zone_time = score.and_then(|s| s.zone_durations.as_ref()).map(|z| {
        // WHOOP zone 0 is below Z1 (not counted); zones 1–5 map to Z1..Z5.
        let ms = [
            z.zone_one_milli,
            z.zone_two_milli,
            z.zone_three_milli,
            z.zone_four_milli,
            z.zone_five_milli,
        ];
        ZoneTime {
            seconds: ms.map(|m| fin(m).unwrap_or(0.0) / 1000.0),
            meters: [0.0; 5],
        }
    });
    let zone_time = zone_time.filter(|z| !z.is_empty());
    let avg_hr = score.and_then(|s| hr(s.average_heart_rate));
    let hr_detail = if zone_time.is_some() {
        HrDetail::Zones
    } else if avg_hr.is_some() {
        HrDetail::Summary
    } else {
        HrDetail::None
    };
    let sport_raw = w.sport_name.clone().unwrap_or_default();
    if is_non_training(&sport_raw) {
        return None;
    }
    let elapsed = (w.end - w.start).num_milliseconds() as f64 / 1000.0;
    let raw = RawActivity {
        source: Source::Whoop,
        source_id: w.id.clone(),
        start_utc: w.start,
        end_utc: w.end,
        sport_family: sport_family(Source::Whoop, &sport_raw),
        sport_raw,
        distance_m: score
            .and_then(|s| fin(s.distance_meter))
            .filter(|d| *d > 0.0),
        moving_s: None,
        elapsed_s: Some(elapsed),
        avg_hr,
        max_hr: score.and_then(|s| hr(s.max_heart_rate)),
        // WHOOP `kilojoule` is energy expended — same meaning as Baseline's `kj`.
        kj: score.and_then(|s| fin(s.kilojoule)),
        strain: score.and_then(|s| fin(s.strain)).filter(|s| *s <= 21.0),
        zone_time,
        hr_detail,
        source_app: None,
    };
    Some((raw, v.to_string()))
}

/// WHOOP logs recovery and everyday activities through the workouts endpoint (v2 migration guide).
/// They are not training sessions: they are not ingested, so they never reach the activity list,
/// load or dedup.
pub const NON_TRAINING: [&str; 11] = [
    "sauna",
    "icebath",
    "meditation",
    "massagetherapy",
    "aircompression",
    "watchingsports",
    "highstresswork",
    "cooking",
    "cleaning",
    "gaming",
    "coldplunge",
];

pub fn is_non_training(sport_name: &str) -> bool {
    let key: String = sport_name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    NON_TRAINING.contains(&key.as_str())
}

/// Main (non-nap) scored sleep → (wake-up local date, asleep seconds, performance %).
pub fn parse_sleep(v: &Value) -> Option<(String, NaiveDate, Option<f64>, Option<f64>)> {
    let s: Sleep = serde_json::from_value(v.clone()).ok()?;
    if s.nap || s.end <= s.start {
        return None;
    }
    let date = local_date(s.end, s.timezone_offset.as_deref());
    let score = s.score.as_ref().filter(|_| scored(&s.score_state));
    let asleep_s = score
        .and_then(|sc| sc.stage_summary.as_ref())
        .and_then(|st| {
            let parts = [
                fin(st.total_light_sleep_time_milli),
                fin(st.total_slow_wave_sleep_time_milli),
                fin(st.total_rem_sleep_time_milli),
            ];
            parts
                .iter()
                .any(Option::is_some)
                .then(|| parts.iter().flatten().sum::<f64>() / 1000.0)
        });
    let perf = score.and_then(|sc| fin(sc.sleep_performance_percentage));
    Some((s.id, date, asleep_s, perf))
}

/// Scored recovery → (its sleep id, created_at, values).
pub fn parse_recovery(v: &Value) -> Option<(Option<String>, Option<DateTime<Utc>>, CoreRecovery)> {
    let r: Recovery = serde_json::from_value(v.clone()).ok()?;
    let sc = r.score.as_ref().filter(|_| scored(&r.score_state))?;
    let rec = CoreRecovery {
        score: fin(sc.recovery_score).filter(|s| *s <= 100.0),
        hrv_ms: fin(sc.hrv_rmssd_milli),
        rhr: sc
            .resting_heart_rate
            .filter(|v| v.is_finite() && (25.0..=150.0).contains(v)),
        spo2: fin(sc.spo2_percentage).filter(|s| *s <= 100.0),
        skin_temp_c: sc.skin_temp_celsius.filter(|v| v.is_finite()),
        sleep_s: None,
        sleep_perf: None,
    };
    // A "scored" recovery with an empty score (seen while calibrating) must not blank a good row.
    let any = [rec.score, rec.hrv_ms, rec.rhr, rec.spo2, rec.skin_temp_c]
        .iter()
        .any(Option::is_some);
    any.then_some((r.sleep_id.clone(), r.created_at, rec))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn offsets_and_local_dates() {
        let t: DateTime<Utc> = "2026-12-02T03:30:00Z".parse().unwrap();
        assert_eq!(
            local_date(t, Some("-05:00")),
            NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()
        );
        assert_eq!(
            local_date(t, Some("+01:00")),
            NaiveDate::from_ymd_opt(2026, 12, 2).unwrap()
        );
        assert_eq!(
            local_date(t, Some("garbage")),
            NaiveDate::from_ymd_opt(2026, 12, 2).unwrap()
        );
    }

    #[test]
    fn pending_workout_has_no_scores() {
        let v = json!({"id": "w", "start": "2026-12-01T07:00:00.000Z", "end": "2026-12-01T08:00:00.000Z",
                       "sport_name": "running", "score_state": "PENDING_SCORE"});
        let (raw, _) = parse_workout(&v).unwrap();
        assert_eq!(
            (raw.avg_hr, raw.strain, raw.hr_detail),
            (None, None, HrDetail::None)
        );
        assert_eq!(raw.sport_family, baseline_core::model::SportFamily::Run);
    }
}
