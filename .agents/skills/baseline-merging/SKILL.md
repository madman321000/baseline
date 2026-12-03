---
name: baseline-merging
description: Work on Baseline merging features in crates/core/src/dedup; use for changes affecting this area and its contracts.
---

# Baseline merging

Resolve all paths from the repository root. Start with `.agents/skills/baseline-base/SKILL.md` if not already read.

## Load only this context

Start in `crates/core/src/dedup`. Read the task-relevant files from: crates/core/src/dedup.rs, crates/store/src/merge.rs, crates/store/src/merge/tests.rs, docs/dedup.md. Follow imports only as needed.

## Implement

Preserve raw rows and activity links. Never automatically overwrite user_locked canonical records. Exercise merge, split, reset, source precedence, repeated ingestion and ambiguous matches.

## Cross boundaries deliberately

Inspect ui/src/routes/Activities.svelte only when the task changes that contract; load the corresponding sibling skill before editing another area. Search for callers of changed public symbols instead of reading entire crates.

## Verify

Run `cargo test -p baseline-core && cargo test -p baseline-store` from the repository root. Add focused behavioral coverage where behavior changes. Run `just check` before completion when the environment supports it; report checks that could not run. Update this guide when paths or contracts change.
