//! Small statistics helpers shared by the metrics.

use chrono::{Datelike, Duration, NaiveDate};

fn finite(xs: &[f64]) -> Vec<f64> {
    xs.iter().copied().filter(|x| x.is_finite()).collect()
}

/// Mean of the finite values (NaN/∞ are ignored). `None` if there are none.
pub fn mean(xs: &[f64]) -> Option<f64> {
    let v = finite(xs);
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

/// Sample standard deviation (n − 1) of the finite values. `None` for fewer than 2.
pub fn std_dev(xs: &[f64]) -> Option<f64> {
    let v = finite(xs);
    if v.len() < 2 {
        return None;
    }
    let m = mean(&v)?;
    let var = v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64;
    Some(var.sqrt())
}

/// Median of the finite values (NaN/∞ are ignored).
pub fn median(xs: &[f64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    let mut v: Vec<f64> = xs.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}

/// z-score of `x` against `baseline`. `None` if the baseline has < 3 values or zero spread.
pub fn z_score(x: f64, baseline: &[f64]) -> Option<f64> {
    if !x.is_finite() || finite(baseline).len() < 3 {
        return None;
    }
    let sd = std_dev(baseline)?;
    (sd > 1e-9).then(|| (x - mean(baseline).unwrap_or(x)) / sd)
}

/// Monday of the ISO week containing `d`.
pub fn iso_week_start(d: NaiveDate) -> NaiveDate {
    d.checked_sub_signed(Duration::days(d.weekday().num_days_from_monday() as i64))
        .unwrap_or(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basics() {
        assert_eq!(mean(&[]), None);
        assert_eq!(mean(&[1.0, 2.0, 3.0]), Some(2.0));
        // sample sd of [2,4,4,4,5,5,7,9]: mean 5, Σ(x−m)² = 32, /7 → sqrt(4.5714) = 2.13809
        let sd = std_dev(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]).unwrap();
        assert!((sd - (32.0f64 / 7.0).sqrt()).abs() < 1e-12);
        assert_eq!(std_dev(&[1.0]), None);
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), Some(2.5));
        assert_eq!(median(&[]), None);
    }

    #[test]
    fn z_scores() {
        // baseline [50, 60, 70]: mean 60, sd 10 → x = 75 is +1.5
        assert_eq!(z_score(75.0, &[50.0, 60.0, 70.0]), Some(1.5));
        assert_eq!(z_score(75.0, &[50.0, 60.0]), None);
        assert_eq!(z_score(75.0, &[60.0, 60.0, 60.0]), None);
        assert_eq!(z_score(f64::NAN, &[50.0, 60.0, 70.0]), None);
        assert_eq!(z_score(75.0, &[50.0, f64::NAN, 60.0, 70.0]), Some(1.5));
        assert_eq!(mean(&[1.0, f64::NAN, 3.0]), Some(2.0));
    }

    #[test]
    fn week_start() {
        // 2026-12-02 is a Wednesday → Monday 2026-11-30
        let d = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        assert_eq!(
            iso_week_start(d),
            NaiveDate::from_ymd_opt(2026, 11, 30).unwrap()
        );
        let mon = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        assert_eq!(iso_week_start(mon), mon);
        // Sunday belongs to the preceding Monday's week
        let sun = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        assert_eq!(iso_week_start(sun), mon);
    }
}
