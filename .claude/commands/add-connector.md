---
description: Scaffold a new data-source connector end to end
argument-hint: <name> (e.g. garmin)
---
Add a new connector named `$ARGUMENTS`. Follow the "Add a connector" recipe in CLAUDE.md exactly:

1. **Verify the API first.** Read the provider's live docs. Record auth URLs, scopes, endpoints, pagination,
   rate limits and field names in `docs/sources.md`, quoting the doc. Do not guess API shapes.
2. Ask the user for one real payload per endpoint. Save each as `fixtures/$ARGUMENTS/<endpoint>.raw.json`,
   run `just fixtures-scrub`, and check that the scrubbed `.json` has no names, emails or GPS.
3. Create `crates/connectors/src/$ARGUMENTS/` with `mod.rs`, `model.rs` (serde structs), `parse.rs` (pure
   conversion to `baseline_core::model::RawActivity` / `DailyMetric` / `Recovery`) and `client.rs` (HTTP +
   OAuth, implements `Source`).
4. Add `insta` snapshot tests for `parse.rs` over the fixture, plus `wiremock` tests for pagination, 401 refresh
   and 429 backoff in `client.rs`.
5. Add sport-string mappings in `crates/core/src/sport.rs` and precedence entries in `crates/core/src/dedup.rs`.
6. Register it in the sync scheduler (`app/src/sync.rs`) and the `connect`/`sync_now` commands.
7. Add a card to `ui/src/routes/Connections.svelte`.
8. Update CLAUDE.md ("Connector status") and the README's setup section.
9. Run `just check` until green.
