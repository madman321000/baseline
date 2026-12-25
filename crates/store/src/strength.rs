//! Raw strength sets (RepCount): insert-only, deduplicated on the row hash.

use chrono::{DateTime, Utc};

use sqlx::Row;

use crate::{now, parse_ts, ts, Result, Store};

#[derive(Debug, Clone, PartialEq)]
pub struct NewStrengthSet {
    pub row_hash: String,
    pub workout_start: DateTime<Utc>,
    pub workout_end: DateTime<Utc>,
    pub exercise: String,
    pub load_kg: Option<f64>,
    pub reps: Option<i64>,
    pub duration_s: Option<i64>,
    pub set_type: String,
    pub category: Option<String>,
    pub routine_name: Option<String>,
    pub bodyweight_kg: Option<f64>,
    pub notes: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportCounts {
    pub new: u32,
    pub existing: u32,
    pub bad: u32,
}

impl Store {
    /// Insert sets whose hash is not stored yet and write one `ingest_log` entry under `source`.
    /// `bad` is the number of unparseable rows the caller skipped.
    pub async fn import_strength_sets(
        &self,
        source: &str,
        source_file: &str,
        bytes: i64,
        sets: &[NewStrengthSet],
        bad: u32,
    ) -> Result<ImportCounts> {
        let imported_at = now();
        let mut tx = self.write_tx().await?;
        let mut counts = ImportCounts {
            bad,
            ..ImportCounts::default()
        };
        for s in sets {
            let inserted = sqlx::query(
                "INSERT INTO raw_strength_set
                   (row_hash, workout_start, workout_end, exercise, load_kg, reps, duration_s, set_type,
                    category, routine_name, bodyweight_kg, notes, source_file, imported_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (row_hash) DO NOTHING",
            )
            .bind(&s.row_hash)
            .bind(ts(s.workout_start))
            .bind(ts(s.workout_end))
            .bind(&s.exercise)
            .bind(s.load_kg)
            .bind(s.reps)
            .bind(s.duration_s)
            .bind(&s.set_type)
            .bind(&s.category)
            .bind(&s.routine_name)
            .bind(s.bodyweight_kg)
            .bind(&s.notes)
            .bind(source_file)
            .bind(&imported_at)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if inserted == 0 {
                counts.existing += 1;
            } else {
                counts.new += 1;
            }
        }
        let status = if bad == 0 { "ok" } else { "partial" };
        let detail = format!(
            "{source_file}: {} new, {} existing, {} bad",
            counts.new, counts.existing, counts.bad
        );
        sqlx::query(
            "INSERT INTO ingest_log (source, received_at, bytes, metrics, workouts, status, detail)
             VALUES (?, ?, ?, ?, 0, ?, ?)",
        )
        .bind(source)
        .bind(&imported_at)
        .bind(bytes)
        .bind(i64::from(counts.new))
        .bind(status)
        .bind(detail)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(counts)
    }

    pub async fn strength_sets(&self) -> Result<Vec<NewStrengthSet>> {
        let rows = sqlx::query(
            "SELECT row_hash, workout_start, workout_end, exercise, load_kg, reps, duration_s,
                    set_type, category, routine_name, bodyweight_kg, notes
             FROM raw_strength_set ORDER BY workout_start, id",
        )
        .fetch_all(self.pool())
        .await?;
        rows.iter()
            .map(|r| {
                let start: String = r.try_get("workout_start")?;
                let end: String = r.try_get("workout_end")?;
                Ok(NewStrengthSet {
                    row_hash: r.try_get("row_hash")?,
                    workout_start: parse_ts("raw_strength_set.workout_start", &start)?,
                    workout_end: parse_ts("raw_strength_set.workout_end", &end)?,
                    exercise: r.try_get("exercise")?,
                    load_kg: r.try_get("load_kg")?,
                    reps: r.try_get("reps")?,
                    duration_s: r.try_get("duration_s")?,
                    set_type: r.try_get("set_type")?,
                    category: r.try_get("category")?,
                    routine_name: r.try_get("routine_name")?,
                    bodyweight_kg: r.try_get("bodyweight_kg")?,
                    notes: r.try_get("notes")?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::test_util::t;

    fn set(hash: &str) -> NewStrengthSet {
        NewStrengthSet {
            row_hash: hash.into(),
            workout_start: t("2026-12-02T07:00:00Z"),
            workout_end: t("2026-12-02T08:00:00Z"),
            exercise: "Bench Press".into(),
            load_kg: Some(100.0),
            reps: Some(5),
            duration_s: None,
            set_type: "normal".into(),
            category: Some("Chest".into()),
            routine_name: None,
            bodyweight_kg: Some(80.0),
            notes: "felt heavy".into(),
        }
    }

    async fn count(s: &Store, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(s.pool()).await.unwrap()
    }

    #[tokio::test]
    async fn stores_all_columns() {
        let s = Store::open_in_memory().await.unwrap();
        s.import_strength_sets("repcount", "a.csv", 10, &[set("h1")], 0)
            .await
            .unwrap();
        let row: (String, String, f64, i64, String, String) = sqlx::query_as(
            "SELECT workout_start, exercise, load_kg, reps, notes, source_file FROM raw_strength_set",
        )
        .fetch_one(s.pool())
        .await
        .unwrap();
        assert_eq!(
            row,
            (
                "2026-12-02T07:00:00Z".into(),
                "Bench Press".into(),
                100.0,
                5,
                "felt heavy".into(),
                "a.csv".into()
            )
        );
    }

    #[tokio::test]
    async fn importing_twice_adds_nothing() {
        let s = Store::open_in_memory().await.unwrap();
        let sets = [set("h1"), set("h2")];
        let first = s
            .import_strength_sets("repcount", "a.csv", 10, &sets, 1)
            .await
            .unwrap();
        assert_eq!(
            first,
            ImportCounts {
                new: 2,
                existing: 0,
                bad: 1
            }
        );
        let second = s
            .import_strength_sets("repcount", "a.csv", 10, &sets, 1)
            .await
            .unwrap();
        assert_eq!(
            second,
            ImportCounts {
                new: 0,
                existing: 2,
                bad: 1
            }
        );
        assert_eq!(count(&s, "SELECT COUNT(*) FROM raw_strength_set").await, 2);
        assert_eq!(count(&s, "SELECT COUNT(*) FROM ingest_log").await, 2);
    }

    #[tokio::test]
    async fn later_export_adds_only_new_sets() {
        let s = Store::open_in_memory().await.unwrap();
        s.import_strength_sets("repcount", "a.csv", 10, &[set("h1")], 0)
            .await
            .unwrap();
        let c = s
            .import_strength_sets("repcount", "b.csv", 20, &[set("h1"), set("h2")], 0)
            .await
            .unwrap();
        assert_eq!(
            c,
            ImportCounts {
                new: 1,
                existing: 1,
                bad: 0
            }
        );
        let file: String =
            sqlx::query_scalar("SELECT source_file FROM raw_strength_set WHERE row_hash = 'h1'")
                .fetch_one(s.pool())
                .await
                .unwrap();
        assert_eq!(file, "a.csv");
    }

    #[tokio::test]
    async fn logs_each_import() {
        let s = Store::open_in_memory().await.unwrap();
        s.import_strength_sets("repcount", "a.csv", 42, &[set("h1")], 2)
            .await
            .unwrap();
        let row: (String, i64, i64, String, String) =
            sqlx::query_as("SELECT source, bytes, metrics, status, detail FROM ingest_log")
                .fetch_one(s.pool())
                .await
                .unwrap();
        assert_eq!(
            row,
            (
                "repcount".into(),
                42,
                1,
                "partial".into(),
                "a.csv: 1 new, 0 existing, 2 bad".into()
            )
        );
    }

    #[tokio::test]
    async fn reads_back_stored_sets_in_workout_order() {
        let s = Store::open_in_memory().await.unwrap();
        let mut later = set("h2");
        later.workout_start = t("2026-12-03T07:00:00Z");
        later.load_kg = None;
        s.import_strength_sets("repcount", "a.csv", 10, &[later.clone(), set("h1")], 0)
            .await
            .unwrap();
        assert_eq!(s.strength_sets().await.unwrap(), [set("h1"), later]);
    }

    #[tokio::test]
    async fn raw_sets_cannot_be_deleted() {
        let s = Store::open_in_memory().await.unwrap();
        s.import_strength_sets("repcount", "a.csv", 10, &[set("h1")], 0)
            .await
            .unwrap();
        let r = sqlx::query("DELETE FROM raw_strength_set")
            .execute(s.pool())
            .await;
        assert!(r.is_err());
        assert_eq!(count(&s, "SELECT COUNT(*) FROM raw_strength_set").await, 1);
    }
}
