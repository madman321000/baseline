use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

pub const DEFAULT_MERGES: [(&str, &str); 3] = [
    ("Pulldowns", "Lat pulldown"),
    ("Overhead press", "Shoulder press"),
    ("Tricep press down", "Pushdowns"),
];

pub const DEFAULT_MAIN_LIFTS: [&str; 3] = ["Bench Press", "Hack squat", "Deadlift"];

pub const DEFAULT_TRACKED_LIFTS: [&str; 26] = [
    "Lat pulldown",
    "Cable Row",
    "Barbell Row",
    "T bar row",
    "Straight arm lat pulldown",
    "Face pulls",
    "Incline Dumbbell Press",
    "Shoulder Dumbbell Press",
    "Incline Bench Press",
    "Chest press",
    "Shoulder press",
    "Seated mid chest cable fly",
    "Machine flies",
    "Pushdowns",
    "Overhead tricep rope extension",
    "Barbell Bicep Curl",
    "Hammer Curl",
    "Curl machine 2",
    "Curl machine",
    "Incline dumbell curls",
    "Cable curl",
    "Squat",
    "Split Squats",
    "Leg Curls",
    "Leg Extensions",
    "Assisted Dips (assisted)",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct LiftMerge {
    pub from: String,
    pub to: String,
}

fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

pub fn default_main_lifts() -> Vec<String> {
    DEFAULT_MAIN_LIFTS.iter().map(|s| (*s).into()).collect()
}

pub fn default_tracked_lifts() -> Vec<String> {
    DEFAULT_TRACKED_LIFTS.iter().map(|s| (*s).into()).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct LiftCatalog {
    merges: HashMap<String, String>,
    names: HashMap<String, String>,
    main: Vec<String>,
    tracked: Vec<String>,
}

impl Default for LiftCatalog {
    fn default() -> LiftCatalog {
        LiftCatalog::new(&[], &default_main_lifts(), &default_tracked_lifts())
    }
}

impl LiftCatalog {
    pub fn new(extra_merges: &[LiftMerge], main: &[String], tracked: &[String]) -> LiftCatalog {
        let names = main
            .iter()
            .chain(tracked)
            .map(|lift| (key(lift), lift.trim().to_string()))
            .collect();
        let defaults = DEFAULT_MERGES
            .iter()
            .map(|(from, to)| (key(from), (*to).to_string()));
        let extras = extra_merges.iter().map(|m| (key(&m.from), m.to.clone()));
        LiftCatalog {
            merges: defaults.chain(extras).collect(),
            names,
            main: main.iter().map(|m| m.trim().to_string()).collect(),
            tracked: tracked.iter().map(|t| t.trim().to_string()).collect(),
        }
    }

    pub fn canonical(&self, exercise: &str) -> String {
        let mut name = exercise.trim().to_string();
        let mut visited = HashSet::new();
        while visited.insert(key(&name)) {
            match self.merges.get(&key(&name)) {
                Some(target) => name = target.trim().to_string(),
                None => break,
            }
        }
        self.names.get(&key(&name)).cloned().unwrap_or(name)
    }

    pub fn is_main(&self, exercise: &str) -> bool {
        self.main.contains(&self.canonical(exercise))
    }

    pub fn is_tracked(&self, exercise: &str) -> bool {
        let canonical = self.canonical(exercise);
        self.main.contains(&canonical) || self.tracked.contains(&canonical)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merge(from: &str, to: &str) -> LiftMerge {
        LiftMerge {
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn default_merges_are_case_insensitive_and_trimmed() {
        let c = LiftCatalog::default();
        assert_eq!(c.canonical("Pulldowns"), "Lat pulldown");
        assert_eq!(c.canonical("  overhead PRESS "), "Shoulder press");
        assert_eq!(c.canonical("TRICEP PRESS DOWN"), "Pushdowns");
    }

    #[test]
    fn canonical_names_normalise_case() {
        let c = LiftCatalog::default();
        assert_eq!(c.canonical(" bench press"), "Bench Press");
        assert_eq!(c.canonical("lat PULLDOWN"), "Lat pulldown");
    }

    #[test]
    fn unknown_exercise_keeps_trimmed_name() {
        assert_eq!(
            LiftCatalog::default().canonical("  Farmer Walk "),
            "Farmer Walk"
        );
    }

    #[test]
    fn main_and_tracked_membership() {
        let c = LiftCatalog::default();
        assert!(c.is_main("bench press"));
        assert!(c.is_main("Hack squat"));
        assert!(c.is_main("deadlift"));
        assert!(!c.is_main("Squat"));
        assert!(c.is_tracked("Squat"));
        assert!(c.is_tracked("Deadlift"));
        assert!(c.is_tracked("pulldowns"));
        assert!(c.is_tracked("Assisted Dips (assisted)"));
        assert!(!c.is_tracked("Farmer Walk"));
    }

    #[test]
    fn default_lists_have_expected_sizes() {
        assert_eq!(default_main_lifts().len(), 3);
        assert_eq!(default_tracked_lifts().len(), 26);
    }

    #[test]
    fn user_overrides_extend_and_replace() {
        let c = LiftCatalog::new(
            &[
                merge("Rows", "Cable Row"),
                merge("Pulldowns", "Chest press"),
            ],
            &["Squat".to_string()],
            &["Cable Row".to_string(), "Chest press".to_string()],
        );
        assert_eq!(c.canonical("rows"), "Cable Row");
        assert_eq!(c.canonical("Pulldowns"), "Chest press");
        assert!(c.is_main("squat"));
        assert!(!c.is_main("Bench Press"));
        assert!(!c.is_tracked("Bench Press"));
        assert!(c.is_tracked("rows"));
    }

    #[test]
    fn merge_targets_resolve_after_all_merges() {
        let c = LiftCatalog::new(
            &[merge("Lat pulldown", "Cable Row")],
            &[],
            &["Cable Row".to_string()],
        );
        assert_eq!(c.canonical("Pulldowns"), "Cable Row");
        assert_eq!(c.canonical("lat pulldown"), "Cable Row");
    }

    #[test]
    fn merge_cycles_terminate() {
        let c = LiftCatalog::new(&[merge("A", "B"), merge("B", "A")], &[], &[]);
        let name = c.canonical("a");
        assert!(name == "A" || name == "B");
    }
}
