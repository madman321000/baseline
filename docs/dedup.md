# Deduplication

One canonical `activity` per real-world session; every `raw_activity` row is kept and linked through
`activity_link`. Pure logic lives in `crates/core/src/dedup.rs`; persistence in `crates/store/src/merge.rs`.

## Match rule

Two raw activities `a`, `b` are the same session when all hold:

- same `SportFamily`, or either side is `Other`;
- `|start_a − start_b| ≤ 15 min` (`MAX_START_DIFF_S = 900`);
- `overlap / min(duration_a, duration_b) ≥ 0.6` (`MIN_OVERLAP`). Zero-length records never match.

## Grouping

Candidate pairs are sorted by `|Δstart|` (ties by canonical position: start, source, source id, raw id) and
joined with union-find. A union is refused if it would put two records from the same **feed** (source + source
app) into one group, so back-to-back sessions recorded by one device stay separate, or two different sports
other than `Other` (an `Other` record matching both a run and a strength session must not bridge them).
Chains are allowed: A~B and B~C put A and C together even if they start more than 15 min apart. Sorting makes the result independent of input order;
property tests (`order_independent`, `idempotent_and_partitioning`) check this and that groups partition
the input.

**Mirrors**: Apple Health workouts whose `source_app` is Strava or WHOOP are copies of API data and are
excluded from matching entirely (they stay in `raw_activity`, unlinked).

## Field precedence

| Field | Rule |
|---|---|
| distance, moving time, pace | Strava > Apple Health > WHOOP (first non-null) |
| kJ | WHOOP > Apple Health > Strava |
| HR (avg, max, zone time) | each field from the first member that has it, members ordered by `hr_detail` (Stream > Zones > Samples > Summary), then primary precedence — so avg HR and zones can come from different members |
| strain | WHOOP only |
| start / end | primary member (Strava > Apple Health > WHOOP, then earliest start) |
| sport | primary member (Strava > Apple Health > WHOOP), unless it is `Other` |

## Incremental recompute

After an ingest, `Store::recompute_merges(from, to)` pads the window by ±1 day (`PAD`), then extends it to
every member of every **automatic** activity it touches (closure), so a group is never split by the window
edge. Records linked to a `user_locked` activity are excluded. A record that matches a locked activity's
record from a *different feed* is **held back**: left unlinked (`MergeReport::held_records`) instead of becoming a second activity for
a session the user curated; the Activities screen asks to add it to that activity or keep it separate. The
automatic activities in the closure are replaced in one `BEGIN IMMEDIATE` transaction; running it twice yields
the same groups, and an activity rebuilt with exactly the same records keeps its id (those are inserted first,
so a fresh rowid never takes an id still to be reused).

Recomputes and manual edits read before they write, so they must not run concurrently: the app's runtime
serialises them behind one lock.

## Manual edits

- `merge_activities(ids, records)`: unions the members of the given activities and the given unlinked records
  into one locked activity. One record alone becomes its own locked activity ("keep separate"). Unknown ids,
  mirror records, and records that belong to an activity not in `ids` are errors (pass that activity instead).
- `unmerge_activity(id)`: splits an activity into one locked single-record activity per raw member.
- `reset_activity(id)`: deletes the activity (locked or not) and lets automatic merging rebuild its members.
  Two steps: if the recompute fails, the records stay unlinked until the next recompute over that span.

Locked activities (`user_locked = 1`) are never touched by automatic merges; `replace_auto_activities`
returns `StoreError::Locked` rather than relink a locked record.

## Daily metrics

`core::dedup::pick_daily` returns one value per (day, metric), never a sum across sources or apps:

- Apple Health rows written by Strava or WHOOP are dropped.
- Nutrition: MacroFactor when present, else the largest value (one app's complete log).
- Totals (energy, steps, sleep): the largest value, since devices record overlapping subsets of one day.
- Measurements (RHR, HRV, VO2 max, weight, body fat): Watch > other apps > iPhone.
- Ties break on source and app name, so the result does not depend on input order.

## Field semantics across sources (decided before M6)

- `kj` is **energy expended** in kJ for every source. Apple Health active energy and WHOOP `kilojoule` are
  already expended energy. Strava's `kilojoules` is mechanical work from a power meter; at ~24% gross efficiency
  1 kJ of work ≈ 1 kcal expended, so the Strava connector stores `kilojoules × 4.184`.
