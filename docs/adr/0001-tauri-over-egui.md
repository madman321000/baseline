# ADR 0001 — Tauri 2 (+ system WKWebView) over egui

**Status:** accepted · 2026-12-02

## Context
The dashboard is the product. It needs polished, animated 2D charts and a few 3D hero charts (surface,
scatter3D, bar3D), plus a small memory footprint (< ~40 MB idle for the Rust process, < ~200 MB total).

## Options
- **egui/eframe**: one process, tiny binary. Charts mean `egui_plot` (2D only, basic styling), and 3D would need
  custom wgpu work. Getting it to look good costs a lot of UI work.
- **Tauri 2**: Rust core + the OS webview (WKWebView on macOS, no bundled Chromium). Gives us ECharts and echarts-gl
  for mature, good-looking 2D/3D charts. The webview process costs roughly 60–120 MB, but that is shared OS code.
- **Electron**: bundles Chromium, which is far too heavy for the memory budget.

## Decision
Tauri 2. The Rust side owns all logic and data; the webview is a thin view layer that calls typed commands.

## Consequences
- Two languages in the repo. The UI is kept dumb: it never computes metrics, and its types are generated from Rust (ts-rs).
- echarts-gl is lazy-loaded only on screens that use it, so the base bundle stays small.
- The macOS-only scope lets us rely on WKWebView behaviour (Safari 15+ JS target).
