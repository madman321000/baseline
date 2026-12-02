#!/usr/bin/env bash
# Stop hook: run the fast gate. On failure, exit 2 so Claude sees the errors and keeps working.
set -uo pipefail
input=$(cat || true)
# Never block twice in a row: if this stop was already caused by a Stop-hook failure, let it go.
if printf '%s' "$input" | grep -q '"stop_hook_active"[[:space:]]*:[[:space:]]*true'; then
  exit 0
fi
cd "${CLAUDE_PROJECT_DIR:-$(git rev-parse --show-toplevel)}" || exit 0
command -v just >/dev/null || { echo "check-fast skipped: just not installed" >&2; exit 0; }
# Skip if the working tree matches HEAD (pure Q&A turns).
if git rev-parse -q --verify HEAD >/dev/null && git diff --quiet HEAD -- . && [ -z "$(git ls-files --others --exclude-standard)" ]; then
  exit 0
fi
out=$(just check-fast 2>&1)
status=$?
if [ $status -ne 0 ]; then
  echo "just check-fast failed — fix before finishing:" >&2
  # Show the first errors (clippy's first error is the useful one), then the tail.
  { echo "$out" | grep -nE '^(error|warning)' -A6 | head -60; echo "…"; echo "$out" | tail -15; } >&2
  exit 2
fi
exit 0
