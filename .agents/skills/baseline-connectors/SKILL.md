---
name: baseline-connectors
description: Work on Baseline connectors features in crates/connectors; use for changes affecting this area and its contracts.
---

# Baseline connectors

Resolve all paths from the repository root. Start with `.agents/skills/baseline-base/SKILL.md` if not already read.

## Load only this context

Start in `crates/connectors`. Read the task-relevant files from: crates/connectors/src/lib.rs, crates/connectors/src/oauth.rs, docs/sources.md. Follow imports only as needed.

## Implement

Read only the requested provider folder (strava/, whoop/, hae/) initially. Keep parsing pure; use provider tests and scrubbed fixtures. Test HTTP with wiremock, never live APIs. Return paused_until for rate limits rather than sleeping. Preserve cursor-resume and re-ingestion behavior. WHOOP uses v2 pagination and offline refresh scope; HAE is pushed through crates/server/src/hae.rs. Existing fixtures are synthetic; do not describe them as real captures.

## Cross boundaries deliberately

Inspect crates/service/src/runtime.rs, crates/service/src/scheduler.rs, crates/server/src/hae.rs, crates/server/src/oauth.rs only when the task changes that contract; load the corresponding sibling skill before editing another area. Search for callers of changed public symbols instead of reading entire crates.

## Verify

Run `cargo test -p baseline-connectors` from the repository root. Add focused behavioral coverage where behavior changes. Run `just check` before completion when the environment supports it; report checks that could not run. Update this guide when paths or contracts change.
