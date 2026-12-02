# Architecture

```
 iPhone (Health Auto Export) ──POST /hae/ingest──┐
                                                  ▼
 Strava API ◄──reqwest── connectors ──► store (SQLite: raw_* tables)
 WHOOP API  ◄──reqwest──      ▲                │
                              │                ▼
          OAuth callback ── server (axum)   core::dedup ──► activity (+activity_link)
                                               │
                                               ▼
                                          core::metrics ──► app (Tauri commands) ──► ui (Svelte + ECharts)
```

## Crates
- **core**: pure functions over plain structs (`model`, `sport`, `dedup`, `metrics/*`). No async, no I/O, no SQL.
  Every rule that matters lives here and is tested here.
- **store**: sqlx/SQLite, compile-time-checked queries (offline cache in `.sqlx/`), migrations, repositories.
  The DB stores UTC timestamps. `date_local` columns hold the user-local calendar day used for bucketing.
- **connectors**: per source, `model.rs` (serde structs mirroring the API), `parse.rs` (API → core models, pure, snapshot-tested)
  and `client.rs` (HTTP, OAuth refresh, pagination, rate limits).
- **server**: axum on two listeners. OAuth callbacks are on `127.0.0.1:{oauth_port}` only. The HAE ingest is on `0.0.0.0:{hae_port}`
  so the iPhone can reach it, and requires the `X-Baseline-Token` header.
- **app**: Tauri shell. Owns the runtime: DB pool, server, sync scheduler, Keychain, tray icon, commands.

## Runtime
On launch the app:
1. opens `~/Library/Application Support/Baseline/baseline.db` and runs migrations
2. starts the axum server
3. starts the scheduler: Strava/WHOOP incremental sync every 30 min, on focus and on "Sync now", plus a rate-limited backfill resumed from `sync_cursor`

Closing the window hides it. The tray keeps the HAE receiver alive.

## Secrets
OAuth client id/secret and tokens are stored in the macOS Keychain (`keyring`, apple-native).
Service `dev.baseline.desktop`, account `<provider>.<item>`. Nothing secret goes in SQLite or logs.

## Logs
`~/Library/Logs/Baseline/baseline.log` (daily rotation, `tracing-appender`).
