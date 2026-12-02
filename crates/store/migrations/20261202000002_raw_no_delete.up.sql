-- Raw rows are the source of truth and are never deleted (CLAUDE.md). Enforce it in the database.
CREATE TRIGGER raw_activity_no_delete BEFORE DELETE ON raw_activity
BEGIN
    SELECT RAISE(ABORT, 'raw rows are never deleted');
END;
