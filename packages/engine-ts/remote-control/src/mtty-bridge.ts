export * as MttyBridge from "./mtty-bridge"

import { Database } from "bun:sqlite"
import { createHash } from "node:crypto"
import { existsSync } from "node:fs"
import { open, readdir, readFile, readlink, stat } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import {
  type AgyModelCatalogEntry,
  buildTerminalSelection,
  canPaneBindAgyTranscript,
  detectTerminalRuntime,
  fallbackAgyCatalog,
  isAtBareShellPrompt,
  parseAgyModelsOutput,
  parseTerminalStatusLine,
  readAgySettingsDefaults,
  readCodexConfigDefaults,
  resolveAgySwitchCommand,
  type SessionSelectionPayload,
} from "./terminal-selection"
import {
  detectAgentFromPane,
  extractCommandOverlay,
  hasModalDismissHint,
  isUnknownCommandOutput,
  normalizeCommandName,
} from "./usage-parser"

export const PROJECT_ID = "mtty"
export const PROJECT_NAME = "mtty 终端"
export const PREFIX = "mtty:"

const MAX_SCREEN_BYTES = 24 * 1024
const MAX_SCREEN_LINES = 180
const PANE_LIST_TTL_MS = 2_000
const MAX_TRANSCRIPT_BYTES = 32 * 1024 * 1024
const MAX_TRANSCRIPT_TURNS = 2000
const AGY_USAGE_COMMANDS = new Set(["/usage", "/quota", "/limits"])

export type Pane = {
  readonly sessionID: string
  readonly paneID: string
  readonly title: string
  readonly rawTitle?: string
  readonly miaoSessionID?: string
}

export type Screen = {
  readonly text: string
  readonly activity?: string
  readonly truncated: boolean
}

export type TranscriptTurn = {
  readonly step: number
  readonly role: "user" | "assistant"
  readonly text: string
  readonly timestamp: number
}

export type PendingQuestionOption = {
  readonly label: string
  readonly description?: string
}

export type PendingQuestionItem = {
  readonly question: string
  readonly header?: string
  readonly multiSelect: boolean
  readonly custom: boolean
  readonly options: readonly PendingQuestionOption[]
}

export type PendingQuestionRequest = {
  readonly id: string
  readonly step: number
  readonly questions: readonly PendingQuestionItem[]
}

export type TerminalScreenQuestion = {
  readonly request: PendingQuestionRequest
  readonly selectedIndex: number
}

export type TranscriptSnapshot = {
  readonly id: string
  readonly title?: string
  readonly source?: "agy" | "miao"
  readonly turns: readonly TranscriptTurn[]
  readonly activity?: string
  readonly activityStep?: number
  readonly pendingQuestion?: PendingQuestionRequest
  readonly settled?: boolean
}

export type CommandOutput = {
  readonly rawText: string
  readonly agent: { readonly id: string; readonly label: string }
  readonly busy?: boolean
}

export type DirectoryEntry = {
  readonly id: string
  readonly name: string
  readonly path: string
}

export type SnippetEntry = {
  readonly name: string
  readonly command: string
}

export type Client = {
  readonly listPanes: () => Promise<Pane[]>
  readonly readScreen: (paneID: string) => Promise<Screen>
  readonly readTranscript?: (pane: Pane) => Promise<TranscriptSnapshot | undefined>
  readonly sendPrompt: (paneID: string, text: string) => Promise<void>
  readonly sendImmediate?: (paneID: string, text: string) => Promise<void>
  readonly runCommand?: (paneID: string, command: string) => Promise<CommandOutput>
  readonly getSelection?: (paneID: string) => Promise<SessionSelectionPayload>
  readonly switchModel?: (paneID: string, modelID: string, variant?: string) => Promise<void>
  readonly switchAgent?: (paneID: string, agent: string) => Promise<void>
  readonly createPane?: (cwd?: string) => Promise<Pane | undefined>
  readonly closePane?: (paneID: string) => Promise<void>
  readonly listDirectories?: () => Promise<DirectoryEntry[]>
  readonly listSnippets?: () => Promise<SnippetEntry[]>
  readonly listQuestions?: (paneID: string) => Promise<PendingQuestionRequest[]>
  readonly replyQuestion?: (
    paneID: string,
    input: { requestID: string; answers?: readonly (readonly string[])[]; reject?: boolean },
  ) => Promise<void>
  readonly interrupt: (paneID: string) => Promise<void>
  readonly openSession?: (sessionID: string, cwd: string) => Promise<void>
}

const TERMINAL_SHELL_PROMPT_RE =
  /^(?:(?:\([^)]+\)\s*)?[A-Za-z0-9_.-]+@[A-Za-z0-9_.-]+:[^\n]*[$#%]\s*$|\[[^\]]+@[^\]]+\][^\n]*[$#%]\s*$|(?:PS\s+)?[A-Za-z]:\\[^>]*>\s*$)/

const TRUST_PROMPT_HEADING_RE =
  /(?:do you trust (?:the )?(?:files|contents|this)|trust this (?:folder|directory|project|workspace)\??|is this a project you created or one you trust|allow codex to work in this folder|是否信任此?(?:文件夹|目录|项目|工作区))/i

const TRUST_DIALOG_FOOTER_RE =
  /^(?:enter to (?:confirm|select|submit)|press enter|esc to (?:cancel|exit|quit)|↑\/↓|use arrow|use ↑|ctrl\+c|tab to)/i

const TRUST_OPTION_AFFIRMATIVE_RE = /\b(?:yes|trust|proceed|continue|allow)\b|信任|允许|继续/i
const TRUST_OPTION_NEGATIVE_RE =
  /\b(?:no|don'?t|exit|quit|cancel|deny|parent|require approval)\b|不信任|退出|取消|拒绝/i
const TRUST_PLAIN_CHOICE_START_RE =
  /^(?:yes\b|no\b|don'?t\b|trust\b|exit\b|quit\b|cancel\b|deny\b|allow\b|continue\b|proceed\b|require approval\b|信任|不信任|允许|拒绝|退出|继续)/i

export function detectTerminalScreenQuestion(rawScreen: string, paneID: string): TerminalScreenQuestion | undefined {
  const plain = stripAnsi(rawScreen)
  const viewport = plain
    .split("\n")
    .map((line) =>
      line
        .replace(/^[│┃║|\s]+/, "")
        .replace(/[│┃║|\s]+$/, "")
        .trim(),
    )
    .filter((line) => line.length > 0 && !HORIZONTAL_RULE.test(line))
    .slice(-35)
  if (viewport.length < 3) return undefined
  if (TERMINAL_SHELL_PROMPT_RE.test(viewport[viewport.length - 1]!)) return undefined

  let headingIdx = -1
  for (let i = viewport.length - 1; i >= 0; i -= 1) {
    const line = viewport[i]!
    if (/^(?:[❯>▸›●○•*]\s*)?(?:\d+[.)]\s+)?(?:yes\b|no\b|don'?t\b|trust folder\b|trust parent\b)/i.test(line)) {
      continue
    }
    if (/^[❯>▸›●○•*]\s+/.test(line) || /^\d+[.)]\s+/.test(line)) {
      continue
    }
    if (TRUST_PROMPT_HEADING_RE.test(line)) {
      headingIdx = i
      break
    }
  }
  if (headingIdx < 0) {
    return (
      detectTerminalPermissionQuestion(viewport, paneID) ??
      detectTerminalConversationPicker(viewport, paneID) ??
      detectTerminalMiaoSessionPicker(viewport, paneID)
    )
  }
  const heading = viewport[headingIdx]!

  // Extract a nearby workspace directory path if displayed above or below the heading.
  let folderPath: string | undefined
  for (let i = Math.max(0, headingIdx - 3); i <= Math.min(viewport.length - 1, headingIdx + 3); i += 1) {
    if (i === headingIdx) continue
    const candidate = viewport[i]!
    const directPath = candidate.match(/^((?:~\/|\/|[A-Za-z]:\\)[^\s]{1,260})$/)
    if (directPath?.[1]) {
      folderPath = directPath[1]
      break
    }
    const embeddedPath = candidate.match(/(?:in|folder|directory|path|目录)[:\s]+((?:~\/|\/|[A-Za-z]:\\)[^\s]{1,260})/i)
    if (embeddedPath?.[1]) {
      folderPath = embeddedPath[1].replace(/[.,;:!?)]+$/, "")
      break
    }
  }

  const options: PendingQuestionOption[] = []
  let selectedIndex = 0
  let sawSelectedMarker = false

  for (let i = headingIdx + 1; i < viewport.length; i += 1) {
    const line = viewport[i]!
    if (TRUST_DIALOG_FOOTER_RE.test(line)) {
      if (options.length > 0) break
      continue
    }
    const cursorMatch = line.match(/^([❯>▸›●])\s*(?:(\d+)[.)]\s*)?(.+)$/)
    if (cursorMatch?.[3]) {
      const label = cursorMatch[3].trim()
      if (label.length >= 2 && label.length <= 140) {
        if (!sawSelectedMarker) {
          selectedIndex = options.length
          sawSelectedMarker = true
        }
        options.push({ label })
      }
      if (options.length >= 4) break
      continue
    }
    const numberedMatch = line.match(/^(?:[○•*]\s*)?(\d+)[.)]\s+(.+)$/)
    if (numberedMatch?.[2]) {
      const label = numberedMatch[2].trim()
      if (label.length >= 2 && label.length <= 140) {
        options.push({ label })
      }
      if (options.length >= 4) break
      continue
    }
    if (
      line.length >= 2 &&
      line.length <= 110 &&
      TRUST_PLAIN_CHOICE_START_RE.test(line) &&
      (options.length > 0 || TRUST_OPTION_AFFIRMATIVE_RE.test(line))
    ) {
      options.push({ label: line })
      if (options.length >= 4) break
    }
  }

  if (options.length < 2) return undefined
  const hasAffirmative = options.some((opt) => TRUST_OPTION_AFFIRMATIVE_RE.test(opt.label))
  const hasNegative = options.some((opt) => TRUST_OPTION_NEGATIVE_RE.test(opt.label))
  if (!hasAffirmative || !hasNegative) return undefined

  const digest = createHash("sha256")
    .update(JSON.stringify([paneID, heading, folderPath ?? "", options.map((opt) => opt.label)]))
    .digest("hex")
    .slice(0, 10)

  return {
    selectedIndex,
    request: {
      id: `term_trust_${digest}`,
      step: 0,
      questions: [
        {
          header: "工作区信任确认",
          question: folderPath ? `是否信任此文件夹？\n${folderPath}` : heading,
          multiSelect: false,
          custom: false,
          options,
        },
      ],
    },
  }
}

const PERMISSION_PROMPT_HEADING_RE =
  /(?:^(?:run this command|execute this command|allow this (?:command|action|tool|edit|write|operation)|apply this (?:edit|change|patch)|approve this (?:command|action|tool)|do you want to (?:proceed|run|execute|allow|continue|make this edit|create this file|overwrite)|would you like to (?:run|proceed|allow)|confirm (?:command|execution|action))\??$|是否(?:允许|执行)(?:此|该|以下)?(?:命令|操作|工具|修改)\??$)/i

const PERMISSION_DIALOG_FOOTER_RE =
  /^(?:enter to (?:confirm|select|submit)|press enter|esc to (?:cancel|exit|quit)|↑\/↓|use arrow|use ↑|ctrl\+c|tab to|\?\s*for shortcuts)/i

const PERMISSION_CONTEXT_HEADER_RE =
  /^(?:requesting permission for:|command|bash|run command|tool confirmation|edit file|write file|请求权限|执行命令)/i

function truncatePermissionLabel(raw: string): string {
  const collapsed = raw.replace(/\s+/g, " ").trim()
  if (collapsed.length <= 160) return collapsed
  return `${collapsed.slice(0, 157)}...`
}

function detectTerminalPermissionQuestion(
  viewport: readonly string[],
  paneID: string,
): TerminalScreenQuestion | undefined {
  let headingIdx = -1
  for (let i = viewport.length - 1; i >= 0; i -= 1) {
    const line = viewport[i]!
    if (/^[❯>▸›●○•*]\s+/.test(line) || /^\d+[.)]\s+/.test(line)) continue
    if (PERMISSION_PROMPT_HEADING_RE.test(line)) {
      headingIdx = i
      break
    }
  }
  if (headingIdx < 0) return undefined
  const heading = viewport[headingIdx]!

  const rawOptions: string[] = []
  let selectedIndex = 0
  let sawSelectedMarker = false

  for (let i = headingIdx + 1; i < viewport.length; i += 1) {
    const line = viewport[i]!
    if (PERMISSION_DIALOG_FOOTER_RE.test(line)) {
      if (rawOptions.length > 0) break
      continue
    }
    const cursorMatch = line.match(/^([❯>▸›●])\s*(?:(\d+)[.)]\s*)?(.+)$/)
    if (cursorMatch?.[3]) {
      const label = cursorMatch[3].trim()
      if (label.length >= 2) {
        if (!sawSelectedMarker) {
          selectedIndex = rawOptions.length
          sawSelectedMarker = true
        }
        rawOptions.push(label)
      }
      if (rawOptions.length >= 6) break
      continue
    }
    const numberedMatch = line.match(/^(?:[○•*]\s*)?(\d+)[.)]\s+(.+)$/)
    if (numberedMatch?.[2]) {
      const label = numberedMatch[2].trim()
      if (label.length >= 2) {
        rawOptions.push(label)
      }
      if (rawOptions.length >= 6) break
      continue
    }
    if (parseTerminalStatusLine(line).modelName) {
      if (rawOptions.length > 0) break
      continue
    }
    if (rawOptions.length > 0 && !TRUST_PLAIN_CHOICE_START_RE.test(line) && line.length <= 140) {
      rawOptions[rawOptions.length - 1] = `${rawOptions[rawOptions.length - 1]} ${line}`
      continue
    }
    if (
      line.length >= 2 &&
      line.length <= 110 &&
      TRUST_PLAIN_CHOICE_START_RE.test(line) &&
      (rawOptions.length > 0 || TRUST_OPTION_AFFIRMATIVE_RE.test(line))
    ) {
      rawOptions.push(line)
      if (rawOptions.length >= 6) break
    }
  }

  const options: PendingQuestionOption[] = rawOptions
    .map((label) => truncatePermissionLabel(label))
    .filter((label) => label.length >= 2)
    .map((label) => ({ label }))

  if (options.length < 2) return undefined
  const hasAffirmative = options.some((opt) => TRUST_OPTION_AFFIRMATIVE_RE.test(opt.label))
  const hasNegative = options.some((opt) => TRUST_OPTION_NEGATIVE_RE.test(opt.label))
  if (!hasAffirmative || !hasNegative) return undefined

  // Extract command / action preview displayed above the permission heading.
  let previewStart = Math.max(0, headingIdx - 12)
  let foundContextHeader = false
  for (let i = headingIdx - 1; i >= Math.max(0, headingIdx - 16); i -= 1) {
    const line = viewport[i]!
    if (PERMISSION_CONTEXT_HEADER_RE.test(line)) {
      previewStart = i + 1
      foundContextHeader = true
      break
    }
    if (/^[○●▸▶✓✗]\s*(?:Thought|Ran|Explored|Edited|Read|Wrote|Running)\b/i.test(line)) {
      previewStart = i + 1
      break
    }
  }
  const previewLines = viewport
    .slice(previewStart, headingIdx)
    .filter((line) => line.length > 0 && !PERMISSION_CONTEXT_HEADER_RE.test(line) && !TOOL_PROGRESS_LINE.test(line))
    .slice(-8)
  const preview = previewLines.join("\n").trim().slice(0, 520)

  const header = /command|bash|命令/i.test(heading) || foundContextHeader ? "命令权限确认" : "工具权限确认"
  const question = preview ? `${heading}\n${preview}` : heading
  const digest = createHash("sha256")
    .update(JSON.stringify([paneID, heading, preview, options.map((opt) => opt.label)]))
    .digest("hex")
    .slice(0, 10)

  return {
    selectedIndex,
    request: {
      id: `term_perm_${digest}`,
      step: 0,
      questions: [
        {
          header,
          question,
          multiSelect: false,
          custom: false,
          options,
        },
      ],
    },
  }
}

const CONVERSATION_PICKER_FOOTER_RE = /^Keyboard:\s*enter\s+Select\b/i
const CONVERSATION_PICKER_META_RE = /\s{2,}(\d+\s+steps?)(?:\s{2,}(.+))?$/i

function detectTerminalConversationPicker(
  viewport: readonly string[],
  paneID: string,
): TerminalScreenQuestion | undefined {
  let footerIdx = -1
  for (let i = viewport.length - 1; i >= Math.max(0, viewport.length - 10); i -= 1) {
    if (CONVERSATION_PICKER_FOOTER_RE.test(viewport[i]!)) {
      footerIdx = i
      break
    }
  }
  if (footerIdx < 2) return undefined

  let headingIdx = -1
  for (let i = footerIdx - 1; i >= Math.max(0, footerIdx - 20); i -= 1) {
    const line = viewport[i]!
    if (/^Conversations$/i.test(line) || /^Type to search conversations\b/i.test(line)) {
      headingIdx = i
      break
    }
  }
  if (headingIdx < 0) return undefined

  let startIdx = headingIdx + 1
  if (startIdx < footerIdx && /^Type to search conversations\b/i.test(viewport[startIdx]!)) {
    startIdx += 1
  }

  const options: PendingQuestionOption[] = []
  let selectedIndex = 0
  let sawSelected = false

  for (let i = startIdx; i < footerIdx && options.length < 12; i += 1) {
    let line = viewport[i]!
    if (!line || /^CLI\s+Other\b/i.test(line) || /^esc\s+Go\s+back\b/i.test(line)) continue
    const selectedMatch = line.match(/^[>❯▸›]\s*(.+)$/)
    if (selectedMatch?.[1]) {
      if (!sawSelected) {
        selectedIndex = options.length
        sawSelected = true
      }
      line = selectedMatch[1].trim()
    }
    let label = line
    let description: string | undefined
    const metaMatch = line.match(CONVERSATION_PICKER_META_RE)
    if (metaMatch && typeof metaMatch.index === "number" && metaMatch.index > 0) {
      label = line.slice(0, metaMatch.index).trim()
      const steps = metaMatch[1]?.trim()
      const recency = metaMatch[2]?.trim()
      description = [steps, recency].filter(Boolean).join(" · ")
    }
    if (!label) continue
    options.push(description ? { label, description } : { label })
  }

  if (options.length === 0) return undefined

  const digest = createHash("sha256")
    .update(JSON.stringify([paneID, "conversations", options.map((opt) => opt.label)]))
    .digest("hex")
    .slice(0, 10)

  return {
    selectedIndex,
    request: {
      id: `term_picker_${digest}`,
      step: 0,
      questions: [
        {
          header: "切换历史会话 (/resume)",
          question: "选择要恢复的历史对话（或取消以关闭面板）",
          multiSelect: false,
          custom: false,
          options,
        },
      ],
    },
  }
}

const MIAO_SESSION_PICKER_FOOTER_OPEN_RE = /(?:^|[·•]\s*)enter\s+(?:打开|open\b)/i
const MIAO_SESSION_PICKER_FOOTER_ACTIONS_RE =
  /(?:1-9\s*(?:固定槽|pinned)|\/\s*(?:搜索|search)|r\s*(?:重命名|rename)|p\s*(?:置顶|pin)|a\s*(?:归档|archive)|d\s*(?:删除|delete))/i
const MIAO_SESSION_PICKER_HEADING_RE =
  /^[┌╭─━═\s]*(?:会话|sessions)(?:\s*\([^)]*\))?[─━═┐╮\s]*$|(?:^|\s)[┌╭][─━═\s]*(?:会话|sessions)(?:\s*\([^)]*\))?[─━═┐╮\s]*$/i
const MIAO_SESSION_PICKER_SKIP_RE =
  /^(?:暂无会话|no\s+sessions?|没有匹配|no\s+matches?|\/\s*\S*|filter\s*:|搜索\s*:|esc\s+(?:关闭|close)|[└╰─━═┘╯]+)$/i

function detectTerminalMiaoSessionPicker(
  viewport: readonly string[],
  paneID: string,
): TerminalScreenQuestion | undefined {
  let footerIdx = -1
  for (let i = viewport.length - 1; i >= Math.max(0, viewport.length - 15); i -= 1) {
    const line = viewport[i]!
    if (MIAO_SESSION_PICKER_FOOTER_OPEN_RE.test(line) && MIAO_SESSION_PICKER_FOOTER_ACTIONS_RE.test(line)) {
      footerIdx = i
      break
    }
  }
  if (footerIdx < 1) return undefined

  let headingIdx = -1
  for (let i = footerIdx - 1; i >= Math.max(0, footerIdx - 24); i -= 1) {
    if (MIAO_SESSION_PICKER_HEADING_RE.test(viewport[i]!)) {
      headingIdx = i
      break
    }
  }

  let startIdx = headingIdx >= 0 ? headingIdx + 1 : Math.max(0, footerIdx - 12)
  if (headingIdx < 0) {
    // Without an explicit box header (e.g., scrolled off top), anchor to the
    // contiguous block of rows directly above the footer containing a cursor.
    let cursorIdx = -1
    for (let i = footerIdx - 1; i >= startIdx; i -= 1) {
      if (/^[▸>❯›]\s+\S/.test(viewport[i]!)) {
        cursorIdx = i
        break
      }
    }
    if (cursorIdx < 0) return undefined
    startIdx = cursorIdx
    while (startIdx > Math.max(0, footerIdx - 12)) {
      const prev = viewport[startIdx - 1]!
      if (!prev || MIAO_SESSION_PICKER_SKIP_RE.test(prev) || /^miao\s+v\d/i.test(prev) || /^[A-Za-z]:\\/.test(prev)) {
        break
      }
      startIdx -= 1
    }
  }

  const options: PendingQuestionOption[] = []
  let selectedIndex = 0
  let sawSelected = false

  for (let i = startIdx; i < footerIdx && options.length < 16; i += 1) {
    let line = viewport[i]!.replace(/[│┃║┘╯┐╮]+$/, "").trim()
    if (!line || MIAO_SESSION_PICKER_SKIP_RE.test(line)) continue
    const selectedMatch = line.match(/^[▸>❯›]\s*(.+)$/)
    if (selectedMatch?.[1]) {
      if (!sawSelected) {
        selectedIndex = options.length
        sawSelected = true
      }
      line = selectedMatch[1].trim()
    }
    let label = line
    let description: string | undefined
    const detailMatch = line.match(/\s{2,}(.+)$/)
    if (detailMatch && typeof detailMatch.index === "number" && detailMatch.index > 0) {
      label = line.slice(0, detailMatch.index).trim()
      description = detailMatch[1]?.trim() || undefined
    }
    if (!label || MIAO_SESSION_PICKER_SKIP_RE.test(label)) continue
    options.push(description ? { label, description } : { label })
  }

  if (options.length === 0) return undefined

  const digest = createHash("sha256")
    .update(JSON.stringify([paneID, "miao-sessions", options.map((opt) => opt.label)]))
    .digest("hex")
    .slice(0, 10)

  return {
    selectedIndex,
    request: {
      id: `term_picker_${digest}`,
      step: 0,
      questions: [
        {
          header: "切换历史会话 (/resume)",
          question: "选择要恢复的 miao 会话（或取消以关闭面板）",
          multiSelect: false,
          custom: false,
          options,
        },
      ],
    },
  }
}

export function extractMiaoSessionIDFromScreen(raw: string): string | undefined {
  const plain = stripAnsi(raw)
  const matches = [...plain.matchAll(/\bmiao\s+(?:--session|-s)\s+(ses_[A-Za-z0-9_-]+)/g)]
  return matches.at(-1)?.[1]
}

export function isSessionID(sessionID: string | undefined): sessionID is string {
  return typeof sessionID === "string" && sessionID.startsWith(PREFIX) && sessionID.length > PREFIX.length
}

export function paneIDFromSession(sessionID: string): string {
  return sessionID.slice(PREFIX.length)
}

export function formatPaneTitle(rawTitle: string, paneID: string): string {
  const trimmed = rawTitle.trim()
  if (!trimmed) return `[终端] ${paneID}`
  const dash = trimmed.match(/^(?:.+?[\\/])?(?:cmd\.exe|powershell\.exe|pwsh\.exe|bash|zsh|fish|sh)\s+-\s+(.+)$/i)
  if (dash?.[1]) return `[终端] ${dash[1].replace(/\s+/g, " ").trim()}`
  const base = trimmed.replace(/^.+[\\/]/, "").trim()
  return `[终端] ${base || paneID}`
}

export function stripAnsi(input: string): string {
  const cleaned = input
    .replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, "")
    .replace(/\x1b\[(?:\d+;\d+[Hf]|\d*[EF])/g, "\n")
    .replace(/\x1b\[(\d*)C/g, (_, n) => " ".repeat(Math.min(80, Math.max(1, Number(n || "1")))))
    .replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "")
    .replace(/\x1b[@-Z\\-_]/g, "")
    .replace(/\r\n/g, "\n")
  if (!cleaned.includes("\r")) return cleaned
  return cleaned
    .split("\n")
    .map((line) => {
      if (!line.includes("\r")) return line
      const parts = line.split("\r")
      for (let i = parts.length - 1; i >= 0; i -= 1) {
        if (parts[i]!.length > 0) return parts[i]!
      }
      return ""
    })
    .join("\n")
}

const SIDEBAR_MARKERS =
  /24H\s*·|工作区|模式\s+auto-approve|会话\s*·\s*用量|待办\s+\d+\/\d+|暂无用量|暂无待办|决策\s+\d+|辅助调用|未命中\s+\d+|ctrl\+x\s+b|隐藏侧栏|上下文[\d.]+|变更\s+\d+\s+个文件|输入\s+[\d.]+[kmg]?\s*·\s*输出|缓存\s+\d+%|openai-chat|^\s*(?:模型|活动|费用)\s*$|^\s*\[[✓!]\]\s/i

const HORIZONTAL_RULE = /^[\s─━═\-_=┄┅┈┉┌┐└┘╭╮╰╯├┤┬┴┼│┃║|+]+$/
const INPUT_BOX_FRAME = /^\s*(?:[┌└╭╰].*[─━═]{4,}.*[┐┘╮╯]?|┌(?:就绪|已工作.*))\s*$/
const FOOTER_NOISE =
  /(?:\?\s+for shortcuts|accept-edits\s*·|空闲\s*·|回复以继续|\[ssh-[^\]]+\]|ctrl\+o to expand|shift\+tab|^\s*>\s*$|^\s*[A-Za-z]:\\>\s*$)/i
const TOOL_PROGRESS_LINE =
  /^\s*(?:[○●▸▶✓✗]\s*(?:Thought|Ran|Explored|Edited|Read|Wrote|Searched|Listed|Updated|Created|Deleted|bash|todowrite|read_file|edit_file|write_file|run_command)\b|Thought\s*·|Running command|…\s*\+\d+\s+lines|\[exit code \d+\]|\[command timed out\])/i
const ACTIVE_PROGRESS_LINE =
  /^\s*(?:Running command|Thinking|Searching|Reading|Editing|正在(?:思考|查找|读取|修改|执行|连接|搜索)|[○●▸▶]\s*(?:Thought for|Ran\s+\d+|Explored\s+\d+|Edited\s+\d+))/i

function stripSidebarColumn(line: string): string {
  // Split-pane TUI layouts (such as miao's right sidebar) separate the main
  // transcript from sidebar widgets with `│` or `|`. Drop the sidebar side.
  const barIndex = line.search(/\s{2,}[│┃║|]\s/)
  if (barIndex >= 0) {
    const right = line.slice(barIndex).replace(/^\s*[│┃║|]\s*/, "")
    if (!right || right.length <= 52 || SIDEBAR_MARKERS.test(right) || /^[·▁▂▃▄▅▆▇█▸┌就绪\s]+$/.test(right)) {
      return line.slice(0, barIndex).trimEnd()
    }
  }
  const leadingBar = line.match(/^\s*[│┃║|]\s*(.*)$/)
  if (leadingBar?.[1] !== undefined) {
    const body = leadingBar[1].trim()
    if (!body || SIDEBAR_MARKERS.test(body)) return ""
    return body.replace(/\s*[│┃║|]\s*$/, "").trimEnd()
  }
  return line
}

function isJsonNoise(line: string): boolean {
  const trimmed = line.trim()
  if (trimmed.length < 2) return false
  if ((trimmed.startsWith("{") && trimmed.endsWith("}")) || (trimmed.startsWith("[{") && trimmed.endsWith("}]"))) {
    return trimmed.includes('":')
  }
  return false
}

export function cleanTerminalScreen(raw: string): Screen {
  const rawLines = stripAnsi(raw)
    .replace(/[─━═┄┅┈┉]{6,}/g, "\n")
    .split("\n")
    .map((line) => stripSidebarColumn(line).replace(/\s+$/, ""))
    .filter((line) => {
      const trimmed = line.trim()
      if (!trimmed) return true
      if (HORIZONTAL_RULE.test(trimmed)) return false
      if (INPUT_BOX_FRAME.test(trimmed)) return false
      if (FOOTER_NOISE.test(trimmed)) return false
      if (SIDEBAR_MARKERS.test(trimmed)) return false
      if (isJsonNoise(trimmed)) return false
      if (/^[·▁▂▃▄▅▆▇█░▓▒▸✓✔✗×•●○\s]+$/.test(trimmed)) return false
      return true
    })

  // Check if the tail ends with active in-progress agent output.
  let activity: string | undefined
  let tail = rawLines.length
  while (tail > 0 && !rawLines[tail - 1]!.trim()) tail -= 1
  if (tail > 0 && ACTIVE_PROGRESS_LINE.test(rawLines[tail - 1]!)) {
    const activeLine = rawLines[tail - 1]!.trim()
    activity = formatTerminalActivity(activeLine)
    while (
      tail > 0 &&
      (!rawLines[tail - 1]!.trim() ||
        TOOL_PROGRESS_LINE.test(rawLines[tail - 1]!) ||
        ACTIVE_PROGRESS_LINE.test(rawLines[tail - 1]!))
    ) {
      tail -= 1
    }
  }

  const contentLines = rawLines
    .slice(0, tail)
    .filter((line) => !TOOL_PROGRESS_LINE.test(line))
    .map((line) => line.replace(/^\s*[●•]\s+/, ""))
    .filter((line, index, all) => line.trim().length > 0 || (index > 0 && all[index - 1]!.trim().length > 0))

  const sliced = contentLines.length > MAX_SCREEN_LINES ? contentLines.slice(-MAX_SCREEN_LINES) : contentLines
  const joined = sliced.join("\n").trim()
  if (Buffer.byteLength(joined, "utf8") <= MAX_SCREEN_BYTES) {
    return {
      text: joined,
      ...(activity ? { activity } : {}),
      truncated: contentLines.length > MAX_SCREEN_LINES,
    }
  }
  const bytes = Buffer.from(joined, "utf8")
  const cut = bytes.subarray(bytes.length - MAX_SCREEN_BYTES).toString("utf8")
  const firstNewline = cut.indexOf("\n")
  return {
    text: firstNewline >= 0 ? cut.slice(firstNewline + 1) : cut,
    ...(activity ? { activity } : {}),
    truncated: true,
  }
}

function formatTerminalActivity(line: string): string {
  const cleaned = line
    .replace(/^[○●▸▶\s]+/, "")
    .replace(/\s*\(ctrl\+o to expand\)\s*/gi, "")
    .trim()
  if (/^Running command/i.test(cleaned)) return "正在执行命令…"
  if (/^Thought/i.test(cleaned)) return "正在思考分析…"
  if (/^Explored/i.test(cleaned)) return "正在查找代码…"
  if (/^Edited/i.test(cleaned)) return "正在修改文件…"
  if (/^Ran\b/i.test(cleaned)) return "正在执行命令…"
  return cleaned.length > 80 ? `${cleaned.slice(0, 77)}…` : cleaned
}

export function trimScreen(raw: string): Screen {
  return cleanTerminalScreen(raw)
}

export function extractUserRequest(content: string): string {
  const tagged = content.match(/<USER_REQUEST>\s*([\s\S]*?)\s*<\/USER_REQUEST>/)
  const body = (tagged?.[1] ?? content)
    .replace(/<ADDITIONAL_METADATA>[\s\S]*?<\/ADDITIONAL_METADATA>/g, "")
    .replace(/<CONTEXT_SUMMARY>[\s\S]*?<\/CONTEXT_SUMMARY>/g, "")
    .trim()
  return body
}

function unquoteArg(value: unknown): string {
  if (typeof value !== "string") return ""
  const trimmed = value.trim()
  if (trimmed.startsWith('"') && trimmed.endsWith('"')) {
    try {
      const parsed: unknown = JSON.parse(trimmed)
      if (typeof parsed === "string") return parsed
    } catch {
      return trimmed.slice(1, -1)
    }
  }
  return trimmed
}

function parseAgyQuestionRequest(tool: Record<string, unknown>, step: number): PendingQuestionRequest | undefined {
  const args = typeof tool.args === "object" && tool.args !== null ? (tool.args as Record<string, unknown>) : {}
  let list: unknown
  if (Array.isArray(args.questions)) {
    list = args.questions
  } else {
    const rawQuestions = unquoteArg(args.questions)
    if (!rawQuestions) return undefined
    try {
      list = JSON.parse(rawQuestions)
    } catch {
      return undefined
    }
  }
  if (!Array.isArray(list) || list.length === 0) return undefined
  const items: PendingQuestionItem[] = []
  for (const item of list) {
    if (typeof item !== "object" || item === null) continue
    const entry = item as Record<string, unknown>
    const q = typeof entry.question === "string" ? entry.question.trim() : ""
    if (!q) continue
    const header = typeof entry.header === "string" && entry.header.trim() ? entry.header.trim() : undefined
    const multiSelect = Boolean(entry.is_multi_select ?? entry.multiSelect)
    const custom = entry.custom !== false
    const options: PendingQuestionOption[] = []
    if (Array.isArray(entry.options)) {
      for (const rawOpt of entry.options) {
        if (typeof rawOpt === "string") {
          const label = rawOpt.trim()
          if (label) options.push({ label })
        } else if (typeof rawOpt === "object" && rawOpt !== null) {
          const optRow = rawOpt as Record<string, unknown>
          const label = typeof optRow.label === "string" ? optRow.label.trim() : ""
          const description =
            typeof optRow.description === "string" && optRow.description.trim() ? optRow.description.trim() : undefined
          if (label) options.push(description ? { label, description } : { label })
        }
      }
    }
    items.push({
      question: q,
      ...(header ? { header } : {}),
      multiSelect,
      custom,
      options,
    })
  }
  if (items.length === 0) return undefined
  return {
    id: `agy_q_${step}`,
    step,
    questions: items,
  }
}

function formatAgyQuestion(tool: Record<string, unknown>): string | undefined {
  const parsed = parseAgyQuestionRequest(tool, 0)
  if (!parsed) return undefined
  const blocks: string[] = []
  parsed.questions.forEach((entry, index) => {
    const header =
      parsed.questions.length > 1 ? `**提问 ${index + 1}**：${entry.question}` : `**提问**：${entry.question}`
    if (entry.options.length === 0) {
      blocks.push(header)
      return
    }
    blocks.push([header, ...entry.options.map((opt) => `- ${opt.label}`)].join("\n"))
  })
  return blocks.length > 0 ? blocks.join("\n\n") : undefined
}

function extractAgyQuestionAnswer(content: string): string | undefined {
  if (!content.includes("A1:")) return undefined
  const answers = content
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => /^A\d+:\s*\S/.test(line))
  return answers.length > 0 ? answers.join("\n") : undefined
}

function describeAgyTool(tool: Record<string, unknown>): string {
  const name = typeof tool.name === "string" ? tool.name : ""
  const args = typeof tool.args === "object" && tool.args !== null ? (tool.args as Record<string, unknown>) : {}
  const filePath = unquoteArg(args.Path)
  const fileName = filePath ? (filePath.split(/[\\/]/).filter(Boolean).pop() ?? "") : ""
  const summary = unquoteArg(args.toolSummary)
  const query = unquoteArg(args.query)
  if (name === "read_file") return fileName ? `正在查看 ${fileName}…` : "正在查看代码…"
  if (name === "edit_file" || name === "write_file") return fileName ? `正在修改 ${fileName}…` : "正在修改代码…"
  if (name === "run_command") return summary ? `正在执行：${summary}` : "正在执行命令…"
  if (name === "search_web") return query ? `正在搜索：${query}` : "正在联网搜索…"
  if (name === "manage_task") return "正在检查后台任务…"
  if (name === "invoke_subagent") return "正在协调子任务…"
  if (name === "update_steps") return "正在更新进度…"
  return name ? `正在调用 ${name}…` : "正在处理中…"
}

function pickPrimaryAgyTool(tools: readonly Record<string, unknown>[]): Record<string, unknown> {
  for (let i = tools.length - 1; i >= 0; i -= 1) {
    if (tools[i]?.name !== "update_steps") return tools[i]!
  }
  return tools[tools.length - 1]!
}

function detectScreenRunningActivity(plainScreen: string): string | undefined {
  const lines = plainScreen
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0)
  if (lines.length === 0) return undefined
  const tail = lines.slice(-12)
  if (!tail.some((line) => TUI_RUNNING_MARKER.test(line))) return undefined
  const cleaned = cleanTerminalScreen(plainScreen)
  return cleaned.activity ?? "正在处理中…"
}

const AI_TUI_TITLE = /\bagy\b|antigravity|\bgemini\b|\bclaude\b|\bcodex\b|\bmiao\b/i
const TUI_RUNNING_MARKER =
  /\besc to (?:cancel|interrupt)\b|\bctrl\+c to (?:cancel|interrupt)\b|[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]|^\s*Running command\b/i
const TUI_IDLE_MARKER =
  /\?\s*for shortcuts\b|Interrupted\s*·|What should Antigravity CLI do instead|Press Ctrl\+C again to exit/i
const SHELL_PROMPT_LINE = /^(?:PS\s+)?[A-Za-z]:\\[^>]*>\s*$|^(?:[\w.-]+@[\w.-]+:)?[~\/][^\s]*[$#%]\s*$/

export function isTerminalIdle(plainScreen: string): boolean {
  const lines = plainScreen
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0)
  if (lines.length === 0) return false
  const tail = lines.slice(-12)
  if (tail.some((line) => TUI_RUNNING_MARKER.test(line))) return false
  if (tail.some((line) => TUI_IDLE_MARKER.test(line))) return true
  const last = tail[tail.length - 1]
  return Boolean(last && SHELL_PROMPT_LINE.test(last))
}

export function isAiTuiPane(title: string, plainScreen: string): boolean {
  if (AI_TUI_TITLE.test(title)) return true
  const tail = plainScreen
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0)
    .slice(-12)
  return tail.some((line) => /\besc to (?:cancel|interrupt)\b|\?\s*for shortcuts\b|Antigravity CLI/i.test(line))
}

export function parseAgyTranscript(jsonl: string): {
  turns: TranscriptTurn[]
  activity?: string
  activityStep?: number
  pendingQuestion?: PendingQuestionRequest
  settled?: boolean
} {
  const turns: TranscriptTurn[] = []
  let activity: string | undefined
  let activityStep: number | undefined
  let pendingQuestion: PendingQuestionRequest | undefined
  let settled = false

  for (const line of jsonl.split("\n")) {
    const trimmed = line.trim()
    if (!trimmed || !trimmed.startsWith("{")) continue
    if (
      !trimmed.includes('"USER_INPUT"') &&
      !trimmed.includes('"PLANNER_RESPONSE"') &&
      !trimmed.includes('"SYSTEM_MESSAGE"') &&
      !trimmed.includes('"CHECKPOINT"') &&
      !trimmed.includes('"RUNNING"') &&
      !trimmed.includes('"CANCELED"') &&
      !trimmed.includes('"CANCELLED"') &&
      !trimmed.includes('"ERROR"') &&
      !trimmed.includes('"FAILED"') &&
      !trimmed.includes('"DONE"') &&
      !trimmed.includes('"COMPLETED"') &&
      !trimmed.includes("A1:") &&
      !trimmed.includes("User Skipped")
    ) {
      continue
    }
    let entry: Record<string, unknown>
    try {
      entry = JSON.parse(trimmed) as Record<string, unknown>
    } catch {
      continue
    }
    const step = typeof entry.step_index === "number" ? entry.step_index : undefined
    if (step === undefined) continue
    const timestamp =
      typeof entry.created_at === "string" && !Number.isNaN(Date.parse(entry.created_at))
        ? Date.parse(entry.created_at)
        : Date.now()
    const type = entry.type
    const source = entry.source
    const status = typeof entry.status === "string" ? entry.status : undefined
    const content = typeof entry.content === "string" ? entry.content : ""

    if (status === "CANCELED" || status === "CANCELLED" || status === "ERROR" || status === "FAILED") {
      activity = undefined
      activityStep = undefined
      pendingQuestion = undefined
      settled = true
      continue
    }

    if (type === "USER_INPUT" && source === "USER_EXPLICIT") {
      const cleaned = extractUserRequest(content)
      if (!cleaned) continue
      turns.push({ step, role: "user", text: cleaned, timestamp })
      activity = "正在思考分析…"
      activityStep = step
      pendingQuestion = undefined
      settled = false
      continue
    }

    if (type === "CHECKPOINT") {
      if (status === "RUNNING") {
        activity = "正在压缩上下文…"
        activityStep = step
        settled = false
      } else {
        activity = undefined
        activityStep = undefined
        pendingQuestion = undefined
        settled = true
      }
      continue
    }

    if (type === "SYSTEM_MESSAGE") {
      if (content.includes("finished with result") || content.includes("priority=MESSAGE_PRIORITY_HIGH")) {
        activity = "正在处理后台结果…"
        activityStep = step
        settled = false
      }
      continue
    }

    if (type === "PLANNER_RESPONSE") {
      if (status === "ERROR") {
        activity = undefined
        activityStep = undefined
        pendingQuestion = undefined
        settled = true
        continue
      }
      const reply = content.trim()
      const tools = Array.isArray(entry.tool_calls)
        ? entry.tool_calls.filter((item): item is Record<string, unknown> => typeof item === "object" && item !== null)
        : []
      const questionTool = tools.find((tool) => tool.name === "ask_question")
      if (questionTool) {
        const parsedQuestion = parseAgyQuestionRequest(questionTool, step)
        const formatted = formatAgyQuestion(questionTool)
        if (parsedQuestion) {
          pendingQuestion = parsedQuestion
        }
        if (reply) {
          turns.push({ step, role: "assistant", text: reply, timestamp })
          activity = undefined
          activityStep = undefined
          settled = true
          continue
        }
        if (formatted) {
          turns.push({ step, role: "assistant", text: formatted, timestamp })
          activity = undefined
          activityStep = undefined
          settled = true
          continue
        }
      }
      if (reply) {
        turns.push({ step, role: "assistant", text: reply, timestamp })
        pendingQuestion = undefined
        if (tools.length > 0) {
          // Interim status message paired with background tool calls: keep the
          // live indicator active at this step so mobile shows what is running.
          activity = describeAgyTool(pickPrimaryAgyTool(tools))
          activityStep = step
          settled = false
        } else {
          activity = undefined
          activityStep = undefined
          settled = true
        }
        continue
      }
      if (tools.length > 0) {
        pendingQuestion = undefined
        activity = describeAgyTool(pickPrimaryAgyTool(tools))
        activityStep = activityStep ?? step
        settled = false
      } else if (typeof entry.thinking === "string" && entry.thinking.trim()) {
        activity = "正在思考分析…"
        activityStep = activityStep ?? step
        settled = false
      }
      continue
    }

    if (type === "GENERIC") {
      if (status === "RUNNING") {
        activity = activity ?? "正在执行命令…"
        activityStep = activityStep ?? step
        settled = false
        continue
      }
      const answer = extractAgyQuestionAnswer(content)
      if (answer || content.includes("User Skipped")) {
        pendingQuestion = undefined
      }
      if (answer) {
        turns.push({ step, role: "user", text: answer, timestamp })
        activity = "正在思考分析…"
        activityStep = step
        settled = false
      }
    }
  }

  const sliced = turns.length > MAX_TRANSCRIPT_TURNS ? turns.slice(-MAX_TRANSCRIPT_TURNS) : turns
  return {
    turns: sliced,
    ...(activity ? { activity, activityStep } : {}),
    ...(pendingQuestion ? { pendingQuestion } : {}),
    ...(settled ? { settled: true } : {}),
  }
}

function renderSnapshotRows(rows: unknown): string[] {
  if (!Array.isArray(rows)) return []
  const lines: string[] = []
  for (const row of rows) {
    if (!Array.isArray(row)) continue
    let text = ""
    for (const seg of row) {
      if (typeof seg !== "object" || seg === null) continue
      const entry = seg as Record<string, unknown>
      const cell =
        typeof entry.cell === "object" && entry.cell !== null ? (entry.cell as Record<string, unknown>) : undefined
      if (typeof cell?.flags === "string" && cell.flags.includes("WIDE_CHAR_SPACER")) {
        continue
      }
      if (typeof entry.text === "string") {
        text += entry.text
      }
    }
    lines.push(text.replace(/\s+$/, ""))
  }
  while (lines.length > 0 && lines[lines.length - 1]!.trim().length === 0) {
    lines.pop()
  }
  return lines
}

export function extractHostSnapshotScreen(
  parsed: Record<string, unknown>,
): { readonly text: string; readonly isAlt: boolean } | undefined {
  const state =
    typeof parsed.state === "object" && parsed.state !== null ? (parsed.state as Record<string, unknown>) : undefined
  if (!state) return undefined
  const alt = typeof state.alt === "object" && state.alt !== null ? (state.alt as Record<string, unknown>) : undefined
  if (alt && Array.isArray(alt.rows)) {
    const altLines = renderSnapshotRows(alt.rows)
    if (altLines.some((line) => line.trim().length > 0)) {
      return { text: altLines.join("\n"), isAlt: true }
    }
  }
  const historyRows = Array.isArray(state.history) ? state.history.slice(-140) : []
  const main =
    typeof state.main === "object" && state.main !== null ? (state.main as Record<string, unknown>) : undefined
  const mainRows = main && Array.isArray(main.rows) ? main.rows : []
  const lines = renderSnapshotRows([...historyRows, ...mainRows])
  if (lines.some((line) => line.trim().length > 0)) {
    return { text: lines.join("\n"), isAlt: false }
  }
  return undefined
}

function extractCwdFromPaneTitle(rawTitle: string | undefined): string | undefined {
  if (!rawTitle) return undefined
  const colonIdx = rawTitle.lastIndexOf(":")
  const candidate = (colonIdx >= 0 ? rawTitle.slice(colonIdx + 1) : rawTitle).replace(/\s*[•*]\s*$/, "").trim()
  if (!candidate) return undefined
  if (candidate === "~") return os.homedir()
  if (candidate.startsWith("~/")) return path.join(os.homedir(), candidate.slice(2))
  if (candidate.startsWith("/") || /^[A-Za-z]:\\/.test(candidate)) return candidate
  return undefined
}

async function findLinuxPaneAgyArgs(pane: Pane, scrollbackDir?: string): Promise<string[] | undefined> {
  if (process.platform !== "linux") return undefined

  // 1. Prefer exact per-pane process tree lookup via `<paneID>.host.json`'s
  // mtty-ptyhost socket so multiple panes sharing the same cwd (e.g. `~`) or
  // custom titles (e.g. `shell 4`) never leak flags or conversation IDs across panes.
  let paneSocket: string | undefined
  if (scrollbackDir) {
    const rawHost = await readFile(path.join(scrollbackDir, `${pane.paneID}.host.json`), "utf8").catch(() => "")
    const parsedHost = rawHost ? parseJson(rawHost) : undefined
    if (typeof parsedHost?.socket === "string" && parsedHost.socket.length > 0) {
      paneSocket = parsedHost.socket
    }
  }

  const entries = await readdir("/proc").catch(() => [])
  if (paneSocket) {
    const procs = new Map<number, { ppid: number; args: string[] }>()
    const childrenByParent = new Map<number, number[]>()
    let ptyHostPid: number | undefined

    await Promise.all(
      entries.map(async (entry) => {
        if (!/^\d+$/.test(entry)) return
        const pid = Number(entry)
        const [rawCmdline, rawStat] = await Promise.all([
          readFile(`/proc/${entry}/cmdline`, "utf8").catch(() => ""),
          readFile(`/proc/${entry}/stat`, "utf8").catch(() => ""),
        ])
        if (!rawCmdline || !rawStat) return
        const closeParen = rawStat.lastIndexOf(")")
        if (closeParen < 0) return
        const rest = rawStat.slice(closeParen + 1).trim().split(/\s+/)
        const ppid = Number(rest[1])
        if (!Number.isFinite(ppid)) return
        const args = rawCmdline.split("\0").filter(Boolean)
        procs.set(pid, { ppid, args })
        const list = childrenByParent.get(ppid)
        if (list) list.push(pid)
        else childrenByParent.set(ppid, [pid])
        if (ptyHostPid === undefined && args.includes(paneSocket!)) {
          ptyHostPid = pid
        }
      }),
    )

    if (ptyHostPid !== undefined) {
      const queue = [...(childrenByParent.get(ptyHostPid) ?? [])]
      const visited = new Set<number>([ptyHostPid])
      while (queue.length > 0) {
        const current = queue.shift()!
        if (visited.has(current)) continue
        visited.add(current)
        const proc = procs.get(current)
        if (proc) {
          const bin = path.basename(proc.args[0] ?? "")
          if (bin === "agy") {
            return proc.args
          }
        }
        const kids = childrenByParent.get(current)
        if (kids) queue.push(...kids)
      }
      return undefined
    }
  }

  // 2. Fallback for environments without mtty host snapshots: match by pane cwd.
  const paneCwd = extractCwdFromPaneTitle(pane.rawTitle ?? pane.title)
  if (!paneCwd) return undefined
  const normalizedTarget = path.resolve(paneCwd)
  for (const entry of entries) {
    if (!/^\d+$/.test(entry)) continue
    const rawCmdline = await readFile(`/proc/${entry}/cmdline`, "utf8").catch(() => "")
    if (!rawCmdline || !rawCmdline.includes("agy")) continue
    const args = rawCmdline.split("\0").filter(Boolean)
    const bin = path.basename(args[0] ?? "")
    if (bin !== "agy") continue
    const cwd = await readlink(`/proc/${entry}/cwd`).catch(() => "")
    if (!cwd || path.resolve(cwd) !== normalizedTarget) continue
    return args
  }
  return undefined
}

function extractAgyResumeConversationID(args: readonly string[] | undefined): string | undefined {
  if (!args || args.length === 0) return undefined
  for (let i = 1; i < args.length; i += 1) {
    const arg = args[i] ?? ""
    if (arg === "--resume" || arg === "-r") {
      const next = (args[i + 1] ?? "").trim()
      if (/^[A-Za-z0-9_-]{8,128}$/.test(next)) return next
    } else if (arg.startsWith("--resume=")) {
      const value = arg.slice("--resume=".length).trim()
      if (/^[A-Za-z0-9_-]{8,128}$/.test(value)) return value
    }
  }
  return undefined
}

async function detectLinuxAgySkipPermissions(pane: Pane, scrollbackDir?: string): Promise<boolean> {
  const args = await findLinuxPaneAgyArgs(pane, scrollbackDir)
  return Boolean(args?.includes("--dangerously-skip-permissions"))
}

export function make(
  options: {
    cli?: string
    scrollbackDir?: string
    agyRoot?: string
    agyCli?: string
    miaoStorageDir?: string
    detectPaneSkipPermissions?: (pane: Pane) => Promise<boolean>
  } = {},
): Client {
  const cli = options.cli ?? resolveCli()
  const scrollback = options.scrollbackDir ?? defaultScrollbackDir()
  const agyRoot = options.agyRoot ?? defaultAgyRoot()
  const miaoStorageDir = options.miaoStorageDir ?? defaultMiaoStorageDir()
  let paneCache: { at: number; panes: Pane[] } | undefined
  let agyCatalogCache: { at: number; entries: readonly AgyModelCatalogEntry[] } | undefined
  let agyCatalogRefreshInFlight: Promise<readonly AgyModelCatalogEntry[]> | undefined
  const AGY_CATALOG_TTL_MS = 10 * 60_000
  const AGY_CATALOG_SOFT_WAIT_MS = 900
  const transcriptCache = new Map<
    string,
    { size: number; mtimeMs: number; parsed: ReturnType<typeof parseAgyTranscript> }
  >()
  const hostSnapshotCache = new Map<
    string,
    { size: number; mtimeMs: number; snapshot: { readonly text: string; readonly isAlt: boolean } | undefined }
  >()
  const paneSkipPermissions = new Map<string, boolean>()
  const answeredScreenQuestions = new Map<string, Set<string>>()
  const screenQuestionGen = new Map<string, number>()
  const screenQuestionPresent = new Map<string, boolean>()
  const bumpScreenQuestionGen = (paneID: string) => {
    screenQuestionGen.set(paneID, (screenQuestionGen.get(paneID) ?? 0) + 1)
    answeredScreenQuestions.delete(paneID)
  }
  const stripQuestionGen = (requestID: string | undefined): string | undefined =>
    requestID?.replace(/_g\d+$/, "")
  const markScreenQuestionAnswered = (paneID: string, requestID: string | undefined) => {
    if (!requestID) return
    let set = answeredScreenQuestions.get(paneID)
    if (!set) {
      set = new Set<string>()
      answeredScreenQuestions.set(paneID, set)
    }
    set.add(requestID)
    const baseID = stripQuestionGen(requestID)
    if (baseID) set.add(baseID)
    if (set.size > 32) {
      const oldest = set.values().next().value
      if (oldest) set.delete(oldest)
    }
  }
  const activeScreenQuestion = (rawScreen: string, paneID: string): TerminalScreenQuestion | undefined => {
    if (!rawScreen) {
      screenQuestionPresent.set(paneID, false)
      return undefined
    }
    const detected = detectTerminalScreenQuestion(rawScreen, paneID)
    const answered = answeredScreenQuestions.get(paneID)
    if (!detected) {
      screenQuestionPresent.set(paneID, false)
      if (answered && answered.size > 0) answered.clear()
      return undefined
    }
    const wasPresent = screenQuestionPresent.get(paneID) === true
    if (!wasPresent) {
      screenQuestionPresent.set(paneID, true)
      screenQuestionGen.set(paneID, (screenQuestionGen.get(paneID) ?? 0) + 1)
    }
    const gen = screenQuestionGen.get(paneID) ?? 1
    const baseID = detected.request.id
    const versionedID = gen > 1 ? `${baseID}_g${gen}` : baseID
    if (answered?.has(versionedID) || answered?.has(baseID)) return undefined
    return {
      ...detected,
      request: {
        ...detected.request,
        id: versionedID,
      },
    }
  }
  const checkPaneSkipPermissions = async (pane: Pane | undefined): Promise<boolean> => {
    if (!pane) return false
    const cached = paneSkipPermissions.get(pane.paneID)
    if (cached !== undefined) return cached
    if (options.detectPaneSkipPermissions) {
      return options.detectPaneSkipPermissions(pane).catch(() => false)
    }
    return detectLinuxAgySkipPermissions(pane, scrollback).catch(() => false)
  }

  const readCachedTranscript = async (candidate: { file: string; size: number; mtimeMs: number }) => {
    const cached = transcriptCache.get(candidate.file)
    if (cached && cached.size === candidate.size && cached.mtimeMs === candidate.mtimeMs) {
      return cached.parsed
    }
    const raw = await readTailUtf8(candidate.file, MAX_TRANSCRIPT_BYTES)
    if (!raw) return undefined
    const parsed = parseAgyTranscript(raw)
    transcriptCache.set(candidate.file, { size: candidate.size, mtimeMs: candidate.mtimeMs, parsed })
    return parsed
  }

  const readHostSnapshot = async (
    paneID: string,
  ): Promise<{ readonly text: string; readonly isAlt: boolean; readonly mtimeMs: number } | undefined> => {
    if (!scrollback) return undefined
    const file = path.join(scrollback, `${paneID}.host.json`)
    const info = await stat(file).catch(() => undefined)
    if (!info || !info.isFile() || info.size === 0 || info.size > 32 * 1024 * 1024) return undefined
    const cached = hostSnapshotCache.get(file)
    if (cached && cached.size === info.size && cached.mtimeMs === info.mtimeMs) {
      return cached.snapshot ? { ...cached.snapshot, mtimeMs: info.mtimeMs } : undefined
    }
    const raw = await readFile(file, "utf8").catch(() => "")
    const parsed = raw ? parseJson(raw) : undefined
    const snapshot = parsed ? extractHostSnapshotScreen(parsed) : undefined
    hostSnapshotCache.set(file, { size: info.size, mtimeMs: info.mtimeMs, snapshot })
    return snapshot ? { ...snapshot, mtimeMs: info.mtimeMs } : undefined
  }

  const readRawScreen = async (paneID: string): Promise<string> => {
    const [liveOut, hostSnap] = await Promise.all([
      cli ? runCli(cli, ["pane", "screen", "--pane", paneID], 1500) : Promise.resolve(undefined),
      readHostSnapshot(paneID),
    ])
    const parsed = liveOut ? parseJson(liveOut) : undefined
    const liveText = parsed && typeof parsed.text === "string" ? parsed.text : ""
    if (liveText.length > 0) {
      if (hostSnap?.isAlt) {
        const probeLines = hostSnap.text
          .split("\n")
          .map((line) => line.trim())
          .filter((line) => line.length >= 6)
          .slice(0, 3)
        const livePlain = stripAnsi(liveText)
        const liveHasAlt = probeLines.length > 0 && probeLines.some((line) => livePlain.includes(line))
        if (!liveHasAlt) {
          return hostSnap.text
        }
      }
      return liveText
    }
    if (hostSnap?.text) {
      return hostSnap.text
    }
    if (!scrollback) return ""
    return readFile(path.join(scrollback, `${paneID}.ansi`), "utf8").catch(() => "")
  }

  const resolveTranscript = async (
    pane: Pane,
    hint?: { activeAgent?: string; isAltScreen?: boolean },
  ): Promise<TranscriptSnapshot | undefined> => {
    const rawTitle = pane.rawTitle ?? pane.title
    const isAgyTitle = /\bagy\b|antigravity/i.test(rawTitle)

    const [rawScreen, hostSnap] = await Promise.all([
      readRawScreen(pane.paneID),
      hint?.isAltScreen === undefined ? readHostSnapshot(pane.paneID) : Promise.resolve(undefined),
    ])
    const plainScreen = stripAnsi(rawScreen)
    if (!plainScreen.trim() && !isAgyTitle && !pane.miaoSessionID) return undefined
    const isAltScreen = hint?.isAltScreen ?? hostSnap?.isAlt

    const detectedRuntime = detectTerminalRuntime({
      title: rawTitle,
      plainScreen,
      activeAgent: hint?.activeAgent,
      isAltScreen,
    })
    if (pane.miaoSessionID || detectedRuntime.id === "miao") {
      if (!miaoStorageDir) return undefined
      const matched = await resolveMiaoTranscriptFromStorage(miaoStorageDir, {
        plainScreen,
        miaoSessionID: pane.miaoSessionID,
        rawTitle,
      })
      if (!matched) return undefined
      const screenQuestion = activeScreenQuestion(rawScreen, pane.paneID)
      return {
        ...matched,
        ...(screenQuestion ? { pendingQuestion: screenQuestion.request } : {}),
      }
    }

    if (!agyRoot) return undefined
    const candidates = await listAgyTranscripts(agyRoot)
    if (candidates.length === 0) return undefined

    let paneAgyArgs: readonly string[] | undefined
    let paneAgyChecked = false
    const loadPaneAgyArgs = async () => {
      if (paneAgyChecked) return paneAgyArgs
      paneAgyChecked = true
      paneAgyArgs = await findLinuxPaneAgyArgs(pane, scrollback).catch(() => undefined)
      return paneAgyArgs
    }

    let mayBind = canPaneBindAgyTranscript({
      title: rawTitle,
      plainScreen,
      activeAgent: hint?.activeAgent,
      isAltScreen,
    })
    if (!mayBind) {
      const args = await loadPaneAgyArgs()
      if (args && args.length > 0) {
        mayBind = canPaneBindAgyTranscript({
          title: rawTitle,
          plainScreen,
          activeAgent: hint?.activeAgent,
          isAltScreen,
          hasAgyProcess: true,
        })
      }
    }
    if (!mayBind) return undefined

    const { titles, internalIds } = await readAgyMetadata(agyRoot)
    const currentPickerMatch = plainScreen.match(/\[CURRENT\]\s+([^\n]+?)(?:\s{2,}\d+\s+steps?.*)?$/m)
    const currentPickerTitle = currentPickerMatch?.[1]?.replace(/…$/, "").trim()

    // Prioritize top-level user conversations over internal subagent brains so
    // spawning 10+ subagents never pushes an active agy pane out of the scan window.
    // Rejoin hyphen-wrapped UUIDs (e.g. `4fcf4967-e458-4624-8dc6-\ne7f9018a9d2b`)
    // that narrow terminal panes split across two lines.
    const unwrappedForUuid = plainScreen.replace(/-\s*\r?\n\s*/g, "-")
    const screenUUIDs = new Set(
      Array.from(
        unwrappedForUuid.matchAll(/\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi),
        (match) => match[0].toLowerCase(),
      ),
    )
    const primaryCandidates = candidates.filter((entry) => !internalIds.has(entry.id))
    const scanOrder: typeof candidates = []
    const queued = new Set<string>()
    const enqueue = (entry: (typeof candidates)[number]) => {
      if (queued.has(entry.id)) return
      queued.add(entry.id)
      scanOrder.push(entry)
    }
    for (const entry of primaryCandidates) {
      if (screenUUIDs.has(entry.id.toLowerCase())) enqueue(entry)
    }
    for (const entry of primaryCandidates.slice(0, 40)) {
      enqueue(entry)
    }
    for (const entry of candidates) {
      if (screenUUIDs.has(entry.id.toLowerCase())) enqueue(entry)
    }

    let best: { id: string; score: number; parsed: ReturnType<typeof parseAgyTranscript> } | undefined
    let fallback: { id: string; parsed: ReturnType<typeof parseAgyTranscript> } | undefined

    for (const candidate of scanOrder) {
      const parsed = await readCachedTranscript(candidate)
      if (!parsed || parsed.turns.length === 0) continue
      if (!fallback && isAgyTitle && !internalIds.has(candidate.id)) fallback = { id: candidate.id, parsed }
      const candidateTitle = titles.get(candidate.id)?.trim()
      if (
        currentPickerTitle &&
        candidateTitle &&
        (candidateTitle === currentPickerTitle || candidateTitle.startsWith(currentPickerTitle))
      ) {
        best = { id: candidate.id, score: 10_000, parsed }
        break
      }
      const score = screenMatchScore(plainScreen, parsed.turns)
      if (score > 0 && (!best || score > best.score)) {
        best = { id: candidate.id, score, parsed }
      }
    }
    let chosen: { id: string; parsed: ReturnType<typeof parseAgyTranscript> } | undefined = best
    if (!chosen) {
      const paneArgs = await loadPaneAgyArgs()
      const resumeID = extractAgyResumeConversationID(paneArgs)
      if (resumeID) {
        const resumeCandidate = candidates.find((entry) => entry.id === resumeID)
        if (resumeCandidate) {
          const parsed = await readCachedTranscript(resumeCandidate)
          if (parsed && parsed.turns.length > 0) {
            chosen = { id: resumeCandidate.id, parsed }
          }
        }
      }
    }
    if (!chosen && !isFreshEmptyAgyScreen(plainScreen)) chosen = fallback
    if (!chosen) return undefined

    const title = titles.get(chosen.id)
    const screenIdle = isTerminalIdle(plainScreen)
    const screenQuestion = activeScreenQuestion(rawScreen, pane.paneID)
    const pendingQuestion = screenQuestion?.request ?? chosen.parsed.pendingQuestion
    // When the structured agy transcript has already settled (final assistant
    // reply without pending tool calls, or error/cancel), do not fall back to
    // detectScreenRunningActivity on pane.host.json, whose async flush can still
    // carry a stale spinner / "esc to cancel" footer for several seconds.
    const liveActivity =
      !screenIdle && !screenQuestion
        ? (chosen.parsed.activity ?? (chosen.parsed.settled ? undefined : detectScreenRunningActivity(plainScreen)))
        : undefined
    const lastTurnStep = chosen.parsed.turns[chosen.parsed.turns.length - 1]?.step ?? 0
    const liveStep = liveActivity ? (chosen.parsed.activityStep ?? lastTurnStep + 1) : undefined
    return {
      id: chosen.id,
      source: "agy",
      ...(title ? { title } : {}),
      turns: chosen.parsed.turns,
      ...(liveActivity ? { activity: liveActivity, activityStep: liveStep } : {}),
      ...(pendingQuestion ? { pendingQuestion } : {}),
    }
  }

  const listPanes = async (): Promise<Pane[]> => {
    if (!cli) return []
    const now = Date.now()
    if (paneCache && now - paneCache.at < PANE_LIST_TTL_MS) return paneCache.panes
    const [output, sessionsOutput, statesOutput] = await Promise.all([
      runCli(cli, ["pane", "list"], 1500),
      runCli(cli, ["agent", "sessions"], 1500),
      runCli(cli, ["state", "list"], 1500),
    ])
    if (!output) return paneCache?.panes ?? []
    const parsed = parseJson(output)
    const list = parsed && Array.isArray(parsed.panes) ? parsed.panes : []
    const miaoByPane = new Map<string, string>()
    const activeAgentByPane = new Map<string, string>()
    const parsedStates = statesOutput ? parseJson(statesOutput) : undefined
    const stateEntries = Array.isArray(parsedStates?.states) ? parsedStates.states : []
    for (const entry of stateEntries) {
      if (typeof entry !== "object" || entry === null) continue
      const row = entry as Record<string, unknown>
      if (typeof row.pane_id === "string" && row.pane_id.length > 0 && typeof row.agent === "string") {
        activeAgentByPane.set(row.pane_id, row.agent)
        if (row.agent === "miao" && typeof row.session_id === "string" && row.session_id.length > 0) {
          miaoByPane.set(row.pane_id, row.session_id)
        }
      }
    }
    const parsedSessions = sessionsOutput ? parseJson(sessionsOutput) : undefined
    const agentSessions = parsedSessions && Array.isArray(parsedSessions.sessions) ? parsedSessions.sessions : []
    for (const entry of agentSessions) {
      if (typeof entry !== "object" || entry === null) continue
      const row = entry as Record<string, unknown>
      if (
        row.agent === "miao" &&
        typeof row.pane_id === "string" &&
        row.pane_id.length > 0 &&
        typeof row.session_id === "string" &&
        row.session_id.length > 0
      ) {
        miaoByPane.set(row.pane_id, row.session_id)
      }
    }
    const panes = list
      .filter((entry): entry is Record<string, unknown> => typeof entry === "object" && entry !== null)
      .filter((entry) => entry.kind === "terminal" && typeof entry.id === "string" && entry.id.length > 0)
      .map((entry) => {
        const paneID = String(entry.id)
        const rawTitle = typeof entry.title === "string" ? entry.title : ""
        const title = formatPaneTitle(rawTitle, paneID)
        const miaoSessionID = miaoByPane.get(paneID)
        return {
          sessionID: `${PREFIX}${paneID}`,
          paneID,
          title,
          rawTitle,
          ...(miaoSessionID ? { miaoSessionID } : {}),
        }
      })
    const matched = await Promise.all(
      panes.map(async (pane) => {
        if (pane.miaoSessionID) return pane
        const rawScreen = await readRawScreen(pane.paneID).catch(() => "")
        const screenMiaoID = rawScreen ? extractMiaoSessionIDFromScreen(rawScreen) : undefined
        if (screenMiaoID) {
          return { ...pane, miaoSessionID: screenMiaoID }
        }
        if (!agyRoot && !miaoStorageDir) return pane
        const snapshot = await resolveTranscript(pane, { activeAgent: activeAgentByPane.get(pane.paneID) })
        if (!snapshot?.title) return pane
        return { ...pane, title: `[终端] ${snapshot.title}` }
      }),
    )
    paneCache = { at: now, panes: matched }
    return matched
  }

  return {
    listPanes,
    readScreen: async (paneID: string) => {
      const raw = await readRawScreen(paneID)
      if (!raw) return { text: "", truncated: false }
      return cleanTerminalScreen(raw)
    },
    readTranscript: resolveTranscript,
    sendPrompt: async (paneID: string, text: string) => {
      if (!cli) throw new Error("mtty-cli unavailable")
      const rawScreen = await readRawScreen(paneID)
      const plainScreen = stripAnsi(rawScreen)
      const trimmed = text.trim()
      // If the user runs `/resume` or `/sessions` while the picker is already open,
      // keep the picker open and bump its generation so mobile surfaces it cleanly
      // instead of sending Escape (which would close the picker).
      const lowerCmd = trimmed.toLowerCase()
      const existingPicker = detectTerminalScreenQuestion(rawScreen, paneID)
      if (lowerCmd === "/resume" || lowerCmd === "/sessions") {
        if (existingPicker?.request.id.startsWith("term_picker_")) {
          bumpScreenQuestionGen(paneID)
          return
        }
      }
      // Dismiss any leftover modal overlay (e.g. agy Models & Quota or open picker)
      // so typed prompts reach the input box instead of being swallowed by the overlay.
      if (hasModalDismissHint(plainScreen) || existingPicker?.request.id.startsWith("term_picker_")) {
        await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\x1b"], 2000).catch(() => {})
        await new Promise((resolve) => setTimeout(resolve, 200))
      }
      bumpScreenQuestionGen(paneID)
      let outbound = text
      if (trimmed && !trimmed.startsWith("/")) {
        const snippets = await loadMttySnippets()
        const exact = snippets.find((entry) => entry.name.toLowerCase() === trimmed.toLowerCase())
        if (exact) {
          const pane = paneCache?.panes.find((entry) => entry.paneID === paneID)
          if (!isAiTuiPane(pane?.rawTitle ?? pane?.title ?? "", plainScreen)) {
            outbound = exact.command
          }
        }
      }
      const sent = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", outbound], 3000)
      if (sent === undefined) throw new Error("mtty-cli pane send failed")
      await new Promise((resolve) => setTimeout(resolve, trimmed.startsWith("/") ? 100 : 60))
      const submitted = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\r"], 3000)
      if (submitted === undefined) throw new Error("mtty-cli pane submit failed")
      // Slash commands in AI TUIs (e.g. `/resume` in agy) often open an autocomplete
      // popup where the first Enter only confirms the completion; retry Enter once
      // if the command is still sitting unexecuted in the input box.
      if (trimmed.startsWith("/")) {
        await new Promise((resolve) => setTimeout(resolve, 320))
        const afterRaw = await readRawScreen(paneID).catch(() => "")
        const afterPlain = stripAnsi(afterRaw)
        const afterBottom = afterPlain
          .split("\n")
          .map((line) => line.trim())
          .filter(Boolean)
          .slice(-8)
        const stillInInput = afterBottom.some((line) => line.toLowerCase().endsWith(trimmed.toLowerCase()))
        if (stillInInput && !hasModalDismissHint(afterPlain) && !detectTerminalScreenQuestion(afterRaw, paneID)) {
          await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\r"], 3000).catch(() => {})
        }
      }
    },
    sendImmediate: async (paneID: string, text: string) => {
      if (!cli) throw new Error("mtty-cli unavailable")
      const rawScreen = await readRawScreen(paneID)
      const plainScreen = stripAnsi(rawScreen)
      const modalDismissed = hasModalDismissHint(plainScreen)
      if (modalDismissed) {
        await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\x1b"], 2000).catch(() => {})
        await new Promise((resolve) => setTimeout(resolve, 120))
      }
      const pane = paneCache?.panes.find((entry) => entry.paneID === paneID)
      const rawTitle = pane?.rawTitle ?? pane?.title ?? ""
      const hasAgyTranscript = pane
        ? (await resolveTranscript(pane).catch(() => undefined))?.source === "agy"
        : false
      const runtime = detectTerminalRuntime({ title: rawTitle, plainScreen, hasAgyTranscript })
      const trimmed = text.trim()
      if (runtime.id === "agy") {
        if (trimmed) {
          const sent = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", trimmed], 3000)
          if (sent === undefined) throw new Error("mtty-cli pane send failed")
          await new Promise((resolve) => setTimeout(resolve, 60))
        }
        // Alt+M triggers immediate send / steer in Antigravity CLI (Windows & Linux).
        const triggered = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\x1bm"], 3000)
        if (triggered === undefined) throw new Error("mtty-cli pane immediate send failed")
        return
      }
      if (trimmed) {
        if (!modalDismissed && plainScreen.trim() && !isTerminalIdle(plainScreen)) {
          const signal = isAiTuiPane(rawTitle, plainScreen) ? "\x1b" : "\x03"
          await runCli(cli, ["pane", "send", "--pane", paneID, "--data", signal], 2000).catch(() => {})
          await new Promise((resolve) => setTimeout(resolve, 120))
        }
        const sent = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", trimmed], 3000)
        if (sent === undefined) throw new Error("mtty-cli pane send failed")
        await new Promise((resolve) => setTimeout(resolve, 60))
      }
      const submitted = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\r"], 3000)
      if (submitted === undefined) throw new Error("mtty-cli pane submit failed")
    },
    createPane: async (cwd?: string): Promise<Pane | undefined> => {
      if (!cli) return undefined
      paneCache = undefined
      const before = await listPanes()
      const beforeIDs = new Set(before.map((entry) => entry.paneID))
      const normalizedCwd = normalizeDirPath(cwd)
      const waitForFreshPane = async (): Promise<Pane | undefined> => {
        const deadline = Date.now() + 2500
        while (Date.now() < deadline) {
          await new Promise((resolve) => setTimeout(resolve, 120))
          paneCache = undefined
          const current = await listPanes()
          const fresh = current.find((entry) => !beforeIDs.has(entry.paneID))
          if (fresh) return fresh
        }
        return undefined
      }
      const args = ["pane", "new"]
      if (normalizedCwd) args.push("--cwd", normalizedCwd)
      const created = await runCli(cli, args, 3000)
      if (created !== undefined) {
        const fresh = await waitForFreshPane()
        if (fresh) return fresh
      }
      // Fallback for older mtty binaries that do not yet expose `pane.new`:
      // open a fresh terminal tab via `agent.resume` using an uninstalled agent,
      // then clear the transient error so the pane starts at a clean shell prompt.
      const fallbackAgent = ["opencode", "claude", "codex"].find((bin) => !Bun.which(bin)) ?? "opencode"
      const tmpID = `mtty_newtab_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 6)}`
      const stateArgs = ["state", fallbackAgent, "--pane", tmpID, "--state", "idle", "--session", tmpID]
      if (normalizedCwd) stateArgs.push("--cwd", normalizedCwd)
      const recorded = await runCli(cli, stateArgs, 2000)
      if (recorded === undefined) return undefined
      const resumed = await runCli(cli, ["agent", "resume", "--session", tmpID], 2000)
      if (resumed === undefined) return undefined
      const fresh = await waitForFreshPane()
      if (!fresh) return undefined
      await new Promise((resolve) => setTimeout(resolve, 450))
      await runCli(cli, ["pane", "send", "--pane", fresh.paneID, "--data", "\x03"], 2000).catch(() => {})
      await new Promise((resolve) => setTimeout(resolve, 80))
      const clearCmd = process.platform === "win32" ? "cls\r" : "clear\r"
      await runCli(cli, ["pane", "send", "--pane", fresh.paneID, "--data", clearCmd], 2000).catch(() => {})
      paneCache = undefined
      return fresh
    },
    listDirectories: async (): Promise<DirectoryEntry[]> => {
      const results: DirectoryEntry[] = []
      const seen = new Set<string>()
      const addDir = (raw: string | undefined, customName?: string) => {
        const normalized = normalizeDirPath(raw)
        if (!normalized || !existsSync(normalized)) return
        const key = process.platform === "win32" ? normalized.toLowerCase() : normalized
        if (seen.has(key)) return
        seen.add(key)
        const trimmed = normalized.replace(/[\\/]+$/, "")
        const fallbackName = trimmed.split(/[\\/]/).filter(Boolean).at(-1) || normalized
        results.push({ id: normalized, name: customName ?? fallbackName, path: normalized })
      }
      const home = os.homedir()
      addDir(home, "主目录")
      if (cli) {
        const [sessionsOut, statesOut] = await Promise.all([
          runCli(cli, ["agent", "sessions"], 1500),
          runCli(cli, ["state", "list"], 1500),
        ])
        for (const rawOut of [sessionsOut, statesOut]) {
          const parsed = rawOut ? parseJson(rawOut) : undefined
          const rows = Array.isArray(parsed?.sessions)
            ? parsed.sessions
            : Array.isArray(parsed?.states)
              ? parsed.states
              : []
          for (const row of rows) {
            if (typeof row === "object" && row !== null && typeof (row as Record<string, unknown>).cwd === "string") {
              addDir(String((row as Record<string, unknown>).cwd))
            }
          }
        }
      }
      const roots = [
        path.join(home, "workspace"),
        path.join(home, "workspace", "github"),
        path.join(home, "projects"),
        path.join(home, "code"),
      ]
      for (const root of roots) {
        if (!existsSync(root)) continue
        addDir(root)
        const entries = await readdir(root, { withFileTypes: true }).catch(() => [])
        for (const entry of entries) {
          if (results.length >= 16) break
          if (!entry.isDirectory() || entry.name.startsWith(".")) continue
          addDir(path.join(root, entry.name))
        }
      }
      return results
    },
    listSnippets: loadMttySnippets,
    listQuestions: async (paneID: string): Promise<PendingQuestionRequest[]> => {
      const cached = paneCache?.panes.find((entry) => entry.paneID === paneID)
      const pane = cached ?? (await listPanes().catch(() => [])).find((entry) => entry.paneID === paneID)
      if (!pane) return []
      const rawScreen = await readRawScreen(paneID).catch(() => "")
      const screenQuestion = activeScreenQuestion(rawScreen, paneID)
      if (screenQuestion) return [screenQuestion.request]
      const snapshot = await resolveTranscript(pane).catch(() => undefined)
      return snapshot?.pendingQuestion ? [snapshot.pendingQuestion] : []
    },
    replyQuestion: async (
      paneID: string,
      input: { requestID: string; answers?: readonly (readonly string[])[]; reject?: boolean },
    ): Promise<void> => {
      if (!cli) throw new Error("mtty-cli unavailable")
      const sendKey = async (data: string, delayMs = 70) => {
        const res = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", data], 2500)
        if (res === undefined) throw new Error("mtty-cli pane send failed")
        if (delayMs > 0) await new Promise((resolve) => setTimeout(resolve, delayMs))
      }
      const rawScreen = await readRawScreen(paneID).catch(() => "")
      const screenQuestion = rawScreen ? detectTerminalScreenQuestion(rawScreen, paneID) : undefined
      if (input.reject) {
        markScreenQuestionAnswered(paneID, input.requestID)
        markScreenQuestionAnswered(paneID, screenQuestion?.request.id)
        await sendKey("\x1b", 120)
        paneCache = undefined
        transcriptCache.clear()
        return
      }
      if (screenQuestion && input.requestID === screenQuestion.request.id) {
        const item = screenQuestion.request.questions[0]!
        const chosen = (input.answers?.[0] ?? []).map((v) => v.trim()).filter(Boolean)
        let targetIdx = -1
        if (chosen[0]) {
          const exact = item.options.findIndex((opt) => opt.label === chosen[0])
          targetIdx =
            exact >= 0 ? exact : item.options.findIndex((opt) => opt.label.toLowerCase() === chosen[0]!.toLowerCase())
        }
        if (targetIdx < 0) {
          throw new Error("conflict")
        }
        markScreenQuestionAnswered(paneID, input.requestID)
        markScreenQuestionAnswered(paneID, screenQuestion.request.id)
        const delta = targetIdx - screenQuestion.selectedIndex
        if (delta > 0) {
          for (let step = 0; step < delta; step += 1) {
            await sendKey("\x1b[B", 60)
          }
        } else if (delta < 0) {
          for (let step = 0; step < -delta; step += 1) {
            await sendKey("\x1b[A", 60)
          }
        }
        await sendKey("\r", 150)
        paneCache = undefined
        transcriptCache.clear()
        return
      }
      if (
        input.requestID.startsWith("term_trust_") ||
        input.requestID.startsWith("term_perm_") ||
        input.requestID.startsWith("term_picker_")
      ) {
        throw new Error("conflict")
      }
      const cached = paneCache?.panes.find((entry) => entry.paneID === paneID)
      const pane = cached ?? (await listPanes().catch(() => [])).find((entry) => entry.paneID === paneID)
      const snapshot = pane ? await resolveTranscript(pane).catch(() => undefined) : undefined
      const pending = snapshot?.pendingQuestion
      const answers = input.answers ?? []
      if (!pending || pending.questions.length === 0) {
        transcriptCache.clear()
        throw new Error("conflict")
      }
      for (let qIdx = 0; qIdx < pending.questions.length; qIdx += 1) {
        const item = pending.questions[qIdx]!
        const chosen = (answers[qIdx] ?? []).map((v) => v.trim()).filter(Boolean)
        const findOptionIndex = (label: string): number => {
          const exact = item.options.findIndex((opt) => opt.label === label)
          if (exact >= 0) return exact
          const lower = label.toLowerCase()
          return item.options.findIndex((opt) => opt.label.toLowerCase() === lower)
        }
        if (item.multiSelect) {
          const optionIndices: number[] = []
          const customTexts: string[] = []
          for (const val of chosen) {
            const idx = findOptionIndex(val)
            if (idx >= 0) optionIndices.push(idx)
            else customTexts.push(val)
          }
          optionIndices.sort((a, b) => a - b)
          let cursor = 0
          for (const targetIdx of optionIndices) {
            while (cursor < targetIdx) {
              await sendKey("\x1b[B", 50)
              cursor += 1
            }
            await sendKey(" ", 60)
          }
          if (customTexts.length > 0 && item.custom) {
            const otherIdx = item.options.length
            while (cursor < otherIdx) {
              await sendKey("\x1b[B", 50)
              cursor += 1
            }
            await sendKey(customTexts.join("; "), 70)
          }
          await sendKey("\r", 150)
        } else {
          if (chosen.length === 1) {
            const first = chosen[0]!
            const matchedIdx = findOptionIndex(first)
            if (matchedIdx >= 0) {
              for (let step = 0; step < matchedIdx; step += 1) {
                await sendKey("\x1b[B", 50)
              }
              await sendKey("\r", 150)
            } else if (item.custom) {
              for (let step = 0; step < item.options.length; step += 1) {
                await sendKey("\x1b[B", 50)
              }
              await sendKey(first, 80)
              await sendKey("\r", 150)
            } else {
              await sendKey("\r", 150)
            }
          } else if (chosen.length > 1) {
            // User selected multiple choices (or option + custom text) on a single-select agy prompt.
            // Submit the combined answer via agy's "Other" row so none of the selections are lost.
            const combined = chosen.join("；")
            if (item.custom) {
              for (let step = 0; step < item.options.length; step += 1) {
                await sendKey("\x1b[B", 50)
              }
              await sendKey(combined, 80)
              await sendKey("\r", 150)
            } else {
              const matchedIdx = findOptionIndex(chosen[0]!)
              for (let step = 0; step < Math.max(0, matchedIdx); step += 1) {
                await sendKey("\x1b[B", 50)
              }
              await sendKey("\r", 150)
            }
          } else {
            await sendKey("\r", 150)
          }
        }
      }
      if (pending.questions.length > 1) {
        const afterPlain = stripAnsi(await readRawScreen(paneID))
        if (/\bsubmit\b|\bconfirm\b|提交/i.test(afterPlain)) {
          await sendKey("\r", 120)
        }
      }
      transcriptCache.clear()
    },
    runCommand: async (paneID: string, command: string): Promise<CommandOutput> => {
      if (!cli) throw new Error("mtty-cli unavailable")
      const normalized = normalizeCommandName(command)
      const panes = await listPanes().catch(() => paneCache?.panes ?? [])
      const pane = panes.find((entry) => entry.paneID === paneID)
      const rawTitle = pane?.rawTitle ?? pane?.title ?? ""
      let beforePlain = stripAnsi(await readRawScreen(paneID))
      const transcript = pane ? await resolveTranscript(pane).catch(() => undefined) : undefined
      const runtime = detectTerminalRuntime({
        title: rawTitle,
        plainScreen: beforePlain,
        hasAgyTranscript: transcript?.source === "agy",
      })
      const agent =
        runtime.id === "agy" ? { id: "agy", label: "Antigravity" } : detectAgentFromPane(rawTitle, beforePlain)

      // Query agy quota via its non-interactive `agy usage` CLI subcommand so
      // checking /usage works while a task is actively running and never sends
      // Escape or slash input into the live terminal pane.
      if (agent.id === "agy" && AGY_USAGE_COMMANDS.has(normalized)) {
        const agyBin = options.agyCli ?? resolveAgyCli()
        if (agyBin) {
          const rawUsage = await runCli(agyBin, ["usage"], 10_000)
          if (rawUsage && rawUsage.trim()) {
            return {
              rawText: rawUsage.trim(),
              agent,
            }
          }
        }
      }

      const tailLines = beforePlain
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean)
        .slice(-12)
      const busyByScreen =
        tailLines.length > 0 && !isTerminalIdle(beforePlain) && tailLines.some((line) => TUI_RUNNING_MARKER.test(line))
      if (Boolean(transcript?.activity) || busyByScreen) {
        return {
          rawText: "当前终端正在执行任务，请等待本轮结束后再执行该指令。",
          agent,
          busy: true,
        }
      }
      if (hasModalDismissHint(beforePlain)) {
        await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\x1b"], 2000).catch(() => {})
        await new Promise((resolve) => setTimeout(resolve, 120))
        beforePlain = stripAnsi(await readRawScreen(paneID))
      }

      const LOADING_RE = /(?:loading|fetching|正在加载|正在获取|[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏])/i
      const executeOnce = async (cmd: string, baselinePlain: string) => {
        const sent = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", cmd], 3000)
        if (sent === undefined) throw new Error("mtty-cli pane send failed")
        await new Promise((resolve) => setTimeout(resolve, 80))
        const submitted = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\r"], 3000)
        if (submitted === undefined) throw new Error("mtty-cli pane submit failed")

        const deadline = Date.now() + 3400
        let latestPlain = baselinePlain
        let lastPlain = baselinePlain
        let stableTicks = 0
        let retriedSubmit = false
        let startedAt = Date.now()

        while (Date.now() < deadline) {
          await new Promise((resolve) => setTimeout(resolve, 160))
          const currentRaw = await readRawScreen(paneID)
          const currentPlain = stripAnsi(currentRaw)
          latestPlain = currentPlain
          const overlay = extractCommandOverlay(baselinePlain, currentPlain, cmd)

          // Some TUIs (agy / Claude Code / Codex) accept the first Enter to confirm
          // the slash autocomplete popup and need a second Enter to execute.
          if (!retriedSubmit && Date.now() - startedAt >= 420) {
            const bottomLines = currentPlain
              .split("\n")
              .map((line) => line.trim())
              .filter(Boolean)
              .slice(-8)
            const stillInInput = bottomLines.some((line) => line.toLowerCase().endsWith(cmd.toLowerCase()))
            if ((currentPlain === baselinePlain || !overlay || stillInInput) && !hasModalDismissHint(currentPlain)) {
              retriedSubmit = true
              await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\r"], 3000)
              startedAt = Date.now()
              stableTicks = 0
              lastPlain = currentPlain
              continue
            }
          }

          const changed = currentPlain !== baselinePlain && overlay.length > 0
          if (changed && currentPlain === lastPlain && !LOADING_RE.test(overlay)) {
            stableTicks += 1
            if (stableTicks >= 2) break
          } else {
            stableTicks = 0
          }
          lastPlain = currentPlain
        }

        const overlay = extractCommandOverlay(baselinePlain, latestPlain, cmd)
        // Only send Escape when the screen actually shows a modal dismiss hint;
        // sending Escape blindly into an AI TUI interrupts active tasks.
        if (hasModalDismissHint(latestPlain)) {
          await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\x1b"], 2000).catch(() => {})
        }
        return { overlay, latestPlain }
      }
      let result = await executeOnce(normalized, beforePlain)
      if (
        normalized === "/usage" &&
        agent.id === "codex" &&
        (!result.overlay || isUnknownCommandOutput(result.overlay))
      ) {
        const refreshedBefore = stripAnsi(await readRawScreen(paneID))
        result = await executeOnce("/status", refreshedBefore)
      }
      return {
        rawText: result.overlay || "终端未返回可显示的命令输出。",
        agent,
      }
    },
    getSelection: async (paneID: string): Promise<SessionSelectionPayload> => {
      const [panes, rawScreen, rawStates, hostSnap] = await Promise.all([
        listPanes().catch(() => paneCache?.panes ?? []),
        readRawScreen(paneID),
        cli ? runCli(cli, ["state", "list"], 1500) : Promise.resolve(undefined),
        readHostSnapshot(paneID),
      ])
      const pane = panes.find((entry) => entry.paneID === paneID)
      const plainScreen = stripAnsi(rawScreen)
      const rawTitle = pane?.rawTitle ?? pane?.title ?? ""
      let activeAgent: string | undefined
      if (rawStates) {
        const parsed = parseJson(rawStates)
        const states = Array.isArray(parsed?.states) ? parsed.states : []
        const matched = states.find(
          (entry): entry is Record<string, unknown> =>
            typeof entry === "object" &&
            entry !== null &&
            (entry as Record<string, unknown>).pane_id === paneID &&
            typeof (entry as Record<string, unknown>).agent === "string",
        )
        if (matched && typeof matched.agent === "string") {
          activeAgent = matched.agent
        }
      }
      const hasAgyTranscript = pane
        ? (await resolveTranscript(pane, { activeAgent, isAltScreen: hostSnap?.isAlt }).catch(() => undefined))
            ?.source === "agy"
        : false
      const runtime = detectTerminalRuntime({
        title: rawTitle,
        plainScreen,
        hasAgyTranscript,
        activeAgent,
        isAltScreen: hostSnap?.isAlt,
      })
      const status = parseTerminalStatusLine(plainScreen)
      if (runtime.id === "agy") {
        const now = Date.now()
        let catalog = agyCatalogCache && now - agyCatalogCache.at < AGY_CATALOG_TTL_MS ? agyCatalogCache.entries : undefined
        if (!catalog) {
          const agyBin = options.agyCli ?? resolveAgyCli()
          if (agyBin) {
            if (!agyCatalogRefreshInFlight) {
              agyCatalogRefreshInFlight = runCli(agyBin, ["models"], 4500)
                .then((rawModels) => {
                  const parsed = rawModels ? parseAgyModelsOutput(rawModels) : []
                  const resolved = parsed.length > 0 ? parsed : fallbackAgyCatalog()
                  agyCatalogCache = { at: Date.now(), entries: resolved }
                  return resolved
                })
                .catch(() => fallbackAgyCatalog())
                .finally(() => {
                  agyCatalogRefreshInFlight = undefined
                })
            }
            const timed = await Promise.race([
              agyCatalogRefreshInFlight,
              new Promise<undefined>((resolve) => setTimeout(() => resolve(undefined), AGY_CATALOG_SOFT_WAIT_MS)),
            ])
            catalog = timed ?? agyCatalogCache?.entries ?? fallbackAgyCatalog()
          } else {
            catalog = fallbackAgyCatalog()
            agyCatalogCache = { at: now, entries: catalog }
          }
        }
        const defaults = await readAgySettingsDefaults(agyRoot)
        const skipPermissions = await checkPaneSkipPermissions(pane)
        return buildTerminalSelection({
          runtime,
          status: skipPermissions ? { ...status, mode: "skip-permissions" } : status,
          agyCatalog: catalog,
          settingsModel: defaults.model,
          settingsMode: defaults.mode,
        })
      }
      if (runtime.id === "codex") {
        const defaults = await readCodexConfigDefaults()
        return buildTerminalSelection({
          runtime,
          status: {
            ...status,
            ...(status.variant ? {} : defaults.variant ? { variant: defaults.variant } : {}),
          },
          settingsModel: defaults.model,
        })
      }
      return buildTerminalSelection({ runtime, status })
    },
    switchModel: async (paneID: string, modelID: string, variant?: string): Promise<void> => {
      if (!cli) throw new Error("mtty-cli unavailable")
      const panes = await listPanes().catch(() => paneCache?.panes ?? [])
      const pane = panes.find((entry) => entry.paneID === paneID)
      const rawScreen = await readRawScreen(paneID)
      const plainScreen = stripAnsi(rawScreen)
      const tailLines = plainScreen
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean)
        .slice(-12)
      if (
        tailLines.length > 0 &&
        !isTerminalIdle(plainScreen) &&
        tailLines.some((line) => TUI_RUNNING_MARKER.test(line))
      ) {
        throw new Error("terminal_busy")
      }
      const rawTitle = pane?.rawTitle ?? pane?.title ?? ""
      const hasAgyTranscript = pane
        ? (await resolveTranscript(pane).catch(() => undefined))?.source === "agy"
        : false
      const runtime = detectTerminalRuntime({ title: rawTitle, plainScreen, hasAgyTranscript })
      if (runtime.id === "terminal") {
        throw new Error("unsupported_runtime")
      }
      let command: string | undefined
      if (runtime.id === "agy") {
        const catalog = agyCatalogCache?.entries ?? fallbackAgyCatalog()
        command = resolveAgySwitchCommand(catalog, modelID, variant)?.command
      } else {
        const cleaned = modelID.replace(/[\r\n\x00-\x1f]/g, "").trim()
        if (cleaned) command = `/model ${cleaned}`
      }
      if (!command) throw new Error("invalid_model")
      const sent = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", command], 3000)
      if (sent === undefined) throw new Error("mtty-cli pane send failed")
      await new Promise((resolve) => setTimeout(resolve, 90))
      const submitted = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\r"], 3000)
      if (submitted === undefined) throw new Error("mtty-cli pane submit failed")
      await new Promise((resolve) => setTimeout(resolve, 320))
      const afterPlain = stripAnsi(await readRawScreen(paneID))
      const afterBottom = afterPlain
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean)
        .slice(-8)
      if (afterBottom.some((line) => line.toLowerCase().endsWith(command.toLowerCase()))) {
        await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\r"], 3000).catch(() => {})
        await new Promise((resolve) => setTimeout(resolve, 260))
      }
      const settledPlain = stripAnsi(await readRawScreen(paneID))
      if (hasModalDismissHint(settledPlain)) {
        await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\x1b"], 2000).catch(() => {})
      }
    },
    switchAgent: async (paneID: string, agent: string): Promise<void> => {
      if (!cli) throw new Error("mtty-cli unavailable")
      const targetMode = agent.trim().toLowerCase()
      if (!["skip-permissions", "default", "auto", "accept-edits", "plan"].includes(targetMode)) {
        throw new Error("invalid_agent")
      }
      const panes = await listPanes().catch(() => paneCache?.panes ?? [])
      const pane = panes.find((entry) => entry.paneID === paneID)
      const rawScreen = await readRawScreen(paneID)
      const plainScreen = stripAnsi(rawScreen)
      const screenQuestion = rawScreen ? detectTerminalScreenQuestion(rawScreen, paneID) : undefined
      const tailLines = plainScreen
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean)
        .slice(-12)
      if (
        !screenQuestion &&
        tailLines.length > 0 &&
        !isTerminalIdle(plainScreen) &&
        tailLines.some((line) => TUI_RUNNING_MARKER.test(line))
      ) {
        throw new Error("terminal_busy")
      }
      const rawTitle = pane?.rawTitle ?? pane?.title ?? ""
      const transcript = pane ? await resolveTranscript(pane).catch(() => undefined) : undefined
      const hasAgyTranscript = transcript?.source === "agy"
      const runtime = detectTerminalRuntime({ title: rawTitle, plainScreen, hasAgyTranscript })
      if (runtime.id !== "agy") {
        throw new Error("unsupported_runtime")
      }
      const currentlySkip = await checkPaneSkipPermissions(pane)
      if (targetMode === "skip-permissions" && currentlySkip) return
      if (targetMode === "skip-permissions" || currentlySkip) {
        const sendPaneData = async (data: string, delayMs = 90) => {
          const res = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", data], 2500)
          if (res === undefined) throw new Error("mtty-cli pane send failed")
          if (delayMs > 0) await new Promise((resolve) => setTimeout(resolve, delayMs))
        }
        const waitForShell = async (timeoutMs: number): Promise<boolean> => {
          const deadline = Date.now() + timeoutMs
          while (Date.now() < deadline) {
            const screen = stripAnsi(await readRawScreen(paneID))
            if (isAtBareShellPrompt(screen)) return true
            await new Promise((resolve) => setTimeout(resolve, 180))
          }
          return isAtBareShellPrompt(stripAnsi(await readRawScreen(paneID)))
        }
        if (screenQuestion || hasModalDismissHint(plainScreen)) {
          await sendPaneData("\x1b", 140)
        }
        await sendPaneData("/exit", 70)
        await sendPaneData("\r", 220)
        let atShell = await waitForShell(2200)
        if (!atShell) {
          await sendPaneData("\x03", 160)
          await sendPaneData("\x03", 220)
          atShell = await waitForShell(2000)
        }
        if (!atShell) {
          throw new Error("switch_agent_failed")
        }
        const modeFlag =
          targetMode === "skip-permissions"
            ? "--dangerously-skip-permissions"
            : targetMode === "default"
              ? ""
              : `--mode ${targetMode}`
        const conversationID =
          transcript?.id && /^[A-Za-z0-9_-]{8,128}$/.test(transcript.id) ? transcript.id : undefined
        const resumeFlag = conversationID
          ? `--resume ${conversationID}`
          : hasActiveAgyConversationOnScreen(plainScreen)
            ? "--continue"
            : ""
        const relaunchCmd = ["agy", modeFlag, resumeFlag].filter(Boolean).join(" ")
        await sendPaneData(relaunchCmd, 80)
        await sendPaneData("\r", 250)
        const startDeadline = Date.now() + 5000
        while (Date.now() < startDeadline) {
          const screen = stripAnsi(await readRawScreen(paneID))
          if (screen.trim() && !isAtBareShellPrompt(screen)) break
          await new Promise((resolve) => setTimeout(resolve, 220))
        }
        paneSkipPermissions.set(paneID, targetMode === "skip-permissions")
        paneCache = undefined
        transcriptCache.clear()
        return
      }
      const readMode = (screen: string) => parseTerminalStatusLine(screen).mode ?? "default"
      if (readMode(plainScreen) === targetMode) return
      for (let attempt = 0; attempt < 4; attempt += 1) {
        const sent = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\x1b[Z"], 2500)
        if (sent === undefined) throw new Error("mtty-cli pane send failed")
        await new Promise((resolve) => setTimeout(resolve, 240))
        const updatedPlain = stripAnsi(await readRawScreen(paneID))
        if (readMode(updatedPlain) === targetMode) return
      }
    },
    interrupt: async (paneID: string) => {
      if (!cli) throw new Error("mtty-cli unavailable")
      const rawScreen = await readRawScreen(paneID)
      const plainScreen = stripAnsi(rawScreen)
      if (plainScreen.trim() && isTerminalIdle(plainScreen)) return
      const pane = paneCache?.panes.find((entry) => entry.paneID === paneID)
      const rawTitle = pane?.rawTitle ?? pane?.title ?? ""
      // AI CLI TUIs (agy/gemini/claude/miao) cancel the active turn on Escape
      // without triggering the double Ctrl+C exit prompt.
      const signal = isAiTuiPane(rawTitle, plainScreen) ? "\x1b" : "\x03"
      const sent = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", signal], 3000)
      if (sent === undefined) throw new Error("mtty-cli pane interrupt failed")
    },
    openSession: async (sessionID: string, cwd: string) => {
      if (!cli || !/^[A-Za-z0-9_.-]+$/.test(sessionID)) return
      const stateArgs = ["state", "miao", "--pane", `remote_${sessionID}`, "--state", "idle", "--session", sessionID]
      if (cwd.trim()) stateArgs.push("--cwd", cwd.trim())
      await runCli(cli, stateArgs, 2000)
      await runCli(cli, ["agent", "resume", "--session", sessionID], 2000)
      paneCache = undefined
    },
    closePane: async (paneID: string) => {
      if (!cli) throw new Error("mtty-cli unavailable")
      const trimmed = paneID.trim()
      if (!trimmed) throw new Error("invalid pane id")
      const output = await runCli(cli, ["pane", "close", "--pane", trimmed], 3000)
      if (output === undefined) throw new Error("mtty-cli pane close failed")
      paneCache = undefined
      transcriptCache.clear()
    },
  }
}

const UPLOAD_ID_RE = /\bup_[a-f0-9]{12,}\b/gi
const ATTACHMENT_NOTE_LINE_RE = /^\[附件已保存到电脑:/i
const MARKDOWN_SEPARATOR_LINE_RE = /^[\s─━═\-|:+]+$/
const CJK_CHAR_RE = /[\u3400-\u9fff]/

function hasActiveAgyConversationOnScreen(plainScreen: string): boolean {
  const lines = plainScreen
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean)
  let promptIdx = lines.length
  for (let i = lines.length - 1; i >= Math.max(0, lines.length - 8); i -= 1) {
    if (/^[>❯](?:\s.*)?$/.test(lines[i] ?? "")) {
      promptIdx = i
      break
    }
  }
  const body = lines.slice(0, promptIdx)
  return body.some(
    (line) =>
      /^[>❯]\s+\S/.test(line) ||
      /^[●•]\s+\S/.test(line) ||
      /^Requesting permission for:/i.test(line) ||
      /^Run this command\?/i.test(line),
  )
}

function isFreshEmptyAgyScreen(plainScreen: string): boolean {
  return /\bAntigravity\s+CLI\b/i.test(plainScreen) && !hasActiveAgyConversationOnScreen(plainScreen)
}

function normalizeTranscriptProbeLine(line: string): string {
  return line
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/[*_`~]+/g, "")
    .replace(/^[#>*\-\s•●|]+/, "")
    .replace(/\s*\|\s*/g, " ")
    .trim()
}

function screenMatchScore(plainScreen: string, turns: readonly TranscriptTurn[]): number {
  const tail = plainScreen.slice(-6000).trim()
  if (!tail) return 0
  const compactScreen = tail.replace(/\s+/g, " ")
  const noSpaceScreen = tail.replace(/\s+/g, "")
  let score = 0
  for (const turn of turns.slice(-10).reverse()) {
    // Match unique upload IDs (e.g. `up_a690325f61d64fcb...`) across terminal wraps
    // so attachment-only turns pin accurately to their exact conversation instead of
    // matching generic `[附件已保存到电脑: /home/...` prefixes from other panes.
    const uploadIDs = turn.text.match(UPLOAD_ID_RE)
    if (uploadIDs) {
      let matchedUpload = false
      for (const id of uploadIDs) {
        if (noSpaceScreen.includes(id)) {
          score += 50
          matchedUpload = true
          break
        }
      }
      if (matchedUpload) continue
    }
    const lines = turn.text
      .split("\n")
      .map(normalizeTranscriptProbeLine)
      .filter(
        (line) =>
          line.length > 0 &&
          !MARKDOWN_SEPARATOR_LINE_RE.test(line) &&
          !ATTACHMENT_NOTE_LINE_RE.test(line) &&
          !/^(?:[A-Za-z]:\\|~\/|\/)/.test(line),
      )
    // Probe both the head and tail of each turn so long replies whose opening
    // lines scrolled above the terminal viewport still match via their bottom lines.
    const probeLines: string[] = []
    const seen = new Set<string>()
    for (const line of [...lines.slice(0, 3), ...lines.slice(-5)]) {
      if (seen.has(line)) continue
      seen.add(line)
      probeLines.push(line)
    }
    let matchedLine = false
    for (const line of probeLines) {
      if (line.length >= 12) {
        const probe = line.slice(0, 28).replace(/\s+/g, " ").trim()
        if (probe.length >= 12 && compactScreen.includes(probe)) {
          score += 1
          matchedLine = true
          break
        }
      } else if (
        turn.role === "user" &&
        (line.length >= 4 || (CJK_CHAR_RE.test(line) && line.length >= 2)) &&
        (compactScreen.includes(`> ${line}`) || compactScreen.includes(`❯ ${line}`))
      ) {
        score += 2
        matchedLine = true
        break
      }
      // Wrapped CJK / rendered markdown lines often break mid-sentence across terminal
      // columns (inserting newlines/spaces) and lose inline backticks/emphasis.
      const noSpaceLine = line.replace(/\s+/g, "")
      const minNoSpaceLen = CJK_CHAR_RE.test(noSpaceLine) ? 10 : 12
      if (noSpaceLine.length >= minNoSpaceLen) {
        const headProbe = noSpaceLine.slice(0, 24)
        const tailProbe = noSpaceLine.length > 24 ? noSpaceLine.slice(-24) : ""
        if (noSpaceScreen.includes(headProbe) || (tailProbe.length >= minNoSpaceLen && noSpaceScreen.includes(tailProbe))) {
          score += 1
          matchedLine = true
          break
        }
      }
    }
    if (matchedLine) continue
  }
  return score
}

async function listAgyTranscripts(
  root: string,
): Promise<Array<{ id: string; file: string; size: number; mtimeMs: number }>> {
  const brainDir = path.join(root, "brain")
  const entries = await readdir(brainDir, { withFileTypes: true }).catch(() => [])
  const found: Array<{ id: string; file: string; size: number; mtimeMs: number }> = []
  for (const entry of entries) {
    if (!entry.isDirectory()) continue
    const file = path.join(brainDir, entry.name, ".system_generated", "logs", "transcript.jsonl")
    const info = await stat(file).catch(() => undefined)
    if (!info || !info.isFile()) continue
    found.push({ id: entry.name, file, size: info.size, mtimeMs: info.mtimeMs })
  }
  found.sort((a, b) => b.mtimeMs - a.mtimeMs)
  return found
}

function parseAnnotationTitle(raw: string): string | undefined {
  const match = raw.match(/(?:^|\n)\s*title\s*:\s*"((?:[^"\\]|\\.)*)"/)
  if (!match?.[1]) return undefined
  try {
    const decoded = JSON.parse(`"${match[1]}"`)
    return typeof decoded === "string" && decoded.trim() ? decoded.trim() : undefined
  } catch {
    return match[1].trim() || undefined
  }
}

async function readAgyMetadata(root: string): Promise<{ titles: Map<string, string>; internalIds: Set<string> }> {
  const titles = new Map<string, string>()
  const internalIds = new Set<string>()
  const raw = await readFile(path.join(root, "cache", "conversation_metadata.json"), "utf8").catch(() => "")
  const parsed = raw ? parseJson(raw) : undefined
  const conversations =
    parsed && typeof parsed.conversations === "object" && parsed.conversations !== null
      ? (parsed.conversations as Record<string, unknown>)
      : undefined
  if (conversations) {
    for (const [id, value] of Object.entries(conversations)) {
      if (typeof value !== "object" || value === null) continue
      const row = value as Record<string, unknown>
      const summary = typeof row.summary === "object" && row.summary !== null ? (row.summary as Record<string, unknown>) : undefined
      if (row.is_internal === true || summary?.Internal === true) {
        internalIds.add(id)
      }
      const title = summary?.Title
      if (typeof title === "string" && title.trim()) titles.set(id, title.trim())
    }
  }
  // User-renamed titles in `annotations/<id>.pbtxt` take precedence over cached summaries.
  const annDir = path.join(root, "annotations")
  const annEntries = await readdir(annDir, { withFileTypes: true }).catch(() => [])
  for (const entry of annEntries) {
    if (!entry.isFile() || !entry.name.endsWith(".pbtxt")) continue
    const id = entry.name.slice(0, -".pbtxt".length)
    if (!id) continue
    const content = await readFile(path.join(annDir, entry.name), "utf8").catch(() => "")
    const title = content ? parseAnnotationTitle(content) : undefined
    if (title) titles.set(id, title)
  }
  return { titles, internalIds }
}

async function readTailUtf8(file: string, maxBytes: number): Promise<string> {
  const handle = await open(file, "r").catch(() => undefined)
  if (!handle) return ""
  try {
    const info = await handle.stat()
    if (info.size === 0) return ""
    const length = Math.min(info.size, maxBytes)
    const offset = info.size - length
    const buffer = Buffer.allocUnsafe(length)
    const { bytesRead } = await handle.read(buffer, 0, length, offset)
    const text = buffer.subarray(0, bytesRead).toString("utf8")
    if (offset === 0) return text
    const newline = text.indexOf("\n")
    return newline >= 0 ? text.slice(newline + 1) : text
  } finally {
    await handle.close()
  }
}

function defaultAgyRoot(): string | undefined {
  const explicit = process.env.ANTIGRAVITY_CLI_DIR?.trim()
  if (explicit && existsSync(explicit)) return explicit
  const candidate = path.join(os.homedir(), ".gemini", "antigravity-cli")
  return existsSync(candidate) ? candidate : undefined
}

function resolveAgyCli(): string | undefined {
  const fromPath = Bun.which("agy")
  if (fromPath) return fromPath
  const candidates =
    process.platform === "win32"
      ? [
          path.join(os.homedir(), ".local", "bin", "agy.exe"),
          path.join(os.homedir(), ".gemini", "antigravity-cli", "bin", "agy.exe"),
        ]
      : [
          path.join(os.homedir(), ".local", "bin", "agy"),
          path.join(os.homedir(), ".gemini", "antigravity-cli", "bin", "agy"),
        ]
  return candidates.find((candidate) => existsSync(candidate))
}

function resolveCli(): string | undefined {
  const explicit = process.env.MTTY_CLI_BIN?.trim()
  if (explicit && existsSync(explicit)) return explicit
  const fromPath = Bun.which("mtty-cli")
  if (fromPath) return fromPath
  if (process.platform === "win32") {
    const candidates = [
      "C:\\Program Files\\mtty\\bin\\mtty-cli.exe",
      process.env.LOCALAPPDATA ? path.join(process.env.LOCALAPPDATA, "mtty", "bin", "mtty-cli.exe") : "",
    ].filter(Boolean)
    return candidates.find((candidate) => existsSync(candidate))
  }
  if (process.platform === "darwin") {
    const app = "/Applications/mtty.app/Contents/MacOS/mtty-cli"
    if (existsSync(app)) return app
  }
  return undefined
}

function defaultScrollbackDir(): string | undefined {
  if (process.platform === "win32") {
    const local = process.env.LOCALAPPDATA?.trim()
    return local ? path.join(local, "mtty", "scrollback") : undefined
  }
  if (process.platform === "darwin") {
    return path.join(os.homedir(), "Library", "Application Support", "mtty", "scrollback")
  }
  const xdg = process.env.XDG_DATA_HOME?.trim()
  if (xdg) return path.join(xdg, "mtty", "scrollback")
  return path.join(os.homedir(), ".local", "share", "mtty", "scrollback")
}

async function runCli(cli: string, args: string[], timeoutMs: number): Promise<string | undefined> {
  const proc = Bun.spawn([cli, ...args], {
    stdout: "pipe",
    stderr: "ignore",
    stdin: "ignore",
    windowsHide: true,
  })
  const timer = setTimeout(() => {
    proc.kill()
  }, timeoutMs)
  try {
    const [text, code] = await Promise.all([new Response(proc.stdout).text(), proc.exited])
    return code === 0 ? text : undefined
  } catch {
    return undefined
  } finally {
    clearTimeout(timer)
  }
}

function normalizeDirPath(raw: string | undefined): string {
  const trimmed = raw?.trim() ?? ""
  if (!trimmed) return ""
  if (/^[A-Za-z]:$/.test(trimmed)) return `${trimmed}\\`
  return trimmed
}

function defaultMttySnippetsPath(): string {
  if (process.platform === "win32") {
    const appData = process.env.APPDATA?.trim() || path.join(os.homedir(), "AppData", "Roaming")
    return path.join(appData, "mtty", "snippets.toml")
  }
  const xdg = process.env.XDG_CONFIG_HOME?.trim()
  return path.join(xdg || path.join(os.homedir(), ".config"), "mtty", "snippets.toml")
}

export function parseMttySnippetsToml(raw: string): SnippetEntry[] {
  const results: SnippetEntry[] = []
  const blocks = raw.split(/^\s*\[\[snippet\]\]\s*$/m).slice(1)
  for (const block of blocks) {
    const nameMatch = block.match(/^\s*name\s*=\s*"((?:[^"\\]|\\.)*)"/m)
    const cmdMatch = block.match(/^\s*command\s*=\s*"((?:[^"\\]|\\.)*)"/m)
    if (!nameMatch?.[1] || !cmdMatch?.[1]) continue
    const unescape = (value: string) => value.replace(/\\"/g, '"').replace(/\\\\/g, "\\").replace(/\\n/g, "\n")
    const name = unescape(nameMatch[1]).trim()
    const command = unescape(cmdMatch[1]).trim()
    if (name && command) results.push({ name, command })
  }
  return results
}

async function loadMttySnippets(): Promise<SnippetEntry[]> {
  const raw = await readFile(defaultMttySnippetsPath(), "utf8").catch(() => "")
  return raw ? parseMttySnippetsToml(raw) : []
}

function defaultMiaoStorageDir(): string | undefined {
  const xdg = process.env.XDG_DATA_HOME?.trim()
  const primary = xdg ? path.join(xdg, "miao-engine", "storage") : path.join(os.homedir(), ".local", "share", "miao-engine", "storage")
  if (existsSync(primary)) return primary
  const localAppData = process.env.LOCALAPPDATA?.trim()
  if (localAppData) {
    const winFallback = path.join(localAppData, "miao-engine", "storage")
    if (existsSync(winFallback)) return winFallback
  }
  return undefined
}

export function readMiaoEngineTranscript(dbPath: string, sessionID: string): TranscriptSnapshot | undefined {
  let db: Database | undefined
  try {
    db = new Database(dbPath, { readonly: true })
    const sessionRow = db
      .query("SELECT id, title, updated_at_ms FROM engine_session WHERE id = ? LIMIT 1")
      .get(sessionID) as { id?: string; title?: string | null; updated_at_ms?: number | null } | null
    if (!sessionRow?.id) return undefined

    const eventRows = db
      .query(
        "SELECT seq, kind, data, recorded_at_ms FROM engine_event WHERE session_id = ? AND kind IN ('input.promoted','message.committed','run.started','run.finished','stop','tool.planned','session.renamed') ORDER BY seq ASC",
      )
      .all(sessionID) as Array<{ seq: number; kind: string; data: string; recorded_at_ms: number }>

    let title = typeof sessionRow.title === "string" && sessionRow.title.trim() ? sessionRow.title.trim() : undefined
    const turns: TranscriptTurn[] = []
    let running = false
    let latestTool: string | undefined
    let lastRunSeq = 0

    for (const row of eventRows) {
      const payload = parseJson(row.data)
      if (!payload) continue
      const ts = typeof row.recorded_at_ms === "number" ? row.recorded_at_ms : 0
      if (row.kind === "session.renamed" && typeof payload.title === "string" && payload.title.trim()) {
        title = payload.title.trim()
        continue
      }
      if (row.kind === "input.promoted") {
        const prompt = typeof payload.prompt === "string" ? payload.prompt.trim() : ""
        if (prompt) turns.push({ step: row.seq, role: "user", text: prompt, timestamp: ts })
        continue
      }
      if (row.kind === "message.committed") {
        const content = Array.isArray(payload.content) ? payload.content : []
        const textParts: string[] = []
        for (const item of content) {
          if (typeof item !== "object" || item === null) continue
          const part = item as Record<string, unknown>
          if (part.type === "reasoning" || part.type === "tool_use" || part.type === "tool_result") continue
          if (typeof part.text === "string" && part.text.trim()) {
            textParts.push(part.text.trim())
          }
        }
        const combined = textParts.join("\n\n").trim()
        if (combined) turns.push({ step: row.seq, role: "assistant", text: combined, timestamp: ts })
        continue
      }
      if (row.kind === "run.started") {
        running = true
        latestTool = undefined
        lastRunSeq = row.seq
        continue
      }
      if (row.kind === "tool.planned") {
        if (typeof payload.name === "string" && payload.name.trim()) latestTool = payload.name.trim()
        continue
      }
      if (row.kind === "run.finished" || row.kind === "stop") {
        running = false
        latestTool = undefined
      }
    }

    if (turns.length === 0) return undefined
    const sliced = turns.length > MAX_TRANSCRIPT_TURNS ? turns.slice(-MAX_TRANSCRIPT_TURNS) : turns
    const activity = running ? (latestTool ? `正在调用 ${latestTool}…` : "正在思考…") : undefined
    return {
      id: sessionID,
      source: "miao",
      ...(title ? { title } : {}),
      turns: sliced,
      ...(activity ? { activity, activityStep: lastRunSeq } : {}),
      settled: !running,
    }
  } catch {
    return undefined
  } finally {
    db?.close()
  }
}

export async function resolveMiaoTranscriptFromStorage(
  storageDir: string,
  input: { plainScreen: string; miaoSessionID?: string; rawTitle?: string },
): Promise<TranscriptSnapshot | undefined> {
  const entries = await readdir(storageDir, { withFileTypes: true }).catch(() => [])
  const dbFiles: Array<{ file: string; mtimeMs: number }> = []
  for (const entry of entries) {
    if (!entry.isFile() || !entry.name.endsWith(".db")) continue
    const file = path.join(storageDir, entry.name)
    const [info, walInfo] = await Promise.all([
      stat(file).catch(() => undefined),
      stat(`${file}-wal`).catch(() => undefined),
    ])
    if (!info || info.size < 4096) continue
    const effectiveMtime = Math.max(info.mtimeMs, walInfo?.mtimeMs ?? 0)
    dbFiles.push({ file, mtimeMs: effectiveMtime })
  }
  dbFiles.sort((a, b) => b.mtimeMs - a.mtimeMs)

  const trimmedTitle = (input.rawTitle ?? "").replace(/[….]+$/, "").trim()
  const nonGenericTitle = trimmedTitle.length >= 2 && trimmedTitle.toLowerCase() !== "miao" ? trimmedTitle : undefined
  let best: { snapshot: TranscriptSnapshot; score: number; updatedAt: number } | undefined

  for (const candidate of dbFiles.slice(0, 30)) {
    let db: Database | undefined
    let sessionRows: Array<{ id: string; title: string | null; updated_at_ms: number | null }> = []
    try {
      db = new Database(candidate.file, { readonly: true })
      if (input.miaoSessionID) {
        const direct = readMiaoEngineTranscript(candidate.file, input.miaoSessionID)
        if (direct) return direct
      }
      sessionRows = db
        .query("SELECT id, title, updated_at_ms FROM engine_session ORDER BY updated_at_ms DESC LIMIT 8")
        .all() as Array<{ id: string; title: string | null; updated_at_ms: number | null }>
    } catch {
      continue
    } finally {
      db?.close()
    }

    for (const row of sessionRows) {
      if (!row?.id) continue
      const parsed = readMiaoEngineTranscript(candidate.file, row.id)
      if (!parsed || parsed.turns.length === 0) continue
      let score = screenMatchScore(input.plainScreen, parsed.turns)
      if (
        score > 0 &&
        nonGenericTitle &&
        parsed.title &&
        (parsed.title === nonGenericTitle || parsed.title.startsWith(nonGenericTitle))
      ) {
        score += 10
      }
      const updatedAt = typeof row.updated_at_ms === "number" ? row.updated_at_ms : 0
      if (score > 0 && (!best || score > best.score || (score === best.score && updatedAt > best.updatedAt))) {
        best = { snapshot: parsed, score, updatedAt }
      }
    }
  }
  return best?.snapshot
}

function parseJson(text: string): Record<string, unknown> | undefined {
  try {
    const value: unknown = JSON.parse(text)
    return typeof value === "object" && value !== null && !Array.isArray(value)
      ? (value as Record<string, unknown>)
      : undefined
  } catch {
    return undefined
  }
}
