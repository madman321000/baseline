# Baseline — Build Plan (hand-off to Claude Code)

> The original build plan this repo was created from. CLAUDE.md is the living guide; this file is the brief.
> Where this plan says **VERIFY**, check the live docs or a real payload before coding against it. Verified
> facts are recorded in `docs/sources.md`.

## 1. Goal

A **macOS-only, local-first desktop app**:

1. Pulls data from **Strava** and **WHOOP** (OAuth, official APIs).
2. Receives **Apple Health** data, including nutrition, pushed from the iPhone app **Health Auto Export** (HAE) to a small
   HTTP server the app runs locally. MacroFactor writes nutrition into Apple Health, so nutrition arrives this way.
   MacroFactor is **not** integrated directly because it has no public API.
3. **Merges duplicate records**: one canonical record per real-world session, with every raw record kept.
4. Shows a **good-looking dashboard**: daily training load, readiness, fuel, weekly running paces, weekly average HR zones,
   and a few 3D hero charts.

Non-goals for the MVP: Windows/Linux, cloud sync, multi-user, writing data back to any service, MacroFactor login.

**Constraints**
- Rust core, memory efficient: under ~40 MB RSS for the Rust process when idle, under ~200 MB total including the webview. Measure it and record it in the README.
- No passwords are stored anywhere. OAuth tokens and client secrets live in the **macOS Keychain**.
- All data stays on the Mac.

## 2. Tech stack

| Concern | Choice |
|---|---|
| App shell | Tauri 2 (Rust + system WKWebView) |
| Async | tokio |
| HTTP client | reqwest (rustls) |
| Local HTTP server | axum (OAuth callback + HAE receiver) |
| DB | SQLite via sqlx (compile-time-checked queries + `sqlx migrate`) |
| Secrets | `keyring` (apple-native) |
| Time | chrono + chrono-tz (store UTC, render local) |
| Errors / logs | thiserror, anyhow at the edges, tracing (log file in `~/Library/Logs/Baseline/`) |
| Frontend | Vite + TypeScript + Svelte 5 |
| Charts | Apache ECharts + echarts-gl |
| Tests | cargo nextest, insta, proptest, wiremock · vitest, svelte-check |
| Task runner | just |

## 3. Repo layout
See CLAUDE.md "Architecture map". Rule: `crates/core` must not depend on tokio, reqwest, sqlx or tauri.

## 4. Data sources
See `docs/sources.md` for the verified facts. Summary:
- **Strava**: OAuth2 authorization code. The callback domain is `localhost` and the redirect is `http://localhost:{PORT}/oauth/callback/strava`.
  Scopes are `read,activity:read_all,profile:read_all`. Tokens last about 6 h, so refresh and persist the rotated refresh token.
  Endpoints: `/athlete`, `/athlete/zones`, `/athlete/activities` (paged by `after`/`before`), and `/activities/{id}/streams`.
  The rate limits are strict: read the headers, back off, and resume a slow background backfill from a cursor table.
- **WHOOP v2**: OAuth2 with scopes `read:recovery read:cycles read:workout read:sleep read:profile read:body_measurement offline`.
  Endpoints: cycle, recovery, sleep, workout, body measurement and basic profile. Pages hold at most 25 records and use `nextToken`.
  It is read-only. Handle 429 with exponential backoff.
- **HAE**: the iPhone POSTs JSON to `http://<mac-lan-ip>:{HAE_PORT}/hae/ingest` with a shared-secret header (`X-Baseline-Token`).
  The secret is generated on first run and shown with the LAN IP and a copyable URL. Ingest must be idempotent.
  Ingest these metrics: active/basal energy, steps, RHR, HRV, VO2 max, body mass, body fat %, sleep, dietary energy, protein,
  carbohydrates, total fat, fiber and water, plus workouts with HR. Keep each sample's source name. Samples that Strava or WHOOP
  wrote into Health are dropped at merge time. MacroFactor samples are the nutrition truth.

## 5. Data model & dedup
Tables: `raw_activity`, `raw_hr_zone_time`, `raw_stream`, `daily_metric`, `recovery`, `activity` (canonical,
`user_locked`), `activity_link`, `sync_cursor`, `settings`.

Merge rule: two activities are the same session when
- they have the same sport family, or one side is Other,
- overlap / min(duration) ≥ 0.6, and
- |Δstart| ≤ 15 min.

Matching activities are grouped with union-find. Field precedence:
- distance/pace/GPS: Strava > Apple Health > WHOOP
- HR: the most complete source
- strain: WHOOP only
- kJ: WHOOP > Apple Health > Strava

Merges are recomputed incrementally over ±1 day of each ingest. Raw rows are never deleted. Manual merge and unmerge set `user_locked`.
Daily metrics take one source by precedence and are never summed across sources. Property tests check that merging is idempotent and order-independent.

## 6. Metrics
TRIMP (Banister, falling back to Edwards), daily load, ATL (τ = 7), CTL (τ = 42), TSB, ACWR, WHOOP strain (shown alongside TRIMP),
readiness (recovery, HRV/RHR z-scores against 7- and 30-day baselines, sleep), fuel (in vs out, protein g/kg, weight EWMA),
weekly running pace (ISO week), and weekly HR zones. See `docs/metrics.md`.

## 7. UI
Screens: Today, Training load (90-day ATL/CTL/TSB + 3D weeks×weekday×load), Running (weekly table, zones 100%
stacked, 3D pace×HR×date), Recovery (trends + 3D load×next-day HRV×sleep), Activities (merged list, merge/unmerge),
Connections, Settings. 2D charts are for decisions, 3D for hero visuals, and every 3D chart has a 2D equivalent.
The frontend never computes metrics. Types are generated from Rust. echarts-gl is lazy-loaded.

## 8. App runtime
- On launch: open the DB, migrate, start the axum server and the scheduler.
- Strava and WHOOP sync every 30 min, on "Sync now" and on focus.
- A tray icon (Open / Sync now / Quit) keeps the receiver alive with the window closed. Launch at login is optional.
- Default ports: OAuth 8766, HAE 8765.

## 9. AI harness
CLAUDE.md, `.claude/` (settings, fmt hook, Stop hook running `just check-fast`, slash commands), `just check`,
CI on macOS, and a release workflow on `v*` tags that builds an unsigned .dmg/.app.zip.

## 10. README
Prerequisites, dev, bundle, install, connecting Strava/WHOOP/HAE, data location/reset/export, and the measured memory footprint.

## 11. Milestones
| # | Milestone |
|---|---|
| M0 | Repo + harness skeleton, Tauri window "hello" |
| M1 | Core models + metrics with unit tests, docs/metrics.md |
| M2 | Store: migrations, repositories, idempotent upserts, sync_cursor |
| M3 | HAE receiver + parser on a real fixture |
| M4 | Strava: OAuth, Keychain, refresh, incremental sync + backfill, streams → zones |
| M5 | WHOOP: OAuth, refresh, cycles/recovery/sleep/workouts sync |
| M6 | Dedup: union-find, precedence, incremental, manual merge/unmerge, property tests |
| M7 | UI: all screens, 3D heroes, Connections, Settings, tray, typed commands |
| M8 | Packaging: .app/.dmg, README tested, release workflow, memory measured |

## 12. Open items
- MacroFactor Workouts (lifting volume) via spreadsheet export: later, not in the MVP.
- Code signing and notarization: the owner has an Apple Developer account. Instructions are in the README.
- A WHOOP strain vs TRIMP calibration view after a few weeks of data.
