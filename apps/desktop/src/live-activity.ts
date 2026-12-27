import type { ToolCallEntry } from "./events"

export type LiveProgressEventLike = {
  kind?: string
  [key: string]: unknown
}

export type LiveProgressPhase = "idle" | "submitting" | "waiting" | "thinking" | "text" | "tool_args"

export type LiveProgressUpdate = {
  phase?: LiveProgressPhase
  toolName?: string
  toolArgBytes?: number
  toolOutputLine?: string
}

export type LiveActivityBanner = {
  title: string
  detail?: string
  outputLine?: string
  toolCount?: number
  elapsedLabel?: string
}

const ANSI_RE = /\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g

function cleanSingleLine(raw: string, maxLen = 96): string {
  const cleaned = raw.replace(ANSI_RE, "").replace(/\s+/g, " ").trim()
  if (!cleaned) return ""
  return cleaned.length > maxLen ? `${cleaned.slice(0, maxLen - 1)}…` : cleaned
}

export function formatElapsedDuration(seconds: number): string {
  const safe = Math.max(0, Math.floor(seconds))
  if (safe < 60) return `${safe}s`
  const mins = Math.floor(safe / 60)
  const secs = safe % 60
  return `${mins}m ${String(secs).padStart(2, "0")}s`
}

export function describeToolActivity(
  tool: string,
  resource: string | undefined,
  isZh: boolean,
): { title: string; detail?: string } {
  const lower = tool.toLowerCase()
  const detail = resource ? cleanSingleLine(resource, 88) : undefined

  if (lower.includes("render") || lower.includes("image") || lower.includes("draw") || lower.includes("chart") || lower.includes("svg")) {
    return { title: isZh ? `正在渲染图像 (${tool})` : `Rendering visual (${tool})`, detail }
  }
  if (lower.includes("bash") || lower.includes("shell") || lower.includes("command") || lower.includes("exec") || lower.includes("terminal") || lower === "run") {
    return { title: isZh ? "正在执行命令" : "Running command", detail }
  }
  if (lower.includes("write") || lower.includes("edit") || lower.includes("patch") || lower.includes("replace") || lower.includes("apply")) {
    return { title: isZh ? "正在写入代码" : "Editing file", detail }
  }
  if (lower.includes("read") || lower.includes("view") || lower.includes("cat") || lower.includes("stat")) {
    return { title: isZh ? "正在读取文件" : "Reading file", detail }
  }
  if (lower.includes("grep") || lower.includes("search") || lower.includes("find") || lower.includes("glob") || lower.includes("list")) {
    if (lower.includes("web")) {
      return { title: isZh ? "正在联网检索" : "Searching the web", detail }
    }
    return { title: isZh ? "正在检索代码" : "Searching workspace", detail }
  }
  if (lower.includes("fetch") || lower.includes("browser") || lower.includes("http")) {
    return { title: isZh ? "正在访问网页" : "Fetching web page", detail }
  }
  if (lower.includes("subagent") || lower.includes("agent") || lower.includes("task") || lower.includes("spawn")) {
    return { title: isZh ? "正在运行子代理任务" : "Running subagent", detail }
  }
  if (lower.includes("pdf") || lower.includes("ocr") || lower.includes("office") || lower.includes("doc")) {
    return { title: isZh ? `正在处理文档 (${tool})` : `Processing document (${tool})`, detail }
  }
  return { title: isZh ? `正在执行 ${tool}` : `Running ${tool}`, detail }
}

export function extractLiveProgressUpdate(event: LiveProgressEventLike): LiveProgressUpdate | undefined {
  const rec = event

  if (event.kind === "tool.progress") {
    const raw =
      typeof rec.output === "string"
        ? rec.output
        : typeof (rec.data as Record<string, unknown> | undefined)?.output === "string"
          ? String((rec.data as Record<string, unknown>).output)
          : ""
    const lines = raw
      .replace(ANSI_RE, "")
      .split(/\r?\n|\r/)
      .map((line) => line.trim())
      .filter(Boolean)
    const last = lines.at(-1)
    if (!last) return undefined
    return { toolOutputLine: cleanSingleLine(last, 100) }
  }

  if (event.kind === "text.delta") {
    return { phase: "text" }
  }
  if (event.kind === "reasoning.delta") {
    return { phase: "thinking" }
  }

  if (event.kind === "provider.delta") {
    const data = rec.data as Record<string, unknown> | undefined
    const delta = (data?.delta ?? data) as Record<string, unknown> | undefined
    const kind = String(delta?.kind ?? delta?.type ?? "").toLowerCase()
    if (kind === "text.delta" || kind === "text_delta") return { phase: "text" }
    if (kind === "reasoning.delta" || kind === "thinking_delta") return { phase: "thinking" }
    if (kind.includes("tool") || kind.includes("input_json") || kind.includes("function")) {
      const toolName =
        typeof delta?.name === "string"
          ? delta.name
          : typeof delta?.tool === "string"
            ? delta.tool
            : undefined
      const chunk =
        typeof delta?.text === "string"
          ? delta.text
          : typeof delta?.partial_json === "string"
            ? delta.partial_json
            : typeof delta?.arguments === "string"
              ? delta.arguments
              : ""
      return {
        phase: "tool_args",
        toolName,
        toolArgBytes: chunk.length,
      }
    }
  }

  return undefined
}

export function deriveLiveActivityBanner(input: {
  running: boolean
  submitting: boolean
  activeTools: ReadonlyArray<ToolCallEntry>
  retryNotice?: { attempt: number; reason: string }
  livePhase: LiveProgressPhase
  liveToolName?: string
  liveToolArgBytes: number
  liveToolOutputLine?: string
  streamingText: string
  streamingThinking: string
  elapsedSec: number
  isZh: boolean
}): LiveActivityBanner | undefined {
  if (!input.running && !input.submitting) return undefined
  const elapsedLabel = input.elapsedSec > 0 ? formatElapsedDuration(input.elapsedSec) : undefined

  if (input.retryNotice) {
    return {
      title: input.isZh
        ? `正在重试（第 ${input.retryNotice.attempt} 次）`
        : `Retrying (attempt #${input.retryNotice.attempt})`,
      detail: cleanSingleLine(input.retryNotice.reason, 100),
      elapsedLabel,
    }
  }

  if (input.activeTools.length > 0) {
    const latest = input.activeTools[input.activeTools.length - 1]
    const described = describeToolActivity(latest.tool, latest.resource, input.isZh)
    return {
      title: described.title,
      detail: described.detail,
      outputLine: input.liveToolOutputLine,
      toolCount: input.activeTools.length > 1 ? input.activeTools.length : undefined,
      elapsedLabel,
    }
  }

  if (input.submitting && !input.running) {
    return {
      title: input.isZh ? "正在提交任务并唤醒引擎…" : "Submitting task to engine…",
      elapsedLabel,
    }
  }

  if (input.livePhase === "tool_args") {
    const target = input.liveToolName ? ` (${input.liveToolName})` : ""
    const sizeNote =
      input.liveToolArgBytes >= 1024
        ? `${(input.liveToolArgBytes / 1024).toFixed(1)} KB`
        : input.liveToolArgBytes > 0
          ? `${input.liveToolArgBytes} B`
          : undefined
    return {
      title: input.isZh ? `正在准备渲染 / 工具参数${target}…` : `Generating tool parameters${target}…`,
      detail: sizeNote
        ? input.isZh
          ? `模型正在持续输出内容（已接收 ${sizeNote}），完成后将立即执行`
          : `Streaming tool payload (${sizeNote} received)…`
        : input.isZh
          ? "模型正在构造渲染或工具调用内容，请稍候"
          : "Streaming structured tool call payload…",
      elapsedLabel,
    }
  }

  if (input.streamingText.trim().length > 0 || input.livePhase === "text") {
    return {
      title: input.isZh ? "正在生成回复…" : "Writing response…",
      elapsedLabel,
    }
  }

  if (input.streamingThinking.trim().length > 0 || input.livePhase === "thinking") {
    return {
      title: input.isZh ? "正在深度思考与规划…" : "Thinking…",
      elapsedLabel,
    }
  }

  return {
    title: input.isZh ? "正在等待模型响应…" : "Waiting for model response…",
    detail: input.isZh ? "任务仍在后台持续运行中，未中断" : "Task is actively running",
    elapsedLabel,
  }
}
