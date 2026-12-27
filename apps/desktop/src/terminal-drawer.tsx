import type { EngineTerminalReadResult, EngineTerminalStartResult } from "@miao/app"
import { For, Show, createEffect, createSignal, onCleanup } from "solid-js"
import { useDesktopText } from "./i18n"
import { ExternalLinkIcon, PlusIcon, SendIcon, TerminalIcon, TrashIcon, XIcon } from "./icons"
import { appendTerminalOutput, tailTerminalLines } from "./terminal-ansi"

type DrawerTab = {
  id: string
  title: string
  output: string
  cursor: number
  exited: boolean
}

export type TerminalDrawerProps = {
  open: boolean
  sessionId: string | undefined
  workspace: string | undefined
  onClose: () => void
  onStartTerminal: (sessionId: string) => Promise<EngineTerminalStartResult>
  onReadTerminal: (sessionId: string, id: string, cursor?: number) => Promise<EngineTerminalReadResult>
  onWriteTerminal: (sessionId: string, id: string, input: string) => Promise<void>
  onStopTerminal: (sessionId: string, id: string) => Promise<void>
  onSendOutputToAi?: (prompt: string) => void
  onOpenInMtty?: () => void
}

const MAX_TABS = 2

export function TerminalDrawer(props: TerminalDrawerProps) {
  const desktop = useDesktopText()
  const [tabs, setTabs] = createSignal<DrawerTab[]>([])
  const [activeId, setActiveId] = createSignal<string | undefined>()
  const [inputDraft, setInputDraft] = createSignal("")
  const [busy, setBusy] = createSignal(false)
  const [error, setError] = createSignal<string | undefined>()
  const [ownerSession, setOwnerSession] = createSignal<string | undefined>()
  let outputRef: HTMLPreElement | undefined
  let inputRef: HTMLInputElement | undefined

  const activeTab = () => tabs().find((tab) => tab.id === activeId()) ?? tabs()[0]

  const scrollOutputBottom = () => {
    if (!outputRef) return
    outputRef.scrollTop = outputRef.scrollHeight
  }

  const spawnTab = async () => {
    const sid = props.sessionId
    if (!sid || busy() || tabs().length >= MAX_TABS) return
    setBusy(true)
    setError(undefined)
    try {
      const started = await props.onStartTerminal(sid)
      const index = tabs().length + 1
      const next: DrawerTab = {
        id: started.id,
        title: `${desktop.t("ptyDrawer.tabPrefix")} ${index}`,
        output: "",
        cursor: 0,
        exited: false,
      }
      setOwnerSession(sid)
      setTabs((prev) => [...prev, next])
      setActiveId(started.id)
      queueMicrotask(() => inputRef?.focus())
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setBusy(false)
    }
  }

  const closeTab = async (tabId: string) => {
    const sid = ownerSession() ?? props.sessionId
    setTabs((prev) => prev.filter((item) => item.id !== tabId))
    if (activeId() === tabId) {
      const remaining = tabs().filter((item) => item.id !== tabId)
      setActiveId(remaining[0]?.id)
    }
    if (!sid) return
    await props.onStopTerminal(sid, tabId).catch(() => {})
  }

  const sendInput = async (raw: string) => {
    const sid = ownerSession() ?? props.sessionId
    const tab = activeTab()
    if (!sid || !tab || tab.exited) return
    setError(undefined)
    try {
      await props.onWriteTerminal(sid, tab.id, raw)
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    }
  }

  // Reset tab state cleanly when switching to a different Session.
  createEffect(() => {
    const sid = props.sessionId
    if (ownerSession() && sid && ownerSession() !== sid) {
      setTabs([])
      setActiveId(undefined)
      setOwnerSession(sid)
      setError(undefined)
    }
  })

  // Auto-open the first interactive PTY tab when the drawer opens with a Session.
  createEffect(() => {
    if (!props.open) return
    const sid = props.sessionId
    if (!sid) return
    if (tabs().length === 0 && !busy() && !error()) {
      void spawnTab()
    }
    queueMicrotask(() => inputRef?.focus())
  })

  // Poll incremental PTY output ONLY while the drawer is open and a tab is live.
  createEffect(() => {
    if (!props.open) return
    const sid = ownerSession() ?? props.sessionId
    const current = activeTab()
    if (!sid || !current || current.exited) return
    let cancelled = false
    const poll = async () => {
      const tab = activeTab()
      if (cancelled || !tab || tab.exited) return
      try {
        const res = await props.onReadTerminal(sid, tab.id, tab.cursor)
        if (cancelled) return
        if (res.output || res.exit) {
          setTabs((prev) =>
            prev.map((item) =>
              item.id === tab.id
                ? {
                    ...item,
                    output: appendTerminalOutput(item.output, res.output),
                    cursor: res.cursor,
                    exited: Boolean(res.exit),
                  }
                : item,
            ),
          )
          queueMicrotask(scrollOutputBottom)
        }
      } catch {
        // Ignore transient read errors while closing/switching sessions.
      }
    }
    void poll()
    const timer = window.setInterval(() => void poll(), 250)
    onCleanup(() => {
      cancelled = true
      window.clearInterval(timer)
    })
  })

  const sendOutputToAi = () => {
    const tab = activeTab()
    if (!tab || !props.onSendOutputToAi) return
    const snippet = tailTerminalLines(tab.output, 40)
    if (!snippet.trim()) return
    const prompt = desktop.isZh()
      ? `以下是当前终端的输出日志，请帮我分析原因并修复：\n\`\`\`\n${snippet}\n\`\`\``
      : `Here is the recent terminal output from this workspace. Please diagnose and fix any issues:\n\`\`\`\n${snippet}\n\`\`\``
    props.onSendOutputToAi(prompt)
  }

  return (
    <Show when={props.open}>
      <section class="flex h-60 shrink-0 flex-col border-t border-v2-border-border-muted bg-v2-background-bg-base select-text">
        {/* Drawer Header Bar */}
        <div class="flex h-9 shrink-0 items-center justify-between gap-2 border-b border-v2-border-border-muted/70 px-3 select-none">
          <div class="flex min-w-0 items-center gap-1.5">
            <TerminalIcon class="size-3.5 shrink-0 miao-accent-text" />
            <span class="text-11-medium text-v2-text-text-base">{desktop.t("ptyDrawer.title")}</span>
            <div class="ml-1 flex items-center gap-1">
              <For each={tabs()}>
                {(tab) => (
                  <div
                    class="inline-flex items-center gap-1 rounded-md border px-2 py-0.5 text-[11px]"
                    classList={{
                      "miao-accent-border miao-accent-pill": activeTab()?.id === tab.id,
                      "border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 text-v2-text-text-muted":
                        activeTab()?.id !== tab.id,
                    }}
                  >
                    <button
                      type="button"
                      class="font-mono"
                      onClick={() => setActiveId(tab.id)}
                    >
                      {tab.title}
                      {tab.exited ? " · exited" : ""}
                    </button>
                    <button
                      type="button"
                      class="opacity-70 hover:opacity-100"
                      title={desktop.t("ptyDrawer.closeTab")}
                      onClick={() => void closeTab(tab.id)}
                    >
                      <XIcon class="size-2.5" />
                    </button>
                  </div>
                )}
              </For>
              <Show when={props.sessionId && tabs().length < MAX_TABS}>
                <button
                  type="button"
                  disabled={busy()}
                  class="miao-press inline-flex size-6 items-center justify-center rounded-md border border-v2-border-border-muted/70 text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base disabled:opacity-40"
                  title={desktop.t("ptyDrawer.newTab")}
                  onClick={() => void spawnTab()}
                >
                  <PlusIcon class="size-3" />
                </button>
              </Show>
            </div>
          </div>

          <div class="flex shrink-0 items-center gap-1.5">
            <Show when={activeTab()?.output.trim() && props.onSendOutputToAi}>
              <button
                type="button"
                class="miao-press inline-flex items-center gap-1 rounded-md border border-v2-border-border-muted/75 px-2 py-0.5 text-[10.5px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                onClick={sendOutputToAi}
              >
                <SendIcon class="size-2.5" />
                <span>{desktop.t("ptyDrawer.sendToAi")}</span>
              </button>
            </Show>
            <Show when={props.onOpenInMtty}>
              <button
                type="button"
                class="miao-press inline-flex items-center gap-1 rounded-md border border-v2-border-border-muted/75 px-2 py-0.5 text-[10.5px] font-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                onClick={() => props.onOpenInMtty?.()}
              >
                <ExternalLinkIcon class="size-2.5" />
                <span>Open in mtty</span>
              </button>
            </Show>
            <button
              type="button"
              class="miao-press inline-flex size-6 items-center justify-center rounded-md text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
              title="Close (Ctrl+`)"
              onClick={props.onClose}
            >
              <XIcon class="size-3.5" />
            </button>
          </div>
        </div>

        {/* Output Surface */}
        <div class="relative flex min-h-0 flex-1 flex-col bg-v2-background-bg-deep/90">
          <Show when={error()}>
            {(msg) => (
              <div class="border-b border-red-500/30 bg-red-500/10 px-3 py-1.5 text-[11px] text-red-700 dark:text-red-300">
                {msg()}
              </div>
            )}
          </Show>
          <Show
            when={props.sessionId}
            fallback={
              <div class="flex flex-1 items-center justify-center px-4 text-11-regular text-v2-text-text-faint">
                {desktop.t("ptyDrawer.needSession")}
              </div>
            }
          >
            <pre
              ref={outputRef}
              class="min-h-0 flex-1 overflow-y-auto whitespace-pre-wrap break-words px-3 py-2 font-mono text-[11.5px] leading-relaxed text-v2-text-text-base"
            >
              {activeTab()?.output || desktop.t("ptyDrawer.readyHint")}
            </pre>
            <form
              class="flex shrink-0 items-center gap-1.5 border-t border-v2-border-border-muted/60 bg-v2-background-bg-base/95 px-2.5 py-1.5"
              onSubmit={(event) => {
                event.preventDefault()
                const text = inputDraft()
                setInputDraft("")
                void sendInput(`${text}\n`)
              }}
            >
              <span class="font-mono text-[11px] miao-accent-text">$</span>
              <input
                ref={inputRef}
                type="text"
                disabled={!activeTab() || activeTab()?.exited}
                class="min-w-0 flex-1 bg-transparent font-mono text-[11.5px] text-v2-text-text-base outline-none placeholder:text-v2-text-text-faint disabled:opacity-45"
                placeholder={desktop.t("ptyDrawer.inputPlaceholder")}
                value={inputDraft()}
                onInput={(event) => setInputDraft(event.currentTarget.value)}
                onKeyDown={(event) => {
                  if (event.ctrlKey && event.key.toLowerCase() === "c" && !inputDraft()) {
                    event.preventDefault()
                    void sendInput("\u0003")
                  }
                }}
              />
              <button
                type="button"
                disabled={!activeTab() || activeTab()?.exited}
                class="miao-press rounded-md border border-v2-border-border-muted/70 px-1.5 py-0.5 font-mono text-[10px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 disabled:opacity-40"
                title="Send Ctrl+C"
                onClick={() => void sendInput("\u0003")}
              >
                ^C
              </button>
              <button
                type="button"
                disabled={!activeTab()}
                class="miao-press inline-flex size-6 items-center justify-center rounded-md text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base disabled:opacity-40"
                title={desktop.t("ptyDrawer.clear")}
                onClick={() => {
                  const id = activeTab()?.id
                  if (!id) return
                  setTabs((prev) => prev.map((item) => (item.id === id ? { ...item, output: "" } : item)))
                }}
              >
                <TrashIcon class="size-3" />
              </button>
            </form>
          </Show>
        </div>
      </section>
    </Show>
  )
}
