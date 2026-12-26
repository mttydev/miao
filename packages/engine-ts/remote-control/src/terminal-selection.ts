import { readFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"

export type SelectionAgentOption = {
  readonly id: string
  readonly label?: string
  readonly description?: string
}

export type SelectionModelOption = {
  readonly id: string
  readonly providerID: string
  readonly name: string
  readonly variants: ReadonlyArray<{ readonly id: string }>
}

export type SelectionRuntimeInfo = {
  readonly id: string
  readonly name: string
  readonly kind: "miao" | "terminal"
  readonly modeLabel?: string
  readonly modeDescription?: string
}

export type SelectionCurrentInfo = {
  readonly agent?: string
  readonly modelID?: string
  readonly modelName?: string
  readonly providerID?: string
  readonly variant?: string
}

export type SessionSelectionPayload = {
  readonly agents: ReadonlyArray<SelectionAgentOption>
  readonly models: ReadonlyArray<SelectionModelOption>
  readonly runtime: SelectionRuntimeInfo
  readonly current?: SelectionCurrentInfo
}

export type AgyModelCatalogEntry = SelectionModelOption & {
  readonly variantSlugs: Readonly<Record<string, string>>
  readonly defaultSlug: string
}

const EFFORT_ORDER = ["low", "medium", "high", "xhigh", "max"] as const
const EFFORT_SET = new Set<string>(EFFORT_ORDER)
const AGY_MODE_SET = new Set<string>(["skip-permissions", "default", "auto", "accept-edits", "plan"])
const ANSI_RE = /\x1b(?:\][^\x07]*(?:\x07|\x1b\\)|\[[0-?]*[ -/]*[@-~]|[@-Z\\-_])/g

const AGY_MODEL_NAME_RE =
  /\b(?:Gemini\s+(?:4\s+)?(?:Neon|Carbon|Hydrogen|Argon|Helium)|Gemini\s+3\.\d+\s+(?:Pro|Flash)|Orchestrator(?:\s*\([^)]+\))?|Claude\s+(?:Opus|Sonnet)\s+5\.5)\b/i

const AGY_AGENTS: readonly SelectionAgentOption[] = [
  {
    id: "skip-permissions",
    label: "skip-permissions · 跳过权限确认",
    description: "自动放行所有文件修改与终端命令（--dangerously-skip-permissions）",
  },
  { id: "auto", label: "auto · 自动模式", description: "自动批准工作区编辑与安全命令" },
  { id: "accept-edits", label: "accept-edits · 自动接受编辑", description: "自动批准文件修改，终端命令仍需确认" },
  { id: "plan", label: "plan · 规划模式", description: "先分析与制定方案，不直接改代码" },
  { id: "default", label: "default · 默认模式", description: "修改文件与执行命令前均询问确认" },
]

const AGY_MODE_DESCRIPTION =
  "skip-permissions：免确认模式（--dangerously-skip-permissions），自动放行全部文件修改与命令。\nauto：自动批准工作区编辑与安全命令。\naccept-edits：自动批准文件修改，命令仍需确认。\nplan：仅分析与规划。\ndefault：编辑和命令均先确认。"

const CLAUDE_MODELS: readonly SelectionModelOption[] = [
  { id: "claude-opus-4-6", providerID: "Claude", name: "Claude Opus 4.6", variants: [] },
  { id: "claude-sonnet-4-6", providerID: "Claude", name: "Claude Sonnet 4.6", variants: [] },
  { id: "claude-haiku-4-5", providerID: "Claude", name: "Claude Haiku 4.5", variants: [] },
  { id: "default", providerID: "Claude", name: "Default (Auto)", variants: [] },
]

const CODEX_MODELS: readonly SelectionModelOption[] = [
  {
    id: "gpt-5.4-codex",
    providerID: "OpenAI",
    name: "gpt-5.4-codex",
    variants: [{ id: "low" }, { id: "medium" }, { id: "high" }, { id: "xhigh" }],
  },
  {
    id: "gpt-5.4",
    providerID: "OpenAI",
    name: "gpt-5.4",
    variants: [{ id: "low" }, { id: "medium" }, { id: "high" }, { id: "xhigh" }],
  },
  {
    id: "gpt-5.3-codex",
    providerID: "OpenAI",
    name: "gpt-5.3-codex",
    variants: [{ id: "low" }, { id: "medium" }, { id: "high" }],
  },
  { id: "o4-mini", providerID: "OpenAI", name: "o4-mini", variants: [] },
  { id: "o3", providerID: "OpenAI", name: "o3", variants: [] },
]

const GEMINI_CLI_MODELS: readonly SelectionModelOption[] = [
  { id: "gemini-2.5-pro", providerID: "Gemini", name: "Gemini 2.5 Pro", variants: [] },
  { id: "gemini-2.5-flash", providerID: "Gemini", name: "Gemini 2.5 Flash", variants: [] },
  { id: "gemini-3-pro", providerID: "Gemini", name: "Gemini 3 Pro", variants: [] },
  { id: "gemini-3-flash", providerID: "Gemini", name: "Gemini 3 Flash", variants: [] },
]

const FALLBACK_AGY_MODELS: readonly AgyModelCatalogEntry[] = [
  {
    id: "gemini-4-neon",
    providerID: "Gemini",
    name: "Gemini 4 Neon",
    variants: [{ id: "low" }, { id: "medium" }, { id: "high" }, { id: "xhigh" }],
    variantSlugs: {
      low: "gemini-4-neon-low",
      medium: "gemini-4-neon-medium",
      high: "gemini-4-neon-high",
      xhigh: "gemini-4-neon-xhigh",
    },
    defaultSlug: "gemini-4-neon-high",
  },
  {
    id: "gemini-4-carbon",
    providerID: "Gemini",
    name: "Gemini 4 Carbon",
    variants: [{ id: "low" }, { id: "medium" }, { id: "high" }],
    variantSlugs: {
      low: "gemini-4-carbon-low",
      medium: "gemini-4-carbon-medium",
      high: "gemini-4-carbon-high",
    },
    defaultSlug: "gemini-4-carbon-high",
  },
  {
    id: "gemini-4-hydrogen",
    providerID: "Gemini",
    name: "Gemini 4 Hydrogen",
    variants: [{ id: "low" }, { id: "medium" }, { id: "high" }, { id: "xhigh" }],
    variantSlugs: {
      low: "gemini-4-hydrogen-low",
      medium: "gemini-4-hydrogen-medium",
      high: "gemini-4-hydrogen-high",
      xhigh: "gemini-4-hydrogen-xhigh",
    },
    defaultSlug: "gemini-4-hydrogen-high",
  },
  {
    id: "gemini-pro-orchestrator-neon",
    providerID: "Orchestrator",
    name: "Orchestrator (Neon)",
    variants: [],
    variantSlugs: {},
    defaultSlug: "gemini-pro-orchestrator-neon",
  },
  {
    id: "claude-opus-5-5",
    providerID: "Claude",
    name: "Claude Opus 5.5",
    variants: [{ id: "low" }, { id: "medium" }, { id: "high" }],
    variantSlugs: {
      low: "claude-opus-5-5-low",
      medium: "claude-opus-5-5-medium",
      high: "claude-opus-5-5-high",
    },
    defaultSlug: "claude-opus-5-5-high",
  },
  {
    id: "claude-sonnet-5-5",
    providerID: "Claude",
    name: "Claude Sonnet 5.5",
    variants: [{ id: "low" }, { id: "medium" }, { id: "high" }],
    variantSlugs: {
      low: "claude-sonnet-5-5-low",
      medium: "claude-sonnet-5-5-medium",
      high: "claude-sonnet-5-5-high",
    },
    defaultSlug: "claude-sonnet-5-5-high",
  },
]

function inferProviderForAgy(slug: string, label: string): string {
  const combined = `${slug} ${label}`.toLowerCase()
  if (combined.includes("orchestrator")) return "Orchestrator"
  if (combined.includes("claude")) return "Claude"
  if (combined.includes("gpt") || combined.includes("openai")) return "OpenAI"
  if (combined.includes("gemini")) return "Gemini"
  return "Antigravity"
}

export function parseAgyModelsOutput(raw: string): AgyModelCatalogEntry[] {
  const cleaned = raw.replace(ANSI_RE, "")
  const lines = cleaned
    .split("\n")
    .map((line) => {
      const parts = line.split("\r")
      return (parts[parts.length - 1] ?? "").trim()
    })
    .filter(Boolean)

  type MutableEntry = {
    id: string
    providerID: string
    name: string
    variantSlugs: Record<string, string>
    defaultSlug: string
  }

  const ordered: MutableEntry[] = []
  const byId = new Map<string, MutableEntry>()

  for (const line of lines) {
    const match = line.match(/^([a-z0-9][a-z0-9._-]{2,80})\s{2,}(.+)$/i)
    if (!match?.[1] || !match[2]) continue
    const slug = match[1].trim()
    const fullLabel = match[2].trim()

    const effortSlugMatch = slug.match(/^(.+)-(low|medium|high|xhigh|max)$/i)
    const effortLabelMatch = fullLabel.match(/^(.+?)\s*\((low|medium|high|xhigh|max)\)$/i)
    const effortFromSlug = effortSlugMatch?.[2]?.toLowerCase()
    const effortFromLabel = effortLabelMatch?.[2]?.toLowerCase()

    if (effortSlugMatch?.[1] && effortFromSlug && effortFromSlug === effortFromLabel) {
      const baseId = effortSlugMatch[1]
      const baseName = effortLabelMatch![1]!.trim()
      let entry = byId.get(baseId)
      if (!entry) {
        entry = {
          id: baseId,
          providerID: inferProviderForAgy(baseId, baseName),
          name: baseName,
          variantSlugs: {},
          defaultSlug: slug,
        }
        byId.set(baseId, entry)
        ordered.push(entry)
      }
      entry.variantSlugs[effortFromSlug] = slug
      if (effortFromSlug === "high") {
        entry.defaultSlug = slug
      } else if (!entry.variantSlugs.high && effortFromSlug === "medium") {
        entry.defaultSlug = slug
      }
      continue
    }

    if (byId.has(slug)) continue
    const standalone: MutableEntry = {
      id: slug,
      providerID: inferProviderForAgy(slug, fullLabel),
      name: fullLabel,
      variantSlugs: {},
      defaultSlug: slug,
    }
    byId.set(slug, standalone)
    ordered.push(standalone)
  }

  return ordered.map((entry) => {
    const variants = EFFORT_ORDER.filter((level) => entry.variantSlugs[level] !== undefined).map((id) => ({ id }))
    return {
      id: entry.id,
      providerID: entry.providerID,
      name: entry.name,
      variants,
      variantSlugs: entry.variantSlugs,
      defaultSlug: entry.defaultSlug,
    }
  })
}

export function parseTerminalStatusLine(plainScreen: string): {
  mode?: string
  modelName?: string
  variant?: string
} {
  const lines = plainScreen
    .replace(ANSI_RE, "")
    .split("\n")
    .map((line) => line.replace(/\s+$/, ""))
    .filter((line) => line.trim().length > 0)
    .slice(-10)

  for (let i = lines.length - 1; i >= 0; i -= 1) {
    const line = lines[i]!
    const trimmed = line.trim()
    if (!trimmed || /^[─━═┄┈\-_]+$/.test(trimmed)) continue

    // Status lines typically put keybind hints on the left and active model/mode on the right.
    const columns = trimmed.split(/\s{2,}/).filter(Boolean)
    const candidate = columns[columns.length - 1] ?? trimmed
    if (
      /^(?:\?\s*for shortcuts|esc to (?:cancel|interrupt|close)|ctrl\+c|shift\+tab|running command|thought for)/i.test(
        candidate,
      )
    ) {
      continue
    }

    const segments = candidate
      .split(/\s*·\s*/)
      .map((seg) => seg.trim())
      .filter(Boolean)

    let mode: string | undefined
    let variant: string | undefined
    const modelParts: string[] = []

    for (const seg of segments) {
      const lower = seg.toLowerCase()
      if (!variant && EFFORT_SET.has(lower)) {
        variant = lower
        continue
      }
      if (!mode && AGY_MODE_SET.has(lower)) {
        mode = lower
        continue
      }
      // Strip Antigravity 1.6+ trailing status badges (e.g. `⚑ 1 needs you`, `alt+[ agents`, `1 task(s)`, `/tasks`).
      if (/^(?:⚑|\d+\s+needs?\s+you\b|alt\+|ctrl\+|\d+\s+tasks?\b|\/tasks$)/i.test(seg)) {
        continue
      }
      modelParts.push(seg)
    }

    const modelText = modelParts.join(" · ").trim()
    const hasShellNoise =
      modelText.length > 60 || /['"`;|&<>]|(?:^|\s)\/\S+|\s-[a-zA-Z]/.test(modelText)
    const looksLikeModel =
      !hasShellNoise &&
      (AGY_MODEL_NAME_RE.test(modelText) ||
        /(?<![./\\-])\b(?:claude|gemini|gpt-|o[134](?:-mini)?|codex|sonnet|opus|haiku|deepseek|qwen|glm-|minimax|kimi)\b/i.test(
          modelText,
        ))

    if (looksLikeModel) {
      return {
        ...(mode ? { mode } : {}),
        modelName: modelText,
        ...(variant ? { variant } : {}),
      }
    }
  }
  return {}
}

export type TerminalRuntimeID = "agy" | "claude" | "codex" | "gemini" | "miao" | "terminal"

const SHELL_PROMPT_LINE_RE =
  /^(?:(?:\([^)]+\)\s*)?[A-Za-z0-9_.-]+@[A-Za-z0-9_.-]+:[^\n]*[$#%]\s*$|\[[^\]]+@[^\]]+\][^\n]*[$#%]\s*$|(?:PS\s+)?[A-Za-z]:\\[^>]*>\s*$)/

const MIAO_TUI_FOOTER_RE =
  /ctrl\+x\s+[bmf]|ctrl\+t\s+variants|tab\s+agents|ctrl\+p\s+commands|隐藏侧栏|模式\s+auto-approve|!\s*auto-approve|给\s*miao\s*的消息|24H\s*·\s*工作区|工作区\s*·|miao-hub/i

export function isAtBareShellPrompt(plainScreen: string): boolean {
  const lines = plainScreen
    .replace(ANSI_RE, "")
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean)
  if (lines.length === 0) return true
  const lastLine = lines[lines.length - 1] ?? ""
  return SHELL_PROMPT_LINE_RE.test(lastLine)
}

function runtimeForID(id: TerminalRuntimeID): { id: TerminalRuntimeID; name: string } {
  switch (id) {
    case "agy":
      return { id: "agy", name: "Antigravity (agy)" }
    case "codex":
      return { id: "codex", name: "Codex" }
    case "claude":
      return { id: "claude", name: "Claude Code" }
    case "gemini":
      return { id: "gemini", name: "Gemini CLI" }
    case "miao":
      return { id: "miao", name: "miao" }
    default:
      return { id: "terminal", name: "终端 Shell" }
  }
}

const CODEX_TUI_CHROME_RE =
  /openai\s+codex|gpt-[56]\.\d+-codex|\bcodex-cli\s+\d+\.\d+|context\s+left\b/i

const CLAUDE_TUI_CHROME_RE =
  /claude\s+code|bypass\s+permissions|shift\+tab\s+to\s+cycle/i

const AGY_TUI_CHROME_RE =
  /antigravity\s+cli|\?\s*all\s+keys\s*·\s*alt\+\[\s*list|alt\+\[\s+agents/i

const AGY_TURN_CHROME_RE =
  /^[○●]\s+(?:Thought for|Ran\b|Read\b|Edit\b|Write\b|Working on\b)/m

/**
 * Decides whether a terminal pane has positive evidence of running Antigravity
 * (`agy`) and may bind a structured `~/.gemini/antigravity-cli/brain` transcript.
 *
 * Bare shells (`D:\>`, `PS ...>`, `user@host:~$ `), running non-agy commands
 * (`npm`, `python`, `cargo`), and other AI CLIs (`codex`, `claude`, `miao`,
 * `gemini`) must return `false` so overlapping error/command text never hijacks
 * a non-agy pane into showing another tab's agy conversation.
 */
export function canPaneBindAgyTranscript(input: {
  title: string
  plainScreen: string
  activeAgent?: string
  isAltScreen?: boolean
  hasAgyProcess?: boolean
}): boolean {
  const cleaned = input.plainScreen.replace(ANSI_RE, "")
  const hasScreenText = cleaned.trim().length > 0
  if (hasScreenText && !input.isAltScreen && isAtBareShellPrompt(cleaned)) {
    return false
  }
  const reported = input.activeAgent?.trim().toLowerCase()
  if (
    reported &&
    reported !== "agy" &&
    (reported === "miao" || reported === "codex" || reported === "claude" || reported === "gemini")
  ) {
    return false
  }
  const nonEmptyLines = cleaned
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean)
  const bottomChunk = nonEmptyLines.slice(-6).join("\n")
  const recentChunk = nonEmptyLines.slice(-20).join("\n")
  const hasAgyChrome = AGY_MODEL_NAME_RE.test(recentChunk) || AGY_TUI_CHROME_RE.test(recentChunk)

  if (MIAO_TUI_FOOTER_RE.test(bottomChunk) || /\bmiao\s+v\d+\.\d+/i.test(recentChunk)) {
    return false
  }
  if (!hasAgyChrome && (CODEX_TUI_CHROME_RE.test(bottomChunk) || CLAUDE_TUI_CHROME_RE.test(bottomChunk))) {
    return false
  }
  if (/gemini\s+cli/i.test(bottomChunk) && !/antigravity/i.test(recentChunk) && !hasAgyChrome) {
    return false
  }

  if (input.hasAgyProcess || reported === "agy" || /\bagy\b|antigravity/i.test(input.title)) {
    return true
  }
  if (hasAgyChrome) return true
  if (
    !CODEX_TUI_CHROME_RE.test(recentChunk) &&
    !CLAUDE_TUI_CHROME_RE.test(recentChunk) &&
    (/^\?\s*for\s+shortcuts\b/im.test(bottomChunk) || /^esc\s+to\s+(?:cancel|interrupt)\b/im.test(bottomChunk))
  ) {
    return true
  }
  if (/\[CURRENT\]\s+\S+.*\d+\s+steps?/i.test(recentChunk)) return true
  if (/^Requesting permission for:\s*$/im.test(recentChunk) && /^Run this command\?/im.test(recentChunk)) {
    return true
  }
  if (AGY_TURN_CHROME_RE.test(recentChunk)) return true
  return false
}

export function detectTerminalRuntime(input: {
  title: string
  plainScreen: string
  hasAgyTranscript?: boolean
  activeAgent?: string
  isAltScreen?: boolean
}): { id: TerminalRuntimeID; name: string } {
  const cleaned = input.plainScreen.replace(ANSI_RE, "")
  const hasScreenText = cleaned.trim().length > 0
  if (hasScreenText && !input.isAltScreen && isAtBareShellPrompt(cleaned)) {
    return runtimeForID("terminal")
  }
  const nonEmptyLines = cleaned
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean)
  const bottomChunk = nonEmptyLines.slice(-6).join("\n")
  const recentChunk = nonEmptyLines.slice(-20).join("\n")
  if (
    AGY_MODEL_NAME_RE.test(bottomChunk) ||
    AGY_TUI_CHROME_RE.test(bottomChunk) ||
    /antigravity\s+cli/i.test(recentChunk)
  ) {
    return runtimeForID("agy")
  }
  if (MIAO_TUI_FOOTER_RE.test(bottomChunk) || /\bmiao\s+v\d+\.\d+/i.test(recentChunk)) {
    return runtimeForID("miao")
  }
  if (CODEX_TUI_CHROME_RE.test(bottomChunk)) {
    return runtimeForID("codex")
  }
  if (CLAUDE_TUI_CHROME_RE.test(bottomChunk)) {
    return runtimeForID("claude")
  }
  if (
    /gemini\s+cli/i.test(bottomChunk) &&
    !/antigravity/i.test(recentChunk) &&
    !AGY_MODEL_NAME_RE.test(recentChunk) &&
    !input.hasAgyTranscript
  ) {
    return runtimeForID("gemini")
  }
  // Authoritative session/host signals come before loose text scraping so an
  // AI reply merely mentioning "codex" or "claude" never hijacks an active agy
  // or miao session, and transient screen redraws never drop back to "terminal".
  if (input.hasAgyTranscript) {
    return runtimeForID("agy")
  }
  const reported = input.activeAgent?.trim().toLowerCase()
  if (
    reported === "agy" ||
    reported === "codex" ||
    reported === "claude" ||
    reported === "gemini" ||
    reported === "miao"
  ) {
    return runtimeForID(reported)
  }
  // Match explicit shell launch lines only when preceded by a real shell prompt
  // so markdown/code lines starting with `codex --version` do not false-match.
  const recentLines = nonEmptyLines.slice(-15)
  for (let i = recentLines.length - 1; i >= 0; i -= 1) {
    const launch = recentLines[i]!.match(/(?:[$#%]\s+|[A-Za-z]:\\[^>]*>\s*)(agy|codex|claude|gemini|miao)(?:\s|$)/i)
    if (launch?.[1]) {
      return runtimeForID(launch[1].toLowerCase() as TerminalRuntimeID)
    }
  }
  const tail = cleaned.slice(-4000)
  const combined = `${input.title}\n${tail}`
  if (/\bagy\b|antigravity/i.test(combined) || AGY_MODEL_NAME_RE.test(tail)) {
    return runtimeForID("agy")
  }
  if (CODEX_TUI_CHROME_RE.test(combined) || /\bcodex\b/i.test(input.title)) {
    return runtimeForID("codex")
  }
  if (CLAUDE_TUI_CHROME_RE.test(combined) || /\bclaude\b/i.test(input.title)) {
    return runtimeForID("claude")
  }
  if (/gemini\s+cli/i.test(combined) || /\bgemini\b/i.test(input.title)) {
    return runtimeForID("gemini")
  }
  return runtimeForID("terminal")
}

function matchModelEntry(
  models: readonly SelectionModelOption[],
  rawModel: string | undefined,
): SelectionModelOption | undefined {
  const target = rawModel?.trim().toLowerCase()
  if (!target) return undefined
  const strippedTarget = target.replace(/\s*\((?:low|medium|high|xhigh|max)\)\s*$/i, "").trim()
  return (
    models.find((m) => m.id.toLowerCase() === target || m.name.toLowerCase() === target) ??
    models.find((m) => m.id.toLowerCase() === strippedTarget || m.name.toLowerCase() === strippedTarget) ??
    models.find((m) => target.startsWith(`${m.id.toLowerCase()}-`) || m.name.toLowerCase().includes(strippedTarget))
  )
}

export function resolveAgySwitchCommand(
  catalog: readonly AgyModelCatalogEntry[],
  modelID: string,
  variant?: string,
): { slug: string; command: string } | undefined {
  const cleanID = modelID.trim()
  if (!cleanID) return undefined
  const cleanVariant = variant?.trim().toLowerCase()
  const entry = catalog.find(
    (item) =>
      item.id.toLowerCase() === cleanID.toLowerCase() ||
      item.defaultSlug.toLowerCase() === cleanID.toLowerCase() ||
      Object.values(item.variantSlugs).some((s) => s.toLowerCase() === cleanID.toLowerCase()),
  )
  if (!entry) {
    if (!/^[a-z0-9][a-z0-9._-]{1,80}$/i.test(cleanID)) return undefined
    const slug =
      cleanVariant && EFFORT_SET.has(cleanVariant) && !cleanID.toLowerCase().endsWith(`-${cleanVariant}`)
        ? `${cleanID}-${cleanVariant}`
        : cleanID
    return { slug, command: `/model ${slug}` }
  }
  const slug = (cleanVariant && entry.variantSlugs[cleanVariant]) || entry.defaultSlug || entry.id
  return { slug, command: `/model ${slug}` }
}

export function buildTerminalSelection(input: {
  runtime: { id: TerminalRuntimeID; name: string }
  status: { mode?: string; modelName?: string; variant?: string }
  agyCatalog?: readonly AgyModelCatalogEntry[]
  settingsModel?: string
  settingsMode?: string
}): SessionSelectionPayload {
  const { runtime, status } = input

  if (runtime.id === "agy") {
    const catalog = input.agyCatalog && input.agyCatalog.length > 0 ? input.agyCatalog : FALLBACK_AGY_MODELS
    const models: SelectionModelOption[] = catalog.map(({ id, providerID, name, variants }) => ({
      id,
      providerID,
      name,
      variants,
    }))
    const detectedName = status.modelName || input.settingsModel
    const matched = matchModelEntry(models, detectedName)
    let variant = status.variant
    if (!variant && detectedName) {
      const m = detectedName.match(/\((low|medium|high|xhigh|max)\)|-(low|medium|high|xhigh|max)$/i)
      variant = (m?.[1] ?? m?.[2])?.toLowerCase()
    }
    const mode = status.mode ?? input.settingsMode ?? "default"
    const current: SelectionCurrentInfo | undefined =
      matched || detectedName || mode
        ? {
            ...(mode ? { agent: mode } : {}),
            ...(matched ? { modelID: matched.id, modelName: matched.name, providerID: matched.providerID } : {}),
            ...(!matched && detectedName ? { modelName: detectedName, providerID: "Antigravity" } : {}),
            ...(variant ? { variant } : {}),
          }
        : undefined
    return {
      agents: AGY_AGENTS,
      models,
      runtime: {
        id: runtime.id,
        name: runtime.name,
        kind: "terminal",
        modeLabel: "执行模式",
        modeDescription: AGY_MODE_DESCRIPTION,
      },
      ...(current ? { current } : {}),
    }
  }

  if (runtime.id === "claude" || runtime.id === "codex" || runtime.id === "gemini") {
    const baseList = runtime.id === "claude" ? CLAUDE_MODELS : runtime.id === "codex" ? CODEX_MODELS : GEMINI_CLI_MODELS
    const models: SelectionModelOption[] = [...baseList]
    const detectedName = status.modelName || input.settingsModel
    let matched = matchModelEntry(models, detectedName)
    if (!matched && detectedName) {
      const custom: SelectionModelOption = {
        id: detectedName,
        providerID: runtime.id === "claude" ? "Claude" : runtime.id === "codex" ? "OpenAI" : "Gemini",
        name: detectedName,
        variants: [],
      }
      models.unshift(custom)
      matched = custom
    }
    const current: SelectionCurrentInfo | undefined =
      matched || detectedName || status.mode
        ? {
            ...(status.mode ? { agent: status.mode } : {}),
            ...(matched ? { modelID: matched.id, modelName: matched.name, providerID: matched.providerID } : {}),
            ...(status.variant ? { variant: status.variant } : {}),
          }
        : undefined
    return {
      agents: [],
      models,
      runtime: {
        id: runtime.id,
        name: runtime.name,
        kind: "terminal",
      },
      ...(current ? { current } : {}),
    }
  }

  if (runtime.id === "miao") {
    const current: SelectionCurrentInfo | undefined =
      status.modelName || status.mode
        ? {
            ...(status.mode ? { agent: status.mode } : {}),
            ...(status.modelName ? { modelName: status.modelName } : {}),
            ...(status.variant ? { variant: status.variant } : {}),
          }
        : undefined
    return {
      agents: [{ id: "build" }, { id: "plan" }],
      models: [],
      runtime: {
        id: "miao",
        name: "miao",
        kind: "terminal",
      },
      ...(current ? { current } : {}),
    }
  }

  return {
    agents: [],
    models: [],
    runtime: {
      id: "terminal",
      name: "终端 Shell",
      kind: "terminal",
    },
  }
}

export async function readAgySettingsDefaults(agyRoot?: string): Promise<{ model?: string; mode?: string }> {
  const root = agyRoot ?? path.join(os.homedir(), ".gemini", "antigravity-cli")
  const raw = await readFile(path.join(root, "settings.json"), "utf8").catch(() => "")
  if (!raw) return {}
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>
    const model = typeof parsed.model === "string" && parsed.model.trim() ? parsed.model.trim() : undefined
    const mode = typeof parsed.agentMode === "string" && parsed.agentMode.trim() ? parsed.agentMode.trim() : undefined
    return { ...(model ? { model } : {}), ...(mode ? { mode } : {}) }
  } catch {
    return {}
  }
}

export async function readCodexConfigDefaults(): Promise<{ model?: string; variant?: string }> {
  const raw = await readFile(path.join(os.homedir(), ".codex", "config.toml"), "utf8").catch(() => "")
  if (!raw) return {}
  const modelMatch = raw.match(/^\s*model\s*=\s*"([^"]+)"/m)
  const effortMatch = raw.match(/^\s*model_reasoning_effort\s*=\s*"([^"]+)"/m)
  return {
    ...(modelMatch?.[1] ? { model: modelMatch[1].trim() } : {}),
    ...(effortMatch?.[1] ? { variant: effortMatch[1].trim().toLowerCase() } : {}),
  }
}

export function fallbackAgyCatalog(): readonly AgyModelCatalogEntry[] {
  return FALLBACK_AGY_MODELS
}
