---
name: baseline-desktop
description: Work on Baseline desktop features in app; use for changes affecting this area and its contracts.
---

# Baseline desktop

Resolve all paths from the repository root. Start with `.agents/skills/baseline-base/SKILL.md` if not already read.

## Load only this context

Start in `app`. Read the task-relevant files from: app/src/lib.rs, app/src/state.rs, app/src/commands.rs, app/src/keychain.rs, app/tauri.conf.json, app/capabilities/default.json. Follow imports only as needed.

## Implement

Keep Tauri commands thin over service. Store credentials in macOS Keychain. Register new commands and match UI invocation names. Review capabilities only if the feature needs permissions. Use a sandbox data directory for manual app testing.

## Cross boundaries deliberately

Inspect crates/service/src/runtime.rs, ui/src/lib/api.ts only when the task changes that contract; load the corresponding sibling skill before editing another area. Search for callers of changed public symbols instead of reading entire crates.

## Verify

Run `just ui-dist && cargo check -p baseline-app` from the repository root. Add focused behavioral coverage where behavior changes. Run `just check` before completion when the environment supports it; report checks that could not run. Update this guide when paths or contracts change.
