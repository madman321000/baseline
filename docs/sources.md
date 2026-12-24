# Data sources — verified API facts

Each fact here was read from the provider's live documentation on **2026-12-02**. Where a fact could not be
confirmed, it is marked **UNVERIFIED**. Re-check this file before changing a connector.

## Strava (`https://www.strava.com/api/v3`)

Source: developers.strava.com/docs/rate-limits, /docs/authentication, /docs/reference.

- **Rate limits** (per application, defaults):
  - overall: **200 requests / 15 min, 2,000 / day**
  - "non-upload" (read): **100 requests / 15 min, 1,000 / day**
  - The 15-min window resets at :00, :15, :30 and :45. The daily window resets at midnight UTC.
  - Exceeding a limit returns `429 Too Many Requests`. Requests that break the short-term limit still count toward the daily one.
- **Headers** on every response. Each value is `"<15min>,<daily>"`:
  - `X-RateLimit-Limit`, `X-RateLimit-Usage` (overall)
  - `X-ReadRateLimit-Limit`, `X-ReadRateLimit-Usage` (read)
  - The documented example is `X-Ratelimit-Limit: 600,30000`. Header names are case-insensitive.
- **OAuth**:
  - authorize: `https://www.strava.com/oauth/authorize`
  - token: `https://www.strava.com/oauth/token` (grant types `authorization_code` and `refresh_token`)
  - Responses carry `access_token`, `refresh_token`, `expires_at` (epoch seconds) and `expires_in`.
  - A refresh can rotate the refresh token, so always persist the new one.
- **SportType enum**: AlpineSki BackcountrySki Badminton Basketball Canoeing Cricket Crossfit Dance EBikeRide
  Elliptical EMountainBikeRide Golf GravelRide Handcycle HighIntensityIntervalTraining Hike IceSkate InlineSkate
  Kayaking Kitesurf MountainBikeRide NordicSki Padel PhysicalTherapy Pickleball Pilates Racquetball Ride
  RockClimbing RollerSki Rowing Run Sail Skateboard Snowboard Snowshoe Soccer Squash StairStepper StandUpPaddling
  Surfing Swim TableTennis Tennis TrailRun Velomobile VirtualRide VirtualRow VirtualRun Volleyball Walk
  WeightTraining Wheelchair Windsurf Workout Yoga
- **SummaryActivity fields used**: `id`, `name`, `sport_type`, `type`, `start_date` (UTC ISO), `start_date_local`,
  `timezone`, `distance` (m), `moving_time` (s), `elapsed_time` (s), `has_heartrate`, `average_heartrate`,
  `max_heartrate`, `kilojoules`.
- **Athlete zones** (`GET /athlete/zones`) return `heart_rate: HeartRateZoneRanges { custom_zones, zones: [ZoneRange{min,max}] }`.
  - **UNVERIFIED**: the last zone's `max` is `-1` (open-ended). The parser treats any `max <= 0` as open-ended.
- **Streams** (`GET /activities/{id}/streams?keys=...&key_by_type=true`) return a `StreamSet`, an object keyed by
  stream type (`time`, `distance`, `heartrate`, `velocity_smooth`, `moving`, ...). Each value is
  `{ data: [...], series_type, original_size, resolution }`.
- The reference page's sample responses are placeholders. Replace the fixtures with real captures (see `fixtures/README.md`).

### Baseline's Strava connector (as implemented)

- Scopes `read,activity:read_all,profile:read_all` (the last for `/athlete/zones`); `approval_prompt=auto`.
  Redirect `http://127.0.0.1:{oauth_port}/oauth/callback/strava` (127.0.0.1 rather than `localhost`, which a
  browser may resolve to ::1 while the listener is IPv4). The granted `scope` on the callback must include
  `activity:read_all`, else connecting fails with an explanation. Tokens and the client secret live in the
  Keychain; access tokens are refreshed 2 minutes before expiry under a lock, and once more after a 401.
- **Listing order is not documented**, so sync does not rely on it: `[from, now)` is walked in 30-day windows,
  oldest first, each paged **until an empty page** (`per_page=100`; the docs warn a short page need not be the
  last), and the cursor `activities_through` advances only past completed windows. `after`/`before` are
  treated as exclusive (windows overlap by 1 s). A cursor ahead of the clock is clamped to now.
- **No "changed since" filter**: each run re-lists 7 days before the cursor. Passes run in this order:
  (1) forward from the overlap to now (the cursor is never lowered); (2) once a day (`rescanned_at`) the 60 days
  before the overlap, for edits and late uploads (≈ 1 request per 100 activities), in its own pass that never
  moves `activities_through` and is simply redone if interrupted; (3) streams (below); (4) when the backfill
  start moved earlier, a walk backwards from `backfilled_from`, saving progress per window. The walk runs
  last, so a long, rate-limited walk never delays new activities or their streams. A database without `backfilled_from` walks everything before
  `activities_through` once. Late uploads older than 60 days need a reset.
- **Refresh**: Strava returns the *same* access token while it has > 1 h left; the old refresh token is invalid
  once a new one is issued (persisted before use). Token-response `scope` is space-delimited.
- Rate-limit tiers: defaults 100 read / 15 min and 1,000 / day (overall 200 / 2,000); apps past "Single Player
  Mode" get 200 / 2,000 read (400 / 4,000 overall). Limits are read from the headers, so either works. Each
  usage pair keeps its own observation time; a response without parseable headers changes nothing.
- Rate limits: usage headers are tracked per response; a request is not sent if it would eat into a 5-request
  reserve of the 15-minute or daily window (short window considered reset at the next quarter hour). A 429 or a
  blocked request ends the run with `paused_until`; the scheduler retries then.
- Streams `time,distance,heartrate,moving` are fetched newest first (≤ `max_streams` per run), stored gzip'd
  (`streams`), and turned into time/distance in zone with the user's zones or Strava's athlete zones. 404 (no
  streams) is stored as empty so it isn't requested again. Any other failed stream request (5xx, bad body) is
  marked `streams_error` and skipped for a day (`stream_errors`), so persistent failures never starve older
  activities. Athlete zones are fetched at most daily, when streams are pending or zones were never applied,
  and only marked fetched once Strava answered (a 429 or network error retries next run); when the zones
  change (or first arrive), zone time is recomputed from every stored stream locally.
- `kilojoules` (mechanical work) is stored as expended energy: × 4.184 (see docs/dedup.md). `map` and
  start/end latlng are dropped from the stored payload. A 0 m distance is stored as none.

## WHOOP (API v2, `https://api.prod.whoop.com/developer`)

Source: developer.whoop.com/docs/developing/oauth, developer.whoop.com/api.

- **OAuth**:
  - authorize `https://api.prod.whoop.com/oauth/oauth2/auth`, token `https://api.prod.whoop.com/oauth/oauth2/token`
  - **`state` must be 8 characters long.**
  - A refresh token is issued only if the **`offline`** scope was requested.
  - Using a refresh token **invalidates the old access and refresh tokens**. Persist the new pair, and never refresh concurrently.
  - Token responses carry `expires_in` (seconds).
- **Scopes**: `read:recovery read:cycles read:workout read:sleep read:profile read:body_measurement offline`.
- **Endpoints**:
  - `/v2/cycle`, `/v2/recovery`, `/v2/activity/sleep`, `/v2/activity/workout` (collections)
  - `/v2/user/measurement/body`, `/v2/user/profile/basic`
- **Pagination**:
  - query params: `limit` (≤ 25, default 10), `start` (inclusive, date-time), `end` (exclusive, defaults to now), `nextToken`
  - response: `{ "records": [...], "next_token": "..." }`
  - Results are sorted by start time, descending.
  - Errors: `429` for rate limits, `401` for an invalid token.
- **Workout** fields:
  - top level: `id` (UUID string), `v1_id`, `user_id`, `created_at`, `updated_at`, `start`, `end`, `timezone_offset` (`"-05:00"`), `sport_name`, `sport_id`, `score_state` (`SCORED`/…)
  - `score`: `strain`, `average_heart_rate`, `max_heart_rate`, `kilojoule`, `percent_recorded`, `distance_meter`, `altitude_gain_meter`, `altitude_change_meter`
  - `score.zone_durations`: `zone_zero_milli`, `zone_one_milli` … `zone_five_milli`
- **Recovery** fields: `cycle_id`, `sleep_id` (UUID), `score_state`, and `score { user_calibrating, recovery_score, resting_heart_rate, hrv_rmssd_milli, spo2_percentage, skin_temp_celsius }`.
- **Sleep** fields:
  - top level: `id` (UUID), `cycle_id`, `start`, `end`, `timezone_offset`, `nap`, `score_state`
  - `score.stage_summary`: `total_in_bed_time_milli`, `total_awake_time_milli`, `total_no_data_time_milli`, `total_light_sleep_time_milli`, `total_slow_wave_sleep_time_milli`, `total_rem_sleep_time_milli`, `sleep_cycle_count`, `disturbance_count`
  - `score`: `respiratory_rate`, `sleep_performance_percentage`, `sleep_consistency_percentage`, `sleep_efficiency_percentage`
- **Cycle** fields: `id`, `start`, `end` (null while the cycle is in progress), `timezone_offset`, `score_state`, `score { strain, kilojoule, average_heart_rate, max_heart_rate }`.
- **Body measurement** fields: `height_meter`, `weight_kilogram`, `max_heart_rate`.
- **Refresh request** (verified 2026-12-03, developer.whoop.com/docs/developing/oauth): form fields
  `grant_type=refresh_token, refresh_token, client_id, client_secret, scope=offline`; the response carries a new
  `access_token`, `refresh_token`, `expires_in` (3600 in the example) and `scope`.
- **Rate limits** (developer.whoop.com/docs/developing/rate-limiting): 100 requests/min and 10,000/day by default.
  Headers: `X-RateLimit-Limit: "100, 100;window=60, 10000;window=86400"`, `X-RateLimit-Remaining` (for the window
  closest to its limit) and `X-RateLimit-Reset` (seconds until that window resets).

### Baseline's WHOOP connector (as implemented)

- Scopes `read:recovery read:cycles read:workout read:sleep read:body_measurement offline`, 8-character `state`.
  Refreshes go through the same locked `Auth` as Strava, so they never run concurrently.
- Sync walks `[from, now)` in 30-day windows (oldest first); in each window it pages workouts, sleeps and
  recoveries fully (`limit=25`, `nextToken`), then advances the single cursor `through` (clamped to now). Each run
  re-reads 14 days before the cursor, so records scored or uploaded late (strap offline for days) are updated.
  A collection 404, a repeating `nextToken` (any cycle) or more than 200 pages is an error: the window is not
  marked synced. `start` is inclusive and `end` exclusive on intersecting records, so a record spanning a window
  boundary may come twice (idempotent).
- **Recovery and everyday activities** come through the workouts endpoint (v2 migration guide): Sauna, Ice Bath,
  Meditation, Massage Therapy, Air Compression, Watching Sports, High Stress Work, Cooking, Cleaning, Gaming
  (and Cold Plunge) are not ingested (`whoop::parse::NON_TRAINING`).
- Workouts → `raw_activity` (`source_id` = UUID). `zone_one..five_milli` → Z1..Z5 seconds (zone zero is below
  Z1 and not counted), `hr_detail = zones`. `kilojoule` is expended energy (same meaning as Baseline's `kj`).
  Unscored workouts are stored without scores.
- Main sleeps (not naps) → `recovery.sleep_s` (light + slow-wave + REM) and `sleep_perf` on the **wake-up date in
  the sleep's own offset**. Several main sleeps waking on one date (a broken night) are summed; the performance %
  is the longest one's. Recoveries → score, HRV (RMSSD), RHR, SpO₂, skin temp on their sleep's date; if that
  sleep isn't in the same window, on `created_at`'s date in the newest sleep's offset (kept across runs in
  `whoop.last_offset`; UTC before any sleep was seen). A "scored" recovery with an empty score is skipped.
- Body measurement `max_heart_rate` → setting `whoop.max_hr` (TRIMP defaults). Cycles (day strain) are not
  ingested yet.
- Fixtures are synthetic (built from the documented schema) until a real capture is scrubbed.

## Health Auto Export (iOS) — JSON export

Source: help.healthyapps.dev/en/health-auto-export/export-format (+ /health-metrics, /workouts, /automations/rest-api).

- Top level: `{ "data": { "metrics": [], "workouts": [], ... } }`. Only the selected data types that have data are present.
- **Dates**: `yyyy-MM-dd HH:mm:ss Z`, e.g. `2024-02-06 14:30:00 -0800`.
- **Metric**: `{ name, units, data: [{ qty, date, source }] }`.
  - `name` is the snake_case of the display name (`step_count`, `active_energy`, `dietary_energy`).
  - Special shapes:
    - `heart_rate` data points have `Min` / `Avg` / `Max`.
    - `sleep_analysis` with Summarize on is daily: `totalSleep, asleep, core, deep, rem, awake, inBed` (hours), plus `sleepStart, sleepEnd, inBedStart, inBedEnd`.
    - `sleep_analysis` with Summarize off is per segment: `start, end, qty (h), value ∈ {Awake, Asleep, In Bed, Core, REM, Deep, Unspecified}`.
    - Nutrition samples may carry `foodType` (scrubbed from fixtures).
  - **UNVERIFIED**: the exact identifiers for some display names. "Basal Energy Burned" is presumably `basal_energy_burned`. "Weight & Body Mass" could be `weight_body_mass` or `body_mass`. The parser accepts a small alias set (see `connectors/src/hae/parse.rs`). Confirm against a real export.
- **Workouts, version 2**:
  - required: `id`, `name`, `start`, `end`, `duration` (s)
  - optional:
    - `source { name, identifier }`, `location`, `isIndoor`
    - `activeEnergyBurned` / `totalEnergy` / `distance` as `{ qty, units }`
    - `heartRate { min, avg, max }` (each `{qty, units}`), `avgHeartRate`, `maxHeartRate`
    - `heartRateData` (`[{date, Min, Avg, Max, units, source}]`), `heartRateRecovery`
- **REST API automation**:
  - The app POSTs JSON. Each automation exports **one data type**, so the user needs two automations: Health Metrics and Workouts.
  - Custom HTTP headers are supported; we use `X-Baseline-Token`.
  - The app also sends the headers `automation-name`, `automation-id`, `automation-aggregation`, `automation-period` and `session-id`.
  - With "Batch Requests" on, data arrives in several requests, each handled separately. That is why ingest is idempotent.
  - Date ranges: Default (yesterday + today), Since Last Sync, Today, Yesterday, Previous 7 Days.
  - History is backfilled with "Manual Upload" and a start/end date.
  - Choose **Export Version 2**. "Summarize Data" on gives daily totals, which is what we want for metrics.

### Baseline's HAE receiver (as implemented)

- `POST /hae/ingest` on `0.0.0.0:{hae_port}` (default 8765), body limit 128 MB (a larger declared
  `Content-Length` gets 413 before the body is read), at most 2 requests processed at once (503 otherwise;
  HAE retries). The `X-Baseline-Token` header is checked in constant time **before the
  body is read**. An empty configured token rejects everything. `GET /health` → `ok`.
- Responses: `200 {ok, metrics, workouts, bad_points, skipped_metrics, skipped_workouts, warning}`, `401` wrong
  or missing token, `400` unparseable JSON (logged to `ingest_log` as `error`, with only the error class and
  position, never payload text), `500` if the DB write fails.
- **Metric samples are stored one by one** (`metric_point`, keyed by metric, writing app, start, end) and every
  touched day is recomputed from all stored samples (`core::aggregate`: Sum / Mean / latest-timestamp Last).
  So a day split across requests or batches adds up, and re-sending the same samples is idempotent.
  - Baseline's **Summarize Data** setting (`hae.summarize`, Settings screen; default on) must match HAE's toggle.
    With it on, a metric's points from one app in one payload count as **day summaries** when all are stamped
    local 00:00:00 with at most one per day — decided per (metric, app); otherwise they are individual
    readings. With it off, everything is a reading (a lone 00:00 hourly bucket is never taken for a day). A
    summary owns its whole day: for one (metric, app, day) only the kind received last is kept, so summaries
    and readings never add up. If readings arrive while the setting is on, the response's `unsummarized` lists
    those metrics and a warning is logged (the settings likely differ).
  - Several summarized sleep entries from one app for one wake day (a night and a nap) are added up.
  - A sample re-sent with a different local day (the phone changed time zone) moves; both days are recomputed,
    and a day left without samples loses its value.
  - A summarized night is keyed on its wake-up day, so a re-export with a moved `sleepStart` replaces it.
- **Required HAE settings**: Export Version 2; one automation for Health Metrics and one for Workouts; date range
  "Default" or "Previous 7 Days" (with Summarize on, each request must carry complete days). "Since Last Sync"
  with Summarize on sends partial days under the same timestamp, which would replace the day's total: the
  receiver flags it (from the `automation-period` header) in the response and the ingest log.
- Values are validated: non-finite or negative quantities, resting HR outside 25–250 bpm, and sleep over 24 h
  per sample are counted as `bad_points`. Odd shapes in one metric, point or optional workout field never reject
  the rest of the payload. Version-1 workouts (no `id`) are reported in `skipped_workouts`.
- Workouts become `raw_activity` rows (`source = apple_health`, `source_id = id`); `route` is dropped;
  `heartRateData` Avg points (HR clamped to 25–250 bpm; samples stamped up to 60 s before `start` by minute
  grouping are moved to 0) are stored gzip'd as the `hr_samples` stream in the same transaction. A re-sent workout
  without samples keeps earlier samples (HR detail never downgrades). `activeEnergyBurned` is expended energy (kJ).
- Each successful ingest emits `ServerEvent::HaeIngested { window }` so the app recomputes merges only for that
  UTC window.

## RepCount — CSV export

One row per set; every export holds the full history, so imports must be idempotent. UTF-8, header row, quoted text fields.

- Columns: `Workout Start, Workout End, Exercise, Weight, Reps, Notes, Kcal, Distance, Duration, Category, Name, Bodyweight, Set type`.
- Times are local `YYYY-MM-DD HH:MM`; `Workout Start` identifies a workout. Parsed with the Mac's time zone and stored as UTC.
- `Weight` is in lb (may be decimal), blank for bodyweight or timed exercises, negative for machine assistance. Converted to kg.
- `Reps` may be blank. `Duration` is seconds, only for timed exercises. `Kcal` and `Distance` are always empty and ignored.
- `Category` is the muscle group (may be blank), `Name` the routine. `Bodyweight` is lb on that workout, often blank (kg or `None`).
- `Set type` is `normal`, `warmup` or `dropset`.

### Baseline's RepCount parser (as implemented)

- `connectors::repcount::parse_csv` returns typed sets plus `issues`; unknown set types and malformed rows (bad time or number, wrong column count) are reported with their line number and do not stop the file. A wrong header is an error.
- Each set has a stable hash (FNV-1a over all columns plus its position among identical rows in the same workout).
- Tests use a made-up CSV inside `crates/connectors/tests/repcount_parse.rs`; never commit a real export.
