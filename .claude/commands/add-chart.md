---
description: Add a chart (2D, optionally with a 3D hero) following UI conventions
argument-hint: <ChartName> <what it shows>
---
Add the chart `$ARGUMENTS` in `ui/src/charts/`.

Conventions:
- Wrap `ui/src/charts/EChart.svelte`. Charts take **typed props** (types from `src/lib/bindings`) and never fetch
  data or compute metrics. Screens fetch via `src/lib/api.ts`.
- Use the theme tokens from `src/charts/theme.ts`: dark, one accent, subtle animation, no chart junk.
- 2D charts are for decisions. A 3D chart (echarts-gl) is a hero visual only. It must:
  - import `echarts-gl` lazily via `loadGl()` from `EChart.svelte`
  - auto-rotate slowly (`viewControl.autoRotate`, speed ≤ 6) and stay draggable
  - have a 2D equivalent next to it or one click away (a toggle)
- Show an empty state when there is no data. Never render a blank canvas.
- Add a vitest for any pure option-building helper (`*.options.ts`).
- Run `just check`. Attach a screenshot to the PR.
