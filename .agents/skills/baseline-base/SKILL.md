---
name: baseline-base
description: Route any Baseline feature, bug fix or refactor to focused repository skills and minimal source context. Start here before changing Baseline code.
---

# Route a Baseline change

Baseline is a macOS local-first Tauri 2 + Rust + Svelte 5 app. Data flows from connectors through raw SQLite rows, canonical activity merging and pure metrics to service DTOs, thin Tauri commands and UI.

## Choose the smallest scope

All paths below are repository-root relative. Read only the matching skill(s), then their task-relevant entry points. Do not preload all skills, PLAN.md, every source file or generated bindings.

| Task | Folder | Skill |
|---|---|---|
| Load, readiness, fuel, running, zones, formula | crates/core/src/metrics | .agents/skills/baseline-metrics/SKILL.md |
| Duplicate detection, precedence, merge/split/reset | crates/core/src/dedup; crates/store/src/merge | .agents/skills/baseline-merging/SKILL.md |
| SQLite, migrations, repositories, cursors | crates/store | .agents/skills/baseline-storage/SKILL.md |
| Strava, WHOOP, HAE, OAuth, ingestion endpoints | crates/connectors; crates/server | .agents/skills/baseline-connectors/SKILL.md |
| Scheduling, sync orchestration, settings, dashboard DTOs | crates/service | .agents/skills/baseline-runtime/SKILL.md |
| Tauri commands, Keychain, tray, autostart, packaging | app | .agents/skills/baseline-desktop/SKILL.md |
| Screens, charts, formatting, demo data | ui | .agents/skills/baseline-ui/SKILL.md |

For an end-to-end metric, load metrics first, runtime for its DTO, desktop for a new command and UI for presentation. For a provider change, start with connectors and add storage/runtime only when persistence or orchestration changes. For unknown tasks use scoped rg searches, then choose a row.

## Preserve shared invariants

- Keep core free of I/O, async and platform dependencies. Keep service Tauri-free.
- Never delete raw records or automatically modify user-locked canonical records.
- Keep ingestion idempotent, DB timestamps UTC and internal units SI; bucket days using the user's timezone/source offset.
- Never commit secrets or unscrubbed health data; never call live provider APIs in tests.
- Use thiserror in libraries; avoid unwrap outside tests.
- After exported Rust type changes run just bindings; after SQL changes run just sqlx-prepare.

## Finish with bounded evidence

Run area checks, then just check where supported. Read justfile for exact current commands. Report environmental limitations honestly. Update relevant docs/metrics.md, docs/dedup.md or docs/sources.md for behavioral changes; include a screenshot for UI changes.

When delegating, supply the task, selected skill path, allowed edit scope, affected contracts and required checks. Do not send the whole app context. Expand scope when actual dependencies require it. Update routing and area guides whenever files move or a new area is introduced.
