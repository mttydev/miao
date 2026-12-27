import { describe, expect, test } from "bun:test"
import {
  evaluateBudgetRegressions,
  renderBenchmarkMarkdown,
  summarizeSamples,
  type NativeBenchReport,
} from "../../../script/bench-native-lib"

describe("bench-native-lib", () => {
  test("computes accurate min, p50, p95, max, and mean latency summaries", () => {
    const summary = summarizeSamples([12.4, 8.1, 9.5, 10.2, 22.8, 9.0, 11.1, 8.9, 10.0, 9.8])
    expect(summary.runs).toBe(10)
    expect(summary.minMs).toBe(8.1)
    expect(summary.maxMs).toBe(22.8)
    expect(summary.p50Ms).toBe(9.8)
    expect(summary.p95Ms).toBe(22.8)
    expect(summary.meanMs).toBe(11.18)
  })

  test("enforces 10% regression gate and renders clean Markdown report", () => {
    const report: NativeBenchReport = {
      generatedAt: "2026-12-27T12:00:00.000Z",
      platform: "darwin",
      arch: "arm64",
      cpus: 10,
      totalMemGb: 32,
      binaryPath: "/usr/local/bin/miao",
      binaryVersion: "miao 0.5.53",
      binarySizeMb: 44.2,
      coldStart: { runs: 10, minMs: 6.2, p50Ms: 8.5, p95Ms: 11.4, maxMs: 12.1, meanMs: 8.9 },
      footprints: [
        { label: "MiaoDesktop", processCount: 4, rssMb: 116 },
        { label: "ElectronApp", processCount: 9, rssMb: 680 },
      ],
    }

    expect(
      evaluateBudgetRegressions(report, { coldStartP50Ms: 8.0, binarySizeMb: 42.0, desktopRssMb: 112 }, 10).ok,
    ).toBe(true)

    const failed = evaluateBudgetRegressions(
      report,
      { coldStartP50Ms: 6.0, binarySizeMb: 42.0, desktopRssMb: 90 },
      10,
    )
    expect(failed.ok).toBe(false)
    expect(failed.regressions.map((r) => r.metric)).toEqual(["coldStartP50Ms", "desktopRssMb"])

    const md = renderBenchmarkMarkdown(report)
    expect(md).toContain("miao Native Benchmark Report")
    expect(md).toContain("**8.5 ms**")
    expect(md).toContain("**116 MB** (4 proc)")
    expect(md).toContain("**680 MB** (9 proc)")
  })
})
