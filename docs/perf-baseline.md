# Performance baseline

Public, reproducible performance baselines for the miao dual-flagship plan (Sprint 0). Competitor columns (T3 Code, Orca) are measured on the same machine with the same method before comparison; until then they are recorded as pending, not estimated.

## Method

- `script/perf-baseline.sh` measures CLI cold start and desktop idle RSS on one machine; run it before and after any change that can move startup or memory.
- Installer sizes come from published release assets (`gh release view`), so they are exact bytes rather than a local build.
- Cold start of the desktop app (launch to first rendered frame) is not yet measured here; wiring that into CI needs a stable screenshot/DTrace probe and is tracked as follow-up work.
- CI regression gates (cold start, idle RSS, installer size drift) attach to the same script once two consecutive milestones have stable numbers.

## miao measured baselines

Machine: Apple Silicon (`arm64`), macOS 26.5.2, 2026-12-27, release build v0.5.52 installed from GitHub releases.

| Metric | Value | Source |
| --- | --- | --- |
| CLI cold start (`miao --version`) | < 10 ms | `script/perf-baseline.sh` (`/usr/bin/time`, 3 runs) |
| Desktop idle RSS (all processes) | ~116 MB | `script/perf-baseline.sh --desktop` (Tauri main 87 MB + sidecar engine 19 MB + launcher 5 MB + helper 6 MB) |
| Installer: macOS arm64 DMG | 91.6 MB | v0.5.52 release assets |
| Installer: macOS x64 DMG | 100.2 MB | v0.5.52 release assets |
| Installer: macOS arm64 CLI zip | 64.1 MB | v0.5.52 release assets |
| Installer: Windows x64 setup | 70.4 MB | v0.5.52 release assets |
| Installer: Linux x64 tar.gz | 80.5 MB | v0.5.52 release assets |
| Installer: Android APK | 12.9 MB | v0.5.52 release assets |

## Comparison targets (pending same-machine measurement)

| Metric | miao | T3 Code (Electron) | Orca (native) |
| --- | --- | --- | --- |
| Cold start (desktop) | pending | pending | pending |
| Idle RSS (desktop) | ~116 MB | pending | pending |
| Installer size | see above | pending | pending |
| Session cold-open wire bytes | pending | pending | pending |

Wire-byte measurement needs the engine protocol trace on a fresh session open (`Request`/`Event` frames over the first minute); add it to the script when the protocol-side counter lands.

## Regression gates

Once baselines repeat across two milestones, CI fails a change that moves any tracked metric by more than 10% without an explicit baseline update in the same PR. The gate compares the script's output against `docs/perf-baseline.md` as committed on `main`.

## Cross-platform benchmark harness (`script/bench-native.ts`)

For reproducible Windows, macOS, and Linux runs with sub-millisecond percentiles (`min`/`p50`/`p95`/`mean`), same-machine process RSS comparisons, and automated `--budget` regression checking:

```bash
bun script/bench-native.ts --runs 10 --markdown
bun script/bench-native.ts --runs 10 --compare Code --json
bun script/bench-native.ts --budget perf-budget.json --max-drift 10
```
