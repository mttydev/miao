import { decodeBase64Url, encodeCanonicalJson, type JsonValue } from "./canonical-json"

export type RemoteMethod =
  | "capabilities"
  | "project.list"
  | "fs.list"
  | "session.list"
  | "session.get"
  | "session.history"
  | "session.events"
  | "session.pending"
  | "session.diff"
  | "selection.list"
  | "operation.get"
  | "session.create"
  | "session.prompt"
  | "session.command"
  | "session.upload"
  | "session.interrupt"
  | "session.rename"
  | "session.switchAgent"
  | "session.switchModel"
  | "permission.reply"
  | "question.reply"
  | "provider.list"
  | "provider.connectKey"
  | "provider.disconnect"
  | "model.default"
  | "pending.list"
  | "session.pin"
  | "session.remove"
  | "session.archive"

export interface HostCommand {
  name: string
  description: string
}

export interface HostCapabilities {
  protocolVersion: number
  features: string[]
  commands: HostCommand[]
  maxPromptCharacters: number | null
  maxAttachmentBytes: number | null
  maxUploadBytes: number | null
}

export const LEGACY_CAPABILITIES: HostCapabilities = {
  protocolVersion: 1,
  features: [],
  commands: [],
  maxPromptCharacters: null,
  maxAttachmentBytes: null,
  maxUploadBytes: null,
}

export function parseHostCapabilities(raw: unknown): HostCapabilities {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return LEGACY_CAPABILITIES
  const obj = raw as Record<string, unknown>
  const features = Array.isArray(obj.features) ? obj.features.filter((x): x is string => typeof x === "string") : []
  const commands = Array.isArray(obj.commands)
    ? obj.commands
        .map((entry) => {
          if (!entry || typeof entry !== "object") return null
          const rec = entry as Record<string, unknown>
          const name = typeof rec.name === "string" ? rec.name.trim() : ""
          if (!name) return null
          return { name, description: typeof rec.description === "string" ? rec.description.trim() : "" }
        })
        .filter((x): x is HostCommand => x !== null)
    : []
  const positiveInt = (v: unknown) => (typeof v === "number" && Number.isFinite(v) && v > 0 ? Math.floor(v) : null)
  return {
    protocolVersion: positiveInt(obj.protocolVersion) ?? 1,
    features,
    commands,
    maxPromptCharacters: positiveInt(obj.maxPromptCharacters) ?? positiveInt(obj.maxPrompt),
    maxAttachmentBytes: positiveInt(obj.maxAttachmentBytes),
    maxUploadBytes: positiveInt(obj.maxUploadBytes),
  }
}

export interface UsageWindowItem {
  id: string
  label: string
  remainingPercent: number | null
  usedPercent: number | null
  progressFraction: number
  valueText: string
  resetText: string | null
  detail: string | null
  isWarning: boolean
  isCritical: boolean
}

export interface UsageMetricItem {
  id: string
  label: string
  value: string
}

export interface CommandInspectionResult {
  command: string
  title: string
  subtitle: string | null
  windows: UsageWindowItem[]
  metrics: UsageMetricItem[]
  rawText: string | null
}

export function parseCommandInspection(raw: unknown, fallbackCommand: string): CommandInspectionResult {
  const obj = raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, unknown>) : {}
  const windows: UsageWindowItem[] = Array.isArray(obj.windows)
    ? obj.windows
        .map((entry, idx): UsageWindowItem | null => {
          if (!entry || typeof entry !== "object") return null
          const rec = entry as Record<string, unknown>
          const label = typeof rec.label === "string" ? rec.label : ""
          if (!label) return null
          const remaining = typeof rec.remainingPercent === "number" ? rec.remainingPercent : null
          const used = typeof rec.usedPercent === "number" ? rec.usedPercent : null
          const progressFraction =
            remaining !== null
              ? Math.max(0, Math.min(1, remaining / 100))
              : used !== null
                ? Math.max(0, Math.min(1, (100 - used) / 100))
                : 0
          const valueText =
            typeof rec.valueText === "string"
              ? rec.valueText
              : remaining !== null
                ? `剩余 ${Math.round(remaining)}%`
                : used !== null
                  ? `已用 ${Math.round(used)}%`
                  : ""
          return {
            id: `${idx}-${label}`,
            label,
            remainingPercent: remaining,
            usedPercent: used,
            progressFraction,
            valueText,
            resetText: typeof rec.resetText === "string" ? rec.resetText : null,
            detail: typeof rec.detail === "string" ? rec.detail : null,
            isWarning: remaining !== null && remaining <= 20 && remaining > 5,
            isCritical: remaining !== null && remaining <= 5,
          }
        })
        .filter((x): x is UsageWindowItem => x !== null)
    : []

  const metrics: UsageMetricItem[] = Array.isArray(obj.metrics)
    ? obj.metrics
        .map((entry, idx): UsageMetricItem | null => {
          if (!entry || typeof entry !== "object") return null
          const rec = entry as Record<string, unknown>
          const label = typeof rec.label === "string" ? rec.label : ""
          const value = typeof rec.value === "string" ? rec.value : ""
          return label && value ? { id: `${idx}-${label}`, label, value } : null
        })
        .filter((x): x is UsageMetricItem => x !== null)
    : []

  const rawText = typeof obj.rawText === "string" && obj.rawText.trim() ? obj.rawText.trim() : null
  return {
    command: typeof obj.command === "string" ? obj.command : fallbackCommand,
    title: typeof obj.title === "string" ? obj.title : "智能体使用限额",
    subtitle: typeof obj.subtitle === "string" ? obj.subtitle : null,
    windows,
    metrics,
    rawText,
  }
}

export interface RuntimeInfo {
  id: string
  kind: string
  label: string
  canSwitchModel: boolean
  canSwitchAgent: boolean
}

export interface RemoteModelOption {
  providerID: string
  modelID: string
  name: string
}

export interface SessionSelection {
  runtime: RuntimeInfo | null
  currentAgent: string | null
  currentProviderID: string | null
  currentModelID: string | null
  agents: { name: string; description: string }[]
  models: RemoteModelOption[]
}

export function parseSessionSelection(raw: unknown, isTerminal = false): SessionSelection {
  const obj = raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, unknown>) : {}
  let runtime: RuntimeInfo | null = null
  if (obj.runtime && typeof obj.runtime === "object") {
    const r = obj.runtime as Record<string, unknown>
    const id = typeof r.id === "string" ? r.id : isTerminal ? "terminal" : "miao"
    const kind = typeof r.kind === "string" ? r.kind : isTerminal ? "terminal" : "miao"
    runtime = {
      id,
      kind,
      label: typeof r.label === "string" ? r.label : id,
      canSwitchModel: typeof r.canSwitchModel === "boolean" ? r.canSwitchModel : true,
      canSwitchAgent: typeof r.canSwitchAgent === "boolean" ? r.canSwitchAgent : kind === "miao",
    }
  }
  const current = obj.current && typeof obj.current === "object" ? (obj.current as Record<string, unknown>) : {}
  const modelObj =
    current.model && typeof current.model === "object"
      ? (current.model as Record<string, unknown>)
      : obj.model && typeof obj.model === "object"
        ? (obj.model as Record<string, unknown>)
        : {}

  const agents = Array.isArray(obj.agents)
    ? obj.agents
        .map((item) => {
          if (typeof item === "string") return { name: item, description: "" }
          if (item && typeof item === "object") {
            const rec = item as Record<string, unknown>
            if (typeof rec.name === "string") {
              return { name: rec.name, description: typeof rec.description === "string" ? rec.description : "" }
            }
          }
          return null
        })
        .filter((x): x is { name: string; description: string } => x !== null)
    : []

  const models = Array.isArray(obj.models)
    ? obj.models
        .map((item): RemoteModelOption | null => {
          if (!item || typeof item !== "object") return null
          const rec = item as Record<string, unknown>
          const modelID = typeof rec.id === "string" ? rec.id : typeof rec.modelID === "string" ? rec.modelID : ""
          if (!modelID) return null
          return {
            providerID: typeof rec.providerID === "string" ? rec.providerID : runtime?.id ?? "",
            modelID,
            name: typeof rec.name === "string" ? rec.name : modelID,
          }
        })
        .filter((x): x is RemoteModelOption => x !== null)
    : []

  return {
    runtime,
    currentAgent: typeof current.agent === "string" ? current.agent : typeof obj.agent === "string" ? obj.agent : null,
    currentProviderID: typeof modelObj.providerID === "string" ? modelObj.providerID : null,
    currentModelID:
      typeof modelObj.modelID === "string" ? modelObj.modelID : typeof modelObj.id === "string" ? modelObj.id : null,
    agents,
    models,
  }
}

export interface InteractiveQuestionItem {
  header: string
  question: string
  options: { label: string; description: string }[]
  multiple: boolean
}

export interface InteractiveQuestion {
  requestID: string
  items: InteractiveQuestionItem[]
}

export function parseInteractiveQuestion(raw: unknown): InteractiveQuestion | null {
  if (!raw || typeof raw !== "object") return null
  const obj = raw as Record<string, unknown>
  const id = typeof obj.id === "string" ? obj.id : ""
  if (!id) return null
  const mapOptions = (val: unknown) =>
    Array.isArray(val)
      ? val
          .map((opt) => {
            if (typeof opt === "string") return { label: opt, description: "" }
            if (opt && typeof opt === "object") {
              const r = opt as Record<string, unknown>
              if (typeof r.label === "string") {
                return { label: r.label, description: typeof r.description === "string" ? r.description : "" }
              }
            }
            return null
          })
          .filter((x): x is { label: string; description: string } => x !== null)
      : []

  if (Array.isArray(obj.questions) && obj.questions.length > 0) {
    const items = obj.questions
      .map((q): InteractiveQuestionItem | null => {
        if (!q || typeof q !== "object") return null
        const r = q as Record<string, unknown>
        const question = typeof r.question === "string" ? r.question : typeof r.text === "string" ? r.text : ""
        if (!question) return null
        return {
          header: typeof r.header === "string" ? r.header : "",
          question,
          options: mapOptions(r.options),
          multiple: r.multiple === true || r.multiSelect === true,
        }
      })
      .filter((x): x is InteractiveQuestionItem => x !== null)
    if (items.length > 0) return { requestID: id, items }
  }

  const text = typeof obj.text === "string" ? obj.text : typeof obj.question === "string" ? obj.question : ""
  if (!text) return null
  return {
    requestID: id,
    items: [
      {
        header: typeof obj.header === "string" ? obj.header : "",
        question: text,
        options: mapOptions(obj.options),
        multiple: obj.multiple === true || obj.multiSelect === true,
      },
    ],
  }
}

export function encodeRemoteRequest(params: {
  requestID: string
  hostID: string
  runtimeID: string
  grantID: string
  grantVersion: number
  method: RemoteMethod
  sessionID?: string
  projectID?: string
  operationID?: string
  payload?: JsonValue
}): Uint8Array {
  const body: Record<string, JsonValue> = {
    version: 1,
    requestID: params.requestID,
    hostID: params.hostID,
    runtimeID: params.runtimeID,
    grantID: params.grantID,
    grantVersion: params.grantVersion,
    method: params.method,
    payload: params.payload ?? {},
  }
  if (params.sessionID) body.sessionID = params.sessionID
  if (params.projectID) body.projectID = params.projectID
  if (params.operationID) body.operationID = params.operationID
  return new TextEncoder().encode(encodeCanonicalJson(body))
}

export class ResponseAssembler {
  private transferID: string | null = null
  private total = 0
  private next = 0
  private chunks: Uint8Array[] = []
  private totalBytes = 0

  constructor(private readonly allowedTypes = new Set(["result", "error"])) {}

  private reset() {
    this.transferID = null
    this.total = 0
    this.next = 0
    this.chunks = []
    this.totalBytes = 0
  }

  append(packet: Uint8Array): Uint8Array | null {
    if (packet.length > 128 * 1024) throw new Error("malformed_packet_too_large")
    const parsed = JSON.parse(new TextDecoder().decode(packet)) as Record<string, unknown>
    if (parsed.version !== 1 || typeof parsed.type !== "string") throw new Error("malformed_header")
    if (parsed.type !== "chunk") {
      if (this.transferID !== null || !this.allowedTypes.has(parsed.type)) throw new Error("unexpected_packet_type")
      return packet
    }
    const tid = typeof parsed.transferID === "string" ? parsed.transferID : ""
    const total = typeof parsed.total === "number" ? parsed.total : 0
    const index = typeof parsed.index === "number" ? parsed.index : -1
    const payload = typeof parsed.payload === "string" ? parsed.payload : ""
    if (!tid || total <= 0 || total > 128 || index < 0 || index >= total || payload.length > 88 * 1024) {
      throw new Error("malformed_chunk")
    }
    if (this.transferID === null) {
      if (index !== 0) throw new Error("out_of_order_chunk")
      this.transferID = tid
      this.total = total
    }
    if (tid !== this.transferID || total !== this.total || index !== this.next) {
      this.reset()
      throw new Error("chunk_sequence_mismatch")
    }
    const bytes = decodeBase64Url(payload)
    this.chunks.push(bytes)
    this.totalBytes += bytes.length
    this.next += 1
    if (this.next < this.total) return null
    const merged = new Uint8Array(this.totalBytes)
    let offset = 0
    for (const c of this.chunks) {
      merged.set(c, offset)
      offset += c.length
    }
    this.reset()
    return merged
  }
}
