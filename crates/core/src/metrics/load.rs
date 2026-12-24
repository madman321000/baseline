//! Daily load and the performance-management model (ATL / CTL / TSB) plus ACWR.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

/// Time constants (days).
pub const ATL_TAU: f64 = 7.0;
pub const CTL_TAU: f64 = 42.0;

/// One day of the load model.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct LoadPoint {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub date: NaiveDate,
    /// Σ TRIMP of that day's canonical activities.
    pub load: f64,
    /// Fatigue, EWMA τ=7, *including* today's load.
    pub atl: f64,
    /// Fitness, EWMA τ=42, *including* today's load.
    pub ctl: f64,
    /// Form = yesterday's CTL − yesterday's ATL (what you bring into today).
    pub tsb: f64,
    /// ATL / CTL, `None` while CTL < [`MIN_CTL_FOR_ACWR`].
    pub acwr: Option<f64>,
}

/// Sum session loads per local date. Non-finite or negative loads are ignored (they would poison
/// the EWMA forever).
pub fn daily_load(
    sessions: impl IntoIterator<Item = (NaiveDate, f64)>,
) -> BTreeMap<NaiveDate, f64> {
    let mut m = BTreeMap::new();
    for (d, l) in sessions {
        let e = m.entry(d).or_insert(0.0);
        if l.is_finite() && l > 0.0 {
            *e += l;
        }
    }
    m
}

fn alpha(tau: f64) -> f64 {
    1.0 - (-1.0 / tau).exp()
}

/// Run the model over every day in `[from, to]` (inclusive). Days without load count as 0.
/// `seed` gives `(atl, ctl)` for the day before `from` (use `(0, 0)` from the start of history).
pub fn pmc(
    loads: &BTreeMap<NaiveDate, f64>,
    from: NaiveDate,
    to: NaiveDate,
    seed: (f64, f64),
) -> Vec<LoadPoint> {
    let (ka, kc) = (alpha(ATL_TAU), alpha(CTL_TAU));
    let (mut atl, mut ctl) = seed;
    let mut out = Vec::new();
    let mut d = from;
    while d <= to {
        let load = loads
            .get(&d)
            .copied()
            .filter(|l| l.is_finite() && *l >= 0.0)
            .unwrap_or(0.0);
        let tsb = ctl - atl;
        atl += (load - atl) * ka;
        ctl += (load - ctl) * kc;
        out.push(LoadPoint {
            date: d,
            load,
            atl,
            ctl,
            tsb,
            acwr: acwr(atl, ctl),
        });
        match d.succ_opt() {
            Some(n) => d = n,
            None => break,
        }
    }
    out
}

/// Below this CTL the ratio is meaningless (start of history).
pub const MIN_CTL_FOR_ACWR: f64 = 1.0;

pub fn acwr(atl: f64, ctl: f64) -> Option<f64> {
    (ctl >= MIN_CTL_FOR_ACWR).then_some(atl / ctl)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum AcwrBand {
    /// < 0.8
    Under,
    /// 0.8 – 1.3
    Optimal,
    /// 1.3 – 1.5
    Caution,
    /// > 1.5
    HighRisk,
}

/// Band for a ratio; `None` for non-finite or negative input.
pub fn acwr_band(r: f64) -> Option<AcwrBand> {
    if !r.is_finite() || r < 0.0 {
        None
    } else if r < 0.8 {
        Some(AcwrBand::Under)
    } else if r <= 1.3 {
        Some(AcwrBand::Optimal)
    } else if r <= 1.5 {
        Some(AcwrBand::Caution)
    } else {
        Some(AcwrBand::HighRisk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-9;
    fn d(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
    }

    #[test]
    fn daily_load_sums_per_day() {
        let m = daily_load([(d(1), 10.0), (d(1), 5.0), (d(3), 7.0)]);
        assert_eq!(m.get(&d(1)), Some(&15.0));
        assert_eq!(m.get(&d(2)), None);
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn pmc_hand_computed() {
        // αATL = 1 − e^(−1/7) = 0.1331221002; αCTL = 1 − e^(−1/42) = 0.0235283133
        // day1 L=100: ATL = 13.3122100, CTL = 2.3528313, TSB = 0 − 0 = 0
        // day2 L=0:   ATL = 13.31221·(1−0.13312) = 11.5400607, CTL = 2.2974732, TSB = 2.35283 − 13.31221 = −10.9593787
        // day3 L=50:  ATL = 16.6599286, CTL = 3.4198332, TSB = 2.29747 − 11.54006 = −9.2425875
        let loads = daily_load([(d(1), 100.0), (d(3), 50.0)]);
        let s = pmc(&loads, d(1), d(3), (0.0, 0.0));
        assert_eq!(s.len(), 3);
        let exp = [
            (13.312_210_024_981_841, 2.352_831_334_775_673_5, 0.0),
            (
                11.540_060_667_489_57,
                2.297_473_181_876_650_7,
                -10.959_378_690_206_167,
            ),
            (
                16.659_928_566_913_96,
                3.419_833_180_333_226,
                -9.242_587_485_612_919,
            ),
        ];
        for (p, (a, c, t)) in s.iter().zip(exp) {
            assert!(
                (p.atl - a).abs() < EPS && (p.ctl - c).abs() < EPS && (p.tsb - t).abs() < EPS,
                "{p:?}"
            );
        }
        assert_eq!(s[1].load, 0.0);
        // day3 ACWR = 16.65993 / 3.41983 = 4.8715618
        assert!((s[2].acwr.unwrap() - 4.871_561_765_855_09).abs() < 1e-9);
    }

    #[test]
    fn pmc_steady_state_converges() {
        // Constant 50/day for a long time → ATL, CTL → 50, ACWR → 1, TSB → 0.
        let from = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        let to = NaiveDate::from_ymd_opt(2025, 12, 31).unwrap();
        let mut loads = BTreeMap::new();
        let mut x = from;
        while x <= to {
            loads.insert(x, 50.0);
            x = x.succ_opt().unwrap();
        }
        let last = *pmc(&loads, from, to, (0.0, 0.0)).last().unwrap();
        assert!((last.atl - 50.0).abs() < 1e-6);
        assert!((last.ctl - 50.0).abs() < 0.01);
        assert!((last.acwr.unwrap() - 1.0).abs() < 0.001);
        assert!(last.tsb.abs() < 0.02, "{}", last.tsb);
    }

    #[test]
    fn pmc_seed_and_empty_range() {
        let s = pmc(&BTreeMap::new(), d(5), d(5), (10.0, 20.0));
        // TSB uses the seed: 20 − 10 = 10; then both decay toward 0.
        assert_eq!(s[0].tsb, 10.0);
        assert!(pmc(&BTreeMap::new(), d(5), d(4), (0.0, 0.0)).is_empty());
    }

    #[test]
    fn bad_loads_are_ignored() {
        let loads = daily_load([
            (d(1), f64::NAN),
            (d(1), -100.0),
            (d(1), f64::INFINITY),
            (d(2), 10.0),
        ]);
        assert_eq!(loads.get(&d(1)), Some(&0.0));
        let s = pmc(&loads, d(1), d(30), (0.0, 0.0));
        assert!(s
            .iter()
            .all(|p| p.atl.is_finite() && p.ctl.is_finite() && p.atl >= 0.0));
        let mut raw = BTreeMap::new();
        raw.insert(d(1), f64::NAN);
        assert!(pmc(&raw, d(1), d(3), (0.0, 0.0))
            .iter()
            .all(|p| p.atl == 0.0));
    }

    #[test]
    fn acwr_guard_and_bands() {
        assert_eq!(acwr(5.0, 0.5), None);
        assert_eq!(acwr(12.0, 10.0), Some(1.2));
        assert_eq!(acwr_band(0.79), Some(AcwrBand::Under));
        assert_eq!(acwr_band(0.8), Some(AcwrBand::Optimal));
        assert_eq!(acwr_band(1.3), Some(AcwrBand::Optimal));
        assert_eq!(acwr_band(1.31), Some(AcwrBand::Caution));
        assert_eq!(acwr_band(1.5), Some(AcwrBand::Caution));
        assert_eq!(acwr_band(1.51), Some(AcwrBand::HighRisk));
        assert_eq!(acwr_band(f64::NAN), None);
        assert_eq!(acwr_band(-1.0), None);
    }

    mod props {
        use super::super::*;
        use proptest::prelude::*;

        proptest! {
            /// ATL/CTL stay within [0, max daily load], and a day's load never lowers ATL below
            /// the previous ATL when that load is ≥ the previous ATL.
            #[test]
            fn pmc_bounded(loads in proptest::collection::vec(0.0f64..500.0, 1..120)) {
                let from = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
                let mut m = BTreeMap::new();
                for (i, l) in loads.iter().enumerate() {
                    m.insert(from + chrono::Duration::days(i as i64), *l);
                }
                let to = from + chrono::Duration::days(loads.len() as i64 - 1);
                let s = pmc(&m, from, to, (0.0, 0.0));
                let max = loads.iter().cloned().fold(0.0, f64::max);
                prop_assert_eq!(s.len(), loads.len());
                let mut prev_atl = 0.0;
                for p in &s {
                    prop_assert!(p.atl >= 0.0 && p.atl <= max + 1e-9);
                    prop_assert!(p.ctl >= 0.0 && p.ctl <= max + 1e-9);
                    if p.load >= prev_atl { prop_assert!(p.atl >= prev_atl - 1e-9); }
                    prev_atl = p.atl;
                }
            }

            /// Splitting a day's load into several sessions doesn't change the model.
            #[test]
            fn daily_load_split_invariant(a in 0.0f64..300.0, b in 0.0f64..300.0) {
                let d = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
                let one = daily_load([(d, a + b)]);
                let two = daily_load([(d, a), (d, b)]);
                prop_assert!((one[&d] - two[&d]).abs() < 1e-9);
            }
        }
    }
}
