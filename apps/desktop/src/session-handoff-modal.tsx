import { Show, createMemo, createSignal } from "solid-js"
import { useDesktopText } from "./i18n"
import { CheckCircleIcon, DownloadIcon, GlobeIcon, TerminalIcon, XIcon } from "./icons"
import { renderQrSvg } from "./qr-svg"
import {
  buildMobileHandoffUrl,
  parseAndVerifyHandoffBundle,
  type MiaoHandoffBundle,
} from "./session-handoff"
import type { DesktopRemoteControlStatus } from "./settings-modal"

export type SessionHandoffModalProps = {
  open: boolean
  onClose: () => void
  sessionId?: string
  sessionTitle?: string
  workspace?: string
  remoteControl?: DesktopRemoteControlStatus
  remoteControlBusy?: boolean
  onToggleRemoteControl?: () => void
  cliResumeCommand: string
  onOpenInMtty?: () => void
  onExportBundle: () => Promise<MiaoHandoffBundle>
  onRestoreBundle: (bundle: MiaoHandoffBundle, applyPatch: boolean) => Promise<{ patchApplied: boolean }>
}

export function SessionHandoffModal(props: SessionHandoffModalProps) {
  const desktop = useDesktopText()
  const [tab, setTab] = createSignal<"qr" | "migrate">("qr")
  const [universalLink, setUniversalLink] = createSignal(false)
  const [copiedKey, setCopiedKey] = createSignal<string | undefined>()
  const [busy, setBusy] = createSignal<"export" | "restore" | undefined>()
  const [notice, setNotice] = createSignal<{ ok: boolean; text: string } | undefined>()
  const [importedBundle, setImportedBundle] = createSignal<MiaoHandoffBundle | undefined>()
  const [applyPatch, setApplyPatch] = createSignal(true)

  const handoffUrl = createMemo(() =>
    buildMobileHandoffUrl({
      hubUrl: props.remoteControl?.hub_url,
      hostName: props.remoteControl?.host_name,
      sessionId: props.sessionId,
      universal: universalLink(),
    }),
  )

  const qrDataUrl = createMemo(() => {
    try {
      const svg = renderQrSvg(handoffUrl(), 3)
      return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`
    } catch {
      return undefined
    }
  })

  const copyText = async (key: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text)
      setCopiedKey(key)
      window.setTimeout(() => setCopiedKey(undefined), 1800)
    } catch {
      setNotice({ ok: false, text: desktop.t("handoff.copyFailed") })
    }
  }

  const handleExport = async () => {
    if (busy()) return
    setBusy("export")
    setNotice(undefined)
    try {
      const bundle = await props.onExportBundle()
      const blob = new Blob([JSON.stringify(bundle, null, 2)], { type: "application/json" })
      const url = URL.createObjectURL(blob)
      const a = document.createElement("a")
      a.href = url
      const shortId = (bundle.sessionId || "session").slice(0, 12)
      a.download = `miao-handoff-${shortId}.miao-handoff.json`
      document.body.appendChild(a)
      a.click()
      a.remove()
      window.setTimeout(() => URL.revokeObjectURL(url), 4000)
      setNotice({
        ok: true,
        text: desktop.t("handoff.exported", { sha: bundle.sha256.slice(0, 12) }),
      })
    } catch (cause) {
      setNotice({ ok: false, text: cause instanceof Error ? cause.message : String(cause) })
    } finally {
      setBusy(undefined)
    }
  }

  const handleFilePick = async (file: File | undefined) => {
    if (!file) return
    setNotice(undefined)
    try {
      const text = await file.text()
      const verified = await parseAndVerifyHandoffBundle(text)
      setImportedBundle(verified)
      setApplyPatch(Boolean(verified.git?.dirtyPatch))
      setNotice({
        ok: true,
        text: desktop.t("handoff.verified", { sha: verified.sha256.slice(0, 12) }),
      })
    } catch (cause) {
      setImportedBundle(undefined)
      setNotice({ ok: false, text: cause instanceof Error ? cause.message : String(cause) })
    }
  }

  const handleRestore = async () => {
    const bundle = importedBundle()
    if (!bundle || busy()) return
    setBusy("restore")
    setNotice(undefined)
    try {
      const res = await props.onRestoreBundle(bundle, applyPatch())
      setNotice({
        ok: true,
        text: res.patchApplied ? desktop.t("handoff.restoredWithPatch") : desktop.t("handoff.restored"),
      })
      setImportedBundle(undefined)
      window.setTimeout(() => props.onClose(), 700)
    } catch (cause) {
      setNotice({ ok: false, text: cause instanceof Error ? cause.message : String(cause) })
    } finally {
      setBusy(undefined)
    }
  }

  return (
    <Show when={props.open}>
      <div
        class="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-[2px]"
        onClick={(event) => {
          if (event.target === event.currentTarget) props.onClose()
        }}
      >
        <div class="flex max-h-[88vh] w-full max-w-xl flex-col overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base shadow-2xl">
          {/* Header */}
          <div class="flex items-center justify-between gap-3 border-b border-v2-border-border-muted px-5 py-3.5">
            <div class="flex min-w-0 items-center gap-2.5">
              <div class="miao-accent-pill inline-flex size-8 shrink-0 items-center justify-center rounded-xl">
                <GlobeIcon class="size-4" />
              </div>
              <div class="min-w-0">
                <h2 class="truncate text-[14.5px] font-semibold text-v2-text-text-base">
                  {desktop.t("handoff.modalTitle")}
                </h2>
                <p class="truncate text-[11.5px] text-v2-text-text-muted">{desktop.t("handoff.modalSubtitle")}</p>
              </div>
            </div>
            <button
              type="button"
              class="miao-press inline-flex size-8 shrink-0 items-center justify-center rounded-lg text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
              onClick={props.onClose}
            >
              <XIcon class="size-4" />
            </button>
          </div>

          {/* Tab Strip */}
          <div class="flex items-center gap-1 border-b border-v2-border-border-muted/70 px-5 py-2">
            <button
              type="button"
              class="miao-press rounded-lg px-3 py-1.5 text-[12px] font-medium"
              classList={{
                "miao-accent-pill": tab() === "qr",
                "text-v2-text-text-muted hover:bg-v2-background-bg-layer-01": tab() !== "qr",
              }}
              onClick={() => setTab("qr")}
            >
              {desktop.t("handoff.tabQr")}
            </button>
            <button
              type="button"
              class="miao-press rounded-lg px-3 py-1.5 text-[12px] font-medium"
              classList={{
                "miao-accent-pill": tab() === "migrate",
                "text-v2-text-text-muted hover:bg-v2-background-bg-layer-01": tab() !== "migrate",
              }}
              onClick={() => setTab("migrate")}
            >
              {desktop.t("handoff.tabMigrate")}
            </button>
          </div>

          <div class="min-h-0 flex-1 overflow-y-auto p-5">
            <Show when={notice()}>
              {(msg) => (
                <div
                  class="mb-3 rounded-xl border px-3 py-2 text-[11.5px]"
                  classList={{
                    "border-emerald-500/35 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300": msg().ok,
                    "miao-rust-surface": !msg().ok,
                  }}
                >
                  {msg().text}
                </div>
              )}
            </Show>

            <Show when={tab() === "qr"}>
              <div class="flex flex-col items-center gap-3.5">
                {/* Live Remote Control Status Strip */}
                <div class="flex w-full items-center justify-between gap-2 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep/65 px-3.5 py-2.5 text-[11.5px]">
                  <div class="min-w-0">
                    <div class="font-medium text-v2-text-text-base">
                      {props.remoteControl?.enabled ? desktop.t("handoff.remoteReady") : desktop.t("handoff.remoteOff")}
                    </div>
                    <div class="truncate font-mono text-[10.5px] text-v2-text-text-faint">
                      {props.remoteControl?.host_name || "localhost"} · {props.remoteControl?.hub_url || "https://hub.miao.biz"}
                    </div>
                  </div>
                  <Show when={props.onToggleRemoteControl}>
                    <button
                      type="button"
                      disabled={props.remoteControlBusy}
                      class="miao-press shrink-0 rounded-lg px-2.5 py-1 text-[11px] font-medium disabled:opacity-40"
                      classList={{
                        "miao-accent-bg text-white": !props.remoteControl?.enabled,
                        "border border-v2-border-border-muted bg-v2-background-bg-base text-v2-text-text-muted":
                          Boolean(props.remoteControl?.enabled),
                      }}
                      onClick={() => props.onToggleRemoteControl?.()}
                    >
                      {props.remoteControlBusy
                        ? desktop.t("remote.toggling")
                        : props.remoteControl?.enabled
                          ? desktop.t("remote.on")
                          : desktop.t("handoff.enableRemote")}
                    </button>
                  </Show>
                </div>

                {/* Scannable QR Code */}
                <Show when={qrDataUrl()}>
                  {(src) => (
                    <div class="flex flex-col items-center gap-2 rounded-2xl border border-v2-border-border-muted bg-white p-3 shadow-xs">
                      <img src={src()} alt="MiaoRemote QR" class="size-44" />
                    </div>
                  )}
                </Show>

                <div class="flex items-center gap-1.5 text-[11px]">
                  <button
                    type="button"
                    class="miao-press rounded-lg px-2.5 py-1 font-medium"
                    classList={{
                      "bg-v2-background-bg-layer-02 text-v2-text-text-base": !universalLink(),
                      "text-v2-text-text-faint hover:text-v2-text-text-base": universalLink(),
                    }}
                    onClick={() => setUniversalLink(false)}
                  >
                    App Link (miao://)
                  </button>
                  <button
                    type="button"
                    class="miao-press rounded-lg px-2.5 py-1 font-medium"
                    classList={{
                      "bg-v2-background-bg-layer-02 text-v2-text-text-base": universalLink(),
                      "text-v2-text-text-faint hover:text-v2-text-text-base": !universalLink(),
                    }}
                    onClick={() => setUniversalLink(true)}
                  >
                    Hub Web URL
                  </button>
                </div>

                {/* Copyable URL + CLI / mtty handoff */}
                <div class="flex w-full flex-col gap-2">
                  <div class="flex items-center gap-1.5 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-2.5 py-1.5">
                    <span class="min-w-0 flex-1 truncate font-mono text-[10.5px] text-v2-text-text-muted">
                      {handoffUrl()}
                    </span>
                    <button
                      type="button"
                      class="miao-press shrink-0 rounded-md border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-0.5 text-[10.5px] font-medium text-v2-text-text-base"
                      onClick={() => void copyText("url", handoffUrl())}
                    >
                      {copiedKey() === "url" ? desktop.t("handoff.copied") : desktop.t("handoff.copy")}
                    </button>
                  </div>

                  <div class="flex items-center gap-1.5 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-2.5 py-1.5">
                    <TerminalIcon class="size-3.5 shrink-0 text-v2-text-text-faint" />
                    <span class="min-w-0 flex-1 truncate font-mono text-[10.5px] text-v2-text-text-muted">
                      {props.cliResumeCommand}
                    </span>
                    <button
                      type="button"
                      class="miao-press shrink-0 rounded-md border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-0.5 text-[10.5px] font-medium text-v2-text-text-base"
                      onClick={() => void copyText("cli", props.cliResumeCommand)}
                    >
                      {copiedKey() === "cli" ? desktop.t("handoff.copied") : desktop.t("handoff.copy")}
                    </button>
                    <Show when={props.onOpenInMtty}>
                      <button
                        type="button"
                        class="miao-press shrink-0 rounded-md miao-accent-pill px-2 py-0.5 text-[10.5px] font-medium"
                        onClick={() => {
                          props.onOpenInMtty?.()
                          props.onClose()
                        }}
                      >
                        mtty
                      </button>
                    </Show>
                  </div>
                </div>
              </div>
            </Show>

            <Show when={tab() === "migrate"}>
              <div class="flex flex-col gap-4">
                {/* Export Hibernation Bundle */}
                <div class="flex flex-col gap-2 rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-deep/65 p-4">
                  <div class="text-[13px] font-semibold text-v2-text-text-base">
                    {desktop.t("handoff.exportTitle")}
                  </div>
                  <p class="text-[11.5px] leading-relaxed text-v2-text-text-muted">
                    {desktop.t("handoff.exportDesc")}
                  </p>
                  <div class="pt-1">
                    <button
                      type="button"
                      disabled={!props.sessionId || Boolean(busy())}
                      class="miao-press inline-flex items-center gap-1.5 rounded-xl miao-accent-bg px-3.5 py-2 text-[12px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                      onClick={() => void handleExport()}
                    >
                      <DownloadIcon class="size-3.5" />
                      <span>{busy() === "export" ? desktop.t("handoff.exporting") : desktop.t("handoff.exportBtn")}</span>
                    </button>
                  </div>
                </div>

                {/* Import & Resume Bundle */}
                <div class="flex flex-col gap-2.5 rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-deep/65 p-4">
                  <div class="text-[13px] font-semibold text-v2-text-text-base">
                    {desktop.t("handoff.importTitle")}
                  </div>
                  <p class="text-[11.5px] leading-relaxed text-v2-text-text-muted">
                    {desktop.t("handoff.importDesc")}
                  </p>
                  <label class="miao-press inline-flex cursor-pointer items-center justify-center rounded-xl border border-dashed border-v2-border-border-strong bg-v2-background-bg-base px-4 py-3 text-[12px] font-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01">
                    <span>{desktop.t("handoff.chooseBundle")}</span>
                    <input
                      type="file"
                      accept=".json,.miao-handoff.json,application/json"
                      class="hidden"
                      onChange={(event) => void handleFilePick(event.currentTarget.files?.[0])}
                    />
                  </label>

                  <Show when={importedBundle()}>
                    {(bundle) => (
                      <div class="flex flex-col gap-2 rounded-xl border border-emerald-500/30 bg-v2-background-bg-base p-3 text-[11.5px]">
                        <div class="flex items-center justify-between gap-2">
                          <span class="truncate font-semibold text-v2-text-text-base">{bundle().title}</span>
                          <span class="shrink-0 font-mono text-[10px] text-emerald-600 dark:text-emerald-400">
                            sha256:{bundle().sha256.slice(0, 10)}
                          </span>
                        </div>
                        <div class="flex flex-wrap gap-2 font-mono text-[10.5px] text-v2-text-text-faint">
                          <span>{bundle().messages.length} msgs</span>
                          <Show when={bundle().git?.branch}>
                            {(br) => (
                              <span>
                                {br()} @ {bundle().git?.headSha}
                              </span>
                            )}
                          </Show>
                          <Show when={(bundle().git?.changedFiles.length ?? 0) > 0}>
                            <span>{bundle().git!.changedFiles.length} files</span>
                          </Show>
                        </div>
                        <Show when={bundle().git?.dirtyPatch}>
                          <label class="flex items-center gap-2 text-[11.5px] text-v2-text-text-base">
                            <input
                              type="checkbox"
                              checked={applyPatch()}
                              onChange={(event) => setApplyPatch(event.currentTarget.checked)}
                            />
                            <span>{desktop.t("handoff.applyPatchLabel")}</span>
                          </label>
                        </Show>
                        <div class="flex justify-end pt-1">
                          <button
                            type="button"
                            disabled={Boolean(busy())}
                            class="miao-press inline-flex items-center gap-1.5 rounded-xl miao-accent-bg px-3.5 py-1.5 text-[12px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                            onClick={() => void handleRestore()}
                          >
                            <CheckCircleIcon class="size-3.5" />
                            <span>
                              {busy() === "restore" ? desktop.t("handoff.restoring") : desktop.t("handoff.restoreBtn")}
                            </span>
                          </button>
                        </div>
                      </div>
                    )}
                  </Show>
                </div>
              </div>
            </Show>
          </div>
        </div>
      </div>
    </Show>
  )
}
