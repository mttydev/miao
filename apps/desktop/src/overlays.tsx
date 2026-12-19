import type { EngineModelRow, EngineRevertPreview } from "@miao/app"
import { For, Show, createEffect, createMemo, createSignal, onCleanup } from "solid-js"
import type { AttachmentPreview, PendingApproval, PendingQuestion } from "./events"
import { useDesktopText } from "./i18n"
import {
  AlertCircleIcon,
  BrainIcon,
  CheckCircleIcon,
  CommandIcon,
  HistoryIcon,
  KeyIcon,
  ProviderIcon,
  SearchIcon,
  ShieldIcon,
  XIcon,
} from "./icons"
import {
  deduplicateCatalogModels,
  extractRowProvider,
  filterCatalogModels,
  filterHistoryModels,
  listCatalogProviders,
} from "./model-search"
import {
  formatRelativeModelTime,
  resolveCatalogMatch,
  splitProviderAndModel,
  type StoredModelBinding,
} from "./model-store"

function useEscapeToClose(open: () => boolean, onClose: () => void) {
  createEffect(() => {
    if (!open()) return
    const handler = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault()
        onClose()
      }
    }
    window.addEventListener("keydown", handler)
    onCleanup(() => window.removeEventListener("keydown", handler))
  })
}

export type PaletteCommand = {
  id: string
  label: string
  hint?: string
  shortcut?: string
  run: () => void
}

export function CommandPalette(props: {
  open: boolean
  commands: PaletteCommand[]
  onClose: () => void
}) {
  const desktop = useDesktopText()
  const [query, setQuery] = createSignal("")
  let inputRef: HTMLInputElement | undefined
  useEscapeToClose(() => props.open, props.onClose)
  createEffect(() => {
    if (props.open) {
      setQuery("")
      queueMicrotask(() => inputRef?.focus())
    }
  })
  const filtered = createMemo(() => {
    const q = query().trim().toLowerCase()
    if (!q) return props.commands
    return props.commands.filter(
      (cmd) => cmd.label.toLowerCase().includes(q) || (cmd.hint?.toLowerCase().includes(q) ?? false),
    )
  })

  return (
    <Show when={props.open}>
      <div
        class="miao-backdrop-enter fixed inset-0 z-50 flex items-start justify-center bg-black/40 pt-24 backdrop-blur-[4px]"
        onClick={props.onClose}
      >
        <div
          class="miao-modal-enter miao-modal-card w-[540px] max-w-[calc(100vw-2rem)] overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base"
          onClick={(event) => event.stopPropagation()}
        >
          <div class="flex items-center gap-2.5 border-b border-v2-border-border-muted/70 px-4 py-3.5">
            <CommandIcon class="size-4 text-v2-text-text-faint" />
            <input
              ref={inputRef}
              type="text"
              autofocus
              class="min-w-0 flex-1 bg-transparent text-13-regular outline-none placeholder:text-v2-text-text-faint"
              placeholder={desktop.t("palette.placeholder")}
              value={query()}
              onInput={(event) => setQuery(event.currentTarget.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") {
                  event.preventDefault()
                  props.onClose()
                }
                if (event.key === "Enter" && filtered()[0]) {
                  event.preventDefault()
                  const first = filtered()[0]
                  props.onClose()
                  first.run()
                }
              }}
            />
            <span class="rounded border border-v2-border-border-muted px-1.5 py-0.5 font-mono text-[10px] text-v2-text-text-faint">
              ESC
            </span>
          </div>
          <div class="max-h-80 overflow-y-auto p-1.5">
            <For each={filtered()}>
              {(cmd) => (
                <button
                  type="button"
                  class="miao-press flex w-full items-center justify-between gap-3 rounded-xl px-3 py-2 text-left hover:bg-v2-background-bg-layer-01"
                  onClick={() => {
                    props.onClose()
                    cmd.run()
                  }}
                >
                  <div class="min-w-0 flex-1">
                    <div class="truncate text-12-medium text-v2-text-text-base">{cmd.label}</div>
                    <Show when={cmd.hint}>
                      <div class="truncate text-10-regular text-v2-text-text-faint">{cmd.hint}</div>
                    </Show>
                  </div>
                  <Show when={cmd.shortcut}>
                    <span class="shrink-0 rounded border border-v2-border-border-muted bg-v2-background-bg-deep px-1.5 py-0.5 font-mono text-[10px] text-v2-text-text-faint">
                      {cmd.shortcut}
                    </span>
                  </Show>
                </button>
              )}
            </For>
            <Show when={filtered().length === 0}>
              <div class="px-3 py-8 text-center text-12-regular text-v2-text-text-faint">{desktop.t("palette.empty")}</div>
            </Show>
          </div>
        </div>
      </div>
    </Show>
  )
}

export function ApprovalCard(props: {
  approval: PendingApproval
  busy: boolean
  onDecide: (decision: "allow" | "allow_always" | "deny") => void
}) {
  const desktop = useDesktopText()
  const [expanded, setExpanded] = createSignal(false)
  const formattedInput = createMemo(() => {
    if (props.approval.input === undefined || props.approval.input === null) return ""
    return typeof props.approval.input === "string"
      ? props.approval.input
      : JSON.stringify(props.approval.input, null, 2)
  })

  return (
    <div class="miao-accent-surface rounded-xl border p-4 shadow-sm">
      <div class="flex items-start gap-3">
        <span class="miao-accent-pill mt-0.5 flex size-7 shrink-0 items-center justify-center rounded-lg">
          <ShieldIcon class="size-4" />
        </span>
        <div class="min-w-0 flex-1">
          <div class="text-13-medium text-v2-text-text-base">{desktop.t("approval.title")}</div>
          <div class="mt-1 flex flex-wrap items-center gap-2 text-11-regular text-v2-text-text-muted">
            <span class="rounded bg-v2-background-bg-layer-02 px-1.5 py-0.5 font-mono text-v2-text-text-base">
              {props.approval.tool}
            </span>
            <Show when={props.approval.resource}>
              <span class="min-w-0 truncate font-mono">{props.approval.resource}</span>
            </Show>
          </div>
          <Show when={formattedInput()}>
            <button
              type="button"
              class="mt-1.5 text-10-medium text-v2-text-text-faint hover:text-v2-text-text-base"
              onClick={() => setExpanded((value) => !value)}
            >
              {expanded() ? "▾ " : "▸ "}
              {desktop.t("timeline.input")}
            </button>
            <Show when={expanded()}>
              <pre class="miao-tab-enter mt-1.5 max-h-40 overflow-auto rounded-lg border border-v2-border-border-muted bg-v2-background-bg-deep p-2.5 font-mono text-[11px] leading-relaxed text-v2-text-text-muted">
                {formattedInput()}
              </pre>
            </Show>
          </Show>
          <div class="mt-3 flex flex-wrap items-center gap-2">
            <button
              type="button"
              disabled={props.busy}
              class="miao-press rounded-lg bg-v2-text-text-base px-3 py-1.5 text-12-medium text-v2-background-bg-base hover:opacity-90 disabled:opacity-40"
              onClick={() => props.onDecide("allow")}
            >
              {desktop.t("approval.allowOnce")}
            </button>
            <button
              type="button"
              disabled={props.busy}
              class="miao-press rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-3 py-1.5 text-12-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-02 disabled:opacity-40"
              onClick={() => props.onDecide("allow_always")}
            >
              {desktop.t("approval.allowAlways")}
            </button>
            <button
              type="button"
              disabled={props.busy}
              class="miao-press rounded-lg border border-v2-border-border-muted px-3 py-1.5 text-12-medium miao-rust-text hover:bg-v2-background-bg-layer-02 disabled:opacity-40"
              onClick={() => props.onDecide("deny")}
            >
              {desktop.t("approval.deny")}
            </button>
          </div>
        </div>
      </div>
    </div>
  )
}

export function QuestionCard(props: {
  question: PendingQuestion
  busy: boolean
  onSubmit: (answers: string[][]) => void
  onDismiss: () => void
}) {
  const desktop = useDesktopText()
  const [selected, setSelected] = createSignal<Record<number, string[]>>({})
  const [custom, setCustom] = createSignal<Record<number, string>>({})

  const toggleOption = (qIndex: number, label: string, multiple: boolean) => {
    setSelected((prev) => {
      const current = prev[qIndex] ?? []
      if (!multiple) return { ...prev, [qIndex]: [label] }
      const next = current.includes(label) ? current.filter((item) => item !== label) : [...current, label]
      return { ...prev, [qIndex]: next }
    })
  }

  const handleSubmit = () => {
    const answers = props.question.questions.map((item, idx) => {
      const picks = [...(selected()[idx] ?? [])]
      const extra = (custom()[idx] ?? "").trim()
      if (extra) picks.push(extra)
      if (picks.length === 0 && item.options[0]) picks.push(item.options[0].label)
      return picks
    })
    props.onSubmit(answers)
  }

  return (
    <div class="miao-accent-surface rounded-xl border p-4 shadow-sm">
      <div class="flex items-start gap-3">
        <span class="miao-accent-pill mt-0.5 flex size-7 shrink-0 items-center justify-center rounded-lg">
          <AlertCircleIcon class="size-4" />
        </span>
        <div class="min-w-0 flex-1">
          <div class="text-13-medium text-v2-text-text-base">{desktop.t("question.title")}</div>
          <div class="mt-2.5 flex flex-col gap-3">
            <For each={props.question.questions}>
              {(item, idx) => (
                <div class="flex flex-col gap-1.5">
                  <Show when={item.header}>
                    <span class="miao-kicker text-v2-text-text-faint">{item.header}</span>
                  </Show>
                  <p class="text-12-medium text-v2-text-text-base">{item.question}</p>
                  <div class="flex flex-wrap gap-1.5">
                    <For each={item.options}>
                      {(opt) => {
                        const isPicked = () => (selected()[idx()] ?? []).includes(opt.label)
                        return (
                          <button
                            type="button"
                            class="miao-press rounded-lg border px-2.5 py-1.5 text-left text-11-medium"
                            classList={{
                              "miao-accent-border miao-accent-pill": isPicked(),
                              "border-v2-border-border-muted bg-v2-background-bg-base text-v2-text-text-muted hover:bg-v2-background-bg-layer-02": !isPicked(),
                            }}
                            onClick={() => toggleOption(idx(), opt.label, item.multiple === true)}
                          >
                            <div>{opt.label}</div>
                            <Show when={opt.description}>
                              <div class="text-[10px] font-normal text-v2-text-text-faint">{opt.description}</div>
                            </Show>
                          </button>
                        )
                      }}
                    </For>
                  </div>
                  <input
                    type="text"
                    class="mt-1 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-deep px-2.5 py-1.5 text-12-regular outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                    placeholder={desktop.t("question.customPlaceholder")}
                    value={custom()[idx()] ?? ""}
                    onInput={(event) => setCustom((prev) => ({ ...prev, [idx()]: event.currentTarget.value }))}
                  />
                </div>
              )}
            </For>
          </div>
          <div class="mt-3 flex items-center gap-2">
            <button
              type="button"
              disabled={props.busy}
              class="miao-press rounded-lg bg-v2-text-text-base px-3.5 py-1.5 text-12-medium text-v2-background-bg-base hover:opacity-90 disabled:opacity-40"
              onClick={handleSubmit}
            >
              {desktop.t("question.submit")}
            </button>
            <button
              type="button"
              disabled={props.busy}
              class="miao-press rounded-lg border border-v2-border-border-muted px-3 py-1.5 text-12-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-02 disabled:opacity-40"
              onClick={props.onDismiss}
            >
              {desktop.t("question.dismiss")}
            </button>
          </div>
        </div>
      </div>
    </div>
  )
}

export function ModelPickerDialog(props: {
  open: boolean
  models: EngineModelRow[]
  history: StoredModelBinding[]
  currentValue: string
  currentModelName?: string
  rowValue: (row: EngineModelRow) => string
  onSelect: (value: string, fallback?: StoredModelBinding) => void
  onRemoveHistory?: (entry: StoredModelBinding) => void
  onClearHistory?: () => void
  onOpenProviders?: () => void
  onClose: () => void
}) {
  const desktop = useDesktopText()
  const [query, setQuery] = createSignal("")
  const [scope, setScope] = createSignal<"all" | "history">("all")
  const [providerFilter, setProviderFilter] = createSignal<string>("all")
  const [highlightIndex, setHighlightIndex] = createSignal(0)
  let inputRef: HTMLInputElement | undefined
  useEscapeToClose(() => props.open, props.onClose)
  createEffect(() => {
    if (props.open) {
      setQuery("")
      setScope("all")
      setProviderFilter("all")
      setHighlightIndex(0)
      queueMicrotask(() => inputRef?.focus())
    }
  })

  const deduplicated = createMemo(() => deduplicateCatalogModels(props.models))
  const providers = createMemo(() => listCatalogProviders(props.models))

  const filteredHistory = createMemo(() => filterHistoryModels(props.history, query(), providerFilter()))
  const filteredCatalog = createMemo(() => filterCatalogModels(props.models, query(), providerFilter()))

  const groupedCatalog = createMemo(() => {
    const map = new Map<string, EngineModelRow[]>()
    for (const row of filteredCatalog()) {
      const provider = extractRowProvider(row)
      const bucket = map.get(provider) ?? []
      bucket.push(row)
      map.set(provider, bucket)
    }
    return Array.from(map.entries()).map(([provider, rows]) => ({ provider, rows }))
  })

  type FlatItem =
    | { kind: "history"; entry: StoredModelBinding }
    | { kind: "catalog"; row: EngineModelRow }

  const flatItems = createMemo<FlatItem[]>(() => {
    if (scope() === "history") {
      return filteredHistory().map((entry) => ({ kind: "history" as const, entry }))
    }
    const items: FlatItem[] = filteredHistory().map((entry) => ({ kind: "history" as const, entry }))
    for (const group of groupedCatalog()) {
      for (const row of group.rows) {
        items.push({ kind: "catalog", row })
      }
    }
    return items
  })

  createEffect(() => {
    const total = flatItems().length
    if (highlightIndex() >= total) setHighlightIndex(0)
  })

  const isHistoryEntryActive = (entry: StoredModelBinding) => {
    const matched = resolveCatalogMatch(entry, props.models)
    if (matched && props.rowValue(matched) === props.currentValue) return true
    if (props.currentValue && entry.value === props.currentValue) return true
    return Boolean(props.currentModelName && entry.model === props.currentModelName)
  }

  const pickHistoryEntry = (entry: StoredModelBinding) => {
    const matched = resolveCatalogMatch(entry, props.models)
    const value = matched ? props.rowValue(matched) : entry.value
    props.onClose()
    props.onSelect(value, entry)
  }

  const pickCatalogRow = (row: EngineModelRow) => {
    const picked = props.rowValue(row)
    props.onClose()
    props.onSelect(picked)
  }

  const pickHighlighted = () => {
    const list = flatItems()
    const target = list[highlightIndex()] ?? list[0]
    if (!target) return
    if (target.kind === "history") {
      pickHistoryEntry(target.entry)
    } else {
      pickCatalogRow(target.row)
    }
  }

  const isItemHighlighted = (item: FlatItem) => {
    const target = flatItems()[highlightIndex()]
    if (!target || target.kind !== item.kind) return false
    if (target.kind === "history" && item.kind === "history") return target.entry.value === item.entry.value
    if (target.kind === "catalog" && item.kind === "catalog") return props.rowValue(target.row) === props.rowValue(item.row)
    return false
  }

  return (
    <Show when={props.open}>
      <div
        class="miao-backdrop-enter fixed inset-0 z-50 flex items-start justify-center bg-black/40 pt-16 backdrop-blur-[4px]"
        onClick={props.onClose}
      >
        <div
          class="miao-modal-enter miao-modal-card w-[580px] max-w-[calc(100vw-2rem)] overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base"
          onClick={(event) => event.stopPropagation()}
        >
          {/* Search Header */}
          <div class="flex items-center gap-2.5 border-b border-v2-border-border-muted/70 px-4 py-3.5">
            <SearchIcon class="size-4 shrink-0 text-v2-text-text-faint" />
            <input
              ref={inputRef}
              type="text"
              autofocus
              class="min-w-0 flex-1 bg-transparent text-13-regular outline-none placeholder:text-v2-text-text-faint"
              placeholder={
                desktop.isZh()
                  ? `搜索模型或服务商（${deduplicated().length} 个可用 · ${props.history.length} 个历史）…`
                  : `Search models or providers (${deduplicated().length} available · ${props.history.length} recent)…`
              }
              value={query()}
              onInput={(event) => {
                setQuery(event.currentTarget.value)
                setHighlightIndex(0)
              }}
              onKeyDown={(event) => {
                if (event.key === "Escape") {
                  event.preventDefault()
                  props.onClose()
                  return
                }
                if (event.key === "ArrowDown") {
                  event.preventDefault()
                  const total = flatItems().length
                  if (total > 0) setHighlightIndex((idx) => (idx + 1) % total)
                  return
                }
                if (event.key === "ArrowUp") {
                  event.preventDefault()
                  const total = flatItems().length
                  if (total > 0) setHighlightIndex((idx) => (idx - 1 + total) % total)
                  return
                }
                if (event.key === "Enter") {
                  event.preventDefault()
                  pickHighlighted()
                }
              }}
            />
            <Show when={query().trim()}>
              <button
                type="button"
                class="inline-flex size-6 items-center justify-center rounded-md text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                onClick={() => {
                  setQuery("")
                  setHighlightIndex(0)
                  inputRef?.focus()
                }}
              >
                <XIcon class="size-3.5" />
              </button>
            </Show>
            <span class="rounded border border-v2-border-border-muted px-1.5 py-0.5 font-mono text-[10px] text-v2-text-text-faint">
              ESC
            </span>
          </div>

          {/* Scope & Provider Filter Bar */}
          <div class="flex flex-col gap-2 border-b border-v2-border-border-muted/60 bg-v2-background-bg-deep/60 px-3 py-2">
            <div class="flex items-center justify-between gap-2">
              <div class="flex items-center gap-1">
                <button
                  type="button"
                  class="miao-press rounded-lg px-2.5 py-1 text-11-medium"
                  classList={{
                    "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": scope() === "all",
                    "text-v2-text-text-muted hover:text-v2-text-text-base": scope() !== "all",
                  }}
                  onClick={() => {
                    setScope("all")
                    setHighlightIndex(0)
                  }}
                >
                  {desktop.t("models.filterAll")} ({filteredCatalog().length})
                </button>
                <button
                  type="button"
                  class="miao-press inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-11-medium"
                  classList={{
                    "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": scope() === "history",
                    "text-v2-text-text-muted hover:text-v2-text-text-base": scope() !== "history",
                  }}
                  onClick={() => {
                    setScope("history")
                    setHighlightIndex(0)
                  }}
                >
                  <HistoryIcon class="size-3" />
                  <span>
                    {desktop.t("models.filterHistory")} ({filteredHistory().length})
                  </span>
                </button>
              </div>
              <Show when={props.history.length > 0 && props.onClearHistory}>
                <button
                  type="button"
                  class="miao-press rounded px-2 py-0.5 text-[10px] text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                  onClick={() => props.onClearHistory?.()}
                >
                  {desktop.t("models.clearHistory")}
                </button>
              </Show>
            </div>

            <Show when={providers().length > 1}>
              <div class="flex items-center gap-1 overflow-x-auto pb-0.5">
                <button
                  type="button"
                  class="miao-press shrink-0 rounded-full border px-2.5 py-0.5 font-mono text-[10px] transition-colors"
                  classList={{
                    "miao-accent-border miao-accent-pill": providerFilter() === "all",
                    "border-v2-border-border-muted/70 text-v2-text-text-faint hover:text-v2-text-text-base":
                      providerFilter() !== "all",
                  }}
                  onClick={() => {
                    setProviderFilter("all")
                    setHighlightIndex(0)
                  }}
                >
                  {desktop.t("models.allProviders")}
                </button>
                <For each={providers()}>
                  {(prov) => (
                    <button
                      type="button"
                      class="miao-press inline-flex shrink-0 items-center gap-1 rounded-full border px-2.5 py-0.5 font-mono text-[10px] transition-colors"
                      classList={{
                        "miao-accent-border miao-accent-pill": providerFilter() === prov.id,
                        "border-v2-border-border-muted/70 text-v2-text-text-faint hover:text-v2-text-text-base":
                          providerFilter() !== prov.id,
                      }}
                      onClick={() => {
                        setProviderFilter(prov.id)
                        setHighlightIndex(0)
                      }}
                    >
                      <ProviderIcon provider={prov.id} class="size-3 shrink-0" />
                      <span>{prov.id} ({prov.count})</span>
                    </button>
                  )}
                </For>
              </div>
            </Show>
          </div>

          {/* Model List */}
          <div class="max-h-[400px] overflow-y-auto p-2">
            {/* History Section */}
            <Show when={filteredHistory().length > 0}>
              <div class="mb-2">
                <div class="flex items-center gap-1.5 px-2.5 py-1.5">
                  <HistoryIcon class="size-3 miao-accent-text" />
                  <span class="miao-kicker text-v2-text-text-faint">{desktop.t("models.historyTitle")}</span>
                </div>
                <div class="flex flex-col gap-0.5">
                  <For each={filteredHistory()}>
                    {(entry) => {
                      const matched = () => resolveCatalogMatch(entry, props.models)
                      const available = () => Boolean(matched() || entry.protocol)
                      const active = () => isHistoryEntryActive(entry)
                      const highlighted = () => isItemHighlighted({ kind: "history", entry })
                      return (
                        <div
                          class="group flex items-center gap-2 rounded-xl px-3 py-2 transition-colors hover:bg-v2-background-bg-layer-01"
                          classList={{
                            "bg-v2-background-bg-layer-01/80": active() || highlighted(),
                          }}
                        >
                          <button
                            type="button"
                            disabled={!available()}
                            class="flex min-w-0 flex-1 items-center justify-between gap-3 text-left disabled:opacity-50"
                            onClick={() => pickHistoryEntry(entry)}
                          >
                            <div class="min-w-0 flex-1">
                              <div class="flex items-center gap-2">
                                <ProviderIcon
                                  provider={entry.provider}
                                  model={entry.model}
                                  class="size-3.5 shrink-0 text-v2-text-text-muted"
                                />
                                <span class="truncate text-12-medium text-v2-text-text-base">{entry.model}</span>
                                <Show when={entry.provider}>
                                  <span class="shrink-0 rounded border border-v2-border-border-muted/80 bg-v2-background-bg-deep px-1.5 py-0.5 font-mono text-[10px] text-v2-text-text-muted">
                                    {entry.provider}
                                  </span>
                                </Show>
                                <Show when={!available()}>
                                  <span class="shrink-0 rounded bg-v2-background-bg-layer-02 px-1.5 py-0.5 text-[10px] text-v2-text-text-muted">
                                    {desktop.t("models.unavailable")}
                                  </span>
                                </Show>
                              </div>
                              <div class="mt-0.5 flex items-center gap-2 font-mono text-[10px] text-v2-text-text-faint">
                                <span>{desktop.t("models.usedCount", { count: entry.useCount })}</span>
                                <span>·</span>
                                <span>{formatRelativeModelTime(entry.lastUsedAt, desktop.isZh())}</span>
                                <Show when={entry.protocol}>
                                  <span>·</span>
                                  <span>{entry.protocol}</span>
                                </Show>
                              </div>
                            </div>
                            <Show when={active()}>
                              <CheckCircleIcon class="size-4 shrink-0 miao-accent-text" />
                            </Show>
                          </button>
                          <Show when={props.onRemoveHistory}>
                            <button
                              type="button"
                              class="inline-flex size-6 shrink-0 items-center justify-center rounded-md text-v2-text-text-faint opacity-0 transition-all hover:bg-v2-background-bg-layer-02 hover:text-v2-text-text-base group-hover:opacity-100"
                              title="Remove"
                              onClick={(event) => {
                                event.stopPropagation()
                                props.onRemoveHistory?.(entry)
                              }}
                            >
                              <XIcon class="size-3" />
                            </button>
                          </Show>
                        </div>
                      )
                    }}
                  </For>
                </div>
              </div>
            </Show>

            <Show when={scope() === "history" && filteredHistory().length === 0}>
              <div class="px-4 py-10 text-center text-12-regular text-v2-text-text-faint">
                {desktop.t("models.noHistory")}
              </div>
            </Show>

            {/* Full Catalog Grouped by Provider */}
            <Show when={scope() === "all"}>
              <Show when={filteredHistory().length > 0 && groupedCatalog().length > 0}>
                <div class="my-2 border-t border-v2-border-border-muted/60" />
              </Show>
              <Show when={groupedCatalog().length > 0}>
                <div class="flex flex-col gap-2">
                  <For each={groupedCatalog()}>
                    {(group) => (
                      <div>
                        <div class="flex items-center gap-1.5 px-2.5 py-1.5">
                          <ProviderIcon provider={group.provider} class="size-3.5 shrink-0 miao-accent-text" />
                          <span class="miao-kicker text-v2-text-text-faint">{group.provider}</span>
                        </div>
                        <div class="flex flex-col gap-0.5">
                          <For each={group.rows}>
                            {(row) => {
                              const value = () => props.rowValue(row)
                              const active = () => value() === props.currentValue
                              const highlighted = () => isItemHighlighted({ kind: "catalog", row })
                              const parsed = () => splitProviderAndModel(String(row.model_key ?? row.model ?? ""))
                              const protocol = () => String(row.protocol ?? "")
                              const hasVariants = () => Array.isArray(row.variants) && row.variants.length > 0
                              return (
                                <button
                                  type="button"
                                  class="miao-press flex w-full items-center justify-between gap-3 rounded-xl px-3 py-2 text-left hover:bg-v2-background-bg-layer-01"
                                  classList={{ "bg-v2-background-bg-layer-01/80": active() || highlighted() }}
                                  onClick={() => pickCatalogRow(row)}
                                >
                                  <ProviderIcon
                                    provider={group.provider}
                                    model={parsed().model}
                                    class="size-3.5 shrink-0 text-v2-text-text-muted"
                                  />
                                  <div class="min-w-0 flex-1">
                                    <div class="flex items-center gap-1.5">
                                      <span class="truncate text-12-medium text-v2-text-text-base">{parsed().model}</span>
                                      <Show when={hasVariants()}>
                                        <span class="inline-flex shrink-0 items-center gap-0.5 rounded border border-v2-border-border-muted/70 px-1 py-0.2 text-[9px] text-v2-text-text-faint">
                                          <BrainIcon class="size-2.5" />
                                        </span>
                                      </Show>
                                    </div>
                                    <Show when={protocol()}>
                                      <div class="truncate font-mono text-[10px] text-v2-text-text-faint">
                                        {String(row.model_key ?? row.model ?? "")} · {protocol()}
                                      </div>
                                    </Show>
                                  </div>
                                  <Show when={active()}>
                                    <CheckCircleIcon class="size-4 shrink-0 miao-accent-text" />
                                  </Show>
                                </button>
                              )
                            }}
                          </For>
                        </div>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
              <Show when={filteredCatalog().length === 0 && filteredHistory().length === 0}>
                <div class="flex flex-col items-center gap-3 px-4 py-10 text-center">
                  <div class="text-12-regular text-v2-text-text-faint">
                    {deduplicated().length === 0
                      ? desktop.t("models.emptyNoProviders")
                      : desktop.isZh()
                        ? "没有匹配的模型"
                        : "No matching models"}
                  </div>
                  <Show when={props.onOpenProviders}>
                    <button
                      type="button"
                      class="miao-press inline-flex items-center gap-1.5 rounded-xl miao-accent-bg px-3.5 py-2 text-12-medium text-white hover:opacity-90"
                      onClick={() => {
                        props.onClose()
                        props.onOpenProviders?.()
                      }}
                    >
                      <KeyIcon class="size-3.5" />
                      <span>{desktop.t("providers.configureCta")}</span>
                    </button>
                  </Show>
                </div>
              </Show>
            </Show>
          </div>

          {/* Dedicated Footer Shortcut to Providers & OAuth */}
          <Show when={props.onOpenProviders}>
            <div class="flex items-center justify-between gap-2 border-t border-v2-border-border-muted/60 bg-v2-background-bg-deep/70 px-3.5 py-2.5">
              <span class="font-mono text-[10px] text-v2-text-text-faint">
                ↑↓ {desktop.isZh() ? "选择 · Enter 确认" : "navigate · Enter select"}
              </span>
              <button
                type="button"
                class="miao-press inline-flex items-center gap-1.5 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                onClick={() => {
                  props.onClose()
                  props.onOpenProviders?.()
                }}
              >
                <KeyIcon class="size-3 miao-accent-text" />
                <span>{desktop.t("providers.configureCta")}</span>
              </button>
            </div>
          </Show>
        </div>
      </div>
    </Show>
  )
}

export function CheckpointRevertDialog(props: {
  open: boolean
  promptPreview: string
  preview: EngineRevertPreview | undefined
  loading: boolean
  busy: boolean
  error?: string
  onConfirm: (options: { files: boolean; history: boolean; force: boolean }) => void
  onClose: () => void
}) {
  const desktop = useDesktopText()
  const [scope, setScope] = createSignal<"both" | "files" | "history">("both")
  const [force, setForce] = createSignal(false)
  useEscapeToClose(() => props.open, props.onClose)

  createEffect(() => {
    if (!props.open) return
    setForce(false)
    if (props.preview && !props.preview.available) {
      setScope("history")
    } else {
      setScope("both")
    }
  })

  const restoreFiles = () => props.preview?.restore ?? []
  const removeFiles = () => props.preview?.remove ?? []
  const conflicts = () =>
    (props.preview?.conflicts ?? []).map((entry) =>
      typeof entry === "string" ? entry : entry.path ?? JSON.stringify(entry),
    )
  const filesAvailable = () => props.preview?.available === true
  const needsForce = () => scope() !== "history" && conflicts().length > 0 && !force()

  return (
    <Show when={props.open}>
      <div
        class="miao-backdrop-enter fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4 backdrop-blur-[4px]"
        onClick={props.onClose}
      >
        <div
          class="miao-modal-enter miao-modal-card flex w-full max-w-[460px] flex-col gap-3.5 rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-5"
          onClick={(event) => event.stopPropagation()}
        >
          <div class="flex items-start justify-between gap-2">
            <div class="flex items-center gap-2">
              <span class="miao-accent-pill inline-flex size-7 shrink-0 items-center justify-center rounded-lg">
                <HistoryIcon class="size-4" />
              </span>
              <div class="min-w-0">
                <h2 class="text-14-medium text-v2-text-text-base">{desktop.t("checkpoint.title")}</h2>
                <p class="mt-0.5 truncate text-11-regular text-v2-text-text-faint">{props.promptPreview}</p>
              </div>
            </div>
            <button
              type="button"
              class="miao-press inline-flex size-7 shrink-0 items-center justify-center rounded-lg text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
              onClick={props.onClose}
            >
              <XIcon class="size-3.5" />
            </button>
          </div>

          {/* Scope selector pills */}
          <div class="grid grid-cols-3 gap-1.5 rounded-xl bg-v2-background-bg-deep p-1">
            {(
              [
                { id: "both", label: desktop.t("checkpoint.scopeBoth"), disabled: !filesAvailable() },
                { id: "files", label: desktop.t("checkpoint.scopeFiles"), disabled: !filesAvailable() },
                { id: "history", label: desktop.t("checkpoint.scopeHistory"), disabled: false },
              ] as const
            ).map((opt) => (
              <button
                type="button"
                disabled={opt.disabled || props.loading}
                class="miao-press rounded-lg px-2 py-1.5 text-[11.5px] font-medium disabled:opacity-35"
                classList={{
                  "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": scope() === opt.id,
                  "text-v2-text-text-muted hover:text-v2-text-text-base": scope() !== opt.id,
                }}
                onClick={() => setScope(opt.id)}
              >
                {opt.label}
              </button>
            ))}
          </div>

          <Show
            when={!props.loading}
            fallback={
              <div class="flex items-center gap-2 rounded-xl bg-v2-background-bg-deep px-3 py-4 text-12-regular text-v2-text-text-faint">
                <span class="size-2 animate-pulse rounded-full miao-accent-bg" />
                <span>{desktop.t("checkpoint.loading")}</span>
              </div>
            }
          >
            <Show
              when={filesAvailable()}
              fallback={
                <div class="rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-3 py-2.5 text-11-regular text-v2-text-text-muted">
                  {desktop.t("checkpoint.noFileSnapshot")}
                </div>
              }
            >
              <Show when={scope() !== "history"}>
                <div class="flex max-h-48 flex-col gap-2 overflow-y-auto rounded-xl border border-v2-border-border-muted/75 bg-v2-background-bg-deep p-3 text-[11px]">
                  <Show when={restoreFiles().length === 0 && removeFiles().length === 0 && conflicts().length === 0}>
                    <div class="text-v2-text-text-faint">{desktop.t("checkpoint.noFileChanges")}</div>
                  </Show>
                  <Show when={restoreFiles().length > 0}>
                    <div>
                      <div class="mb-1 font-medium text-v2-text-text-muted">
                        {desktop.t("checkpoint.restoreFiles", { count: restoreFiles().length })}
                      </div>
                      <For each={restoreFiles()}>
                        {(path) => <div class="truncate font-mono text-v2-text-text-base">↺ {path}</div>}
                      </For>
                    </div>
                  </Show>
                  <Show when={removeFiles().length > 0}>
                    <div>
                      <div class="mb-1 font-medium text-v2-text-text-muted">
                        {desktop.t("checkpoint.removeFiles", { count: removeFiles().length })}
                      </div>
                      <For each={removeFiles()}>
                        {(path) => <div class="truncate font-mono text-v2-text-text-muted">− {path}</div>}
                      </For>
                    </div>
                  </Show>
                  <Show when={conflicts().length > 0}>
                    <div class="miao-rust-surface rounded-lg border p-2">
                      <div class="mb-1 font-medium">
                        {desktop.t("checkpoint.conflicts", { count: conflicts().length })}
                      </div>
                      <For each={conflicts()}>
                        {(path) => <div class="truncate font-mono">! {path}</div>}
                      </For>
                      <label class="mt-2 flex cursor-pointer items-center gap-1.5 text-[11px] text-v2-text-text-base">
                        <input
                          type="checkbox"
                          checked={force()}
                          onChange={(event) => setForce(event.currentTarget.checked)}
                        />
                        <span>{desktop.t("checkpoint.forceOverwrite")}</span>
                      </label>
                    </div>
                  </Show>
                </div>
              </Show>
            </Show>
          </Show>

          <Show when={props.error}>
            {(msg) => (
              <div class="miao-rust-surface rounded-xl border px-3 py-2 text-11-regular">{msg()}</div>
            )}
          </Show>

          <div class="flex items-center justify-end gap-2 pt-1">
            <button
              type="button"
              class="miao-press rounded-lg border border-v2-border-border-muted px-3 py-1.5 text-12-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01"
              onClick={props.onClose}
            >
              {desktop.t("checkpoint.cancel")}
            </button>
            <button
              type="button"
              disabled={props.loading || props.busy || needsForce()}
              class="miao-press rounded-lg miao-accent-bg px-3.5 py-1.5 text-12-medium text-white hover:opacity-90 disabled:opacity-35"
              onClick={() =>
                props.onConfirm({
                  files: scope() !== "history",
                  history: scope() !== "files",
                  force: force(),
                })
              }
            >
              {props.busy ? desktop.t("checkpoint.reverting") : desktop.t("checkpoint.confirm")}
            </button>
          </div>
        </div>
      </div>
    </Show>
  )
}

export function ImageLightbox(props: {
  image: AttachmentPreview | undefined
  onClose: () => void
}) {
  useEscapeToClose(() => Boolean(props.image), props.onClose)
  return (
    <Show when={props.image}>
      {(img) => (
        <div
          class="miao-backdrop-enter fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-6 backdrop-blur-sm"
          onClick={props.onClose}
        >
          <img
            src={`data:${img().mime};base64,${img().data}`}
            alt={img().name ?? "attachment"}
            class="miao-modal-enter max-h-[85vh] max-w-[90vw] rounded-2xl border border-white/15 shadow-2xl"
            onClick={(event) => event.stopPropagation()}
          />
        </div>
      )}
    </Show>
  )
}
