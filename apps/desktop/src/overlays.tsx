import type { EngineModelRow } from "@miao/app"
import { For, Show, createEffect, createMemo, createSignal, onCleanup } from "solid-js"
import type { AttachmentPreview, PendingApproval, PendingQuestion } from "./events"
import { useDesktopText } from "./i18n"
import { AlertCircleIcon, CheckCircleIcon, CommandIcon, ShieldIcon } from "./icons"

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
        class="fixed inset-0 z-50 flex items-start justify-center bg-black/45 pt-24 backdrop-blur-[2px]"
        onClick={props.onClose}
      >
        <div
          class="w-[520px] max-w-[calc(100vw-2rem)] overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base shadow-2xl"
          onClick={(event) => event.stopPropagation()}
        >
          <div class="flex items-center gap-2.5 border-b border-v2-border-border-muted px-4 py-3">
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
            <span class="rounded border border-v2-border-border-muted px-1.5 py-0.5 text-[10px] text-v2-text-text-faint">ESC</span>
          </div>
          <div class="max-h-80 overflow-y-auto p-1.5">
            <For each={filtered()}>
              {(cmd) => (
                <button
                  type="button"
                  class="flex w-full items-center justify-between gap-3 rounded-lg px-3 py-2 text-left transition-colors hover:bg-v2-background-bg-layer-01"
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
              <div class="px-3 py-6 text-center text-12-regular text-v2-text-text-faint">{desktop.t("palette.empty")}</div>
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
    <div class="rounded-xl border border-v2-state-border-warning bg-v2-background-bg-layer-01 p-3.5 shadow-sm">
      <div class="flex items-start gap-2.5">
        <span class="mt-0.5 flex size-7 shrink-0 items-center justify-center rounded-lg bg-v2-state-bg-warning text-v2-state-fg-warning">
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
              <pre class="mt-1.5 max-h-40 overflow-auto rounded-lg border border-v2-border-border-muted bg-v2-background-bg-deep p-2 font-mono text-[11px] leading-relaxed text-v2-text-text-muted">
                {formattedInput()}
              </pre>
            </Show>
          </Show>
          <div class="mt-3 flex flex-wrap items-center gap-2">
            <button
              type="button"
              disabled={props.busy}
              class="rounded-lg bg-v2-background-bg-accent px-3 py-1.5 text-12-medium text-v2-text-text-contrast transition-opacity hover:opacity-90 disabled:opacity-40"
              onClick={() => props.onDecide("allow")}
            >
              {desktop.t("approval.allowOnce")}
            </button>
            <button
              type="button"
              disabled={props.busy}
              class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-3 py-1.5 text-12-medium text-v2-text-text-base transition-colors hover:bg-v2-background-bg-layer-02 disabled:opacity-40"
              onClick={() => props.onDecide("allow_always")}
            >
              {desktop.t("approval.allowAlways")}
            </button>
            <button
              type="button"
              disabled={props.busy}
              class="rounded-lg border border-v2-border-border-muted px-3 py-1.5 text-12-medium text-v2-state-fg-danger transition-colors hover:bg-red-500/10 disabled:opacity-40"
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
    <div class="rounded-xl border border-v2-state-border-info bg-v2-background-bg-layer-01 p-3.5 shadow-sm">
      <div class="flex items-start gap-2.5">
        <span class="mt-0.5 flex size-7 shrink-0 items-center justify-center rounded-lg bg-v2-state-bg-info text-v2-state-fg-info">
          <AlertCircleIcon class="size-4" />
        </span>
        <div class="min-w-0 flex-1">
          <div class="text-13-medium text-v2-text-text-base">{desktop.t("question.title")}</div>
          <div class="mt-2.5 flex flex-col gap-3">
            <For each={props.question.questions}>
              {(item, idx) => (
                <div class="flex flex-col gap-1.5">
                  <Show when={item.header}>
                    <span class="text-10-medium uppercase tracking-wide text-v2-text-text-faint">{item.header}</span>
                  </Show>
                  <p class="text-12-medium text-v2-text-text-base">{item.question}</p>
                  <div class="flex flex-wrap gap-1.5">
                    <For each={item.options}>
                      {(opt) => {
                        const isPicked = () => (selected()[idx()] ?? []).includes(opt.label)
                        return (
                          <button
                            type="button"
                            class="rounded-lg border px-2.5 py-1.5 text-left text-11-medium transition-colors"
                            classList={{
                              "border-v2-state-border-info bg-v2-state-bg-info text-v2-state-fg-info": isPicked(),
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
              class="rounded-lg bg-v2-background-bg-accent px-3.5 py-1.5 text-12-medium text-v2-text-text-contrast transition-opacity hover:opacity-90 disabled:opacity-40"
              onClick={handleSubmit}
            >
              {desktop.t("question.submit")}
            </button>
            <button
              type="button"
              disabled={props.busy}
              class="rounded-lg border border-v2-border-border-muted px-3 py-1.5 text-12-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-02 disabled:opacity-40"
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
  currentValue: string
  rowValue: (row: EngineModelRow) => string
  onSelect: (value: string) => void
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

  const deduplicated = createMemo(() => {
    const byKey = new Map<string, EngineModelRow>()
    for (const row of props.models) {
      const key = String(row.model_key ?? row.model ?? "")
      if (!key) continue
      const existing = byKey.get(key)
      if (!existing || (!existing.route_id && row.route_id)) {
        byKey.set(key, row)
      }
    }
    return Array.from(byKey.values())
  })

  const filtered = createMemo(() => {
    const q = query().trim().toLowerCase()
    if (!q) return deduplicated()
    return deduplicated().filter((row) => {
      const label = `${String(row.model_key ?? "")} ${String(row.model ?? "")} ${String(row.protocol ?? "")}`.toLowerCase()
      return label.includes(q)
    })
  })

  return (
    <Show when={props.open}>
      <div
        class="fixed inset-0 z-50 flex items-start justify-center bg-black/45 pt-20 backdrop-blur-[2px]"
        onClick={props.onClose}
      >
        <div
          class="w-[520px] max-w-[calc(100vw-2rem)] overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base shadow-2xl"
          onClick={(event) => event.stopPropagation()}
        >
          <div class="flex items-center gap-2.5 border-b border-v2-border-border-muted px-4 py-3">
            <input
              ref={inputRef}
              type="text"
              autofocus
              class="min-w-0 flex-1 bg-transparent text-13-regular outline-none placeholder:text-v2-text-text-faint"
              placeholder={desktop.isZh() ? `搜索模型（共 ${deduplicated().length} 个可用）…` : `Search ${deduplicated().length} available models…`}
              value={query()}
              onInput={(event) => setQuery(event.currentTarget.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") {
                  event.preventDefault()
                  props.onClose()
                }
                if (event.key === "Enter" && filtered()[0]) {
                  event.preventDefault()
                  const picked = props.rowValue(filtered()[0])
                  props.onClose()
                  props.onSelect(picked)
                }
              }}
            />
            <span class="rounded border border-v2-border-border-muted px-1.5 py-0.5 text-[10px] text-v2-text-text-faint">ESC</span>
          </div>
          <div class="max-h-80 overflow-y-auto p-1.5">
            <For each={filtered()}>
              {(row) => {
                const value = () => props.rowValue(row)
                const active = () => value() === props.currentValue
                const label = () => String(row.model_key ?? row.model ?? "")
                const protocol = () => String(row.protocol ?? "")
                return (
                  <button
                    type="button"
                    class="flex w-full items-center justify-between gap-3 rounded-lg px-3 py-2 text-left transition-colors hover:bg-v2-background-bg-layer-01"
                    classList={{ "bg-v2-background-bg-layer-01": active() }}
                    onClick={() => {
                      props.onClose()
                      props.onSelect(value())
                    }}
                  >
                    <div class="min-w-0 flex-1">
                      <div class="truncate text-12-medium text-v2-text-text-base">{label()}</div>
                      <Show when={protocol()}>
                        <div class="truncate font-mono text-[10px] text-v2-text-text-faint">{protocol()}</div>
                      </Show>
                    </div>
                    <Show when={active()}>
                      <CheckCircleIcon class="size-4 shrink-0 text-v2-state-fg-success" />
                    </Show>
                  </button>
                )
              }}
            </For>
            <Show when={filtered().length === 0}>
              <div class="px-3 py-6 text-center text-12-regular text-v2-text-text-faint">
                {desktop.isZh() ? "没有匹配的模型" : "No matching models"}
              </div>
            </Show>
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
          class="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-6 backdrop-blur-sm"
          onClick={props.onClose}
        >
          <img
            src={`data:${img().mime};base64,${img().data}`}
            alt={img().name ?? "attachment"}
            class="max-h-[85vh] max-w-[90vw] rounded-xl border border-white/15 shadow-2xl"
            onClick={(event) => event.stopPropagation()}
          />
        </div>
      )}
    </Show>
  )
}
