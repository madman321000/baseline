-- Individual daily-metric samples (Health Auto Export). A day's daily_metric value is recomputed from
-- all of its points, so samples of one day arriving in several requests add up instead of overwriting.
CREATE TABLE metric_point (
    source      TEXT NOT NULL,
    metric      TEXT NOT NULL,
    source_app  TEXT NOT NULL DEFAULT '',
    start_utc   TEXT NOT NULL,
    end_utc     TEXT NOT NULL DEFAULT '',
    date_local  TEXT NOT NULL,
    value       REAL NOT NULL,
    unit        TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (source, metric, source_app, start_utc, end_utc)
);
CREATE INDEX metric_point_day ON metric_point (source, metric, source_app, date_local);
