-- Whether a sample is a whole-day summary (HAE "Summarize Data" on) or an individual reading. For one
-- (source, metric, app, day) only one kind is kept: the kind most recently received replaces the other,
-- so switching HAE settings, or running two automations, never adds summaries and readings together.
ALTER TABLE metric_point ADD COLUMN summary INTEGER NOT NULL DEFAULT 0;
