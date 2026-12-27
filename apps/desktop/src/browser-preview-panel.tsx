import type { EngineDetectedDevPort } from "@miao/app"
import { For, Show, createEffect, createMemo, createSignal } from "solid-js"
import {
  VIEWPORT_PRESETS,
  formatElementContextPrompt,
  normalizePreviewUrl,
  parseBrowserSnapshot,
  type BrowserPickedElement,
  type BrowserSnapshotSummary,
  type ViewportPresetId,
} from "./browser-preview"
import { useDesktopText } from "./i18n"
import { ExternalLinkIcon, GlobeIcon, RefreshIcon, SendIcon, XIcon } from "./icons"

export type BrowserPreviewPanelProps = {
  open: boolean
  sessionId: string | undefined
  isRemoteSession?: boolean
  onClose: () => void
  onDetectPorts: () => Promise<EngineDetectedDevPort[]>
  onBrowserAction: (sessionId: string, input: Record<string, unknown>) => Promise<Record<string, unknown>>
  onReadFileBase64?: (path: string) => Promise<string>
  onOpenExternal?: (url: string) => void
  onSendVisualContext: (prompt: string) => void
}

export function BrowserPreviewPanel(props: BrowserPreviewPanelProps) {
  const desktop = useDesktopText()
  const [urlInput, setUrlInput] = createSignal("http://127.0.0.1:5173")
  const [activeUrl, setActiveUrl] = createSignal<string | undefined>()
  const [frameKey, setFrameKey] = createSignal(0)
  const [viewport, setViewport] = createSignal<ViewportPresetId>("desktop")
  const [mode, setMode] = createSignal<"live" | "picker">("live")
  const [ports, setPorts] = createSignal<EngineDetectedDevPort[]>([])
  const [portsLoading, setPortsLoading] = createSignal(false)
  const [snapshot, setSnapshot] = createSignal<BrowserSnapshotSummary | undefined>()
  const [snapshotBusy, setSnapshotBusy] = createSignal(false)
  const [screenshotPath, setScreenshotPath] = createSignal<string | undefined>()
  const [screenshotDataUrl, setScreenshotDataUrl] = createSignal<string | undefined>()
  const [screenshotBusy, setScreenshotBusy] = createSignal(false)
  const [selectedElement, setSelectedElement] = createSignal<BrowserPickedElement | undefined>()
  const [elementFilter, setElementFilter] = createSignal("")
  const [annotationNote, setAnnotationNote] = createSignal("")
  const [error, setError] = createSignal<string | undefined>()

  const activePreset = createMemo(
    () => VIEWPORT_PRESETS.find((item) => item.id === viewport()) ?? VIEWPORT_PRESETS[0],
  )

  const filteredElements = createMemo(() => {
    const items = snapshot()?.elements ?? []
    const query = elementFilter().trim().toLowerCase()
    if (!query) return items
    return items.filter(
      (el) =>
        el.selector.toLowerCase().includes(query) ||
        el.text.toLowerCase().includes(query) ||
        el.tag.toLowerCase().includes(query) ||
        (el.role ?? "").toLowerCase().includes(query),
    )
  })

  const refreshPorts = async () => {
    if (portsLoading() || props.isRemoteSession) return
    setPortsLoading(true)
    try {
      const detected = await props.onDetectPorts()
      setPorts(detected)
      if (!activeUrl() && detected.length > 0) {
        setUrlInput(detected[0].url)
        setActiveUrl(detected[0].url)
      }
    } catch {
      // Non-fatal: operator can still type any URL manually.
    } finally {
      setPortsLoading(false)
    }
  }

  const navigateTo = (raw: string) => {
    setError(undefined)
    const normalized = normalizePreviewUrl(raw, {
      isRemoteSession: props.isRemoteSession,
      isZh: desktop.isZh(),
    })
    if (!normalized.ok) {
      setError(normalized.error)
      return undefined
    }
    setUrlInput(normalized.url)
    setActiveUrl(normalized.url)
    setFrameKey((k) => k + 1)
    return normalized.url
  }

  const runSnapshot = async () => {
    const sid = props.sessionId
    if (!sid || snapshotBusy()) return
    const target = navigateTo(urlInput())
    if (!target) return
    setSnapshotBusy(true)
    setError(undefined)
    try {
      const res = await props.onBrowserAction(sid, {
        action: "snapshot",
        url: target,
        max_elements: 80,
      })
      const parsed = parseBrowserSnapshot(res)
      setSnapshot(parsed)
      setSelectedElement(parsed.elements[0])
      setMode("picker")
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setSnapshotBusy(false)
    }
  }

  const runScreenshot = async () => {
    const sid = props.sessionId
    if (!sid || screenshotBusy()) return
    const target = navigateTo(urlInput())
    if (!target) return
    setScreenshotBusy(true)
    setError(undefined)
    try {
      const res = await props.onBrowserAction(sid, {
        action: "screenshot",
        url: target,
      })
      const savedPath = typeof res.path === "string" ? res.path : ".miao/browser-screenshot.png"
      setScreenshotPath(savedPath)
      if (props.onReadFileBase64) {
        try {
          const b64 = await props.onReadFileBase64(savedPath)
          if (b64) setScreenshotDataUrl(`data:image/png;base64,${b64}`)
        } catch {
          // Preview thumbnail optional; path reference is still attached.
        }
      }
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setScreenshotBusy(false)
    }
  }

  const sendVisualContext = () => {
    const target = activeUrl() ?? navigateTo(urlInput())
    if (!target) return
    const prompt = formatElementContextPrompt({
      pageUrl: snapshot()?.url || target,
      pageTitle: snapshot()?.title,
      element: selectedElement(),
      note: annotationNote(),
      screenshotPath: screenshotPath(),
      viewport: viewport(),
      isZh: desktop.isZh(),
    })
    props.onSendVisualContext(prompt)
    setAnnotationNote("")
  }

  createEffect(() => {
    if (props.open && ports().length === 0 && !props.isRemoteSession) {
      void refreshPorts()
    }
  })

  return (
    <Show when={props.open}>
      <section class="flex h-[340px] shrink-0 flex-col border-t border-v2-border-border-muted/80 bg-v2-background-bg-deep/95">
        {/* Header bar */}
        <div class="flex flex-wrap items-center justify-between gap-2 border-b border-v2-border-border-muted/70 bg-v2-background-bg-base/80 px-3 py-1.5">
          <div class="flex items-center gap-2">
            <GlobeIcon class="size-3.5 shrink-0 miao-accent-text" />
            <span class="text-[11.5px] font-medium text-v2-text-text-base">{desktop.t("browserPreview.title")}</span>
            <div class="flex items-center rounded-lg border border-v2-border-border-muted/80 bg-v2-background-bg-deep p-0.5 text-[10.5px]">
              <button
                type="button"
                class="miao-press rounded-md px-2 py-0.5 font-medium"
                classList={{
                  "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": mode() === "live",
                  "text-v2-text-text-muted hover:text-v2-text-text-base": mode() !== "live",
                }}
                onClick={() => setMode("live")}
              >
                {desktop.t("browserPreview.liveTab")}
              </button>
              <button
                type="button"
                class="miao-press rounded-md px-2 py-0.5 font-medium"
                classList={{
                  "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": mode() === "picker",
                  "text-v2-text-text-muted hover:text-v2-text-text-base": mode() !== "picker",
                }}
                onClick={() => setMode("picker")}
              >
                {desktop.t("browserPreview.pickerTab")}
                <Show when={(snapshot()?.elements.length ?? 0) > 0}>
                  <span class="ml-1 font-mono text-[9.5px] miao-accent-text">{snapshot()!.elements.length}</span>
                </Show>
              </button>
            </div>
          </div>

          <div class="flex items-center gap-1">
            <For each={VIEWPORT_PRESETS}>
              {(preset) => (
                <button
                  type="button"
                  class="miao-press rounded-md px-1.5 py-0.5 text-[10.5px]"
                  classList={{
                    "miao-accent-pill font-medium": viewport() === preset.id,
                    "text-v2-text-text-faint hover:text-v2-text-text-base": viewport() !== preset.id,
                  }}
                  onClick={() => setViewport(preset.id)}
                >
                  {desktop.isZh() ? preset.labelZh : preset.labelEn}
                </button>
              )}
            </For>
            <button
              type="button"
              class="miao-press ml-1 inline-flex size-6 items-center justify-center rounded-md text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
              title={desktop.t("browserPreview.close")}
              onClick={props.onClose}
            >
              <XIcon class="size-3.5" />
            </button>
          </div>
        </div>

        {/* URL & Dev-Server Port Bar */}
        <div class="flex flex-wrap items-center gap-1.5 border-b border-v2-border-border-muted/60 px-3 py-1.5">
          <form
            class="flex min-w-[220px] flex-1 items-center gap-1.5"
            onSubmit={(event) => {
              event.preventDefault()
              navigateTo(urlInput())
            }}
          >
            <input
              type="text"
              class="min-w-0 flex-1 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1 font-mono text-[11px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
              placeholder={desktop.t("browserPreview.urlPlaceholder")}
              value={urlInput()}
              onInput={(event) => setUrlInput(event.currentTarget.value)}
            />
            <button
              type="submit"
              class="miao-press rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-[11px] font-medium text-v2-text-text-base hover:border-v2-border-border-strong"
            >
              {desktop.t("browserPreview.go")}
            </button>
          </form>

          <button
            type="button"
            disabled={!props.sessionId || snapshotBusy()}
            class="miao-press rounded-lg border miao-accent-border miao-accent-pill px-2 py-1 text-[11px] font-medium hover:opacity-90 disabled:opacity-40"
            onClick={() => void runSnapshot()}
          >
            {snapshotBusy() ? desktop.t("browserPreview.picking") : desktop.t("browserPreview.pickElements")}
          </button>

          <button
            type="button"
            disabled={!props.sessionId || screenshotBusy()}
            class="miao-press rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-[11px] text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base disabled:opacity-40"
            onClick={() => void runScreenshot()}
          >
            {screenshotBusy() ? desktop.t("browserPreview.capturing") : desktop.t("browserPreview.screenshot")}
          </button>

          <Show when={!props.isRemoteSession}>
            <button
              type="button"
              disabled={portsLoading()}
              class="miao-press inline-flex items-center gap-1 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-[10.5px] text-v2-text-text-muted hover:text-v2-text-text-base disabled:opacity-40"
              title={desktop.t("browserPreview.detectPorts")}
              onClick={() => void refreshPorts()}
            >
              <RefreshIcon class={portsLoading() ? "size-3 animate-spin" : "size-3"} />
              <span>{desktop.t("browserPreview.ports")}</span>
            </button>
          </Show>

          <Show when={activeUrl() && props.onOpenExternal}>
            <button
              type="button"
              class="miao-press inline-flex items-center gap-1 rounded-lg px-1.5 py-1 text-[10.5px] text-v2-text-text-muted hover:text-v2-text-text-base"
              title={desktop.t("browserPreview.openExternal")}
              onClick={() => activeUrl() && props.onOpenExternal?.(activeUrl()!)}
            >
              <ExternalLinkIcon class="size-3" />
            </button>
          </Show>

          <Show when={ports().length > 0}>
            <div class="flex flex-wrap items-center gap-1">
              <For each={ports().slice(0, 6)}>
                {(item) => (
                  <button
                    type="button"
                    class="miao-press rounded-md border border-v2-border-border-muted/80 bg-v2-background-bg-base px-1.5 py-0.5 font-mono text-[10px] text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base"
                    classList={{ "miao-accent-pill": activeUrl() === item.url }}
                    onClick={() => navigateTo(item.url)}
                  >
                    :{item.port} {item.label}
                  </button>
                )}
              </For>
            </div>
          </Show>
        </div>

        <Show when={error()}>
          {(err) => (
            <div class="miao-rust-surface mx-3 mt-2 flex items-center justify-between gap-2 rounded-lg border px-2.5 py-1.5 text-[11px]">
              <span class="min-w-0 truncate">{err()}</span>
              <button type="button" class="shrink-0 opacity-70 hover:opacity-100" onClick={() => setError(undefined)}>
                ×
              </button>
            </div>
          )}
        </Show>

        {/* Main Workspace */}
        <div class="flex min-h-0 flex-1 overflow-hidden">
          <Show
            when={mode() === "live"}
            fallback={
              <div class="flex min-h-0 flex-1 gap-2 p-2.5">
                {/* Pickable Element List */}
                <div class="flex min-h-0 flex-1 flex-col gap-1.5 overflow-hidden rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-base p-2">
                  <div class="flex items-center gap-1.5">
                    <input
                      type="text"
                      class="min-w-0 flex-1 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-deep px-2 py-1 text-[11px] outline-none placeholder:text-v2-text-text-faint"
                      placeholder={desktop.t("browserPreview.filterPlaceholder")}
                      value={elementFilter()}
                      onInput={(event) => setElementFilter(event.currentTarget.value)}
                    />
                    <span class="shrink-0 font-mono text-[10px] text-v2-text-text-faint">
                      {filteredElements().length}
                    </span>
                  </div>
                  <div class="min-h-0 flex-1 space-y-1 overflow-y-auto pr-1">
                    <Show
                      when={filteredElements().length > 0}
                      fallback={
                        <div class="flex h-full items-center justify-center px-4 text-center text-[11px] text-v2-text-text-faint">
                          {desktop.t("browserPreview.pickerEmpty")}
                        </div>
                      }
                    >
                      <For each={filteredElements()}>
                        {(el) => (
                          <button
                            type="button"
                            class="miao-press flex w-full flex-col gap-0.5 rounded-lg border px-2 py-1.5 text-left text-[11px]"
                            classList={{
                              "miao-accent-surface miao-accent-border": selectedElement()?.selector === el.selector,
                              "border-v2-border-border-muted/60 bg-v2-background-bg-deep/50 hover:border-v2-border-border-strong":
                                selectedElement()?.selector !== el.selector,
                            }}
                            onClick={() => setSelectedElement(el)}
                          >
                            <div class="flex items-center gap-1.5">
                              <span class="rounded bg-v2-background-bg-base px-1 py-0.5 font-mono text-[9.5px] miao-accent-text">
                                {el.tag}
                              </span>
                              <Show when={el.role}>
                                <span class="font-mono text-[9.5px] text-v2-text-text-faint">{el.role}</span>
                              </Show>
                              <span class="min-w-0 flex-1 truncate font-medium text-v2-text-text-base">
                                {el.text || el.ariaLabel || el.placeholder || el.selector}
                              </span>
                            </div>
                            <div class="truncate font-mono text-[10px] text-v2-text-text-faint">{el.selector}</div>
                          </button>
                        )}
                      </For>
                    </Show>
                  </div>
                </div>

                {/* Visual Context Chip Composer */}
                <div class="flex w-[280px] shrink-0 flex-col gap-2 rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-base p-2.5">
                  <div class="text-[11px] font-medium text-v2-text-text-base">
                    {desktop.t("browserPreview.contextChipTitle")}
                  </div>
                  <Show when={selectedElement()}>
                    {(el) => (
                      <div class="rounded-lg border border-v2-border-border-muted/70 bg-v2-background-bg-deep/70 px-2 py-1.5 font-mono text-[10px]">
                        <div class="truncate miao-accent-text">{el().selector}</div>
                        <Show when={el().text}>
                          <div class="mt-0.5 truncate text-v2-text-text-muted">"{el().text}"</div>
                        </Show>
                      </div>
                    )}
                  </Show>
                  <Show when={screenshotDataUrl()}>
                    {(src) => (
                      <img
                        src={src()}
                        alt="Browser preview screenshot"
                        class="h-20 w-full rounded-lg border border-v2-border-border-muted/70 object-cover object-top"
                      />
                    )}
                  </Show>
                  <Show when={screenshotPath() && !screenshotDataUrl()}>
                    {(path) => (
                      <div class="truncate rounded-md bg-v2-background-bg-deep px-2 py-1 font-mono text-[10px] text-v2-text-text-muted">
                        {path()}
                      </div>
                    )}
                  </Show>
                  <textarea
                    rows={3}
                    class="min-h-0 flex-1 resize-none rounded-lg border border-v2-border-border-muted bg-v2-background-bg-deep px-2 py-1.5 text-[11px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                    placeholder={desktop.t("browserPreview.notePlaceholder")}
                    value={annotationNote()}
                    onInput={(event) => setAnnotationNote(event.currentTarget.value)}
                  />
                  <button
                    type="button"
                    disabled={!activeUrl() && !urlInput().trim()}
                    class="miao-press inline-flex items-center justify-center gap-1.5 rounded-lg miao-accent-bg px-3 py-1.5 text-[11px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                    onClick={sendVisualContext}
                  >
                    <SendIcon class="size-3" />
                    <span>{desktop.t("browserPreview.sendToAi")}</span>
                  </button>
                </div>
              </div>
            }
          >
            {/* Live Preview Iframe */}
            <div class="flex min-h-0 flex-1 items-start justify-center overflow-auto bg-v2-background-bg-deep/80 p-2">
              <Show
                when={activeUrl()}
                fallback={
                  <div class="flex h-full flex-col items-center justify-center gap-1.5 text-center text-[11.5px] text-v2-text-text-faint">
                    <span>{desktop.t("browserPreview.emptyHint")}</span>
                  </div>
                }
              >
                {(url) => (
                  <div
                    class="h-full overflow-hidden rounded-xl border border-v2-border-border-muted bg-white shadow-sm transition-all"
                    style={{
                      width: viewport() === "desktop" ? "100%" : `${activePreset().width}px`,
                      "max-width": "100%",
                    }}
                  >
                    <iframe
                      title="Miao Browser Preview"
                      src={`${url()}${frameKey() > 0 ? "" : ""}`}
                      class="h-full w-full border-0 bg-white"
                      sandbox="allow-scripts allow-same-origin allow-forms allow-popups"
                    />
                  </div>
                )}
              </Show>
            </div>
          </Show>
        </div>
      </section>
    </Show>
  )
}
