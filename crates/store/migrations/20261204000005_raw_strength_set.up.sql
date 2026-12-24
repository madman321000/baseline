CREATE TABLE raw_strength_set (
    id             INTEGER PRIMARY KEY,
    row_hash       TEXT    NOT NULL UNIQUE,
    workout_start  TEXT    NOT NULL,
    workout_end    TEXT    NOT NULL,
    exercise       TEXT    NOT NULL,
    load_kg        REAL,
    reps           INTEGER,
    duration_s     INTEGER,
    set_type       TEXT    NOT NULL,
    category       TEXT,
    routine_name   TEXT,
    bodyweight_kg  REAL,
    notes          TEXT    NOT NULL,
    source_file    TEXT    NOT NULL,
    imported_at    TEXT    NOT NULL
);
CREATE INDEX raw_strength_set_workout ON raw_strength_set (workout_start);
-- Raw rows are never deleted.
CREATE TRIGGER raw_strength_set_no_delete BEFORE DELETE ON raw_strength_set
BEGIN
    SELECT RAISE(ABORT, 'raw rows are never deleted');
END;
