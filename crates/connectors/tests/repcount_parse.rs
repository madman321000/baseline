//! Snapshot test of the RepCount CSV parser over a made-up export.
#![allow(clippy::unwrap_used)]

use baseline_connectors::repcount::{parse_csv_in, ParsedExport, SetType};
use chrono::FixedOffset;

const HEADER: &str = "Workout Start,Workout End,Exercise,Weight,Reps,Notes,Kcal,Distance,Duration,Category,Name,Bodyweight,Set type\n";

const EXPORT: &str = concat!(
    "Workout Start,Workout End,Exercise,Weight,Reps,Notes,Kcal,Distance,Duration,Category,Name,Bodyweight,Set type\n",
    "\"2024-03-04 07:00\",\"2024-03-04 08:00\",\"Bench Press\",\"45\",\"10\",\"\",\"\",\"\",\"\",\"Chest\",\"Push A\",\"180.5\",\"warmup\"\n",
    "\"2024-03-04 07:00\",\"2024-03-04 08:00\",\"Bench Press\",\"132.5\",\"5\",\"felt \"\"heavy\"\", slow\",\"\",\"\",\"\",\"Chest\",\"Push A\",\"180.5\",\"normal\"\n",
    "\"2024-03-04 07:00\",\"2024-03-04 08:00\",\"Bench Press\",\"100\",\"8\",\"\",\"\",\"\",\"\",\"Chest\",\"Push A\",\"180.5\",\"dropset\"\n",
    "\"2024-03-04 07:00\",\"2024-03-04 08:00\",\"Assisted Dips\",\"-40\",\"8\",\"\",\"\",\"\",\"\",\"Triceps\",\"Push A\",\"180.5\",\"normal\"\n",
    "\"2024-03-04 07:00\",\"2024-03-04 08:00\",\"Plank\",\"\",\"\",\"\",\"\",\"\",\"60\",\"Core\",\"Push A\",\"180.5\",\"normal\"\n",
    "\"2024-03-04 07:00\",\"2024-03-04 08:00\",\"Push Up\",\"\",\"\",\"\",\"\",\"\",\"\",\"\",\"Push A\",\"180.5\",\"normal\"\n",
    "\"2024-03-06 18:00\",\"2024-03-06 19:00\",\"Squat\",\"185\",\"5\",\"\",\"\",\"\",\"\",\"Legs\",\"Legs\",\"\",\"normal\"\n",
    "\"2024-03-06 18:00\",\"2024-03-06 19:00\",\"Squat\",\"185\",\"5\",\"\",\"\",\"\",\"\",\"Legs\",\"Legs\",\"\",\"normal\"\n",
    "\"2024-03-06 18:00\",\"2024-03-06 19:00\",\"Squat\",\"185\",\"5\",\"\",\"\",\"\",\"\",\"Legs\",\"Legs\",\"\",\"superset\"\n",
    "\"2024-03-06 18:00\",\"oops\",\"Squat\",\"185\",\"5\",\"\",\"\",\"\",\"\",\"Legs\",\"Legs\",\"\",\"normal\"\n",
    "\"2024-03-06 18:00\",\"2024-03-06 19:00\",\"Squat\"\n",
);

fn zone() -> FixedOffset {
    FixedOffset::west_opt(5 * 3600).unwrap()
}

fn parsed() -> ParsedExport {
    parse_csv_in(EXPORT, &zone()).unwrap()
}

#[test]
fn parses_made_up_export() {
    insta::assert_json_snapshot!(parsed());
}

#[test]
fn identical_sets_get_distinct_stable_hashes() {
    let first = parsed();
    let squats: Vec<_> = first
        .sets
        .iter()
        .filter(|s| s.exercise == "Squat")
        .collect();
    assert_eq!(squats.len(), 2);
    assert_ne!(squats[0].hash, squats[1].hash);
    let hashes = |p: &ParsedExport| p.sets.iter().map(|s| s.hash.clone()).collect::<Vec<_>>();
    assert_eq!(hashes(&first), hashes(&parsed()));
}

#[test]
fn bad_rows_are_reported_with_line_numbers() {
    let p = parsed();
    let lines: Vec<usize> = p.issues.iter().map(|i| i.line).collect();
    assert_eq!(lines, vec![10, 11, 12]);
    assert_eq!(p.sets.len(), 8);
}

#[test]
fn converts_units_and_types() {
    let p = parsed();
    assert_eq!(p.sets[0].set_type, SetType::Warmup);
    assert!((p.sets[3].weight_kg.unwrap() + 18.143_694_8).abs() < 1e-6);
    assert_eq!(p.sets[4].duration_s, Some(60));
    assert!(p.sets[6].bodyweight_kg.is_none());
}

#[test]
fn rejects_unexpected_header() {
    assert!(parse_csv_in("a,b\n1,2\n", &zone()).is_err());
    assert!(parse_csv_in("", &zone()).is_err());
    assert!(parse_csv_in(HEADER, &zone()).unwrap().sets.is_empty());
}
