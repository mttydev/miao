import { For, Match, Show, Switch, createEffect, onCleanup } from "solid-js"
import type { DocumentPreview } from "./doc-preview"
import { useDesktopText } from "./i18n"
import { ExternalLinkIcon, FileCodeIcon, XIcon } from "./icons"

function fileBaseName(path: string): string {
  const clean = path.replace(/[\\/]+$/, "")
  const parts = clean.split(/[\\/]/)
  return parts[parts.length - 1] || clean
}

export function DocumentPreviewModal(props: {
  open: boolean
  path?: string
  loading: boolean
  error?: string
  preview?: DocumentPreview
  onOpenExternal?: (path: string) => void
  onClose: () => void
}) {
  const desktop = useDesktopText()

  createEffect(() => {
    if (!props.open) return
    const handler = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault()
        props.onClose()
      }
    }
    window.addEventListener("keydown", handler)
    onCleanup(() => window.removeEventListener("keydown", handler))
  })

  return (
    <Show when={props.open}>
      <div
        class="miao-backdrop-enter fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-[4px]"
        onClick={props.onClose}
      >
        <div
          class="miao-modal-enter miao-modal-card flex max-h-[88vh] w-[920px] max-w-[calc(100vw-2rem)] flex-col overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base shadow-2xl"
          onClick={(event) => event.stopPropagation()}
        >
          {/* Header */}
          <div class="flex items-center justify-between gap-3 border-b border-v2-border-border-muted/70 px-4 py-3">
            <div class="flex min-w-0 items-center gap-2">
              <FileCodeIcon class="size-4 shrink-0 miao-accent-text" />
              <div class="min-w-0">
                <div class="flex items-center gap-2">
                  <span class="truncate text-13-medium text-v2-text-text-base">
                    {props.path ? fileBaseName(props.path) : desktop.t("preview.title")}
                  </span>
                  <Show when={props.preview}>
                    {(doc) => (
                      <span class="shrink-0 rounded-full miao-accent-pill px-2 py-0.5 font-mono text-[10px] uppercase">
                        {doc().kind}
                      </span>
                    )}
                  </Show>
                </div>
                <Show when={props.path}>
                  <div class="truncate font-mono text-[10.5px] text-v2-text-text-faint">{props.path}</div>
                </Show>
              </div>
            </div>
            <div class="flex shrink-0 items-center gap-1.5">
              <Show when={props.path && props.onOpenExternal}>
                <button
                  type="button"
                  class="miao-press inline-flex items-center gap-1 rounded-lg border border-v2-border-border-muted px-2.5 py-1 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                  onClick={() => props.path && props.onOpenExternal?.(props.path)}
                >
                  <ExternalLinkIcon class="size-3" />
                  <span>{desktop.t("preview.openExternal")}</span>
                </button>
              </Show>
              <button
                type="button"
                class="miao-press inline-flex size-7 items-center justify-center rounded-lg text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                onClick={props.onClose}
              >
                <XIcon class="size-4" />
              </button>
            </div>
          </div>

          {/* Body */}
          <div class="min-h-0 flex-1 overflow-auto bg-v2-background-bg-deep/40 p-4">
            <Show when={props.loading}>
              <div class="flex h-64 items-center justify-center text-12-regular text-v2-text-text-faint">
                {desktop.t("preview.loading")}
              </div>
            </Show>
            <Show when={!props.loading && props.error}>
              {(msg) => (
                <div class="miao-rust-surface rounded-xl border p-4 text-12-regular">{msg()}</div>
              )}
            </Show>
            <Show when={!props.loading && !props.error && props.preview}>
              {(doc) => (
                <Switch>
                  <Match when={doc().kind === "pdf" ? (doc() as Extract<DocumentPreview, { kind: "pdf" }>) : undefined}>
                    {(pdf) => (
                      <iframe
                        src={pdf().dataUrl}
                        title={fileBaseName(pdf().path)}
                        class="h-[72vh] w-full rounded-xl border border-v2-border-border-muted bg-white"
                      />
                    )}
                  </Match>
                  <Match when={doc().kind === "image" ? (doc() as Extract<DocumentPreview, { kind: "image" }>) : undefined}>
                    {(img) => (
                      <div class="flex items-center justify-center p-2">
                        <img
                          src={img().dataUrl}
                          alt={fileBaseName(img().path)}
                          class="max-h-[72vh] max-w-full rounded-xl border border-v2-border-border-muted shadow-md"
                        />
                      </div>
                    )}
                  </Match>
                  <Match when={doc().kind === "docx" ? (doc() as Extract<DocumentPreview, { kind: "docx" }>) : undefined}>
                    {(docx) => (
                      <div class="mx-auto max-w-[720px] rounded-xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-6 shadow-sm">
                        <Show
                          when={docx().paragraphs.length > 0}
                          fallback={
                            <p class="text-12-regular text-v2-text-text-faint">{desktop.t("preview.empty")}</p>
                          }
                        >
                          <div class="space-y-3 text-13-regular leading-relaxed text-v2-text-text-base">
                            <For each={docx().paragraphs}>
                              {(para) => <p class="whitespace-pre-wrap">{para}</p>}
                            </For>
                          </div>
                        </Show>
                      </div>
                    )}
                  </Match>
                  <Match when={doc().kind === "pptx" ? (doc() as Extract<DocumentPreview, { kind: "pptx" }>) : undefined}>
                    {(pptx) => (
                      <div class="flex flex-col gap-3">
                        <Show
                          when={pptx().slides.length > 0}
                          fallback={
                            <p class="text-center text-12-regular text-v2-text-text-faint">
                              {desktop.t("preview.empty")}
                            </p>
                          }
                        >
                          <For each={pptx().slides}>
                            {(slide) => (
                              <div class="rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-base p-4 shadow-sm">
                                <div class="miao-kicker mb-2 text-v2-text-text-faint">
                                  {desktop.t("preview.slideLabel", { index: slide.index })}
                                </div>
                                <div class="space-y-1.5 text-13-regular leading-relaxed text-v2-text-text-base">
                                  <For each={slide.lines}>
                                    {(line, idx) => (
                                      <div class={idx() === 0 ? "text-14-medium text-v2-text-text-base" : "text-v2-text-text-muted"}>
                                        {line}
                                      </div>
                                    )}
                                  </For>
                                </div>
                              </div>
                            )}
                          </For>
                        </Show>
                      </div>
                    )}
                  </Match>
                  <Match
                    when={
                      doc().kind === "xlsx" || doc().kind === "csv"
                        ? (doc() as Extract<DocumentPreview, { kind: "xlsx" | "csv" }>)
                        : undefined
                    }
                  >
                    {(sheet) => {
                      const header = () => sheet().rows[0] ?? []
                      const body = () => sheet().rows.slice(1)
                      return (
                        <div class="overflow-auto rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base">
                          <Show
                            when={sheet().rows.length > 0}
                            fallback={
                              <p class="p-6 text-center text-12-regular text-v2-text-text-faint">
                                {desktop.t("preview.empty")}
                              </p>
                            }
                          >
                            <table class="w-full border-collapse text-left font-mono text-[11.5px]">
                              <thead class="sticky top-0 bg-v2-background-bg-layer-01 text-v2-text-text-muted">
                                <tr>
                                  <For each={header()}>
                                    {(cell) => (
                                      <th class="border-b border-r border-v2-border-border-muted/70 px-2.5 py-1.5 font-medium">
                                        {cell}
                                      </th>
                                    )}
                                  </For>
                                </tr>
                              </thead>
                              <tbody>
                                <For each={body()}>
                                  {(row) => (
                                    <tr class="hover:bg-v2-background-bg-deep/60">
                                      <For each={row}>
                                        {(cell) => (
                                          <td class="border-b border-r border-v2-border-border-muted/40 px-2.5 py-1.5 text-v2-text-text-base">
                                            {cell}
                                          </td>
                                        )}
                                      </For>
                                    </tr>
                                  )}
                                </For>
                              </tbody>
                            </table>
                          </Show>
                        </div>
                      )
                    }}
                  </Match>
                  <Match when={doc().kind === "text" ? (doc() as Extract<DocumentPreview, { kind: "text" }>) : undefined}>
                    {(txt) => (
                      <pre class="overflow-auto whitespace-pre-wrap break-words rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base p-4 font-mono text-[12px] leading-relaxed text-v2-text-text-base">
                        {txt().content}
                      </pre>
                    )}
                  </Match>
                </Switch>
              )}
            </Show>
          </div>
        </div>
      </div>
    </Show>
  )
}
