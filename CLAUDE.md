# Baseline — agent guide

Baseline is a **macOS-only, local-first** desktop app (Tauri 2 + Rust + Svelte 5) that pulls training data
from **Strava** and **WHOOP** (OAuth), receives **Apple Health** data (incl. MacroFactor nutrition) pushed by the
iPhone app **Health Auto Export** (HAE) to a local HTTP endpoint, **merges duplicate activities** into canonical
records (raw rows are never deleted), and shows a dashboard (load, readiness, fuel, running paces, HR zones).
All data stays on the Mac; secrets live in the macOS Keychain. `PLAN.md` is the original build plan.

## Architecture map

| Path | Responsibility |
|---|---|
| `crates/core` | **Pure logic, no I/O.** Models, sport mapping, dedup (union-find), metrics. No tokio/reqwest/sqlx/tauri deps — ever. |
| `crates/store` | SQLite via sqlx. `migrations/`, repositories, idempotent upserts, `sync_cursor`. |
| `crates/connectors` | `oauth.rs` (shared OAuth + `TokenStore`), `strava/`, `whoop/`, `hae/`. Parsers (pure, snapshot-tested), HTTP clients, `sync(client, store, opts) -> SyncReport`. |
| `crates/server` | axum: `GET /oauth/callback/{provider}`, `POST /hae/ingest` (token header `X-Baseline-Token`). |
| `crates/service` | Tauri-free runtime: settings, secrets trait, OAuth connect, sync + scheduler, dashboard queries → DTOs. |
| `app/` | Tauri shell: thin commands over `service` (the UI's only API), Keychain, tray, autostart. |
| `ui/` | Vite + Svelte 5 + ECharts (+ echarts-gl lazily). **Never computes metrics** — calls Tauri commands. |
| `fixtures/` | Scrubbed real payloads used by parser tests. |
| `docs/` | `architecture.md`, `metrics.md`, `dedup.md`, `sources.md` (verified API facts), `adr/`. |

Data flow: connectors → `raw_*` tables → `core::dedup` → `activity` (+ `activity_link`) → `core::metrics` → commands → UI.

## Commands

- `just setup` — npm ci, dev DB, migrations (once)
- `just dev` — run the app with hot-reload UI
- `just check` — **the gate**: fmt check, clippy `-D warnings`, nextest, svelte-check, vitest
- `just check-fast` — fmt + clippy + core tests (Stop hook)
- `just test`, `just fmt`, `just bundle` (macOS .app/.dmg; signed + notarized when the `APPLE_*` env vars are set, see README)
- `scripts/measure-memory.sh [secs]` — RSS of the running app on macOS (README "Memory footprint")
- `just bindings` — regenerate `ui/src/lib/bindings/*.ts` from Rust (ts-rs). Run after changing any `#[ts(export)]` type.
- `just sqlx-prepare` — regenerate `.sqlx/` after changing a SQL query or migration (queries are compile-time checked offline)
- `just migration <name>` — new reversible migration
- `just fixtures-scrub` — `fixtures/**/x.raw.json` → scrubbed `x.json` (raw files are git-ignored)

## Conventions

- Pure logic goes in `core`. If it can be a function over plain structs, it belongs there.
- Every metric: a file in `core/src/metrics/`, unit tests with **hand-computed** expected values, a section in `docs/metrics.md`.
- Every parser: an `insta` snapshot test over a **real, scrubbed** fixture in `fixtures/<source>/`.
- No `unwrap()` outside tests (clippy denies it). Library errors use `thiserror`; `anyhow` only at the edges (app).
- Timestamps are **UTC** in the DB (`DateTime<Utc>`). Local dates are used only for "day" bucketing, using the
  user's timezone setting (or the record's own offset where the source gives one).
- Ingestion is **idempotent**: upsert on natural keys (`UNIQUE(source, source_id)` etc.).
- Raw rows are never deleted. Canonical rows with `user_locked = 1` are never touched by automatic merges.
- Never call live APIs in tests: use fixtures and `wiremock`.
- Units: metres, seconds, kJ, bpm, kg internally. Convert only in the UI.

## Recipes

### Add a connector (`/add-connector`)
1. `crates/connectors/src/<name>/{mod.rs,model.rs,parse.rs,client.rs,sync.rs}`; OAuth via `oauth::Auth`
   (tokens through `TokenStore`, the Keychain in the app); `sync()` returns a `SyncReport` and turns rate
   limits into `paused_until`, never sleeping.
2. Capture a real payload → `fixtures/<name>/*.raw.json` → `just fixtures-scrub` → commit the scrubbed `.json`.
3. Parser snapshot test (`insta::assert_json_snapshot!`) over the fixture; client tests with `wiremock`.
4. Map sport strings in `core::sport` (table-driven). Add precedence entries in `core::dedup::Precedence`.
5. Wire into the scheduler (`app/src/sync.rs`) and add a Connections card in the UI.
6. Record verified API facts in `docs/sources.md`; add a line here.

### Add a metric (`/add-metric`)
1. `core/src/metrics/<name>.rs` (pure fn) + tests with hand-computed values; export from `metrics/mod.rs`.
2. Doc section in `docs/metrics.md` (definition, formula, reference, edge cases).
3. Expose via a Tauri command in `app/src/commands.rs`; DTO derives `ts_rs::TS` → `just bindings`.
4. Chart stub in `ui/src/charts/`; add to a screen.

### Add a chart/screen (`/add-chart`)
- Charts live in `ui/src/charts/*.svelte`, wrap `EChart.svelte`, take typed data props, no fetching.
- 3D charts import `echarts-gl` lazily (`await import("echarts-gl")`) and must have a 2D equivalent beside them or a click away.
- Screens in `ui/src/routes/` fetch via `lib/api.ts` only.

### Add a migration
`just migration <name>` → edit `up`/`down` SQL → `just sqlx-prepare` → add/adjust repository fns + tests in `crates/store`.

## Definition of done
`just check` green · docs updated (`metrics.md`/`dedup.md`/`sources.md`/this file) · screenshot of any UI change in the PR.

## Never
- Commit secrets, tokens, `.env*`, or real **unscrubbed** health data.
- Call live APIs in tests.
- Add I/O, async or platform deps to `crates/core`.
- Sum the same daily metric across sources (pick one source by precedence).

## UI status
- Screens: Today, Training load, Running, Recovery, Fuel, Activities (merge/split/reset + held records "Needs review"),
  Connections (Strava/WHOOP credentials + OAuth, HAE URL/token), Settings. `npm run dev` in `ui/` shows demo data.

## Connector status
- **HAE**: `POST /hae/ingest` (`crates/server/src/hae.rs`), JSON export format v2, parser in `connectors/src/hae/`. Metrics + workouts (+ HR samples stream). Fixtures are synthetic until a real scrubbed export is captured. Source-app filtering at merge time.
- **Strava**: `connectors/src/strava/`. OAuth (localhost callback), rate-limit aware (`X-RateLimit-*`, `X-ReadRateLimit-*`), windowed cursor-resumed backfill, streams → zone time. Fixtures synthetic until a real capture is scrubbed.
- **WHOOP**: `connectors/src/whoop/`. OAuth v2 API, `offline` scope (sent on refresh too), `nextToken` pagination (limit ≤ 25), windowed cursor with 14-day re-read; non-training activities (sauna, meditation…) skipped; workouts (zone durations), main sleeps and recoveries → `recovery` by wake-up date. Fixtures synthetic.
