---
name: baseline-ui
description: Work on Baseline ui features in ui/src; use for changes affecting this area and its contracts.
---

# Baseline ui

Resolve all paths from the repository root. Start with `.agents/skills/baseline-base/SKILL.md` if not already read.

## Load only this context

Start in `ui/src`. Read the task-relevant files from: ui/src/App.svelte, ui/src/lib/api.ts, ui/src/lib/format.ts, ui/package.json. Follow imports only as needed.

## Implement

Read only the affected route and its imported charts/components. Fetch through lib/api.ts; charts accept typed props and wrap charts/EChart.svelte. Never calculate domain metrics here. Convert display units here. Lazy-load echarts-gl and retain a 2D equivalent. Update mock.ts when API shape changes. Regenerate bindings with just bindings from Rust; never hand-edit generated bindings.

## Cross boundaries deliberately

Inspect crates/service/src/dashboard.rs, app/src/commands.rs only when the task changes that contract; load the corresponding sibling skill before editing another area. Search for callers of changed public symbols instead of reading entire crates.

## Verify

Run `cd ui && npm run check && npm test && npm run fmt:check` from the repository root. Add focused behavioral coverage where behavior changes. Run `just check` before completion when the environment supports it; report checks that could not run. Update this guide when paths or contracts change.
