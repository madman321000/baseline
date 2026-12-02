#!/usr/bin/env bash
# PostToolUse hook: format the file Claude just edited.
# Input: hook JSON on stdin with .tool_input.file_path.
set -euo pipefail
file=$(python3 -c 'import json,sys; print(json.load(sys.stdin).get("tool_input",{}).get("file_path",""))' 2>/dev/null || true)
[ -z "$file" ] && exit 0
root="${CLAUDE_PROJECT_DIR:-$(git rev-parse --show-toplevel)}"
case "$file" in
  "$root"/*) ;;
  *) exit 0 ;;  # never touch files outside the project
esac
case "$file" in
  *.rs)
    rustfmt --edition 2021 --config-path "$root/rustfmt.toml" "$file" 2>/dev/null || true ;;
  "$root"/ui/*.svelte|"$root"/ui/*.ts|"$root"/ui/*.css|"$root"/ui/*.json|"$root"/ui/*.js)
    (cd "$root/ui" && npx --no-install prettier --write "$file" >/dev/null 2>&1) || true ;;
esac
exit 0
