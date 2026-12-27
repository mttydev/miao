import type {
  EngineModelRow,
  EngineRaceAdoptResult,
  EngineRaceCandidateSpec,
  EngineRaceCandidateStatus,
  EngineRaceInfo,
  EngineRaceVerifyResult,
} from "@miao/app"
import { For, Show, createEffect, createMemo, createSignal, onCleanup } from "solid-js"
import {
  defaultRaceCandidates,
  extraThirdRaceCandidate,
  recommendedRaceWinnerId,
  type RaceDraftCandidate,
} from "./branch-race"
import { useDesktopText } from "./i18n"
import { CheckCircleIcon, ForkIcon, RefreshIcon, SparklesIcon, XIcon, ZapIcon } from "./icons"

export type BranchRaceModalProps = {
  open: boolean
  onClose: () => void
  initialPrompt: string
  initialVerifyCommand?: string
  models: EngineModelRow[]
  activeRace: EngineRaceInfo | undefined
  onStartRace: (input: {
    prompt: string
    candidates: EngineRaceCandidateSpec[]
    verifyCommand?: string
  }) => Promise<EngineRaceInfo>
  onPollStatus: (race: EngineRaceInfo) => Promise<EngineRaceCandidateStatus[]>
  onVerifyCandidate: (worktreePath: string, command: string) => Promise<EngineRaceVerifyResult>
  onAdoptWinner: (race: EngineRaceInfo, winnerSessionId: string, winnerWorktreePath: string) => Promise<EngineRaceAdoptResult>
  onDiscardRace: (race: EngineRaceInfo) => Promise<void>
  onOpenBranchSession: (sessionId: string) => void
}

function formatRaceMoney(amount: number, currency: string): string {
  const cur = currency.trim().toUpperCase()
  const sym = cur === "CNY" || cur === "RMB" ? "¥" : cur === "EUR" ? "€" : "$"
  if (amount <= 0) return `${sym}0.00`
  if (amount < 0.01) return `${sym}${amount.toFixed(4)}`
  return `${sym}${amount.toFixed(3)}`
}

export function BranchRaceModal(props: BranchRaceModalProps) {
  const desktop = useDesktopText()
  const [prompt, setPrompt] = createSignal("")
  const [verifyCmd, setVerifyCmd] = createSignal("")
  const [drafts, setDrafts] = createSignal<RaceDraftCandidate[]>(defaultRaceCandidates(desktop.isZh()))
  const [starting, setStarting] = createSignal(false)
  const [busyAction, setBusyAction] = createSignal<string | undefined>()
  const [error, setError] = createSignal<string | undefined>()
  const [statuses, setStatuses] = createSignal<EngineRaceCandidateStatus[]>([])
  const [verifications, setVerifications] = createSignal<Record<string, EngineRaceVerifyResult | undefined>>({})
  const [adoptingId, setAdoptingId] = createSignal<string | undefined>()
  const [expandedVerifyId, setExpandedVerifyId] = createSignal<string | undefined>()

  createEffect(() => {
    if (!props.open) return
    if (!props.activeRace) {
      if (!prompt().trim() && props.initialPrompt.trim()) {
        setPrompt(props.initialPrompt.trim())
      }
      if (!verifyCmd().trim() && props.initialVerifyCommand?.trim()) {
        setVerifyCmd(props.initialVerifyCommand.trim())
      }
    } else if (props.activeRace.verify_command && !verifyCmd().trim()) {
      setVerifyCmd(props.activeRace.verify_command)
    }
  })

  const refreshStatuses = async () => {
    const race = props.activeRace
    if (!race) return
    try {
      const list = await props.onPollStatus(race)
      setStatuses(list)
    } catch {
      // Transient polling errors recover on next tick
    }
  }

  createEffect(() => {
    const race = props.activeRace
    if (!props.open || !race) return
    void refreshStatuses()
    const timer = window.setInterval(() => {
      const current = statuses()
      const anyRunning = current.length === 0 || current.some((item) => item.state === "running")
      if (anyRunning) void refreshStatuses()
    }, 2500)
    onCleanup(() => window.clearInterval(timer))
  })

  const statusBySession = createMemo(() => {
    const map = new Map<string, EngineRaceCandidateStatus>()
    for (const item of statuses()) map.set(item.session_id, item)
    return map
  })

  const recommendedId = createMemo(() => recommendedRaceWinnerId(statuses(), verifications()))

  const modelChoices = createMemo(() =>
    props.models.map((row) => {
      const protocol = typeof row.protocol === "string" ? row.protocol : ""
      const model = typeof row.model === "string" ? row.model : ""
      const routeId = typeof row.route_id === "string" ? row.route_id : undefined
      const displayName = typeof row.display_name === "string" && row.display_name ? row.display_name : model
      return {
        key: `${routeId ?? ""}|${protocol}|${model}`,
        label: displayName,
        protocol,
        model,
        routeId,
      }
    }),
  )

  const updateDraft = (id: string, patch: Partial<RaceDraftCandidate>) => {
    setDrafts((prev) => prev.map((item) => (item.id === id ? { ...item, ...patch } : item)))
  }

  const toggleThirdCandidate = () => {
    setDrafts((prev) => {
      if (prev.length >= 3) return prev.slice(0, 2)
      return [...prev, extraThirdRaceCandidate(desktop.isZh())]
    })
  }

  const handleStart = async () => {
    const cleanPrompt = prompt().trim()
    if (!cleanPrompt || starting()) return
    setStarting(true)
    setError(undefined)
    try {
      const candidates: EngineRaceCandidateSpec[] = drafts().map((draft) => {
        const picked = draft.modelKey ? modelChoices().find((choice) => choice.key === draft.modelKey) : undefined
        return {
          label: draft.label.trim() || "Branch",
          ...(draft.strategyHint.trim() ? { strategy_hint: draft.strategyHint.trim() } : {}),
          ...(picked
            ? {
                model: {
                  protocol: picked.protocol,
                  model: picked.model,
                  ...(picked.routeId ? { route_id: picked.routeId } : {}),
                },
              }
            : {}),
        }
      })
      setStatuses([])
      setVerifications({})
      await props.onStartRace({
        prompt: cleanPrompt,
        candidates,
        verifyCommand: verifyCmd().trim() || undefined,
      })
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setStarting(false)
    }
  }

  const runVerifyOne = async (sessionId: string, worktreePath: string) => {
    const cmd = verifyCmd().trim()
    if (!cmd || busyAction()) return
    setBusyAction(`verify:${sessionId}`)
    setError(undefined)
    try {
      const res = await props.onVerifyCandidate(worktreePath, cmd)
      setVerifications((prev) => ({ ...prev, [sessionId]: res }))
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setBusyAction(undefined)
    }
  }

  const runVerifyAll = async () => {
    const race = props.activeRace
    const cmd = verifyCmd().trim()
    if (!race || !cmd || busyAction()) return
    setBusyAction("verify:all")
    setError(undefined)
    try {
      const settled = await Promise.all(
        race.candidates.map(async (cand) => {
          const res = await props.onVerifyCandidate(cand.worktree_path, cmd)
          return [cand.session_id, res] as const
        }),
      )
      setVerifications((prev) => {
        const next = { ...prev }
        for (const [sid, res] of settled) next[sid] = res
        return next
      })
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setBusyAction(undefined)
    }
  }

  const handleAdopt = async (winnerSessionId: string, winnerWorktreePath: string) => {
    const race = props.activeRace
    if (!race || adoptingId() || busyAction()) return
    setAdoptingId(winnerSessionId)
    setError(undefined)
    try {
      await props.onAdoptWinner(race, winnerSessionId, winnerWorktreePath)
      setStatuses([])
      setVerifications({})
      props.onClose()
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setAdoptingId(undefined)
    }
  }

  const handleDiscard = async () => {
    const race = props.activeRace
    if (!race || busyAction() || adoptingId()) return
    setBusyAction("discard")
    setError(undefined)
    try {
      await props.onDiscardRace(race)
      setStatuses([])
      setVerifications({})
      props.onClose()
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setBusyAction(undefined)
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
        <div class="flex max-h-[88vh] w-full max-w-5xl flex-col overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base shadow-2xl">
          {/* Header */}
          <div class="flex items-center justify-between gap-3 border-b border-v2-border-border-muted px-5 py-3.5">
            <div class="flex min-w-0 items-center gap-2.5">
              <div class="miao-accent-pill inline-flex size-8 shrink-0 items-center justify-center rounded-xl">
                <ForkIcon class="size-4" />
              </div>
              <div class="min-w-0">
                <div class="flex items-center gap-2">
                  <h2 class="truncate text-[14.5px] font-semibold text-v2-text-text-base">
                    {desktop.t("race.title")}
                  </h2>
                  <span class="miao-accent-pill rounded-full px-2 py-0.5 text-[10px] font-medium">
                    {desktop.t("race.kvCacheBadge")}
                  </span>
                </div>
                <p class="truncate text-[11.5px] text-v2-text-text-muted">{desktop.t("race.subtitle")}</p>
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

          <Show when={error()}>
            {(msg) => (
              <div class="miao-rust-surface mx-5 mt-3 rounded-xl border px-3 py-2 text-[12px]">{msg()}</div>
            )}
          </Show>

          <div class="min-h-0 flex-1 overflow-y-auto p-5">
            <Show
              when={props.activeRace}
              fallback={
                /* Setup View */
                <div class="flex flex-col gap-4">
                  <div class="flex flex-col gap-1.5">
                    <label class="text-[12px] font-medium text-v2-text-text-base">
                      {desktop.t("race.promptLabel")}
                    </label>
                    <textarea
                      rows={3}
                      class="w-full resize-y rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-3 py-2 text-[12.5px] text-v2-text-text-base outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                      placeholder={desktop.t("race.promptPlaceholder")}
                      value={prompt()}
                      onInput={(event) => setPrompt(event.currentTarget.value)}
                    />
                  </div>

                  <div class="flex flex-col gap-1.5">
                    <label class="text-[12px] font-medium text-v2-text-text-base">
                      {desktop.t("race.verifyLabel")}
                    </label>
                    <input
                      type="text"
                      class="w-full rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-3 py-2 font-mono text-[12px] text-v2-text-text-base outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                      placeholder={desktop.t("race.verifyPlaceholder")}
                      value={verifyCmd()}
                      onInput={(event) => setVerifyCmd(event.currentTarget.value)}
                    />
                  </div>

                  <div class="flex items-center justify-between">
                    <span class="text-[12px] font-medium text-v2-text-text-base">
                      {desktop.t("race.branchesLabel", { count: drafts().length })}
                    </span>
                    <button
                      type="button"
                      class="miao-press rounded-lg border border-v2-border-border-muted px-2.5 py-1 text-[11px] font-medium text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base"
                      onClick={toggleThirdCandidate}
                    >
                      {drafts().length >= 3 ? desktop.t("race.removeThird") : desktop.t("race.addThird")}
                    </button>
                  </div>

                  <div
                    class="grid gap-3"
                    classList={{
                      "grid-cols-1 md:grid-cols-2": drafts().length === 2,
                      "grid-cols-1 md:grid-cols-3": drafts().length >= 3,
                    }}
                  >
                    <For each={drafts()}>
                      {(draft) => (
                        <div class="flex flex-col gap-2 rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-deep/65 p-3.5">
                          <input
                            type="text"
                            class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-[12px] font-medium text-v2-text-text-base outline-none focus:border-v2-border-border-strong"
                            value={draft.label}
                            onInput={(event) => updateDraft(draft.id, { label: event.currentTarget.value })}
                          />
                          <textarea
                            rows={2}
                            class="resize-none rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-[11.5px] text-v2-text-text-muted outline-none focus:border-v2-border-border-strong"
                            placeholder={desktop.t("race.strategyPlaceholder")}
                            value={draft.strategyHint}
                            onInput={(event) => updateDraft(draft.id, { strategyHint: event.currentTarget.value })}
                          />
                          <select
                            class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-[11.5px] text-v2-text-text-base outline-none focus:border-v2-border-border-strong"
                            value={draft.modelKey}
                            onChange={(event) => updateDraft(draft.id, { modelKey: event.currentTarget.value })}
                          >
                            <option value="">{desktop.t("race.inheritModel")}</option>
                            <For each={modelChoices()}>
                              {(choice) => <option value={choice.key}>{choice.label}</option>}
                            </For>
                          </select>
                        </div>
                      )}
                    </For>
                  </div>

                  <div class="flex items-center justify-between gap-3 pt-1">
                    <div class="flex items-center gap-1.5 text-[11.5px] text-v2-text-text-muted">
                      <ZapIcon class="size-3.5 miao-accent-text" />
                      <span>{desktop.t("race.isolationHint")}</span>
                    </div>
                    <button
                      type="button"
                      disabled={starting() || !prompt().trim()}
                      class="miao-press inline-flex items-center gap-1.5 rounded-xl miao-accent-bg px-4 py-2 text-[12.5px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                      onClick={() => void handleStart()}
                    >
                      <ZapIcon class="size-3.5" />
                      <span>{starting() ? desktop.t("race.starting") : desktop.t("race.startBtn")}</span>
                    </button>
                  </div>
                </div>
              }
            >
              {(race) => (
                /* Live Arena Comparison View */
                <div class="flex flex-col gap-4">
                  <div class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/65 px-3.5 py-2.5 text-[11.5px]">
                    <div class="flex flex-wrap items-center gap-2.5 text-v2-text-text-muted">
                      <span class="font-mono text-v2-text-text-base">BASE {race().base_commit}</span>
                      <span>·</span>
                      <span>
                        {desktop.t("race.sharedPrefixInfo", { count: race().shared_prefix_messages })}
                      </span>
                      <Show when={race().dirty_patch_propagated}>
                        <span class="miao-accent-pill rounded-full px-2 py-0.5 text-[10px]">
                          {desktop.t("race.dirtySynced")}
                        </span>
                      </Show>
                    </div>
                    <div class="flex items-center gap-1.5">
                      <input
                        type="text"
                        class="w-44 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 font-mono text-[11px] outline-none focus:border-v2-border-border-strong"
                        placeholder={desktop.t("race.verifyPlaceholder")}
                        value={verifyCmd()}
                        onInput={(event) => setVerifyCmd(event.currentTarget.value)}
                      />
                      <button
                        type="button"
                        disabled={!verifyCmd().trim() || Boolean(busyAction())}
                        class="miao-press inline-flex items-center gap-1 rounded-lg border border-v2-border-border-strong bg-v2-background-bg-base px-2.5 py-1 text-[11px] font-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01 disabled:opacity-40"
                        onClick={() => void runVerifyAll()}
                      >
                        <CheckCircleIcon class="size-3" />
                        <span>
                          {busyAction() === "verify:all" ? desktop.t("race.verifying") : desktop.t("race.verifyAll")}
                        </span>
                      </button>
                      <button
                        type="button"
                        class="miao-press inline-flex size-7 items-center justify-center rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base text-v2-text-text-muted hover:text-v2-text-text-base"
                        title={desktop.t("race.refresh")}
                        onClick={() => void refreshStatuses()}
                      >
                        <RefreshIcon class="size-3" />
                      </button>
                      <button
                        type="button"
                        disabled={Boolean(busyAction()) || Boolean(adoptingId())}
                        class="miao-press rounded-lg px-2.5 py-1 text-[11px] font-medium text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base disabled:opacity-40"
                        onClick={() => void handleDiscard()}
                      >
                        {desktop.t("race.discard")}
                      </button>
                    </div>
                  </div>

                  <div
                    class="grid gap-3.5"
                    classList={{
                      "grid-cols-1 md:grid-cols-2": race().candidates.length === 2,
                      "grid-cols-1 md:grid-cols-3": race().candidates.length >= 3,
                    }}
                  >
                    <For each={race().candidates}>
                      {(cand) => {
                        const st = () => statusBySession().get(cand.session_id)
                        const verify = () => verifications()[cand.session_id]
                        const isWinner = () => recommendedId() === cand.session_id
                        const cachePct = () => {
                          const ratio = st()?.cache_hit_ratio
                          return typeof ratio === "number" ? Math.round(ratio * 100) : undefined
                        }
                        return (
                          <div
                            class="flex flex-col gap-2.5 rounded-2xl border p-3.5"
                            classList={{
                              "miao-accent-border bg-v2-background-bg-deep/90 shadow-md": isWinner(),
                              "border-v2-border-border-muted bg-v2-background-bg-deep/55": !isWinner(),
                            }}
                          >
                            <div class="flex items-start justify-between gap-2">
                              <div class="min-w-0">
                                <div class="flex items-center gap-1.5">
                                  <span class="truncate text-[13px] font-semibold text-v2-text-text-base">
                                    {cand.label}
                                  </span>
                                  <Show when={isWinner()}>
                                    <span class="miao-accent-pill inline-flex shrink-0 items-center gap-0.5 rounded-full px-1.5 py-0.5 text-[9.5px] font-semibold">
                                      <SparklesIcon class="size-2.5" />
                                      <span>{desktop.t("race.recommended")}</span>
                                    </span>
                                  </Show>
                                </div>
                                <div class="mt-0.5 truncate font-mono text-[10px] text-v2-text-text-faint">
                                  {cand.branch}
                                  <Show when={cand.model}>{` · ${cand.model}`}</Show>
                                </div>
                              </div>
                              <span
                                class="shrink-0 rounded-full px-2 py-0.5 text-[10px] font-medium"
                                classList={{
                                  "miao-accent-pill": st()?.state === "running",
                                  "bg-emerald-500/15 text-emerald-600 dark:text-emerald-400": st()?.state === "idle",
                                  "miao-rust-pill": st()?.state === "needs_input",
                                  "bg-v2-background-bg-layer-02 text-v2-text-text-faint": !st(),
                                }}
                              >
                                {st()?.state === "running"
                                  ? desktop.t("race.stateRunning")
                                  : st()?.state === "needs_input"
                                    ? desktop.t("race.stateNeedsInput")
                                    : st()?.state === "idle"
                                      ? desktop.t("race.stateDone")
                                      : "…"}
                              </span>
                            </div>

                            {/* Metrics Strip */}
                            <div class="grid grid-cols-3 gap-1.5 rounded-xl bg-v2-background-bg-base/80 p-2 text-center text-[10.5px]">
                              <div>
                                <div class="text-[9.5px] text-v2-text-text-faint">KV Cache</div>
                                <div class="font-mono font-semibold text-v2-text-text-base">
                                  {cachePct() !== undefined ? `${cachePct()}%` : "—"}
                                </div>
                              </div>
                              <div>
                                <div class="text-[9.5px] text-v2-text-text-faint">Diff</div>
                                <div class="font-mono font-semibold text-v2-text-text-base">
                                  +{st()?.additions ?? 0}/-{st()?.deletions ?? 0}
                                </div>
                              </div>
                              <div>
                                <div class="text-[9.5px] text-v2-text-text-faint">{desktop.t("race.cost")}</div>
                                <div class="font-mono font-semibold text-v2-text-text-base">
                                  {formatRaceMoney(st()?.cost_amount ?? 0, st()?.currency ?? "USD")}
                                </div>
                              </div>
                            </div>

                            {/* Diff Stat Preview */}
                            <Show when={st()?.diff_preview}>
                              {(preview) => (
                                <pre class="max-h-24 overflow-auto rounded-xl border border-v2-border-border-muted/70 bg-v2-background-bg-base p-2 font-mono text-[10px] leading-relaxed text-v2-text-text-muted whitespace-pre-wrap break-words">
                                  {preview()}
                                </pre>
                              )}
                            </Show>

                            {/* Last Assistant Summary */}
                            <Show when={st()?.last_message}>
                              {(msg) => (
                                <p class="line-clamp-3 text-[11px] leading-relaxed text-v2-text-text-muted">{msg()}</p>
                              )}
                            </Show>

                            {/* Verification Result */}
                            <Show when={verify()}>
                              {(res) => (
                                <div class="flex flex-col gap-1">
                                  <button
                                    type="button"
                                    class="flex items-center justify-between rounded-lg border px-2 py-1 text-[10.5px] font-medium"
                                    classList={{
                                      "border-emerald-500/35 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300": res().ok,
                                      "miao-rust-surface": !res().ok,
                                    }}
                                    onClick={() =>
                                      setExpandedVerifyId((cur) => (cur === cand.session_id ? undefined : cand.session_id))
                                    }
                                  >
                                    <span>
                                      {res().ok
                                        ? desktop.t("race.verifyPass", { ms: res().duration_ms })
                                        : desktop.t("race.verifyFail", { code: res().exit_code })}
                                    </span>
                                    <span class="text-[10px] opacity-75">{desktop.t("race.toggleLog")}</span>
                                  </button>
                                  <Show when={expandedVerifyId() === cand.session_id && res().output}>
                                    <pre class="max-h-28 overflow-auto rounded-lg bg-v2-background-bg-base p-2 font-mono text-[10px] text-v2-text-text-muted whitespace-pre-wrap break-words">
                                      {res().output}
                                    </pre>
                                  </Show>
                                </div>
                              )}
                            </Show>

                            {/* Actions */}
                            <div class="mt-auto flex flex-wrap items-center justify-between gap-1.5 pt-1">
                              <div class="flex items-center gap-1">
                                <button
                                  type="button"
                                  class="miao-press rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-[10.5px] font-medium text-v2-text-text-muted hover:text-v2-text-text-base"
                                  onClick={() => {
                                    props.onOpenBranchSession(cand.session_id)
                                    props.onClose()
                                  }}
                                >
                                  {desktop.t("race.openSession")}
                                </button>
                                <Show when={verifyCmd().trim()}>
                                  <button
                                    type="button"
                                    disabled={Boolean(busyAction())}
                                    class="miao-press rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-[10.5px] font-medium text-v2-text-text-muted hover:text-v2-text-text-base disabled:opacity-40"
                                    onClick={() => void runVerifyOne(cand.session_id, cand.worktree_path)}
                                  >
                                    {busyAction() === `verify:${cand.session_id}`
                                      ? desktop.t("race.verifying")
                                      : desktop.t("race.verifyOne")}
                                  </button>
                                </Show>
                              </div>
                              <button
                                type="button"
                                disabled={Boolean(adoptingId()) || Boolean(busyAction()) || st()?.state === "running"}
                                class="miao-press inline-flex items-center gap-1 rounded-lg miao-accent-bg px-2.5 py-1 text-[11px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                                onClick={() => void handleAdopt(cand.session_id, cand.worktree_path)}
                              >
                                <CheckCircleIcon class="size-3" />
                                <span>
                                  {adoptingId() === cand.session_id
                                    ? desktop.t("race.adopting")
                                    : desktop.t("race.adoptWinner")}
                                </span>
                              </button>
                            </div>
                          </div>
                        )
                      }}
                    </For>
                  </div>
                </div>
              )}
            </Show>
          </div>
        </div>
      </div>
    </Show>
  )
}
