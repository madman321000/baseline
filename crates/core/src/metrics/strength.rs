use std::collections::BTreeMap;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

pub const MIN_REPS: u32 = 1;
pub const MAX_REPS: u32 = 10;
pub const SHORT_WINDOW_DAYS: i64 = 28;
pub const LONG_WINDOW_DAYS: i64 = 84;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum SetKind {
    Normal,
    Warmup,
    Dropset,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrengthSet {
    pub exercise: String,
    pub load_kg: f64,
    pub reps: u32,
    pub kind: SetKind,
    pub workout_start: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct WorkoutBest {
    pub exercise: String,
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub workout_start: DateTime<Utc>,
    pub e1rm_kg: f64,
}

pub fn epley(load_kg: f64, reps: u32) -> f64 {
    if reps == 1 {
        load_kg
    } else {
        load_kg * (1.0 + f64::from(reps) / 30.0)
    }
}

fn known_bodyweight(bodyweight_kg: Option<f64>) -> Option<f64> {
    bodyweight_kg.filter(|b| b.is_finite() && *b > 0.0)
}

pub fn effective_load_kg(set: &StrengthSet, bodyweight_kg: Option<f64>) -> Option<f64> {
    let load = if set.load_kg < 0.0 {
        known_bodyweight(bodyweight_kg)? + set.load_kg
    } else {
        set.load_kg
    };
    (load.is_finite() && load > 0.0).then_some(load)
}

pub fn set_e1rm(set: &StrengthSet, bodyweight_kg: Option<f64>) -> Option<f64> {
    if set.kind != SetKind::Normal || !(MIN_REPS..=MAX_REPS).contains(&set.reps) {
        return None;
    }
    effective_load_kg(set, bodyweight_kg).map(|load| epley(load, set.reps))
}

pub fn best_per_workout(sets: &[StrengthSet], bodyweight_kg: Option<f64>) -> Vec<WorkoutBest> {
    let mut best: BTreeMap<(&str, DateTime<Utc>), f64> = BTreeMap::new();
    for set in sets {
        if let Some(e1rm) = set_e1rm(set, bodyweight_kg) {
            let slot = best
                .entry((set.exercise.as_str(), set.workout_start))
                .or_insert(e1rm);
            *slot = slot.max(e1rm);
        }
    }
    best.into_iter()
        .map(|((exercise, workout_start), e1rm_kg)| WorkoutBest {
            exercise: exercise.to_string(),
            workout_start,
            e1rm_kg,
        })
        .collect()
}

pub fn total_volume_kg(sets: &[StrengthSet], bodyweight_kg: Option<f64>) -> f64 {
    sets.iter()
        .filter(|s| s.kind != SetKind::Warmup)
        .filter_map(|s| effective_load_kg(s, bodyweight_kg).map(|load| load * f64::from(s.reps)))
        .sum()
}

pub fn series(bests: &[WorkoutBest], exercise: &str) -> Vec<(DateTime<Utc>, f64)> {
    let mut points: Vec<_> = bests
        .iter()
        .filter(|b| b.exercise == exercise)
        .map(|b| (b.workout_start, b.e1rm_kg))
        .collect();
    points.sort_by_key(|p| p.0);
    points
}

fn max_of(values: impl Iterator<Item = f64>) -> Option<f64> {
    values.fold(None, |acc, v| Some(acc.map_or(v, |a: f64| a.max(v))))
}

pub fn all_time_pr(series: &[(DateTime<Utc>, f64)]) -> Option<f64> {
    max_of(series.iter().map(|p| p.1))
}

fn best_between(
    series: &[(DateTime<Utc>, f64)],
    after: DateTime<Utc>,
    until: DateTime<Utc>,
) -> Option<f64> {
    max_of(
        series
            .iter()
            .filter(|(at, _)| *at > after && *at <= until)
            .map(|p| p.1),
    )
}

pub fn rolling_pr(series: &[(DateTime<Utc>, f64)], now: DateTime<Utc>, days: i64) -> Option<f64> {
    best_between(series, now - Duration::days(days), now)
}

pub fn percent_change(
    series: &[(DateTime<Utc>, f64)],
    now: DateTime<Utc>,
    days: i64,
) -> Option<f64> {
    let window = Duration::days(days);
    let recent = best_between(series, now - window, now)?;
    let previous = best_between(series, now - window - window, now - window)?;
    (previous > 0.0).then_some((recent - previous) / previous * 100.0)
}

pub fn relative_strength(e1rm_kg: f64, bodyweight_kg: Option<f64>) -> Option<f64> {
    known_bodyweight(bodyweight_kg).map(|b| e1rm_kg / b)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn day(d: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 1, 1, 8, 0, 0).unwrap() + Duration::days(d)
    }

    fn set(exercise: &str, load_kg: f64, reps: u32, d: i64) -> StrengthSet {
        StrengthSet {
            exercise: exercise.to_string(),
            load_kg,
            reps,
            kind: SetKind::Normal,
            workout_start: day(d),
        }
    }

    fn assisted(load_kg: f64, reps: u32) -> StrengthSet {
        set("Assisted Pull-up", load_kg, reps, 0)
    }

    #[test]
    fn epley_hand_computed() {
        assert_eq!(epley(100.0, 1), 100.0);
        assert!((epley(100.0, 5) - 100.0 * (1.0 + 5.0 / 30.0)).abs() < 1e-9);
        assert!((epley(60.0, 10) - 80.0).abs() < 1e-9);
        assert!((epley(80.0, 3) - 88.0).abs() < 1e-9);
    }

    #[test]
    fn set_e1rm_counts_only_normal_sets_in_rep_range() {
        let five = set_e1rm(&set("Squat", 100.0, 5, 0), None).unwrap();
        assert!((five - 116.666_666_666).abs() < 1e-6);
        assert_eq!(set_e1rm(&set("Squat", 100.0, 0, 0), None), None);
        assert_eq!(set_e1rm(&set("Squat", 100.0, 11, 0), None), None);
        assert!(set_e1rm(&set("Squat", 100.0, 10, 0), None).is_some());
        assert_eq!(set_e1rm(&set("Squat", 0.0, 5, 0), None), None);
        assert_eq!(set_e1rm(&set("Squat", -5.0, 5, 0), None), None);
        assert_eq!(set_e1rm(&set("Squat", f64::NAN, 5, 0), None), None);
    }

    #[test]
    fn warmups_and_dropsets_never_count() {
        for kind in [SetKind::Warmup, SetKind::Dropset] {
            let s = StrengthSet {
                kind,
                ..set("Squat", 100.0, 5, 0)
            };
            assert_eq!(set_e1rm(&s, Some(80.0)), None);
        }
    }

    #[test]
    fn assisted_uses_bodyweight_plus_negative_load() {
        assert_eq!(
            effective_load_kg(&assisted(-30.0, 5), Some(80.0)),
            Some(50.0)
        );
        let e1rm = set_e1rm(&assisted(-30.0, 3), Some(80.0)).unwrap();
        assert!((e1rm - 55.0).abs() < 1e-9);
    }

    #[test]
    fn assisted_skipped_without_bodyweight_or_with_too_much_assistance() {
        assert_eq!(set_e1rm(&assisted(-30.0, 5), None), None);
        assert_eq!(set_e1rm(&assisted(-30.0, 5), Some(0.0)), None);
        assert_eq!(set_e1rm(&assisted(-80.0, 5), Some(80.0)), None);
        assert_eq!(set_e1rm(&assisted(-90.0, 5), Some(80.0)), None);
    }

    #[test]
    fn non_assisted_ignores_bodyweight() {
        assert_eq!(
            effective_load_kg(&set("Bench", 60.0, 5, 0), Some(80.0)),
            Some(60.0)
        );
    }

    #[test]
    fn best_per_workout_takes_max_per_exercise_and_day() {
        let sets = vec![
            set("Squat", 100.0, 5, 0),
            set("Squat", 110.0, 1, 0),
            set("Squat", 60.0, 5, 0),
            set("Squat", 100.0, 3, 7),
            set("Bench", 60.0, 10, 0),
            StrengthSet {
                kind: SetKind::Warmup,
                ..set("Bench", 200.0, 1, 0)
            },
        ];
        let bests = best_per_workout(&sets, None);
        assert_eq!(bests.len(), 3);
        let squat0 = bests
            .iter()
            .find(|b| b.exercise == "Squat" && b.workout_start == day(0))
            .unwrap();
        assert!((squat0.e1rm_kg - 116.666_666_666).abs() < 1e-6);
        let bench = bests.iter().find(|b| b.exercise == "Bench").unwrap();
        assert!((bench.e1rm_kg - 80.0).abs() < 1e-9);
    }

    #[test]
    fn best_per_workout_with_assisted_sets_and_bodyweight() {
        let sets = vec![
            set("Assisted Pull-up", -30.0, 5, 0),
            set("Assisted Pull-up", -20.0, 3, 0),
            set("Assisted Pull-up", -30.0, 5, 7),
        ];
        let with_bw = best_per_workout(&sets, Some(80.0));
        assert_eq!(with_bw.len(), 2);
        assert!((with_bw[0].e1rm_kg - 66.0).abs() < 1e-9);
        assert!((with_bw[1].e1rm_kg - 50.0 * (1.0 + 5.0 / 30.0)).abs() < 1e-9);
        assert!(best_per_workout(&sets, None).is_empty());
        let mixed = vec![
            set("Assisted Pull-up", -30.0, 5, 0),
            set("Bench", 60.0, 5, 0),
        ];
        let bests = best_per_workout(&mixed, None);
        assert_eq!(bests.len(), 1);
        assert_eq!(bests[0].exercise, "Bench");
    }

    #[test]
    fn positive_load_is_never_treated_as_assisted() {
        assert_eq!(
            effective_load_kg(&set("Pull-up", 10.0, 5, 0), Some(80.0)),
            Some(10.0)
        );
        assert_eq!(effective_load_kg(&set("Pull-up", -10.0, 5, 0), None), None);
    }

    #[test]
    fn volume_uses_effective_load_and_skips_warmups() {
        let mut warmup = set("Squat", 40.0, 10, 0);
        warmup.kind = SetKind::Warmup;
        let mut dropset = set("Squat", 50.0, 10, 0);
        dropset.kind = SetKind::Dropset;
        let sets = [
            set("Squat", 100.0, 5, 0),
            warmup,
            dropset,
            set("Assisted Dips (assisted)", -20.0, 5, 0),
            set("Farmer Walk", 40.0, 10, 0),
        ];
        assert_eq!(
            total_volume_kg(&sets, Some(80.0)),
            500.0 + 500.0 + 300.0 + 400.0
        );
        assert_eq!(total_volume_kg(&sets, None), 500.0 + 500.0 + 400.0);
        assert_eq!(total_volume_kg(&[], None), 0.0);
    }

    #[test]
    fn series_is_sorted_by_time_and_filtered_by_exercise() {
        let sets = vec![
            set("Squat", 110.0, 1, 14),
            set("Squat", 100.0, 1, 0),
            set("Bench", 60.0, 1, 7),
        ];
        let bests = best_per_workout(&sets, None);
        assert_eq!(
            series(&bests, "Squat"),
            vec![(day(0), 100.0), (day(14), 110.0)]
        );
        assert!(series(&bests, "Row").is_empty());
    }

    #[test]
    fn prs_all_time_and_rolling() {
        let s = vec![(day(0), 120.0), (day(50), 100.0), (day(60), 105.0)];
        assert_eq!(all_time_pr(&s), Some(120.0));
        assert_eq!(all_time_pr(&[]), None);
        assert_eq!(rolling_pr(&s, day(60), 28), Some(105.0));
        assert_eq!(rolling_pr(&s, day(60), 84), Some(120.0));
        assert_eq!(rolling_pr(&s, day(200), 28), None);
    }

    #[test]
    fn percent_change_hand_computed() {
        let s = vec![
            (day(10), 100.0),
            (day(20), 90.0),
            (day(40), 110.0),
            (day(55), 99.0),
        ];
        let pct = percent_change(&s, day(56), SHORT_WINDOW_DAYS).unwrap();
        assert!((pct - 10.0).abs() < 1e-9);
    }

    #[test]
    fn percent_change_negative_and_long_window() {
        let s = vec![(day(10), 200.0), (day(100), 150.0)];
        let pct = percent_change(&s, day(120), LONG_WINDOW_DAYS).unwrap();
        assert!((pct + 25.0).abs() < 1e-9);
    }

    #[test]
    fn percent_change_none_when_a_window_is_empty() {
        assert_eq!(
            percent_change(&[(day(40), 110.0)], day(56), SHORT_WINDOW_DAYS),
            None
        );
        assert_eq!(
            percent_change(&[(day(10), 100.0)], day(56), SHORT_WINDOW_DAYS),
            None
        );
        assert_eq!(percent_change(&[], day(56), SHORT_WINDOW_DAYS), None);
    }

    #[test]
    fn window_boundaries_are_open_below_and_closed_above() {
        let s = vec![(day(28), 100.0), (day(56), 110.0)];
        let pct = percent_change(&s, day(56), 28).unwrap();
        assert!((pct - 10.0).abs() < 1e-9);
        assert_eq!(rolling_pr(&[(day(28), 100.0)], day(56), 28), None);
    }

    #[test]
    fn relative_strength_hand_computed() {
        assert_eq!(relative_strength(160.0, Some(80.0)), Some(2.0));
        assert_eq!(relative_strength(160.0, None), None);
        assert_eq!(relative_strength(160.0, Some(0.0)), None);
        assert_eq!(relative_strength(160.0, Some(f64::NAN)), None);
    }

    mod props {
        use proptest::prelude::*;

        use super::*;

        proptest! {
            #[test]
            fn e1rm_monotonic_in_load(load in 0.5f64..400.0, extra in 0.0f64..200.0, reps in 1u32..=10) {
                prop_assert!(epley(load + extra, reps) >= epley(load, reps));
            }

            #[test]
            fn e1rm_monotonic_in_reps(load in 0.5f64..400.0, reps in 1u32..10) {
                prop_assert!(epley(load, reps + 1) >= epley(load, reps));
            }

            #[test]
            fn e1rm_at_least_load(load in 0.5f64..400.0, reps in 1u32..=10) {
                prop_assert!(epley(load, reps) >= load);
            }
        }
    }
}
