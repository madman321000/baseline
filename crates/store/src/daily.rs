//! Daily metrics and nightly recovery.

use std::collections::BTreeSet;

use baseline_core::aggregate::{aggregate, day_agg};
use baseline_core::model::{DailyMetric, MetricPoint, Recovery, Source};
use chrono::NaiveDate;

use crate::raw::source_from;
use crate::{day, now, parse_day, parse_ts, ts, Result, Store};

#[derive(Debug, Clone, PartialEq)]
pub struct RecoveryRow {
    pub date_local: NaiveDate,
    pub source: Source,
    pub recovery: Recovery,
}

impl Store {
    /// Upsert individual samples and recompute `daily_metric` for every (source, metric, app, day) they
    /// touch, from all stored samples of that day (rules in `core::aggregate`). One transaction.
    /// Non-finite values are skipped. Returns the number of days recomputed.
    pub async fn upsert_metric_points(&self, ps: &[MetricPoint]) -> Result<usize> {
        let mut tx = self.write_tx().await?;
        let u = now();
        let mut touched: BTreeSet<(&str, &str, &str, NaiveDate, &str)> = BTreeSet::new();
        for p in ps.iter().filter(|p| p.value.is_finite()) {
            let (src, start, d) = (p.source.as_str(), ts(p.start_utc), day(p.date_local));
            let end = p.end_utc.map(ts).unwrap_or_default();
            sqlx::query!(
                "INSERT INTO metric_point (source, metric, source_app, start_utc, end_utc, date_local, value, unit, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (source, metric, source_app, start_utc, end_utc) DO UPDATE SET
                   date_local = excluded.date_local, value = excluded.value, unit = excluded.unit,
                   updated_at = excluded.updated_at",
                src,
                p.metric,
                p.source_app,
                start,
                end,
                d,
                p.value,
                p.unit,
                u
            )
            .execute(&mut *tx)
            .await?;
            touched.insert((src, &p.metric, &p.source_app, p.date_local, &p.unit));
        }
        let mut days = 0;
        for (src, metric, app, date, unit) in touched {
            let d = day(date);
            let rows = sqlx::query!(
                "SELECT start_utc, value FROM metric_point
                 WHERE source = ? AND metric = ? AND source_app = ? AND date_local = ?",
                src,
                metric,
                app,
                d
            )
            .fetch_all(&mut *tx)
            .await?;
            let mut samples = Vec::with_capacity(rows.len());
            for r in rows {
                samples.push((parse_ts("metric_point.start_utc", &r.start_utc)?, r.value));
            }
            let Some(value) = aggregate(day_agg(metric), &samples) else {
                continue;
            };
            sqlx::query!(
                "INSERT INTO daily_metric (date_local, source, metric, value, unit, source_app, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (date_local, source, metric, source_app) DO UPDATE SET
                   value = excluded.value, unit = excluded.unit, updated_at = excluded.updated_at",
                d,
                src,
                metric,
                value,
                unit,
                app,
                u
            )
            .execute(&mut *tx)
            .await?;
            days += 1;
        }
        tx.commit().await?;
        Ok(days)
    }

    /// Upsert on `(date_local, source, metric, source_app)`. Re-sending the same day replaces the value
    /// (HAE re-exports today's running totals several times a day).
    pub async fn upsert_daily_metric(&self, m: &DailyMetric) -> Result<()> {
        let (d, s, u) = (day(m.date_local), m.source.as_str(), now());
        sqlx::query!(
            "INSERT INTO daily_metric (date_local, source, metric, value, unit, source_app, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (date_local, source, metric, source_app) DO UPDATE SET
               value = excluded.value, unit = excluded.unit, updated_at = excluded.updated_at",
            d,
            s,
            m.metric,
            m.value,
            m.unit,
            m.source_app,
            u
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn upsert_daily_metrics(&self, ms: &[DailyMetric]) -> Result<()> {
        // One transaction per batch keeps a big HAE backfill fast.
        let mut tx = self.write_tx().await?;
        let u = now();
        for m in ms {
            let (d, s) = (day(m.date_local), m.source.as_str());
            sqlx::query!(
                "INSERT INTO daily_metric (date_local, source, metric, value, unit, source_app, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (date_local, source, metric, source_app) DO UPDATE SET
                   value = excluded.value, unit = excluded.unit, updated_at = excluded.updated_at",
                d,
                s,
                m.metric,
                m.value,
                m.unit,
                m.source_app,
                u
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// All rows of `metric` in `[from, to]` (inclusive), every source and app.
    pub async fn daily_metrics(
        &self,
        metric: &str,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<DailyMetric>> {
        let (f, t) = (day(from), day(to));
        let rows = sqlx::query!(
            "SELECT date_local, source, metric, value, unit, source_app FROM daily_metric
             WHERE metric = ? AND date_local BETWEEN ? AND ? ORDER BY date_local, source, source_app",
            metric,
            f,
            t
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|r| {
                Ok(DailyMetric {
                    date_local: parse_day("daily_metric.date_local", &r.date_local)?,
                    source: source_from("daily_metric.source", &r.source)?,
                    metric: r.metric,
                    value: r.value,
                    unit: r.unit,
                    source_app: r.source_app,
                })
            })
            .collect()
    }

    /// Distinct writing apps seen for Apple Health metrics (Settings → source precedence).
    pub async fn apple_health_source_apps(&self) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar!(
            "SELECT DISTINCT source_app FROM daily_metric WHERE source = 'apple_health' AND source_app <> ''
             ORDER BY source_app"
        )
        .fetch_all(&self.pool)
        .await?)
    }

    /// Upsert on `(date_local, source)`. `None` fields overwrite: a recovery is always sent whole.
    pub async fn upsert_recovery(
        &self,
        date_local: NaiveDate,
        source: Source,
        r: &Recovery,
    ) -> Result<()> {
        let (d, s, u) = (day(date_local), source.as_str(), now());
        sqlx::query!(
            "INSERT INTO recovery (date_local, source, score, hrv_ms, rhr, spo2, skin_temp_c, sleep_s, sleep_perf, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (date_local, source) DO UPDATE SET
               score = excluded.score, hrv_ms = excluded.hrv_ms, rhr = excluded.rhr, spo2 = excluded.spo2,
               skin_temp_c = excluded.skin_temp_c, sleep_s = excluded.sleep_s, sleep_perf = excluded.sleep_perf,
               updated_at = excluded.updated_at",
            d,
            s,
            r.score,
            r.hrv_ms,
            r.rhr,
            r.spo2,
            r.skin_temp_c,
            r.sleep_s,
            r.sleep_perf,
            u
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Merge sleep fields into an existing recovery row (WHOOP sleep and recovery arrive from different endpoints).
    pub async fn set_recovery_sleep(
        &self,
        date_local: NaiveDate,
        source: Source,
        sleep_s: Option<f64>,
        sleep_perf: Option<f64>,
    ) -> Result<()> {
        let (d, s, u) = (day(date_local), source.as_str(), now());
        sqlx::query!(
            "INSERT INTO recovery (date_local, source, sleep_s, sleep_perf, updated_at) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (date_local, source) DO UPDATE SET
               sleep_s = excluded.sleep_s, sleep_perf = excluded.sleep_perf, updated_at = excluded.updated_at",
            d,
            s,
            sleep_s,
            sleep_perf,
            u
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Merge recovery-score fields, keeping sleep fields.
    pub async fn set_recovery_scores(
        &self,
        date_local: NaiveDate,
        source: Source,
        r: &Recovery,
    ) -> Result<()> {
        let (d, s, u) = (day(date_local), source.as_str(), now());
        sqlx::query!(
            "INSERT INTO recovery (date_local, source, score, hrv_ms, rhr, spo2, skin_temp_c, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (date_local, source) DO UPDATE SET
               score = excluded.score, hrv_ms = excluded.hrv_ms, rhr = excluded.rhr, spo2 = excluded.spo2,
               skin_temp_c = excluded.skin_temp_c, updated_at = excluded.updated_at",
            d,
            s,
            r.score,
            r.hrv_ms,
            r.rhr,
            r.spo2,
            r.skin_temp_c,
            u
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn recoveries(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<RecoveryRow>> {
        let (f, t) = (day(from), day(to));
        let rows = sqlx::query!(
            "SELECT date_local, source, score, hrv_ms, rhr, spo2, skin_temp_c, sleep_s, sleep_perf FROM recovery
             WHERE date_local BETWEEN ? AND ? ORDER BY date_local, source",
            f,
            t
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|r| {
                Ok(RecoveryRow {
                    date_local: parse_day("recovery.date_local", &r.date_local)?,
                    source: source_from("recovery.source", &r.source)?,
                    recovery: Recovery {
                        score: r.score,
                        hrv_ms: r.hrv_ms,
                        rhr: r.rhr,
                        spo2: r.spo2,
                        skin_temp_c: r.skin_temp_c,
                        sleep_s: r.sleep_s,
                        sleep_perf: r.sleep_perf,
                    },
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use baseline_core::model::metric;

    fn d(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }
    fn m(day: u32, v: f64, app: &str) -> DailyMetric {
        DailyMetric {
            date_local: d(day),
            source: Source::AppleHealth,
            metric: metric::DIETARY_ENERGY_KCAL.into(),
            value: v,
            unit: "kcal".into(),
            source_app: app.into(),
        }
    }

    #[tokio::test]
    async fn daily_metric_upsert_replaces_per_app() {
        let s = Store::open_in_memory().await.unwrap();
        s.upsert_daily_metric(&m(1, 1000.0, "MacroFactor"))
            .await
            .unwrap();
        s.upsert_daily_metric(&m(1, 2100.0, "MacroFactor"))
            .await
            .unwrap(); // later re-export of the same day
        s.upsert_daily_metrics(&[m(1, 300.0, "Other App"), m(2, 1900.0, "MacroFactor")])
            .await
            .unwrap();
        let rows = s
            .daily_metrics(metric::DIETARY_ENERGY_KCAL, d(1), d(2))
            .await
            .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].value, 2100.0);
        assert_eq!(rows[0].source_app, "MacroFactor");
        assert_eq!(rows[1].source_app, "Other App");
        assert_eq!(
            s.apple_health_source_apps().await.unwrap(),
            vec!["MacroFactor", "Other App"]
        );
        assert!(s
            .daily_metrics(metric::PROTEIN_G, d(1), d(2))
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn recovery_partial_merges() {
        let s = Store::open_in_memory().await.unwrap();
        s.set_recovery_sleep(d(1), Source::Whoop, Some(27000.0), Some(91.0))
            .await
            .unwrap();
        let r = Recovery {
            score: Some(66.0),
            hrv_ms: Some(55.0),
            rhr: Some(48.0),
            ..Default::default()
        };
        s.set_recovery_scores(d(1), Source::Whoop, &r)
            .await
            .unwrap();
        let rows = s.recoveries(d(1), d(1)).await.unwrap();
        assert_eq!(rows.len(), 1);
        let got = &rows[0].recovery;
        assert_eq!(
            (got.score, got.hrv_ms, got.sleep_s, got.sleep_perf),
            (Some(66.0), Some(55.0), Some(27000.0), Some(91.0))
        );
        // Whole upsert overwrites everything
        s.upsert_recovery(
            d(1),
            Source::Whoop,
            &Recovery {
                score: Some(10.0),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            s.recoveries(d(1), d(1)).await.unwrap()[0].recovery.sleep_s,
            None
        );
    }
}
