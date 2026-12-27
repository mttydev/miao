import type { EngineDeliveryProof } from "@miao/app"
import { For, Show, createEffect, createSignal } from "solid-js"
import { useDesktopText } from "./i18n"
import { AlertCircleIcon, CheckCircleIcon, RefreshIcon, ShieldIcon, XIcon } from "./icons"

export type DeliveryProofModalProps = {
  open: boolean
  onClose: () => void
  onLoadProof: () => Promise<EngineDeliveryProof>
}

function backendLabel(backend: string): string {
  if (backend === "seatbelt") return "macOS Seatbelt"
  if (backend === "landlock") return "Linux Landlock"
  if (backend === "appcontainer") return "Windows AppContainer"
  if (backend === "none") return "Unsandboxed"
  return backend
}

export function DeliveryProofModal(props: DeliveryProofModalProps) {
  const desktop = useDesktopText()
  const [proof, setProof] = createSignal<EngineDeliveryProof | undefined>()
  const [loading, setLoading] = createSignal(false)
  const [error, setError] = createSignal<string | undefined>()
  const [copied, setCopied] = createSignal(false)

  const refresh = async () => {
    if (loading()) return
    setLoading(true)
    setError(undefined)
    try {
      const data = await props.onLoadProof()
      setProof(data)
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setLoading(false)
    }
  }

  createEffect(() => {
    if (props.open) void refresh()
  })

  const copyMarkdown = async () => {
    const current = proof()
    if (!current) return
    try {
      await navigator.clipboard.writeText(current.markdown)
      setCopied(true)
      window.setTimeout(() => setCopied(false), 2000)
    } catch {
      setError(desktop.t("proof.copyFailed"))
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
        <div class="flex max-h-[86vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base shadow-2xl">
          {/* Header */}
          <div class="flex items-center justify-between gap-3 border-b border-v2-border-border-muted px-5 py-3.5">
            <div class="flex min-w-0 items-center gap-2.5">
              <div class="inline-flex size-8 shrink-0 items-center justify-center rounded-xl bg-emerald-500/15 text-emerald-600 dark:text-emerald-400">
                <ShieldIcon class="size-4" />
              </div>
              <div class="min-w-0">
                <h2 class="truncate text-[14.5px] font-semibold text-v2-text-text-base">
                  {desktop.t("proof.title")}
                </h2>
                <p class="truncate text-[11.5px] text-v2-text-text-muted">{desktop.t("proof.subtitle")}</p>
              </div>
            </div>
            <div class="flex items-center gap-1">
              <button
                type="button"
                disabled={loading()}
                class="miao-press inline-flex size-8 items-center justify-center rounded-lg text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base disabled:opacity-40"
                title={desktop.t("proof.refresh")}
                onClick={() => void refresh()}
              >
                <RefreshIcon class="size-3.5" />
              </button>
              <button
                type="button"
                class="miao-press inline-flex size-8 items-center justify-center rounded-lg text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                onClick={props.onClose}
              >
                <XIcon class="size-4" />
              </button>
            </div>
          </div>

          <div class="min-h-0 flex-1 overflow-y-auto p-5">
            <Show when={error()}>
              {(msg) => <div class="miao-rust-surface mb-3 rounded-xl border px-3 py-2 text-[12px]">{msg()}</div>}
            </Show>

            <Show
              when={proof()}
              fallback={
                <div class="py-10 text-center text-[12px] text-v2-text-text-muted">
                  {loading() ? desktop.t("proof.loading") : desktop.t("proof.empty")}
                </div>
              }
            >
              {(data) => {
                const cachePct = () => {
                  const ratio = data().efficiency.cache_hit_ratio
                  return typeof ratio === "number" ? `${Math.round(ratio * 100)}%` : "—"
                }
                return (
                  <div class="flex flex-col gap-3.5">
                    {/* Verification Banner + SHA-256 Digest */}
                    <div
                      class="flex flex-wrap items-center justify-between gap-2 rounded-2xl border px-4 py-3"
                      classList={{
                        "border-emerald-500/35 bg-emerald-500/10": data().verified_status === "verified",
                        "miao-rust-surface": data().verified_status === "failed",
                        "border-v2-border-border-muted bg-v2-background-bg-deep/70":
                          data().verified_status !== "verified" && data().verified_status !== "failed",
                      }}
                    >
                      <div class="flex items-center gap-2">
                        <Show
                          when={data().verified_status === "verified"}
                          fallback={<AlertCircleIcon class="size-4 text-v2-text-text-muted" />}
                        >
                          <CheckCircleIcon class="size-4 text-emerald-600 dark:text-emerald-400" />
                        </Show>
                        <span class="text-[13px] font-semibold text-v2-text-text-base">
                          {data().verified_status === "verified"
                            ? desktop.t("proof.statusVerified")
                            : data().verified_status === "failed"
                              ? desktop.t("proof.statusFailed")
                              : desktop.t("proof.statusUnverified")}
                        </span>
                      </div>
                      <span
                        class="rounded-full bg-v2-background-bg-base/80 px-2.5 py-0.5 font-mono text-[10.5px] text-v2-text-text-muted"
                        title={data().proof_sha256}
                      >
                        sha256:{data().proof_short_id}
                      </span>
                    </div>

                    {/* OS Kernel Sandbox Attestation */}
                    <div class="rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-deep/65 p-3.5">
                      <div class="flex items-center justify-between gap-2">
                        <span class="miao-kicker text-v2-text-text-faint">{desktop.t("proof.sandboxTitle")}</span>
                        <span
                          class="rounded-full px-2 py-0.5 text-[10.5px] font-medium"
                          classList={{
                            "bg-emerald-500/15 text-emerald-600 dark:text-emerald-400": data().sandbox.enabled,
                            "miao-rust-pill": !data().sandbox.enabled,
                          }}
                        >
                          {backendLabel(data().sandbox.backend)}
                        </span>
                      </div>
                      <div class="mt-2 flex flex-wrap gap-1.5 text-[10.5px]">
                        <Show when={data().sandbox.safe_autopilot}>
                          <span class="rounded-lg bg-emerald-500/15 px-2 py-0.5 font-medium text-emerald-700 dark:text-emerald-300">
                            {desktop.t("proof.safeAutopilotActive")}
                          </span>
                        </Show>
                        <Show when={data().sandbox.zero_secret_env}>
                          <span class="rounded-lg bg-v2-background-bg-base px-2 py-0.5 text-v2-text-text-muted">
                            {desktop.t("proof.zeroSecretEnv")}
                          </span>
                        </Show>
                        <span class="rounded-lg bg-v2-background-bg-base px-2 py-0.5 text-v2-text-text-muted">
                          {desktop.t("proof.auditCounts", {
                            auto: data().sandbox.auto_allowed_count,
                            approved: data().sandbox.approvals_count,
                            denied: data().sandbox.denied_escalations,
                          })}
                        </span>
                      </div>
                    </div>

                    {/* Metrics Grid */}
                    <div class="grid grid-cols-3 gap-2.5">
                      <div class="rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep/65 p-3">
                        <div class="text-[10px] text-v2-text-text-faint">{desktop.t("proof.changesLabel")}</div>
                        <div class="mt-0.5 font-mono text-[13px] font-semibold text-v2-text-text-base">
                          {data().changes.file_count} · +{data().changes.additions}/-{data().changes.deletions}
                        </div>
                        <Show when={data().changes.branch}>
                          {(br) => (
                            <div class="mt-0.5 truncate font-mono text-[10px] text-v2-text-text-faint">
                              {br()} @ {data().changes.head_sha}
                            </div>
                          )}
                        </Show>
                      </div>
                      <div class="rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep/65 p-3">
                        <div class="text-[10px] text-v2-text-text-faint">KV-Cache Hit</div>
                        <div class="mt-0.5 font-mono text-[13px] font-semibold text-v2-text-text-base">
                          {cachePct()}
                        </div>
                        <div class="mt-0.5 font-mono text-[10px] text-v2-text-text-faint">
                          {desktop.t("proof.turnsCount", { turns: data().efficiency.turns })}
                        </div>
                      </div>
                      <div class="rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep/65 p-3">
                        <div class="text-[10px] text-v2-text-text-faint">{desktop.t("proof.spendLabel")}</div>
                        <div class="mt-0.5 font-mono text-[13px] font-semibold text-v2-text-text-base">
                          {data().efficiency.cost_amount.toFixed(4)} {data().efficiency.currency}
                        </div>
                        <div class="mt-0.5 font-mono text-[10px] text-v2-text-text-faint">
                          {data().efficiency.tool_calls} tools
                        </div>
                      </div>
                    </div>

                    {/* Executed Verification Receipts */}
                    <div class="rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-deep/65 p-3.5">
                      <div class="miao-kicker text-v2-text-text-faint">{desktop.t("proof.receiptsTitle")}</div>
                      <Show
                        when={data().verifications.length > 0}
                        fallback={
                          <p class="mt-2 text-[11.5px] text-v2-text-text-faint">
                            {desktop.t("proof.noReceipts")}
                          </p>
                        }
                      >
                        <div class="mt-2 flex max-h-40 flex-col gap-1.5 overflow-y-auto">
                          <For each={data().verifications}>
                            {(row) => (
                              <div class="flex items-center justify-between gap-2 rounded-lg bg-v2-background-bg-base px-2.5 py-1.5 text-[11px]">
                                <div class="flex min-w-0 items-center gap-2">
                                  <span
                                    class="shrink-0 rounded px-1.5 py-0.5 font-mono text-[9.5px] font-semibold"
                                    classList={{
                                      "bg-emerald-500/15 text-emerald-600 dark:text-emerald-400": row.ok,
                                      "miao-rust-pill": !row.ok,
                                    }}
                                  >
                                    {row.ok ? "PASS" : "FAIL"}
                                  </span>
                                  <span class="truncate font-mono text-v2-text-text-base" title={row.command}>
                                    {row.command}
                                  </span>
                                </div>
                                <span class="shrink-0 font-mono text-[10px] text-v2-text-text-faint">
                                  {row.source}
                                  {row.exit_code !== undefined && row.exit_code !== null ? ` · exit ${row.exit_code}` : ""}
                                </span>
                              </div>
                            )}
                          </For>
                        </div>
                      </Show>
                    </div>

                    {/* PR Markdown Footer */}
                    <div class="flex items-center justify-between gap-3 pt-1">
                      <span class="text-[11px] text-v2-text-text-faint">{desktop.t("proof.markdownHint")}</span>
                      <button
                        type="button"
                        class="miao-press inline-flex items-center gap-1.5 rounded-xl miao-accent-bg px-4 py-2 text-[12px] font-medium text-white hover:opacity-90"
                        onClick={() => void copyMarkdown()}
                      >
                        <CheckCircleIcon class="size-3.5" />
                        <span>{copied() ? desktop.t("proof.copied") : desktop.t("proof.copyMarkdown")}</span>
                      </button>
                    </div>
                  </div>
                )
              }}
            </Show>
          </div>
        </div>
      </div>
    </Show>
  )
}
