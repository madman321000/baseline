//! Canonical (merged) activities and their links to raw records.

use std::collections::BTreeMap;

use baseline_core::model::{Activity, Source, SportFamily, ZoneTime};
use chrono::{DateTime, NaiveDate, Utc};

use crate::raw::{source_from, sport_from};
use crate::{day, parse_day, parse_ts, ts, Result, Store, StoreError};

/// A canonical activity to insert, with the raw rows it was merged from.
#[derive(Debug, Clone, PartialEq)]
pub struct NewActivity {
    pub start_utc: DateTime<Utc>,
    pub end_utc: DateTime<Utc>,
    pub date_local: NaiveDate,
    pub sport_family: SportFamily,
    pub distance_m: Option<f64>,
    pub moving_s: Option<f64>,
    pub avg_hr: Option<f64>,
    pub max_hr: Option<f64>,
    pub kj: Option<f64>,
    pub trimp: Option<f64>,
    pub load_method: Option<String>,
    pub strain: Option<f64>,
    pub zone_time: Option<ZoneTime>,
    pub primary_source: Source,
    pub user_locked: bool,
    pub raw_ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActivityRow {
    pub activity: Activity,
    pub load_method: Option<String>,
    pub raw_ids: Vec<i64>,
}

impl Store {
    /// Insert a canonical activity and link its raw rows (a raw row can belong to only one activity).
    pub async fn insert_activity(&self, a: &NewActivity) -> Result<i64> {
        let mut tx = self.write_tx().await?;
        let id = insert_activity_tx(&mut tx, a).await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Atomically delete the *automatic* (not user-locked) activities linked to any of `raw_ids`,
    /// then insert `new`. Raw rows are untouched. Returns the new activity ids.
    ///
    /// Callers pass whole dedup components: every raw row of a deleted activity should appear in some
    /// `new` entry, otherwise it is left unlinked (see [`Store::unlinked_raw_ids`]).
    /// Fails with [`StoreError::Locked`] (and changes nothing) if a `new` entry includes a raw row
    /// that belongs to a user-locked activity — automatic merges never touch locked activities.
    ///
    /// A new activity with exactly the records of a deleted one keeps that one's id, so ids the UI holds
    /// stay valid across recomputes.
    pub async fn replace_auto_activities(
        &self,
        raw_ids: &[i64],
        new: &[NewActivity],
    ) -> Result<Vec<i64>> {
        let mut tx = self.write_tx().await?;
        // Members of every automatic activity about to be deleted, to reuse ids.
        let mut old: BTreeMap<Vec<i64>, i64> = BTreeMap::new();
        for rid in raw_ids {
            let act = sqlx::query_scalar!(
                r#"SELECT a.id as "id!" FROM activity a JOIN activity_link l ON l.activity_id = a.id
                   WHERE l.raw_activity_id = ? AND a.user_locked = 0"#,
                rid
            )
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(id) = act {
                if !old.values().any(|v| *v == id) {
                    let members = sqlx::query_scalar!(
                        "SELECT raw_activity_id FROM activity_link WHERE activity_id = ? ORDER BY raw_activity_id",
                        id
                    )
                    .fetch_all(&mut *tx)
                    .await?;
                    old.insert(members, id);
                }
            }
        }
        for rid in raw_ids {
            sqlx::query!(
                "DELETE FROM activity WHERE user_locked = 0 AND id IN
                   (SELECT activity_id FROM activity_link WHERE raw_activity_id = ?)",
                rid
            )
            .execute(&mut *tx)
            .await?;
        }
        let mut reuse = Vec::with_capacity(new.len());
        for a in new {
            for rid in &a.raw_ids {
                let locked = sqlx::query_scalar!(
                    r#"SELECT 1 as "x!: i64" FROM activity_link l JOIN activity a ON a.id = l.activity_id
                       WHERE l.raw_activity_id = ? AND a.user_locked = 1"#,
                    rid
                )
                .fetch_optional(&mut *tx)
                .await?;
                if locked.is_some() {
                    return Err(StoreError::Locked(*rid));
                }
            }
            let mut key = a.raw_ids.clone();
            key.sort_unstable();
            reuse.push(old.remove(&key));
        }
        // Activities keeping their id go in first: a fresh rowid (max + 1) could otherwise take an id
        // a later entry still needs.
        let mut ids = vec![0; new.len()];
        for pass_reuse in [true, false] {
            for (i, a) in new.iter().enumerate() {
                if reuse[i].is_some() == pass_reuse {
                    ids[i] = insert_activity_with_id(&mut tx, a, reuse[i]).await?;
                }
            }
        }
        tx.commit().await?;
        Ok(ids)
    }

    /// Atomically delete `delete` (locked or not) and insert `new` — the manual merge/unmerge path.
    pub async fn replace_activities(
        &self,
        delete: &[i64],
        new: &[NewActivity],
    ) -> Result<Vec<i64>> {
        let mut tx = self.write_tx().await?;
        for id in delete {
            sqlx::query!("DELETE FROM activity WHERE id = ?", id)
                .execute(&mut *tx)
                .await?;
        }
        let mut ids = Vec::with_capacity(new.len());
        for a in new {
            ids.push(insert_activity_tx(&mut tx, a).await?);
        }
        tx.commit().await?;
        Ok(ids)
    }

    /// Delete one canonical activity (its links go with it; raw rows stay).
    pub async fn delete_activity(&self, id: i64) -> Result<()> {
        sqlx::query!("DELETE FROM activity WHERE id = ?", id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The canonical activity a raw row belongs to, with its lock flag.
    pub async fn activity_of_raw(&self, raw_id: i64) -> Result<Option<(i64, bool)>> {
        let r = sqlx::query!(
            r#"SELECT a.id as "id!", a.user_locked FROM activity a
               JOIN activity_link l ON l.activity_id = a.id WHERE l.raw_activity_id = ?"#,
            raw_id
        )
        .fetch_optional(&self.pool)
        .await?;
        Ok(r.map(|r| (r.id, r.user_locked != 0)))
    }

    pub async fn activity_raw_ids(&self, activity_id: i64) -> Result<Vec<i64>> {
        Ok(sqlx::query_scalar!(
            "SELECT raw_activity_id FROM activity_link WHERE activity_id = ? ORDER BY raw_activity_id",
            activity_id
        )
        .fetch_all(&self.pool)
        .await?)
    }

    /// Canonical activities starting in `[from, to)`, newest first.
    pub async fn activities_between(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<ActivityRow>> {
        let (f, t) = (ts(from), ts(to));
        let rows = sqlx::query!(
            r#"SELECT id as "id!", start_utc, end_utc, date_local, sport_family, distance_m, moving_s, avg_hr, max_hr,
                      kj, trimp, load_method, strain, zone_json, primary_source, merged_from_json, user_locked
               FROM activity WHERE start_utc >= ? AND start_utc < ? ORDER BY start_utc DESC, id DESC"#,
            f,
            t
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let sources: Vec<Source> = serde_json::from_str(&r.merged_from_json)?;
            let zone_time = r
                .zone_json
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?;
            let raw_ids = self.activity_raw_ids(r.id).await?;
            out.push(ActivityRow {
                activity: Activity {
                    id: r.id,
                    start_utc: parse_ts("activity.start_utc", &r.start_utc)?,
                    end_utc: parse_ts("activity.end_utc", &r.end_utc)?,
                    date_local: parse_day("activity.date_local", &r.date_local)?,
                    sport_family: sport_from("activity.sport_family", &r.sport_family)?,
                    distance_m: r.distance_m,
                    moving_s: r.moving_s,
                    avg_hr: r.avg_hr,
                    max_hr: r.max_hr,
                    kj: r.kj,
                    trimp: r.trimp,
                    strain: r.strain,
                    zone_time,
                    primary_source: source_from("activity.primary_source", &r.primary_source)?,
                    sources,
                    user_locked: r.user_locked != 0,
                },
                load_method: r.load_method,
                raw_ids,
            });
        }
        Ok(out)
    }

    /// Raw rows not linked to any canonical activity (e.g. after an unmerge, before recompute).
    pub async fn unlinked_raw_ids(&self) -> Result<Vec<i64>> {
        Ok(sqlx::query_scalar!(
            r#"SELECT r.id as "id!" FROM raw_activity r
               WHERE NOT EXISTS (SELECT 1 FROM activity_link l WHERE l.raw_activity_id = r.id) ORDER BY r.id"#
        )
        .fetch_all(&self.pool)
        .await?)
    }
}

async fn insert_activity_tx(tx: &mut sqlx::SqliteConnection, a: &NewActivity) -> Result<i64> {
    insert_activity_with_id(tx, a, None).await
}

/// Insert with a given id (a freed one, reused), or a new one when `None`.
async fn insert_activity_with_id(
    tx: &mut sqlx::SqliteConnection,
    a: &NewActivity,
    reuse: Option<i64>,
) -> Result<i64> {
    if a.raw_ids.is_empty() {
        return Err(StoreError::Invalid(
            "a canonical activity needs at least one raw activity",
        ));
    }
    let (start, end, d) = (ts(a.start_utc), ts(a.end_utc), day(a.date_local));
    let sport = a.sport_family.as_str();
    let zone_json = a
        .zone_time
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let primary = a.primary_source.as_str();
    let mut sources: Vec<Source> = Vec::new();
    for rid in &a.raw_ids {
        let s: String = sqlx::query_scalar!("SELECT source FROM raw_activity WHERE id = ?", rid)
            .fetch_one(&mut *tx)
            .await?;
        sources.push(source_from("raw_activity.source", &s)?);
    }
    sources.sort();
    sources.dedup();
    let merged = serde_json::to_string(&sources)?;
    let locked = a.user_locked as i64;
    // Fresh ids come from a counter that only grows, so an id the UI still holds for a deleted
    // activity never points at a different one. Reused ids (same records) are passed through.
    let reuse = match reuse {
        Some(id) => Some(id),
        None => {
            let next = sqlx::query_scalar!(
                r#"SELECT MAX(
                     COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'activity.next_id'), 1),
                     COALESCE((SELECT MAX(id) FROM activity), 0) + 1) as "next!: i64""#
            )
            .fetch_one(&mut *tx)
            .await?;
            let after = (next + 1).to_string();
            sqlx::query!(
                "INSERT INTO settings (key, value) VALUES ('activity.next_id', ?)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                after
            )
            .execute(&mut *tx)
            .await?;
            Some(next)
        }
    };
    let id = sqlx::query_scalar!(
        r#"INSERT INTO activity (id, start_utc, end_utc, date_local, sport_family, distance_m, moving_s, avg_hr, max_hr, kj,
                                 trimp, load_method, strain, zone_json, primary_source, merged_from_json, user_locked)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id as "id!""#,
        reuse,
        start,
        end,
        d,
        sport,
        a.distance_m,
        a.moving_s,
        a.avg_hr,
        a.max_hr,
        a.kj,
        a.trimp,
        a.load_method,
        a.strain,
        zone_json,
        primary,
        merged,
        locked
    )
    .fetch_one(&mut *tx)
    .await?;
    for rid in &a.raw_ids {
        // A raw row moves to the new activity if it was linked elsewhere (manual merge).
        sqlx::query!("DELETE FROM activity_link WHERE raw_activity_id = ?", rid)
            .execute(&mut *tx)
            .await?;
        sqlx::query!(
            "INSERT INTO activity_link (activity_id, raw_activity_id) VALUES (?, ?)",
            id,
            rid
        )
        .execute(&mut *tx)
        .await?;
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{raw, t};

    fn new_act(raw_ids: Vec<i64>, locked: bool) -> NewActivity {
        NewActivity {
            start_utc: t("2026-12-01T07:00:00Z"),
            end_utc: t("2026-12-01T07:30:00Z"),
            date_local: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            sport_family: SportFamily::Run,
            distance_m: Some(5000.0),
            moving_s: Some(1500.0),
            avg_hr: Some(150.0),
            max_hr: Some(170.0),
            kj: None,
            trimp: Some(42.0),
            load_method: Some("banister".into()),
            strain: Some(9.1),
            zone_time: Some(ZoneTime {
                seconds: [1.0, 2.0, 3.0, 4.0, 5.0],
                meters: [0.0; 5],
            }),
            primary_source: Source::Strava,
            user_locked: locked,
            raw_ids,
        }
    }

    async fn two_raws(s: &Store) -> (i64, i64) {
        let a = s
            .upsert_raw_activity(
                &raw(
                    Source::Strava,
                    "1",
                    "2026-12-01T07:00:00Z",
                    "2026-12-01T07:30:00Z",
                ),
                "{}",
            )
            .await
            .unwrap();
        let b = s
            .upsert_raw_activity(
                &raw(
                    Source::Whoop,
                    "w1",
                    "2026-12-01T07:01:00Z",
                    "2026-12-01T07:31:00Z",
                ),
                "{}",
            )
            .await
            .unwrap();
        (a, b)
    }

    #[tokio::test]
    async fn insert_and_list() {
        let s = Store::open_in_memory().await.unwrap();
        let (a, b) = two_raws(&s).await;
        let id = s
            .insert_activity(&new_act(vec![a, b], false))
            .await
            .unwrap();
        let rows = s
            .activities_between(t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(r.activity.id, id);
        assert_eq!(r.activity.sources, vec![Source::Strava, Source::Whoop]);
        assert_eq!(r.raw_ids, vec![a, b]);
        assert_eq!(r.activity.zone_time.unwrap().seconds[4], 5.0);
        assert_eq!(s.activity_of_raw(a).await.unwrap(), Some((id, false)));
        assert!(s.unlinked_raw_ids().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn replace_auto_keeps_locked_and_raws() {
        let s = Store::open_in_memory().await.unwrap();
        let (a, b) = two_raws(&s).await;
        let locked = s.insert_activity(&new_act(vec![a], true)).await.unwrap();
        s.insert_activity(&new_act(vec![b], false)).await.unwrap();
        // Recompute touching both raws: only the auto one is replaced.
        let new_ids = s
            .replace_auto_activities(&[a, b], &[new_act(vec![b], false)])
            .await
            .unwrap();
        let rows = s
            .activities_between(t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"))
            .await
            .unwrap();
        let ids: Vec<i64> = rows.iter().map(|r| r.activity.id).collect();
        assert!(ids.contains(&locked) && ids.contains(&new_ids[0]) && ids.len() == 2);
        // Deleting an activity frees its raws but never deletes them.
        s.delete_activity(locked).await.unwrap();
        assert_eq!(s.unlinked_raw_ids().await.unwrap(), vec![a]);
        let raws = s
            .raw_activities_between(t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"))
            .await
            .unwrap();
        assert_eq!(raws.len(), 2);
    }

    #[tokio::test]
    async fn inserting_moves_links() {
        let s = Store::open_in_memory().await.unwrap();
        let (a, b) = two_raws(&s).await;
        let first = s.insert_activity(&new_act(vec![a], false)).await.unwrap();
        let merged = s.insert_activity(&new_act(vec![a, b], true)).await.unwrap();
        assert_eq!(s.activity_raw_ids(first).await.unwrap(), Vec::<i64>::new());
        assert_eq!(s.activity_raw_ids(merged).await.unwrap(), vec![a, b]);
    }

    #[tokio::test]
    async fn auto_replace_never_takes_from_locked() {
        let s = Store::open_in_memory().await.unwrap();
        let (a, b) = two_raws(&s).await;
        let locked = s.insert_activity(&new_act(vec![a, b], true)).await.unwrap();
        let r = s
            .replace_auto_activities(&[a], &[new_act(vec![a], false)])
            .await;
        assert!(matches!(r, Err(StoreError::Locked(id)) if id == a));
        // Nothing changed.
        assert_eq!(s.activity_of_raw(a).await.unwrap(), Some((locked, true)));
        assert_eq!(s.activity_raw_ids(locked).await.unwrap(), vec![a, b]);
    }

    #[tokio::test]
    async fn empty_raw_ids_rejected() {
        let s = Store::open_in_memory().await.unwrap();
        let r = s.insert_activity(&new_act(vec![], false)).await;
        assert!(matches!(r, Err(StoreError::Invalid(_))));
    }

    #[tokio::test]
    async fn raw_rows_cannot_be_deleted() {
        let s = Store::open_in_memory().await.unwrap();
        let (a, _) = two_raws(&s).await;
        let r = sqlx::query("DELETE FROM raw_activity WHERE id = ?")
            .bind(a)
            .execute(s.pool())
            .await;
        assert!(r.unwrap_err().to_string().contains("never deleted"));
    }

    #[tokio::test]
    async fn concurrent_writers_do_not_hit_busy() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("b.db")).await.unwrap();
        let mut tasks = Vec::new();
        for k in 0..8 {
            let s = s.clone();
            tasks.push(tokio::spawn(async move {
                for i in 0..40 {
                    let id = format!("{k}-{i}");
                    let rid = s
                        .upsert_raw_activity(
                            &raw(
                                Source::Strava,
                                &id,
                                "2026-12-01T07:00:00Z",
                                "2026-12-01T07:30:00Z",
                            ),
                            "{}",
                        )
                        .await?;
                    s.insert_activity(&new_act(vec![rid], false)).await?;
                }
                Ok::<_, StoreError>(())
            }));
        }
        for t in tasks {
            t.await.unwrap().unwrap();
        }
        assert_eq!(s.unlinked_raw_ids().await.unwrap().len(), 0);
    }
}
