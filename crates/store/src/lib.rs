//! SQLite persistence for Baseline.
//!
//! Queries are compile-time checked (`sqlx::query!`) against the offline cache in `.sqlx/`
//! (`just sqlx-prepare`). Timestamps are stored as RFC 3339 UTC text (`2026-12-02T07:00:00Z`), which
//! sorts lexicographically; local days as `YYYY-MM-DD`.

mod canonical;
mod daily;
mod kv;
mod merge;
mod raw;
mod strength;

use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;

pub use canonical::{ActivityRow, NewActivity};
pub use daily::RecoveryRow;
pub use kv::IngestLogEntry;
pub use merge::{new_activity, MergeReport, MergeSettings, PAD};
pub use raw::RawActivityRow;
pub use strength::{ImportCounts, NewStrengthSet};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io error: {0}")]
    Io(std::io::Error),
    /// An automatic merge tried to take a raw row out of a user-locked activity.
    #[error("raw activity {0} belongs to a user-locked activity")]
    Locked(i64),
    #[error("invalid input: {0}")]
    Invalid(&'static str),
    #[error("bad stored value in {column}: {value}")]
    BadValue { column: &'static str, value: String },
}

pub type Result<T> = std::result::Result<T, StoreError>;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Handle to the database. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Store {
    pool: SqlitePool,
}

impl Store {
    /// Open (creating if needed) the database file and run pending migrations.
    pub async fn open(path: &Path) -> Result<Store> {
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5));
        // Small pool: a desktop app with a handful of concurrent tasks. Keeps memory low.
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(opts)
            .await?;
        MIGRATOR.run(&pool).await?;
        Ok(Store { pool })
    }

    /// In-memory database (tests). One connection so every query sees the same DB.
    pub async fn open_in_memory() -> Result<Store> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")?.foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            // The DB lives only as long as its connection: never reap it.
            .min_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(opts)
            .await?;
        MIGRATOR.run(&pool).await?;
        Ok(Store { pool })
    }

    /// Start a write transaction with `BEGIN IMMEDIATE`: it takes the write lock up front, so
    /// `busy_timeout` applies. A deferred transaction that reads first and then writes fails at once
    /// with SQLITE_BUSY when another connection committed in between.
    pub(crate) async fn write_tx(&self) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>> {
        Ok(self.pool.begin_with("BEGIN IMMEDIATE").await?)
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}

/// RFC 3339 UTC text as stored in the DB (also used for cursor values).
pub fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub(crate) fn parse_ts(column: &'static str, s: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|_| StoreError::BadValue {
            column,
            value: s.to_string(),
        })
}

pub(crate) fn day(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

pub(crate) fn parse_day(column: &'static str, s: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| StoreError::BadValue {
        column,
        value: s.to_string(),
    })
}

pub(crate) fn now() -> String {
    ts(Utc::now())
}

#[cfg(test)]
pub(crate) mod test_util {
    use baseline_core::model::{HrDetail, RawActivity, Source, SportFamily};
    use chrono::{DateTime, Utc};

    pub fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    pub fn raw(source: Source, id: &str, start: &str, end: &str) -> RawActivity {
        RawActivity {
            source,
            source_id: id.into(),
            start_utc: t(start),
            end_utc: t(end),
            sport_raw: "Run".into(),
            sport_family: SportFamily::Run,
            distance_m: Some(5000.0),
            moving_s: Some(1500.0),
            elapsed_s: Some(1560.0),
            avg_hr: Some(150.0),
            max_hr: Some(170.0),
            kj: None,
            strain: None,
            zone_time: None,
            hr_detail: HrDetail::Summary,
            source_app: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn opens_file_db_and_migrates_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("b.db");
        let s = Store::open(&p).await.unwrap();
        s.close().await;
        // Re-open: migrations already applied, must not fail.
        let s = Store::open(&p).await.unwrap();
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
            .fetch_one(s.pool())
            .await
            .unwrap();
        assert!(n >= 1);
    }

    #[test]
    fn ts_roundtrip() {
        let t = test_util::t("2026-12-02T07:00:00Z");
        assert_eq!(ts(t), "2026-12-02T07:00:00Z");
        assert_eq!(parse_ts("x", "2026-12-02T07:00:00Z").unwrap(), t);
        assert!(parse_ts("x", "nope").is_err());
    }
}
