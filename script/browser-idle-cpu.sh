#!/usr/bin/env bash
# Measure the browser pool's idle CPU cost (ADR gate: idle pool CPU ~= 0).
#
# Opens one pooled browser via a running miao engine's browser_use tool, lets
# it idle for the settle window, then sums the CPU time consumed by the pool's
# Chrome processes across the window. Passes when each process burned less
# than 1 second of CPU while idle.
#
# Usage: script/browser-idle-cpu.sh [settle_seconds]
# Requires: MIAO_BIN (default ~/.miao/bin/miao), a Chrome/Chromium/Edge, and
# a workspace with write access for the browser profile.
set -euo pipefail

settle="${1:-30}"
miao_bin="${MIAO_BIN:-$HOME/.miao/bin/miao}"
workspace="${MIAO_BROWSER_WORKSPACE:-$PWD}"
export MIAO_BROWSER_USE=1

echo "opening a pooled browser on $workspace (settle ${settle}s after)..."
"$miao_bin" run >/dev/null 2>&1 <<EOF || true
use the browser_use tool with action "open" and url "https://example.com/" in this workspace, then finish
EOF

# Collect the pool's chrome pids (headless instances under the workspace
# profile directory) and sample their CPU twice across the settle window.
pids() {
  pgrep -f "user-data-dir=$workspace/.miao/browser-profile" || true
}

before=$(pids | while read -r pid; do ps -o cputime= -p "$pid" 2>/dev/null; done | awk -F'[:.]' '{ s += ($1*3600 + $2*60 + $3) } END { print s+0 }')
sleep "$settle"
after=$(pids | while read -r pid; do ps -o cputime= -p "$pid" 2>/dev/null; done | awk -F'[:.]' '{ s += ($1*3600 + $2*60 + $3) } END { print s+0 }')
count=$(pids | wc -l | tr -d ' ')

delta=$((after - before))
echo "idle chrome processes: $count"
echo "cpu consumed while idle: ${delta}s over ${settle}s"
if [ "$delta" -lt 1 ]; then
  echo "IDLE_CPU_OK"
else
  echo "IDLE_CPU_FAIL ($delta s CPU while idle)"
  exit 1
fi
