---
description: Scaffold a new metric from core to chart
argument-hint: <metric_name> <one-line definition>
---
Add the metric `$ARGUMENTS`. Follow the "Add a metric" recipe in CLAUDE.md:

1. `crates/core/src/metrics/<name>.rs`: a pure function over plain structs. No I/O. Export it from `metrics/mod.rs`.
2. Unit tests with **hand-computed** expected values. Show the arithmetic in a comment. Cover the edge cases:
   empty input, missing HR, a single day, and DST/timezone boundaries if day bucketing is involved.
3. Add a section to `docs/metrics.md` with the definition, formula, inputs, reference/citation and edge cases.
4. Return it from a Tauri command in `app/src/commands.rs`. Put the DTO in `core` with `#[cfg_attr(feature = "ts", derive(ts_rs::TS))]`
   and run `just bindings`.
5. Add a typed wrapper in `ui/src/lib/api.ts` and a chart stub in `ui/src/charts/`, then place it on a screen.
6. Run `just check` until green.
