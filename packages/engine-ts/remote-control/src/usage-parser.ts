export type UsageWindow = {
  readonly label: string
  readonly remainingPercent?: number
  readonly usedPercent?: number
  readonly valueText: string
  readonly resetText?: string
  readonly resetAtMs?: number
  readonly detail?: string
}

export type UsageMetric = {
  readonly label: string
  readonly value: string
}

export type CommandInspection = {
  readonly command: string
  readonly title: string
  readonly subtitle?: string
  readonly agent?: string
  readonly windows: readonly UsageWindow[]
  readonly metrics: readonly UsageMetric[]
  readonly rawText?: string
}

const WEEKDAYS_ZH = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"] as const

export function formatResetAtMs(resetAtMs: number, nowMs = Date.now()): string {
  const diffMs = resetAtMs - nowMs
  if (diffMs <= 60_000) return "即将重置"
  if (diffMs < 60 * 60_000) {
    return `${Math.max(1, Math.ceil(diffMs / 60_000))} 分钟后重置`
  }
  if (diffMs < 24 * 60 * 60_000) {
    const totalMinutes = Math.round(diffMs / 60_000)
    const hours = Math.floor(totalMinutes / 60)
    const minutes = totalMinutes % 60
    return minutes > 0 ? `${hours} 小时 ${minutes} 分钟后重置` : `${hours} 小时后重置`
  }
  const date = new Date(resetAtMs)
  const weekday = WEEKDAYS_ZH[date.getDay()] ?? ""
  const hour24 = date.getHours()
  const period = hour24 < 6 ? "凌晨" : hour24 < 12 ? "上午" : hour24 === 12 ? "中午" : hour24 < 18 ? "下午" : "晚上"
  const hour12 = hour24 % 12 === 0 ? 12 : hour24 % 12
  const minute = String(date.getMinutes()).padStart(2, "0")
  return `于${weekday} ${period}${hour12}:${minute}重置`
}

export function normalizeCommandName(raw: string): string {
  const trimmed = raw.trim()
  const token = trimmed.split(/\s+/)[0] ?? ""
  if (!token) return ""
  return (token.startsWith("/") ? token : `/${token}`).toLowerCase()
}

export function commandDisplayTitle(command: string): string {
  switch (normalizeCommandName(command)) {
    case "/usage":
    case "/quota":
    case "/limits":
      return "智能体使用限额"
    case "/context":
      return "上下文占用"
    case "/cost":
      return "会话费用与用量"
    case "/status":
      return "会话状态与用量"
    default:
      return normalizeCommandName(command) || "命令结果"
  }
}

export function detectAgentFromPane(title: string, screen: string): { id: string; label: string } {
  const combined = `${title}\n${screen.slice(-3000)}`
  if (/\bagy\b|antigravity/i.test(combined)) return { id: "agy", label: "Antigravity" }
  if (/\bcodex\b|openai codex/i.test(combined)) return { id: "codex", label: "Codex" }
  if (/\bclaude\b/i.test(combined)) return { id: "claude", label: "Claude Code" }
  if (/\bmiao\b/i.test(combined)) return { id: "miao", label: "miao" }
  return { id: "terminal", label: "终端" }
}

const DISMISS_HINT_RE =
  /\besc\b[^\n]{0,24}(?:close|cancel|dismiss|exit|back|return)|\bpress\s+esc\b|\benter to close\b|\bq to (?:quit|close)\b|按\s*esc\s*(?:关闭|返回|取消)/i

// Live AI TUI running status footers (e.g. `esc to cancel   Gemini 4 Neon · high`)
// look like dismiss hints but pressing Esc would abort the active agent turn.
const RUNNING_CANCEL_FOOTER_RE = /^esc\s+to\s+(?:cancel|interrupt)\b/i

// Antigravity CLI 1.6+ `◆ Agent View` full-screen overlay pins `? all keys · alt+[ list`
// at the very bottom row and swallows typed prompts until dismissed with Esc.
// Restrict matching to the bottom 3 non-empty lines so a previously closed Agent View
// header lingering in scrollback above the normal `> ` prompt is never misdetected.
const AGENT_VIEW_FOOTER_RE = /^\?\s*all\s+keys\s*·\s*alt\+\[\s*list\b/i

export function hasModalDismissHint(plainScreen: string): boolean {
  const lines = plainScreen
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean)
    .slice(-16)
  if (lines.slice(-3).some((line) => AGENT_VIEW_FOOTER_RE.test(line))) {
    return true
  }
  return lines.some((line) => !RUNNING_CANCEL_FOOTER_RE.test(line) && DISMISS_HINT_RE.test(line))
}

const UNKNOWN_COMMAND_RE =
  /unknown\s+(?:slash\s+)?command|unrecognized\s+command|command\s+not\s+found|未知命令|不支持的命令|无效命令/i

export function isUnknownCommandOutput(text: string): boolean {
  return UNKNOWN_COMMAND_RE.test(text)
}

const NOISE_FOOTER_RE =
  /^(?:\?\s+for shortcuts.*|esc\s+(?:to\s+)?(?:cancel|close|dismiss|interrupt|exit).*|press esc.*|ctrl\+o to expand.*|shift\+tab.*|tab to switch.*|←\/→.*|↑\/↓.*|\(\d+\s*[–-]\s*\d+\s+of\s+\d+\s+lines?\)|[❯>]\s*)$/i
const PURE_BORDER_RE = /^[\s╭╮╰╯┌┐└┘├┤┬┴┼─━═┄┅┈┉│┃║|+]+$/
const PANEL_HEADER_RE =
  /^\s*(?:[└╰├┌╭▸▶•]\s*)?(?:Models\s*&\s*Quota|Model\s*&\s*Quota|Usage\s*(?:Limits|&?\s*Quota)?|Quota|Context\s+Usage|Session\s+(?:Status|Cost|Usage))\s*$/i

function trimDismissFooter(lines: readonly string[]): string[] {
  const startCheck = Math.max(0, lines.length - 10)
  for (let i = startCheck; i < lines.length; i += 1) {
    if (DISMISS_HINT_RE.test(lines[i]!.trim())) {
      return lines.slice(0, i)
    }
  }
  return [...lines]
}

function stripBoxEdges(line: string): string {
  return line
    .replace(/^\s*[│┃║]\s?/, "")
    .replace(/\s?[│┃║]\s*$/, "")
    .trimEnd()
}

export function extractCommandOverlay(beforePlain: string, afterPlain: string, command: string): string {
  const afterLines = afterPlain.split("\n").map((line) => line.replace(/\s+$/, ""))
  const beforeLines = beforePlain.split("\n").map((line) => line.replace(/\s+$/, ""))

  // 1. Prefer a newly appeared bordered modal box when present (Claude / Codex / agy popups).
  const beforeSet = new Set(beforeLines.map((line) => line.trim()).filter(Boolean))
  let bestBox: string[] | undefined
  for (let i = 0; i < afterLines.length; i += 1) {
    if (!/^\s*[╭┌].*[─━═]{4,}.*[╮┐]\s*$/.test(afterLines[i]!)) continue
    for (let j = i + 2; j < afterLines.length; j += 1) {
      if (!/^\s*[╰└].*[─━═]{4,}.*[╯┘]\s*$/.test(afterLines[j]!)) continue
      const inner = afterLines
        .slice(i + 1, j)
        .map(stripBoxEdges)
        .filter((line) => {
          const t = line.trim()
          return !t || (!PURE_BORDER_RE.test(t) && !NOISE_FOOTER_RE.test(t))
        })
      const nonEmpty = inner.filter((line) => line.trim().length > 0)
      const novelCount = nonEmpty.filter((line) => !beforeSet.has(line.trim())).length
      if (nonEmpty.length >= 2 && novelCount >= 1) {
        const hasSignal = nonEmpty.some((line) =>
          /%|limit|usage|quota|reset|context|model|token|cost|限额|用量|剩余|重置|上下文|模型/i.test(line),
        )
        if (hasSignal || !bestBox || nonEmpty.length > bestBox.length) {
          bestBox = inner
        }
      }
      i = j
      break
    }
  }
  if (bestBox) {
    return compactLines(bestBox)
  }

  // 2. Prefer a non-boxed TUI panel header (e.g. agy's "└ Models & Quota").
  let panelStart = -1
  let fallbackPanelStart = -1
  for (let i = afterLines.length - 1; i >= 0; i -= 1) {
    const trimmed = afterLines[i]!.trim()
    if (!trimmed || !PANEL_HEADER_RE.test(trimmed)) continue
    if (fallbackPanelStart < 0) fallbackPanelStart = i
    if (!beforeSet.has(trimmed)) {
      panelStart = i
      break
    }
  }
  if (panelStart < 0) panelStart = fallbackPanelStart
  if (panelStart >= 0) {
    const panelSlice = trimDismissFooter(afterLines.slice(panelStart)).map((line, index) => {
      const stripped = stripBoxEdges(line)
      return index === 0 ? stripped.replace(/^\s*[└╰├┌╭▸▶•]\s*/, "") : stripped
    })
    const cleanedPanel = panelSlice.filter((line) => {
      const trimmed = line.trim()
      if (!trimmed) return true
      if (PURE_BORDER_RE.test(trimmed)) return false
      if (NOISE_FOOTER_RE.test(trimmed)) return false
      return true
    })
    const compacted = compactLines(cleanedPanel)
    if (compacted) return compacted
  }

  // 3. Otherwise collect the newly added / changed lines from the bottom of the screen.
  let prefix = 0
  const minLen = Math.min(beforeLines.length, afterLines.length)
  while (prefix < minLen && beforeLines[prefix] === afterLines[prefix]) {
    prefix += 1
  }
  let candidate = afterLines.slice(prefix)
  const cmdLower = normalizeCommandName(command)
  if (candidate.length === 0 || candidate.every((line) => !line.trim())) {
    // Fallback: look for the echoed command near the end of afterLines.
    const idx = findLastIndex(afterLines, (line) => line.toLowerCase().includes(cmdLower))
    candidate = idx >= 0 ? afterLines.slice(idx + 1) : afterLines.slice(-40)
  } else {
    const echoedIdx = candidate.findIndex((line) => line.trim().toLowerCase().endsWith(cmdLower))
    if (echoedIdx >= 0 && echoedIdx < 4) {
      candidate = candidate.slice(echoedIdx + 1)
    }
  }

  // Drop scrolled-up lines that were already visible before running the command.
  let firstNovel = 0
  while (firstNovel < candidate.length) {
    const trimmed = candidate[firstNovel]!.trim()
    if (!trimmed || beforeSet.has(trimmed)) {
      firstNovel += 1
      continue
    }
    break
  }
  if (firstNovel > 0 && firstNovel < candidate.length) {
    candidate = candidate.slice(firstNovel)
  }

  const cleaned = trimDismissFooter(candidate)
    .map(stripBoxEdges)
    .filter((line) => {
      const trimmed = line.trim()
      if (!trimmed) return true
      if (PURE_BORDER_RE.test(trimmed)) return false
      if (NOISE_FOOTER_RE.test(trimmed)) return false
      return true
    })
  return compactLines(cleaned)
}

function compactLines(lines: readonly string[]): string {
  const out: string[] = []
  for (const line of lines) {
    const trimmed = line.trim()
    if (!trimmed) {
      if (out.length > 0 && out[out.length - 1] !== "") out.push("")
      continue
    }
    out.push(line.replace(/^\s{1,2}/, ""))
  }
  while (out.length > 0 && out[out.length - 1] === "") out.pop()
  return out.join("\n").trim()
}

function findLastIndex<T>(items: readonly T[], predicate: (item: T) => boolean): number {
  for (let i = items.length - 1; i >= 0; i -= 1) {
    if (predicate(items[i]!)) return i
  }
  return -1
}

function localizeWindowLabel(raw: string): string {
  const cleaned = raw
    .replace(/^[•●▪▸▶\-–—\s]+/, "")
    .replace(/[:：\s]+$/, "")
    .replace(/\[[█▓▒░━─=\-#.\s]+\]/g, "")
    .replace(/[█▓▒░━─]{3,}/g, "")
    .trim()
  if (!cleaned) return "使用限额"
  const lower = cleaned.toLowerCase()
  if (
    /^(?:5\s*h|5\s*-?\s*hour|five\s*-?\s*hour|5\s*小时)(?:\s*(?:usage\s*)?(?:limit|window|quota|使用限额|限额))?(?:\s*(?:remaining|left|available|used|剩余|已用))?$/i.test(
      lower,
    )
  ) {
    return "5 小时使用限额"
  }
  if (
    /^(?:weekly|1\s*w|7\s*d|7\s*-?\s*day|current\s+week(?:\s*\(all\s+models\))?|每周)(?:\s*(?:usage\s*)?(?:limit|window|quota|使用限额|限额))?(?:\s*(?:remaining|left|available|used|剩余|已用))?$/i.test(
      lower,
    )
  ) {
    return "每周使用限额"
  }
  if (
    /^current\s+session(?:\s*(?:limit|usage|remaining))?$/i.test(lower) ||
    /^session\s+(?:limit|quota)(?:\s*remaining)?$/i.test(lower)
  ) {
    return "当前会话限额"
  }
  if (/^monthly(?:\s*(?:usage\s*)?(?:limit|quota))?(?:\s*(?:remaining|left))?$/i.test(lower)) {
    return "每月使用限额"
  }
  if (/^extra\s+usage$/i.test(lower)) {
    return "额外用量"
  }
  if (/^context(?:\s+window)?$/i.test(lower)) {
    return "上下文窗口"
  }
  return cleaned
}

function parseModelGroupHeader(line: string): string | undefined {
  const match = line.match(/^([A-Z0-9][A-Z0-9\s&/+-]{1,40}?)\s+MODELS$/)
  if (!match?.[1]) return undefined
  const raw = match[1].trim()
  const normalized = raw.replace(/\s+/g, " ")
  if (normalized === "GEMINI") return "Gemini"
  if (normalized === "CLAUDE AND GPT") return "Claude & GPT"
  if (normalized === "CLAUDE") return "Claude"
  if (normalized === "OPENAI") return "OpenAI"
  if (normalized === "GPT") return "GPT"
  return normalized
    .split(" ")
    .map((word) => {
      if (word === "AND") return "&"
      if (word === "GPT" || word === "AI") return word
      return word.charAt(0) + word.slice(1).toLowerCase()
    })
    .join(" ")
}

function localizeResetText(raw: string): string {
  let trimmed = raw.replace(/^[·•\s]+/, "").trim()
  if (
    (trimmed.startsWith("(") && trimmed.endsWith(")")) ||
    (trimmed.startsWith("（") && trimmed.endsWith("）")) ||
    (trimmed.startsWith("[") && trimmed.endsWith("]"))
  ) {
    trimmed = trimmed.slice(1, -1).trim()
  }
  if (!trimmed) return ""
  if (/^quota\s+available$/i.test(trimmed)) return "额度充足"
  if (/重置|刷新/.test(trimmed)) return trimmed
  const rel = trimmed.match(/^(?:resets?\s+in|refreshes?\s+in)\s+(?:(\d+)\s*d(?:ays?)?\s*)?(?:(\d+)\s*h(?:ours?|rs?)?\s*)?(?:(\d+)\s*m(?:in(?:ute)?s?)?)?/i)
  if (rel && (rel[1] || rel[2] || rel[3])) {
    const parts: string[] = []
    if (rel[1] && Number(rel[1]) > 0) parts.push(`${Number(rel[1])} 天`)
    if (rel[2] && Number(rel[2]) > 0) parts.push(`${Number(rel[2])} 小时`)
    if (rel[3] && Number(rel[3]) > 0) parts.push(`${Number(rel[3])} 分钟`)
    if (parts.length === 0) return "即将重置"
    return `${parts.join(" ")}后重置`
  }
  const stripped = trimmed.replace(/^resets?\s*(?:at|on)?\s*/i, "").trim()
  return stripped ? `重置时间：${stripped}` : trimmed
}

const RESET_LINE_RE = /(?:resets?\b|refreshes?\b|quota\s+available\b|重置|刷新)/i
const PERCENT_INFO_RE =
  /(?:剩余\s*(\d{1,3}(?:\.\d+)?)\s*%|(\d{1,3}(?:\.\d+)?)\s*%\s*(?:left|remaining|avail(?:able)?)|已用\s*(\d{1,3}(?:\.\d+)?)\s*%|(\d{1,3}(?:\.\d+)?)\s*%\s*(?:used|spent|consumed))/i
const BAR_PERCENT_RE = /(?:\[[█▓▒░━─=\-#.\s]{4,}\]|[█▓▒░━]{4,})\s*(\d{1,3}(?:\.\d+)?)\s*%/

function parseBarPercentToken(
  line: string,
  contextLabel?: string,
): {
  remainingPercent: number
  usedPercent: number
  valueText: string
  detail?: string
  matchIndex: number
  afterMatch: string
} | undefined {
  const match = line.match(BAR_PERCENT_RE)
  if (!match || match.index === undefined || match[1] === undefined) return undefined
  const afterMatch = line.slice(match.index + match[0].length)
  const prefix = line.slice(0, match.index).trim()
  const labelHint = `${contextLabel ?? ""} ${prefix}`
  const pct = clampPercent(Number(match[1]))
  if (/\b(?:used|spent|consumed)\b|已用/i.test(labelHint)) {
    const remaining = clampPercent(100 - pct)
    return {
      remainingPercent: remaining,
      usedPercent: pct,
      valueText: `剩余 ${formatPercent(remaining)}%`,
      detail: `已用 ${formatPercent(pct)}%`,
      matchIndex: match.index,
      afterMatch,
    }
  }
  return {
    remainingPercent: pct,
    usedPercent: clampPercent(100 - pct),
    valueText: `剩余 ${formatPercent(pct)}%`,
    matchIndex: match.index,
    afterMatch,
  }
}

function parsePercentToken(line: string): {
  remainingPercent: number
  usedPercent: number
  valueText: string
  detail?: string
  matchIndex: number
  afterMatch: string
} | undefined {
  const match = line.match(PERCENT_INFO_RE)
  if (!match || match.index === undefined) return undefined
  const afterMatch = line.slice(match.index + match[0].length)
  const leftRaw = match[1] ?? match[2]
  if (leftRaw !== undefined) {
    const remaining = clampPercent(Number(leftRaw))
    return {
      remainingPercent: remaining,
      usedPercent: clampPercent(100 - remaining),
      valueText: `剩余 ${formatPercent(remaining)}%`,
      matchIndex: match.index,
      afterMatch,
    }
  }
  const usedRaw = match[3] ?? match[4]
  if (usedRaw !== undefined) {
    const used = clampPercent(Number(usedRaw))
    const remaining = clampPercent(100 - used)
    return {
      remainingPercent: remaining,
      usedPercent: used,
      valueText: `剩余 ${formatPercent(remaining)}%`,
      detail: `已用 ${formatPercent(used)}%`,
      matchIndex: match.index,
      afterMatch,
    }
  }
  return undefined
}

function clampPercent(value: number): number {
  if (!Number.isFinite(value)) return 0
  return Math.max(0, Math.min(100, Math.round(value * 10) / 10))
}

function formatPercent(value: number): string {
  return Number.isInteger(value) ? String(value) : value.toFixed(1)
}

function extractInlineReset(text: string): string | undefined {
  const paren = text.match(/\(([^)]*(?:reset|refresh|重置|刷新)[^)]*)\)/i)
  if (paren?.[1]) return localizeResetText(paren[1])
  const afterReset = text.match(/(resets?\b.*|refreshes?\b.*|[^\s·|]*(?:分钟后重置|小时[^·|]*重置|重置[^·|]*))/i)
  if (afterReset?.[1]) return localizeResetText(afterReset[1])
  return undefined
}

function isPureProgressLine(line: string): boolean {
  const stripped = line
    .replace(PERCENT_INFO_RE, "")
    .replace(/\([^)]*(?:reset|refresh|重置|刷新)[^)]*\)/gi, "")
    .replace(/\[[█▓▒░━─=\-#.\s]+\]/g, "")
    .replace(/[█▓▒░━─=\-·•\s]+/g, "")
  return stripped.length === 0
}

function formatUsagePercent(value: number): string {
  const rounded = Math.round(value * 10) / 10
  return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(1)
}

function parseAgyUsageTsv(rawOutput: string, nowMs: number): UsageWindow[] {
  const windows: UsageWindow[] = []
  for (const rawLine of rawOutput.split("\n")) {
    const trimmed = rawLine.trim()
    if (!trimmed || !trimmed.includes("\t")) continue
    const cols = trimmed.split("\t").map((col) => col.trim())
    if (cols.length < 3) continue
    const percentMatch = cols[2]!.match(/^(\d{1,3}(?:\.\d+)?)%$/)
    if (!percentMatch?.[1]) continue
    const remainingPercent = Math.max(0, Math.min(100, Number(percentMatch[1])))
    const usedPercent = Math.round((100 - remainingPercent) * 10) / 10
    const group = parseModelGroupHeader(cols[0]!.toUpperCase()) ?? cols[0]!
    const baseLabel = localizeWindowLabel(cols[1]!)
    const label =
      group && !baseLabel.toLowerCase().startsWith(group.toLowerCase()) ? `${group} · ${baseLabel}` : baseLabel
    const resetRaw = cols[3] ?? ""
    const parsedMs = resetRaw ? Date.parse(resetRaw) : Number.NaN
    const validResetAtMs = Number.isFinite(parsedMs) && parsedMs > 86_400_000 ? parsedMs : undefined
    const resetText = validResetAtMs
      ? formatResetAtMs(validResetAtMs, nowMs)
      : remainingPercent >= 100
        ? "额度充足"
        : undefined
    windows.push({
      label,
      remainingPercent,
      usedPercent,
      valueText: `剩余 ${formatUsagePercent(remainingPercent)}%`,
      ...(resetText ? { resetText } : {}),
      ...(validResetAtMs ? { resetAtMs: validResetAtMs } : {}),
    })
  }
  return windows
}

export function parseTerminalCommandOutput(
  command: string,
  rawOutput: string,
  agent?: { id: string; label: string },
  nowMs = Date.now(),
): CommandInspection {
  const normalizedCmd = normalizeCommandName(command)
  const tsvWindows = parseAgyUsageTsv(rawOutput, nowMs)
  if (tsvWindows.length > 0) {
    const trimmedRaw = rawOutput.trim()
    return {
      command: normalizedCmd,
      title: commandDisplayTitle(normalizedCmd),
      ...(agent?.label ? { agent: agent.label } : {}),
      windows: tsvWindows,
      metrics: [],
      ...(trimmedRaw ? { rawText: trimmedRaw } : {}),
    }
  }
  const lines = rawOutput
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0)

  const windows: UsageWindow[] = []
  const metrics: UsageMetric[] = []
  const consumed = new Set<number>()
  let currentGroup: string | undefined

  for (let i = 0; i < lines.length; i += 1) {
    if (consumed.has(i)) continue
    const line = lines[i]!
    const groupHeader = parseModelGroupHeader(line)
    if (groupHeader) {
      currentGroup = groupHeader
      consumed.add(i)
      continue
    }
    const prevCandidate = i > 0 && !consumed.has(i - 1) ? lines[i - 1]! : undefined
    const parsed = parsePercentToken(line) ?? parseBarPercentToken(line, prevCandidate)
    if (!parsed) continue

    let rawLabel = line.slice(0, parsed.matchIndex)
      .replace(/\[[█▓▒░━─=\-#.\s]+\]/g, "")
      .replace(/[█▓▒░━─]{3,}/g, "")
      .trim()

    if (!rawLabel && prevCandidate) {
      if (
        !parsePercentToken(prevCandidate) &&
        !parseBarPercentToken(prevCandidate) &&
        !RESET_LINE_RE.test(prevCandidate) &&
        !isPureProgressLine(prevCandidate) &&
        !/^models\s+within\s+this\s+group\s*:/i.test(prevCandidate) &&
        prevCandidate.length <= 64
      ) {
        rawLabel = prevCandidate
        consumed.add(i - 1)
      }
    }

    let resetText = extractInlineReset(parsed.afterMatch)
    let lookahead = i + 1
    // Skip a standalone progress-bar-only line between the label/percentage row and reset row.
    if (lookahead < lines.length && isPureProgressLine(lines[lookahead]!) && !parsePercentToken(lines[lookahead]!)) {
      consumed.add(lookahead)
      lookahead += 1
    }
    if (
      !resetText &&
      lookahead < lines.length &&
      !parsePercentToken(lines[lookahead]!) &&
      !parseBarPercentToken(lines[lookahead]!) &&
      RESET_LINE_RE.test(lines[lookahead]!)
    ) {
      resetText = localizeResetText(lines[lookahead]!)
      consumed.add(lookahead)
    }

    consumed.add(i)
    const baseLabel = localizeWindowLabel(rawLabel)
    const label = currentGroup && !baseLabel.startsWith(currentGroup) ? `${currentGroup} · ${baseLabel}` : baseLabel
    windows.push({
      label,
      remainingPercent: parsed.remainingPercent,
      usedPercent: parsed.usedPercent,
      valueText: parsed.valueText,
      ...(resetText ? { resetText } : {}),
      ...(parsed.detail ? { detail: parsed.detail } : {}),
    })
  }

  const metricKeys = new Set<string>()
  for (let i = 0; i < lines.length; i += 1) {
    if (consumed.has(i)) continue
    const line = lines[i]!
    const kv = line.match(
      /^(Model|模型|Account|账号|Plan|套餐|Context|上下文|Tokens?|Token\s*用量|Cost|费用|Session|会话|Directory|工作目录)\s*[:：]\s*(.+)$/i,
    )
    if (!kv) continue
    const label = normalizeMetricLabel(kv[1]!)
    const value = kv[2]!.trim()
    if (!value || metricKeys.has(label)) continue
    metricKeys.add(label)
    metrics.push({ label, value })
  }

  return {
    command: normalizedCmd,
    title: commandDisplayTitle(normalizedCmd),
    ...(agent ? { subtitle: agent.label, agent: agent.id } : {}),
    windows,
    metrics,
    ...(rawOutput ? { rawText: rawOutput } : {}),
  }
}

function normalizeMetricLabel(raw: string): string {
  switch (raw.toLowerCase()) {
    case "model":
    case "模型":
      return "模型"
    case "account":
    case "账号":
      return "账号"
    case "plan":
    case "套餐":
      return "套餐"
    case "context":
    case "上下文":
      return "上下文"
    case "token":
    case "tokens":
    case "token 用量":
      return "Token 用量"
    case "cost":
    case "费用":
      return "费用"
    case "session":
    case "会话":
      return "会话"
    case "directory":
    case "工作目录":
      return "工作目录"
    default:
      return raw
  }
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : undefined
}

function asNumber(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined
}

function asString(value: unknown): string | undefined {
  return typeof value === "string" && value.trim().length > 0 ? value.trim() : undefined
}

function formatCompactCount(count: number): string {
  if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(2)}M`
  if (count >= 1_000) return `${(count / 1_000).toFixed(1)}k`
  return String(Math.round(count))
}

function miaoWindowLabel(provider: string, id: string, rawLabel: string, multipleProviders: boolean): string {
  let base: string
  const lower = id.toLowerCase()
  if (lower === "5h") base = "5 小时使用限额"
  else if (lower === "1w" || lower === "weekly" || lower === "7d") base = "每周使用限额"
  else if (lower === "monthly" || lower === "1m") base = "每月使用限额"
  else base = localizeWindowLabel(rawLabel || id)
  return multipleProviders && provider ? `${provider} · ${base}` : base
}

export function buildMiaoUsageInspection(
  command: string,
  quotaRaw: unknown,
  usageRaw: unknown,
  snapshotRaw: unknown,
  nowMs = Date.now(),
): CommandInspection {
  const normalizedCmd = normalizeCommandName(command)
  const windows: UsageWindow[] = []
  const metrics: UsageMetric[] = []

  const quota = asRecord(quotaRaw)
  const providers = Array.isArray(quota?.providers) ? quota.providers : []
  const providerLabels: string[] = []

  for (const entry of providers) {
    const provider = asRecord(entry)
    if (!provider) continue
    const name = asString(provider.provider) ?? ""
    const plan = asString(provider.plan)
    if (name) providerLabels.push(plan ? `${name} (${plan})` : name)
    const rows = Array.isArray(provider.windows) ? provider.windows : []
    for (const item of rows) {
      const win = asRecord(item)
      if (!win) continue
      const usedPct = asNumber(win.percent)
      if (usedPct === undefined) continue
      const clampedUsed = clampPercent(usedPct)
      const remaining = clampPercent(100 - clampedUsed)
      const id = asString(win.id) ?? ""
      const label = miaoWindowLabel(name, id, asString(win.label) ?? "", providers.length > 1)
      const resetAtMs = asNumber(win.resets_at_ms)
      const used = asNumber(win.used)
      const limit = asNumber(win.limit)
      const unit = asString(win.unit)
      const detail =
        used !== undefined && limit !== undefined
          ? `${formatCompactCount(used)} / ${formatCompactCount(limit)}${unit ? ` ${unit}` : ""}`
          : undefined
      windows.push({
        label,
        remainingPercent: remaining,
        usedPercent: clampedUsed,
        valueText: `剩余 ${formatPercent(remaining)}%`,
        ...(resetAtMs && resetAtMs > 0 ? { resetAtMs, resetText: formatResetAtMs(resetAtMs, nowMs) } : {}),
        ...(detail ? { detail } : {}),
      })
    }
  }

  const usage = asRecord(usageRaw)
  const context = asRecord(usage?.context)
  const ctxTokens = asNumber(context?.tokens)
  const ctxWindow = asNumber(context?.window) ?? asNumber(context?.limit)
  if (ctxTokens !== undefined && ctxWindow !== undefined && ctxWindow > 0) {
    const usedPct = clampPercent((ctxTokens / ctxWindow) * 100)
    const remaining = clampPercent(100 - usedPct)
    if (normalizedCmd === "/context" || normalizedCmd === "/status" || windows.length === 0) {
      windows.push({
        label: "上下文窗口",
        remainingPercent: remaining,
        usedPercent: usedPct,
        valueText: `剩余 ${formatPercent(remaining)}%`,
        detail: `已用 ${formatCompactCount(ctxTokens)} / ${formatCompactCount(ctxWindow)}`,
      })
    }
    metrics.push({
      label: "上下文占用",
      value: `${formatCompactCount(ctxTokens)} / ${formatCompactCount(ctxWindow)} (${formatPercent(usedPct)}%)`,
    })
  }

  const snapshot = asRecord(snapshotRaw)
  const model =
    asString(snapshot?.model) ??
    (() => {
      const lineage = Array.isArray(usage?.lineage) ? usage.lineage : []
      const last = lineage.length > 0 ? asRecord(lineage[lineage.length - 1]) : undefined
      return asString(last?.model)
    })()
  if (model) metrics.push({ label: "当前模型", value: model })

  const turns = asNumber(usage?.turns)
  if (turns !== undefined && turns > 0) {
    metrics.push({ label: "对话轮次", value: String(Math.round(turns)) })
  }

  const tokens = asRecord(usage?.tokens)
  const inputTokens = asNumber(tokens?.input) ?? 0
  const outputTokens = asNumber(tokens?.output) ?? 0
  const cacheRead = asNumber(tokens?.cacheRead) ?? 0
  if (inputTokens > 0 || outputTokens > 0) {
    const parts = [`输入 ${formatCompactCount(inputTokens)}`, `输出 ${formatCompactCount(outputTokens)}`]
    if (cacheRead > 0) parts.push(`缓存命中 ${formatCompactCount(cacheRead)}`)
    metrics.push({ label: "Token 用量", value: parts.join(" · ") })
  }

  const cost = asRecord(usage?.cost)
  const spend = Array.isArray(cost?.spend) ? cost.spend : []
  const formattedSpend = spend
    .map((entry) => {
      const row = asRecord(entry)
      const currency = asString(row?.currency)
      const amount = asNumber(row?.amount)
      if (!currency || amount === undefined) return undefined
      const symbol = currency === "USD" ? "$" : currency === "CNY" ? "¥" : `${currency} `
      return `${symbol}${amount < 0.01 ? amount.toFixed(4) : amount.toFixed(2)}`
    })
    .filter((item): item is string => Boolean(item))
  if (formattedSpend.length > 0) {
    metrics.push({ label: "会话费用", value: formattedSpend.join(" + ") })
  }

  const subtitle = providerLabels.length > 0 ? `miao · ${providerLabels.join(", ")}` : "miao"
  const rawLines: string[] = []
  if (windows.length === 0 && metrics.length === 0) {
    rawLines.push("当前会话暂无可展示的配额或用量记录。")
  }

  return {
    command: normalizedCmd,
    title: commandDisplayTitle(normalizedCmd),
    subtitle,
    agent: "miao",
    windows,
    metrics,
    ...(rawLines.length > 0 ? { rawText: rawLines.join("\n") } : {}),
  }
}
