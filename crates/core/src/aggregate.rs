//! How samples of one daily metric are combined into the day's value (per source and writing app).
//!
//! Sources such as Health Auto Export may deliver a day's samples across several requests, so the
//! samples are stored individually and the day is recomputed from all of them with these rules.

use chrono::{DateTime, Utc};

use crate::model::metric;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayAgg {
    /// Totals: energy, steps, nutrition, water, sleep.
    Sum,
    /// Rates measured repeatedly: resting HR, HRV, VO2max.
    Mean,
    /// Body measurements: the latest reading of the day wins.
    Last,
}

pub fn day_agg(metric_key: &str) -> DayAgg {
    match metric_key {
        metric::RESTING_HR | metric::HRV_MS | metric::VO2_MAX => DayAgg::Mean,
        metric::WEIGHT_KG | metric::BODY_FAT_PCT => DayAgg::Last,
        _ => DayAgg::Sum,
    }
}

/// Combine `(sample time, value)` pairs. Non-finite values are ignored; `None` if nothing remains
/// or the result is not finite.
pub fn aggregate(agg: DayAgg, samples: &[(DateTime<Utc>, f64)]) -> Option<f64> {
    let ok: Vec<&(DateTime<Utc>, f64)> = samples.iter().filter(|(_, v)| v.is_finite()).collect();
    if ok.is_empty() {
        return None;
    }
    let v = match agg {
        DayAgg::Sum => ok.iter().map(|(_, v)| v).sum(),
        DayAgg::Mean => ok.iter().map(|(_, v)| v).sum::<f64>() / ok.len() as f64,
        // Latest timestamp; ties → the larger value, so the result doesn't depend on input order.
        DayAgg::Last => ok
            .iter()
            .max_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))
            .map(|(_, v)| *v)?,
    };
    v.is_finite().then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(h: u32) -> DateTime<Utc> {
        format!("2026-12-01T{h:02}:00:00Z").parse().unwrap()
    }

    #[test]
    fn rules() {
        let s = [(t(20), 81.0), (t(7), 80.0), (t(12), f64::NAN)];
        assert_eq!(aggregate(DayAgg::Last, &s), Some(81.0));
        assert_eq!(aggregate(DayAgg::Sum, &s), Some(161.0));
        assert_eq!(aggregate(DayAgg::Mean, &s), Some(80.5));
        assert_eq!(aggregate(DayAgg::Sum, &[]), None);
        assert_eq!(
            aggregate(DayAgg::Sum, &[(t(1), f64::MAX), (t(2), f64::MAX)]),
            None
        );
        assert_eq!(day_agg(metric::STEPS), DayAgg::Sum);
        assert_eq!(day_agg(metric::WEIGHT_KG), DayAgg::Last);
        assert_eq!(day_agg(metric::HRV_MS), DayAgg::Mean);
    }
}
