---
name: baseline-runtime
description: Work on Baseline runtime features in crates/service; use for changes affecting this area and its contracts.
---

# Baseline runtime

Resolve all paths from the repository root. Start with `.agents/skills/baseline-base/SKILL.md` if not already read.

## Load only this context

Start in `crates/service`. Read the task-relevant files from: crates/service/src/lib.rs, crates/service/src/runtime.rs, crates/service/src/scheduler.rs, crates/service/src/settings.rs, crates/service/src/secrets.rs. Follow imports only as needed.

## Implement

Keep orchestration Tauri-free. Use the secrets abstraction rather than exposing credentials in DTOs/logs. Preserve scheduling, rate-limit pauses, connection state and settings persistence. Keep dashboard DTO assembly in dashboard.rs and computation in core.

## Cross boundaries deliberately

Inspect app/src/commands.rs, ui/src/lib/api.ts only when the task changes that contract; load the corresponding sibling skill before editing another area. Search for callers of changed public symbols instead of reading entire crates.

## Verify

Run `cargo test -p baseline-service` from the repository root. Add focused behavioral coverage where behavior changes. Run `just check` before completion when the environment supports it; report checks that could not run. Update this guide when paths or contracts change.
