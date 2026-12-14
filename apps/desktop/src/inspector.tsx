import type { EngineSessionStateDocument, EngineTodoItem, EngineVcsDiff, EngineVcsStatus } from "@miao/app"
import { For, Show, createMemo, createSignal } from "solid-js"
import type { SessionArtifact } from "./events"
import { useDesktopText } from "./i18n"
import {
  AlertCircleIcon,
  CheckCircleIcon,
  ClockIcon,
  DiffIcon,
  ExternalLinkIcon,
  FileCodeIcon,
  GitBranchIcon,
  LayersIcon,
  RefreshIcon,
  TerminalIcon,
} from "./icons"

export type InspectorTab = "plan" | "changes" | "artifacts" | "activity"

export type ShellExecutionResult = {
  output: string
  exitCode?: number
  durationMs?: number
}

export type InspectorProps = {
  tab: InspectorTab
  onTabChange: (tab: InspectorTab) => void
  sessionState: EngineSessionStateDocument | undefined
  vcsStatus: EngineVcsStatus | undefined
  vcsLoading: boolean
  selectedDiffPath: string | undefined
  selectedDiff: EngineVcsDiff | undefined
  diffLoading: boolean
  onSelectDiffPath: (path: string) => void
  onRefreshVcs: () => void
  artifacts: SessionArtifact[]
  jobs: { jobs?: Array<Record<string, unknown>>; subagents?: Array<Record<string, unknown>> } | undefined
  usage: Record<string, unknown> | undefined
  onRunShell: (command: string) => Promise<ShellExecutionResult>
  onOpenPath: (path: string) => void
  workspace?: string
}

function statusBadge(file: { kind?: string; index?: string; worktree?: string }) {
  if (file.kind === "untracked") return { label: "U", tone: "text-v2-state-fg-success bg-v2-state-bg-success" }
  if (file.kind === "conflicted") return { label: "!", tone: "text-v2-state-fg-danger bg-v2-state-bg-danger" }
  const code = (file.worktree && file.worktree !== "." ? file.worktree : file.index) || "M"
  if (code === "A") return { label: "A", tone: "text-v2-state-fg-success bg-v2-state-bg-success" }
  if (code === "D") return { label: "D", tone: "text-v2-state-fg-danger bg-v2-state-bg-danger" }
  if (code === "R") return { label: "R", tone: "text-v2-state-fg-info bg-v2-state-bg-info" }
  return { label: "M", tone: "text-v2-state-fg-warning bg-v2-state-bg-warning" }
}

function todoIcon(status: EngineTodoItem["status"]) {
  if (status === "completed") return <CheckCircleIcon class="size-3.5 shrink-0 text-v2-state-fg-success" />
  if (status === "in_progress") return <span class="mt-1 block size-2.5 shrink-0 animate-pulse rounded-full bg-v2-background-bg-accent" />
  if (status === "blocked") return <AlertCircleIcon class="size-3.5 shrink-0 text-v2-state-fg-danger" />
  return <ClockIcon class="size-3.5 shrink-0 text-v2-text-text-faint" />
}

function resolveFilePath(workspace: string | undefined, relative: string): string {
  if (!workspace) return relative
  if (relative.startsWith("/") || /^[A-Za-z]:[\\/]/.test(relative)) return relative
  const sep = workspace.includes("\\") ? "\\" : "/"
  return `${workspace.replace(/[\\/]+$/, "")}${sep}${relative}`
}

function UnifiedDiffView(props: { diff: string }) {
  const lines = createMemo(() => props.diff.split("\n"))
  return (
    <pre class="overflow-x-auto rounded-lg border border-v2-border-border-muted bg-v2-background-bg-deep p-2.5 font-mono text-[11px] leading-[1.55]">
      <For each={lines()}>
        {(line) => {
          const added = line.startsWith("+") && !line.startsWith("+++")
          const removed = line.startsWith("-") && !line.startsWith("---")
          const hunk = line.startsWith("@@")
          const header = line.startsWith("diff ") || line.startsWith("index ") || line.startsWith("---") || line.startsWith("+++")
          return (
            <div
              class="whitespace-pre px-1.5"
              classList={{
                "bg-v2-state-bg-success text-v2-state-fg-success": added,
                "bg-v2-state-bg-danger text-v2-state-fg-danger": removed,
                "bg-v2-state-bg-info text-v2-state-fg-info font-medium my-0.5": hunk,
                "text-v2-text-text-faint": header,
                "text-v2-text-text-base": !added && !removed && !hunk && !header,
              }}
            >
              {line || " "}
            </div>
          )
        }}
      </For>
    </pre>
  )
}

export function InspectorPanel(props: InspectorProps) {
  const desktop = useDesktopText()
  const [shellInput, setShellInput] = createSignal("")
  const [shellRunning, setShellRunning] = createSignal(false)
  const [shellLog, setShellLog] = createSignal<Array<{ cmd: string; out: string; exitCode?: number; durationMs?: number }>>([])
  const [copiedDiff, setCopiedDiff] = createSignal(false)

  const todos = createMemo(() => props.sessionState?.todos?.value ?? [])
  const completedTodos = createMemo(() => todos().filter((item) => item.status === "completed").length)
  const files = createMemo(() => props.vcsStatus?.files ?? [])

  const usageRows = createMemo(() => {
    const raw = props.usage
    if (!raw || typeof raw !== "object") return []
    const out: Array<{ label: string; value: string }> = []
    const tokens = (raw.tokens ?? {}) as Record<string, unknown>
    const tools = (raw.tools ?? {}) as Record<string, unknown>
    const cost = (raw.cost ?? {}) as { byCurrency?: Array<{ currency?: string; amount?: number }> }

    if (typeof raw.turns === "number") out.push({ label: desktop.isZh() ? "轮次" : "Turns", value: raw.turns.toLocaleString() })
    if (typeof tools.calls === "number") {
      const failSuffix = typeof tools.failures === "number" && tools.failures > 0 ? ` (${tools.failures} err)` : ""
      out.push({ label: desktop.isZh() ? "工具调用" : "Tool Calls", value: `${tools.calls.toLocaleString()}${failSuffix}` })
    }
    if (typeof tokens.input === "number") out.push({ label: desktop.isZh() ? "输入 Tokens" : "Input Tokens", value: tokens.input.toLocaleString() })
    if (typeof tokens.output === "number") out.push({ label: desktop.isZh() ? "输出 Tokens" : "Output Tokens", value: tokens.output.toLocaleString() })
    if (typeof tokens.reasoning === "number" && tokens.reasoning > 0) {
      out.push({ label: desktop.isZh() ? "推理 Tokens" : "Reasoning", value: tokens.reasoning.toLocaleString() })
    }
    if (typeof tokens.cacheRead === "number" && tokens.cacheRead > 0) {
      out.push({ label: desktop.isZh() ? "缓存命中" : "Cache Read", value: tokens.cacheRead.toLocaleString() })
    }
    if (Array.isArray(cost.byCurrency)) {
      for (const entry of cost.byCurrency) {
        if (typeof entry?.amount === "number") {
          const cur = entry.currency ?? "USD"
          out.push({ label: `${desktop.isZh() ? "费用" : "Cost"} (${cur})`, value: `${cur === "USD" ? "$" : ""}${entry.amount.toFixed(4)}` })
        }
      }
    }
    return out
  })

  const runShellCommand = async () => {
    const cmd = shellInput().trim()
    if (!cmd || shellRunning()) return
    setShellRunning(true)
    try {
      const res = await props.onRunShell(cmd)
      setShellLog((prev) => [{ cmd, out: res.output, exitCode: res.exitCode, durationMs: res.durationMs }, ...prev].slice(0, 10))
      setShellInput("")
    } catch (cause) {
      const message = cause instanceof Error ? cause.message : String(cause)
      setShellLog((prev) => [{ cmd, out: `Error: ${message}`, exitCode: 1 }, ...prev].slice(0, 10))
    } finally {
      setShellRunning(false)
    }
  }

  const tabs: Array<{ id: InspectorTab; label: () => string; badge?: () => number }> = [
    { id: "plan", label: () => desktop.t("inspector.plan"), badge: () => todos().length },
    { id: "changes", label: () => desktop.t("inspector.changes"), badge: () => files().length },
    { id: "artifacts", label: () => desktop.t("inspector.artifacts"), badge: () => props.artifacts.length },
    { id: "activity", label: () => desktop.t("inspector.activity") },
  ]

  return (
    <aside class="flex w-[372px] shrink-0 flex-col border-l border-v2-border-border-muted bg-v2-background-bg-deep">
      <div class="flex h-11 shrink-0 items-center gap-1 border-b border-v2-border-border-muted px-2.5">
        <For each={tabs}>
          {(item) => {
            const active = () => props.tab === item.id
            const count = () => item.badge?.() ?? 0
            return (
              <button
                type="button"
                class="inline-flex h-7 flex-1 items-center justify-center gap-1.5 rounded-md px-2 text-11-medium transition-colors"
                classList={{
                  "bg-v2-background-bg-layer-02 text-v2-text-text-base": active(),
                  "text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base": !active(),
                }}
                onClick={() => props.onTabChange(item.id)}
              >
                <span>{item.label()}</span>
                <Show when={count() > 0}>
                  <span class="rounded-full bg-v2-background-bg-base px-1.5 py-0.2 text-[10px] text-v2-text-text-muted">
                    {count()}
                  </span>
                </Show>
              </button>
            )
          }}
        </For>
      </div>

      <div class="min-h-0 flex-1 overflow-y-auto p-3">
        <Show when={props.tab === "plan"}>
          <div class="flex flex-col gap-3">
            <Show when={props.sessionState?.goal?.value?.objective}>
              {(objective) => (
                <div class="rounded-xl border border-v2-border-border-muted bg-v2-background-bg-layer-01 p-3">
                  <div class="flex items-center justify-between gap-2 text-10-medium uppercase tracking-wide text-v2-text-text-faint">
                    <span>{desktop.t("inspector.goal")}</span>
                    <Show when={props.sessionState?.goal?.value?.status}>
                      <span class="rounded-full bg-v2-background-bg-layer-02 px-2 py-0.5 text-[10px] text-v2-text-text-muted">
                        {props.sessionState?.goal?.value?.status}
                      </span>
                    </Show>
                  </div>
                  <p class="mt-1.5 text-12-regular leading-relaxed text-v2-text-text-base">{objective()}</p>
                </div>
              )}
            </Show>

            <Show
              when={todos().length > 0}
              fallback={
                <div class="flex flex-col items-center justify-center rounded-xl border border-dashed border-v2-border-border-muted px-4 py-10 text-center">
                  <LayersIcon class="size-6 text-v2-text-text-faint" />
                  <p class="mt-2.5 text-12-medium text-v2-text-text-muted">{desktop.t("inspector.noSteps")}</p>
                  <p class="mt-1 text-11-regular leading-relaxed text-v2-text-text-faint">{desktop.t("inspector.noStepsHint")}</p>
                </div>
              }
            >
              <div class="flex flex-col gap-2">
                <div class="flex items-center justify-between text-11-medium text-v2-text-text-muted">
                  <span>{desktop.t("inspector.stepsProgress", { done: completedTodos(), total: todos().length })}</span>
                  <span>{Math.round((completedTodos() / Math.max(1, todos().length)) * 100)}%</span>
                </div>
                <div class="h-1.5 w-full overflow-hidden rounded-full bg-v2-background-bg-layer-02">
                  <div
                    class="h-full rounded-full bg-v2-background-bg-accent transition-all"
                    style={{ width: `${Math.round((completedTodos() / Math.max(1, todos().length)) * 100)}%` }}
                  />
                </div>
                <div class="mt-1 flex flex-col gap-1.5">
                  <For each={todos()}>
                    {(item) => (
                      <div class="flex items-start gap-2 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 px-2.5 py-2">
                        <span class="mt-0.5">{todoIcon(item.status)}</span>
                        <div class="min-w-0 flex-1">
                          <p
                            class="text-12-regular leading-snug"
                            classList={{
                              "line-through text-v2-text-text-faint": item.status === "completed" || item.status === "cancelled",
                              "text-v2-text-text-base font-medium": item.status === "in_progress",
                            }}
                          >
                            {item.content}
                          </p>
                        </div>
                      </div>
                    )}
                  </For>
                </div>
              </div>
            </Show>
          </div>
        </Show>

        <Show when={props.tab === "changes"}>
          <div class="flex flex-col gap-3">
            <div class="flex items-center justify-between gap-2 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 px-2.5 py-2">
              <div class="flex min-w-0 items-center gap-1.5 text-12-medium">
                <GitBranchIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
                <span class="truncate">
                  {props.vcsStatus?.repository
                    ? (props.vcsStatus.branch ?? (props.vcsStatus.detached ? "HEAD (detached)" : "git"))
                    : desktop.t("inspector.notGit")}
                </span>
                <Show when={props.vcsStatus?.ahead || props.vcsStatus?.behind}>
                  <span class="shrink-0 text-10-regular text-v2-text-text-faint">
                    +{props.vcsStatus?.ahead ?? 0} / -{props.vcsStatus?.behind ?? 0}
                  </span>
                </Show>
              </div>
              <button
                type="button"
                class="inline-flex size-6 items-center justify-center rounded-md text-v2-text-text-muted transition-colors hover:bg-v2-background-bg-layer-02 hover:text-v2-text-text-base"
                onClick={props.onRefreshVcs}
                aria-label="Refresh git status"
              >
                <RefreshIcon class={`size-3.5 ${props.vcsLoading ? "animate-spin" : ""}`} />
              </button>
            </div>

            <Show
              when={props.vcsStatus?.repository}
              fallback={
                <div class="flex flex-col items-center justify-center rounded-xl border border-dashed border-v2-border-border-muted px-4 py-10 text-center">
                  <DiffIcon class="size-6 text-v2-text-text-faint" />
                  <p class="mt-2.5 text-12-medium text-v2-text-text-muted">{desktop.t("inspector.notGit")}</p>
                  <p class="mt-1 text-11-regular leading-relaxed text-v2-text-text-faint">{desktop.t("inspector.notGitHint")}</p>
                </div>
              }
            >
              <Show
                when={files().length > 0}
                fallback={
                  <div class="rounded-xl border border-dashed border-v2-border-border-muted px-4 py-8 text-center text-12-regular text-v2-text-text-faint">
                    {desktop.t("inspector.cleanTree")}
                  </div>
                }
              >
                <div class="flex max-h-52 flex-col gap-1 overflow-y-auto rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 p-1.5">
                  <For each={files()}>
                    {(file) => {
                      const badge = statusBadge(file)
                      const selected = () => props.selectedDiffPath === file.path
                      return (
                        <button
                          type="button"
                          class="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-11-regular transition-colors hover:bg-v2-background-bg-layer-02"
                          classList={{ "bg-v2-background-bg-layer-02 font-medium": selected() }}
                          onClick={() => props.onSelectDiffPath(file.path)}
                        >
                          <span class={`inline-flex size-4 shrink-0 items-center justify-center rounded text-[10px] font-semibold ${badge.tone}`}>
                            {badge.label}
                          </span>
                          <span class="min-w-0 flex-1 truncate">{file.path}</span>
                        </button>
                      )
                    }}
                  </For>
                </div>

                <Show
                  when={props.selectedDiffPath}
                  fallback={<p class="text-center text-11-regular text-v2-text-text-faint">{desktop.t("inspector.selectFile")}</p>}
                >
                  {(path) => (
                    <div class="flex flex-col gap-2">
                      <div class="flex items-center justify-between gap-2">
                        <span class="min-w-0 truncate font-mono text-11-medium text-v2-text-text-base">{path()}</span>
                        <div class="flex shrink-0 items-center gap-1">
                          <Show when={props.selectedDiff?.diff}>
                            {(diffText) => (
                              <button
                                type="button"
                                class="rounded-md border border-v2-border-border-muted px-2 py-0.5 text-10-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01"
                                onClick={() => {
                                  void navigator.clipboard.writeText(diffText()).then(() => {
                                    setCopiedDiff(true)
                                    setTimeout(() => setCopiedDiff(false), 1500)
                                  })
                                }}
                              >
                                {copiedDiff() ? "OK" : desktop.t("inspector.copyDiff")}
                              </button>
                            )}
                          </Show>
                          <button
                            type="button"
                            class="inline-flex items-center gap-1 rounded-md border border-v2-border-border-muted px-2 py-0.5 text-10-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01"
                            onClick={() => props.onOpenPath(resolveFilePath(props.workspace, path()))}
                          >
                            <ExternalLinkIcon class="size-3" />
                            {desktop.t("inspector.openFile")}
                          </button>
                        </div>
                      </div>
                      <Show
                        when={!props.diffLoading}
                        fallback={<div class="py-6 text-center text-11-regular text-v2-text-text-faint">Loading diff…</div>}
                      >
                        <Show
                          when={props.selectedDiff?.diff}
                          fallback={
                            <div class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 p-3 text-11-regular text-v2-text-text-faint">
                              {props.selectedDiff?.truncated
                                ? desktop.t("inspector.truncated")
                                : desktop.t("inspector.untracked")}
                            </div>
                          }
                        >
                          {(diffText) => <UnifiedDiffView diff={diffText()} />}
                        </Show>
                      </Show>
                    </div>
                  )}
                </Show>
              </Show>
            </Show>
          </div>
        </Show>

        <Show when={props.tab === "artifacts"}>
          <Show
            when={props.artifacts.length > 0}
            fallback={
              <div class="flex flex-col items-center justify-center rounded-xl border border-dashed border-v2-border-border-muted px-4 py-10 text-center">
                <FileCodeIcon class="size-6 text-v2-text-text-faint" />
                <p class="mt-2.5 text-12-medium text-v2-text-text-muted">{desktop.t("inspector.noArtifacts")}</p>
                <p class="mt-1 text-11-regular leading-relaxed text-v2-text-text-faint">{desktop.t("inspector.noArtifactsHint")}</p>
              </div>
            }
          >
            <div class="flex flex-col gap-1.5">
              <For each={props.artifacts}>
                {(artifact) => (
                  <div class="flex items-center gap-2 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 px-2.5 py-2">
                    <FileCodeIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
                    <div class="min-w-0 flex-1">
                      <p class="truncate font-mono text-11-medium text-v2-text-text-base">{artifact.path}</p>
                      <span class="text-[10px] text-v2-text-text-faint">{artifact.action}</span>
                    </div>
                    <button
                      type="button"
                      class="inline-flex items-center gap-1 rounded-md border border-v2-border-border-muted px-2 py-0.5 text-10-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-02"
                      onClick={() => props.onOpenPath(resolveFilePath(props.workspace, artifact.path))}
                    >
                      <ExternalLinkIcon class="size-3" />
                      {desktop.t("inspector.openFile")}
                    </button>
                  </div>
                )}
              </For>
            </div>
          </Show>
        </Show>

        <Show when={props.tab === "activity"}>
          <div class="flex flex-col gap-4">
            <div class="flex flex-col gap-2">
              <div class="flex items-center gap-1.5 text-11-medium text-v2-text-text-muted">
                <TerminalIcon class="size-3.5" />
                <span>{desktop.t("inspector.shellTitle")}</span>
              </div>
              <form
                class="flex gap-1.5"
                onSubmit={(event) => {
                  event.preventDefault()
                  void runShellCommand()
                }}
              >
                <input
                  type="text"
                  class="min-w-0 flex-1 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 px-2.5 py-1.5 font-mono text-11-regular outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                  placeholder={desktop.t("inspector.shellPlaceholder")}
                  value={shellInput()}
                  onInput={(event) => setShellInput(event.currentTarget.value)}
                />
                <button
                  type="submit"
                  class="shrink-0 rounded-lg bg-v2-background-bg-accent px-3 py-1.5 text-11-medium text-v2-text-text-contrast disabled:opacity-40"
                  disabled={!shellInput().trim() || shellRunning()}
                >
                  {shellRunning() ? desktop.t("inspector.shellRunning") : desktop.t("inspector.shellRun")}
                </button>
              </form>
              <For each={shellLog()}>
                {(entry) => (
                  <div class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 p-2">
                    <div class="flex items-center justify-between gap-2 font-mono text-10-medium text-v2-text-text-muted">
                      <span class="min-w-0 truncate">$ {entry.cmd}</span>
                      <span class="flex shrink-0 items-center gap-1.5">
                        <Show when={entry.durationMs !== undefined}>
                          <span class="text-v2-text-text-faint">{entry.durationMs}ms</span>
                        </Show>
                        <Show when={entry.exitCode !== undefined}>
                          <span
                            class="rounded px-1 text-[10px]"
                            classList={{
                              "bg-v2-state-bg-success text-v2-state-fg-success": entry.exitCode === 0,
                              "bg-v2-state-bg-danger text-v2-state-fg-danger": entry.exitCode !== 0,
                            }}
                          >
                            exit {entry.exitCode}
                          </span>
                        </Show>
                      </span>
                    </div>
                    <pre class="mt-1 max-h-44 overflow-auto whitespace-pre-wrap break-words font-mono text-[11px] leading-relaxed text-v2-text-text-base">
                      {entry.out}
                    </pre>
                  </div>
                )}
              </For>
            </div>

            <div class="flex flex-col gap-2">
              <div class="text-11-medium text-v2-text-text-muted">{desktop.t("inspector.jobs")}</div>
              <Show
                when={(props.jobs?.jobs?.length ?? 0) + (props.jobs?.subagents?.length ?? 0) > 0}
                fallback={<p class="text-11-regular text-v2-text-text-faint">{desktop.t("inspector.noJobs")}</p>}
              >
                <div class="flex flex-col gap-1.5">
                  <For each={[...(props.jobs?.jobs ?? []), ...(props.jobs?.subagents ?? [])]}>
                    {(row) => (
                      <div class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 px-2.5 py-2 text-11-regular">
                        <div class="truncate font-medium">{String(row.title ?? row.command ?? row.job_id ?? row.session_id ?? "job")}</div>
                        <div class="mt-0.5 text-10-regular text-v2-text-text-faint">{String(row.status ?? row.state ?? "")}</div>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
            </div>

            <div class="flex flex-col gap-2">
              <div class="text-11-medium text-v2-text-text-muted">{desktop.t("inspector.usage")}</div>
              <Show
                when={usageRows().length > 0}
                fallback={<p class="text-11-regular text-v2-text-text-faint">{desktop.t("inspector.noUsage")}</p>}
              >
                <div class="grid grid-cols-2 gap-1.5">
                  <For each={usageRows()}>
                    {(item) => (
                      <div class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 px-2.5 py-2">
                        <div class="truncate text-[10px] capitalize text-v2-text-text-faint">{item.label}</div>
                        <div class="mt-0.5 font-mono text-12-medium text-v2-text-text-base">{item.value}</div>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
            </div>
          </div>
        </Show>
      </div>
    </aside>
  )
}
