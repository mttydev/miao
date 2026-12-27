#!/usr/bin/env bun
/**
 * Cross-platform reproducible native performance benchmark harness for miao.
 *
 * Works identically on Windows, macOS, and Linux with sub-millisecond timing,
 * live process-tree RSS comparison (optional `--compare <processName>`),
 * JSON/Markdown output, and a `--budget <file>` CI regression gate.
 *
 * Usage:
 *   bun script/bench-native.ts [--runs 10] [--bin /path/to/miao] [--compare Code]
 *                              [--json] [--markdown] [--budget baseline.json] [--max-drift 10]
 */

import os from "node:os"
import path from "node:path"
import {
  evaluateBudgetRegressions,
  renderBenchmarkMarkdown,
  summarizeSamples,
  type BenchBudget,
  type NativeBenchReport,
  type ProcessFootprint,
} from "./bench-native-lib"

function parseArgs(argv: string[]) {
  let runs = 10
  let binPath = process.env.MIAO_BIN ?? ""
  const compare: string[] = []
  let format: "markdown" | "json" = "markdown"
  let budgetPath = ""
  let maxDrift = 10

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i]
    if (arg === "--runs" && argv[i + 1]) {
      runs = Math.max(1, Math.min(100, Number(argv[++i]) || 10))
    } else if (arg === "--bin" && argv[i + 1]) {
      binPath = argv[++i]
    } else if (arg === "--compare" && argv[i + 1]) {
      compare.push(argv[++i])
    } else if (arg === "--json") {
      format = "json"
    } else if (arg === "--markdown") {
      format = "markdown"
    } else if (arg === "--budget" && argv[i + 1]) {
      budgetPath = argv[++i]
    } else if (arg === "--max-drift" && argv[i + 1]) {
      maxDrift = Math.max(0, Number(argv[++i]) || 10)
    } else if (arg === "--help" || arg === "-h") {
      console.log(
        "Usage: bun script/bench-native.ts [--runs 10] [--bin <path>] [--compare <proc>] [--json|--markdown] [--budget <file>] [--max-drift 10]",
      )
      process.exit(0)
    }
  }
  return { runs, binPath, compare, format, budgetPath, maxDrift }
}

function resolveBinary(explicit: string): string {
  if (explicit) return explicit
  const home = os.homedir()
  const candidates =
    process.platform === "win32"
      ? [path.join(home, ".miao", "bin", "miao.exe"), Bun.which("miao") ?? ""]
      : [path.join(home, ".miao", "bin", "miao"), Bun.which("miao") ?? ""]
  for (const candidate of candidates) {
    if (candidate && Bun.file(candidate).size > 0) return candidate
  }
  throw new Error("Could not find `miao` binary; pass --bin /path/to/miao or set MIAO_BIN")
}

function measureRss(pattern: string): ProcessFootprint {
  if (process.platform === "win32") {
    const safe = pattern.replace(/[^a-zA-Z0-9._-]/g, "")
    const proc = Bun.spawnSync([
      "powershell",
      "-NoProfile",
      "-Command",
      `$p = Get-Process | Where-Object { $_.ProcessName -like '*${safe}*' }; $sum = ($p | Measure-Object WorkingSet64 -Sum).Sum; Write-Output "$($p.Count) $([int]($sum / 1MB))"`,
    ])
    const parts = new TextDecoder().decode(proc.stdout).trim().split(/\s+/)
    return {
      label: pattern,
      processCount: Number(parts[0]) || 0,
      rssMb: Number(parts[1]) || 0,
    }
  }

  const proc = Bun.spawnSync(["ps", "-eo", "rss=,comm="])
  const lines = new TextDecoder().decode(proc.stdout).split(/\r?\n/)
  const needle = pattern.toLowerCase()
  let count = 0
  let totalKb = 0
  for (const line of lines) {
    const match = line.trim().match(/^(\d+)\s+(.+)$/)
    if (!match) continue
    if (match[2].toLowerCase().includes(needle)) {
      count += 1
      totalKb += Number(match[1]) || 0
    }
  }
  return {
    label: pattern,
    processCount: count,
    rssMb: Math.round((totalKb / 1024) * 10) / 10,
  }
}

async function main() {
  const opts = parseArgs(process.argv.slice(2))
  const binaryPath = resolveBinary(opts.binPath)
  const binarySizeMb = Math.round((Bun.file(binaryPath).size / (1024 * 1024)) * 100) / 100

  let binaryVersion = "unknown"
  const samples: number[] = []
  for (let i = 0; i < opts.runs; i++) {
    const t0 = Bun.nanoseconds()
    const res = Bun.spawnSync([binaryPath, "--version"], { stdout: "pipe", stderr: "pipe" })
    const elapsedMs = (Bun.nanoseconds() - t0) / 1_000_000
    if (res.exitCode !== 0) {
      throw new Error(`Binary exited with code ${res.exitCode}: ${new TextDecoder().decode(res.stderr)}`)
    }
    if (i === 0) binaryVersion = new TextDecoder().decode(res.stdout).trim()
    samples.push(elapsedMs)
  }

  const footprints: ProcessFootprint[] = [measureRss("MiaoDesktop")]
  for (const target of opts.compare) {
    footprints.push(measureRss(target))
  }

  const report: NativeBenchReport = {
    generatedAt: new Date().toISOString(),
    platform: process.platform,
    arch: process.arch,
    cpus: os.cpus().length,
    totalMemGb: Math.round((os.totalmem() / (1024 ** 3)) * 10) / 10,
    binaryPath,
    binaryVersion,
    binarySizeMb,
    coldStart: summarizeSamples(samples),
    footprints,
  }

  if (opts.format === "json") {
    console.log(JSON.stringify(report, null, 2))
  } else {
    console.log(renderBenchmarkMarkdown(report))
  }

  if (opts.budgetPath) {
    const budget = (await Bun.file(opts.budgetPath).json()) as BenchBudget
    const gate = evaluateBudgetRegressions(report, budget, opts.maxDrift)
    if (!gate.ok) {
      console.error("\nPerformance budget regressions detected:")
      for (const reg of gate.regressions) {
        console.error(
          `- ${reg.metric}: ${reg.current} vs baseline ${reg.baseline} (+${reg.driftPct}% > ${opts.maxDrift}%)`,
        )
      }
      process.exit(1)
    }
  }
}

await main()
