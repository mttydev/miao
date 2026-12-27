/**
 * Pure statistical, regression-gate, and Markdown report helpers for
 * `script/bench-native.ts` (cross-platform anti-Electron reproducible benchmarks).
 */

export type LatencySummary = {
  runs: number
  minMs: number
  p50Ms: number
  p95Ms: number
  maxMs: number
  meanMs: number
}

export type ProcessFootprint = {
  label: string
  processCount: number
  rssMb: number
}

export type NativeBenchReport = {
  generatedAt: string
  platform: string
  arch: string
  cpus: number
  totalMemGb: number
  binaryPath: string
  binaryVersion: string
  binarySizeMb: number
  coldStart: LatencySummary
  footprints: ProcessFootprint[]
}

export type BenchBudget = {
  coldStartP50Ms?: number
  binarySizeMb?: number
  desktopRssMb?: number
}

export type BudgetRegression = {
  metric: string
  baseline: number
  current: number
  driftPct: number
}

function round2(value: number): number {
  return Math.round(value * 100) / 100
}

function percentile(sorted: number[], p: number): number {
  if (sorted.length === 0) return 0
  const idx = Math.min(sorted.length - 1, Math.max(0, Math.ceil((p / 100) * sorted.length) - 1))
  return sorted[idx]
}

export function summarizeSamples(samples: number[]): LatencySummary {
  const valid = samples.filter((v) => Number.isFinite(v) && v >= 0).sort((a, b) => a - b)
  if (valid.length === 0) {
    return { runs: 0, minMs: 0, p50Ms: 0, p95Ms: 0, maxMs: 0, meanMs: 0 }
  }
  const sum = valid.reduce((acc, v) => acc + v, 0)
  return {
    runs: valid.length,
    minMs: round2(valid[0]),
    p50Ms: round2(percentile(valid, 50)),
    p95Ms: round2(percentile(valid, 95)),
    maxMs: round2(valid[valid.length - 1]),
    meanMs: round2(sum / valid.length),
  }
}

export function evaluateBudgetRegressions(
  report: NativeBenchReport,
  budget: BenchBudget,
  maxDriftPct = 10,
): { ok: boolean; regressions: BudgetRegression[] } {
  const regressions: BudgetRegression[] = []
  const check = (metric: string, baseline: number | undefined, current: number | undefined) => {
    if (baseline === undefined || baseline <= 0 || current === undefined) return
    const driftPct = round2(((current - baseline) / baseline) * 100)
    if (driftPct > maxDriftPct) {
      regressions.push({ metric, baseline, current: round2(current), driftPct })
    }
  }

  check("coldStartP50Ms", budget.coldStartP50Ms, report.coldStart.p50Ms)
  check("binarySizeMb", budget.binarySizeMb, report.binarySizeMb)
  const miaoFootprint = report.footprints.find((f) => f.label.toLowerCase().includes("miao"))
  if (miaoFootprint && miaoFootprint.processCount > 0) {
    check("desktopRssMb", budget.desktopRssMb, miaoFootprint.rssMb)
  }

  return { ok: regressions.length === 0, regressions }
}

export function renderBenchmarkMarkdown(report: NativeBenchReport): string {
  const lines = [
    `### miao Native Benchmark Report`,
    ``,
    `- **Host**: \`${report.platform}/${report.arch}\` · ${report.cpus} vCPU · ${report.totalMemGb} GB RAM`,
    `- **Binary**: \`${report.binaryVersion}\` (${report.binarySizeMb} MB)`,
    `- **Recorded**: ${report.generatedAt}`,
    ``,
    `| Metric | Value |`,
    `| --- | --- |`,
    `| CLI Cold Start (min / p50 / p95 / mean, ${report.coldStart.runs} runs) | ${report.coldStart.minMs} ms / **${report.coldStart.p50Ms} ms** / ${report.coldStart.p95Ms} ms / ${report.coldStart.meanMs} ms |`,
    `| Native Binary Size | ${report.binarySizeMb} MB |`,
  ]

  for (const fp of report.footprints) {
    lines.push(
      `| Process RSS (${fp.label}) | ${fp.processCount > 0 ? `**${fp.rssMb} MB** (${fp.processCount} proc)` : "not running"} |`,
    )
  }

  return lines.join("\n")
}
