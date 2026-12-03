//! Raw per-source records: activities, zone times, streams.

use baseline_core::model::{HrDetail, RawActivity, Source, SportFamily, ZoneTime};
use chrono::{DateTime, Utc};

use crate::{now, parse_ts, ts, Result, Store, StoreError};

/// A stored raw activity with its row id.
#[derive(Debug, Clone, PartialEq)]
pub struct RawActivityRow {
    pub id: i64,
    pub raw: RawActivity,
}

fn hr_detail_from(i: i64) -> Result<HrDetail> {
    Ok(match i {
        0 => HrDetail::None,
        1 => HrDetail::Summary,
        2 => HrDetail::Samples,
        3 => HrDetail::Zones,
        4 => HrDetail::Stream,
        _ => {
            return Err(StoreError::BadValue {
                column: "raw_activity.hr_detail",
                value: i.to_string(),
            })
        }
    })
}

pub(crate) fn source_from(column: &'static str, s: &str) -> Result<Source> {
    Source::parse(s).ok_or_else(|| StoreError::BadValue {
        column,
        value: s.into(),
    })
}

pub(crate) fn sport_from(column: &'static str, s: &str) -> Result<SportFamily> {
    SportFamily::parse(s).ok_or_else(|| StoreError::BadValue {
        column,
        value: s.into(),
    })
}

impl Store {
    /// Insert or update a raw activity on `(source, source_id)`. Returns the row id (stable across updates).
    /// Zone times are replaced when `raw.zone_time` is `Some`, and kept otherwise.
    pub async fn upsert_raw_activity(&self, raw: &RawActivity, payload_json: &str) -> Result<i64> {
        self.upsert_raw_activity_with_stream::<()>(raw, payload_json, None)
            .await
    }

    /// [`Store::upsert_raw_activity`] plus a gzip-JSON stream for it, in one transaction.
    pub async fn upsert_raw_activity_with_stream<T: serde::Serialize>(
        &self,
        raw: &RawActivity,
        payload_json: &str,
        stream: Option<(&str, &T)>,
    ) -> Result<i64> {
        let blob = stream
            .map(|(k, v)| gzip_json(v).map(|b| (k, b)))
            .transpose()?;
        let mut tx = self.write_tx().await?;
        let source = raw.source.as_str();
        let start = ts(raw.start_utc);
        let end = ts(raw.end_utc);
        let sport = raw.sport_family.as_str();
        let hr_detail = raw.hr_detail as i64;
        let ingested = now();
        let id = sqlx::query_scalar!(
            r#"INSERT INTO raw_activity
                 (source, source_id, start_utc, end_utc, sport_raw, sport_family, distance_m, moving_s, elapsed_s,
                  avg_hr, max_hr, kj, strain, hr_detail, source_app, payload_json, ingested_at)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
               ON CONFLICT (source, source_id) DO UPDATE SET
                 start_utc = excluded.start_utc, end_utc = excluded.end_utc, sport_raw = excluded.sport_raw,
                 sport_family = excluded.sport_family, distance_m = excluded.distance_m, moving_s = excluded.moving_s,
                 elapsed_s = excluded.elapsed_s, avg_hr = excluded.avg_hr, max_hr = excluded.max_hr, kj = excluded.kj,
                 strain = excluded.strain,
                 hr_detail = MAX(raw_activity.hr_detail, excluded.hr_detail),
                 source_app = excluded.source_app, payload_json = excluded.payload_json,
                 ingested_at = excluded.ingested_at
               RETURNING id as "id!""#,
            source,
            raw.source_id,
            start,
            end,
            raw.sport_raw,
            sport,
            raw.distance_m,
            raw.moving_s,
            raw.elapsed_s,
            raw.avg_hr,
            raw.max_hr,
            raw.kj,
            raw.strain,
            hr_detail,
            raw.source_app,
            payload_json,
            ingested,
        )
        .fetch_one(&mut *tx)
        .await?;
        if let Some(zt) = &raw.zone_time {
            write_zone_time(&mut tx, id, zt).await?;
        }
        if let Some((kind, blob)) = blob {
            sqlx::query!(
                "INSERT INTO raw_stream (raw_activity_id, kind, data_blob) VALUES (?, ?, ?)
                 ON CONFLICT (raw_activity_id, kind) DO UPDATE SET data_blob = excluded.data_blob",
                id,
                kind,
                blob
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(id)
    }

    /// Replace zone times for a raw activity (e.g. after computing them from streams) and raise its HR detail.
    pub async fn set_raw_zone_time(
        &self,
        raw_id: i64,
        zt: &ZoneTime,
        detail: HrDetail,
    ) -> Result<()> {
        let mut tx = self.write_tx().await?;
        write_zone_time(&mut tx, raw_id, zt).await?;
        let d = detail as i64;
        sqlx::query!(
            "UPDATE raw_activity SET hr_detail = MAX(hr_detail, ?) WHERE id = ?",
            d,
            raw_id
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Raw activities whose interval intersects `[from, to)`, ordered by start.
    pub async fn raw_activities_between(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<RawActivityRow>> {
        let (f, t) = (ts(from), ts(to));
        let rows = sqlx::query!(
            r#"SELECT id as "id!", source, source_id, start_utc, end_utc, sport_raw, sport_family, distance_m, moving_s,
                      elapsed_s, avg_hr, max_hr, kj, strain, hr_detail, source_app
               FROM raw_activity WHERE end_utc > ? AND start_utc < ? ORDER BY start_utc, id"#,
            f,
            t
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let zone_time = self.raw_zone_time(r.id).await?;
            out.push(RawActivityRow {
                id: r.id,
                raw: RawActivity {
                    source: source_from("raw_activity.source", &r.source)?,
                    source_id: r.source_id,
                    start_utc: parse_ts("raw_activity.start_utc", &r.start_utc)?,
                    end_utc: parse_ts("raw_activity.end_utc", &r.end_utc)?,
                    sport_raw: r.sport_raw,
                    sport_family: sport_from("raw_activity.sport_family", &r.sport_family)?,
                    distance_m: r.distance_m,
                    moving_s: r.moving_s,
                    elapsed_s: r.elapsed_s,
                    avg_hr: r.avg_hr,
                    max_hr: r.max_hr,
                    kj: r.kj,
                    strain: r.strain,
                    zone_time,
                    hr_detail: hr_detail_from(r.hr_detail)?,
                    source_app: r.source_app,
                },
            });
        }
        Ok(out)
    }

    /// One raw activity by row id (any interval, even a malformed one).
    pub async fn raw_activity(&self, id: i64) -> Result<Option<RawActivityRow>> {
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id!", source, source_id, start_utc, end_utc, sport_raw, sport_family, distance_m, moving_s,
                      elapsed_s, avg_hr, max_hr, kj, strain, hr_detail, source_app
               FROM raw_activity WHERE id = ?"#,
            id
        )
        .fetch_optional(&self.pool)
        .await?
        else {
            return Ok(None);
        };
        let zone_time = self.raw_zone_time(r.id).await?;
        Ok(Some(RawActivityRow {
            id: r.id,
            raw: RawActivity {
                source: source_from("raw_activity.source", &r.source)?,
                source_id: r.source_id,
                start_utc: parse_ts("raw_activity.start_utc", &r.start_utc)?,
                end_utc: parse_ts("raw_activity.end_utc", &r.end_utc)?,
                sport_raw: r.sport_raw,
                sport_family: sport_from("raw_activity.sport_family", &r.sport_family)?,
                distance_m: r.distance_m,
                moving_s: r.moving_s,
                elapsed_s: r.elapsed_s,
                avg_hr: r.avg_hr,
                max_hr: r.max_hr,
                kj: r.kj,
                strain: r.strain,
                zone_time,
                hr_detail: hr_detail_from(r.hr_detail)?,
                source_app: r.source_app,
            },
        }))
    }

    pub async fn raw_activity_id(&self, source: Source, source_id: &str) -> Result<Option<i64>> {
        let s = source.as_str();
        Ok(sqlx::query_scalar!(
            r#"SELECT id as "id!" FROM raw_activity WHERE source = ? AND source_id = ?"#,
            s,
            source_id
        )
        .fetch_optional(&self.pool)
        .await?)
    }

    pub async fn raw_zone_time(&self, raw_id: i64) -> Result<Option<ZoneTime>> {
        let rows = sqlx::query!(
            "SELECT zone, seconds, meters FROM raw_hr_zone_time WHERE raw_activity_id = ? ORDER BY zone",
            raw_id
        )
        .fetch_all(&self.pool)
        .await?;
        if rows.is_empty() {
            return Ok(None);
        }
        let mut zt = ZoneTime::default();
        for r in rows {
            if let Some(i) = usize::try_from(r.zone - 1).ok().filter(|i| *i < 5) {
                zt.seconds[i] = r.seconds;
                zt.meters[i] = r.meters;
            }
        }
        Ok(Some(zt))
    }

    /// Store a compressed stream blob (upsert on `(raw_activity_id, kind)`).
    pub async fn put_stream(&self, raw_id: i64, kind: &str, blob: &[u8]) -> Result<()> {
        sqlx::query!(
            "INSERT INTO raw_stream (raw_activity_id, kind, data_blob) VALUES (?, ?, ?)
             ON CONFLICT (raw_activity_id, kind) DO UPDATE SET data_blob = excluded.data_blob",
            raw_id,
            kind,
            blob
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Store a value as gzip-compressed JSON.
    pub async fn put_stream_json<T: serde::Serialize>(
        &self,
        raw_id: i64,
        kind: &str,
        value: &T,
    ) -> Result<()> {
        let blob = gzip_json(value)?;
        self.put_stream(raw_id, kind, &blob).await
    }

    /// Read a value stored with [`Store::put_stream_json`].
    pub async fn get_stream_json<T: serde::de::DeserializeOwned>(
        &self,
        raw_id: i64,
        kind: &str,
    ) -> Result<Option<T>> {
        use std::io::Read;
        let Some(blob) = self.get_stream(raw_id, kind).await? else {
            return Ok(None);
        };
        let mut json = Vec::new();
        flate2::read::GzDecoder::new(&blob[..])
            .read_to_end(&mut json)
            .map_err(StoreError::Io)?;
        Ok(Some(serde_json::from_slice(&json)?))
    }

    pub async fn get_stream(&self, raw_id: i64, kind: &str) -> Result<Option<Vec<u8>>> {
        Ok(sqlx::query_scalar!(
            "SELECT data_blob FROM raw_stream WHERE raw_activity_id = ? AND kind = ?",
            raw_id,
            kind
        )
        .fetch_optional(&self.pool)
        .await?)
    }

    /// Raw activity ids of `source` that have no stream of `kind` yet, newest first (for stream backfill).
    pub async fn raw_ids_missing_stream(
        &self,
        source: Source,
        kind: &str,
        limit: i64,
    ) -> Result<Vec<(i64, String)>> {
        let s = source.as_str();
        let rows = sqlx::query!(
            r#"SELECT r.id as "id!", r.source_id FROM raw_activity r
               WHERE r.source = ? AND NOT EXISTS
                 (SELECT 1 FROM raw_stream s WHERE s.raw_activity_id = r.id AND s.kind = ?)
               ORDER BY r.start_utc DESC LIMIT ?"#,
            s,
            kind,
            limit
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(|r| (r.id, r.source_id)).collect())
    }

    /// Raw activity ids of `source` that have a stream of `kind` (for recomputing zone time locally).
    pub async fn raw_ids_with_stream(&self, source: Source, kind: &str) -> Result<Vec<i64>> {
        let s = source.as_str();
        Ok(sqlx::query_scalar!(
            r#"SELECT r.id as "id!" FROM raw_activity r JOIN raw_stream s ON s.raw_activity_id = r.id
               WHERE r.source = ? AND s.kind = ? ORDER BY r.id"#,
            s,
            kind
        )
        .fetch_all(&self.pool)
        .await?)
    }
}

fn gzip_json<T: serde::Serialize>(value: &T) -> Result<Vec<u8>> {
    use std::io::Write;
    let json = serde_json::to_vec(value)?;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(&json).map_err(StoreError::Io)?;
    enc.finish().map_err(StoreError::Io)
}

async fn write_zone_time(
    tx: &mut sqlx::SqliteConnection,
    raw_id: i64,
    zt: &ZoneTime,
) -> Result<()> {
    sqlx::query!(
        "DELETE FROM raw_hr_zone_time WHERE raw_activity_id = ?",
        raw_id
    )
    .execute(&mut *tx)
    .await?;
    for (i, (s, m)) in zt.seconds.iter().zip(zt.meters.iter()).enumerate() {
        let zone = i as i64 + 1;
        sqlx::query!(
            "INSERT INTO raw_hr_zone_time (raw_activity_id, zone, seconds, meters) VALUES (?, ?, ?, ?)",
            raw_id,
            zone,
            s,
            m
        )
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{raw, t};

    #[tokio::test]
    async fn upsert_is_idempotent_and_updates() {
        let s = Store::open_in_memory().await.unwrap();
        let mut a = raw(
            Source::Strava,
            "1",
            "2026-12-01T07:00:00Z",
            "2026-12-01T07:30:00Z",
        );
        let id1 = s.upsert_raw_activity(&a, "{}").await.unwrap();
        let id2 = s.upsert_raw_activity(&a, "{}").await.unwrap();
        assert_eq!(id1, id2);
        a.distance_m = Some(5100.0);
        let id3 = s.upsert_raw_activity(&a, "{\"v\":2}").await.unwrap();
        assert_eq!(id1, id3);
        let rows = s
            .raw_activities_between(t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].raw, a);
        assert_eq!(
            s.raw_activity_id(Source::Strava, "1").await.unwrap(),
            Some(id1)
        );
        assert_eq!(s.raw_activity_id(Source::Whoop, "1").await.unwrap(), None);
    }

    #[tokio::test]
    async fn window_query_uses_intersection() {
        let s = Store::open_in_memory().await.unwrap();
        s.upsert_raw_activity(
            &raw(
                Source::Strava,
                "a",
                "2026-12-01T23:30:00Z",
                "2026-12-02T00:30:00Z",
            ),
            "{}",
        )
        .await
        .unwrap();
        s.upsert_raw_activity(
            &raw(
                Source::Strava,
                "b",
                "2026-12-03T10:00:00Z",
                "2026-12-03T11:00:00Z",
            ),
            "{}",
        )
        .await
        .unwrap();
        let rows = s
            .raw_activities_between(t("2026-12-02T00:00:00Z"), t("2026-12-03T00:00:00Z"))
            .await
            .unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| r.raw.source_id.as_str())
                .collect::<Vec<_>>(),
            ["a"]
        );
    }

    #[tokio::test]
    async fn zone_time_and_hr_detail_never_downgrade() {
        let s = Store::open_in_memory().await.unwrap();
        let mut a = raw(
            Source::Whoop,
            "w",
            "2026-12-01T07:00:00Z",
            "2026-12-01T08:00:00Z",
        );
        a.zone_time = Some(ZoneTime {
            seconds: [60.0, 120.0, 0.0, 0.0, 30.0],
            meters: [0.0; 5],
        });
        a.hr_detail = HrDetail::Zones;
        let id = s.upsert_raw_activity(&a, "{}").await.unwrap();
        assert_eq!(s.raw_zone_time(id).await.unwrap(), a.zone_time);
        // Re-ingest without zones and with less HR detail: zones kept, detail not lowered.
        let mut b = a.clone();
        b.zone_time = None;
        b.hr_detail = HrDetail::Summary;
        s.upsert_raw_activity(&b, "{}").await.unwrap();
        let row = &s
            .raw_activities_between(t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"))
            .await
            .unwrap()[0];
        assert_eq!(row.raw.hr_detail, HrDetail::Zones);
        assert_eq!(row.raw.zone_time, a.zone_time);
        let zt = ZoneTime {
            seconds: [1.0; 5],
            meters: [2.0; 5],
        };
        s.set_raw_zone_time(id, &zt, HrDetail::Stream)
            .await
            .unwrap();
        assert_eq!(s.raw_zone_time(id).await.unwrap(), Some(zt));
    }

    #[tokio::test]
    async fn streams_upsert_and_missing_list() {
        let s = Store::open_in_memory().await.unwrap();
        let id = s
            .upsert_raw_activity(
                &raw(
                    Source::Strava,
                    "9",
                    "2026-12-01T07:00:00Z",
                    "2026-12-01T08:00:00Z",
                ),
                "{}",
            )
            .await
            .unwrap();
        assert_eq!(
            s.raw_ids_missing_stream(Source::Strava, "streams", 10)
                .await
                .unwrap(),
            vec![(id, "9".into())]
        );
        s.put_stream(id, "streams", b"abc").await.unwrap();
        s.put_stream(id, "streams", b"xyz").await.unwrap();
        assert_eq!(
            s.get_stream(id, "streams").await.unwrap().as_deref(),
            Some(&b"xyz"[..])
        );
        assert!(s
            .raw_ids_missing_stream(Source::Strava, "streams", 10)
            .await
            .unwrap()
            .is_empty());
    }
}
