//! Weekly running summary (ISO weeks, Monday start). Runs only.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::stats::iso_week_start;
use crate::model::ZoneTime;

/// One run, as the weekly summary needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct RunInput {
    pub date_local: NaiveDate,
    pub distance_m: f64,
    pub moving_s: f64,
    /// Time/distance per HR zone (from streams when available — needed for pace-by-zone).
    pub zone_time: Option<ZoneTime>,
    /// Fastest 1 km within the run from streams, seconds (see [`best_effort_s`]).
    pub best_km_s: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct WeeklyRunning {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub week_start: NaiveDate,
    pub run_count: u32,
    pub distance_m: f64,
    pub moving_s: f64,
    /// Σ moving time / Σ distance, seconds per km.
    pub avg_pace_s_per_km: Option<f64>,
    pub longest_run_m: f64,
    pub longest_run_pace_s_per_km: Option<f64>,
    /// Pace in each HR zone Z1..Z5 (s/km), from zone time + zone distance; `None` where no distance.
    pub pace_by_zone_s_per_km: [Option<f64>; 5],
    /// Fastest-km equivalent for the week, seconds (see docs/metrics.md).
    pub best_km_s: Option<f64>,
}

fn pace(seconds: f64, metres: f64) -> Option<f64> {
    (metres > 0.0 && seconds > 0.0).then_some(seconds / metres * 1000.0)
}

/// Shortest time to cover `target_m` within a run, from cumulative `time_s` and `distance_m` streams.
///
/// Time is treated as piecewise-linear in distance between samples, so the optimal window starts or
/// ends exactly at a sample. Two O(n) two-pointer passes cover both cases: windows *ending* at each
/// sample (interpolated start) and windows *starting* at each sample (interpolated end).
/// `None` if the run is shorter than `target_m`.
pub fn best_effort_s(time_s: &[f64], distance_m: &[f64], target_m: f64) -> Option<f64> {
    let n = time_s.len().min(distance_m.len());
    let (t, d) = (&time_s[..n], &distance_m[..n]);
    if target_m.is_nan() || target_m <= 0.0 {
        return None;
    }
    let mut best: Option<f64> = None;
    let mut consider = |dur: f64| {
        if dur.is_finite() && dur > 0.0 && best.is_none_or(|b| dur < b) {
            best = Some(dur);
        }
    };
    // Time at distance `x` inside segment [k, k+1] (linear).
    let at = |k: usize, x: f64| -> f64 {
        let seg_d = d[k + 1] - d[k];
        if seg_d > 0.0 {
            t[k] + (t[k + 1] - t[k]) * ((x - d[k]) / seg_d).clamp(0.0, 1.0)
        } else {
            t[k]
        }
    };
    // Pass A: window ends at sample j; start is interpolated in segment [i, i+1].
    let mut i = 0;
    for j in 1..n {
        while i + 1 < j && d[j] - d[i + 1] >= target_m {
            i += 1;
        }
        if d[j] - d[i] >= target_m {
            consider(t[j] - at(i, d[j] - target_m));
        }
    }
    // Pass B: window starts at sample i; end is interpolated in segment [j-1, j].
    let mut j = 1;
    for i in 0..n {
        if j <= i {
            j = i + 1;
        }
        while j < n && d[j] - d[i] < target_m {
            j += 1;
        }
        if j >= n {
            break;
        }
        consider(at(j - 1, d[i] + target_m) - t[i]);
    }
    best
}

pub fn weekly_running(runs: &[RunInput]) -> Vec<WeeklyRunning> {
    let mut weeks: BTreeMap<NaiveDate, Vec<&RunInput>> = BTreeMap::new();
    let ok = |x: f64| x.is_finite() && x >= 0.0;
    for r in runs.iter().filter(|r| ok(r.distance_m) && ok(r.moving_s)) {
        weeks
            .entry(iso_week_start(r.date_local))
            .or_default()
            .push(r);
    }
    weeks
        .into_iter()
        .map(|(week_start, rs)| {
            let distance_m: f64 = rs.iter().map(|r| r.distance_m).sum();
            let moving_s: f64 = rs.iter().map(|r| r.moving_s).sum();
            let longest = rs
                .iter()
                .max_by(|a, b| a.distance_m.total_cmp(&b.distance_m));
            let mut zt = ZoneTime::default();
            for r in &rs {
                if let Some(z) = &r.zone_time {
                    zt.add(z);
                }
            }
            let pace_by_zone = std::array::from_fn(|i| pace(zt.seconds[i], zt.meters[i]));
            // Fastest-km equivalent: best 1 km from streams; else the fastest avg pace of any run ≥ 1 km.
            let best_km_s = rs
                .iter()
                .filter_map(|r| {
                    r.best_km_s.or_else(|| {
                        (r.distance_m >= 1000.0)
                            .then(|| pace(r.moving_s, r.distance_m))
                            .flatten()
                    })
                })
                .min_by(f64::total_cmp);
            WeeklyRunning {
                week_start,
                run_count: rs.len() as u32,
                distance_m,
                moving_s,
                avg_pace_s_per_km: pace(moving_s, distance_m),
                longest_run_m: longest.map(|r| r.distance_m).unwrap_or(0.0),
                longest_run_pace_s_per_km: longest.and_then(|r| pace(r.moving_s, r.distance_m)),
                pace_by_zone_s_per_km: pace_by_zone,
                best_km_s,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, day).unwrap()
    }
    fn run(date: NaiveDate, km: f64, min: f64) -> RunInput {
        RunInput {
            date_local: date,
            distance_m: km * 1000.0,
            moving_s: min * 60.0,
            zone_time: None,
            best_km_s: None,
        }
    }

    #[test]
    fn weekly_hand_computed() {
        // Week of Mon 2026-11-30: 5 km in 30 min (Mon) + 10 km in 55 min (Sun 12-06)
        //   Σ = 15 km / 85 min → 85·60/15 = 340 s/km (5:40/km)
        //   longest = 10 km at 3300/10 = 330 s/km; fastest ≥1 km avg = 330 s/km
        // Week of Mon 2026-12-07: 8 km in 48 min → 360 s/km
        let w = weekly_running(&[
            run(d(11, 30), 5.0, 30.0),
            run(d(12, 6), 10.0, 55.0),
            run(d(12, 7), 8.0, 48.0),
        ]);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].week_start, d(11, 30));
        assert_eq!(w[0].run_count, 2);
        assert_eq!(w[0].distance_m, 15_000.0);
        assert_eq!(w[0].avg_pace_s_per_km, Some(340.0));
        assert_eq!(w[0].longest_run_m, 10_000.0);
        assert_eq!(w[0].longest_run_pace_s_per_km, Some(330.0));
        assert_eq!(w[0].best_km_s, Some(330.0));
        assert_eq!(w[1].avg_pace_s_per_km, Some(360.0));
    }

    #[test]
    fn pace_by_zone_and_stream_best_km() {
        let mut r = run(d(11, 30), 6.0, 36.0);
        // Z2: 1200 s over 3000 m → 400 s/km; Z3: 960 s over 3000 m → 320 s/km
        r.zone_time = Some(ZoneTime {
            seconds: [0.0, 1200.0, 960.0, 0.0, 0.0],
            meters: [0.0, 3000.0, 3000.0, 0.0, 0.0],
        });
        r.best_km_s = Some(290.0);
        let w = weekly_running(&[r]);
        assert_eq!(
            w[0].pace_by_zone_s_per_km,
            [None, Some(400.0), Some(320.0), None, None]
        );
        assert_eq!(w[0].best_km_s, Some(290.0));
    }

    #[test]
    fn best_effort_interpolates() {
        // Constant 4 m/s for 600 s → 1 km takes 250 s exactly.
        let t: Vec<f64> = (0..=600).map(|s| s as f64).collect();
        let dist: Vec<f64> = t.iter().map(|s| s * 4.0).collect();
        let b = best_effort_s(&t, &dist, 1000.0).unwrap();
        assert!((b - 250.0).abs() < 1e-9, "{b}");
        // A fast 1 km block in the middle: 0–100 s at 2 m/s (200 m), then 1000 m in 200 s (5 m/s), then 2 m/s.
        let mut t2 = vec![0.0, 100.0, 300.0, 400.0];
        let mut d2 = vec![0.0, 200.0, 1200.0, 1400.0];
        assert_eq!(best_effort_s(&t2, &d2, 1000.0), Some(200.0));
        // Sparse samples: the best km starts at a sample and ends mid-segment (300 s, not 500 s).
        let sparse_t = [0.0, 500.0, 550.0, 1050.0];
        let sparse_d = [0.0, 500.0, 1000.0, 2000.0];
        assert_eq!(best_effort_s(&sparse_t, &sparse_d, 1000.0), Some(300.0));
        t2.truncate(2);
        d2.truncate(2);
        assert_eq!(best_effort_s(&t2, &d2, 1000.0), None);
    }

    #[test]
    fn invalid_runs_ignored() {
        let mut bad = run(d(11, 30), 5.0, 30.0);
        bad.distance_m = f64::NAN;
        let w = weekly_running(&[bad, run(d(11, 30), 5.0, 25.0)]);
        assert_eq!(w[0].run_count, 1);
        assert_eq!(w[0].avg_pace_s_per_km, Some(300.0));
    }

    #[test]
    fn empty() {
        assert!(weekly_running(&[]).is_empty());
    }
}
