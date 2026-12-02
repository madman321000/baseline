//! Small key/value-ish tables: sync cursors, settings, ingest log.

use baseline_core::model::Source;
use chrono::{DateTime, Utc};

use crate::{now, parse_ts, Result, Store};

#[derive(Debug, Clone, PartialEq)]
pub struct IngestLogEntry {
    pub received_at: DateTime<Utc>,
    pub bytes: i64,
    pub metrics: i64,
    pub workouts: i64,
    pub status: String,
    pub detail: Option<String>,
}

impl Store {
    pub async fn get_cursor(&self, source: Source, resource: &str) -> Result<Option<String>> {
        let s = source.as_str();
        Ok(sqlx::query_scalar!(
            "SELECT cursor FROM sync_cursor WHERE source = ? AND resource = ?",
            s,
            resource
        )
        .fetch_optional(&self.pool)
        .await?)
    }

    pub async fn set_cursor(&self, source: Source, resource: &str, cursor: &str) -> Result<()> {
        let (s, u) = (source.as_str(), now());
        sqlx::query!(
            "INSERT INTO sync_cursor (source, resource, cursor, updated_at) VALUES (?, ?, ?, ?)
             ON CONFLICT (source, resource) DO UPDATE SET cursor = excluded.cursor, updated_at = excluded.updated_at",
            s,
            resource,
            cursor,
            u
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn clear_cursors(&self, source: Source) -> Result<()> {
        let s = source.as_str();
        sqlx::query!("DELETE FROM sync_cursor WHERE source = ?", s)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// When any cursor of `source` was last written (≈ last successful sync step).
    pub async fn last_sync(&self, source: Source) -> Result<Option<DateTime<Utc>>> {
        let s = source.as_str();
        let v = sqlx::query_scalar!(
            r#"SELECT MAX(updated_at) as "m: String" FROM sync_cursor WHERE source = ?"#,
            s
        )
        .fetch_one(&self.pool)
        .await?;
        v.map(|t| parse_ts("sync_cursor.updated_at", &t))
            .transpose()
    }

    pub async fn get_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar!("SELECT value FROM settings WHERE key = ?", key)
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    pub async fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        sqlx::query!(
            "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            key,
            value
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn all_settings(&self) -> Result<Vec<(String, String)>> {
        let rows = sqlx::query!("SELECT key, value FROM settings ORDER BY key")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.into_iter().map(|r| (r.key, r.value)).collect())
    }

    pub async fn log_ingest(&self, source: Source, e: &IngestLogEntry) -> Result<()> {
        let s = source.as_str();
        let t = crate::ts(e.received_at);
        let mut tx = self.write_tx().await?;
        sqlx::query!(
            "INSERT INTO ingest_log (source, received_at, bytes, metrics, workouts, status, detail)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            s,
            t,
            e.bytes,
            e.metrics,
            e.workouts,
            e.status,
            e.detail
        )
        .execute(&mut *tx)
        .await?;
        // Keep the log bounded.
        sqlx::query!(
            "DELETE FROM ingest_log WHERE id NOT IN (SELECT id FROM ingest_log ORDER BY id DESC LIMIT 200)"
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn last_ingest(&self, source: Source) -> Result<Option<IngestLogEntry>> {
        let s = source.as_str();
        let r = sqlx::query!(
            "SELECT received_at, bytes, metrics, workouts, status, detail FROM ingest_log
             WHERE source = ? ORDER BY id DESC LIMIT 1",
            s
        )
        .fetch_optional(&self.pool)
        .await?;
        r.map(|r| {
            Ok(IngestLogEntry {
                received_at: parse_ts("ingest_log.received_at", &r.received_at)?,
                bytes: r.bytes,
                metrics: r.metrics,
                workouts: r.workouts,
                status: r.status,
                detail: r.detail,
            })
        })
        .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cursors() {
        let s = Store::open_in_memory().await.unwrap();
        assert_eq!(
            s.get_cursor(Source::Strava, "activities").await.unwrap(),
            None
        );
        assert_eq!(s.last_sync(Source::Strava).await.unwrap(), None);
        s.set_cursor(Source::Strava, "activities", "100")
            .await
            .unwrap();
        s.set_cursor(Source::Strava, "activities", "200")
            .await
            .unwrap();
        assert_eq!(
            s.get_cursor(Source::Strava, "activities")
                .await
                .unwrap()
                .as_deref(),
            Some("200")
        );
        assert!(s.last_sync(Source::Strava).await.unwrap().is_some());
        s.clear_cursors(Source::Strava).await.unwrap();
        assert_eq!(
            s.get_cursor(Source::Strava, "activities").await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn settings_roundtrip() {
        let s = Store::open_in_memory().await.unwrap();
        s.set_setting("hr_max", "190").await.unwrap();
        s.set_setting("hr_max", "188").await.unwrap();
        s.set_setting("units", "km").await.unwrap();
        assert_eq!(
            s.get_setting("hr_max").await.unwrap().as_deref(),
            Some("188")
        );
        assert_eq!(s.get_setting("nope").await.unwrap(), None);
        assert_eq!(s.all_settings().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn ingest_log_latest() {
        let s = Store::open_in_memory().await.unwrap();
        assert!(s.last_ingest(Source::AppleHealth).await.unwrap().is_none());
        for i in 0..3 {
            let e = IngestLogEntry {
                received_at: Utc::now(),
                bytes: 100 + i,
                metrics: i,
                workouts: 0,
                status: "ok".into(),
                detail: None,
            };
            s.log_ingest(Source::AppleHealth, &e).await.unwrap();
        }
        assert_eq!(
            s.last_ingest(Source::AppleHealth)
                .await
                .unwrap()
                .unwrap()
                .bytes,
            102
        );
    }
}
