import type {
  EngineEvent,
  EngineRecoveryCall,
  EngineSessionStateDocument,
  EngineTodoItem,
} from "@miao/app"

export type SessionGoalState = {
  objective?: string
  status?: string
  completedCount: number
  openCount: number
  totalCount: number
  progressPct: number
  openSteps: string[]
  interrupted: boolean
  interruptedReason?: string
  interruptedSeq?: number
  unresolvedRecoveries: EngineRecoveryCall[]
  needsResume: boolean
}

const AUTO_RESUME_KEY = "miao.desktop.auto-resume-interrupted.v1"

export function loadAutoResumeEnabled(): boolean {
  try {
    return localStorage.getItem(AUTO_RESUME_KEY) === "true"
  } catch {
    return false
  }
}

export function saveAutoResumeEnabled(enabled: boolean): void {
  try {
    localStorage.setItem(AUTO_RESUME_KEY, enabled ? "true" : "false")
  } catch {}
}

function firstUserObjective(events: ReadonlyArray<EngineEvent>): string | undefined {
  for (const ev of events) {
    const data = (ev.data ?? {}) as Record<string, unknown>
    if (ev.kind === "input.promoted" && typeof data.prompt === "string" && data.prompt.trim()) {
      const firstLine = data.prompt
        .split(/\r?\n/)
        .map((line) => line.trim())
        .find((line) => line.length > 0 && !line.startsWith("Referenced context:") && !line.startsWith("- @"))
      if (firstLine) return firstLine.slice(0, 200)
    }
  }
  return undefined
}

/**
 * Folds durable goal metadata, todo progress, run failure/interruption signals,
 * and unresolved tool recoveries into one structured recovery state.
 */
export function deriveSessionGoalState(input: {
  sessionState?: EngineSessionStateDocument
  events: ReadonlyArray<EngineEvent>
  todos: ReadonlyArray<EngineTodoItem>
  recoveries: ReadonlyArray<EngineRecoveryCall>
  isRunning: boolean
}): SessionGoalState {
  const sorted = [...input.events].sort((a, b) => a.seq - b.seq)
  const explicitObjective = input.sessionState?.goal?.value?.objective?.trim()
  const objective = explicitObjective || firstUserObjective(sorted)
  const status = input.sessionState?.goal?.value?.status?.trim() || undefined

  const completedCount = input.todos.filter((item) => item.status === "completed").length
  const openItems = input.todos.filter((item) => item.status !== "completed" && item.status !== "cancelled")
  const openCount = openItems.length
  const totalCount = input.todos.length
  const progressPct = totalCount > 0 ? Math.round((completedCount / totalCount) * 100) : 0
  const openSteps = openItems
    .map((item) => (item.content ?? "").trim())
    .filter((text) => text.length > 0)
    .slice(0, 8)

  const unresolvedRecoveries = input.recoveries.filter((call) => !call.resolution)

  let interrupted = false
  let interruptedReason: string | undefined
  let interruptedSeq: number | undefined

  if (!input.isRunning) {
    for (let i = sorted.length - 1; i >= 0; i -= 1) {
      const ev = sorted[i]
      const data = (ev.data ?? {}) as Record<string, unknown>
      if (ev.kind === "run.started") break
      if (ev.kind === "stop_failure") {
        interrupted = true
        interruptedSeq = ev.seq
        const msg = typeof data.message === "string" ? data.message.trim() : ""
        if (msg) interruptedReason = msg
        continue
      }
      if (ev.kind === "run.finished") {
        const reason = typeof data.reason === "string" ? data.reason : ""
        if (reason && reason !== "completed") {
          interrupted = true
          interruptedSeq = interruptedSeq ?? ev.seq
          const detail = typeof data.message === "string" ? data.message.trim() : ""
          interruptedReason = interruptedReason || detail || reason
        }
        break
      }
    }
  }

  const needsResume =
    !input.isRunning && (unresolvedRecoveries.length > 0 || (interrupted && (openCount > 0 || Boolean(explicitObjective))))

  return {
    objective,
    status,
    completedCount,
    openCount,
    totalCount,
    progressPct,
    openSteps,
    interrupted,
    interruptedReason,
    interruptedSeq,
    unresolvedRecoveries,
    needsResume,
  }
}

export function buildGoalResumePrompt(state: SessionGoalState, isZh: boolean): string {
  const lines: string[] = [
    isZh
      ? "上次任务在执行中途被中断，请直接从当前断点继续推进并完成剩余目标："
      : "The previous run was interrupted before completion. Please resume from the current state and finish the remaining work:",
  ]
  if (state.objective) {
    lines.push(isZh ? `- 核心目标：${state.objective}` : `- Objective: ${state.objective}`)
  }
  if (state.openSteps.length > 0) {
    lines.push(isZh ? "- 尚未完成的步骤：" : "- Remaining steps:")
    for (const step of state.openSteps) {
      lines.push(`  - ${step}`)
    }
  }
  if (state.interruptedReason) {
    lines.push(isZh ? `- 上次中断原因：${state.interruptedReason}` : `- Previous interruption: ${state.interruptedReason}`)
  }
  return lines.join("\n")
}
