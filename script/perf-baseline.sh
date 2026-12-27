#!/usr/bin/env bash
# Measure miao performance baselines: CLI cold start and (opt-in) desktop idle RSS.
# Usage: script/perf-baseline.sh [--runs N] [--desktop]
set -euo pipefail

runs=5
desktop=0
while [ $# -gt 0 ]; do
  case "$1" in
    --runs) runs="$2"; shift 2 ;;
    --desktop) desktop=1; shift ;;
    *) echo "unknown flag: $1" >&2; exit 2 ;;
  esac
done

miao_bin="${MIAO_BIN:-$HOME/.miao/bin/miao}"
if [ ! -x "$miao_bin" ]; then
  miao_bin="$(command -v miao)"
fi

total_ms=0
min_ms=""
max_ms=""
for _ in $(seq 1 "$runs"); do
  ms=$(/usr/bin/time -p "$miao_bin" --version 2>&1 >/dev/null | awk '/^real/ { printf "%d", ($2 * 1000 + $3 * 1000) }')
  total_ms=$((total_ms + ms))
  if [ -z "$min_ms" ] || [ "$ms" -lt "$min_ms" ]; then min_ms=$ms; fi
  if [ -z "$max_ms" ] || [ "$ms" -gt "$max_ms" ]; then max_ms=$ms; fi
done
mean_ms=$((total_ms / runs))
echo "| CLI cold start (miao --version, $runs runs) | min ${min_ms} ms / mean ${mean_ms} ms / max ${max_ms} ms |"

if [ "$desktop" -eq 1 ]; then
  if pgrep -f "MiaoDesktop.app" >/dev/null 2>&1; then
    echo "desktop already running; measuring the running instance" >&2
  else
    open -a MiaoDesktop
    sleep 20
  fi
  rss_kb=$(ps aux | grep -i "[M]iaoDesktop" | awk '{ s += $6 } END { printf "%d", s }')
  procs=$(ps aux | grep -i "[M]iaoDesktop" | wc -l | tr -d ' ')
  echo "| Desktop idle RSS | $((rss_kb / 1024)) MB across ${procs} processes |"
fi

if command -v gh >/dev/null 2>&1; then
  version="$("$miao_bin" --version | awk '{ print $2 }')"
  echo
  echo "Installer sizes for v${version}:"
  gh release view "v${version}" --json assets --jq '.assets[] | select(.name | endswith(".sha256") | not) | "| Installer: " + .name + " | " + (.size / 1000000 * 10 | floor / 10 | tostring) + " MB |"'
fi
