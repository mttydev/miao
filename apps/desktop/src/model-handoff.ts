import type { EngineModelRow } from "@miao/app"
import { bindingFromCatalogRow, rowValue, type StoredModelBinding } from "./model-store"

export type HandoffCandidate = {
  value: string
  protocol: string
  model: string
  route_id?: string
  model_key?: string
  provider?: string
  label: string
  tier: "reasoning" | "fast" | "standard"
  source: "history" | "catalog"
}

const REASONING_RE = /(reasoner|r1|o1|o3|o4|opus|pro|thinking|sonnet|gpt-5|max|ultra)/i
const FAST_RE = /(flash|mini|haiku|lite|fast|turbo|nano|chat|v3|v4-1-flash|small)/i

export function classifyModelTier(modelName: string): "reasoning" | "fast" | "standard" {
  if (FAST_RE.test(modelName)) return "fast"
  if (REASONING_RE.test(modelName)) return "reasoning"
  return "standard"
}

function candidateIdentity(item: { model: string; model_key?: string; protocol?: string }): string {
  return (item.model_key || `${item.protocol ?? ""}|${item.model}`).toLowerCase()
}

export function rankHandoffCandidates(input: {
  currentModel?: string
  currentValue?: string
  history: ReadonlyArray<StoredModelBinding>
  catalog: ReadonlyArray<EngineModelRow>
  limit?: number
}): HandoffCandidate[] {
  const limit = input.limit ?? 6
  const currentTier = input.currentModel ? classifyModelTier(input.currentModel) : "standard"
  const currentKey = (input.currentModel ?? "").trim().toLowerCase()
  const seen = new Set<string>()
  const out: HandoffCandidate[] = []

  const pushIfNew = (candidate: HandoffCandidate) => {
    const id = candidateIdentity(candidate)
    if (seen.has(id)) return
    if (input.currentValue && candidate.value === input.currentValue) return
    if (currentKey && candidate.model.toLowerCase() === currentKey && candidate.label.toLowerCase() === currentKey) return
    seen.add(id)
    out.push(candidate)
  }

  for (const item of input.history) {
    if (!item.model || !item.protocol) continue
    pushIfNew({
      value: item.value,
      protocol: item.protocol,
      model: item.model,
      route_id: item.route_id,
      model_key: item.model_key,
      provider: item.provider,
      label: item.label || item.model,
      tier: classifyModelTier(item.model),
      source: "history",
    })
  }

  for (const row of input.catalog) {
    const bound = bindingFromCatalogRow(row)
    if (!bound) continue
    pushIfNew({
      value: rowValue(row),
      protocol: bound.protocol,
      model: bound.model,
      route_id: bound.route_id,
      model_key: bound.model_key,
      provider: bound.provider,
      label: bound.label,
      tier: classifyModelTier(bound.model),
      source: "catalog",
    })
  }

  const preferredTier: HandoffCandidate["tier"] | undefined =
    currentTier === "reasoning" ? "fast" : currentTier === "fast" ? "reasoning" : undefined

  return out
    .sort((a, b) => {
      const aPreferred = preferredTier && a.tier === preferredTier ? 0 : 1
      const bPreferred = preferredTier && b.tier === preferredTier ? 0 : 1
      if (aPreferred !== bPreferred) return aPreferred - bPreferred
      const aSource = a.source === "history" ? 0 : 1
      const bSource = b.source === "history" ? 0 : 1
      if (aSource !== bSource) return aSource - bSource
      return a.label.localeCompare(b.label)
    })
    .slice(0, limit)
}

export function buildHandoffPrompt(input: {
  fromModel?: string
  toModel: string
  targetMode: "plan" | "build"
  isZh: boolean
}): string {
  const from = input.fromModel?.trim()
  if (input.isZh) {
    const prefix = from ? `已从模型 \`${from}\` 接力切换至 \`${input.toModel}\`。` : `已接力切换至模型 \`${input.toModel}\`。`
    if (input.targetMode === "build") {
      return `${prefix}请承接上方对话与既定方案，立即开始执行实现并验证结果，无需重复确认。`
    }
    return `${prefix}请承接上方上下文，先审查当前进度并给出下一步精简规划与风险提示。`
  }
  const prefix = from
    ? `Model handoff from \`${from}\` to \`${input.toModel}\`.`
    : `Model handoff to \`${input.toModel}\`.`
  if (input.targetMode === "build") {
    return `${prefix} Continue from the plan and context above: implement the changes and verify them directly without repeating prior discussion.`
  }
  return `${prefix} Continue from the context above: review current progress and outline the next concise plan and key risks.`
}
