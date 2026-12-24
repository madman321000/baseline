use baseline_store::{ImportCounts, NewStrengthSet, Store};

use super::{ParsedExport, RepCountSet, SetType};
use crate::error::Result;

const SOURCE: &str = "repcount";

fn set_type_name(t: SetType) -> &'static str {
    match t {
        SetType::Normal => "normal",
        SetType::Warmup => "warmup",
        SetType::Dropset => "dropset",
    }
}

fn to_new(s: &RepCountSet) -> NewStrengthSet {
    NewStrengthSet {
        row_hash: s.hash.clone(),
        workout_start: s.workout_start,
        workout_end: s.workout_end,
        exercise: s.exercise.clone(),
        load_kg: s.weight_kg,
        reps: s.reps.map(i64::from),
        duration_s: s.duration_s.map(i64::from),
        set_type: set_type_name(s.set_type).into(),
        category: s.category.clone(),
        routine_name: s.routine.clone(),
        bodyweight_kg: s.bodyweight_kg,
        notes: s.notes.clone(),
    }
}

/// Store the sets of a parsed export, skipping those already stored, and log the import.
pub async fn store_export(
    store: &Store,
    export: &ParsedExport,
    file_name: &str,
    bytes: usize,
) -> Result<ImportCounts> {
    let sets: Vec<NewStrengthSet> = export.sets.iter().map(to_new).collect();
    let bad = u32::try_from(export.issues.len()).unwrap_or(u32::MAX);
    let bytes = i64::try_from(bytes).unwrap_or(i64::MAX);
    Ok(store
        .import_strength_sets(SOURCE, file_name, bytes, &sets, bad)
        .await?)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::repcount::parse_csv_in;
    use chrono::Utc;

    const HEADER: &str = "Workout Start,Workout End,Exercise,Weight,Reps,Notes,Kcal,Distance,Duration,Category,Name,Bodyweight,Set type\n";
    const ROW1: &str = "\"2024-03-04 07:00\",\"2024-03-04 08:00\",\"Bench Press\",\"100\",\"5\",\"\",\"\",\"\",\"\",\"Chest\",\"Push A\",\"80\",\"normal\"\n";
    const ROW2: &str = "\"2024-03-06 18:00\",\"2024-03-06 19:00\",\"Squat\",\"140\",\"5\",\"\",\"\",\"\",\"\",\"Legs\",\"Legs\",\"80\",\"warmup\"\n";
    const BAD: &str = "\"2024-03-06 18:00\",\"oops\",\"Squat\",\"185\",\"5\",\"\",\"\",\"\",\"\",\"Legs\",\"Legs\",\"\",\"normal\"\n";

    async fn import(store: &Store, rows: &str) -> ImportCounts {
        let text = format!("{HEADER}{rows}");
        let export = parse_csv_in(&text, &Utc).unwrap();
        store_export(store, &export, "export.csv", text.len())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn same_file_twice_adds_nothing_and_later_export_adds_new_sets() {
        let store = Store::open_in_memory().await.unwrap();
        let first = import(&store, &format!("{ROW1}{BAD}")).await;
        assert_eq!((first.new, first.existing, first.bad), (1, 0, 1));
        let again = import(&store, &format!("{ROW1}{BAD}")).await;
        assert_eq!((again.new, again.existing, again.bad), (0, 1, 1));
        let later = import(&store, &format!("{ROW1}{ROW2}")).await;
        assert_eq!((later.new, later.existing, later.bad), (1, 1, 0));
    }
}
