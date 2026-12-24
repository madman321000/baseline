# Baseline task runner. `just --list` for everything.
set shell := ["bash", "-euo", "pipefail", "-c"]

root := justfile_directory()

default:
    @just --list

# One-time setup: check tools, install UI deps, build the UI once.
setup:
    @command -v cargo-nextest >/dev/null || (echo "missing: cargo install cargo-nextest --locked" && false)
    @cargo tauri --version >/dev/null 2>&1 || (echo "missing: cargo install tauri-cli --version '^2' --locked" && false)
    @command -v sqlx >/dev/null || echo "note: sqlx-cli not found (only needed for just sqlx-prepare / just migration)"
    cd ui && npm ci
    cd ui && npm run build
    @echo "setup done — run 'just dev'"

# Run the app with hot-reloading UI.
dev:
    cd app && cargo tauri dev

# Build the release .app and .dmg (macOS).
bundle:
    cd app && cargo tauri build

# Full quality gate (what CI runs).
check: fmt-check ui-dist clippy core-purity test ui-check

# Small Linux-friendly gate that CI runs. Builds and the full gate stay local: run `just check`.
ci: core-purity
    cargo fmt --all -- --check
    cargo clippy -p baseline-core --all-targets -- -D warnings
    cargo test -p baseline-core
    python3 -I scripts/test_scrub_fixtures.py

# Fast gate used by the Claude Code Stop hook: fmt + clippy + core tests.
check-fast: fmt-check ui-dist clippy
    cargo nextest run -p baseline-core --no-tests=pass

test: ui-dist
    cargo nextest run --workspace --no-tests=pass
    python3 -I scripts/test_scrub_fixtures.py
    cd ui && npx --no-install vitest run

clippy:
    cargo clippy --workspace --all-targets -- -D warnings
    cargo clippy -p baseline-core --all-targets --features ts -- -D warnings

# Enforce the core rule: no async/I/O/platform crates in baseline-core's dependency tree.
core-purity:
    @! cargo tree -p baseline-core -e normal --all-features --target all --prefix none | grep -E '^(tokio|reqwest|sqlx|tauri|hyper|mio|axum|keyring) ' \
        || (echo "baseline-core must not depend on async/I/O crates" && false)

fmt:
    cargo fmt --all
    cd ui && npx --no-install prettier --write .

fmt-check:
    cargo fmt --all -- --check
    cd ui && npx --no-install prettier --check .

ui-check:
    cd ui && npx --no-install svelte-check --tsconfig ./tsconfig.json --fail-on-warnings

# Tauri's generate_context! needs ui/dist to exist at compile time.
ui-dist:
    @[ -d ui/dist ] || (cd ui && npm run build)

# Regenerate TypeScript bindings from Rust types (ts-rs).
bindings:
    cargo test -p baseline-core --features ts export_bindings --quiet
    cargo test -p baseline-service --features ts export_bindings --quiet
    cargo test -p baseline-app --features ts export_bindings --quiet

# Regenerate the offline sqlx query cache (.sqlx/) after changing a query or migration.
sqlx-prepare:
    mkdir -p "{{root}}/target"
    rm -f "{{root}}/target/sqlx-prepare.db"
    DATABASE_URL="sqlite://{{root}}/target/sqlx-prepare.db?mode=rwc" sqlx migrate run --source crates/store/migrations
    SQLX_OFFLINE=false DATABASE_URL="sqlite://{{root}}/target/sqlx-prepare.db" cargo sqlx prepare --workspace -- --all-targets

# Create a new migration: just migration add_foo
migration name:
    sqlx migrate add -r --source crates/store/migrations {{name}}

# Scrub PII from raw captured payloads: fixtures/**/<name>.raw.json -> <name>.json
fixtures-scrub:
    python3 -I scripts/test_scrub_fixtures.py
    python3 -I scripts/scrub_fixtures.py fixtures

# Run the app against a throwaway data dir (BASELINE_DATA_DIR) instead of ~/Library/Application Support.
dev-sandbox:
    mkdir -p dev-data
    cd app && BASELINE_DATA_DIR="{{root}}/dev-data" cargo tauri dev

# Delete the sandbox data dir used by dev-sandbox.
reset-dev-data:
    rm -rf dev-data
