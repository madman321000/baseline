//! Fuel: energy in vs out, protein per kg, and a smoothed weight trend.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

/// Smoothing factor for the weight trend (EWMA): trend += α·(weight − trend).
pub const WEIGHT_ALPHA: f64 = 0.1;

/// Weight trend for every day in `[from, to]`. Days without a weigh-in carry the trend forward.
/// The trend starts at the first weigh-in on or after `from` (or `seed` if given); days before that are skipped.
pub fn weight_trend(
    weights: &BTreeMap<NaiveDate, f64>,
    from: NaiveDate,
    to: NaiveDate,
    seed: Option<f64>,
) -> Vec<(NaiveDate, f64)> {
    let mut out = Vec::new();
    let mut trend = seed;
    let mut d = from;
    while d <= to {
        if let Some(w) = weights.get(&d) {
            trend = Some(match trend {
                None => *w,
                Some(t) => t + WEIGHT_ALPHA * (w - t),
            });
        }
        if let Some(t) = trend {
            out.push((d, t));
        }
        match d.succ_opt() {
            Some(n) => d = n,
            None => break,
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct FuelDay {
    pub energy_in_kcal: Option<f64>,
    pub energy_out_kcal: Option<f64>,
    /// in − out; `None` unless both are known.
    pub balance_kcal: Option<f64>,
    pub protein_g: Option<f64>,
    pub protein_g_per_kg: Option<f64>,
    pub protein_target_g: Option<f64>,
}

/// `out` = active + basal energy (either may be missing; `None` only if both are).
pub fn fuel_day(
    energy_in_kcal: Option<f64>,
    active_kcal: Option<f64>,
    basal_kcal: Option<f64>,
    protein_g: Option<f64>,
    weight_kg: Option<f64>,
    protein_target_g_per_kg: f64,
) -> FuelDay {
    let energy_out_kcal = match (active_kcal, basal_kcal) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
    };
    let w = weight_kg.filter(|w| *w > 0.0);
    FuelDay {
        energy_in_kcal,
        energy_out_kcal,
        balance_kcal: energy_in_kcal.zip(energy_out_kcal).map(|(i, o)| i - o),
        protein_g,
        protein_g_per_kg: protein_g.zip(w).map(|(p, w)| p / w),
        protein_target_g: w.map(|w| w * protein_target_g_per_kg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
    }

    #[test]
    fn weight_trend_hand_computed() {
        // 80 → 80 + 0.1·(81−80) = 80.1 → (no weigh-in) 80.1 → 80.1 + 0.1·(79−80.1) = 79.99
        let w: BTreeMap<_, _> = [(d(2), 80.0), (d(3), 81.0), (d(5), 79.0)].into();
        let t = weight_trend(&w, d(1), d(5), None);
        let vals: Vec<f64> = t.iter().map(|(_, v)| *v).collect();
        assert_eq!(t[0].0, d(2)); // day 1 skipped: no trend yet
        let exp = [80.0, 80.1, 80.1, 79.99];
        for (a, b) in vals.iter().zip(exp) {
            assert!((a - b).abs() < 1e-9, "{vals:?}");
        }
    }

    #[test]
    fn fuel_hand_computed() {
        // in 2500, out 700 + 1700 = 2400 → +100; protein 160 g at 80 kg = 2.0 g/kg; target 1.8·80 = 144 g
        let f = fuel_day(
            Some(2500.0),
            Some(700.0),
            Some(1700.0),
            Some(160.0),
            Some(80.0),
            1.8,
        );
        assert_eq!(f.energy_out_kcal, Some(2400.0));
        assert_eq!(f.balance_kcal, Some(100.0));
        assert_eq!(f.protein_g_per_kg, Some(2.0));
        assert!((f.protein_target_g.unwrap() - 144.0).abs() < 1e-9);
    }

    #[test]
    fn fuel_missing_parts() {
        let f = fuel_day(None, None, Some(1700.0), None, None, 1.8);
        assert_eq!(f.energy_out_kcal, Some(1700.0));
        assert_eq!(f.balance_kcal, None);
        assert_eq!(f.protein_g_per_kg, None);
        assert_eq!(
            fuel_day(Some(1.0), None, None, None, Some(0.0), 1.8).energy_out_kcal,
            None
        );
    }
}
