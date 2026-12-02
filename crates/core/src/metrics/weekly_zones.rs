//! Weekly time in HR zones (ISO weeks), across all activities or runs only.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::stats::iso_week_start;
use crate::model::{SportFamily, ZoneTime};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct WeeklyZones {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub week_start: NaiveDate,
    pub minutes: [f64; 5],
    /// Share of in-zone time per zone, 0–100. All zeros if no zone time that week.
    pub percent: [f64; 5],
}

/// `items`: (local date, sport family, zone time) per canonical activity.
pub fn weekly_zones(
    items: &[(NaiveDate, SportFamily, ZoneTime)],
    runs_only: bool,
) -> Vec<WeeklyZones> {
    let mut weeks: BTreeMap<NaiveDate, ZoneTime> = BTreeMap::new();
    for (date, sport, zt) in items {
        if runs_only && *sport != SportFamily::Run {
            continue;
        }
        let mut clean = *zt;
        for s in clean.seconds.iter_mut().chain(clean.meters.iter_mut()) {
            if !(s.is_finite() && *s > 0.0) {
                *s = 0.0;
            }
        }
        weeks.entry(iso_week_start(*date)).or_default().add(&clean);
    }
    weeks
        .into_iter()
        .map(|(week_start, zt)| {
            let total = zt.total_seconds();
            WeeklyZones {
                week_start,
                minutes: zt.seconds.map(|s| s / 60.0),
                percent: zt
                    .seconds
                    .map(|s| if total > 0.0 { s / total * 100.0 } else { 0.0 }),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }
    fn zt(min: [f64; 5]) -> ZoneTime {
        ZoneTime {
            seconds: min.map(|m| m * 60.0),
            meters: [0.0; 5],
        }
    }

    #[test]
    fn hand_computed() {
        // Week of Mon 11-30: run Z2 30 min + ride Z1 10 / Z3 20 → all: [10,30,20,0,0] of 60 → [16.67,50,33.33,0,0]
        //   runs only: [0,30,0,0,0] → 100% Z2
        let items = [
            (d(1), SportFamily::Run, zt([0.0, 30.0, 0.0, 0.0, 0.0])),
            (d(2), SportFamily::Ride, zt([10.0, 0.0, 20.0, 0.0, 0.0])),
        ];
        let all = weekly_zones(&items, false);
        assert_eq!(all.len(), 1);
        assert_eq!(
            all[0].week_start,
            NaiveDate::from_ymd_opt(2026, 11, 30).unwrap()
        );
        assert_eq!(all[0].minutes, [10.0, 30.0, 20.0, 0.0, 0.0]);
        let p = all[0].percent;
        assert!(
            (p[0] - 100.0 / 6.0).abs() < 1e-9 && p[1] == 50.0 && (p[2] - 100.0 / 3.0).abs() < 1e-9
        );
        let runs = weekly_zones(&items, true);
        assert_eq!(runs[0].percent, [0.0, 100.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn zero_time_week_has_zero_percent() {
        let w = weekly_zones(&[(d(1), SportFamily::Run, ZoneTime::default())], false);
        assert_eq!(w[0].percent, [0.0; 5]);
    }
}
