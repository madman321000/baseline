-- Baseline initial schema. All timestamps are UTC RFC 3339 text; date_local is 'YYYY-MM-DD' (user-local day).

-- One row per activity per source, exactly as reported. Never deleted.
CREATE TABLE raw_activity (
    id            INTEGER PRIMARY KEY,
    source        TEXT    NOT NULL CHECK (source IN ('strava', 'whoop', 'apple_health')),
    source_id     TEXT    NOT NULL,
    start_utc     TEXT    NOT NULL,
    end_utc       TEXT    NOT NULL,
    sport_raw     TEXT    NOT NULL,
    sport_family  TEXT    NOT NULL,
    distance_m    REAL,
    moving_s      REAL,
    elapsed_s     REAL,
    avg_hr        REAL,
    max_hr        REAL,
    kj            REAL,
    strain        REAL,
    hr_detail     INTEGER NOT NULL DEFAULT 0,
    source_app    TEXT,
    payload_json  TEXT    NOT NULL,
    ingested_at   TEXT    NOT NULL,
    UNIQUE (source, source_id)
);
CREATE INDEX raw_activity_start ON raw_activity (start_utc);

-- Time (and distance) per HR zone, Z1..Z5.
CREATE TABLE raw_hr_zone_time (
    raw_activity_id INTEGER NOT NULL REFERENCES raw_activity (id) ON DELETE CASCADE,
    zone            INTEGER NOT NULL CHECK (zone BETWEEN 1 AND 5),
    seconds         REAL    NOT NULL,
    meters          REAL    NOT NULL DEFAULT 0,
    PRIMARY KEY (raw_activity_id, zone)
);

-- Compressed (gzip JSON) streams. Strava only, optional.
CREATE TABLE raw_stream (
    raw_activity_id INTEGER NOT NULL REFERENCES raw_activity (id) ON DELETE CASCADE,
    kind            TEXT    NOT NULL,
    data_blob       BLOB    NOT NULL,
    PRIMARY KEY (raw_activity_id, kind)
);

-- One value per day per source per metric per writing app. Never summed across sources.
CREATE TABLE daily_metric (
    date_local  TEXT NOT NULL,
    source      TEXT NOT NULL,
    metric      TEXT NOT NULL,
    value       REAL NOT NULL,
    unit        TEXT NOT NULL,
    source_app  TEXT NOT NULL DEFAULT '',
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (date_local, source, metric, source_app)
);
CREATE INDEX daily_metric_metric_date ON daily_metric (metric, date_local);

CREATE TABLE recovery (
    date_local   TEXT NOT NULL,
    source       TEXT NOT NULL,
    score        REAL,
    hrv_ms       REAL,
    rhr          REAL,
    spo2         REAL,
    skin_temp_c  REAL,
    sleep_s      REAL,
    sleep_perf   REAL,
    updated_at   TEXT NOT NULL,
    PRIMARY KEY (date_local, source)
);

-- Canonical activities: one per real-world session.
CREATE TABLE activity (
    id               INTEGER PRIMARY KEY,
    start_utc        TEXT    NOT NULL,
    end_utc          TEXT    NOT NULL,
    date_local       TEXT    NOT NULL,
    sport_family     TEXT    NOT NULL,
    distance_m       REAL,
    moving_s         REAL,
    avg_hr           REAL,
    max_hr           REAL,
    kj               REAL,
    trimp            REAL,
    load_method      TEXT,
    strain           REAL,
    zone_json        TEXT,
    primary_source   TEXT    NOT NULL,
    merged_from_json TEXT    NOT NULL,
    user_locked      INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX activity_start ON activity (start_utc);
CREATE INDEX activity_date ON activity (date_local);

CREATE TABLE activity_link (
    activity_id     INTEGER NOT NULL REFERENCES activity (id) ON DELETE CASCADE,
    raw_activity_id INTEGER NOT NULL UNIQUE REFERENCES raw_activity (id),
    PRIMARY KEY (activity_id, raw_activity_id)
);

CREATE TABLE sync_cursor (
    source      TEXT NOT NULL,
    resource    TEXT NOT NULL,
    cursor      TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (source, resource)
);

CREATE TABLE settings (
    key   TEXT NOT NULL PRIMARY KEY,
    value TEXT NOT NULL
);

-- Log of HAE requests for the Connections screen ("last payload received").
CREATE TABLE ingest_log (
    id           INTEGER PRIMARY KEY,
    source       TEXT    NOT NULL,
    received_at  TEXT    NOT NULL,
    bytes        INTEGER NOT NULL,
    metrics      INTEGER NOT NULL,
    workouts     INTEGER NOT NULL,
    status       TEXT    NOT NULL,
    detail       TEXT
);
