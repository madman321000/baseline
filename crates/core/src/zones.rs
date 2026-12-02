//! Heart-rate zones and per-activity time-in-zone.

use serde::{Deserialize, Serialize};

use crate::model::ZoneTime;

/// Five HR zones given by their **lower bounds** in bpm (Z1..Z5). Z5 is open-ended.
/// HR below Z1's lower bound is "below zones" and not counted.
/// Samples need not be sorted; non-finite timestamps are ignored.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct HrZones {
    pub lower: [f64; 5],
}

/// Default %HRmax lower bounds: Z1 50%, Z2 60%, Z3 70%, Z4 80%, Z5 90%.
pub const DEFAULT_PCT_HRMAX: [f64; 5] = [0.50, 0.60, 0.70, 0.80, 0.90];

impl HrZones {
    /// Zones as fractions of HRmax.
    pub fn from_pct_hrmax(hr_max: f64, pct: [f64; 5]) -> HrZones {
        HrZones {
            lower: pct.map(|p| p * hr_max),
        }
    }

    /// Zones from Strava `/athlete/zones` heart-rate ranges `(min, max)`.
    /// Strava returns 5 ranges; the lower bound of each is its `min`. Returns `None` unless there are
    /// exactly 5 ranges with non-decreasing minimums.
    pub fn from_ranges(ranges: &[(f64, f64)]) -> Option<HrZones> {
        if ranges.len() != 5 {
            return None;
        }
        let mut lower = [0.0; 5];
        for (i, (min, _)) in ranges.iter().enumerate() {
            lower[i] = *min;
        }
        if lower.iter().any(|x| !x.is_finite()) || lower.windows(2).any(|w| w[1] < w[0]) {
            return None;
        }
        Some(HrZones { lower })
    }

    /// Zone index 0..=4 for a heart rate, or `None` if below Z1.
    pub fn zone_of(&self, hr: f64) -> Option<usize> {
        (0..5).rev().find(|&i| hr >= self.lower[i])
    }
}

/// One HR sample: seconds since activity start, bpm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HrSample {
    pub t_s: f64,
    pub hr: f64,
}

/// Gaps longer than this between samples are treated as pauses and not counted.
pub const MAX_GAP_S: f64 = 120.0;

/// Time (and distance) in zone from sampled HR.
///
/// Each interval `[t_i, t_{i+1})` is attributed to the zone of `hr_i` (step interpolation).
/// Intervals longer than [`MAX_GAP_S`] are skipped. If `moving` is given, intervals where
/// `moving[i]` is false are skipped. If `distance_m` (cumulative metres, same length) is given,
/// the distance covered during each counted interval is attributed to the same zone.
pub fn zone_time_from_samples(
    samples: &[HrSample],
    zones: &HrZones,
    moving: Option<&[bool]>,
    distance_m: Option<&[f64]>,
) -> ZoneTime {
    let mut zt = ZoneTime::default();
    // Visit samples in time order (sources are normally sorted; be robust if not). Indices keep the
    // `moving` / `distance_m` streams aligned with their samples.
    let mut order: Vec<usize> = (0..samples.len())
        .filter(|&i| samples[i].t_s.is_finite())
        .collect();
    order.sort_by(|&a, &b| samples[a].t_s.total_cmp(&samples[b].t_s));
    for w in order.windows(2) {
        let (i, j) = (w[0], w[1]);
        let (a, b) = (samples[i], samples[j]);
        let dt = b.t_s - a.t_s;
        if !(dt > 0.0 && dt <= MAX_GAP_S) {
            continue;
        }
        if let Some(m) = moving {
            if !m.get(i).copied().unwrap_or(true) {
                continue;
            }
        }
        let Some(z) = zones.zone_of(a.hr) else {
            continue;
        };
        zt.seconds[z] += dt;
        if let Some(d) = distance_m {
            if let (Some(d0), Some(d1)) = (d.get(i), d.get(j)) {
                let dd = d1 - d0;
                if dd.is_finite() && dd > 0.0 {
                    zt.meters[z] += dd;
                }
            }
        }
    }
    zt
}

#[cfg(test)]
mod tests {
    use super::*;

    fn z() -> HrZones {
        // HRmax 200 → lower bounds 100,120,140,160,180
        HrZones::from_pct_hrmax(200.0, DEFAULT_PCT_HRMAX)
    }

    #[test]
    fn zone_of_boundaries() {
        let z = z();
        assert_eq!(z.zone_of(99.9), None);
        assert_eq!(z.zone_of(100.0), Some(0));
        assert_eq!(z.zone_of(139.9), Some(1));
        assert_eq!(z.zone_of(140.0), Some(2));
        assert_eq!(z.zone_of(180.0), Some(4));
        assert_eq!(z.zone_of(230.0), Some(4));
    }

    #[test]
    fn from_ranges_requires_five_ordered() {
        let r = [
            (0.0, 120.0),
            (120.0, 150.0),
            (150.0, 165.0),
            (165.0, 180.0),
            (180.0, -1.0),
        ];
        assert_eq!(
            HrZones::from_ranges(&r).map(|z| z.lower),
            Some([0.0, 120.0, 150.0, 165.0, 180.0])
        );
        assert!(HrZones::from_ranges(&r[..4]).is_none());
        let bad = [
            (0.0, 1.0),
            (50.0, 1.0),
            (40.0, 1.0),
            (60.0, 1.0),
            (70.0, 1.0),
        ];
        assert!(HrZones::from_ranges(&bad).is_none());
    }

    #[test]
    fn zone_time_step_attribution() {
        // samples at t=0 (hr 130 → Z2), t=10 (hr 150 → Z3), t=30 (hr 95 → below), t=40 (end)
        let s = [
            HrSample {
                t_s: 0.0,
                hr: 130.0,
            },
            HrSample {
                t_s: 10.0,
                hr: 150.0,
            },
            HrSample {
                t_s: 30.0,
                hr: 95.0,
            },
            HrSample {
                t_s: 40.0,
                hr: 170.0,
            },
        ];
        let d = [0.0, 30.0, 100.0, 120.0];
        let zt = zone_time_from_samples(&s, &z(), None, Some(&d));
        // Z2: 10 s / 30 m; Z3: 20 s / 70 m; below-zone 10 s not counted; last sample has no interval.
        assert_eq!(zt.seconds, [0.0, 10.0, 20.0, 0.0, 0.0]);
        assert_eq!(zt.meters, [0.0, 30.0, 70.0, 0.0, 0.0]);
    }

    #[test]
    fn zone_time_skips_gaps_and_stopped() {
        let s = [
            HrSample {
                t_s: 0.0,
                hr: 150.0,
            },
            HrSample {
                t_s: 5.0,
                hr: 150.0,
            },
            HrSample {
                t_s: 500.0,
                hr: 150.0,
            }, // 495 s gap → skipped
            HrSample {
                t_s: 505.0,
                hr: 150.0,
            },
        ];
        let moving = [true, true, false, true];
        let zt = zone_time_from_samples(&s, &z(), Some(&moving), None);
        // only [0,5) counts: [5,500) is a gap, [500,505) is not moving
        assert_eq!(zt.seconds[2], 5.0);
        assert_eq!(zt.total_seconds(), 5.0);
    }

    #[test]
    fn zone_time_unsorted_samples_counted_once() {
        let s = [
            HrSample {
                t_s: 0.0,
                hr: 150.0,
            },
            HrSample {
                t_s: 20.0,
                hr: 150.0,
            },
            HrSample {
                t_s: 10.0,
                hr: 150.0,
            },
            HrSample {
                t_s: 30.0,
                hr: 150.0,
            },
        ];
        assert_eq!(
            zone_time_from_samples(&s, &z(), None, None).total_seconds(),
            30.0
        );
        assert!(HrZones::from_ranges(&[(f64::NAN, 1.0); 5]).is_none());
    }

    #[test]
    fn zone_time_empty() {
        assert!(zone_time_from_samples(&[], &z(), None, None).is_empty());
    }
}
