#!/usr/bin/env bash
# Measure Baseline's memory on macOS: resident size (RSS) of the app process and its WebKit helpers.
# Usage: open Baseline, let it settle (or sync), then run: scripts/measure-memory.sh [seconds]
set -euo pipefail
secs="${1:-60}"
[[ "$secs" =~ ^[0-9]+$ ]] && [ "$secs" -ge 5 ] || { echo "Usage: $0 [seconds >= 5]" >&2; exit 2; }
pid="$(pgrep -x Baseline || pgrep -f 'Baseline.app/Contents/MacOS' | head -1 || true)"
[ -n "$pid" ] || { echo "Baseline is not running" >&2; exit 1; }
echo "Sampling every 5 s for ${secs} s (pid ${pid})…"
max_app=0; max_total=0; n=0; sum_app=0
end=$((SECONDS + secs))
while [ $SECONDS -lt $end ]; do
  app_kb="$(ps -o rss= -p "$pid" | tr -d ' ' || true)"
  [ -n "$app_kb" ] || { echo "Baseline exited after ${n} samples" >&2; break; }
  # WebKit content/networking processes spawned for the window.
  web_kb="$(ps -axo rss=,command= | awk '/com\.apple\.WebKit\.(WebContent|Networking|GPU)/ && !/awk/ {s+=$1} END {print s+0}')"
  total=$((app_kb + web_kb))
  (( app_kb > max_app )) && max_app=$app_kb
  (( total > max_total )) && max_total=$total
  sum_app=$((sum_app + app_kb)); n=$((n + 1))
  sleep 5
done
[ "$n" -gt 0 ] || exit 1
printf 'App process RSS: avg %.1f MB, max %.1f MB\n' "$(echo "$sum_app / $n / 1024" | bc -l)" "$(echo "$max_app / 1024" | bc -l)"
printf 'App + WebKit helpers: max %.1f MB (helpers include all WebKit views on the Mac)\n' "$(echo "$max_total / 1024" | bc -l)"
echo "Targets: < ~40 MB app idle (window closed, tray only), < ~200 MB total with the window open."
