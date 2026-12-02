## What
<!-- Summary of the change -->

## Why

## Checklist
- [ ] `just check` green locally
- [ ] Pure logic is in `crates/core` with unit tests (hand-computed values for metrics)
- [ ] Parsers have `insta` snapshots over scrubbed real fixtures
- [ ] No secrets / unscrubbed health data / live API calls in tests
- [ ] Docs updated (`docs/*`, CLAUDE.md)
- [ ] Screenshot attached for UI changes
- [ ] Migration added + `just sqlx-prepare` run (if SQL changed)
