use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};

pub const WEEK_DAYS: i64 = 7;
pub const MONTH_DAYS: i64 = 30;
pub const MIN_WEEKLY_RATE_KG: f64 = 0.02;
pub const MAX_ETA_DAYS: f64 = 5.0 * 365.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct WeightGoal {
    pub goal_kg: f64,
    pub current_kg: Option<f64>,
    pub trend_kg: Option<f64>,
    pub avg_7d_kg: Option<f64>,
    pub avg_30d_kg: Option<f64>,
    pub change_7d_kg: Option<f64>,
    pub change_30d_kg: Option<f64>,
    pub remaining_kg: Option<f64>,
    pub weekly_rate_kg: Option<f64>,
    #[cfg_attr(feature = "ts", ts(type = "string | null"))]
    pub eta: Option<NaiveDate>,
}

fn mean_in(weights: &BTreeMap<NaiveDate, f64>, from: NaiveDate, to: NaiveDate) -> Option<f64> {
    let v: Vec<f64> = weights
        .range(from..=to)
        .map(|(_, w)| *w)
        .filter(|w| w.is_finite() && *w > 0.0)
        .collect();
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

fn trend_change(trend: &[(NaiveDate, f64)], today: NaiveDate, days: i64) -> Option<f64> {
    let (_, last) = *trend.last()?;
    let before = trend
        .iter()
        .find(|(d, _)| *d == today - Duration::days(days))?;
    Some(last - before.1)
}

fn estimate(remaining_kg: f64, weekly_rate_kg: f64, today: NaiveDate) -> Option<NaiveDate> {
    if remaining_kg == 0.0 {
        return Some(today);
    }
    let heading_there = remaining_kg.signum() == weekly_rate_kg.signum();
    if !heading_there || weekly_rate_kg.abs() < MIN_WEEKLY_RATE_KG {
        return None;
    }
    let days = remaining_kg / weekly_rate_kg * WEEK_DAYS as f64;
    (days <= MAX_ETA_DAYS).then(|| today + Duration::days(days.ceil() as i64))
}

pub fn weight_goal(
    goal_kg: f64,
    weights: &BTreeMap<NaiveDate, f64>,
    trend: &[(NaiveDate, f64)],
    today: NaiveDate,
) -> WeightGoal {
    let trend_kg = trend.last().map(|(_, t)| *t);
    let change_30d_kg = trend_change(trend, today, MONTH_DAYS);
    let weekly_rate_kg = change_30d_kg.map(|c| c * WEEK_DAYS as f64 / MONTH_DAYS as f64);
    let month_start = today - Duration::days(MONTH_DAYS - 1);
    let current_kg = weights
        .range(month_start..=today)
        .map(|(_, w)| *w)
        .rfind(|w| w.is_finite() && *w > 0.0);
    let remaining_kg = current_kg.and(trend_kg).map(|t| goal_kg - t);
    WeightGoal {
        goal_kg,
        current_kg,
        trend_kg,
        avg_7d_kg: mean_in(weights, today - Duration::days(WEEK_DAYS - 1), today),
        avg_30d_kg: mean_in(weights, month_start, today),
        change_7d_kg: trend_change(trend, today, WEEK_DAYS),
        change_30d_kg,
        remaining_kg,
        weekly_rate_kg,
        eta: remaining_kg
            .zip(weekly_rate_kg)
            .and_then(|(r, w)| estimate(r, w, today)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::fuel::weight_trend;

    fn d(day: i64) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, 1).unwrap() + Duration::days(day - 1)
    }

    #[test]
    fn averages_changes_and_eta_hand_computed() {
        let w: BTreeMap<_, _> = (1..=40).map(|i| (d(i), 90.0 - 0.1 * i as f64)).collect();
        let t = weight_trend(&w, d(1), d(40), None);
        let g = weight_goal(80.0, &w, &t, d(40));
        assert!((g.current_kg.unwrap() - 86.0).abs() < 1e-9);
        assert!((g.avg_7d_kg.unwrap() - 86.3).abs() < 1e-9);
        assert!((g.avg_30d_kg.unwrap() - 87.45).abs() < 1e-9);
        let (c7, c30) = (g.change_7d_kg.unwrap(), g.change_30d_kg.unwrap());
        assert!(c7 < 0.0 && c30 < c7);
        assert!((g.weekly_rate_kg.unwrap() - c30 * 7.0 / 30.0).abs() < 1e-12);
        let days = g.remaining_kg.unwrap() / g.weekly_rate_kg.unwrap() * 7.0;
        assert_eq!(g.eta, Some(d(40) + Duration::days(days.ceil() as i64)));
    }

    #[test]
    fn no_estimate_when_heading_away_flat_or_far() {
        let today = d(40);
        assert_eq!(estimate(-5.0, 0.3, today), None);
        assert_eq!(estimate(-5.0, 0.0, today), None);
        assert_eq!(estimate(-5.0, -0.01, today), None);
        assert_eq!(estimate(-50.0, -0.05, today), None);
        assert_eq!(
            estimate(-1.0, -0.5, today),
            Some(today + Duration::days(14))
        );
        assert_eq!(estimate(0.0, 0.0, today), Some(today));
    }

    #[test]
    fn current_weight_skips_invalid_latest_weigh_in() {
        let w: BTreeMap<_, _> = [(d(39), 85.0), (d(40), 0.0)].into();
        let g = weight_goal(80.0, &w, &[], d(40));
        assert_eq!(g.current_kg, Some(85.0));
    }

    #[test]
    fn stale_weigh_ins_give_no_remaining_or_estimate() {
        let w: BTreeMap<_, _> = (1..=10).map(|i| (d(i), 90.0 - 0.5 * i as f64)).collect();
        let t = weight_trend(&w, d(1), d(60), None);
        let g = weight_goal(80.0, &w, &t, d(60));
        assert_eq!(g.current_kg, None);
        assert_eq!(g.remaining_kg, None);
        assert_eq!(g.eta, None);
    }

    #[test]
    fn sparse_history_leaves_fields_empty() {
        let w: BTreeMap<_, _> = [(d(40), 85.0)].into();
        let t = weight_trend(&w, d(1), d(40), None);
        let g = weight_goal(80.0, &w, &t, d(40));
        assert_eq!(g.current_kg, Some(85.0));
        assert_eq!(g.change_7d_kg, None);
        assert_eq!(g.weekly_rate_kg, None);
        assert_eq!(g.eta, None);
        let none = weight_goal(80.0, &BTreeMap::new(), &[], d(40));
        assert_eq!(none.current_kg, None);
        assert_eq!(none.remaining_kg, None);
    }
}
