---
name: baseline-storage
description: Work on Baseline storage features in crates/store; use for changes affecting this area and its contracts.
---

# Baseline storage

Resolve all paths from the repository root. Start with `.agents/skills/baseline-base/SKILL.md` if not already read.

## Load only this context

Start in `crates/store`. Read the task-relevant files from: crates/store/src/lib.rs, crates/store/src/raw.rs, crates/store/src/canonical.rs, crates/store/src/daily.rs, crates/store/src/kv.rs. Follow imports only as needed.

## Implement

Use natural-key idempotent upserts. Preserve raw data and user locks. Store UTC timestamps; use configured timezone for day buckets. Add reversible migrations with just migration <name>; run just sqlx-prepare after query/schema changes and include .sqlx updates.

## Cross boundaries deliberately

Inspect crates/service/src/dashboard.rs only when the task changes that contract; load the corresponding sibling skill before editing another area. Search for callers of changed public symbols instead of reading entire crates.

## Verify

Run `cargo test -p baseline-store` from the repository root. Add focused behavioral coverage where behavior changes. Run `just check` before completion when the environment supports it; report checks that could not run. Update this guide when paths or contracts change.
