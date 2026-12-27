/**
 * Multi-Worktree Orchestrator Preset & Worker Tree helpers (Sprint 2).
 *
 * Structures parallel subagent decomposition with monotonic permission ceilings,
 * isolated worktrees, and post-completion synthesis into one unified Diff / PR.
 */

import type { SubagentCardItem } from "./subagent-panel"

export type WorkerTreeSummary = {
  total: number
  running: number
  stalled: number
  idle: number
  totalTokens: number
  allSettled: boolean
}

export function summarizeWorkerTree(cards: ReadonlyArray<SubagentCardItem>): WorkerTreeSummary {
  let running = 0
  let stalled = 0
  let idle = 0
  let totalTokens = 0
  for (const card of cards) {
    if (card.status === "busy") running += 1
    else if (card.status === "stalled") stalled += 1
    else idle += 1
    totalTokens += card.totalTokens
  }
  return {
    total: cards.length,
    running,
    stalled,
    idle,
    totalTokens,
    allSettled: cards.length > 0 && running === 0 && stalled === 0,
  }
}

export function buildOrchestratorPrompt(goal: string, workerCount: number, isZh: boolean): string | undefined {
  const cleaned = goal.trim()
  if (!cleaned) return undefined
  const count = Math.max(2, Math.min(3, Math.round(workerCount)))
  if (isZh) {
    return [
      `请以 **Multi-Worktree Orchestrator（多分支并行编排模式）** 执行以下任务，拆分为 ${count} 个职责互不重叠的子任务并行推进：`,
      "",
      `> ${cleaned}`,
      "",
      "执行约束：",
      "1. 每个子 worker 限定明确的文件归属边界，互不编辑同一文件，权限不高于当前会话天花板；",
      "2. 子 worker 在各自工作区完成修改后必须运行对应测试或类型检查并汇报结果；",
      "3. 全部子 worker 完成后，由你统一汇总变更清单、冲突检查、验证结论，并给出可一键提交 PR 的总结。",
    ].join("\n")
  }
  return [
    `Execute the following task in **Multi-Worktree Orchestrator** mode by decomposing it into ${count} non-overlapping parallel worker slices:`,
    "",
    `> ${cleaned}`,
    "",
    "Constraints:",
    "1. Assign each worker explicit file ownership with zero overlapping edits and permissions capped at the parent session ceiling.",
    "2. Require every worker to run targeted tests or typechecks and report exact verification output.",
    "3. Once all workers finish, synthesize the combined diff summary, conflict check, verification results, and a PR-ready changelog.",
  ].join("\n")
}

export function buildSynthesizeWorkersPrompt(cards: ReadonlyArray<SubagentCardItem>, isZh: boolean): string | undefined {
  if (cards.length === 0) return undefined
  const bulletLines = cards.map(
    (card) => `- ${card.title}${card.agent ? ` (${card.agent})` : ""} [${card.status}, ${card.messageCount} msgs]`,
  )
  if (isZh) {
    return [
      "以下并行子 worker 已完成阶段执行，请你汇总全部改动：",
      ...bulletLines,
      "",
      "请：",
      "1. 核对各 worker 的改动是否冲突并补齐整合；",
      "2. 运行一次完整测试/类型检查确认整体通过；",
      "3. 给出简洁的变更总结与建议的 Commit / PR 标题和说明。",
    ].join("\n")
  }
  return [
    "All parallel workers have reported back. Please synthesize their changes:",
    ...bulletLines,
    "",
    "Please:",
    "1. Verify there are no cross-worker conflicts and integrate any remaining glue;",
    "2. Run the combined verification suite (tests/typecheck);",
    "3. Output a concise unified diff summary with a ready-to-use Commit / PR title and body.",
  ].join("\n")
}
