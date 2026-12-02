# Baseline

A macOS-only, local-first training dashboard. It pulls **Strava** and **WHOOP**, receives **Apple Health**
(including MacroFactor nutrition) from **Health Auto Export**, merges duplicate sessions, and shows load, readiness, fuel,
running paces and HR zones. All data stays on your Mac.

> Status: under construction (milestone M0). The full setup guide lands with M8.

## Prerequisites (once)

```bash
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
brew install just node@22
cargo install tauri-cli --version "^2" --locked
cargo install cargo-nextest --locked
cargo install sqlx-cli --version "^0.9" --no-default-features --features sqlite,rustls --locked   # only for migrations
```

Rust 1.92 or newer.

## Quick start (dev)

```bash
just setup   # checks tools, npm ci, builds the UI once
just dev     # app with hot-reloading UI
```

See [CLAUDE.md](CLAUDE.md) for the architecture and the commands.
