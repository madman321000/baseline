//! Readiness: today's HRV / RHR against 7- and 30-day personal baselines.

use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};

use super::stats::{mean, z_score};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct BaselineCompare {
    pub value: f64,
    pub mean7: Option<f64>,
    pub mean30: Option<f64>,
    /// z-score vs the previous 7 days (excluding today). Needs ≥ 3 days.
    pub z7: Option<f64>,
    /// z-score vs the previous 30 days (excluding today). Needs ≥ 3 days.
    pub z30: Option<f64>,
}

fn window(series: &BTreeMap<NaiveDate, f64>, date: NaiveDate, days: i64) -> Vec<f64> {
    series
        .range(date - Duration::days(days)..date)
        .map(|(_, v)| *v)
        .collect()
}

/// Compare the value on `date` with the preceding 7- and 30-day windows. `None` if no value on `date`.
pub fn compare_to_baseline(
    series: &BTreeMap<NaiveDate, f64>,
    date: NaiveDate,
) -> Option<BaselineCompare> {
    let value = *series.get(&date)?;
    let w7 = window(series, date, 7);
    let w30 = window(series, date, 30);
    Some(BaselineCompare {
        value,
        mean7: mean(&w7),
        mean30: mean(&w30),
        z7: z_score(value, &w7),
        z30: z_score(value, &w30),
    })
}

/// Arrow shown next to a baseline comparison. "Good"/"bad" depends on the metric
/// (HRV up is good, RHR up is bad), so the caller says which direction is better.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Arrow {
    StrongUp,
    Up,
    Flat,
    Down,
    StrongDown,
}

/// |z| ≥ this → single arrow.
pub const ARROW_Z: f64 = 0.5;
/// |z| ≥ this → double arrow.
pub const STRONG_ARROW_Z: f64 = 1.5;

/// Direction of `z` (Up = value above baseline). `None` for a missing or non-finite z.
pub fn trend_arrow(z: Option<f64>) -> Option<Arrow> {
    let z = z.filter(|z| z.is_finite())?;
    Some(if z >= STRONG_ARROW_Z {
        Arrow::StrongUp
    } else if z >= ARROW_Z {
        Arrow::Up
    } else if z <= -STRONG_ARROW_Z {
        Arrow::StrongDown
    } else if z <= -ARROW_Z {
        Arrow::Down
    } else {
        Arrow::Flat
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
    }

    #[test]
    fn hand_computed() {
        // HRV on Mar 7..9 = 50, 60, 70 (mean 60, sd 10); today Mar 10 = 75 → z7 = +1.5
        // Mar 1 = 1000 is outside the 7-day window (Mar 3..9) but inside the 30-day one.
        let s: BTreeMap<_, _> = [
            (d(1), 1000.0),
            (d(7), 50.0),
            (d(8), 60.0),
            (d(9), 70.0),
            (d(10), 75.0),
        ]
        .into();
        let c = compare_to_baseline(&s, d(10)).unwrap();
        assert_eq!(c.value, 75.0);
        assert_eq!(c.mean7, Some(60.0));
        assert_eq!(c.z7, Some(1.5));
        // 30-day: [1000, 50, 60, 70] mean 295
        assert_eq!(c.mean30, Some(295.0));
        assert!(c.z30.unwrap() < 0.0);
    }

    #[test]
    fn arrows() {
        assert_eq!(trend_arrow(Some(1.5)), Some(Arrow::StrongUp));
        assert_eq!(trend_arrow(Some(0.5)), Some(Arrow::Up));
        assert_eq!(trend_arrow(Some(0.49)), Some(Arrow::Flat));
        assert_eq!(trend_arrow(Some(-0.5)), Some(Arrow::Down));
        assert_eq!(trend_arrow(Some(-2.0)), Some(Arrow::StrongDown));
        assert_eq!(trend_arrow(Some(f64::NAN)), None);
        assert_eq!(trend_arrow(None), None);
    }

    #[test]
    fn missing_today_or_short_history() {
        let s: BTreeMap<_, _> = [(d(9), 70.0), (d(10), 75.0)].into();
        assert!(compare_to_baseline(&s, d(11)).is_none());
        let c = compare_to_baseline(&s, d(10)).unwrap();
        assert_eq!(c.z7, None);
        assert_eq!(c.mean7, Some(70.0));
    }
}
