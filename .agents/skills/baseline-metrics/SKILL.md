---
name: baseline-metrics
description: Work on Baseline metrics features in crates/core/src/metrics; use for changes affecting this area and its contracts.
---

# Baseline metrics

Resolve all paths from the repository root. Start with `.agents/skills/baseline-base/SKILL.md` if not already read.

## Load only this context

Start in `crates/core/src/metrics`. Read the task-relevant files from: crates/core/src/model.rs, crates/core/src/aggregate.rs, crates/core/src/zones.rs, docs/metrics.md. Follow imports only as needed.

## Implement

Keep calculations pure and internal units in metres, seconds, kJ, bpm and kg. Add hand-computed expectations for boundaries and missing data. Never sum a daily metric across providers; select by precedence.

## Cross boundaries deliberately

Inspect crates/service/src/dashboard.rs only when the task changes that contract; load the corresponding sibling skill before editing another area. Search for callers of changed public symbols instead of reading entire crates.

## Verify

Run `cargo test -p baseline-core` from the repository root. Add focused behavioral coverage where behavior changes. Run `just check` before completion when the environment supports it; report checks that could not run. Update this guide when paths or contracts change.
