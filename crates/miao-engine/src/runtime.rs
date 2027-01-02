#[cfg(test)]
mod cancel_authority_tests;
mod command;
#[cfg(test)]
mod lease_tests;
mod shell;
use crate::{
    approval::{now_ms, Approval, Response},
    context_trigger::{self, ContextLimits},
    model_routes::Limit,
    permission::{input_digest, Config, Decision, Mode, Policy},
    protocol::{
        Admission, Attachment, Delivery, Error, Input, ModelRequest, PeerReceipt, PeerWake,
    },
    provider::{Identity, Provider, ProviderError},
    store::{RuntimeLease, SessionLease, Store},
    tool_replay::ToolReplay,
    tools::{Prepared, ToolError, Tools},
};
use chrono::TimeZone;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, RwLock as StdRwLock,
    },
};
use tokio::io::AsyncBufReadExt;
use tokio::sync::{broadcast, mpsc, oneshot, Mutex, Notify, Semaphore};
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;

/// TS parity (`packages/engine-ts/core/src/session/runner/llm.ts`): how many times one
/// identical tool input may execute between promoted user inputs before
/// further identical calls are refused with a corrective error result.
const MAX_IDENTICAL_TOOL_CALLS: u32 = 5;

/// How many refused identical calls one run tolerates before it stops. The cap
/// above only settles a corrective error result, which assumes the model reads
/// it and changes approach; a degenerate model re-issues the same call instead
/// and would otherwise be re-asked forever (a Flash-tier model kept doing it
/// for three hours and 275 provider turns on a ~750K-token context).
const MAX_IDENTICAL_REFUSALS: u32 = 3;
/// Continuation turns that may leave the todo list's *meaning* untouched. A
/// turn that only rewrites a todo's words, re-sorts the list, or repeats tool
/// calls it already made is not progress, and treating it as progress is what
/// let an idle Session be re-prompted forever (the repeated fixed continuation
/// prompt). A turn that executed a call it had not made before did work even
/// when the checklist stayed put: one long implementation step, a verification
/// run, and a wait polled with a new command all leave the list alone, and
/// stopping them cost the operator a message to resume work that was never
/// adrift. The faster text-only stop stays at two turns; this one bounds the
/// shapes that stop cannot see.
const MAX_FLAT_CONTINUATIONS: usize = 24;

/// Corrections a drain spends on a fabricated exhausted-window claim before
/// the drain stops correcting and pauses naming the engine's own measurement.
const CONTEXT_CLAIM_CORRECTIONS: u32 = 2;

/// How often a dispatched-but-unsettled tool call re-announces itself on the
/// ephemeral progress channel. Long reads, language servers, MCP servers and
/// approval prompts can hold a turn for minutes without writing anything
/// durable, and a client cannot tell that from a dead engine.
const TOOL_WAIT_NOTICE: std::time::Duration = std::time::Duration::from_secs(5);

/// Fleet-wide bounds for the shared execution pools. This engine process hosts
/// every Session of a workspace, so these are cross-Session caps: drains cap
/// concurrent provider turns, jobs cap background tool processes, subagents
/// cap delegated child Sessions. Terminals and LSP servers carry registry
/// bounds of their own (`crate::terminal`, `crate::lsp`).
const DRAIN_SLOTS: usize = 8;
const JOB_SLOTS: usize = 4;
const JOBS_PER_SESSION: usize = 2;
/// How much of a running job's output stays in memory for the list answer; the
/// list itself shows a 200-character tail of it.
const LIVE_OUTPUT_CHARS: usize = 400;
/// The newest output of one running job, and when it arrived.
///
/// The time is what separates "quiet for a moment" from "silent for ten
/// minutes" for a reader who is waiting on the job and can see nothing else.
#[derive(Default)]
struct LiveOutput {
    text: String,
    at_ms: u64,
}
const SUBAGENT_SLOTS: usize = crate::subagent::CONCURRENCY_LIMIT;

/// Queue accounting for one pool: how many calls are waiting, how many were
/// admitted, and how long admission took. The observable half of the bounds —
/// a stress run reads it back through `resources` instead of instrumenting
/// the caller.
#[derive(Default)]
struct PoolStats {
    queued: AtomicU64,
    admitted: AtomicU64,
    queue_wait_total_ms: AtomicU64,
    queue_wait_max_ms: AtomicU64,
}

impl PoolStats {
    fn begin(&self) {
        self.queued.fetch_add(1, Ordering::Relaxed);
    }

    fn settle(&self, waited: std::time::Instant) {
        let ms = waited.elapsed().as_millis() as u64;
        self.queued.fetch_sub(1, Ordering::Relaxed);
        self.admitted.fetch_add(1, Ordering::Relaxed);
        self.queue_wait_total_ms.fetch_add(ms, Ordering::Relaxed);
        self.queue_wait_max_ms.fetch_max(ms, Ordering::Relaxed);
    }

    fn abandon(&self) {
        self.queued.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The per-owner half of a fair pool: who holds how many permits, and the
/// wakeup every share-gated waiter sleeps on.
struct PoolShared {
    per_owner: usize,
    held: std::sync::Mutex<HashMap<String, usize>>,
    released: Notify,
}

impl PoolShared {
    fn share_free(&self, owner: &str) -> bool {
        self.held.lock().unwrap().get(owner).copied().unwrap_or(0) < self.per_owner
    }

    fn claim(&self, owner: &str) {
        *self
            .held
            .lock()
            .unwrap()
            .entry(owner.to_owned())
            .or_insert(0) += 1;
    }

    fn release(&self, owner: &str) {
        {
            let mut held = self.held.lock().unwrap();
            if let Some(count) = held.get_mut(owner) {
                *count -= 1;
                if *count == 0 {
                    held.remove(owner);
                }
            }
        }
        self.released.notify_waiters();
    }
}

/// One shared permit pool with a per-owner fair share. The semaphore caps the
/// fleet; the share stops one Session from holding every permit while the
/// other Sessions of this process queue behind it. Queueing, not rejection:
/// the hard fleet limits (the jobs registry cap, the terminal registry)
/// reject, a fair share only delays.
struct FairPool {
    limit: usize,
    global: Arc<Semaphore>,
    shared: Arc<PoolShared>,
    stats: PoolStats,
}

impl FairPool {
    fn new(limit: usize, per_owner: usize) -> Self {
        Self {
            limit,
            global: Arc::new(Semaphore::new(limit)),
            shared: Arc::new(PoolShared {
                per_owner,
                held: std::sync::Mutex::new(HashMap::new()),
                released: Notify::new(),
            }),
            stats: PoolStats::default(),
        }
    }

    /// One permit, or cancellation. A call from a Session already at its
    /// share waits for one of that Session's own permits to come back;
    /// otherwise it queues on the fleet semaphore, whose waiters are served
    /// FIFO. Both waits observe `cancel`.
    async fn acquire(&self, owner: &str, cancel: &CancellationToken) -> Result<FairPermit, ()> {
        let waited = std::time::Instant::now();
        self.stats.begin();
        let permit = loop {
            if !self.shared.share_free(owner) {
                // Registering the wakeup before re-reading the share closes
                // the race with a concurrent release: the release flips the
                // share under the same lock it notifies after.
                let notified = self.shared.released.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if !self.shared.share_free(owner) {
                    tokio::select! {
                        _ = cancel.cancelled() => { self.stats.abandon(); return Err(()); }
                        _ = &mut notified => {}
                    }
                }
                continue;
            }
            let slot = match self.global.clone().try_acquire_owned() {
                Ok(slot) => slot,
                Err(_) => {
                    tokio::select! {
                        _ = cancel.cancelled() => { self.stats.abandon(); return Err(()); }
                        slot = self.global.clone().acquire_owned() => slot
                            .map_err(|_| self.stats.abandon())?,
                    }
                }
            };
            // The grant may race our own share filling up; a closed share
            // hands the slot back and falls through to the share wait.
            if self.shared.share_free(owner) {
                break slot;
            }
            drop(slot);
        };
        self.shared.claim(owner);
        self.stats.settle(waited);
        Ok(FairPermit {
            permit: Some(permit),
            shared: self.shared.clone(),
            owner: owner.to_owned(),
        })
    }

    fn snapshot(&self) -> Value {
        json!({
            "limit": self.limit,
            "per_session": self.shared.per_owner,
            "active": self.limit.saturating_sub(self.global.available_permits()),
            "queued": self.stats.queued.load(Ordering::Relaxed),
            "admitted": self.stats.admitted.load(Ordering::Relaxed),
            "queue_wait_total_ms": self.stats.queue_wait_total_ms.load(Ordering::Relaxed),
            "queue_wait_max_ms": self.stats.queue_wait_max_ms.load(Ordering::Relaxed),
        })
    }
}

/// A held permit plus its owner, so dropping it returns both the fleet slot
/// and the owner's share.
struct FairPermit {
    permit: Option<tokio::sync::OwnedSemaphorePermit>,
    shared: Arc<PoolShared>,
    owner: String,
}

impl Drop for FairPermit {
    fn drop(&mut self) {
        self.shared.release(&self.owner);
        // The share comes back before the fleet slot: a woken waiter that
        // loses the fast path re-queues and takes the slot when this
        // explicitly taken permit drops.
        drop(self.permit.take());
    }
}

#[derive(Clone)]
pub struct Runtime {
    inner: Arc<Inner>,
}

/// How long a plan-meter answer stays fresh before a poll refreshes it.
const QUOTA_REFRESH: std::time::Duration = std::time::Duration::from_secs(30);

/// An in-process adapter capability, never accepted as a client-supplied role.
#[derive(Clone)]
pub struct Controller {
    runtime_id: String,
}

/// How long a Session's previous turn keeps this process calling the next one
/// warm. The provider may still have evicted the prefix; the report says
/// "warm" (local), never "hit".
const CACHE_WARM_WINDOW_MS: u64 = 5 * 60_000;

/// What the last settled provider turn left behind, per Session: when it
/// settled, which model served it, and whether a compaction has rewritten the
/// prefix since. `/usage` classifies the next miss against this.
#[derive(Clone, Debug, Default)]
struct CacheTurn {
    at_ms: u64,
    model: Option<String>,
    after_compaction: bool,
}

struct Inner {
    id: String,
    _lease: RuntimeLease,
    /// The base policy every turn derives from. A reload swaps the whole
    /// `Arc`, so a turn that already took its snapshot keeps running under the
    /// rules it started with.
    policy: StdRwLock<Arc<Policy>>,
    default_agent: Option<crate::session_agent::AgentManifest>,
    store: Store,
    shared_permissions: Option<crate::permission_context::HandoffBinding>,
    permission_sources: std::sync::Mutex<Vec<crate::permission_source_transaction::Source>>,
    /// The provider every turn resolves its binding against. A reload swaps
    /// the whole `Arc`, so a drain that already resolved a route keeps it and
    /// the next turn sees the new catalog.
    provider: StdRwLock<Arc<dyn Provider>>,
    tools: Tools,
    tool_replay: Option<ToolReplay>,
    actors: Mutex<HashMap<String, Actor>>,
    jobs: Mutex<HashMap<String, Background>>,
    /// The newest output of each running job. `Store::jobs` reads a tail from
    /// the finished job's result, which does not exist while the command runs,
    /// so the process keeps it in memory until the result lands (#1962).
    job_output: Mutex<HashMap<String, LiveOutput>>,
    terminals: crate::terminal::Registry,
    /// The credential store this start reads, when a host told us. The picker
    /// needs it to tell "this provider has an account but no route" from "this
    /// provider has no account at all", which are different next steps.
    credential_db: std::sync::OnceLock<Option<std::path::PathBuf>>,
    /// The last plan-quota answer and when it was fetched. The sidebar polls
    /// this on its own cadence; a provider's meter does not move between two
    /// frames, so a minute of reuse keeps the network off the frame path.
    quota: Mutex<Option<(std::time::Instant, Value)>>,
    /// Set while a background task owns the meter, so overlapping polls do not
    /// start a second round trip.
    quota_refreshing: std::sync::atomic::AtomicBool,
    timers: Mutex<HashMap<String, Background>>,
    crons: Mutex<HashMap<String, Background>>,
    job_pool: FairPool,
    slots: Arc<Semaphore>,
    drain_stats: PoolStats,
    subagent_pool: FairPool,
    started: Mutex<std::collections::HashSet<String>>,
    /// Sessions with a drain in this process. The timer heartbeat must not claim
    /// one: claiming advances the epoch and would fence the active drain.
    draining: std::sync::Mutex<std::collections::HashSet<String>>,
    /// Session placement reads the checkout lease and may create a worktree, so
    /// two New Session requests in one engine must not interleave between the
    /// read and the insert.
    placement: Mutex<()>,
    /// Why the newest local stop was asked for, per Session. It rides memory
    /// from the actor that cancels a token to the drain that writes its own
    /// terminal event, so no store write sits on the interrupt path and the
    /// origin still lands in the journal before `run.finished`.
    stop_origins: Mutex<HashMap<String, String>>,
    stop: CancellationToken,
    heartbeat: Mutex<Option<JoinHandle<()>>>,
    permission_refresh: Mutex<Option<JoinHandle<()>>>,
    /// Ephemeral progress. Lossless per subscriber: a dropped delta cannot be
    /// reconstructed from the committed journal, so this fan-out never drops
    /// one (see `crate::progress`).
    progress: crate::progress::Fanout,
    /// Reports of reloads that actually changed something, so a host can show
    /// them without having issued the reload itself.
    config_changes: broadcast::Sender<Value>,
    product: Arc<std::sync::RwLock<crate::product::State>>,
    context: Mutex<Option<ContextLimits>>,
    speculative_compaction: crate::speculative_compaction::SpeculativeCompaction,
    /// Which optimization mechanisms this run keeps (VAL-04). Copy and read
    /// once per gate, so an ablation arm removes exactly one mechanism.
    optimization: StdRwLock<crate::optimization::Optimizations>,
    /// Turn-boundary memory auto-extraction. Off by default and set once at
    /// startup, like the optimization arms; the lock mirrors them so a future
    /// reload can swap it without touching the drains in flight.
    memory_auto_extract: StdRwLock<crate::memory::AutoExtract>,
    roles: Mutex<crate::roles::Bindings>,
    route_limits: Mutex<crate::model_routes::RouteLimits>,
    /// What the configuration charges per million tokens, keyed by the logical
    /// `provider/model` family a turn was served from.
    prices: Mutex<crate::pricing::Table>,
    /// Where LSP servers were derived from at startup, so a reload re-reads the
    /// same sources instead of guessing at them.
    lsp_origin: Mutex<Option<crate::config_derive::LspOrigin>>,
    /// Where the MCP server list was derived from at startup.
    mcp_origin: Mutex<Option<crate::config_derive::McpOrigin>>,
    /// Where the context-carrying host files were read from at startup.
    context_origin: Mutex<Option<crate::config_derive::ContextOrigin>>,
    /// Where the model route manifest lives and the base provider it layers
    /// over, so a reload rebuilds the same catalog from the same sources.
    model_origin: Mutex<Option<crate::model_routes::Origin>>,
    /// Fingerprint of the manifest the running catalog was derived from, so
    /// an edit that changes credentials but not the visible catalog still
    /// counts as a change.
    model_digest: Mutex<Option<String>>,
    /// Where the base policy was derived from at startup, so a reload derives
    /// it the same way, including the operator's `--mode` and `--auto-approve`
    /// overrides.
    policy_origin: Mutex<Option<(crate::config_derive::PolicyOrigin, Option<Mode>, bool)>>,
    sandbox_override: Mutex<Option<bool>>,
    /// Number of reloads that changed at least one section. Replaying the same
    /// configuration does not advance it.
    config_generation: Mutex<u64>,
    /// Task-specific verification command run before a run may finish.
    verification: Mutex<Option<String>>,
    /// Gate ⑤'s failure streak, per Session. One Session whose summarizer a
    /// provider keeps refusing must not disable automatic compaction for every
    /// other Session in the same Location, and the size a half-open attempt
    /// compares against has to be the size that Session failed at.
    breakers: Mutex<std::collections::HashMap<String, context_trigger::Breaker>>,
    /// Windows the endpoint itself stated when it refused a request. A Session
    /// whose model is not the engine's default has no configured window, so the
    /// first refusal is the only place its real ceiling appears; learning it
    /// here is what lets the next request be planned instead of refused.
    learned_window: Mutex<std::collections::BTreeMap<String, u64>>,
    /// Sessions whose next provider request carries the post-compaction
    /// restore budget note. Process-local and request-scoped, like the host
    /// runner's `turns` map.
    restore_pending: Mutex<std::collections::HashSet<String>>,
    /// Per-Session heat and rebuild state for the cache outcome written beside
    /// each settled turn's billed axes.
    cache_turns: Mutex<std::collections::HashMap<String, CacheTurn>>,
}

struct Actor {
    commands: mpsc::Sender<Command>,
    join: JoinHandle<()>,
}

struct Background {
    session: String,
    cancel: CancellationToken,
    /// Exits the loop without resolving: an edit swaps the armed task through
    /// this token so the schedule's definition changes, not its existence.
    rearm: CancellationToken,
    join: JoinHandle<()>,
}

enum Command {
    Shell(crate::session_shell::Invocation),
    Wake(bool),
    /// Interrupt the active run; the string is the origin the journal records
    /// so a stopped turn can be explained later.
    Cancel(String, oneshot::Sender<Result<bool, Error>>),
    CancelIf(String, String, oneshot::Sender<Result<bool, Error>>),
    Approve(Response, bool, oneshot::Sender<Result<(), Error>>),
}

/// The automatic-compaction budget for one window: the same shape the product
/// derives for its default model, so a Session whose window came from its own
/// route, or from an endpoint that stated it, plans the way the product would.
/// Output capacity assumed when a route declares none: a quarter of the window.
/// The old zero meant "no reserve", which armed compaction too late to matter.
const DEFAULT_OUTPUT_RESERVE_RATIO: f64 = 0.25;

/// Output reserve for a route that declares a capacity its provider never
/// receives. The declaration is then the model's maximum, not what a turn asks
/// for: OpenAIChat sends no `max_tokens` at all, so subtracting a 393K
/// declaration armed compaction at 59% of a 1M window while the endpoint kept
/// accepting 941K-token requests. A sixteenth leaves the server's own completion
/// default room without pretending the whole declaration is spent every turn.
const UNFORWARDED_OUTPUT_RESERVE_RATIO: f64 = 1.0 / 16.0;

/// The input a turn may actually send: the window minus the output it must
/// keep free. A route that declares no capacity is not unlimited — it is
/// unknown, and unknown gets a conservative quarter — and no declaration may
/// reserve more than half the window. `forwarded` says whether the provider
/// actually receives the declared cap; a declaration it never receives cannot
/// reserve itself whole.
fn input_ceiling(window: u64, declared: Option<u64>, forwarded: bool) -> u64 {
    let reserve = match declared.filter(|at| *at > 0) {
        Some(declared) if forwarded => declared,
        Some(declared) => declared.min((window as f64 * UNFORWARDED_OUTPUT_RESERVE_RATIO) as u64),
        None => (window as f64 * DEFAULT_OUTPUT_RESERVE_RATIO) as u64,
    }
    .min(window / 2);
    window.saturating_sub(reserve)
}

/// The same limits the request bound uses, re-keyed to the input a turn can
/// actually send. Every consumer — the request bound, the painted percentage
/// and the compaction trigger — has to plan against this window, or a Session
/// sits above what the endpoint will accept while the trigger still says
/// `under_threshold`.
fn ceiling_limits(
    limits: ContextLimits,
    declared_output: Option<u64>,
    forwarded: bool,
) -> ContextLimits {
    let mut limits = limits;
    limits.window = input_ceiling(limits.window, declared_output, forwarded);
    limits
}

/// The input ceiling a route declares for one model, or `None` when the route
/// states no usable window. Zero means "not stated", never a window: a zero
/// threshold makes every settled turn look like it crossed the line.
fn declared_ceiling(limit: Option<Limit>, forwarded: bool) -> Option<u64> {
    let limit = limit?;
    let window = limit.context.filter(|window| *window > 0)?;
    Some(input_ceiling(window, limit.output, forwarded))
}

/// The one place a Session's effective window is decided.
///
/// The request bound, the compaction trigger, the painted percentage and the
/// summarizer's own budget all call this, so they cannot disagree about what
/// fits. `configured` is the operator's override, `declared` is the route for
/// the model that will answer, and `learned` is a window an endpoint stated
/// when it refused a request. The result is always the input a turn can send,
/// never the model's full window: a trigger armed above the request ceiling
/// stays idle until the endpoint refuses the history.
fn effective_limits(
    configured: Option<ContextLimits>,
    declared: Option<Limit>,
    learned: Option<ContextLimits>,
    forwarded: bool,
) -> Option<ContextLimits> {
    resolve_limits(
        configured,
        declared.and_then(|limit| limit.context),
        learned,
    )
    .map(|limits| ceiling_limits(limits, declared.and_then(|limit| limit.output), forwarded))
}

#[cfg(test)]
mod ceiling_tests {
    use super::{declared_ceiling, effective_limits, input_ceiling, window_limits};
    use crate::model_routes::Limit;

    fn route(context: Option<u64>, output: Option<u64>) -> Option<Limit> {
        Some(Limit { context, output })
    }

    /// The trigger, the request bound and the painted percentage plan against
    /// one number: the input a turn can actually send. This path used to keep
    /// the raw window, so a 1M route whose requests could only carry 655,360
    /// tokens armed compaction at 922,746 — above the wall — and a Session sat
    /// at `under_threshold` until the endpoint refused it.
    #[test]
    fn the_trigger_plans_against_the_input_ceiling() {
        let limits =
            effective_limits(None, route(Some(1_048_576), Some(393_216)), None, true).unwrap();
        assert_eq!(limits.window, 655_360);
        assert_eq!(limits.budget().threshold(), 622_592);
    }

    /// A route that declares no output capacity is not unlimited: the quarter
    /// reserve still applies, so the trigger cannot arm past the ceiling.
    #[test]
    fn an_undeclared_capacity_still_leaves_the_trigger_below_the_window() {
        let limits = effective_limits(None, route(Some(1_000_000), None), None, true).unwrap();
        assert_eq!(limits.window, 750_000);
        assert_eq!(limits.budget().threshold(), 712_500);
    }

    /// The trigger must stay below the request ceiling on every real shape,
    /// including the one where output is a large fraction of the window.
    #[test]
    fn a_large_output_reserve_keeps_the_trigger_reachable() {
        let limits =
            effective_limits(None, route(Some(200_000), Some(64_000)), None, true).unwrap();
        assert_eq!(limits.window, 136_000);
        assert_eq!(limits.budget().threshold(), 129_200);
        assert!(limits.budget().threshold() < limits.window);
    }

    /// A declared zero states nothing. Reading it as a window armed a zero
    /// threshold, which compacted on every settled turn; the learned or catalog
    /// window has to win instead.
    #[test]
    fn a_declared_zero_window_is_not_a_window() {
        assert_eq!(declared_ceiling(route(Some(0), None), true), None);
        let limits = effective_limits(
            None,
            route(Some(0), Some(8_192)),
            Some(window_limits(90_000)),
            true,
        )
        .unwrap();
        // The zero context states no window, but the route's output capacity
        // is still real for this model, so the learned window keeps that
        // reserve.
        assert_eq!(limits.window, input_ceiling(90_000, Some(8_192), true));
        assert!(limits.budget().threshold() > 0);
    }

    /// The operator's override still leads, but it is reduced to the input
    /// ceiling too: its `window` is the model's window, not a raw send budget.
    #[test]
    fn an_operator_window_is_reduced_to_the_input_ceiling() {
        let limits = effective_limits(
            Some(window_limits(200_000)),
            route(Some(1_048_576), Some(393_216)),
            None,
            true,
        )
        .unwrap();
        assert_eq!(limits.window, 100_000);
    }

    /// Folding runs on the same window as the threshold: a watermark beyond the
    /// window would never be reached, so an operator ratio is clamped here too.
    #[test]
    fn a_fold_watermark_is_clamped_to_the_window() {
        let mut limits = window_limits(100_000);
        limits.fold_ratio = 2.0;
        assert_eq!(limits.fold_threshold(), Some(100_000));
        limits.fold_ratio = 0.5;
        assert_eq!(limits.fold_threshold(), Some(50_000));
        limits.fold_ratio = 0.0;
        assert_eq!(limits.fold_threshold(), None);
    }
}

fn window_limits(window: u64) -> ContextLimits {
    ContextLimits {
        window,
        // 0.95 lines up with Codex's effective ceiling (window × 95%) and sits
        // just under Claude Code's ~96.7% on 1M windows: the pass still has
        // room for the summary it writes, but a heavy day no longer stops at
        // 88% of the window with a third of it unread.
        ratio: 0.95,
        // Mirrors the product's headroom: pruning protection, the summary
        // reserve, and the default slack.
        headroom: 40_000 + 2_048 + 20_000,
        // Off by default: compacting early costs summary quality, so the
        // watermark is the operator's choice and the threshold remains the rule.
        fold_ratio: 0.0,
        // The size budget below decides; a message cap of 8 turned a
        // million-token history into three hundred summarizer calls.
        per_pass: 0,
        prune_chars: None,
        prune_total_chars: None,
        protect_turns: 2,
        // Counting the carried summary again would charge a pass for the last
        // one's output, so the default keeps the request whole and the scoped
        // measurement stays the operator's choice.
        prefix_scope: crate::context_trigger::PrefixScope::Total,
        retention: None,
    }
}

/// Which window a Session plans against, most specific first: an operator's
/// explicit override, the product's declaration for the Session's own model,
/// then a window an endpoint stated when it refused the history. The
/// process-wide value leads because only an operator sets it; a declaration for
/// one model must never be promoted into the process-wide one.
///
/// A zero declaration states nothing and falls through: treating it as a window
/// armed a zero threshold, which compacted on every settled turn.
fn resolve_limits(
    configured: Option<ContextLimits>,
    declared: Option<u64>,
    learned: Option<ContextLimits>,
) -> Option<ContextLimits> {
    configured
        .filter(|limits| limits.window > 0)
        .or_else(|| declared.filter(|window| *window > 0).map(window_limits))
        .or_else(|| learned.filter(|limits| limits.window > 0))
}

/// The model a turn is served by, for every decision keyed by model id: the
/// Session's own binding when it stated one, otherwise the identity the provider
/// reports. A Session on the engine's default model states no binding at all,
/// which is the ordinary case, and window resolution is keyed by model id — so
/// leaving it unnamed skipped both the declared and the catalog window and left
/// automatic compaction off for exactly those Sessions.
fn served_model(
    binding: Option<&crate::session_model::Binding>,
    served: Option<Identity>,
) -> Option<String> {
    binding
        .map(|binding| binding.model.clone())
        .or_else(|| served.map(|identity| identity.model))
}

/// The request budget a known window leaves: the window minus the room this step
/// needs for its own content, the pruning protection, and the summary reserve.
/// Trimming to the raw window leaves the shortened request at exactly the
/// ceiling the endpoint already refused.
fn request_budget(window: u64, headroom: u64) -> u64 {
    window.saturating_sub(headroom).max(1)
}

/// Whether the assembled request has to be bounded, and to what budget.
///
/// A refusal of this exact history is evidence in itself: the endpoint has said
/// the request does not fit, so the absence of a provider count for a previous
/// request must not leave it unbounded. That absence is the normal case for a
/// Session whose recent requests were all refused, which is how one grows to the
/// hard ceiling and can never shed size again. A provider count that still reads
/// under the window is not proof it fits either: the count is the provider's, but
/// what is added to it is a local estimate over the turns appended since.
///
/// `summarizer_unavailable` adds the one case a refusal is too late to answer:
/// the Session's own summarizer has already been refused `threshold` times, so
/// the planned shrink cannot run, and once the trigger's threshold is crossed the
/// history is past the point where compaction was supposed to act. Waiting for
/// the endpoint to refuse a request that no longer fits costs the turn, so the
/// deterministic shrink — the newest work plus the operator's prompt — is the
/// only protection left. Below the threshold nothing is claimed: a Session that
/// merely has a broken summarizer keeps its history whole.
/// Whether a request may be bounded before an endpoint refuses it, because this
/// process already knows the history does not fit.
///
/// Only a window an endpoint itself stated when it refused is that evidence. A
/// window the shipped catalog declares is a budget to plan against, so treating
/// it as a refusal capped every request of such a Session at `window - headroom`
/// — below the compaction trigger's own threshold — and automatic compaction
/// could never fire for it: the history was silently trimmed instead.
fn refusal_evidence(operator_window: bool, declared: Option<u64>, refused: Option<u64>) -> bool {
    !operator_window && declared.is_none() && refused.is_some()
}

fn bound_budget(
    window: u64,
    headroom: u64,
    refused_before: bool,
    counted: Option<u64>,
    summarizer_unavailable: bool,
    threshold: u64,
) -> Option<u64> {
    let over = refused_before
        || counted.is_some_and(|counted| counted > window)
        || (summarizer_unavailable && counted.is_some_and(|counted| counted >= threshold));
    over.then(|| request_budget(window, headroom))
}

/// The request bound for one step of a drain.
///
/// `cap` is the bound this drain already imposed, as `(window, tokens)`. It is
/// reused while the window is unchanged: a provider's count is of the request it
/// answered — the trimmed one — so after a trim that count no longer proves the
/// next assembly fits, while the durable history it was hiding is still there.
/// `fresh` is the evidence a step without a bound may use.
fn step_bound(cap: Option<(u64, u64)>, window: u64, fresh: Option<u64>) -> Option<(u64, u64)> {
    cap.filter(|(at, _)| *at == window)
        .or_else(|| fresh.map(|budget| (window, budget)))
}

#[cfg(test)]
mod request_bound_tests {
    use super::step_bound;

    #[test]
    fn a_trimmed_drain_keeps_its_bound_without_a_fresh_count() {
        assert_eq!(
            step_bound(Some((95_232, 33_184)), 95_232, None),
            Some((95_232, 33_184)),
            "the count is of the trimmed request; the durable history is unchanged"
        );
    }

    #[test]
    fn a_bound_for_another_window_is_not_reused() {
        assert_eq!(step_bound(Some((95_232, 33_184)), 1_000_000, None), None);
        assert_eq!(
            step_bound(Some((95_232, 33_184)), 1_000_000, Some(600_000)),
            Some((1_000_000, 600_000)),
            "a wider model is planned against its own window"
        );
    }

    #[test]
    fn a_drain_without_a_bound_still_needs_fresh_evidence() {
        assert_eq!(step_bound(None, 95_232, None), None);
        assert_eq!(
            step_bound(None, 95_232, Some(33_184)),
            Some((95_232, 33_184))
        );
    }
}

impl Inner {
    /// Remember the window the endpoint itself stated when it refused a request.
    /// Keyed by the serving model, because one engine serves every Session in a
    /// Location and they do not all use the engine's default model.
    async fn learn_window(&self, model: Option<&str>, window: u64) {
        if window == 0 {
            return;
        }
        let mut learned = self.learned_window.lock().await;
        let key = model.unwrap_or("*").to_owned();
        let entry = learned.entry(key).or_insert(window);
        // A later refusal naming a smaller window is the one that matters: the
        // endpoint has told us this history does not fit.
        *entry = (*entry).min(window);
    }

    /// The window an endpoint itself stated when it refused a request, falling
    /// back to the model-agnostic entry. Only this is evidence that a history
    /// does not fit; the shipped catalog's declaration is a budget to plan
    /// against, and the two must stay distinguishable.
    async fn refused_window_for(&self, model: Option<&str>) -> Option<u64> {
        let learned = self.learned_window.lock().await;
        model
            .and_then(|name| learned.get(name).copied())
            .or_else(|| learned.get("*").copied())
    }

    /// The learned window for a model, falling back to the model-agnostic entry.
    async fn learned_window_for(&self, model: Option<&str>) -> Option<u64> {
        self.refused_window_for(model)
            .await
            // No refusal has named a window yet: the shipped catalog declares
            // one for known models, which arms the compaction trigger on
            // first use instead of never.
            .or_else(|| model.and_then(crate::model_catalog::context_window_for))
    }

    /// Automatic-compaction limits for a Session the product never described.
    /// The engine is one process per Location, so `--context-limits` carries the
    /// default model's window; a Session on any other model used to run with no
    /// trigger at all until the endpoint refused it. Once the endpoint states its
    /// window, that window is a usable budget with the same formula the product
    /// uses for the default model. Every lookup is keyed by the model id, so a
    /// Session that stated no binding of its own must still name the model it is
    /// served by; otherwise none of the three sources resolves.
    async fn learned_limits(&self, model: Option<&str>) -> Option<ContextLimits> {
        Some(window_limits(self.learned_window_for(model).await?))
    }

    /// Gate ⑤'s breaker for one Session, taken out of the map for the duration
    /// of an attempt so no lock is held across the summarizer. An engine serves
    /// every Session in a Location, so the streak a failing summarizer builds
    /// belongs to the Session it failed for.
    async fn take_breaker(&self, session: &str) -> context_trigger::Breaker {
        self.breakers
            .lock()
            .await
            .remove(session)
            .unwrap_or_else(|| context_trigger::Breaker::new(3))
    }

    /// Put a breaker back after the attempt. A clean one is dropped instead of
    /// kept, so the map never accumulates an entry per Session the engine has
    /// compacted at some point.
    async fn keep_breaker(&self, session: &str, breaker: context_trigger::Breaker) {
        let mut breakers = self.breakers.lock().await;
        if breaker.idle() {
            breakers.remove(session);
            return;
        }
        breakers.insert(session.to_owned(), breaker);
    }

    /// Whether this Session's summarizer is currently known to be failing, which
    /// is what makes the deterministic shrink the only shrink left.
    async fn summarizer_unavailable(&self, session: &str) -> bool {
        self.breakers
            .lock()
            .await
            .get(session)
            .is_some_and(|breaker| !breaker.allows())
    }

    /// The base policy a turn starts from. Callers hold the returned `Arc` for
    /// the whole turn; a reload replaces the cell, never the policy in place.
    fn policy(&self) -> Arc<Policy> {
        self.policy
            .read()
            .unwrap_or_else(|held| held.into_inner())
            .clone()
    }
    /// Whether one optimization mechanism is enabled for this run. An ablation
    /// arm removes exactly one; the defaults keep every one.
    fn optimization(&self, mechanism: crate::optimization::Mechanism) -> bool {
        self.optimization
            .read()
            .unwrap_or_else(|held| held.into_inner())
            .enabled(mechanism)
    }
    fn set_optimizations(&self, optimizations: crate::optimization::Optimizations) {
        *self
            .optimization
            .write()
            .unwrap_or_else(|held| held.into_inner()) = optimizations;
    }
    fn set_policy(&self, policy: Policy) {
        *self.policy.write().unwrap_or_else(|held| held.into_inner()) = Arc::new(policy);
    }
    /// The provider a turn resolves its binding against. Callers hold the
    /// returned `Arc` for the turn; a reload replaces the cell.
    fn provider(&self) -> Arc<dyn Provider> {
        self.provider
            .read()
            .unwrap_or_else(|held| held.into_inner())
            .clone()
    }
    fn set_provider(&self, provider: Arc<dyn Provider>) {
        *self
            .provider
            .write()
            .unwrap_or_else(|held| held.into_inner()) = provider;
    }
}

/// The invariants that keep a policy honest about what the process can do.
/// Startup and every reload run the same checks, so a reload that would enable
/// process authority inside the workspace or MCP without external authority is
/// refused and the running configuration stays in place.
async fn validate_policy_boundary(
    policy: &Policy,
    store: &Store,
    tools: &Tools,
    provider: &dyn Provider,
) -> Result<(), Error> {
    if policy.process_enabled() && within_workspace(store.path(), tools.location()) {
        return Err(Error::Invalid(
            "process-enabled runtime requires its database outside the workspace".into(),
        ));
    }
    if tools.has_mcp() && !policy.mcp_enabled() {
        return Err(Error::Invalid(
            "MCP services require explicit workspace external authority".into(),
        ));
    }
    for path in provider.protected_resources() {
        let path = tokio::fs::canonicalize(path).await?;
        if policy.process_enabled() && within_workspace(&path, tools.location()) {
            return Err(Error::Invalid(
                "process credential resources must be outside workspace".into(),
            ));
        }
    }
    Ok(())
}

/// Whether two spellings name the same directory.
///
/// Canonicalization answers with the Windows verbatim prefix while a workspace
/// recorded from configuration keeps the plain form, and Windows paths are
/// case-insensitive. Comparing the raw strings made the engine see two
/// directories where there is one: `resume` answered `Conflict`, a saved-rule
/// reload was refused, and a product host directory was rejected.
pub(crate) fn same_directory(left: &std::path::Path, right: &std::path::Path) -> bool {
    fn plain(path: &std::path::Path) -> std::borrow::Cow<'_, str> {
        let text = path.to_string_lossy();
        let text = text.strip_prefix(VERBATIM).unwrap_or(&text);
        if cfg!(windows) {
            return std::borrow::Cow::Owned(text.to_lowercase());
        }
        std::borrow::Cow::Owned(text.to_string())
    }
    plain(left) == plain(right)
}

/// Does a recorded Location name the workspace the runtime runs in?
pub(crate) fn same_location(recorded: Option<&str>, current: &str) -> bool {
    recorded.is_some_and(|recorded| {
        same_directory(
            std::path::Path::new(recorded),
            std::path::Path::new(current),
        )
    })
}

/// The Windows verbatim path prefix. Written as escapes so the value is the two
/// backslashes, the question mark and the separator that `canonicalize` emits.
pub(crate) const VERBATIM: &str = "\\\\?\\";

/// Whether `path` sits inside the workspace root.
///
/// `Path::starts_with` compares components, and on Windows the two sides are
/// routinely spelled differently: canonicalization answers with the verbatim
/// prefix while the workspace was recorded without it, so a direct comparison
/// says "outside" for a database that is plainly inside the workspace. That let
/// a reload enable process authority inside the workspace on Windows (it is
/// refused on Unix). Comparing the de-prefixed paths restores one answer on both
/// platforms.
fn within_workspace(path: &std::path::Path, root: &str) -> bool {
    fn plain(path: &std::path::Path) -> std::borrow::Cow<'_, std::path::Path> {
        match path.to_string_lossy().strip_prefix(VERBATIM) {
            Some(rest) => std::borrow::Cow::Owned(std::path::Path::new(rest).to_path_buf()),
            None => std::borrow::Cow::Borrowed(path),
        }
    }
    plain(path).starts_with(plain(std::path::Path::new(root)))
}

impl Runtime {
    /// Tell the runtime which credential store this start reads. Set once, at
    /// startup, by whichever layer resolved it.
    pub fn set_credential_db(&self, path: Option<std::path::PathBuf>) {
        let _ = self.inner.credential_db.set(path);
    }

    pub async fn new(
        store: Store,
        provider: Arc<dyn Provider>,
        tools: Tools,
    ) -> Result<Self, Error> {
        Self::with_policy(store, provider, tools, Policy::new(Config::default())?).await
    }

    pub async fn with_policy(
        store: Store,
        provider: Arc<dyn Provider>,
        tools: Tools,
        policy: Policy,
    ) -> Result<Self, Error> {
        Self::with_policy_and_tool_replay(store, provider, tools, policy, None).await
    }

    pub async fn with_policy_and_tool_replay(
        store: Store,
        provider: Arc<dyn Provider>,
        tools: Tools,
        policy: Policy,
        tool_replay: Option<ToolReplay>,
    ) -> Result<Self, Error> {
        Self::with_policy_agent_and_tool_replay(store, provider, tools, policy, tool_replay, None)
            .await
    }

    pub async fn with_policy_agent_and_tool_replay(
        store: Store,
        provider: Arc<dyn Provider>,
        tools: Tools,
        policy: Policy,
        tool_replay: Option<ToolReplay>,
        default_agent: Option<crate::session_agent::AgentManifest>,
    ) -> Result<Self, Error> {
        Self::construct(
            store,
            provider,
            tools,
            policy,
            tool_replay,
            None,
            default_agent,
        )
        .await
    }

    /// Explicit trusted-host selection after both migration drivers complete.
    /// No legacy fallback is attempted once a directory source is frozen.
    pub async fn with_shared_permissions(
        binding: crate::permission_context::HandoffBinding,
        provider: Arc<dyn Provider>,
        tools: Tools,
        policy: Policy,
    ) -> Result<Self, Error> {
        Self::with_shared_permissions_and_agent(binding, provider, tools, policy, None).await
    }

    pub async fn with_shared_permissions_and_agent(
        binding: crate::permission_context::HandoffBinding,
        provider: Arc<dyn Provider>,
        tools: Tools,
        policy: Policy,
        default_agent: Option<crate::session_agent::AgentManifest>,
    ) -> Result<Self, Error> {
        let snapshot = binding.snapshot().await?;
        if snapshot.workspace_id.is_some()
            || snapshot.directory != tools.location()
            || snapshot.project.migration.is_none()
        {
            return Err(Error::Invalid(
                "shared Runtime requires paired project and directory handoffs".into(),
            ));
        }
        let root = binding.root_path().await?;
        if root.starts_with(std::path::Path::new(tools.location())) {
            return Err(Error::Invalid(
                "shared permission database must be outside the workspace".into(),
            ));
        }
        let tools = tools.with_protected_resource(&root);
        Self::construct(
            binding.source(),
            provider,
            tools,
            policy,
            None,
            Some(binding),
            default_agent,
        )
        .await
    }

    async fn construct(
        store: Store,
        provider: Arc<dyn Provider>,
        tools: Tools,
        policy: Policy,
        tool_replay: Option<ToolReplay>,
        shared_permissions: Option<crate::permission_context::HandoffBinding>,
        default_agent: Option<crate::session_agent::AgentManifest>,
    ) -> Result<Self, Error> {
        if let Some(agent) = &default_agent {
            agent.validate()?;
        }
        if tool_replay.is_some() && !tools.hooks().is_empty() {
            return Err(Error::Invalid(
                "native tool replay does not execute configured hooks".into(),
            ));
        }
        validate_policy_boundary(&policy, &store, &tools, provider.as_ref()).await?;
        let mut tools = tools.protect_store(store.path()).with_ledger(store.path());
        tools.codegraph_prewarm();
        tools
            .set_web(policy.web_enabled())
            .map_err(|error| Error::Invalid(error.to_string()))?;
        tools.set_gates(crate::tools::Gates::derive(
            &policy,
            tools.process_runner().is_some(),
        ));
        tools.set_writable_roots(policy.writable_roots().to_vec());
        tools.set_file_reads(policy.read_scope());
        for path in provider.protected_resources() {
            let path = tokio::fs::canonicalize(path).await?;
            tools = tools.with_protected_resource(&path);
        }
        let lease = store.claim_runtime()?;
        store.recover().await?;
        if let Some(binding) = &shared_permissions {
            let mut after = None;
            loop {
                let page = binding
                    .context()
                    .recover_source_requests(&store, after, 256)
                    .await?;
                if !page.has_more {
                    break;
                }
                after = page.after;
            }
            while binding
                .context()
                .project_request_events(&store, 256)
                .await?
                .has_more
            {}
        }
        store.recover_jobs_unowned().await?;
        store.recover_questions_unowned().await?;
        store.adopt_wakeups().await?;
        store.adopt_crons().await?;
        // A Session placed in a worktree keeps that root across a restart.
        // Registering it here means a resumed turn edits the same files it did
        // before instead of silently falling back to the engine's checkout.
        //
        // A Session recorded at the engine root needs no entry: an
        // unregistered Session already resolves to the engine root, which is
        // exactly that root. Walking those rows anyway cost one or two
        // `git rev-parse` processes per historical Session, so a workspace
        // with a long session history spent a long time here on every start.
        // A quit while it was still running dropped the tokio blocking pool
        // under it, and every remaining row then reported
        // `file IO failed: background task failed` — an error about a Session
        // that was actually fine. Only worktree placements carry information
        // the fallback cannot reproduce.
        // Peer mail and the Session list address a project: the checkout every
        // worktree of a repository shares. Rows written before that identity
        // existed carry an empty project, so fill it once from the placement
        // root; a root outside a repository is its own project.
        let placements = store.session_roots().await?;
        let mut projects: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        for (session, root, project) in &placements {
            if !project.is_empty() {
                continue;
            }
            let project = match projects.get(root) {
                Some(project) => project.clone(),
                None => {
                    let project = crate::worktree::project(std::path::Path::new(root));
                    projects.insert(root.clone(), project.clone());
                    project
                }
            };
            if store.set_session_project(session, &project).await.is_err() {
                continue;
            }
        }
        let engine_root = tools.engine_root().to_string_lossy().to_string();
        for (session, root, _) in placements {
            if root == engine_root {
                continue;
            }
            let error = match tools.register_session_root(&session, &root).await {
                Ok(()) => continue,
                // The process is quitting: the blocking pool cancelled the
                // work, so this row says nothing about the Session. Stop the
                // walk instead of printing one false error per remaining row.
                Err(ToolError::ShuttingDown) => break,
                Err(error) => error,
            };
            // A worktree removed outside miao must not fall back to the
            // engine checkout: that checkout may belong to another
            // Session. Re-home the Session in a fresh worktree before it
            // can run a turn.
            if let Ok(checkout) = crate::worktree::checkout(tools.engine_root()) {
                if let Ok(tree) = Self::session_worktree(&session, &checkout) {
                    if store.set_session_root(&session, &tree).await.is_ok()
                        && tools.register_session_root(&session, &tree).await.is_ok()
                    {
                        let project = crate::worktree::project(std::path::Path::new(&tree));
                        let _ = store.set_session_project(&session, &project).await;
                        eprintln!(
                            "miao-engine: Session {session} worktree {root} is gone; \
                             re-homed at {tree}. History is intact; uncommitted changes \
                             in the removed tree were not recovered."
                        );
                        continue;
                    }
                }
            }
            eprintln!(
                "miao-engine: Session {session} root {root} is unavailable ({error}); \
                 leaving it at the engine root"
            );
        }
        // Legacy databases predate the lease. Give the checkout to the oldest
        // live Session already there so a new Session is not the one that
        // starts sharing it.
        let _ = store.seed_checkout_lease(&engine_root).await?;
        // Ephemeral progress notices, one per streamed delta. This is a
        // lossless fan-out rather than a `broadcast` ring: a dropped delta has
        // no durable cursor to replay from, so the reader can only re-project
        // from committed messages, which do not contain text that is still
        // streaming. See `crate::progress` for why a larger ring was not the
        // fix.
        let progress = crate::progress::Fanout::default();
        let (config_changes, _) = broadcast::channel(16);
        let runtime = Self {
            inner: Arc::new(Inner {
                id: uuid::Uuid::new_v4().to_string(),
                _lease: lease,
                policy: StdRwLock::new(Arc::new(policy)),
                default_agent,
                store,
                shared_permissions,
                permission_sources: std::sync::Mutex::new(Vec::new()),
                provider: StdRwLock::new(provider),
                tools,
                tool_replay,
                actors: Mutex::new(HashMap::new()),
                jobs: Mutex::new(HashMap::new()),
                job_output: Mutex::new(HashMap::new()),
                terminals: crate::terminal::Registry::default(),
                credential_db: std::sync::OnceLock::new(),
                quota: Mutex::new(None),
                quota_refreshing: std::sync::atomic::AtomicBool::new(false),
                timers: Mutex::new(HashMap::new()),
                crons: Mutex::new(HashMap::new()),
                job_pool: FairPool::new(JOB_SLOTS, JOBS_PER_SESSION),
                slots: Arc::new(Semaphore::new(DRAIN_SLOTS)),
                drain_stats: PoolStats::default(),
                subagent_pool: FairPool::new(SUBAGENT_SLOTS, crate::subagent::PER_SESSION_LIMIT),
                started: Mutex::new(std::collections::HashSet::new()),
                draining: std::sync::Mutex::new(std::collections::HashSet::new()),
                placement: Mutex::new(()),
                stop_origins: Mutex::new(HashMap::new()),
                stop: CancellationToken::new(),
                heartbeat: Mutex::new(None),
                permission_refresh: Mutex::new(None),
                progress,
                config_changes,
                product: Arc::new(std::sync::RwLock::new(crate::product::State::default())),
                context: Mutex::new(None),
                speculative_compaction: crate::speculative_compaction::SpeculativeCompaction::new(),
                optimization: StdRwLock::new(crate::optimization::Optimizations::defaults()),
                memory_auto_extract: StdRwLock::new(crate::memory::AutoExtract::default()),
                roles: Mutex::new(crate::roles::Bindings::default()),
                route_limits: Mutex::new(crate::model_routes::RouteLimits::default()),
                prices: Mutex::new(crate::pricing::Table::default()),
                lsp_origin: Mutex::new(None),
                mcp_origin: Mutex::new(None),
                context_origin: Mutex::new(None),
                model_origin: Mutex::new(None),
                model_digest: Mutex::new(None),
                policy_origin: Mutex::new(None),
                sandbox_override: Mutex::new(None),
                config_generation: Mutex::new(1),
                verification: Mutex::new(None),
                breakers: Mutex::new(std::collections::HashMap::new()),
                learned_window: Mutex::new(std::collections::BTreeMap::new()),
                restore_pending: Mutex::new(std::collections::HashSet::new()),
                cache_turns: Mutex::new(std::collections::HashMap::new()),
            }),
        };
        if let Some(agent) = &runtime.inner.default_agent {
            validate_agent(&runtime.inner, agent)?;
        }
        let inner = runtime.inner.clone();
        for (session, timer_id, due_at_ms) in inner.store.adopt_wakeups().await? {
            let background = arm_wakeup(&inner, session.clone(), timer_id.clone(), due_at_ms);
            inner.timers.lock().await.insert(timer_id, background);
        }
        for (session, cron_id, pattern, recurring, next, expires) in
            inner.store.adopt_crons().await?
        {
            let background = spawn_cron_task(
                &inner,
                session.clone(),
                cron_id.clone(),
                pattern,
                recurring,
                next,
                expires,
            );
            inner.crons.lock().await.insert(cron_id, background);
        }
        // Timer ownership heartbeat: while this runtime is alive it owns the
        // armed timers; the ticker lets a supervisor distinguish live engines
        // from dead ones before adopting their sessions.
        let heartbeat_inner = runtime.inner.clone();
        let heartbeat_stop = runtime.inner.stop.clone();
        let heartbeat = tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = heartbeat_stop.cancelled() => return,
                    _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {}
                }
                let sessions: Vec<String> = {
                    let timers = heartbeat_inner.timers.lock().await;
                    let crons = heartbeat_inner.crons.lock().await;
                    timers
                        .values()
                        .chain(crons.values())
                        .map(|background| background.session.clone())
                        .collect::<std::collections::HashSet<_>>()
                        .into_iter()
                        .collect()
                };
                for session in sessions {
                    // A draining Session renews its own claim; a heartbeat here
                    // would advance the epoch and fence the active owner. Check
                    // the durable lease, not just this process's drains, because
                    // the owner may be another window.
                    if heartbeat_inner
                        .store
                        .lease_alive(&session)
                        .await
                        .unwrap_or(false)
                    {
                        continue;
                    }
                    if heartbeat_inner
                        .draining
                        .lock()
                        .map(|draining| draining.contains(&session))
                        .unwrap_or(false)
                    {
                        continue;
                    }
                    if heartbeat_inner
                        .store
                        .active_run(&session)
                        .await
                        .ok()
                        .flatten()
                        .is_some()
                    {
                        continue;
                    }
                    let _ = heartbeat_inner
                        .store
                        .heartbeat_lease(&session, 30_000)
                        .await;
                }
                // Keep the WAL from growing past what a reader of the ledger
                // should have to follow. A timer, not a commit: the checkpoint
                // holds the WAL write lock, and doing it after every write is
                // what made other windows wait seconds for their own.
                let _ = heartbeat_inner.store.checkpoint_wal().await;
            }
        });
        *runtime.inner.heartbeat.lock().await = Some(heartbeat);
        if runtime.inner.shared_permissions.is_some() {
            let inner = runtime.inner.clone();
            let refresh = tokio::spawn(async move {
                let mut cursor = None;
                let mut failure = None;
                loop {
                    tokio::select! {
                        biased;
                        _ = inner.stop.cancelled() => return,
                        _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
                    }
                    match refresh_shared_permissions(&inner, cursor.clone()).await {
                        Ok(next) => {
                            cursor = Some(next);
                            failure = None;
                        }
                        Err(error) => {
                            let message = error.to_string();
                            if failure.as_ref() != Some(&message) {
                                eprintln!("shared permission refresh failed: {message}");
                            }
                            failure = Some(message);
                        }
                    }
                }
            });
            *runtime.inner.permission_refresh.lock().await = Some(refresh);
        }
        Ok(runtime)
    }

    /// Register host-provided product tools and the reverse bridge used to
    /// execute them. Call once at startup, before any run.
    pub fn with_product_tools(
        &self,
        tools: Vec<crate::protocol::ToolDefinition>,
        bridge: crate::product::Bridge,
    ) {
        self.inner.tools.with_product_tools(tools.clone());
        let mut state = self.inner.product.write().unwrap();
        state.tools = tools;
        state.bridge = Some(bridge);
    }

    /// Bind the host's path spelling to this Runtime's actual Location. This
    /// startup context is captured by each source, never supplied by an ask.
    pub async fn set_product_context(
        &self,
        context: crate::product::HostContext,
    ) -> Result<(), Error> {
        let bounded = |path: &str| {
            !path.is_empty()
                && path.len() <= 4096
                && !path.contains('\0')
                && std::path::Path::new(path).is_absolute()
        };
        if !bounded(&context.directory) || context.cwd.as_ref().is_some_and(|cwd| !bounded(cwd)) {
            return Err(Error::Invalid("invalid product host path context".into()));
        }
        let directory = tokio::fs::canonicalize(&context.directory)
            .await
            .map_err(|_| Error::Invalid("invalid product host directory".into()))?;
        if !same_directory(
            &directory,
            std::path::Path::new(self.inner.tools.location()),
        ) {
            return Err(Error::Invalid(
                "product host directory does not match Location".into(),
            ));
        }
        self.inner.product.write().unwrap().host_context = Some(context);
        Ok(())
    }

    /// Route a host reply for a product-tool bridge call.
    pub fn deliver_product_reply(&self, bridge_id: u64, value: Value) -> bool {
        match self
            .inner
            .product
            .read()
            .unwrap()
            .bridge
            .as_ref()
            .map(|bridge| bridge.pending())
        {
            Some(pending) => crate::product::deliver(pending, bridge_id, value),
            None => false,
        }
    }

    pub fn controller(&self) -> Controller {
        Controller {
            runtime_id: self.inner.id.clone(),
        }
    }

    pub async fn shared_permission_snapshot(
        &self,
        controller: &Controller,
    ) -> Result<crate::permission_changefeed::Observation<crate::permission_context::Snapshot>, Error>
    {
        self.permission_pattern_workspace(controller)?;
        let binding = self
            .inner
            .shared_permissions
            .as_ref()
            .ok_or_else(|| Error::Invalid("shared permissions are not selected".into()))?;
        binding.snapshot().await?;
        binding.context().observe().await
    }

    pub async fn shared_permission_changes(
        &self,
        controller: &Controller,
        input: crate::permission_changefeed::Input,
    ) -> Result<crate::permission_changefeed::Page, Error> {
        self.permission_pattern_workspace(controller)?;
        let binding = self
            .inner
            .shared_permissions
            .as_ref()
            .ok_or_else(|| Error::Invalid("shared permissions are not selected".into()))?;
        binding.snapshot().await?;
        binding.context().changes(input).await
    }

    pub async fn permission_import_snapshot(
        &self,
        controller: &Controller,
    ) -> Result<crate::permission_import_changes::Snapshot, Error> {
        self.inner
            .store
            .permission_import_snapshot(self.permission_pattern_workspace(controller)?)
            .await
    }

    pub async fn permission_import_changes(
        &self,
        controller: &Controller,
        input: crate::permission_import_changes::Input,
    ) -> Result<crate::permission_import_changes::Page, Error> {
        self.inner
            .store
            .permission_import_changes(self.permission_pattern_workspace(controller)?, input)
            .await
    }

    pub async fn migrate_saved_permissions(
        &self,
        controller: &Controller,
        input: crate::permission_migration::Input,
    ) -> Result<crate::permission_migration::Receipt, Error> {
        self.inner
            .store
            .migrate_legacy_permissions(
                self.permission_pattern_workspace(controller)?,
                input.project,
                input.rules,
            )
            .await
    }

    pub async fn saved_permission_migration(
        &self,
        controller: &Controller,
    ) -> Result<Option<crate::permission_migration::Receipt>, Error> {
        self.inner
            .store
            .legacy_permission_migration(self.permission_pattern_workspace(controller)?)
            .await
    }

    pub async fn imported_permissions(
        &self,
        controller: &Controller,
    ) -> Result<Vec<crate::permission_migration::LegacyRule>, Error> {
        if let Some(binding) = &self.inner.shared_permissions {
            self.permission_pattern_workspace(controller)?;
            return Ok(binding
                .snapshot()
                .await?
                .project
                .rules
                .into_iter()
                .filter(|record| record.origin == crate::permission_project::Origin::Legacy)
                .map(|record| crate::permission_migration::LegacyRule {
                    id: record.id,
                    rule: record.rule,
                })
                .collect());
        }
        self.inner
            .store
            .imported_permissions(self.permission_pattern_workspace(controller)?)
            .await
    }

    pub async fn remove_imported_permission(
        &self,
        controller: &Controller,
        id: String,
    ) -> Result<bool, Error> {
        if let Some(binding) = &self.inner.shared_permissions {
            self.permission_pattern_workspace(controller)?;
            binding.snapshot().await?;
            return binding.context().project.remove(id).await;
        }
        self.inner
            .store
            .remove_imported_permission(self.permission_pattern_workspace(controller)?, id)
            .await
    }

    pub async fn permission_patterns(
        &self,
        controller: &Controller,
    ) -> Result<Vec<crate::permission_patterns::Pattern>, Error> {
        if let Some(binding) = &self.inner.shared_permissions {
            self.permission_pattern_workspace(controller)?;
            return Ok(binding.snapshot().await?.patterns);
        }
        self.inner
            .store
            .permission_patterns(self.permission_pattern_workspace(controller)?)
            .await
    }

    pub async fn permission_pattern_snapshot(
        &self,
        controller: &Controller,
    ) -> Result<crate::permission_pattern_changes::Snapshot, Error> {
        self.inner
            .store
            .permission_pattern_snapshot(self.permission_pattern_workspace(controller)?)
            .await
    }

    pub async fn permission_pattern_changes(
        &self,
        controller: &Controller,
        input: crate::permission_pattern_changes::Input,
    ) -> Result<crate::permission_pattern_changes::Page, Error> {
        self.inner
            .store
            .permission_pattern_changes(self.permission_pattern_workspace(controller)?, input)
            .await
    }

    pub async fn put_permission_pattern(
        &self,
        controller: &Controller,
        rule: crate::permission_rules::Rule,
    ) -> Result<crate::permission_patterns::Pattern, Error> {
        if let Some(binding) = &self.inner.shared_permissions {
            self.permission_pattern_workspace(controller)?;
            binding.snapshot().await?;
            let id = crate::permission_context::pattern_id(self.inner.tools.location(), &rule)?;
            return binding
                .context()
                .put(rule)
                .await?
                .patterns
                .into_iter()
                .find(|pattern| pattern.id == id)
                .ok_or_else(|| Error::Invalid("shared permission pattern was not saved".into()));
        }
        self.inner
            .store
            .put_permission_pattern(self.permission_pattern_workspace(controller)?, rule)
            .await
    }

    pub async fn remove_permission_pattern(
        &self,
        controller: &Controller,
        id: String,
    ) -> Result<bool, Error> {
        if let Some(binding) = &self.inner.shared_permissions {
            self.permission_pattern_workspace(controller)?;
            binding.snapshot().await?;
            return binding.context().remove(id).await;
        }
        self.inner
            .store
            .remove_permission_pattern(self.permission_pattern_workspace(controller)?, id)
            .await
    }

    fn permission_pattern_workspace(&self, controller: &Controller) -> Result<String, Error> {
        if controller.runtime_id != self.inner.id {
            return Err(Error::Invalid(
                "permission pattern controller mismatch".into(),
            ));
        }
        Ok(self.inner.tools.location().into())
    }

    pub async fn admit_product_permission(
        &self,
        controller: &Controller,
        source: &crate::product_permission::Source,
        input: crate::product_permission_request::Input,
    ) -> Result<crate::product_permission_request::Record, Error> {
        if let Some(binding) = &self.inner.shared_permissions {
            binding.snapshot().await?;
            let source = self.capture_permission_source(controller, source)?;
            let record = binding.context().admit_request(&source, input).await?;
            project_shared_permission_events(&self.inner).await?;
            return Ok(record);
        }
        self.inner
            .store
            .admit_product_permission(self.product_permission_context(controller, source)?, input)
            .await
    }

    pub async fn product_permission_status(
        &self,
        controller: &Controller,
        source: &crate::product_permission::Source,
        id: String,
    ) -> Result<crate::product_permission_request::Record, Error> {
        if let Some(binding) = &self.inner.shared_permissions {
            binding.snapshot().await?;
            let source = self.capture_permission_source(controller, source)?;
            let record = binding.context().request_status(&source, id).await?;
            project_shared_permission_events(&self.inner).await?;
            return Ok(record);
        }
        self.inner
            .store
            .product_permission_status(self.product_permission_context(controller, source)?, id)
            .await
    }

    pub async fn cancel_product_permission(
        &self,
        controller: &Controller,
        source: &crate::product_permission::Source,
        id: String,
    ) -> Result<crate::product_permission_request::Record, Error> {
        if let Some(binding) = &self.inner.shared_permissions {
            binding.snapshot().await?;
            let source = self.capture_permission_source(controller, source)?;
            let record = binding.context().cancel_request(&source, id).await?;
            project_shared_permission_events(&self.inner).await?;
            return Ok(record);
        }
        self.inner
            .store
            .cancel_product_permission(self.product_permission_context(controller, source)?, id)
            .await
    }

    pub async fn reply_product_permission(
        &self,
        controller: &Controller,
        source: &crate::product_permission::Source,
        response: crate::product_permission_request::Response,
    ) -> Result<crate::product_permission_request::Record, Error> {
        if let Some(binding) = &self.inner.shared_permissions {
            binding.snapshot().await?;
            let source = self.capture_permission_source(controller, source)?;
            let record = binding.context().reply_request(&source, response).await?;
            project_shared_permission_events(&self.inner).await?;
            return Ok(record);
        }
        self.inner
            .store
            .reply_product_permission(
                self.product_permission_context(controller, source)?,
                response,
            )
            .await
    }

    pub async fn pending_product_permissions(
        &self,
        controller: &Controller,
        session: String,
    ) -> Result<Vec<crate::product_permission_request::Record>, Error> {
        if let Some(binding) = &self.inner.shared_permissions {
            self.permission_pattern_workspace(controller)?;
            binding.snapshot().await?;
            let sources: Vec<_> = self
                .inner
                .permission_sources
                .lock()
                .unwrap()
                .iter()
                .filter(|source| source.context.source.session_id == session)
                .cloned()
                .collect();
            let mut records = Vec::new();
            for source in sources {
                // Cancellation can race this diagnostic listing; an inactive
                // source is retired and must never turn into an approval.
                match binding.context().pending_source_requests(&source).await {
                    Ok(pending) => records.extend(pending),
                    Err(error) => {
                        if source
                            .context
                            .bridge
                            .permission_authority(&source.context.source)
                            .is_some()
                            && !source.context.authority.cancel.is_cancelled()
                        {
                            return Err(error);
                        }
                        binding.context().retire_source_requests(&source).await?;
                    }
                }
            }
            project_shared_permission_events(&self.inner).await?;
            return Ok(records);
        }
        let workspace = self.permission_pattern_workspace(controller)?;
        self.inner
            .store
            .pending_product_permissions(self.inner.id.clone(), workspace, session)
            .await
    }

    /// Capture a source for trusted shared-store operations. This handle does
    /// not authorize an action and is revalidated inside every transaction.
    pub fn capture_permission_source(
        &self,
        controller: &Controller,
        source: &crate::product_permission::Source,
    ) -> Result<crate::permission_source_transaction::Source, Error> {
        let source = crate::permission_source_transaction::Source {
            path: self.inner.store.path().to_path_buf(),
            context: self.product_permission_context(controller, source)?,
            shared: self
                .inner
                .shared_permissions
                .as_ref()
                .map(|binding| binding.run_authority(self.inner.id.clone())),
        };
        if self.inner.shared_permissions.is_some() {
            let mut sources = self.inner.permission_sources.lock().unwrap();
            if !sources
                .iter()
                .any(|held| held.context.source == source.context.source)
            {
                sources.push(source.clone());
            }
        }
        Ok(source)
    }

    fn product_permission_context(
        &self,
        controller: &Controller,
        source: &crate::product_permission::Source,
    ) -> Result<crate::product_permission_request::Context, Error> {
        let workspace = self.permission_pattern_workspace(controller)?;
        let product = self.inner.product.read().unwrap();
        let bridge = product
            .bridge
            .clone()
            .ok_or_else(|| Error::Invalid("inactive product permission source".into()))?;
        let authority = bridge
            .permission_authority(source)
            .ok_or_else(|| Error::Invalid("inactive product permission source".into()))?;
        Ok(crate::product_permission_request::Context {
            owner: self.inner.id.clone(),
            source: source.clone(),
            authority,
            workspace,
            boundary: self.inner.tools.grant_authority_descriptor(),
            bridge,
            product: self.inner.product.clone(),
        })
    }

    /// Evaluate against the authority captured by the active reverse call.
    /// This is a bounded query, not an execution or persistent-approval ticket.
    pub async fn evaluate_product_permission(
        &self,
        controller: &Controller,
        source: &crate::product_permission::Source,
        request: crate::product_permission::Request,
    ) -> Result<crate::permission_rules::Outcome, Error> {
        if let Some(binding) = &self.inner.shared_permissions {
            binding.snapshot().await?;
            let source = self.capture_permission_source(controller, source)?;
            return binding.context().evaluate_source(&source, request).await;
        }
        if controller.runtime_id != self.inner.id {
            return Err(Error::Invalid(
                "product permission controller mismatch".into(),
            ));
        }
        if request.actions.is_empty() || request.resources.is_empty() {
            return Err(Error::Invalid(
                "product permission requires actions and resources".into(),
            ));
        }
        let bridge = self
            .inner
            .product
            .read()
            .unwrap()
            .bridge
            .clone()
            .ok_or_else(|| Error::Invalid("inactive product permission source".into()))?;
        let authority = bridge
            .permission_authority(source)
            .ok_or_else(|| Error::Invalid("inactive product permission source".into()))?;
        let saved = self
            .inner
            .store
            .product_permission_rules(
                source.session_id.clone(),
                authority.run_id.clone(),
                source.call_id.clone(),
                self.inner.tools.location().into(),
                authority.lease_epoch,
            )
            .await?;
        let mut outcome = crate::permission_rules::evaluate(&crate::permission_rules::Request {
            actions: request.actions,
            resources: request.resources,
            explicit: request.explicit,
            configured: authority.configured.clone(),
            saved: Some(saved),
        })?;
        outcome.authority_revision = crate::permission::digest(&serde_json::to_vec(&json!({
            "semantics":"product-permission-authority-v1",
            "workspace":self.inner.tools.location(),
            "policy":authority.policy_revision,
            "boundary":self.inner.tools.grant_authority_descriptor(),
            "rules":outcome.authority_revision,
        }))?);
        let connected = self
            .inner
            .product
            .read()
            .unwrap()
            .bridge
            .as_ref()
            .is_some_and(|current| current.same_connection(&bridge));
        if !connected || bridge.permission_authority(source).is_none() {
            return Err(Error::Invalid("inactive product permission source".into()));
        }
        Ok(outcome)
    }

    /// Configure automatic context management (roadmap §2.13). `None` keeps it
    /// off; without limits the run loop never attempts a checkpoint.
    /// Require this command to pass before a run may finish; see the
    /// completion check in the turn loop.
    pub async fn verify_with(&self, command: Option<String>) {
        *self.inner.verification.lock().await = command;
    }

    pub async fn set_context_limits(&self, limits: Option<ContextLimits>) {
        *self.inner.context.lock().await = limits;
    }

    /// Choose which optimization mechanisms this run keeps (VAL-04). The
    /// defaults keep every one, which is the behaviour before the switches
    /// existed; an ablation arm removes one at a time so a measurement can
    /// attribute the difference to that mechanism alone.
    pub fn set_optimizations(&self, optimizations: crate::optimization::Optimizations) {
        self.inner.set_optimizations(optimizations);
    }

    pub fn set_memory_auto_extract(&self, config: crate::memory::AutoExtract) {
        *self
            .inner
            .memory_auto_extract
            .write()
            .unwrap_or_else(|held| held.into_inner()) = config;
    }

    pub fn optimizations(&self) -> crate::optimization::Optimizations {
        self.inner
            .optimization
            .read()
            .unwrap_or_else(|held| held.into_inner())
            .to_owned()
    }

    /// Record where startup derived the LSP servers from, so `config_reload`
    /// re-reads those sources rather than a caller-supplied snapshot.
    pub async fn set_lsp_origin(&self, origin: crate::config_derive::LspOrigin) {
        *self.inner.lsp_origin.lock().await = Some(origin);
    }

    /// Record where startup read the MCP server list, so `config_reload`
    /// re-reads that file instead of a caller-supplied snapshot.
    pub async fn set_mcp_origin(&self, origin: crate::config_derive::McpOrigin) {
        *self.inner.mcp_origin.lock().await = Some(origin);
    }

    /// Record where startup read the context-carrying host files. The origin
    /// is recorded even when the operator supplied none: the section is then
    /// supported and simply has nothing to derive.
    pub async fn set_context_origin(&self, origin: crate::config_derive::ContextOrigin) {
        *self.inner.context_origin.lock().await = Some(origin);
    }

    /// Record the route manifest and the base provider startup layered it
    /// over, so `config_reload` rebuilds the catalog those produced. The
    /// manifest is fingerprinted now, so a later reload can tell an edit from
    /// a replay of this exact content.
    pub async fn set_model_origin(&self, origin: crate::model_routes::Origin) -> Result<(), Error> {
        let digest = origin
            .digest()
            .await
            .map_err(|error| Error::Invalid(error.to_string()))?;
        *self.inner.model_digest.lock().await = Some(digest);
        *self.inner.model_origin.lock().await = Some(origin);
        Ok(())
    }

    /// Record where the base policy came from, including the operator's
    /// `--mode` and `--auto-approve` overrides, so `config_reload` derives it
    /// the way startup did.
    pub async fn set_policy_origin(
        &self,
        origin: crate::config_derive::PolicyOrigin,
        mode: Option<Mode>,
        auto_approve: bool,
    ) {
        *self.inner.policy_origin.lock().await = Some((origin, mode, auto_approve));
    }

    /// Flip the launch-time auto-approve choice and re-derive the policy the
    /// same way a config reload does: the stored origin and mode stay, the
    /// bool moves, and the reload path validates and applies the derived
    /// policy in place.
    pub async fn set_auto_approve(&self, auto_approve: bool) -> Result<Value, Error> {
        {
            let mut stored = self.inner.policy_origin.lock().await;
            match stored.as_mut() {
                Some((_, _, flag)) => *flag = auto_approve,
                None => return Err(Error::Invalid("no policy origin to update".into())),
            }
        }
        self.reload_config().await
    }

    /// Whether any Session in this process is inside a drain. A standalone
    /// reload waits for this to clear, so no turn observes half a change.
    pub fn is_draining(&self) -> bool {
        self.inner
            .draining
            .lock()
            .map(|draining| !draining.is_empty())
            .unwrap_or(false)
    }

    /// The fleet-wide resource bounds and what they are doing right now:
    /// every shared pool's limit, the per-Session fair share, and the queue
    /// accounting a stress run reads.
    pub async fn resources(&self) -> Value {
        let inner = &self.inner;
        let terminals = inner.terminals.count().await;
        json!({
            "drains": {
                "limit": DRAIN_SLOTS,
                "active": DRAIN_SLOTS.saturating_sub(inner.slots.available_permits()),
                "queued": inner.drain_stats.queued.load(Ordering::Relaxed),
                "admitted": inner.drain_stats.admitted.load(Ordering::Relaxed),
                "queue_wait_total_ms": inner.drain_stats.queue_wait_total_ms.load(Ordering::Relaxed),
                "queue_wait_max_ms": inner.drain_stats.queue_wait_max_ms.load(Ordering::Relaxed),
            },
            "jobs": inner.job_pool.snapshot(),
            "subagents": inner.subagent_pool.snapshot(),
            "terminals": {
                "limit": crate::terminal::GLOBAL_LIMIT,
                "per_session": crate::terminal::PER_SESSION_LIMIT,
                "active": terminals,
            },
            "lsp": {"limit": crate::lsp::SERVER_LIMIT},
        })
    }

    /// Re-derive the sections this build can reload and apply them in place.
    /// Everything is derived before anything is touched: a malformed edit
    /// leaves the running configuration intact and fails the command. The
    /// report names every section the engine did not reload instead of
    /// implying it did.
    ///
    /// The policy swaps together with the capability gates and web client it
    /// implies. Gates go first because they can only add a refusal ahead of the
    /// new policy, never permit a call the old one denied; a turn that already
    /// took its policy snapshot keeps it, and the next turn reads the new one.
    ///
    /// The context section swaps each host file's content through `Tools`, so
    /// a turn already reading its instructions or hooks finishes on the
    /// snapshot it took and the next one sees the edit.
    /// The normalized document behind this process's config sources. It is
    /// re-derived from the same plan the engine was started with, so a host
    /// comparing its own reader sees exactly what Session execution sees.
    pub async fn normalized_config(&self) -> Result<Value, Error> {
        let origin = self
            .inner
            .policy_origin
            .lock()
            .await
            .clone()
            .map(|(origin, _, _)| origin);
        let sources = match origin {
            Some(crate::config_derive::PolicyOrigin::Sources(plan)) => plan,
            Some(crate::config_derive::PolicyOrigin::Directory(directory)) => {
                vec![crate::config_derive::Source::Dir(directory)]
            }
            // A materialized policy file or an entry default carries no ordered
            // sources to normalize; saying so beats returning an empty object.
            _ => {
                return Err(Error::Invalid(
                    "this engine was started without ordered config sources".into(),
                ));
            }
        };
        crate::config_derive::normalized_from_sources(&sources)
            .map_err(|error| Error::Invalid(format!("config normalization failed: {error}")))
    }

    /// Plan quota for every stored credential this build can meter. A provider
    /// whose account has no coding plan, whose endpoint is unreachable, or
    /// whose answer this build does not parse contributes no row: the sidebar
    /// must not turn a missing meter into a failed turn.
    ///
    /// The reply is the last refresh, never a network round trip: the host
    /// dispatches one command at a time, and fetching here delayed the first
    /// prompt behind four provider calls. `pending` says a task is filling the
    /// cache, so a polling client keeps its shorter retry.
    pub async fn quota(&self) -> Result<Value, Error> {
        let cached = self.inner.quota.lock().await.clone();
        match cached {
            Some((at, value)) => {
                if at.elapsed() >= QUOTA_REFRESH {
                    self.spawn_quota_refresh();
                }
                Ok(value)
            }
            None => {
                self.spawn_quota_refresh();
                Ok(json!({ "providers": [], "pending": true }))
            }
        }
    }

    fn spawn_quota_refresh(&self) {
        use std::sync::atomic::Ordering;
        if self.inner.quota_refreshing.swap(true, Ordering::AcqRel) {
            return;
        }
        let runtime = self.clone();
        tokio::spawn(async move {
            let _ = runtime.refresh_quota().await;
            runtime
                .inner
                .quota_refreshing
                .store(false, Ordering::Release);
        });
    }

    /// One refresh, on its own task so the command loop stays free.
    async fn refresh_quota(&self) -> Result<Value, Error> {
        let cached = self.inner.quota.lock().await.clone();
        if let Some((at, value)) = cached.as_ref() {
            if at.elapsed() < QUOTA_REFRESH {
                return Ok(value.clone());
            }
        }
        let path = self
            .inner
            .credential_db
            .get()
            .cloned()
            .flatten()
            .or_else(crate::credential::default_database);
        let Some(path) = path else {
            return Ok(json!({ "providers": [] }));
        };
        let Ok(stored) = crate::credential::list_database(&path) else {
            return Ok(json!({ "providers": [] }));
        };
        let client = reqwest::Client::new();
        let previous = cached.map(|(_, value)| value);
        let mut providers: Vec<Value> = Vec::new();
        for metadata in stored {
            // A meter belongs to one plan, and one integration can hold several
            // accounts with separate meters (two logins, for example). Key the
            // dedupe on the account label so each of them is painted instead of
            // only the first row that sorts.
            if metadata.expired
                || !crate::quota::metered(&metadata.integration)
                || providers.iter().any(|row| {
                    row["provider"].as_str() == Some(metadata.integration.as_str())
                        && row["label"].as_str() == Some(metadata.label.as_str())
                })
            {
                continue;
            }
            let source = crate::credential::Source::Database {
                path: path.clone(),
                id: metadata.id.clone(),
                integration: metadata.integration.clone(),
            };
            let report = match source.load().await {
                Ok(credential) => {
                    match crate::quota::fetch(&client, &metadata.integration, &credential).await {
                        Some(report) => Some(report),
                        // A startup or a busy proxy can drop one endpoint.
                        // One retry separates a blip from a plan that is really
                        // unreachable before a row is left out.
                        None => {
                            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                            crate::quota::fetch(&client, &metadata.integration, &credential).await
                        }
                    }
                }
                Err(_) => None,
            };
            match report {
                Some(mut report) => {
                    report["label"] = json!(metadata.label);
                    report["credential_id"] = json!(metadata.id);
                    providers.push(report);
                }
                // Keep the last answer for this account instead of dropping
                // its row: a failed round trip is not a plan that ended, and a
                // block that loses rows between polls reads as broken. Older
                // than fifteen minutes is stale enough to leave out.
                None => {
                    let now = crate::approval::now_ms();
                    let reused = previous
                        .as_ref()
                        .and_then(|value| value["providers"].as_array())
                        .and_then(|rows| {
                            rows.iter().find(|row| {
                                row["provider"].as_str() == Some(metadata.integration.as_str())
                                    && row["label"].as_str() == Some(metadata.label.as_str())
                            })
                        })
                        .filter(|row| {
                            row["fetched_at_ms"]
                                .as_u64()
                                .is_some_and(|at| now.saturating_sub(at) <= 15 * 60 * 1_000)
                        });
                    if let Some(row) = reused {
                        providers.push(row.clone());
                    }
                }
            }
        }
        let value = json!({ "providers": providers });
        *self.inner.quota.lock().await = Some((std::time::Instant::now(), value.clone()));
        Ok(value)
    }

    /// `/sandbox`: flip the operator's sandbox switch for this process. `None`
    /// toggles. The swap follows the reload contract: a turn already holding
    /// its policy snapshot keeps it, and the next turn reads the new value.
    pub async fn set_sandbox(&self, enabled: Option<bool>) -> Result<Value, Error> {
        let mut policy = (*self.inner.policy()).clone();
        let next = enabled.unwrap_or(!policy.sandbox());
        *self.inner.sandbox_override.lock().await = Some(next);
        policy.set_sandbox(next);
        self.inner.tools.set_gates(crate::tools::Gates::derive(
            &policy,
            self.inner.tools.process_runner().is_some(),
        ));
        self.inner.set_policy(policy);
        Ok(serde_json::json!({ "sandbox": next }))
    }

    pub async fn reload_config(&self) -> Result<Value, Error> {
        // `agents` belongs here rather than in silence: a configuration agent is
        // resolved once at launch (`--agent-config` / `--agent-name`) and there
        // is no origin to re-read, so editing `agents` in a config file has no
        // effect until the Session restarts. Reporting it as unsupported is the
        // difference between a documented limit and a change that appears to
        // apply and does not.
        // `cost` is derived once, from the same configuration: the rates a turn
        // is priced against are fixed at startup, so an edited price needs a
        // restart instead of quietly mispricing the rest of the Session.
        // `budget` is derived with the policy for the same reason: the Session's
        // cost, time, and turn limits are one declaration fixed at launch, so an
        // edit that looked applied while the old limits still bound the run
        // would be worse than saying a restart is needed.
        let mut unsupported = vec!["tools", "agents", "cost", "budget"];
        // The LSP registry only exists when startup found at least one server;
        // a plan that starts empty cannot grow without rebuilding Tools, so
        // that case is reported rather than silently accepted. The MCP
        // registry exists whenever the host supplied `--mcp-config`, even with
        // an empty list, so it can grow from nothing.
        let policy_origin = self.inner.policy_origin.lock().await.clone();
        let lsp_origin = self
            .inner
            .lsp_origin
            .lock()
            .await
            .clone()
            .zip(self.inner.tools.lsp_registry());
        let mcp_origin = self
            .inner
            .mcp_origin
            .lock()
            .await
            .clone()
            .zip(self.inner.tools.mcp_registry().cloned());
        let model_origin = self.inner.model_origin.lock().await.clone();
        let model_digest = self.inner.model_digest.lock().await.clone();
        let context_origin = self.inner.context_origin.lock().await.clone();
        if policy_origin.is_none() {
            unsupported.insert(0, "policy");
        }
        if lsp_origin.is_none() {
            unsupported.insert(0, "lsp");
        }
        if mcp_origin.is_none() {
            unsupported.insert(0, "mcp");
        }
        if model_origin.is_none() {
            unsupported.insert(0, "models");
        }
        if context_origin.is_none() {
            unsupported.insert(0, "context");
        }
        // Derive every section before touching any of them, then validate, then
        // apply: a derivation or boundary error leaves every section as it was.
        let sandbox_override = *self.inner.sandbox_override.lock().await;
        let policy = match &policy_origin {
            Some((origin, mode, auto_approve)) => {
                let mut config = origin
                    .derive(*mode, *auto_approve)
                    .map_err(Error::Invalid)?;
                if let Some(forced) = sandbox_override {
                    config.sandbox = forced;
                }
                let derived = Policy::new(config)?;
                (self.inner.policy().revision() != derived.revision()).then_some(derived)
            }
            None => None,
        };
        let policy_changed = policy.is_some();
        if let Some(policy) = &policy {
            validate_policy_boundary(
                policy,
                &self.inner.store,
                &self.inner.tools,
                self.inner.provider().as_ref(),
            )
            .await?;
        }
        let configs = match &lsp_origin {
            Some((origin, _)) => Some(origin.derive().map_err(Error::Invalid)?),
            None => None,
        };
        let servers = match &mcp_origin {
            Some((origin, _)) => Some(origin.derive().map_err(Error::Invalid)?),
            None => None,
        };
        // The catalog is rebuilt from the same manifest and base provider
        // startup used. Deriving it before any section is applied means a
        // malformed manifest fails the reload and the old catalog keeps
        // serving, alongside every other section.
        let rebuilt = match &model_origin {
            Some(origin) => Some(
                origin
                    .reload()
                    .await
                    .map_err(|error| Error::Invalid(error.to_string()))?,
            ),
            None => None,
        };
        let models_changed = match &rebuilt {
            Some((provider, limits, fingerprint)) => {
                let current = self.inner.route_limits.lock().await;
                model_digest.as_ref() != Some(fingerprint)
                    || provider.model_catalog() != self.inner.provider().model_catalog()
                    || *limits != *current
            }
            None => false,
        };
        // Every context part is read and validated here, so a malformed host
        // file fails the reload before any carrier — including the LSP and MCP
        // reconciles below — is touched.
        let context = match &context_origin {
            Some(origin) => Some(
                origin
                    .derive(std::path::Path::new(self.inner.tools.location()))
                    .map_err(Error::Invalid)?,
            ),
            None => None,
        };
        let reconciled = match (configs, &lsp_origin) {
            (Some(configs), Some((_, registry))) => Some(registry.reconcile(configs).await?),
            _ => None,
        };
        // A failed MCP rebuild keeps its previous connection and is reported
        // inside the section, so it does not fail the rest of the reload.
        let repaired = match (servers, &mcp_origin) {
            (Some(servers), Some((_, registry))) => Some(registry.reconcile(servers).await?),
            _ => None,
        };
        if let Some((provider, limits, fingerprint)) = rebuilt.filter(|_| models_changed) {
            // Limits go first: a turn that already holds the old provider never
            // sees new capacity paired with an old limit, only the reverse.
            *self.inner.route_limits.lock().await = limits;
            self.inner.set_provider(provider);
            *self.inner.model_digest.lock().await = Some(fingerprint);
        }
        let context = context.map(|parts| parts.apply(&self.inner.tools));
        let context_changed = context
            .as_ref()
            .is_some_and(|outcome| outcome.iter().any(|(_, changed)| *changed));
        if let Some(policy) = policy {
            self.inner
                .tools
                .set_web(policy.web_enabled())
                .map_err(|error| Error::Invalid(error.to_string()))?;
            self.inner.tools.set_gates(crate::tools::Gates::derive(
                &policy,
                self.inner.tools.process_runner().is_some(),
            ));
            self.inner
                .tools
                .set_writable_roots(policy.writable_roots().to_vec());
            self.inner.tools.set_file_reads(policy.read_scope());
            self.inner.set_policy(policy);
        }
        let lsp_changed = reconciled.as_ref().is_some_and(|reconciled| {
            !reconciled.changed.is_empty() || !reconciled.removed.is_empty()
        });
        let mcp_changed = repaired
            .as_ref()
            .is_some_and(|repaired| !repaired.changed.is_empty() || !repaired.removed.is_empty());
        let mut changed = Vec::new();
        let mut unchanged = Vec::new();
        for (section, changed_here, supported) in [
            ("policy", policy_changed, policy_origin.is_some()),
            ("models", models_changed, model_origin.is_some()),
            ("lsp", lsp_changed, lsp_origin.is_some()),
            ("mcp", mcp_changed, mcp_origin.is_some()),
            ("context", context_changed, context_origin.is_some()),
        ] {
            if !supported {
                continue;
            }
            if changed_here {
                changed.push(section);
            } else {
                unchanged.push(section);
            }
        }
        let any_changed = !changed.is_empty();
        let mut generation = self.inner.config_generation.lock().await;
        if any_changed {
            *generation += 1;
        }
        let mut report = json!({
            "generation": *generation,
            "changed": changed,
            "unchanged": unchanged,
            "unsupported": unsupported,
        });
        if let Some(reconciled) = reconciled {
            report["lsp"] = json!({
                "changed": reconciled.changed,
                "unchanged": reconciled.unchanged,
                "removed": reconciled.removed,
            });
        }
        if let Some(repaired) = repaired {
            report["mcp"] = json!({
                "changed": repaired.changed,
                "unchanged": repaired.unchanged,
                "removed": repaired.removed,
                "failed": repaired.failed.iter().map(|failure| json!({
                    "server": failure.server,
                    "error": failure.error,
                })).collect::<Vec<_>>(),
            });
        }
        if let Some(outcome) = &context {
            report["context"] = json!({
                "changed": outcome.iter().filter(|(_, changed)| *changed).map(|(part, _)| *part).collect::<Vec<_>>(),
                "unchanged": outcome.iter().filter(|(_, changed)| !*changed).map(|(part, _)| *part).collect::<Vec<_>>(),
            });
        }
        // Announced only when a section moved: a replayed configuration has
        // nothing to tell the user, and a host that issued the reload already
        // has the report as the reply.
        if any_changed {
            let _ = self.inner.config_changes.send(report.clone());
        }
        Ok(report)
    }

    /// Purpose-role model bindings (ADR-14): a binding is a model id on the
    /// Session's own provider. Unbound roles — and roles the provider
    /// rejects — run on the primary model.
    pub async fn set_role_bindings(&self, roles: crate::roles::Bindings) {
        *self.inner.roles.lock().await = roles;
    }

    /// Per-model capacity from the host route manifest, consulted before a
    /// role-bound request is attempted.
    pub async fn set_route_limits(&self, limits: crate::model_routes::RouteLimits) {
        *self.inner.route_limits.lock().await = limits;
    }

    /// Replace the rates every later turn's spend is priced against.
    pub async fn set_prices(&self, prices: crate::pricing::Table) {
        *self.inner.prices.lock().await = prices;
    }

    /// An explicit operator `compact` is the automatic trigger's breaker reset:
    /// it clears this Session's failure streak so a repaired summarizer gets a
    /// fresh try instead of staying off until the process restarts. It is scoped
    /// to one Session because that is whose summarizer was refused.
    pub async fn reset_compaction_breaker(&self, session: &str) {
        self.inner.breakers.lock().await.remove(session);
    }

    /// One suggested next prompt for this Session, from its own recent work.
    ///
    /// This is a single one-shot call on the Session's route and credential:
    /// the engine owns both, so a client cannot ask for a suggestion without
    /// them, and nothing is admitted, recorded as a message, or counted as a
    /// turn. A provider that fails or answers nothing yields `None`: a missing
    /// suggestion must never break the composer.
    pub async fn predict_next(
        &self,
        session: &str,
        draft: Option<&str>,
    ) -> Result<Option<String>, Error> {
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        let binding = match (
            self.inner.store.model_selection(session).await?,
            self.inner.store.agent(session).await?,
        ) {
            (Some(selection), _) => Some(selection),
            (None, Some((manifest, _))) => manifest.model,
            (None, None) => None,
        };
        let binding = match self.inner.store.account_selection(session).await? {
            Some(account) => crate::session_account::resolve(
                &self.inner.provider(),
                binding.as_ref(),
                account.credential_id.as_deref(),
            )?,
            None => binding,
        };
        let provider = crate::session_model::select(&self.inner.provider(), binding.as_ref())?;
        let (history, _) = self.inner.store.selected_input(session).await?;
        let context = crate::prediction::context(&history, draft);
        if context.is_empty() {
            return Ok(None);
        }
        let request = crate::protocol::ModelRequest {
            system: crate::prediction::SYSTEM.to_string(),
            messages: vec![crate::protocol::Message {
                role: "user".into(),
                content: json!([{ "type": "text", "text": context }]),
                checkpoint: None,
                recorded_at_ms: None,
            }],
            tools: Vec::new(),
        };
        // A stream nobody reads blocks its provider once the channel fills, so
        // the progress is drained even though only the final text is used.
        let (send, mut receive) = mpsc::channel(16);
        tokio::spawn(async move { while receive.recv().await.is_some() {} });
        // No tools are offered, so a plain stream is enough: the tool-free
        // variant is opt-in per adapter and would refuse the rest.
        let Ok(reply) = provider
            .stream(request, send, self.inner.stop.child_token())
            .await
        else {
            return Ok(None);
        };
        Ok(crate::prediction::one_line(&reply.content))
    }

    /// Record a host-resolved agent for this Session's subsequent turns.
    ///
    /// A tool name the registry does not know is refused here rather than
    /// silently ignored: a host that typos an agent's tool list must hear about
    /// it, and `allow`/`deny` only ever narrow the registered surface.
    pub async fn set_agent(
        &self,
        session: &str,
        agent: crate::session_agent::AgentManifest,
    ) -> Result<Value, Error> {
        validate_agent(&self.inner, &agent)?;
        let binding = self
            .inner
            .store
            .model_selection(session)
            .await?
            .or_else(|| agent.model.clone());
        let binding = match self.inner.store.account_selection(session).await? {
            Some(account) => crate::session_account::resolve(
                &self.inner.provider(),
                binding.as_ref(),
                account.credential_id.as_deref(),
            )?,
            None => binding,
        };
        let provider = crate::session_model::select(&self.inner.provider(), binding.as_ref())?;
        if let Some(request) = &agent.request {
            provider
                .with_request_options(request.clone())
                .map_err(|error| Error::Invalid(error.to_string()))?;
        }
        crate::session_model::validate_history(
            &self.inner.store.selected_history(session).await?,
            binding.as_ref(),
            provider.identity(),
        )?;
        self.inner.store.set_agent(session, agent).await
    }

    /// Record an operator request to compact this Session at its next settled
    /// assistant boundary, then wake it. A continuable drain honours the request
    /// at that boundary even when the budget gate is under its threshold; an idle
    /// Session with no inbox row has nothing to drain, so the request stays
    /// durable until its next provider turn.
    pub async fn request_compact(&self, session: &str) -> Result<Value, Error> {
        self.request_compact_with(session, crate::protocol::CompactScope::default())
            .await
    }

    /// The same durable request with a scope: an explicit cut and a retention
    /// target. Both are honoured exactly or refused with a reason — the request
    /// is never clamped to a nearby boundary behind the operator's back.
    pub async fn request_compact_with(
        &self,
        session: &str,
        scope: crate::protocol::CompactScope,
    ) -> Result<Value, Error> {
        let result = self.inner.store.request_compaction(session, scope).await?;
        let _ = self.wake(session, false).await;
        Ok(result)
    }

    pub async fn replace_saved_rules(
        &self,
        controller: &Controller,
        workspace: String,
        rules: Vec<crate::permission_rules::Rule>,
    ) -> Result<(), Error> {
        if self.inner.shared_permissions.is_some() {
            return Err(Error::Invalid(
                "shared permissions reject legacy saved-rule projection".into(),
            ));
        }
        if controller.runtime_id != self.inner.id {
            return Err(Error::Invalid("permission controller mismatch".into()));
        }
        let workspace = tokio::fs::canonicalize(workspace)
            .await
            .map_err(|_| Error::Invalid("saved permission workspace is unavailable".into()))?;
        if !same_directory(
            &workspace,
            std::path::Path::new(self.inner.tools.location()),
        ) {
            return Err(Error::Invalid("saved permission Location mismatch".into()));
        }
        self.inner
            .store
            .replace_saved_rules(self.inner.tools.location().to_owned(), rules)
            .await
    }

    /// Build a recap for a person coming back to this Session.
    ///
    /// A recap is a review artifact, not a context operation: it calls no
    /// provider, writes no checkpoint and appends no message, so it cannot free
    /// context and it cannot change the next request. Compaction does all three,
    /// which is why the two verbs stay separate in the command vocabulary.
    pub async fn recap(&self, session: &str) -> Result<Value, Error> {
        self.inner.store.recap(session).await
    }

    pub async fn approve(
        &self,
        controller: &Controller,
        session: &str,
        response: Response,
    ) -> Result<(), Error> {
        self.approve_inner(controller, session, response, false)
            .await
    }

    pub async fn approve_persistent(
        &self,
        controller: &Controller,
        session: &str,
        response: Response,
    ) -> Result<(), Error> {
        self.approve_inner(controller, session, response, true)
            .await
    }

    async fn approve_inner(
        &self,
        controller: &Controller,
        session: &str,
        response: Response,
        persistent: bool,
    ) -> Result<(), Error> {
        let agent = self.inner.store.agent(session).await?;
        let policy = self
            .inner
            .policy()
            .for_agent(agent.as_ref().map(|(manifest, _)| manifest))?;
        if controller.runtime_id != self.inner.id || response.policy_revision != policy.revision() {
            return Err(Error::ApprovalMismatch);
        }
        let commands = {
            let actors = self.inner.actors.lock().await;
            actors.get(session).map(|a| a.commands.clone())
        };
        let commands = commands.ok_or(Error::ApprovalResolved)?;
        let (send, receive) = oneshot::channel();
        commands
            .send(Command::Approve(response, persistent, send))
            .await
            .map_err(|_| Error::Closed)?;
        receive.await.map_err(|_| Error::Closed)?
    }

    pub async fn answer_question(
        &self,
        controller: &Controller,
        session: &str,
        answer: crate::question::Answer,
    ) -> Result<(), Error> {
        if controller.runtime_id != self.inner.id {
            return Err(Error::Invalid("question controller mismatch".into()));
        }
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if !self.session_location_matches(session).await? {
            return Err(Error::Invalid("question Location mismatch".into()));
        }
        self.inner.store.answer_question(session, answer).await
    }

    pub async fn reject_question(
        &self,
        controller: &Controller,
        session: &str,
        rejection: crate::question::Rejection,
    ) -> Result<(), Error> {
        if controller.runtime_id != self.inner.id {
            return Err(Error::Invalid("question controller mismatch".into()));
        }
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if !self.session_location_matches(session).await? {
            return Err(Error::Invalid("question Location mismatch".into()));
        }
        self.inner.store.reject_question(session, rejection).await
    }

    pub async fn initialize(&self, session: &str, title: &str) -> Result<Value, Error> {
        // Placement follows the checkout the operator launched in, as Claude
        // Code's local sessions do: a file a Session writes is where the
        // operator looks for it. Concurrent Sessions may share that checkout;
        // isolation is the explicit `worktree_enter` move, which puts the
        // Session on a real branch so its commits stay reachable and mergeable.
        //
        // The lock still serializes initialization, so a Session's recorded
        // root and its registered tools settle in one ordered step.
        let _placement = self.inner.placement.lock().await;
        let engine_root = self.inner.tools.engine_root().to_string_lossy().to_string();
        let root = self
            .inner
            .store
            .session_root(session)
            .await?
            .unwrap_or_else(|| engine_root.clone());
        // A worktree removed outside miao must not strand a resumed Session at
        // a dead directory. Re-home it before registering the root, on its real
        // branch, exactly as startup reconciliation does.
        let root = if root != engine_root && !std::path::Path::new(&root).is_dir() {
            match crate::worktree::checkout(std::path::Path::new(&engine_root)) {
                Ok(checkout) => match Self::session_worktree(session, &checkout) {
                    Ok(tree) => {
                        let _ = self.inner.store.set_session_root(session, &tree).await;
                        tree
                    }
                    Err(_) => root,
                },
                Err(_) => root,
            }
        } else {
            root
        };
        self.inner
            .tools
            .register_session_root(session, &root)
            .await
            .map_err(|error| Error::Invalid(error.to_string()))?;
        self.record_project(session, &root).await;
        self.inner.store.initialize(session, title, &root).await
    }

    /// Record the project identity peer mail and the Session list use. Best
    /// effort: a root whose repository cannot be inspected keeps the placement
    /// fallback instead of failing the placement that produced it.
    async fn record_project(&self, session: &str, root: &str) {
        let project = crate::worktree::project(std::path::Path::new(root));
        let _ = self
            .inner
            .store
            .set_session_project(session, &project)
            .await;
    }

    /// The worktree a Session uses when the checkout is taken. A retry may
    /// find the tree from an interrupted placement; reuse it only when it is
    /// really a directory, never fall back to the shared checkout.
    fn session_worktree(session: &str, checkout: &std::path::Path) -> Result<String, Error> {
        let name = session.strip_prefix("ses_").unwrap_or(session);
        // A re-homed Session lands on its real branch when possible, so the
        // replacement tree does not fall back to the detached shape this
        // placement change just removed. An existing branch is checked out,
        // not reset, so commits recovered from a removed tree survive.
        match crate::worktree::create_branch(checkout, name, &format!("miao/{name}")) {
            Ok(tree) => Ok(tree.path),
            Err(error) => {
                let path = crate::placement::canonical(
                    &checkout.join(crate::worktree::DIRECTORY).join(name),
                );
                if path.is_dir() {
                    return Ok(path.display().to_string());
                }
                crate::worktree::create_detached(checkout, name)
                    .map(|tree| tree.path)
                    .map_err(|_| error)
            }
        }
    }

    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    pub(crate) fn validate_transfer_preparation(
        &self,
        preparation: &crate::transfer_activation::Preparation,
    ) -> Result<(), Error> {
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if preparation.directory.canonicalize()?
            != std::path::Path::new(self.inner.tools.location()).canonicalize()?
        {
            return Err(Error::Conflict);
        }
        let provider =
            crate::session_model::select(&self.inner.provider(), Some(&preparation.binding))?;
        if provider.identity() != Some(preparation.identity.clone()) {
            return Err(Error::Conflict);
        }
        if let Some(account) = &preparation.account {
            let binding = crate::session_account::resolve(
                &self.inner.provider(),
                Some(&preparation.binding),
                account.credential_id.as_deref(),
            )?;
            if binding.as_ref() != Some(&preparation.binding) {
                return Err(Error::Conflict);
            }
        }
        crate::session_model::validate_history(
            &preparation
                .messages
                .iter()
                .map(|message| message.message.clone())
                .collect::<Vec<_>>(),
            Some(&preparation.binding),
            provider.identity(),
        )?;
        Ok(())
    }

    pub async fn activate_transfer(
        &self,
        id: &str,
        digest: &str,
        product_database: &std::path::Path,
    ) -> Result<Value, Error> {
        let preparation = self
            .inner
            .store
            .session_transfer_preparation(id)
            .await?
            .ok_or(Error::Conflict)?;
        let preparation = serde_json::from_value(preparation)?;
        self.validate_transfer_preparation(&preparation)?;
        self.inner
            .store
            .activate_session_transfer(id, digest, product_database)
            .await
    }

    /// Detaching the last UI must not kill useful background work.
    pub async fn has_live_work(&self) -> Result<bool, Error> {
        if self
            .inner
            .jobs
            .lock()
            .await
            .values()
            .any(|job| !job.join.is_finished())
            || self
                .inner
                .timers
                .lock()
                .await
                .values()
                .any(|timer| !timer.join.is_finished())
            || self
                .inner
                .crons
                .lock()
                .await
                .values()
                .any(|cron| !cron.join.is_finished())
        {
            return Ok(true);
        }
        // Other processes can share this store. Their work, and stale rows
        // without a local execution owner, must not keep this engine alive.
        self.inner.store.has_owned_running_runs().await
    }

    /// Ephemeral deltas have no durable cursor. This reader never loses a
    /// frame: the queue is unbounded and the producer never drops. It stays
    /// bounded in memory because the reader does nothing but drain it.
    pub fn progress(&self) -> crate::progress::Subscriber {
        self.inner.progress.subscribe()
    }

    /// Reports of reloads that changed at least one section. A host that issues
    /// `config_reload` already gets the report as the reply; this channel lets a
    /// host show a reload it did not cause, such as the standalone poller's.
    pub fn config_events(&self) -> broadcast::Receiver<Value> {
        self.inner.config_changes.subscribe()
    }

    /// Tell every listening host that a reload was refused. A host that issued
    /// the reload gets the error as its reply, but a poller-driven failure would
    /// otherwise exist only in the engine's stderr, which no host reads live.
    pub fn announce_config_failure(&self, message: &str) {
        let _ = self
            .inner
            .config_changes
            .send(json!({ "changed": [], "error": message }));
    }

    pub async fn admit(&self, input: Input, resume: bool) -> Result<Admission, Error> {
        self.admit_with(input, Vec::new(), resume).await
    }

    /// Admit a prompt with inline media attachments. The attachments are part of
    /// the durable admission identity and are promoted into the user message at
    /// the next safe boundary.
    pub async fn admit_with(
        &self,
        input: Input,
        attachments: Vec<Attachment>,
        resume: bool,
    ) -> Result<Admission, Error> {
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        // An active migration transition freezes the Session: neither engine
        // may admit work until the transfer reaches a terminal state.
        if self.inner.store.migration_active(&input.session_id).await? {
            return Err(Error::Conflict);
        }
        for agent in &input.agent_references.catalog {
            validate_agent(&self.inner, agent)?;
        }
        if let Some(command) = &input.command {
            command.validate()?;
            if let Some(authority) = &command.authority {
                if authority.default_agent.as_ref().is_some_and(|name| {
                    !input
                        .agent_references
                        .catalog
                        .iter()
                        .any(|agent| &agent.name == name)
                }) {
                    return Err(Error::Invalid(
                        "default command agent is not in the captured host catalog".into(),
                    ));
                }

                if let Some(agent) = &authority.agent {
                    validate_agent(&self.inner, agent)?;
                }
                if let Some(model) = &authority.model {
                    crate::session_model::select(&self.inner.provider(), Some(model))?;
                }
            }
        }
        let session = input.session_id.clone();
        // A Session placed in a worktree must admit there. Passing the engine
        // checkout would make `admit_input` reject the existing placement as a
        // Conflict. A Session with no placement yet keeps the checkout, which
        // is the behavior every caller without an explicit initialize already
        // relies on.
        let location = self
            .inner
            .store
            .location(&session)
            .await?
            .unwrap_or_else(|| self.inner.tools.location().to_owned());
        let admission = self
            .inner
            .store
            .admit_attachments_with_agent_at(
                input,
                attachments,
                Some(location),
                self.inner.default_agent.clone(),
            )
            .await?;
        // An exact retry may repair a lost advisory wake for pending input,
        // but never restarts promoted/completed provider work.
        if resume && admission.pending {
            self.wake(&session, false).await?;
        }
        Ok(admission)
    }

    pub async fn fork(
        &self,
        parent: &str,
        target: &str,
        message_seq: Option<u64>,
    ) -> Result<Value, Error> {
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if !self.session_location_matches(parent).await? {
            return Err(Error::Conflict);
        }
        self.inner.store.fork(parent, target, message_seq).await
    }

    /// Set the Session collaboration mode. Recorded durably and read at each
    /// provider boundary; Plan denies writes, execution and background work.
    pub async fn set_mode(
        &self,
        session: &str,
        mode: crate::protocol::CollaborationMode,
    ) -> Result<(), Error> {
        self.inner.store.set_mode(session, mode).await?;
        Ok(())
    }

    pub async fn shell(
        &self,
        session: &str,
        invocation: crate::session_shell::Invocation,
    ) -> Result<Value, Error> {
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if !self.session_location_matches(session).await? {
            return Err(Error::Conflict);
        }
        let receipt = self
            .inner
            .store
            .admit_shell(session, invocation.clone())
            .await?;
        if receipt["state"] == "pending" {
            let commands = self.actor(session).await?;
            commands
                .send(Command::Shell(invocation))
                .await
                .map_err(|_| Error::Closed)?;
        }
        Ok(receipt)
    }

    pub async fn shell_status(&self, session: &str, call: &str) -> Result<Value, Error> {
        if !self.session_location_matches(session).await? {
            return Err(Error::Conflict);
        }
        self.inner.store.shell_status(session, call).await
    }

    pub async fn wake_pending(&self, session: &str) -> Result<(), Error> {
        if !self.session_location_matches(session).await? {
            return Err(Error::Conflict);
        }
        self.wake(session, false).await
    }

    pub async fn resume(&self, session: &str) -> Result<(), Error> {
        if !self.session_location_matches(session).await? {
            return Err(Error::Conflict);
        }
        if self.inner.store.migration_active(session).await? {
            return Err(Error::Conflict);
        }
        self.wake(session, true).await
    }

    pub fn model_catalog(&self) -> Vec<crate::model_catalog::Info> {
        self.inner.provider().model_catalog()
    }

    /// Every provider the shipped snapshot names, marked with whether this
    /// engine already serves one of its models. A picker shows the rest as
    /// "needs auth" so an operator can see the whole road, not only the paved
    /// part.
    pub fn provider_catalog(&self) -> serde_json::Value {
        use serde_json::json;
        let served = self.model_catalog();
        let mut configured: Vec<String> = Vec::new();
        for info in &served {
            let named = info
                .route_id
                .as_deref()
                .and_then(|id| id.split_once('/'))
                .map(|(provider, _)| provider.to_string())
                .or_else(|| {
                    info.model_key
                        .as_deref()
                        .and_then(|key| key.split_once('/'))
                        .map(|(provider, _)| provider.to_string())
                });
            if let Some(named) = named {
                if !configured.iter().any(|known| known == &named) {
                    configured.push(named);
                }
            }
        }
        // Count served models per provider so custom providers not listed in
        // the static models.dev snapshot (such as `miao-cn` / miao.biz or user
        // custom OpenAI/Anthropic endpoints) still appear in provider pickers.
        let mut served_counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for info in &served {
            let named = info
                .route_id
                .as_deref()
                .and_then(|id| id.split_once('/'))
                .map(|(provider, _)| provider.to_string())
                .or_else(|| {
                    info.model_key
                        .as_deref()
                        .and_then(|key| key.split_once('/'))
                        .map(|(provider, _)| provider.to_string())
                });
            if let Some(named) = named {
                *served_counts.entry(named).or_default() += 1;
            }
        }
        // How many accounts this install holds per provider. `configured`
        // answers "does this engine serve one of its models"; this answers
        // "is there a key at all", and the two have different next steps.
        let accounts: std::collections::BTreeMap<String, usize> = self
            .inner
            .credential_db
            .get()
            .and_then(|path| path.as_deref())
            .and_then(|path| crate::credential::list_database(path).ok())
            .map(|credentials| {
                let mut counts: std::collections::BTreeMap<String, usize> =
                    std::collections::BTreeMap::new();
                for credential in credentials.iter().filter(|credential| !credential.expired) {
                    *counts.entry(credential.integration.clone()).or_default() += 1;
                }
                counts
            })
            .unwrap_or_default();
        let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut providers: Vec<serde_json::Value> = crate::model_catalog::models_snapshot()
            .and_then(|document| document.as_object().cloned())
            .unwrap_or_default()
            .iter()
            .map(|(id, entry)| {
                seen.insert(id.clone());
                let is_configured = configured.iter().any(|known| known == id);
                let model_count = entry
                    .get("models")
                    .and_then(|models| models.as_object())
                    .map(|models| models.len())
                    .unwrap_or_else(|| served_counts.get(id).copied().unwrap_or(0));
                json!({
                    "id": id,
                    "name": entry.get("name").and_then(|name| name.as_str()).unwrap_or(id),
                    "models": model_count,
                    "configured": is_configured,
                    "accounts": accounts.get(id).copied().unwrap_or(0),
                })
            })
            .collect();
        for id in configured.iter().chain(accounts.keys()) {
            if !seen.insert(id.clone()) {
                continue;
            }
            let display_name = if id == "miao-cn" {
                "miao.biz (miao-cn)"
            } else {
                id.as_str()
            };
            providers.push(json!({
                "id": id,
                "name": display_name,
                "models": served_counts.get(id).copied().unwrap_or(0),
                "configured": configured.iter().any(|known| known == id),
                "accounts": accounts.get(id).copied().unwrap_or(0),
            }));
        }
        providers.sort_by(|a, b| {
            let configured = |value: &serde_json::Value| {
                !value
                    .get("configured")
                    .and_then(|flag| flag.as_bool())
                    .unwrap_or(false)
            };
            configured(a).cmp(&configured(b)).then_with(|| {
                let name = |value: &serde_json::Value| -> String {
                    value
                        .get("name")
                        .and_then(|name| name.as_str())
                        .unwrap_or_default()
                        .to_string()
                };
                name(a).cmp(&name(b))
            })
        });
        json!({ "providers": providers })
    }

    pub async fn inject(
        &self,
        session: &str,
        input_id: Option<String>,
        text: &str,
        source: &str,
    ) -> Result<Value, Error> {
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if !self.session_location_matches(session).await? {
            return Err(Error::Conflict);
        }
        self.inner
            .store
            .inject(
                session,
                &input_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                text,
                source,
            )
            .await
    }

    /// Whether a Session is placed at the root its scoped tools resolve.
    ///
    /// A Session in a worktree has its own root; the runtime's base tools still
    /// name the engine checkout. Comparing the stored Location against the base
    /// root rejected every model/account pick for such a Session, and the
    /// generic conflict surfaced as an unrelated "input id conflicts" error.
    async fn session_location_matches(&self, session: &str) -> Result<bool, Error> {
        let tools = self.inner.tools.clone().with_read_scope(session);
        Ok(same_location(
            self.inner.store.location(session).await?.as_deref(),
            tools.location(),
        ))
    }

    pub async fn select_account(
        &self,
        session: &str,
        credential_id: Option<String>,
    ) -> Result<Value, Error> {
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if !self.session_location_matches(session).await? {
            return Err(Error::Conflict);
        }
        if credential_id
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 256 || id.chars().any(char::is_control))
        {
            return Err(Error::Invalid("invalid credential identity".into()));
        }
        let current = match self.inner.store.model_selection(session).await? {
            Some(binding) => Some(binding),
            None => self
                .inner
                .store
                .agent(session)
                .await?
                .and_then(|(agent, _)| agent.model),
        };
        let binding = crate::session_account::resolve(
            &self.inner.provider(),
            current.as_ref(),
            credential_id.as_deref(),
        )?;
        let provider = crate::session_model::select(&self.inner.provider(), binding.as_ref())?;
        let (history, _) = self.inner.store.selected_input(session).await?;
        crate::session_model::validate_history(&history, binding.as_ref(), provider.identity())?;
        self.inner
            .store
            .select_account_binding(session, binding, credential_id)
            .await
    }

    pub async fn select_model(
        &self,
        session: &str,
        binding: Option<crate::session_model::Binding>,
    ) -> Result<Value, Error> {
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if !self.session_location_matches(session).await? {
            return Err(Error::Conflict);
        }
        let picked_account = binding
            .as_ref()
            .and_then(|binding| binding.route_id.as_ref())
            .and_then(|route| self.inner.provider().route_account(route))
            .filter(|account| !account.is_default)
            .and_then(|account| account.id)
            .map(|id| crate::session_account::Selection {
                credential_id: Some(id),
            });
        // A pin keeps a model pick only while it still serves the picked model.
        // Otherwise the pick owns the account: it moves the pin to the route the
        // picked model lives on, and clears it when no account serves that
        // model. Keeping a stale pin made `resolve` answer with a model the old
        // account serves, so the pick silently never took effect.
        let pinned = self.inner.store.account_selection(session).await?;
        let keeps = match &pinned {
            Some(pin) => {
                crate::session_account::serves(&self.inner.provider(), pin, binding.as_ref())?
            }
            None => false,
        };
        let (effective, account) = match pinned.filter(|_| keeps) {
            Some(pin) => (
                crate::session_account::resolve(
                    &self.inner.provider(),
                    binding.as_ref(),
                    pin.credential_id.as_deref(),
                )?,
                Some(pin),
            ),
            None => (binding.clone(), picked_account),
        };
        let selected = crate::session_model::select(&self.inner.provider(), effective.as_ref())?;
        let (history, _) = self.inner.store.selected_input(session).await?;
        crate::session_model::validate_history(&history, effective.as_ref(), selected.identity())?;
        self.inner
            .store
            .select_model_with_account(session, binding, account)
            .await
    }

    /// Raise the turns a Goal's own budget allows (operator authority).
    ///
    /// The Goal is the model's promise, but its bound is the operator's to
    /// lift: a spent Goal budget stops every drain before its first provider
    /// turn, so the `goal` tool that could rewrite it is unreachable and the
    /// stop's own advice ("raise the budget and send a message") had no
    /// surface. A new Goal revision reopens its accounting window
    /// (`Budgets::refresh` keys on the revision), so the inputs already waiting
    /// in the durable inbox resume instead of stopping again.
    /// Delegate one prompt to a fresh child Session (AGT-01 slice 1, design:
    /// specs/worktree-delegate-design.md §3 option A). The child runs in the
    /// same workspace; per-session worktree isolation is slice 2 behind the
    /// design note's sign-off. The lineage edge lands so the parent's
    /// children view shows the worker, and `turns` becomes the child Goal's
    /// iteration budget — the same bound `from_goal` enforces at provider
    /// turns.
    pub async fn delegate(
        &self,
        parent: &str,
        prompt: &str,
        turns: Option<u64>,
        title: Option<&str>,
    ) -> Result<Value, Error> {
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if !self.session_location_matches(parent).await? {
            return Err(Error::Conflict);
        }
        let exists = self.inner.store.exists(parent).await?;
        if !exists {
            return Err(Error::Invalid("parent Session does not exist".into()));
        }
        let child = format!("ses_{}", uuid::Uuid::new_v4().simple());
        self.inner.store.ensure(&child).await?;
        let objective_len = prompt.chars().count().min(160);
        let objective: String = prompt.chars().take(objective_len).collect();
        let mut goal = json!({
            "objective": objective,
            "status": "active",
        });
        if let Some(turns) = turns {
            goal["budget"] = json!({"iterations": turns});
        }
        self.inner
            .store
            .update_state(
                &child,
                &format!("delegate:{}:{}", parent, crate::approval::now_ms()),
                crate::state::Mutation::parse("goal", goal)
                    .map_err(|error| Error::Invalid(error.to_string()))?,
            )
            .await?;
        self.inner.store.record_lineage(parent, &child).await?;
        let display = title.unwrap_or("delegated task");
        if let Err(error) = self.inner.store.rename(&child, display).await {
            let _ = error;
        }
        let input = crate::protocol::Input {
            agent_references: Default::default(),
            command: None,
            session_id: child.clone(),
            input_id: format!("delegate_{}", uuid::Uuid::new_v4().simple()),
            prompt: prompt.to_owned(),
            delivery: crate::protocol::Delivery::Steer,
        };
        self.admit_with(input, Vec::new(), true).await?;
        Ok(json!({
            "session_id": child,
            "parent_session_id": parent,
            "budget_turns": turns,
        }))
    }

    pub async fn raise_goal_budget(&self, session: &str, turns: u64) -> Result<Value, Error> {
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if turns == 0 || turns > crate::budget::TURN_CEILING {
            return Err(Error::Invalid(format!(
                "goal turns must be between 1 and {}",
                crate::budget::TURN_CEILING
            )));
        }
        if !self.session_location_matches(session).await? {
            return Err(Error::Conflict);
        }
        let state = self.inner.store.state(session).await?;
        let goal = &state["goal"]["value"];
        if goal.is_null() {
            return Err(Error::Invalid(
                "this Session records no Goal to budget".into(),
            ));
        }
        // Everything except the turn bound is the model's record; the operator
        // lifts one bound instead of restating the Goal.
        let mut value = json!({"objective": goal["objective"], "status": goal["status"]});
        for field in ["evidence", "stop_when", "autonomous"] {
            if !goal[field].is_null() {
                value[field] = goal[field].clone();
            }
        }
        let mut budget = goal["budget"].as_object().cloned().unwrap_or_default();
        budget.insert("iterations".into(), json!(turns));
        value["budget"] = Value::Object(budget);
        let written = self
            .inner
            .store
            .update_state(
                session,
                &format!("operator:goal-budget:{}", crate::approval::now_ms()),
                crate::state::Mutation::parse("goal", value)
                    .map_err(|error| Error::Invalid(error.to_string()))?,
            )
            .await?;
        self.wake_pending(session).await?;
        Ok(written)
    }

    pub async fn resolve_recovery(
        &self,
        session: &str,
        call: &str,
        operation: &str,
        decision: crate::recovery::Decision,
        resume: bool,
    ) -> Result<Value, Error> {
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if !self.session_location_matches(session).await? {
            return Err(Error::Conflict);
        }
        let result = self
            .inner
            .store
            .resolve_recovery(session, call, operation, decision)
            .await?;
        // An exact retry after promotion must not force a second provider
        // continuation. Advisory wake only drains still-pending durable input.
        if resume {
            self.wake(session, false).await?;
        }
        Ok(result)
    }

    async fn wake(&self, session: &str, force: bool) -> Result<(), Error> {
        let commands = self.actor(session).await?;
        tokio::select! {
            _=self.inner.stop.cancelled() => Err(Error::Closed),
            result=commands.send(Command::Wake(force)) => result.map_err(|_|Error::Closed),
        }
    }

    async fn actor(&self, session: &str) -> Result<mpsc::Sender<Command>, Error> {
        let mut actors = self.inner.actors.lock().await;
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if let Some(actor) = actors.get(session) {
            return Ok(actor.commands.clone());
        }
        if actors.len() >= 64 {
            return Err(Error::Invalid(
                "M0 runtime supports at most 64 attached Sessions".into(),
            ));
        }
        let (commands, receive) = mpsc::channel(32);
        let join = tokio::spawn(coordinate(session.to_owned(), self.inner.clone(), receive));
        actors.insert(
            session.to_owned(),
            Actor {
                commands: commands.clone(),
                join,
            },
        );
        Ok(commands)
    }

    /// Detach a Session's actor (ACP `session/close`): cancel any running
    /// drain, remove the attachment, and await the coordinator so the bounded
    /// attachment table frees immediately. Unattached sessions report false.
    pub async fn detach(&self, session: &str) -> Result<bool, Error> {
        let _ = self.cancel_with(session, "session_closed").await?;
        let actor = {
            let mut actors = self.inner.actors.lock().await;
            actors.remove(session)
        };
        let Some(actor) = actor else {
            return Ok(false);
        };
        drop(actor.commands);
        let _ = actor.join.await;
        Ok(true)
    }

    /// Delete a Session and everything it owns.
    ///
    /// A running drain is interrupted and awaited first, then every in-process
    /// task the Session owns is stopped, and only then are its durable rows
    /// deleted. Stopping the tasks is not cosmetic: an armed cron or wakeup
    /// re-admits through `admit_input`, which re-creates the Session row, so a
    /// surviving task would resurrect the identity just removed.
    pub async fn remove(&self, session: &str) -> Result<Value, Error> {
        let _ = self.detach(session).await?;
        stop_session(&self.inner, session).await;
        self.inner.store.remove_session(session).await
    }

    pub async fn cancel(&self, session: &str) -> Result<bool, Error> {
        self.cancel_with(session, "operator").await
    }

    /// Interrupt the active run and record who asked for it.
    ///
    /// The origin rides the durable `run.cancel_requested` event, which is the
    /// only place a stopped turn says why it stopped: `run.finished` carries
    /// just the coarse `interrupted` category, so before this a local Escape
    /// and a host shutdown read exactly alike.
    async fn cancel_with(&self, session: &str, origin: &str) -> Result<bool, Error> {
        let commands = {
            let actors = self.inner.actors.lock().await;
            actors.get(session).map(|a| a.commands.clone())
        };
        let Some(commands) = commands else {
            // No local drain: the Session is owned by another runtime, so ask
            // its owner through the durable journal.
            let Some(run) = self.inner.store.active_run(session).await? else {
                return Ok(false);
            };
            self.inner
                .store
                .request_cancel(session, &run, origin)
                .await?;
            return Ok(true);
        };
        let (reply, result) = oneshot::channel();
        commands
            .send(Command::Cancel(origin.to_string(), reply))
            .await
            .map_err(|_| Error::Closed)?;
        result.await.map_err(|_| Error::Closed)?
    }

    /// Check and cancel inside the owning actor. A stale UI execution ID must
    /// never cancel a new run admitted after the caller observed the old one.
    pub async fn cancel_if(&self, session: &str, run: &str) -> Result<bool, Error> {
        self.cancel_if_with(session, run, "take_back").await
    }

    /// Interrupt the run the operator was looking at.
    ///
    /// Escape is aimed at what the screen showed, and a screen can lag the
    /// journal: a slow ledger delays the projection that retires a finished
    /// run, so the next Escape can arrive after a successor drain already
    /// started with the queued prompt. Killing that successor is exactly what
    /// makes the queued prompt look undelivered, so an id that is no longer
    /// active is ignored.
    pub async fn interrupt_if(&self, session: &str, run: &str) -> Result<bool, Error> {
        self.cancel_if_with(session, run, "operator").await
    }

    async fn cancel_if_with(&self, session: &str, run: &str, origin: &str) -> Result<bool, Error> {
        let commands = {
            let actors = self.inner.actors.lock().await;
            actors.get(session).map(|actor| actor.commands.clone())
        };
        let Some(commands) = commands else {
            if self.inner.store.active_run(session).await?.as_deref() != Some(run) {
                return Ok(false);
            }
            self.inner
                .store
                .request_cancel(session, run, origin)
                .await?;
            return Ok(true);
        };
        let (reply, result) = oneshot::channel();
        commands
            .send(Command::CancelIf(run.to_owned(), origin.to_string(), reply))
            .await
            .map_err(|_| Error::Closed)?;
        result.await.map_err(|_| Error::Closed)?
    }

    pub async fn cancel_job(&self, session: &str, id: &str) -> Result<bool, Error> {
        cancel_background(&self.inner, session, id).await
    }

    /// Background jobs this runtime currently owns for a Session.
    ///
    /// `stop_all_jobs` walks the same in-memory set, so a host that has to wait
    /// for a spawned job to become stoppable can read this instead of polling
    /// the durable rows: a job's row is committed before the owning task
    /// registers it here, and this read takes the same lock the registration
    /// does.
    pub async fn owned_jobs(&self, session: &str) -> Vec<String> {
        let jobs = self.inner.jobs.lock().await;
        jobs.iter()
            .filter(|(_, job)| job.session == session)
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Stop every background job this Session owns.
    ///
    /// `cancel_job` takes one id at a time; an operator who wants everything to
    /// stop has no list to walk from the TUI. Returns the ids actually
    /// cancelled, so the caller can report how many and which, rather than a
    /// bare `true` that hides whether anything was running.
    pub async fn stop_all_jobs(&self, session: &str) -> Result<Vec<String>, Error> {
        let mut stopped = Vec::new();
        for id in self.owned_jobs(session).await {
            if cancel_background(&self.inner, session, &id).await? {
                stopped.push(id);
            }
        }
        Ok(stopped)
    }

    pub async fn create_cron(
        &self,
        session: &str,
        name: Option<String>,
        input: crate::cron::Input,
    ) -> Result<Value, Error> {
        create_operator_cron(&self.inner, session, name, input).await
    }

    pub async fn cancel_cron(&self, session: &str, id: &str) -> Result<bool, Error> {
        cancel_cron(&self.inner, session, id).await
    }

    pub async fn edit_cron(
        &self,
        session: &str,
        change: crate::cron::Change,
    ) -> Result<Value, Error> {
        edit_cron(&self.inner, session, change).await
    }

    pub async fn cancel_wakeup(&self, session: &str, id: &str) -> Result<bool, Error> {
        cancel_wakeup(&self.inner, session, id).await
    }

    pub async fn edit_wakeup(
        &self,
        session: &str,
        change: crate::wakeup::Change,
    ) -> Result<Value, Error> {
        edit_wakeup(&self.inner, session, change).await
    }

    /// Start an operator-managed interactive PTY terminal inside a Session's
    /// workspace/worktree. Reuses the engine's confined PTY registry and is
    /// reaped automatically on Session removal or runtime shutdown.
    pub async fn start_operator_terminal(
        &self,
        session: &str,
        argv: Option<Vec<String>>,
        cwd: Option<String>,
        rows: Option<u16>,
        cols: Option<u16>,
    ) -> Result<Value, Error> {
        let Some(location) = self.inner.store.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let workspace = std::path::PathBuf::from(location);
        let argv = argv.filter(|list| !list.is_empty()).unwrap_or_else(|| {
            #[cfg(windows)]
            {
                vec!["powershell.exe".to_string(), "-NoLogo".to_string()]
            }
            #[cfg(not(windows))]
            {
                let shell = std::env::var("SHELL")
                    .ok()
                    .map(|val| val.trim().to_string())
                    .filter(|val| !val.is_empty())
                    .unwrap_or_else(|| "/bin/sh".to_string());
                vec![shell]
            }
        });
        let cwd_rel = cwd
            .map(|val| val.trim().to_string())
            .filter(|val| !val.is_empty())
            .unwrap_or_else(|| ".".to_string());
        let start = crate::terminal::Start::parse(json!({
            "argv": argv,
            "cwd": cwd_rel,
            "rows": rows.unwrap_or(24),
            "cols": cols.unwrap_or(100),
        }))
        .map_err(|err| Error::Invalid(format!("invalid terminal request: {err:?}")))?;
        let resolved_cwd = if start.cwd == "." {
            workspace.clone()
        } else {
            workspace.join(&start.cwd)
        };
        let fallback_runner = std::env::current_exe().ok();
        let runner = self
            .inner
            .tools
            .process_runner()
            .or(fallback_runner.as_deref())
            .ok_or_else(|| Error::Invalid("interactive terminal runner unavailable".into()))?;
        let writable_roots = self.inner.tools.writable_roots().as_ref().clone();
        self.inner
            .terminals
            .start(
                session,
                runner,
                &workspace,
                &resolved_cwd,
                start,
                self.inner.tools.process_network_allowed(),
                self.inner.tools.process_sandbox(),
                writable_roots,
            )
            .await
            .map_err(|err| Error::Invalid(format!("terminal start failed: {err:?}")))
    }

    pub async fn execute_operator_terminal(
        &self,
        session: &str,
        name: &str,
        input: Value,
    ) -> Result<Value, Error> {
        self.inner
            .terminals
            .execute(session, name, input)
            .await
            .map_err(|err| Error::Invalid(format!("terminal {name} failed: {err:?}")))
    }

    pub async fn delivery_proof(&self, session: &str) -> Result<Value, Error> {
        let Some(root) = self.inner.store.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let (ledger, usage, changes) = tokio::join!(
            self.inner.store.delivery_proof_ledger(session),
            self.inner.store.usage_report(session),
            crate::proof::collect_git_changes(std::path::Path::new(&root)),
        );
        let ledger = ledger?;
        let usage = usage.unwrap_or(Value::Null);

        let sandbox_enabled = self.inner.tools.process_sandbox();
        let auto_approve = self
            .inner
            .policy_origin
            .lock()
            .await
            .as_ref()
            .map(|(_, _, auto)| *auto)
            .unwrap_or(false);
        let sandbox = crate::proof::SandboxAttestation {
            enabled: sandbox_enabled,
            backend: crate::proof::sandbox_backend_name(sandbox_enabled).to_string(),
            network_allowed: self.inner.tools.process_network_allowed(),
            mode: ledger.mode.clone(),
            auto_approve,
            safe_autopilot: sandbox_enabled && auto_approve && ledger.mode == "build",
            zero_secret_env: true,
            writable_root: root,
            approvals_count: ledger.approvals_count,
            auto_allowed_count: ledger.auto_allowed_count,
            denied_escalations: ledger.denied_escalations,
        };

        let turns = usage["turns"].as_u64().unwrap_or(0);
        let tool_calls = usage["tools"]["calls"].as_u64().unwrap_or(0);
        let input_tokens = usage["tokens"]["input"].as_u64().unwrap_or(0);
        let output_tokens = usage["tokens"]["output"].as_u64().unwrap_or(0);
        let cache_read_tokens = usage["tokens"]["cache_read"]
            .as_u64()
            .or_else(|| usage["tokens"]["cacheRead"].as_u64())
            .unwrap_or(0);
        let cache_hit_ratio = usage["cacheDiagnostics"]["hitRatio"].as_f64().or_else(|| {
            (input_tokens > 0)
                .then(|| (cache_read_tokens.min(input_tokens) as f64) / (input_tokens as f64))
        });
        let first_cost = usage["cost"]["byCurrency"]
            .as_array()
            .and_then(|arr| arr.first());
        let cost_amount = first_cost.and_then(|c| c["amount"].as_f64()).unwrap_or(0.0);
        let currency = first_cost
            .and_then(|c| c["currency"].as_str())
            .unwrap_or("USD")
            .to_string();

        let efficiency = crate::proof::DeliveryEfficiency {
            turns,
            tool_calls,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_hit_ratio,
            cost_amount,
            currency,
        };

        let proof =
            crate::proof::build_delivery_proof(session, ledger, sandbox, changes, efficiency)?;
        serde_json::to_value(proof).map_err(Error::from)
    }

    pub async fn branch_race_start(
        &self,
        parent_session_id: &str,
        prompt: &str,
        candidates: Vec<crate::race::RaceCandidateSpec>,
        verify_command: Option<String>,
    ) -> Result<Value, Error> {
        if self.inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        let base_prompt = prompt.trim();
        if base_prompt.is_empty() {
            return Err(Error::Invalid("race prompt cannot be empty".into()));
        }
        if candidates.len() < crate::race::MIN_CANDIDATES
            || candidates.len() > crate::race::MAX_CANDIDATES
        {
            return Err(Error::Invalid(format!(
                "branch race requires between {} and {} candidates",
                crate::race::MIN_CANDIDATES,
                crate::race::MAX_CANDIDATES
            )));
        }
        if !self.session_location_matches(parent_session_id).await? {
            return Err(Error::Conflict);
        }

        let Some(parent_root) = self.inner.store.location(parent_session_id).await? else {
            return Err(Error::Invalid("parent Session does not exist".into()));
        };
        let parent_path = std::path::PathBuf::from(&parent_root);
        let checkout = crate::worktree::checkout(&parent_path)?;
        let base_commit = crate::race::git_head_sha(&parent_path).await?;
        let dirty_patch = crate::race::git_capture_dirty_patch(&parent_path)
            .await
            .unwrap_or_default();
        let dirty_patch_propagated = !dirty_patch.is_empty();

        let parent_snap = self.inner.store.snapshot(parent_session_id).await?;
        let shared_prefix_messages = parent_snap["messages"]
            .as_array()
            .map(|items| items.len())
            .unwrap_or(0);
        let parent_title = parent_snap["title"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Race")
            .to_string();

        let race_id = uuid::Uuid::new_v4()
            .to_string()
            .replace('-', "")
            .chars()
            .take(8)
            .collect::<String>();

        let mut launched = Vec::with_capacity(candidates.len());
        let mut created_worktrees: Vec<String> = Vec::new();
        let mut created_sessions: Vec<String> = Vec::new();

        for (index, spec) in candidates.into_iter().enumerate() {
            let fallback_label = format!("branch-{}", index + 1);
            let label = if spec.label.trim().is_empty() {
                format!("Branch {}", (b'A' + index as u8) as char)
            } else {
                spec.label.trim().to_string()
            };
            let slug = crate::race::sanitize_race_slug(&label, &fallback_label);
            let worktree_name = format!("race-{race_id}-{index}-{slug}");
            let branch_name = format!("miao/race-{race_id}-{index}-{slug}");
            let child_session_id = format!(
                "ses_race_{}_{}",
                race_id,
                uuid::Uuid::new_v4()
                    .to_string()
                    .replace('-', "")
                    .chars()
                    .take(12)
                    .collect::<String>()
            );

            let setup: Result<crate::race::RaceCandidate, Error> = async {
                let tree = crate::worktree::create_branch(&checkout, &worktree_name, &branch_name)?;
                created_worktrees.push(worktree_name.clone());

                if !dirty_patch.is_empty() {
                    let _ = crate::race::git_apply_patch_direct(
                        std::path::Path::new(&tree.path),
                        &dirty_patch,
                    )
                    .await;
                }

                self.inner
                    .store
                    .fork(parent_session_id, &child_session_id, None)
                    .await?;
                created_sessions.push(child_session_id.clone());

                self.inner
                    .store
                    .set_session_location(&child_session_id, &tree.path)
                    .await?;
                self.inner
                    .tools
                    .register_session_root(&child_session_id, &tree.path)
                    .await
                    .map_err(|err| {
                        Error::Invalid(format!("could not bind race worktree: {err:?}"))
                    })?;

                let title = format!("[Race · {label}] {parent_title}");
                let _ = self.inner.store.rename(&child_session_id, &title).await;

                let model_label = if let Some(binding) = spec.model.clone() {
                    let display = binding.model.clone();
                    self.select_model(&child_session_id, Some(binding)).await?;
                    Some(display)
                } else {
                    None
                };

                let full_prompt =
                    crate::race::build_candidate_prompt(base_prompt, spec.strategy_hint.as_deref());
                let input = crate::protocol::Input {
                    agent_references: Default::default(),
                    command: None,
                    session_id: child_session_id.clone(),
                    input_id: format!("race_{race_id}_{index}"),
                    prompt: full_prompt,
                    delivery: crate::protocol::Delivery::Steer,
                };
                self.admit_with(input, Vec::new(), true).await?;

                Ok(crate::race::RaceCandidate {
                    session_id: child_session_id.clone(),
                    label,
                    worktree_name: tree.name,
                    worktree_path: tree.path,
                    branch: tree.branch.unwrap_or(branch_name),
                    strategy_hint: spec.strategy_hint,
                    model: model_label,
                })
            }
            .await;

            match setup {
                Ok(candidate) => launched.push(candidate),
                Err(error) => {
                    for sid in &created_sessions {
                        let _ = self.cancel(sid).await;
                        self.inner.tools.unregister_session_root(sid);
                        let _ = self.inner.store.set_archived(sid, true).await;
                    }
                    for name in &created_worktrees {
                        let _ = crate::worktree::remove(&checkout, name);
                    }
                    return Err(error);
                }
            }
        }

        let info = crate::race::RaceInfo {
            race_id,
            parent_session_id: parent_session_id.to_string(),
            base_commit,
            shared_prefix_messages,
            dirty_patch_propagated,
            verify_command: verify_command
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            candidates: launched,
        };
        serde_json::to_value(info).map_err(Error::from)
    }

    pub async fn branch_race_status(
        &self,
        candidates: Vec<crate::race::RaceCandidateRef>,
    ) -> Result<Value, Error> {
        let mut results = Vec::with_capacity(candidates.len());
        for cand in candidates {
            let (snap_res, usage_res, diff_summary) = tokio::join!(
                self.inner.store.snapshot(&cand.session_id),
                self.inner.store.usage_report(&cand.session_id),
                crate::race::git_worktree_diff_summary(std::path::Path::new(&cand.worktree_path)),
            );

            let (state, last_message) = match snap_res {
                Ok(snap) => {
                    let active = snap["active_run"].is_object();
                    let pending_q = snap["pending_questions"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty());
                    let pending_a = snap["pending_approvals"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty());
                    let st = if pending_q || pending_a {
                        "needs_input"
                    } else if active {
                        "running"
                    } else {
                        "idle"
                    };
                    let msg = snap["messages"]
                        .as_array()
                        .and_then(|msgs| {
                            msgs.iter()
                                .rev()
                                .find(|m| m["role"].as_str() == Some("assistant"))
                        })
                        .and_then(|m| m["content"].as_array())
                        .map(|parts| {
                            parts
                                .iter()
                                .filter(|p| p["type"].as_str() == Some("text"))
                                .filter_map(|p| p["text"].as_str())
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default();
                    let trimmed: String = msg.trim().chars().take(280).collect();
                    (st.to_string(), trimmed)
                }
                Err(_) => ("unknown".to_string(), String::new()),
            };

            let (
                turns,
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_hit_ratio,
                cost_amount,
                currency,
            ) = match usage_res {
                Ok(usage) => {
                    let turns = usage["turns"].as_u64().unwrap_or(0);
                    let input_tokens = usage["tokens"]["input"].as_u64().unwrap_or(0);
                    let output_tokens = usage["tokens"]["output"].as_u64().unwrap_or(0);
                    let cache_read_tokens = usage["tokens"]["cache_read"]
                        .as_u64()
                        .or_else(|| usage["tokens"]["cacheRead"].as_u64())
                        .unwrap_or(0);
                    let hit = usage["cacheDiagnostics"]["hitRatio"].as_f64().or_else(|| {
                        (input_tokens > 0).then(|| {
                            (cache_read_tokens.min(input_tokens) as f64) / (input_tokens as f64)
                        })
                    });
                    let first_cost = usage["cost"]["byCurrency"]
                        .as_array()
                        .and_then(|arr| arr.first());
                    let amount = first_cost.and_then(|c| c["amount"].as_f64()).unwrap_or(0.0);
                    let cur = first_cost
                        .and_then(|c| c["currency"].as_str())
                        .unwrap_or("USD")
                        .to_string();
                    (
                        turns,
                        input_tokens,
                        output_tokens,
                        cache_read_tokens,
                        hit,
                        amount,
                        cur,
                    )
                }
                Err(_) => (0, 0, 0, 0, None, 0.0, "USD".to_string()),
            };

            results.push(crate::race::RaceCandidateStatus {
                session_id: cand.session_id,
                label: cand.label,
                worktree_path: cand.worktree_path,
                state,
                turns,
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_hit_ratio,
                cost_amount,
                currency,
                changed_files: diff_summary.changed_files,
                additions: diff_summary.additions,
                deletions: diff_summary.deletions,
                diff_preview: diff_summary.diff_preview,
                last_message,
            });
        }
        Ok(serde_json::json!({ "candidates": results }))
    }

    pub async fn branch_race_verify(
        &self,
        worktree_path: &str,
        command: &str,
        timeout_ms: Option<u64>,
    ) -> Result<Value, Error> {
        let result = crate::race::run_verify_in_worktree(
            std::path::Path::new(worktree_path),
            command,
            timeout_ms,
        )
        .await?;
        serde_json::to_value(result).map_err(Error::from)
    }

    pub async fn branch_race_adopt(
        &self,
        parent_session_id: &str,
        winner_session_id: &str,
        winner_worktree_path: &str,
        cleanup_worktrees: Vec<String>,
        cleanup_sessions: Vec<String>,
    ) -> Result<Value, Error> {
        let Some(parent_root) = self.inner.store.location(parent_session_id).await? else {
            return Err(Error::Invalid("parent Session does not exist".into()));
        };
        let parent_path = std::path::PathBuf::from(&parent_root);
        let checkout = crate::worktree::checkout(&parent_path)?;

        let (patch, applied_files) =
            crate::race::git_capture_worktree_patch(std::path::Path::new(winner_worktree_path))
                .await?;
        crate::race::git_apply_patch(&parent_path, &patch).await?;

        let mut archived_sessions = Vec::new();
        for sid in cleanup_sessions {
            let _ = self.cancel(&sid).await;
            self.inner.tools.unregister_session_root(&sid);
            if self.inner.store.set_archived(&sid, true).await.is_ok() {
                archived_sessions.push(sid);
            }
        }
        let mut cleaned_worktrees = Vec::new();
        for name in cleanup_worktrees {
            if crate::worktree::remove(&checkout, &name).is_ok() {
                cleaned_worktrees.push(name);
            }
        }

        serde_json::to_value(crate::race::RaceAdoptResult {
            parent_session_id: parent_session_id.to_string(),
            winner_session_id: winner_session_id.to_string(),
            applied_files,
            cleaned_worktrees,
            archived_sessions,
        })
        .map_err(Error::from)
    }

    pub async fn branch_race_discard(
        &self,
        parent_session_id: &str,
        cleanup_worktrees: Vec<String>,
        cleanup_sessions: Vec<String>,
    ) -> Result<Value, Error> {
        let Some(parent_root) = self.inner.store.location(parent_session_id).await? else {
            return Err(Error::Invalid("parent Session does not exist".into()));
        };
        let checkout = crate::worktree::checkout(std::path::Path::new(&parent_root))?;

        let mut archived_sessions = Vec::new();
        for sid in cleanup_sessions {
            let _ = self.cancel(&sid).await;
            self.inner.tools.unregister_session_root(&sid);
            if self.inner.store.set_archived(&sid, true).await.is_ok() {
                archived_sessions.push(sid);
            }
        }
        let mut cleaned_worktrees = Vec::new();
        for name in cleanup_worktrees {
            if crate::worktree::remove(&checkout, &name).is_ok() {
                cleaned_worktrees.push(name);
            }
        }

        serde_json::to_value(crate::race::RaceDiscardResult {
            cleaned_worktrees,
            archived_sessions,
        })
        .map_err(Error::from)
    }

    pub async fn shutdown(&self) {
        // Record why every live drain is stopping before the stop token fires:
        // a drain token is a child of `stop`, so a drain can wake and write its
        // own finish before the actor that owns it reaches its stop branch.
        {
            let sessions: Vec<String> = self
                .inner
                .draining
                .lock()
                .map(|draining| draining.iter().cloned().collect())
                .unwrap_or_default();
            let mut origins = self.inner.stop_origins.lock().await;
            for session in sessions {
                origins.insert(session, "shutdown".to_string());
            }
        }
        self.inner.stop.cancel();
        if let Some(heartbeat) = self.inner.heartbeat.lock().await.take() {
            let _ = heartbeat.await;
        }
        if let Some(refresh) = self.inner.permission_refresh.lock().await.take() {
            let _ = refresh.await;
        }
        self.inner.terminals.shutdown().await;
        let actors = std::mem::take(&mut *self.inner.actors.lock().await);
        for (_, actor) in actors {
            let _ = actor.join.await;
        }
        let jobs = std::mem::take(&mut *self.inner.jobs.lock().await);
        for (_, job) in jobs {
            job.cancel.cancel();
            let _ = job.join.await;
        }
        let timers = std::mem::take(&mut *self.inner.timers.lock().await);
        for (_, timer) in timers {
            timer.cancel.cancel();
            let _ = timer.join.await;
        }
        let crons = std::mem::take(&mut *self.inner.crons.lock().await);
        for (_, cron) in crons {
            cron.cancel.cancel();
            let _ = cron.join.await;
        }
        self.inner.tools.shutdown_extensions().await;
    }
}

async fn refuse_shell_queue(
    inner: &Inner,
    session: &str,
    shells: &mut std::collections::VecDeque<crate::session_shell::Invocation>,
) {
    for invocation in std::mem::take(shells) {
        if let Err(error) = inner
            .store
            .refuse_pending_shell(session, &invocation.call_id)
            .await
        {
            inner.progress.send(json!({"session_id":session,"kind":"runtime.error","code":error.code(),"message":error.to_string()}));
        }
    }
}

fn withdraw_product_sources(inner: &Inner, session: &str, notifications: &mut JoinSet<()>) {
    let (bridge, ids) = {
        let product = inner.product.read().unwrap();
        let Some(bridge) = &product.bridge else {
            return;
        };
        (bridge.clone(), bridge.withdraw_session(session))
    };
    if ids.is_empty() {
        return;
    }
    let session = session.to_owned();
    // A stalled host must not hold the interrupt acknowledgement hostage.
    // Source withdrawal, including any in-flight commit, already finished.
    notifications.spawn(async move { bridge.notify_cancellation(&session, &ids).await });
}

/// Name a stop once per run, after its token has been cancelled.
///
/// The first path to reach the journal wins: a shutdown racing an operator's
/// Escape must not relabel a run an operator already stopped, and consuming a
/// remote request must not rewrite its origin. The write trails the token
/// cancel on purpose — a journal write queued ahead of it would hold the stop
/// behind the store writer and let a pending authorization commit win.
async fn note_stop(inner: &Arc<Inner>, session: &str, run: &str, origin: &str) {
    if inner
        .store
        .cancel_requested(session, run, 0)
        .await
        .unwrap_or(false)
    {
        return;
    }
    let _ = inner.store.request_cancel(session, run, origin).await;
}

async fn coordinate(session: String, inner: Arc<Inner>, mut commands: mpsc::Receiver<Command>) {
    let mut tasks = JoinSet::new();
    let mut notifications = JoinSet::new();
    let mut active: Option<CancellationToken> = None;
    let mut wake = None;
    let mut shells = std::collections::VecDeque::<crate::session_shell::Invocation>::new();
    let mut active_shell = None;
    loop {
        if active.is_none() {
            if let Some(invocation) = shells.pop_front() {
                let cancel = inner.stop.child_token();
                active = Some(cancel.clone());
                active_shell = Some(invocation.call_id.clone());
                tasks.spawn(shell::execute(
                    session.clone(),
                    inner.clone(),
                    invocation,
                    cancel,
                ));
            } else if let Some(force) = wake.take() {
                let cancel = inner.stop.child_token();
                active = Some(cancel.clone());
                let (session, inner) = (session.clone(), inner.clone());
                tasks.spawn(boxed_drain(session, inner, force, cancel));
            }
        }
        tokio::select! {
            biased;
            _=inner.stop.cancelled() => {
                if let Some(cancel)=active.take() {
                    // A shutdown interrupts every live drain, so the journal
                    // has to say so. `Runtime::shutdown` seeds the origin before
                    // it cancels `stop`, because a drain can wake and write its
                    // own finish before this branch runs.
                    cancel.cancel();
                }
                while tasks.join_next().await.is_some() {}
                break;
            }
            command=commands.recv() => match command {
                Some(Command::Shell(invocation)) => {
                    if active_shell.as_deref()!=Some(&invocation.call_id) && !shells.iter().any(|item|item.call_id==invocation.call_id) {shells.push_back(invocation);}
                },
                Some(Command::Wake(force)) => wake=Some(wake.unwrap_or(false)||(force && active.is_none())),
                Some(Command::Cancel(origin, reply)) => {
                    // A wake already queued behind this run belongs to input the
                    // operator admitted before stopping it. Escape interrupts the
                    // turn, not the message typed behind it, so the coalesced
                    // wake survives and the successor drain promotes that input.
                    // With nothing queued no wake exists and the Session stays
                    // stopped, which is what a plain interrupt means.
                    if let Some(cancel)=&active {
                        // The token goes ahead of any store I/O: a stop queued
                        // behind the writer would let a pending authorization
                        // commit win. The origin rides memory and the drain
                        // writes it before its own finish event.
                        inner.stop_origins.lock().await.insert(session.clone(), origin);
                        cancel.cancel();
                    }
                    refuse_shell_queue(&inner,&session,&mut shells).await;
                    withdraw_product_sources(&inner,&session,&mut notifications);
                    let result = retire_shared_permission_sources(&inner,&session,None).await.map(|_|active.is_some());
                    let _=reply.send(result);
                }
                Some(Command::CancelIf(expected,origin,reply)) => {
                    // The actor cannot start another drain during this check:
                    // the active token and durable run belong to the same owner.
                    let result = match inner.store.active_run(&session).await {
                        Ok(Some(run)) if run == expected && active.as_ref().is_some_and(|token| !token.is_cancelled()) => {
                            // Same rule as `Cancel`: a coalesced wake is work the
                            // operator already admitted, so it outlives the stop.
                            inner.stop_origins.lock().await.insert(session.clone(), origin);
                            if let Some(token) = &active { token.cancel(); }
                            refuse_shell_queue(&inner,&session,&mut shells).await;
                            withdraw_product_sources(&inner,&session,&mut notifications);
                            retire_shared_permission_sources(&inner,&session,None).await.map(|_|true)
                        }
                        Ok(_) => Ok(false),
                        Err(error) => Err(error),
                    };
                    let _ = reply.send(result);
                },
                Some(Command::Approve(response,persistent,reply))=>{
                    let result=if active.as_ref().is_none_or(|token|token.is_cancelled()){Err(Error::ApprovalResolved)}else if persistent {inner.store.resolve_approval_persistent(&session,response).await.map(|_|())} else {inner.store.resolve_approval(&session,response).await.map(|_|())};
                    let _=reply.send(result);
                },
                None => {
                    // Detach retains the old notification delivery guarantee, and
                    // its drain still owes a terminal event: cancelling it and
                    // then dropping the JoinSet would abort the drain, leaving
                    // the run `running` and the stop unexplained.
                    while !notifications.is_empty() {
                        tokio::select! {
                            _=inner.stop.cancelled() => break,
                            _=notifications.join_next() => {},
                        }
                    }
                    while tasks.join_next().await.is_some() {}
                    break;
                },
            },
            _=notifications.join_next(), if !notifications.is_empty() => {},
            result=tasks.join_next(), if active.is_some() => {
                active=None;
                active_shell=None;
                match result {
                    Some(Ok(Ok(()))) => {},
                    Some(Ok(Err(error))) => { inner.progress.send(json!({"session_id":session,"kind":"runtime.error","code":error.code(),"message":error.to_string()})); },
                    Some(Err(_)) => {
                        // Panics do not become silent hung actors. The durable
                        // active execution is reconciled before another wake.
                        let _=inner.store.recover_session(Some(&session)).await;
                        inner.progress.send(json!({"session_id":session,"kind":"runtime.error","code":"task_panicked"}));
                    }
                    None => {},
                }
            },
        }
    }
}

/// Erase the drain future's type. Delegation lets a drain create another Session
/// (`drain` -> `delegate` -> `wake_session` -> `coordinate` -> `drain`), which is
/// a type cycle if `coordinate` names the opaque `drain` future directly.
fn boxed_drain(
    session: String,
    inner: Arc<Inner>,
    force: bool,
    cancel: CancellationToken,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), Error>> + Send>> {
    Box::pin(async move {
        let affinity = inner.store.cache_affinity(&session).await?;
        let child = inner.store.lineage_parent(&session).await?.is_some();
        crate::copilot::scoped(
            child,
            crate::cache_affinity::scoped_candidate(
                session.clone(),
                affinity,
                drain(session, inner, force, cancel),
            ),
        )
        .await
    })
}

/// How long a drain's Session claim stays valid without renewal.
const SESSION_LEASE_MS: i64 = 30_000;

/// Marks a Session as draining for the timer heartbeat's duration check.
struct DrainingGuard(Arc<Inner>, String);
impl Drop for DrainingGuard {
    fn drop(&mut self) {
        if let Ok(mut draining) = self.0.draining.lock() {
            draining.remove(&self.1);
        }
    }
}

/// Aborts the renewal task when the drain ends, including on an early return.
struct LeaseKeepalive(JoinHandle<()>);
impl Drop for LeaseKeepalive {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Ticks of the renewal loop (250 ms each) between lease renewals.
const LEASE_RENEWAL_TICKS: u32 = 8;
/// Failed renewals tolerated before the drain stops its own work. The claim
/// stays valid for two lease intervals, so a store that cannot answer an UPDATE
/// for a few seconds has not taken the Session away from anybody: ending the
/// turn there turned every ledger stall into a silent interruption.
const LEASE_RENEWAL_PATIENCE: u32 =
    2 * SESSION_LEASE_MS as u32 / (250 * LEASE_RENEWAL_TICKS as u64) as u32;
/// Renewal failures between diagnostics lines during one stall.
const LEASE_RENEWAL_LOG_EVERY: u32 = 10;

/// What a failed renewal means for the turn that is running.
#[derive(Debug, PartialEq, Eq)]
enum Renewal {
    Keep,
    Stop(&'static str),
}

/// A renewal error is only ownership loss when the store says the claim was
/// fenced. Anything else — `store_busy` behind a long write transaction, a disk
/// that stalled — leaves the claim intact, and the drain keeps going: the claim
/// only lapses after two intervals, and the run's own writes (admission, reply,
/// tool result, promotion, finish) are fenced, so a superseded drain is refused
/// there instead. Only a claim held past its own window stops the turn, and it
/// does so with an origin the journal can read back.
fn renew_decision(result: &Result<(), Error>, failures: u32) -> Renewal {
    match result {
        Ok(()) => Renewal::Keep,
        Err(Error::Fenced) => Renewal::Stop("lease_lost"),
        Err(_) if failures >= LEASE_RENEWAL_PATIENCE => Renewal::Stop("lease_unavailable"),
        Err(_) => Renewal::Keep,
    }
}

/// Renew the drain's claim and consume cross-process cancel requests until the
/// turn ends. A superseded owner, or one another window asked to stop, cancels
/// its own work instead of continuing.
async fn keep_lease(
    inner: Arc<Inner>,
    lease: SessionLease,
    run: String,
    cursor: u64,
    cancel: CancellationToken,
) {
    let store = inner.store.clone();
    let mut ticks = 0u32;
    let mut failures = 0u32;
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => {}
        }
        // Another window can only reach this run through the durable request.
        if store
            .cancel_requested(&lease.session, &run, cursor)
            .await
            .unwrap_or(false)
        {
            cancel.cancel();
            return;
        }
        ticks += 1;
        if !ticks.is_multiple_of(LEASE_RENEWAL_TICKS) {
            continue;
        }
        let renewed = store
            .renew_session(&lease, SESSION_LEASE_MS)
            .await
            .map(|_| ());
        failures = if renewed.is_ok() { 0 } else { failures + 1 };
        match renew_decision(&renewed, failures) {
            Renewal::Keep => {
                if let Err(error) = &renewed {
                    if failures == 1 || failures.is_multiple_of(LEASE_RENEWAL_LOG_EVERY) {
                        crate::diagnostics::warn(
                            "lease renewal failed",
                            &[
                                ("session", lease.session.clone()),
                                ("run", run.clone()),
                                ("attempt", failures.to_string()),
                                ("error", error.to_string()),
                            ],
                        );
                    }
                }
            }
            Renewal::Stop(origin) => {
                // The drain writes this into `run.cancel_requested` before its
                // own finish, so a stop the engine decided on is readable.
                inner
                    .stop_origins
                    .lock()
                    .await
                    .insert(lease.session.clone(), origin.to_string());
                cancel.cancel();
                return;
            }
        }
    }
}

async fn drain(
    session: String,
    inner: Arc<Inner>,
    force: bool,
    cancel: CancellationToken,
) -> Result<(), Error> {
    inner.drain_stats.begin();
    let waited = std::time::Instant::now();
    let _slot = tokio::select! {
        _=cancel.cancelled()=>{
            inner.drain_stats.abandon();
            return Ok(());
        }
        permit=inner.slots.clone().acquire_owned()=>{
            inner.drain_stats.settle(waited);
            permit.map_err(|_|Error::Closed)?
        }
    };
    if let Ok(mut draining) = inner.draining.lock() {
        draining.insert(session.clone());
    }
    let _draining = DrainingGuard(inner.clone(), session.clone());
    // A live lease held by another process is a peer mid-drain. Taking the
    // claim would kill its in-flight run mid-tool, so this drain leaves the
    // Session — and its durable inbox — to that owner instead.
    if inner.store.foreign_lease_live(&session).await? {
        return Ok(());
    }
    // Cursor before the claim: a cancel request written in between still counts.
    let cursor = inner.store.latest_seq(&session).await?;
    let lease = inner
        .store
        .claim_session(&session, SESSION_LEASE_MS)
        .await?;
    // The lease is ours now, so a run still marked running belongs to a process
    // that lost it. Reconcile it before opening a new run; otherwise the active
    // run index would reject the start.
    inner.store.recover_session(Some(&session)).await?;
    // Message tail before this drain promotes its inputs: a terminal
    // first-turn provider rejection quarantines exactly what it promoted.
    let history_base = inner.store.max_message_seq(&session).await?;
    let run = uuid::Uuid::new_v4().to_string();
    let promoted = match &inner.shared_permissions {
        Some(binding) => {
            binding
                .start_run_with_inputs_fenced(&session, &run, force, &lease, inner.id.clone())
                .await?
        }
        None => {
            inner
                .store
                .start_run_with_inputs_fenced(&session, &run, force, &lease)
                .await?
        }
    };
    let Some(promoted) = promoted else {
        return Ok(());
    };
    let _keepalive = LeaseKeepalive(tokio::spawn(keep_lease(
        inner.clone(),
        lease.clone(),
        run.clone(),
        cursor,
        cancel.clone(),
    )));
    if inner.started.lock().await.insert(session.clone()) {
        inner
            .store
            .record(
                &session,
                crate::events::Lifecycle::SessionStart.name(),
                json!({"run_id":run}),
            )
            .await?;
        Box::pin(run_hooks(
            &inner,
            &session,
            crate::events::Lifecycle::SessionStart,
            "*",
            cancel.child_token(),
        ))
        .await?;
    }
    record_promotions(&inner, &session, &run, &promoted, &lease).await?;
    // The drain opens by promoting the inputs it is about to answer. Their
    // newest seq is where a Goal's accounting window reopens (see the budget
    // gate), so the owner's message always gets a fresh stretch.
    let promoted_seq = promoted.last().map(|event| event.seq);
    let start = DrainStart {
        history_base,
        promoted_seq,
    };
    let mut tool_dispatched = false;
    let result = Box::pin(execute(
        &session,
        &run,
        &inner,
        cancel.clone(),
        &lease,
        start,
        &mut tool_dispatched,
    ))
    .await;
    let reason = if cancel.is_cancelled() {
        "interrupted"
    } else if result.is_ok() {
        "completed"
    } else {
        "failed"
    };
    // Withdraw before Root cleanup: a concurrent host cannot admit another
    // assertion in the gap between retirement and durable run completion.
    let withdrawn = if inner.shared_permissions.is_some() {
        inner.product.read().unwrap().bridge.clone().map(|bridge| {
            let ids = bridge.withdraw_session(&session);
            (bridge, ids)
        })
    } else {
        None
    };
    retire_shared_permission_sources(&inner, &session, None).await?;
    // A stop the operator asked for left its origin in memory. Write it ahead
    // of the terminal event so a journal reader sees the reason before the
    // finish; a request from another window already wrote its own, and
    // `note_stop` keeps the first origin. Take it either way so a cancel that
    // raced a completed run cannot label the next one.
    let origin = inner.stop_origins.lock().await.remove(&session);
    if reason == "interrupted" {
        if let Some(origin) = origin {
            note_stop(&inner, &session, &run, &origin).await;
        }
    }
    // `reason` stays the coarse lifecycle category (completed/failed/interrupted).
    // Carry the underlying error text with it so a client — and, for a delegated
    // child, the parent waiting on it — can show why the drain failed instead of
    // the bare category.
    let message = match &result {
        Err(error) => Some(error.to_string()),
        Ok(_) => None,
    };
    inner.speculative_compaction.cancel_session(&session);
    inner
        .store
        .finish_run_fenced_with_message(&session, &run, reason, message.as_deref(), &lease)
        .await?;
    let stop = if reason == "failed" {
        crate::events::Lifecycle::StopFailure
    } else {
        crate::events::Lifecycle::Stop
    };
    inner
        .store
        .record(
            &session,
            stop.name(),
            json!({"run_id":run,"reason":reason,"message":message}),
        )
        .await?;
    let _ = Box::pin(run_hooks(
        &inner,
        &session,
        stop,
        "*",
        CancellationToken::new(),
    ))
    .await;
    // An interruption that produced no assistant reply is the one that reads like
    // a dead engine: Escape stops the wait, and the transcript has nothing to show
    // for the turn that was stopped. The live status row exists only while the
    // drain runs, so the journal carries the explanation instead.
    if reason == "interrupted" {
        note_interruption(&inner, &session, &run).await;
    }
    // Until now this failure existed only in the TUI's bounded stderr ring, so
    // a failed drain left nothing behind once the window closed.
    if reason == "failed" {
        crate::diagnostics::error(
            "run failed",
            &[
                ("session", session.to_string()),
                ("run", run.to_string()),
                ("error", message.clone().unwrap_or_default()),
            ],
        );
    }
    // A settled run must not leave the host executing product-tool calls for a
    // parent that is gone: cancel, failure, and clean end each notify every
    // call still pending on the bridge.
    if let Some((bridge, ids)) = withdrawn {
        bridge.notify_cancellation(&session, &ids).await;
    } else {
        let bridge = inner.product.read().unwrap().bridge.clone();
        if let Some(bridge) = bridge {
            bridge.cancel_session(&session).await;
        }
    }
    result
}

/// Explain an interruption the operator cannot see anywhere else.
///
/// Only a run that committed no assistant reply needs one: a run that answered
/// already put its own text in the transcript, and repeating that as a note would
/// be noise. A process shutdown and a removed Session are not turns anyone is
/// waiting on either, so neither writes a note a later window would have to read.
async fn note_interruption(inner: &Arc<Inner>, session: &str, run: &str) {
    if inner.stop.is_cancelled() {
        return;
    }
    let Ok(facts) = inner.store.run_interruption(session, run).await else {
        return;
    };
    if facts.replied {
        return;
    }
    let failed = match &facts.last_failure {
        None => String::new(),
        Some(reason) if facts.attempts > 0 => format!(
            ", after {} failed provider attempt{} (last: {reason})",
            facts.attempts,
            if facts.attempts == 1 { "" } else { "s" }
        ),
        Some(reason) => format!(" (last provider failure: {reason})"),
    };
    let note = format!(
        "Task interrupted: the turn stopped before the model answered{failed}. Nothing new was added here, and nothing is running now; send a message to continue."
    );
    // The note is context for the next turn, so a store that refuses it — a
    // Session removed mid-interrupt — must not fail the run that is closing.
    let _ = inner
        .store
        .inject(session, &format!("interrupted:{run}"), &note, "engine")
        .await;
}

/// Emit one UserPromptSubmit per input promoted into visible history.
async fn record_promotions(
    inner: &Inner,
    session: &str,
    run: &str,
    promoted: &[crate::protocol::Event],
    lease: &SessionLease,
) -> Result<(), Error> {
    for event in promoted {
        let input_id = event.data["input_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        inner
            .store
            .record_fenced(
                session,
                crate::events::Lifecycle::UserPromptSubmit.name(),
                json!({"run_id":run,"input_id":input_id}),
                lease,
            )
            .await?;
        // A blocked loop is a gate, not an off switch: the event that arrives
        // after the block is what re-opens it.
        rearm_blocked_loop(inner, session, run, &input_id).await?;
    }
    Ok(())
}

/// One identity per engine-internal continuation attempt. These wake the
/// Session from the engine's own loops, and one run lives through several
/// activations - the counter restarts with each activation while the store
/// rows survive it, so a shared counter id let two activations race on one
/// identity, and once a pause had cancelled the row the twin's re-admission
/// surfaced as Error::Conflict and failed the whole run. A fresh suffix per
/// attempt makes the race impossible; the monitor deliveries set the same
/// precedent in #3028.
fn continuation_input_id(kind: &str, run: &str, attempt: usize) -> String {
    format!("{kind}:{run}:{attempt}:{}", uuid::Uuid::new_v4())
}

/// Inputs the engine admits on its own behalf. They are loop bookkeeping, so
/// they never re-arm a blocked loop: the pause notice in particular used to
/// wake the Session, restart the same unchanged drain, and emit an endless run
/// of text-only replies (issue #2948).
fn engine_input(input_id: &str) -> bool {
    [
        "goal:",
        "empty:",
        "transport:",
        "verify:",
        "retry-after",
        "loop-paused-",
        "allowance-",
        "deadline-",
        "prompt-budget-",
        "compaction:",
    ]
    .iter()
    .any(|prefix| input_id.starts_with(prefix))
}

/// Whether an arriving input is a background notice rather than the operator
/// speaking. A notice storm must not re-open the same unchanged list forever.
fn notification_input(input_id: &str) -> bool {
    ["monitor:", "watch:", "cron:", "wakeup:", "task:"]
        .iter()
        .any(|prefix| input_id.starts_with(prefix))
}

/// A short, stable key for one todo-list signature, used as the operation id of
/// the state write and of the pause notice so a replayed turn repeats neither.
fn signature_key(signature: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    signature.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// A short, stable key for the text one engine-authored note carries.
///
/// The signature and the round alone do not fix a note: a pause counts the
/// background work still running and a block repeats its stall counters, so the
/// same derived identity could arrive with different text. `Store::inject` and
/// `Store::update_state` reject one identity carrying two payloads as a
/// conflict, and because the pause note is written with `?` that conflict
/// failed the whole drain. Folding the text into the identity keeps both
/// promises: an identical repeat still dedupes, and a changed note is recorded
/// as the new fact it is.
fn content_key(text: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// The durable identity of one loop note: which list it is about, which round,
/// and the text it carries. See `content_key` for why the text is part of it.
fn note_identity(kind: &str, signature: &str, round: u64, text: &str) -> String {
    format!(
        "{kind}-{}-{round}-{}",
        signature_key(signature),
        content_key(text)
    )
}

/// The live no-progress block for exactly this todo list, if nothing re-armed
/// it since. A changed list carries a different signature and releases the gate
/// on its own, which is how a finished dependency resumes the work.
async fn live_loop_block(
    inner: &Inner,
    session: &str,
    signature: &str,
) -> Result<Option<(u64, u64)>, Error> {
    let Some(blocked) = inner.store.latest_event(session, "loop.blocked").await? else {
        return Ok(None);
    };
    if blocked.data["signature"].as_str() != Some(signature) {
        return Ok(None);
    }
    if let Some(armed) = inner.store.latest_event(session, "loop.armed").await? {
        if armed.seq > blocked.seq {
            return Ok(None);
        }
    }
    Ok(Some((
        blocked.seq,
        blocked.data["round"].as_u64().unwrap_or(0),
    )))
}

/// Re-open a blocked loop when a real event arrives and record why. The loop
/// then resumes on its own; nothing is lost, because the todo list and the goal
/// stay durable across the block.
async fn rearm_blocked_loop(
    inner: &Inner,
    session: &str,
    run: &str,
    input_id: &str,
) -> Result<(), Error> {
    if engine_input(input_id) {
        return Ok(());
    }
    let state = inner.store.state(session).await?;
    let signature = serde_json::to_string(&state["todos"]["value"]["todos"])?;
    let Some((_, round)) = live_loop_block(inner, session, &signature).await? else {
        return Ok(());
    };
    let operator = !notification_input(input_id);
    // Past the second round on the same unchanged list, only the operator or a
    // changed list resumes it: a notice storm would otherwise restart the same
    // two continuations every few seconds.
    if !operator && round >= 2 {
        return Ok(());
    }
    inner
        .store
        .record(
            session,
            "loop.armed",
            json!({"run_id":run,"input_id":input_id,"round":round,"signature":signature}),
        )
        .await?;
    // Clear only the block the engine wrote itself; a block the operator set
    // their own off switch stays.
    let goal = &state["goal"]["value"];
    if goal["status"] == "blocked"
        && goal["evidence"]
            .as_str()
            .is_some_and(|text| text.starts_with("loop: "))
    {
        let mut next = goal.clone();
        next["status"] = json!("active");
        next["evidence"] = json!(format!(
            "loop: resumed automatically by an arriving {}.",
            if operator {
                "operator message"
            } else {
                "background notification"
            }
        ));
        let write = note_identity("loop-armed", &signature, round, &next.to_string());
        if let Ok(mutation) = crate::state::Mutation::parse("goal", next) {
            inner.store.update_state(session, &write, mutation).await?;
        }
    }
    Ok(())
}

/// The transport-level outcome of the request that just failed, read back from
/// the durable `provider.request.result` fact, so the failure record carries
/// the provider's own error body instead of a bare status. Absent for
/// in-process providers that never cross HTTP.
async fn provider_failure_detail(
    store: &Store,
    session: &str,
    run: &str,
    step: u64,
) -> Option<Value> {
    let event = store
        .latest_event(session, "provider.request.result")
        .await
        .ok()??;
    if event.data["run_id"].as_str() != Some(run) || event.data["step"].as_u64() != Some(step) {
        return None;
    }
    let status = event.data["http_status"].as_u64()?;
    if status < 400 {
        return None;
    }
    let mut detail = json!({"http_status": status});
    if let Some(body) = event.data["response_body"].as_str() {
        if !body.is_empty() {
            let mut body = body.to_owned();
            if body.len() > 2000 {
                let mut cut = 2000;
                while !body.is_char_boundary(cut) {
                    cut -= 1;
                }
                body.truncate(cut);
            }
            detail["response_body"] = json!(body);
        }
    }
    Some(detail)
}

/// The provider's own error words for the failure line, parsed from the
/// recorded response body (for example `{"error":{"code":"1210",
/// "message":"图片输入格式/解析错误"}}`). Non-JSON bodies stay unparsed.
fn provider_error_text(detail: &Value) -> Option<String> {
    let body = detail["response_body"].as_str()?;
    let parsed: Value = serde_json::from_str(body).ok()?;
    let message = parsed["error"]["message"].as_str()?;
    match parsed["error"]["code"].as_str() {
        Some(code) => Some(format!("{message} (code {code})")),
        None => Some(message.to_owned()),
    }
}

fn state_selected(state: &Value) -> Result<Value, Error> {
    Ok(
        json!({"status":"selected","todos_revision":state["todos"]["revision"],"goal_revision":state["goal"]["revision"],"plan_revision":state["plan"]["revision"],"fingerprint":crate::permission::digest(&serde_json::to_vec(state)?)}),
    )
}

/// What the drain settled before the loop: the message tail a first-turn
/// rejection attributes to, and the newest input promotion whose Goal window
/// reopens at the first budget boundary.
#[derive(Clone, Copy)]
struct DrainStart {
    history_base: u64,
    promoted_seq: Option<u64>,
}

async fn execute(
    session: &str,
    run: &str,
    inner: &Arc<Inner>,
    cancel: CancellationToken,
    lease: &SessionLease,
    start: DrainStart,
    tool_dispatched: &mut bool,
) -> Result<(), Error> {
    let history_base = start.history_base;
    let mut step = 0;
    let mut allowance = inner.policy().max_provider_turns();
    // What this prompt has been billed: the sum of the input and output tokens
    // the provider reported over its turns, and how many turns carried them. It
    // is a billing tally and not context occupancy (#2870), and it is per prompt
    // — the same external admission that refills the turn allowance resets it.
    let mut billed_tokens_spent = 0u64;
    let mut billed_turns = 0u64;
    let mut reset_allowance = true;
    let mut input_corrections = 0;
    // Schema rejections the model is self-correcting (prepare refused the call
    // without executing it). Budgeted together with `input_corrections`, so a
    // model stuck resending an invalid call pauses the drain instead of
    // looping red failures until the turn allowance runs out.
    let mut schema_corrections = 0;
    let mut transport_continuations = 0;
    // Context refusals recovered inside this drain. The window is learned from the
    // refusal itself, so one retry re-assembles a bounded request; a second one
    // means the history cannot be bounded (a single message larger than the window)
    // and the failure has to surface instead of looping.
    let mut overflow_recoveries = 0;
    // Consecutive provider turns that produced neither text nor tool calls.
    let mut empty_completions = 0;
    // Corrections spent on replies that claim the context window is exhausted
    // while the engine's own occupancy says otherwise. Per drain, like the
    // other leashes; a fresh operator input starts a fresh leash.
    let mut context_claim_corrections = 0u32;
    // Consecutive failed completion checks for the configured verification.
    let mut verification_failures = 0;
    // Independent verify-role reviews spent on this run. The role is opt-in
    // and a review costs a provider call, so one review per run is the bound.
    let mut model_verifications = 0u32;
    // One continuation, then a classified stop: an active goal forbids a
    // text-only end, but a model that will not deliver must park visibly
    // instead of being re-prompted forever.
    let mut goal_open_continuations = 0;
    let mut repeats = HashMap::<String, u32>::new();
    // Whether this turn executed a tool call it had not already made. Writing
    // the checklist is bookkeeping, not work: both stale-list bounds below use
    // this as the progress signal, so a long implementation step or a wait on
    // an external process is not mistaken for drift while a loop that rewrites
    // its own list words still is.
    let mut turn_new_calls = false;
    // Count of calls refused because their input already spent
    // MAX_IDENTICAL_TOOL_CALLS, cleared with `repeats` when an external prompt
    // arrives.
    let mut refusals = HashMap::<String, u32>::new();
    // Signatures whose bound exhaustion already fired loop.detected, so a
    // signature is reported once instead of on every refused call.
    let mut loop_reported = HashSet::<String>::new();
    // A moved product-tool reply ends the run at its boundary; set only by
    // the bridge arm, checked after each provider turn's tool batch.
    let mut moved = false;
    let mut verification_scope = crate::verification::Scope::default();
    let mut internal_inputs = HashSet::new();
    let mut goal_iterations = 0;
    let mut goal_stalls = 0;
    // Continuation turns that left the todo list's *meaning* where it was and
    // executed no call it had not already made, whatever prose the turn
    // rewrote. See `MAX_FLAT_CONTINUATIONS`.
    let mut goal_flat = 0usize;
    let mut goal_flat_signature: Option<String> = None;
    let mut goal_polls = 0u32;
    let mut goal_last: Option<std::time::Instant> = None;
    let mut goal_signature = None;
    // When the todo list first stopped changing, so a pause can say how long the
    // loop actually waited instead of only that it gave up.
    let mut goal_stalled_since: Option<std::time::Instant> = None;
    // A Session forked by `task` is a leaf: its lineage is fixed before the
    // run starts, so one lookup answers every turn.
    let delegated = is_delegated_child(inner, session).await?;
    // The boundary recorded at delegation time governs this child: an explicit
    // grant beats the environment, and the denied tools narrow the surface.
    let boundary = if delegated {
        inner
            .store
            .latest_event(session, "delegation.boundary")
            .await?
            .map(|event| crate::subagent::Boundary::from_event(&event.data))
    } else {
        None
    };
    let deny: &[String] = boundary
        .as_ref()
        .map(|boundary| boundary.deny_tools.as_slice())
        .unwrap_or(&[]);
    // Nobody can tell a delegated child to continue, so a host that sets no
    // cutoff leaves it able to run forever. Bound it here rather than in the
    // policy, so the operator's own Session keeps its uncut allowance.
    let delegated_turns = boundary
        .as_ref()
        .and_then(|boundary| boundary.max_turns)
        .or_else(|| delegated.then(crate::subagent::turn_limit).flatten());
    let delegated_deadline = boundary
        .as_ref()
        .and_then(|boundary| boundary.wallclock_ms)
        .map(|ms| std::time::Instant::now() + std::time::Duration::from_millis(ms))
        .or_else(|| {
            delegated
                .then(crate::subagent::time_limit)
                .flatten()
                .map(|limit| std::time::Instant::now() + limit)
        });
    // COST-02: the Session's and the active Goal's budgets, each with its own
    // accounting window, and the scope/axis pairs already warned about so a
    // warning is one fact in the transcript instead of a line every turn. VAL-04
    // ablates the gate and the Goal window separately: an arm that removes
    // `goal_budget` still charges the Session's own declaration.
    let goal_budget = inner.optimization(crate::optimization::Mechanism::GoalBudget);
    let cost_stop = inner.optimization(crate::optimization::Mechanism::CostStop);
    let mut budgets = Budgets::read(inner, session, goal_budget).await?;
    let mut budget_warned = HashSet::new();
    // Earliest not-yet-consumed external promotion in this drain: the drain's
    // own inputs first, then any steer that arrived while a turn ran.
    let mut promoted_seq = start.promoted_seq;
    // Todo debt: count provider turns against the last `todos` revision so a
    // long stretch of tool calls cannot leave the persisted checklist silently
    // behind the work. The existing no-progress guard only watches text-only
    // turns, which is why a busy turn never noticed its own stale list.
    let mut ledger_turns: std::collections::HashMap<String, (u64, u64)> =
        std::collections::HashMap::new();
    // The bound a trimmed request imposed, as (window, tokens). See the
    // request-assembly gate: the count a provider reports is of the trimmed
    // request, so it cannot be the only evidence once a trim happened. The trim
    // outlives the drain that made it — the next drain rebuilds the same
    // durable history — so the proof is read back until a compaction replaces
    // that history.
    let mut request_cap: Option<(u64, u64)> = inner.store.latest_trim_bound(session).await?;
    loop {
        let assembly_started = std::time::Instant::now();
        if cancel.is_cancelled() {
            return Ok(());
        }
        // COST-02: a budget is a premise of the turn about to be requested, so
        // it is evaluated here, at the boundary where nothing is half-applied.
        // VAL-04 ablates the gate as a whole: with `cost_stop` removed the same
        // declarations are still recorded, but no turn is warned or stopped.
        if cost_stop {
            // Refresh unconditionally: a Goal recorded mid-drain is a fact of
            // the next boundary whether or not one existed when the drain
            // opened. Reading only a non-empty set let a Goal the model
            // declared itself go unenforced for the rest of the drain.
            budgets.refresh(inner, session, goal_budget).await?;
            // A human instruction starts a new stretch of work, so a Goal
            // budget stated for the previous one cannot veto it. The Session's
            // budget is the operator's and stays in force.
            if let Some(seq) = promoted_seq.take() {
                budgets
                    .reopen_goal(inner, session, goal_budget, seq)
                    .await?;
            }
            if !budget_gate(inner, session, run, &budgets, &mut budget_warned).await? {
                return Ok(());
            }
        }
        if delegated_deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline) {
            inner
                .store
                .inject(
                    session,
                    &format!("deadline-{run}"),
                    crate::subagent::TIME_BOUND_NOTE,
                    "engine",
                )
                .await?;
            return Ok(());
        }
        loop {
            command::prepare_pending(inner, session, run, lease, cancel.clone()).await?;
            if cancel.is_cancelled() {
                return Ok(());
            }
            let promoted = inner.store.promote_fenced(session, false, lease).await?;
            if promoted.is_empty() {
                break;
            }
            promoted_seq = promoted.last().map(|event| event.seq);
            record_promotions(inner, session, run, &promoted, lease).await?;
            reset_allowance = true;
        }
        // A host-resolved agent (ADR-0017) applies at this boundary: its pinned
        // model only while the Session has no explicit selection of its own.
        // Timers and explicit wakeups may drain older admitted inputs too.
        let agent = match (inner.store.agent(session).await?, &inner.default_agent) {
            (None, Some(default)) => {
                inner
                    .store
                    .ensure_default_agent(session, default.clone())
                    .await?;
                inner.store.agent(session).await?
            }
            (agent, _) => agent,
        };
        let manifest = agent.as_ref().map(|(manifest, _)| manifest);
        let policy = inner.policy().for_agent(manifest)?;
        // A newly promoted external input gets the selected agent's whole
        // allowance, even if that input also switched agents. Internal loop
        // continuations never reset it.
        if reset_allowance {
            billed_tokens_spent = 0;
            billed_turns = 0;
        }
        allowance = if reset_allowance {
            policy.max_provider_turns()
        } else {
            match (allowance, policy.max_provider_turns()) {
                (Some(remaining), Some(limit)) => Some(remaining.min(limit)),
                (remaining, None) => remaining,
                (None, limit) => limit,
            }
        };
        // An explicit host limit stays authoritative; only a limit the host
        // never set is filled for a delegated child.
        if let (None, Some(turns)) = (allowance, delegated_turns) {
            allowance = Some(turns);
        }
        // The delegation's recorded boundary is the child's own grant: an
        // explicit budget caps whatever the policy left, so a child can
        // never hold more turns than its delegator granted it.
        if let Some(turns) = boundary.as_ref().and_then(|boundary| boundary.max_turns) {
            allowance = Some(turns.min(allowance.unwrap_or(u32::MAX)));
        }
        reset_allowance = false;
        // The provider-billed token allowance an agent manifest may state is
        // advisory and per prompt: at the wrap-up share the model is asked to
        // close the turn, and once spent the request goes text-only so the run
        // pauses with a summary instead of stopping mid-operation.
        //
        // This tally is billing, not context occupancy (#2870): `billed_tokens`
        // sums input and output over every provider turn of the prompt, so a long
        // orchestration run crosses a modest allowance while its window is nearly
        // empty. Every note and pause below names the measurement and prints the
        // window's own figures beside it, which the context trigger already
        // computes for the compaction decision.
        let billed_allowance = manifest.and_then(|manifest| manifest.budget);
        let billed_allowance_spent =
            billed_allowance.is_some_and(|allowance| billed_tokens_spent >= allowance);
        let billed_allowance_near = !billed_allowance_spent
            && billed_allowance
                .is_some_and(|allowance| billed_tokens_spent >= allowance.saturating_mul(8) / 10);

        if allowance == Some(0) {
            // Exhausting the allowance pauses the drain; it is not a provider
            // failure. End the run cleanly and leave a visible history fact so
            // the transcript explains the pause. The next promoted input
            // resets the allowance and continues.
            inner
                .store
                .inject(
                    session,
                    &format!("allowance-{run}"),
                    if delegated {
                        crate::subagent::TURN_BOUND_NOTE
                    } else {
                        "Reached the provider turn allowance for this prompt. Send a message to continue."
                    },
                    "engine",
                )
                .await?;
            return Ok(());
        }
        if let Some(remaining) = &mut allowance {
            *remaining -= 1;
        }
        // The turn that spends the last allowed provider turn still runs, but
        // only to close the prompt: the tool surface is withheld and the
        // request carries the TS runner's step wrap-up, so the transcript ends
        // with a summary instead of stopping mid-operation. Internal
        // continuations are withheld for the same reason.
        let final_turn = allowance == Some(0) && !billed_allowance_spent;
        let text_only = billed_allowance_spent || final_turn;
        let binding = match (inner.store.model_selection(session).await?, agent.as_ref()) {
            (Some(selection), _) => Some(selection),
            (None, Some((manifest, _))) => manifest.model.clone(),
            (None, None) => None,
        };
        let account = inner.store.account_selection(session).await?;
        let binding = match account.as_ref() {
            Some(account) => crate::session_account::resolve(
                &inner.provider(),
                binding.as_ref(),
                account.credential_id.as_deref(),
            )?,
            None => binding,
        };
        let selected_provider = crate::session_model::select(&inner.provider(), binding.as_ref())?;
        let provider = match manifest.and_then(|agent| agent.request.as_ref()) {
            Some(request) => selected_provider
                .with_request_options(request.clone())
                .map_err(|error| Error::Invalid(error.to_string()))?,
            None => selected_provider,
        };
        // Preparing the advertised tool surface depends only on the tools,
        // policy, agent and delegation, never on instruction discovery. Left
        // where it was, it ran twice per turn (once for the disclosure digest,
        // once for the request) and after every context read. Preparing it on
        // the blocking pool lets it overlap with those reads, and both the
        // digest and the request then use the same surface.
        let prepared_surface = {
            let tools = inner.tools.clone();
            let agent = agent.clone();
            let policy = policy.clone();
            let deny = deny.to_vec();
            tokio::task::spawn_blocking(move || {
                agent_tools(&tools, agent.as_ref(), &policy, delegated, &deny)
            })
        };
        let (observed, paths) = inner
            .store
            .instruction_reads(session, inner.tools.location())
            .await?;
        let reads = match crate::context::read_sources(
            &inner.tools,
            &observed,
            &paths,
            cancel.child_token(),
        )
        .await
        {
            Ok(reads) => reads,
            Err(ToolError::Interrupted) => return Ok(()),
            Err(error) => {
                return Err(Error::Invalid(format!(
                    "instruction discovery failed: {error}"
                )));
            }
        };
        let mode = match agent.as_ref().and_then(|(manifest, _)| manifest.mode) {
            Some(mode) => mode,
            None => inner.store.mode(session).await?,
        };
        let plan = mode == crate::protocol::CollaborationMode::Plan;
        // The collaboration fragment and the agent's own instructions are
        // appended after budget-aware assembly, so the tail is built first and
        // declared to the assembly as reserved space.
        let mut tail = String::new();
        if plan {
            tail.push_str("\n\n<collaboration-mode mode=\"plan\">\nYou are in plan mode: investigate and propose a plan. Do not modify files, run commands, or start background work; those capabilities are denied.\n</collaboration-mode>");
        }
        if let Some((manifest, _)) = &agent {
            if let Some(instructions) = manifest
                .instructions
                .as_deref()
                .filter(|text| !text.trim().is_empty())
            {
                tail.push_str(&format!(
                    "\n\n<agent name=\"{}\">\n{}\n</agent>",
                    manifest.attribute(),
                    instructions
                ));
            }
        }
        // The Session's files may live in a worktree while the engine still
        // serves the checkout. Say which root this turn writes, so the model
        // does not treat the engine's checkout as its own workspace.
        let session_root = inner
            .tools
            .clone()
            .with_read_scope(session)
            .location()
            .to_owned();
        let engine_root = inner.tools.location().to_owned();
        if session_root != engine_root {
            tail.push_str(&format!(
                "\n\n<worktree root=\"{session_root}\">\nThis Session works in its own git worktree on a real branch. Resolve paths against this root and never run git in the checkout it was separated from ({engine_root}); work here, and report the branch and root so the operator can review or merge it.\n</worktree>"
            ));
        }
        let mut bundle = match crate::context::assemble_for_agent(
            &inner.tools,
            &policy,
            cancel.child_token(),
            manifest,
            &reads,
            tail.len(),
        )
        .await
        {
            Ok(bundle) => bundle,
            Err(ToolError::Interrupted) => return Ok(()),
            Err(error) => return Err(Error::Invalid(format!("context assembly failed: {error}"))),
        };
        if cancel.is_cancelled() {
            return Ok(());
        }
        let (fitted, omitted) = crate::context::clamp_tail(
            &tail,
            crate::context::SYSTEM_BUDGET.saturating_sub(bundle.system.len()),
        );
        bundle.system.push_str(&fitted);
        if let Some((manifest, hash)) = &agent {
            let mut entry = json!({"type":"agent","name":manifest.name,"agent_hash":hash});
            if omitted > 0 {
                entry["truncated_bytes"] = json!(omitted);
            }
            bundle.sources.push(entry);
        }
        if !tail.is_empty() || agent.is_some() {
            bundle.fingerprint =
                crate::permission::context_digest(&bundle.system, &bundle.sources)?;
        }
        let system = bundle.system.clone();
        let sources = bundle.sources.clone();
        let context_epoch = inner
            .store
            .select_context_fenced(session, bundle, lease)
            .await?;
        inner
            .store
            .record_instructions_if_changed(
                session,
                json!({"run_id":run,"sources":sources,"location":inner.tools.location()}),
            )
            .await?;
        let (mut history, state) = inner.store.selected_input(session).await?;
        let todos_revision = state["todos"]["revision"].as_u64().unwrap_or(0);
        let ledger = {
            let entry = ledger_turns
                .entry(session.to_string())
                .or_insert((todos_revision, 0));
            if entry.0 == todos_revision {
                entry.1 += 1;
            } else {
                *entry = (todos_revision, 0);
            }
            match crate::state::ledger_nudge(entry.1) {
                Some(nudge) => format!("\n\n{nudge}"),
                None => String::new(),
            }
        };
        crate::session_model::validate_history(&history, binding.as_ref(), provider.identity())?;
        // A loop that survived in the transcript is replaced in this request
        // only: the model imitates its own prior output, so leaving it in the
        // prompt reseeds the same refrain. Durable rows are untouched.
        crate::output_guard::neutralize(&mut history);
        // A conclusion the model already stated is dropped from the copy it
        // reads back, so the echo cannot reseed itself turn after turn. The
        // durable transcript keeps every row.
        crate::output_guard::collapse_repeats(&mut history);
        let state_allowed = policy.evaluate(
            "session_state",
            "@session/state/session_state",
            crate::permission::Access::Read,
        ) == Decision::Allow;
        let state_selection = if state_allowed {
            if state["todos"].is_null() && state["goal"].is_null() && state["plan"].is_null() {
                state_selected(&state)?
            } else {
                let ready = crate::state::runnable_state(&state)?;
                let text = format!(
                    "<session-state>\n{}\n</session-state>\nRunnable tasks (all prerequisites completed): {}. Waiting jobs block only their dependents; continue independent runnable work. Current durable progress tracking; recorded evidence is a claim, not independent verification. Follow the latest user request.{}",
                    serde_json::to_string(&state)?,
                    serde_json::to_string(&ready)?,
                    ledger
                );
                // The note is optional context, so an input already near the
                // request budget is sent without it. Refusing the turn left a
                // Session with todos or a goal unable to run at all once its
                // history reached the budget, and retrying only re-sent the
                // same oversized request.
                if serde_json::to_vec(&history)?.len() + text.len() > 2 * 1024 * 1024 {
                    json!({"status":"skipped","reason":"input_budget"})
                } else {
                    history.insert(
                        0,
                        crate::protocol::Message {
                            role: "user".into(),
                            content: json!([{"type":"text","text":text}]),
                            checkpoint: None,
                            recorded_at_ms: None,
                        },
                    );
                    state_selected(&state)?
                }
            }
        } else {
            json!({"status":"skipped","reason":"state_read_policy"})
        };
        // Gate ④ of automatic context management: elide oversized tool output
        // from the outgoing request only. Stored history is untouched, and the
        // knob rides the same `--context-limits` configuration that enables
        // compaction, so an unconfigured runtime sends exactly what it did
        // before. VAL-04 keeps the knob's configuration untouched and removes
        // the elision itself, which is what an arm measuring request size
        // against stored recall needs.
        if let Some(limits) = &*inner.context.lock().await {
            if let Some(budget) = limits
                .prune_chars
                .filter(|_| inner.optimization(crate::optimization::Mechanism::ToolOutputBudget))
            {
                let stats = crate::context_trigger::prune_history_with_stats(
                    &mut history,
                    budget,
                    limits.protect_turns,
                    limits.prune_total_chars,
                );
                if stats.payloads > 0 {
                    let saved = stats.before_bytes - stats.after_bytes;
                    inner.store.record_fenced(session, "context.pruned", json!({
                        "run_id": run, "step": step, "context_epoch": context_epoch,
                        "reason": "tool_output_budget", "scope": "tool_result_payloads",
                        "unit": "utf8_bytes", "payloads": stats.payloads, "messages": stats.messages,
                        "before_bytes": stats.before_bytes, "after_bytes": stats.after_bytes,
                        "saved_bytes": saved,
                    }), lease).await?;
                    inner.progress.send(json!({
                        "session_id": session, "run_id": run, "step": step,
                        "kind": "context.pruned", "payloads": stats.payloads, "characters": saved,
                        "unit": "utf8_bytes", "before_bytes": stats.before_bytes,
                        "after_bytes": stats.after_bytes, "saved_bytes": saved,
                    }));
                }
            }
        }
        // The last-resort bound. Compaction above is the planned shrink and needs a
        // summarizer the endpoint will answer; when that is unavailable — no
        // configured window for this Session's model, or a summarizer the provider
        // keeps refusing — the history grows past the window and every request is
        // refused, so the Session can no longer be continued at all. Bounding one
        // request keeps the newest work and the operator's prompt; the durable
        // transcript is untouched, exactly as with tool-output pruning.
        //
        // It only fires on evidence that the request does not fit: the provider's
        // own count for the previous request plus what was appended since, or — when
        // no count exists yet — a window the endpoint stated when it refused this
        // history. Guessing from a local estimate alone would shorten Sessions that
        // are nowhere near their window, since the estimate deliberately over-counts.
        // The same effective window the compaction trigger plans against -
        // operator override, then the Session model's declared capacity, then
        // a refusal-learned window - so bounding and compaction cannot
        // disagree about what fits.
        // Usage events attribute spend to the same served identity: a Session
        // on the engine's default model lands in the per-model rollups
        // instead of a null bucket.
        let model = served_model(binding.as_ref(), provider.identity());
        let (declared, output_forwarded) = {
            let limits = inner.route_limits.lock().await;
            let model = model.as_deref().unwrap_or_default();
            (limits.limit_for(model), limits.output_forwarded_for(model))
        };
        // An endpoint that receives a per-turn output cap counts input + that
        // cap against the window, so the input budget is the window minus the
        // declared output capacity (#2926 family). A provider that never
        // receives the cap only reserves its own completion default. The flag
        // below carries which of the two this route is, and `effective_limits`
        // owns the reduction so bounding and compaction cannot disagree about
        // what fits. A window of zero states nothing and falls through to the
        // next source.
        let configured = inner
            .context
            .lock()
            .await
            .clone()
            .filter(|limits| limits.window > 0);
        let refused_before = refusal_evidence(
            configured.is_some(),
            declared
                .and_then(|limit| limit.context)
                .filter(|window| *window > 0),
            inner.refused_window_for(model.as_deref()).await,
        );
        let learned = inner.learned_limits(model.as_deref()).await;
        // Window and occupancy: the usage events and the pause note read these, so
        // they stay even though nothing announces the level any more.
        let mut pressure = None;
        // The window itself does not depend on an anchor: a pass may leave no
        // measured occupancy for a turn, and the client still has to know which
        // ceiling that turn ran against.
        let mut context_window = None;
        // Set when a request had to be bounded and the operator configured no
        // pruning: (payload chars, total chars, protected turns).
        let mut prune = None;
        // The token count at which the compaction trigger would run. A pause that
        // spends a billing allowance prints it beside the window's own figures, so
        // that tally cannot be read as context occupancy (#2870).
        let mut compaction_threshold = None;
        let turn_limits = effective_limits(configured, declared, learned, output_forwarded);
        let bound = match turn_limits.clone() {
            Some(limits) => {
                let counted = match inner.store.context_anchor(session).await? {
                    Some((counted, through)) => {
                        let (_, pending_chars) =
                            inner.store.pending_context(session, through).await?;
                        Some(
                            counted.saturating_add(crate::context_trigger::estimate_tokens(
                                pending_chars as usize,
                            )),
                        )
                    }
                    None => None,
                };
                pressure = counted.map(|counted| (limits.window, counted));
                context_window = Some(limits.window);
                compaction_threshold = Some(limits.budget().threshold()).filter(|at| *at > 0);
                prune = limits.prune_chars.is_none().then_some((
                    crate::context_trigger::DEFAULT_PRUNE_CHARS,
                    crate::context_trigger::DEFAULT_PRUNE_TOTAL_CHARS,
                    limits.protect_turns,
                ));
                // A trim is not a one-off. It bounds the request this step
                // sends, but the durable history it hid is rebuilt for the next
                // step, and the provider's count of that trimmed request then
                // says the history fits — so step 1 went out at 9.2 MB against
                // a 95 KB window and was refused. Keeping the bound for the
                // rest of the drain is what makes every step fit; a settled
                // compaction clears it, because then the history itself shrank.
                let fresh = bound_budget(
                    limits.window,
                    limits.headroom,
                    refused_before,
                    counted,
                    inner.summarizer_unavailable(session).await,
                    limits.budget().threshold(),
                );
                let bound = step_bound(request_cap, limits.window, fresh);
                request_cap = bound;
                bound
            }
            None => None,
        };
        if let Some((window, target)) = bound {
            // Elide old tool output first: it is the cheapest way back under the
            // window, and a request that did not fit is the only place this
            // runs, so a fitting Session keeps its cache prefix intact.
            if let Some((chars, total, protect)) = prune {
                let pruned = crate::context_trigger::prune_history_with_stats(
                    &mut history,
                    chars,
                    protect,
                    Some(total),
                );
                if pruned.payloads > 0 {
                    inner
                        .store
                        .record_fenced(
                            session,
                            "context.pruned",
                            json!({
                                "run_id": run, "step": step, "context_epoch": context_epoch,
                                "reason": "request_window", "payloads": pruned.payloads,
                                "before_bytes": pruned.before_bytes,
                                "after_bytes": pruned.after_bytes,
                            }),
                            lease,
                        )
                        .await?;
                }
            }
            let stats = crate::context_trigger::trim_history_to_fit(&mut history, target);
            if stats.messages > 0 {
                let saved = stats.before_bytes.saturating_sub(stats.after_bytes);
                inner
                    .store
                    .record_fenced(
                        session,
                        "context.trimmed",
                        json!({
                            "run_id": run, "step": step, "context_epoch": context_epoch,
                            "reason": "request_window", "window": window, "budget": target,
                            "messages": stats.messages,
                            "before_bytes": stats.before_bytes, "after_bytes": stats.after_bytes,
                            "saved_bytes": saved,
                        }),
                        lease,
                    )
                    .await?;
                inner.progress.send(json!({
                    "session_id": session, "run_id": run, "step": step,
                    "kind": "context.trimmed", "messages": stats.messages,
                    "window": window, "budget": target, "saved_bytes": saved,
                }));
                // The request did not fit, so the durable history is what has
                // to shrink. The boundary trigger cannot see that: it compares
                // the provider's count of the *trimmed* request with the window
                // and reports `under_threshold`, which is how a Session sat at
                // 100% while every step re-trimmed the same 9 MB. Asking here
                // is idempotent while a pass is pending.
                let _ = inner
                    .store
                    .request_compaction(session, crate::protocol::CompactScope::default())
                    .await;
            }
        }
        // The disclosed tool surface as one hash. Recorded next to the policy
        // revision so the cache rules read as observations, not assumptions:
        // a policy bump that leaves this digest unchanged did not churn the
        // prefix, and any surface change (catalogue growth on a small server,
        // an allow-listed alias leaving) shows up here before the model sees it.
        let surface = prepared_surface
            .await
            .map_err(|error| Error::Invalid(format!("tool surface preparation failed: {error}")))?;
        let disclosure_digest = crate::permission::digest(&serde_json::to_vec(&json!({"tools": surface.iter().map(|tool| (&tool.name, &tool.input_schema)).collect::<Vec<_>>()})).expect("tool surface serializes"));
        let started = inner
            .store
            .record(
                session,
                "provider.started",
                json!({"run_id":run,"step":step,"context_epoch":context_epoch,"policy_revision":policy.revision(),"disclosure_digest":disclosure_digest,"state_selection":state_selection,"identity":provider.identity().map(|i|json!({"protocol":i.protocol,"model":i.model}))}),
            )
            .await?;
        // Durable history retains null plus the error marker for unavailable
        // arguments. Wire schemas require an object; the paired error result
        // explains this placeholder. It is never used for tool execution.
        for message in &mut history {
            for block in message.content.as_array_mut().into_iter().flatten() {
                if block["type"] == "tool_use"
                    && block["input_error"] == "invalid_json"
                    && block["input"].is_null()
                {
                    block["input"] = json!({});
                    if let Some(block) = block.as_object_mut() {
                        block.remove("input_error");
                    }
                }
            }
        }
        // The first request after a compaction checkpoint carries a restore
        // budget note so the model can re-read its working set (see
        // [`crate::history::restore_note`]). Request-scoped: one note only,
        // and the closing user prompt stays last.
        if inner.restore_pending.lock().await.remove(session) {
            // The compaction may have dropped this session's earlier read
            // deliveries out of the live context, so a stub pointing at one
            // would strand the model: deliver re-reads in full until the
            // file is seen again (TOOL-01 read ledger).
            inner.tools.reset_read_ledger(session);
            let insert_at = match history.last() {
                Some(last) if last.role == "user" => history.len() - 1,
                _ => history.len(),
            };
            history.insert(
                insert_at,
                crate::protocol::Message {
                    role: "user".into(),
                    content: json!([{"type":"text","text":crate::history::restore_note()}]),
                    checkpoint: None,
                    recorded_at_ms: None,
                },
            );
        }
        // Request-only guidance goes after the final tool results, preserving
        // their order and delivery boundary, and ahead of the user's own text, so
        // a turn never ends with a note where the task should be. The system
        // prefix stays unchanged either way.
        if let Some(text) = crate::context::progress_reminder(&history) {
            if let Some(blocks) = history
                .last_mut()
                .and_then(|message| message.content.as_array_mut())
            {
                let index = crate::context::guidance_slot(blocks);
                blocks.insert(index, json!({"type":"text","text":text}));
            }
        }
        let named = inner.store.named_agents(session).await?;
        let mut tools = surface;
        for tool in &mut tools {
            if tool.name == "task" && !named.is_empty() {
                tool.input_schema["properties"]["agent"] = json!({"type":"string","enum":named.iter().map(|agent|&agent.name).collect::<Vec<_>>()});
            }
        }
        // The plugin `tool.definition` family reviews the assembled surface
        // before it reaches the model, the same reverse dispatch the
        // before/after families use around calls.
        let tools = if text_only {
            // A text-only turn withholds the tool surface, so the model can
            // only close with text. Skipping the definition hook is part of the
            // same decision: there is no surface to review.
            Vec::new()
        } else {
            tools
        };
        // Wrap-up guidance rides the request after the durable history as an
        // assistant note, matching the TS runner's message shape.
        if let Some(note) = if billed_allowance_spent {
            Some(crate::history::BUDGET_EXHAUSTED_PROMPT)
        } else if final_turn {
            Some(crate::history::MAX_STEPS_PROMPT)
        } else if billed_allowance_near {
            Some(crate::history::BUDGET_WRAP_UP_NOTE)
        } else {
            // The ordinary request carries no guidance note. Injecting one on
            // every turn changed the request shape the goal loop's fixtures
            // script against and made two continuation tests fail, so the
            // contract belongs to a narrower trigger than "always".
            None
        } {
            history.push(crate::protocol::Message {
                role: "assistant".into(),
                content: json!([{"type":"text","text":note}]),
                checkpoint: None,
                recorded_at_ms: None,
            });
        }
        // Match the TS harness: explicit agent instructions replace the model
        // persona. Family instructions follow the effective wire model on each
        // turn and stay outside the durable baseline/context epoch.
        let system = if manifest.is_some_and(|agent| {
            agent.semantics.as_deref() == Some("product-agent-ordered-v1")
                && agent.instructions.is_none()
        }) {
            let identity = provider.identity();
            let route = binding
                .as_ref()
                .and_then(|binding| binding.route_id.as_deref())
                .and_then(|route| route.split_once('/'));
            let persona = crate::persona::system(
                route.map(|(provider, _)| provider).unwrap_or_default(),
                route.map(|(_, model)| model).unwrap_or_default(),
                identity
                    .as_ref()
                    .map(|identity| identity.model.as_str())
                    .unwrap_or_default(),
            );
            format!("{persona}\n\n{system}")
        } else {
            system
        };
        // Providers that cannot carry PDF parts tell the model to read the
        // attachment with tools; that promise needs the bytes on disk first.
        crate::media::materialize_files(&mut history, std::path::Path::new(inner.tools.location()));
        let request = ModelRequest {
            system,
            messages: history,
            tools,
        };
        let context_composition = crate::context_report::parts(&request);
        let prefix_through = if inner.context.lock().await.is_some() {
            Some(inner.store.max_message_seq(session).await?)
        } else {
            None
        };
        // A transport failure before any streamed output is safe to replay; once
        // output has been emitted it is not. Retry the bounded pre-output case so
        // a transient reset (for example a proxy dropping the stream) does not
        // fail the turn.
        let permissions = permission_profile(inner, &policy).await?;
        let mut produced = false;
        let mut ttft_ms: Option<u64> = None;
        // When this provider step began, so the settle row carries how long it
        // took rather than when it happened.
        let assembly_ms = assembly_started.elapsed().as_millis() as u64;
        let step_started = std::time::Instant::now();
        let mut attempts = 0;
        let mut refusal_replays = 0;
        let transport_budget = crate::provider::Budget::new();
        let reply = loop {
            let (send, mut receive) = mpsc::channel(64);
            let attempt_started = std::time::Instant::now();
            let response = crate::runtime_profile::scoped(
                crate::runtime_profile::Scope {
                    store: inner.store.clone(),
                    session: session.into(),
                    run: run.into(),
                    step,
                    context_epoch,
                    agent: match &agent {
                        Some((manifest, hash)) => json!({
                            "name": manifest.name,
                            "semantics": manifest.semantics,
                            "agentHash": hash,
                            "collaborationMode": if plan { "plan" } else { "build" },
                        }),
                        None => {
                            json!({"name":"native-runtime","semantics":"native-runtime-v1","collaborationMode":if plan {"plan"} else {"build"}})
                        }
                    },
                    permissions: permissions.clone(),
                },
                crate::provider::scoped(
                    transport_budget.clone(),
                    3,
                    provider.stream_accepting_images(request.clone(), send, cancel.child_token()),
                ),
            );
            tokio::pin!(response);
            // A provider that has not produced its first token sends nothing at all:
            // no journal event and no delta, so a client cannot tell a slow model
            // from an engine that died. Announce the wait on the ephemeral progress
            // channel instead. It is not provider output, so it never counts as
            // `produced` and never disarms the pre-output retry.
            let mut waiting = tokio::time::interval(std::time::Duration::from_secs(5));
            waiting.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let outcome = loop {
                tokio::select! {
                    _=cancel.cancelled()=>return Ok(()),
                    reply=&mut response=>break reply,
                    _=waiting.tick(), if !produced => {
                        inner.progress.send(json!({
                            "session_id":session,"run_id":run,"step":step,"kind":"provider.waiting",
                            "attempt":attempts,"elapsed_ms":attempt_started.elapsed().as_millis() as u64,
                        }));
                    },
                    Some(delta)=receive.recv()=>{
                        if delta["kind"] == "provider.retry" {
                            // A retry is a durable product fact that survives replay,
                            // unlike stream deltas, so it is recorded rather than
                            // forwarded on the ephemeral progress channel. It is not
                            // provider output, so it never counts as `produced`.
                            inner.store.record(session,"provider.retry",json!({
                                "run_id":run,"step":step,
                                "attempt":delta["attempt"],"reason":delta["reason"],"status":delta["status"],
                                "cause":delta["cause"],"source":delta["source"],
                                "delay_ms":delta["delay_ms"],"extended_ms":delta["extended_ms"],
                            })).await?;
                        } else if delta["kind"] == "provider.attempt" {
                            // An attempt describes the request, not the answer it may
                            // produce: it travels on the ephemeral progress channel
                            // under its own kind, where an evaluation runner can
                            // observe every attempt. It is not provider output, so it
                            // never counts as `produced` and never disarms the
                            // pre-output transport retry.
                            inner.progress.send(json!({"session_id":session,"run_id":run,"step":step,"kind":"provider.attempt","protocol":delta["protocol"],"attempt":delta["attempt"],"status":delta["status"],"outcome":delta["outcome"],"detail":delta["detail"]}));
                        } else if delta["kind"] == "provider.window" {
                            // A refusal is a durable product fact: it is why the turn
                            // stops instead of retrying, so it is recorded beside the
                            // retries it never became. Like an attempt it is not
                            // provider output, so it neither measures TTFT nor spends
                            // the pre-output transport replay.
                            inner.store.record(session, "provider.window", json!({
                                "run_id":run,"step":step,
                                "attempt":delta["attempt"],"reason":delta["reason"],"status":delta["status"],
                                "cause":delta["cause"],"requested_ms":delta["requested_ms"],
                                "remaining_ms":delta["remaining_ms"],"note":delta["note"],
                            })).await?;
                            inner.progress.send(json!({"session_id":session,"run_id":run,"step":step,"kind":"provider.window","attempt":delta["attempt"],"reason":delta["reason"],"status":delta["status"],"cause":delta["cause"],"requested_ms":delta["requested_ms"],"remaining_ms":delta["remaining_ms"],"note":delta["note"]}));
                        } else {
                            if !produced {
                                ttft_ms = Some(attempt_started.elapsed().as_millis() as u64);
                            }
                            produced |= crate::first_event::semantic_event(delta.get("raw").unwrap_or(&delta));
                            inner.progress.send(json!({"session_id":session,"run_id":run,"step":step,"kind":"provider.delta","anchor_seq":started.seq,"recorded_at_ms":started.recorded_at_ms,"data":delta}));
                        }
                    },
                }
            };
            // Completion can win select while the final frames are still queued.
            // Deliver every queued fact before committing the response or retrying.
            while let Ok(delta) = receive.try_recv() {
                if delta["kind"] == "provider.retry" {
                    inner.store.record(session, "provider.retry", json!({
                        "run_id":run,"step":step,
                        "attempt":delta["attempt"],"reason":delta["reason"],"status":delta["status"],
                        "cause":delta["cause"],"source":delta["source"],
                        "delay_ms":delta["delay_ms"],"extended_ms":delta["extended_ms"],
                    })).await?;
                } else if delta["kind"] == "provider.attempt" {
                    inner.progress.send(json!({"session_id":session,"run_id":run,"step":step,"kind":"provider.attempt","protocol":delta["protocol"],"attempt":delta["attempt"],"status":delta["status"],"outcome":delta["outcome"],"detail":delta["detail"]}));
                } else if delta["kind"] == "provider.window" {
                    inner.store.record(session, "provider.window", json!({
                        "run_id":run,"step":step,
                        "attempt":delta["attempt"],"reason":delta["reason"],"status":delta["status"],
                        "cause":delta["cause"],"requested_ms":delta["requested_ms"],
                        "remaining_ms":delta["remaining_ms"],"note":delta["note"],
                    })).await?;
                    inner.progress.send(json!({"session_id":session,"run_id":run,"step":step,"kind":"provider.window","attempt":delta["attempt"],"reason":delta["reason"],"status":delta["status"],"cause":delta["cause"],"requested_ms":delta["requested_ms"],"remaining_ms":delta["remaining_ms"],"note":delta["note"]}));
                } else {
                    if !produced {
                        ttft_ms = Some(attempt_started.elapsed().as_millis() as u64);
                    }
                    produced |=
                        crate::first_event::semantic_event(delta.get("raw").unwrap_or(&delta));
                    inner
                        .progress
                        .send(json!({"session_id":session,"run_id":run,"step":step,
                        "kind":"provider.delta","anchor_seq":started.seq,
                        "recorded_at_ms":started.recorded_at_ms,"data":delta}));
                }
            }
            match outcome {
                Err(error @ (ProviderError::Transport(_) | ProviderError::ResponseTransport))
                    if !produced && attempts < 2 =>
                {
                    attempts += 1;
                    // A replayed turn is a retry the product can see, like the
                    // request-level ones: without this record a turn that only
                    // recovered here looks like it failed outright.
                    let replay = json!({
                        "run_id":run,"step":step,"scope":"turn","attempt":attempts,
                        "reason":error.to_string(),"status":null,
                        "cause":"transport","source":"immediate","delay_ms":0,
                    });
                    inner
                        .store
                        .record(session, "provider.retry", replay)
                        .await?;
                    continue;
                }
                // A safety classifier that declines one sample is not a defect
                // in the request: the same request can pass on a replay. One
                // replay per turn, and only before any output, so nothing the
                // operator already saw is streamed twice.
                Err(error) if error.refusal() && !produced && refusal_replays < 1 => {
                    refusal_replays += 1;
                    let replay = json!({
                        "run_id":run,"step":step,"scope":"turn","attempt":attempts + refusal_replays,
                        "reason":error.to_string(),"status":null,
                        "cause":"refusal","source":"immediate","delay_ms":0,
                    });
                    inner
                        .store
                        .record(session, "provider.retry", replay)
                        .await?;
                    continue;
                }
                other => break other,
            }
        };
        let mut reply = match reply {
            Ok(reply) => reply,
            Err(ProviderError::Interrupted) => return Ok(()),
            Err(error) => {
                let detail = provider_failure_detail(&inner.store, session, run, step as u64).await;
                let text = error.to_string();
                crate::diagnostics::warn(
                    "provider failed",
                    &[
                        ("session", session.to_string()),
                        ("run", run.to_string()),
                        ("step", step.to_string()),
                        ("error", text.clone()),
                    ],
                );
                let mut failure =
                    json!({"run_id":run,"step":step,"message":text,"routing":error.routing()});
                if let Some(detail) = &detail {
                    failure["provider"] = detail.clone();
                }
                inner
                    .store
                    .record(session, "provider.failed", failure)
                    .await?;
                if cancel.is_cancelled() {
                    return Ok(());
                }
                // A payload past the byte budget kills the stream before any
                // call exists to settle. Pause the drain the way the correction
                // budget does — the Session stays usable and the transcript
                // says why — instead of failing the run on a payload the next
                // prompt can regenerate smaller.
                if matches!(&error, ProviderError::Stream(text) if text == crate::tool_input::BUDGET_ERROR)
                {
                    inner
                        .store
                        .record(
                            session,
                            "tool.input_oversize",
                            json!({"run_id":run,"step":step}),
                        )
                        .await?;
                    inner
                        .store
                        .inject(
                            session,
                            &format!("oversize-{run}"),
                            "Stopped: the model streamed tool arguments beyond the input byte budget. Send a message to continue.",
                            "engine",
                        )
                        .await?;
                    return Ok(());
                }
                // A stopped loop is a non-retryable failure, not a transport
                // problem: the same request would loop again. Keep what the
                // user already saw durable, but dispatch no tool call from it.
                if let Some((channel, partial)) = error.repetition() {
                    let prompt_tokens = partial.usage["inputTokens"].clone();
                    inner
                        .store
                        .record(
                            session,
                            "usage",
                            json!({"run_id":run,"step":step,"usage":partial.usage,"partial":true,"model":model.as_deref(),"cache":crate::usage::cache_lineage(&partial.usage),"context_message_seq":inner.store.max_message_seq(session).await?,"context_window":context_window,"context_tokens":prompt_tokens,"context_parts":context_composition.clone()}),
                        )
                        .await?;
                    if partial
                        .content
                        .as_array()
                        .is_some_and(|content| !content.is_empty())
                    {
                        inner
                            .store
                            .assistant_reply_fenced(
                                session,
                                run,
                                Some(started.seq),
                                partial.content.clone(),
                                lease,
                            )
                            .await?;
                    }
                    inner
                        .store
                        .record(
                            session,
                            "output.repetition",
                            json!({"run_id":run,"step":step,"channel":channel,"window_lines":64}),
                        )
                        .await?;
                }
                if let Some((partial, unexecuted_calls)) = error.continuation() {
                    let prompt_tokens = partial.usage["inputTokens"].clone();
                    inner
                        .store
                        .record(
                            session,
                            "usage",
                            json!({"run_id":run,"step":step,"usage":partial.usage,"partial":true,"model":model.as_deref(),"cache":crate::usage::cache_lineage(&partial.usage),"context_message_seq":inner.store.max_message_seq(session).await?,"context_window":context_window,"context_tokens":prompt_tokens,"context_parts":context_composition.clone()}),
                        )
                        .await?;
                    if partial
                        .content
                        .as_array()
                        .is_some_and(|content| !content.is_empty())
                    {
                        inner
                            .store
                            .assistant_reply_fenced(
                                session,
                                run,
                                Some(started.seq),
                                partial.content.clone(),
                                lease,
                            )
                            .await?;
                    }
                    inner
                        .store
                        .record(
                            session,
                            "provider.interrupted",
                            json!({"run_id":run,"step":step,"unexecuted_calls":unexecuted_calls}),
                        )
                        .await?;
                    if cancel.is_cancelled() {
                        return Ok(());
                    }
                    if transport_continuations < 2 && allowance != Some(0) {
                        transport_continuations += 1;
                        let input_id =
                            continuation_input_id("transport", run, transport_continuations);
                        inner.store.admit(crate::protocol::Input {
agent_references: Default::default(),
command: None,
                            session_id: session.into(), input_id: input_id.clone(),
                            prompt: "The provider stream was interrupted by a transport failure. Continue from committed history and retained partial text. Previously completed tools remain completed; do not repeat their side effects. Unfinished local calls from the interrupted response were not dispatched; regenerate only the remaining work.".into(),
                            delivery: crate::protocol::Delivery::Steer,
                        }).await?;
                        internal_inputs.insert(input_id);
                        let promoted = inner.store.promote_fenced(session, false, lease).await?;
                        record_promotions(inner, session, run, &promoted, lease).await?;
                        if promoted.iter().any(|event| {
                            event.data["input_id"]
                                .as_str()
                                .is_none_or(|id| !internal_inputs.contains(id))
                        }) {
                            allowance = policy.max_provider_turns();
                            reset_allowance = true;
                            input_corrections = 0;
                            schema_corrections = 0;
                            repeats.clear();
                            loop_reported.clear();
                            transport_continuations = 0;
                            empty_completions = 0;
                            verification_failures = 0;
                            goal_iterations = 0;
                            goal_stalls = 0;
                            goal_flat = 0;
                            goal_flat_signature = None;
                            goal_signature = None;
                        }
                        inner
                            .store
                            .record(
                                session,
                                "provider.recovery.continuation",
                                json!({"run_id":run,"step":step,"attempt":transport_continuations}),
                            )
                            .await?;
                        step += 1;
                        continue;
                    }
                    inner
                        .store
                        .record(
                            session,
                            "provider.recovery.stopped",
                            json!({"run_id":run,"step":step,"reason":"continuation_budget"}),
                        )
                        .await?;
                }
                // A first-turn provider rejection is aimed at the promoted
                // input itself: keeping it selected would fail every later
                // prompt the same way, which is how a session gets bricked by
                // one bad attachment. Quarantine what this run promoted so the
                // next prompt starts from the last good history; the transcript
                // keeps the message visible next to the failure record.
                let message = match detail.as_ref().and_then(provider_error_text) {
                    Some(text) => format!("{error}: {text}"),
                    None => error.to_string(),
                };
                // The endpoint's own context refusal is neither a bad input nor an
                // availability problem: the selected history no longer fits the
                // window the endpoint publishes. Quarantining the promoted input
                // kept that history and failed every later continue the same way,
                // which is how a Session stops being continuable. Learn the window
                // it named, ask for a compaction pass, and report the refusal under
                // a name the host recognises so it can compact and re-admit.
                if crate::context_overflow::is_context_overflow(&message) {
                    let limit = crate::context_overflow::overflow_limit(&message);
                    let model = binding.as_ref().map(|binding| binding.model.as_str());
                    if let Some(limit) = limit {
                        inner.learn_window(model, limit).await;
                    }
                    let learned = inner.learned_window_for(model).await;
                    inner
                        .store
                        .record(
                            session,
                            "provider.overflow",
                            json!({"run_id":run,"step":step,"limit":limit,"learned":learned}),
                        )
                        .await?;
                    // The turn boundary cannot close on a refused request, so the
                    // request stays durable for the next drain to honour.
                    let _ = inner
                        .store
                        .request_compaction(session, crate::protocol::CompactScope::default())
                        .await;
                    // The refusal proves this turn's assembly does not fit,
                    // whether or not the endpoint named a window it can parse.
                    // Arm the bound now: the retry below rebuilds the same
                    // durable history, and without a bound it would send the
                    // identical oversized request again.
                    if let Some(limits) = turn_limits.as_ref() {
                        request_cap = Some((
                            limits.window,
                            request_budget(limits.window, limits.headroom),
                        ));
                    }
                    // Retry the same step in this drain: the window is known now,
                    // so the next assembly bounds the request. The prompt is the
                    // operator's own and stays committed; this only tells the model
                    // why the history it sees may be shorter than it remembers.
                    if overflow_recoveries < 1 {
                        overflow_recoveries += 1;
                        let input_id = continuation_input_id("overflow", run, overflow_recoveries);
                        inner
                            .store
                            .admit(crate::protocol::Input {
                                agent_references: Default::default(),
                                command: None,
                                session_id: session.into(),
                                input_id: input_id.clone(),
                                prompt: "The previous request was refused because it exceeded the model's context window. Continue the same task from the history above: older turns may have been trimmed to fit, and every tool result already recorded remains committed. Do not repeat completed work.".into(),
                                delivery: crate::protocol::Delivery::Steer,
                            })
                            .await?;
                        internal_inputs.insert(input_id);
                        step += 1;
                        continue;
                    }
                    return Err(Error::Invalid(format!("context overflow: {message}")));
                }
                if step == 0 && !produced && error.input_rejected() {
                    inner
                        .store
                        .quarantine_failed_input(session, history_base, &error.to_string())
                        .await?;
                }
                if error.unavailable() {
                    // Say how many replays actually happened: a first attempt
                    // that failed on its own was never retried, and claiming
                    // otherwise sends the operator looking for a retry bug.
                    return Err(Error::Provider(match attempts {
                        0 => format!("the model endpoint failed: {message}"),
                        _ => format!("the model endpoint kept failing after retries: {message}"),
                    }));
                }
                return Err(Error::Invalid(message));
            }
        };
        // Price the turn before it is recorded. A gateway that billed the turn
        // reports what it charged, and that figure wins over our own rates
        // because it is the money that actually moved; an estimate is kept
        // beside it, flagged, so the two can never be read as the same thing.
        // An unpriced route with no report stores nothing rather than a zero
        // that reads as free.
        let route = price_route(inner, binding.as_ref());
        let estimate = match route.as_deref() {
            Some(route) => inner
                .prices
                .lock()
                .await
                .charge(route, crate::pricing::Tokens::from_usage(&reply.usage)),
            None => None,
        };
        let cost = match reply.usage.get(crate::usage::BILLING) {
            Some(billing) => {
                let mut billing = billing.clone();
                billing["reported"] = json!(true);
                Some(billing)
            }
            None => estimate.map(|cost| {
                json!({
                    "amount":cost.amount,"currency":cost.currency,"reported":false,
                    "rates":{"input":cost.rates.input,"output":cost.rates.output,"cacheRead":cost.rates.cache_read,"cacheWrite":cost.rates.cache_write,"perMillion":true},
                })
            }),
        };
        // COST-02: the settled turn is folded into every budget in force before
        // its usage row is written, so the recorded `budget.state` describes the
        // money and tokens the ledger is about to hold.
        if !budgets.is_empty() {
            budgets.advance(&reply.usage, cost.as_ref());
        }
        let prompt_tokens = reply.usage["inputTokens"].clone();
        // Classify this turn's cache outcome beside the billed axes. Warm is
        // local heat — a recent settled turn on the same model — and a
        // compaction since the last turn makes this read the rebuild we asked
        // for. Neither claim reaches the provider's own cache state.
        let cache = {
            let mut turns = inner.cache_turns.lock().await;
            let now = crate::approval::now_ms();
            let served = model.clone();
            let prior = turns.get(session).cloned();
            let warm = prior.as_ref().is_some_and(|prior| {
                now.saturating_sub(prior.at_ms) < CACHE_WARM_WINDOW_MS && prior.model == served
            });
            let expected_rebuild = prior.as_ref().is_some_and(|prior| prior.after_compaction);
            turns.insert(
                session.to_owned(),
                CacheTurn {
                    at_ms: now,
                    model: served,
                    after_compaction: false,
                },
            );
            crate::usage::cache_ledger(&reply.usage, warm, expected_rebuild)
        };
        // A configured fallback that served the turn leaves its own routing
        // record on the usage object. Lift it onto the event so the report can
        // count switches without re-deriving them from identities.
        let fallback = reply
            .usage
            .get("routing")
            .filter(|routing| routing.get("route").and_then(Value::as_str) == Some("fallback"))
            .cloned();
        inner
            .store
            .record(
                session,
                "usage",
                // The window this call ran against and what the call actually
                // carried ride the same event as its billed usage. The carried
                // count is the provider's own `inputTokens`, not the planning
                // estimate: right after a compaction the estimate still holds
                // the pre-pass history, and a client showing it read as though
                // the pass had freed nothing.
                json!({"run_id":run,"step":step,"usage":reply.usage,"model":model.as_deref(),"route":route,"cost":cost,"cache":cache,"fallback":fallback,"context_message_seq":inner.store.max_message_seq(session).await?,"context_window":context_window,"context_tokens":prompt_tokens,"context_parts":context_composition.clone()}),
            )
            .await?;
        billed_tokens_spent =
            billed_tokens_spent.saturating_add(crate::budget::billed_tokens(&reply.usage));
        billed_turns = billed_turns.saturating_add(1);
        if !budgets.is_empty() {
            inner
                .store
                .record(session, "budget.state", budgets.state())
                .await?;
        }
        // The billed step's wall time rides the timing side table. It is a
        // duration, not a wall-clock stamp: the status dialog renders it as
        // seconds, and an epoch value read as a duration is off by decades.
        let inference_ms = step_started.elapsed().as_millis() as u64;
        let stream_ms = ttft_ms.map(|ttft| inference_ms.saturating_sub(ttft));
        let _ = inner
            .store
            .record_turn_time(session, run, step as u64, inference_ms)
            .await;
        if let Some(ttft_ms) = ttft_ms {
            let _ = inner
                .store
                .record_timing(session, run, step as u64, ttft_ms)
                .await;
            inner.progress.send(
                json!({"session_id":session,"run_id":run,"step":step,"kind":"provider.ttft","ttft_ms":ttft_ms}),
            );
        }
        crate::session_model::stamp_route(&mut reply.content, binding.as_ref());
        inner.tools.stamp_tool_identities(&mut reply.content);
        let assistant_boundary = inner
            .store
            .assistant_reply_profiled_fenced(
                session,
                run,
                step,
                Some(started.seq),
                reply.content.clone(),
                provider.reply_identity(&reply),
                manifest.map(|manifest| manifest.name.as_str()),
                lease,
            )
            .await?
            .seq;
        let _ = inner
            .store
            .capture_file_snapshot(session, assistant_boundary)
            .await;
        let _ = inner
            .store
            .capture_turn_checkpoint(session, assistant_boundary)
            .await;
        // Reaching this point means the reply settled normally, so this is the
        // boundary the auto-extraction stride counts. The pass is spawned and
        // never awaited: it must not block the turn, and every failure inside
        // is swallowed. It rides the process stop token, not this run's — a
        // run's token dies with the drain and would kill the pass right after
        // the turn that spawned it.
        let memory_config = *inner
            .memory_auto_extract
            .read()
            .unwrap_or_else(|held| held.into_inner());
        if memory_config.enabled {
            let turns = inner
                .store
                .assistant_message_count(session)
                .await
                .unwrap_or(0);
            if crate::memory::extraction_due(turns, memory_config.every_turns) {
                tokio::spawn(crate::memory::auto_extract(
                    inner.store.clone(),
                    std::sync::Arc::clone(&provider),
                    inner.stop.child_token(),
                    std::path::PathBuf::from(inner.tools.location()),
                    session.to_owned(),
                ));
            }
        }
        let invalid_input = reply
            .content
            .as_array()
            .into_iter()
            .flatten()
            .any(|block| block["type"] == "tool_use" && block["input_error"] == "invalid_json");
        if invalid_input {
            input_corrections += 1;
        }
        // Corrections this turn spent: the continuation notice reads per-turn,
        // while the budget below stays drain-scoped.
        let schema_before = schema_corrections;
        let mut tools_started: Option<std::time::Instant> = None;
        let mut approval_ms = 0u64;
        let mut hook_ms = 0u64;
        let mut step_tool_ms: Option<u64> = None;
        if reply.needs_tools && !text_only {
            tools_started = Some(std::time::Instant::now());
            let tool_blocks: Vec<&Value> = reply
                .content
                .as_array()
                .ok_or_else(|| Error::Invalid("assistant content".into()))?
                .iter()
                .filter(|block| block["type"] == "tool_use")
                .collect();
            let mut reads: HashMap<String, (Value, bool)> = HashMap::new();
            for (block_idx, block) in tool_blocks.iter().enumerate() {
                let block = *block;
                let id = block["id"]
                    .as_str()
                    .ok_or_else(|| Error::Invalid("tool id".into()))?;
                if !reads.contains_key(id) {
                    let wave = Box::pin(execute_read_batch_slice(
                        inner,
                        session,
                        run,
                        &tool_blocks[block_idx..],
                        cancel.child_token(),
                        &policy,
                        manifest,
                    ))
                    .await?;
                    reads.extend(wave);
                }
                let name = block["name"]
                    .as_str()
                    .ok_or_else(|| Error::Invalid("tool name".into()))?;
                let effective_name = inner.tools.effective_name(name, &block["input"]);
                if cancel.is_cancelled() && !reads.contains_key(id) {
                    // The assistant message is already committed, so a call
                    // this turn never dispatched would stay unpaired in history
                    // and fail strict providers on the next request. Settle
                    // what is missing with an answer the model can act on.
                    settle_unexecuted(inner, session, run, &reply.content, lease).await?;
                    return Ok(());
                }
                if block["input_error"] == "invalid_json" {
                    if !block["input"].is_null() || block["provider_executed"] == true {
                        return Err(Error::Invalid(
                            "unsupported invalid tool input correction".into(),
                        ));
                    }
                    // A name the catalog does not know is still the model's to
                    // correct. TypeScript settles `Unknown tool: <name>` and
                    // continues, and a garbled gateways' call must not end the
                    // run: a MiMo reply whose second call reused stream index
                    // zero arrived as one call named `write_filewrite_file`
                    // and terminated the whole Session with "invalid request".
                    let known = inner
                        .tools
                        .definitions()
                        .iter()
                        .any(|tool| tool.name == name);
                    let error = if known {
                        "Invalid JSON tool arguments. This call was not executed. Supply a valid JSON object for this call only; do not repeat completed operations.".to_string()
                    } else {
                        format!(
                            "Unknown tool: {name}. Its arguments were also not valid JSON, so nothing was executed. Call an available tool with a valid JSON object; do not repeat completed operations."
                        )
                    };
                    inner
                        .store
                        .tool_result_fenced(session, run, id, json!({"error": error}), true, lease)
                        .await?;
                    inner.store.record(session, "tool.input_error", json!({"run_id":run,"step":step,"call_id":id,"tool":name,"reason":"invalid_json","attempt":input_corrections})).await?;
                    continue;
                }
                let batched = reads.contains_key(id);
                // TS parity (core/session/runner/llm.ts): the identical-call
                // bound signs the model's raw input alone and refuses to
                // execute past the cap, settling a corrective error result so
                // the model can change approach; failing the whole run was
                // native-only behavior. Batched reads settle before this loop
                // and terminal_read polling legitimately repeats its input,
                // so both bypass the refusal and are counted at settlement.
                let repeat_key =
                    serde_json::to_string(&json!({"name":name,"input":block["input"]}))?;
                // A call identical to one a crash interrupted mid-execution
                // consumes the one-time unknown guard: the model learns what
                // happened to the earlier attempt instead of silently
                // repeating its side effect. The next identical call is the
                // model's informed choice and executes.
                if !batched
                    && name != "terminal_read"
                    && repeats.get(&repeat_key).copied().unwrap_or(0) == 0
                {
                    let fingerprint = crate::permission::digest(repeat_key.as_bytes());
                    if inner
                        .store
                        .tool_unknown_consume(session, &fingerprint)
                        .await?
                        .is_some()
                    {
                        inner
                            .store
                            .tool_result_fenced(
                                session,
                                run,
                                id,
                                json!({"error": "The previous attempt of this exact call was interrupted mid-execution and its outcome is unknown. Verify what it actually did (files written, commands run, anything sent) before repeating it. This one-time notice is consumed; issuing the call again is an explicit choice."}),
                                true,
                                lease,
                            )
                            .await?;
                        inner
                            .store
                            .record(
                                session,
                                "tool.idempotency_guard",
                                json!({"run_id":run,"call_id":id,"tool":name}),
                            )
                            .await?;
                        continue;
                    }
                }
                let mut replayed_call = false;
                if !batched
                    && name != "terminal_read"
                    && repeats.get(&repeat_key).copied().unwrap_or(0) >= MAX_IDENTICAL_TOOL_CALLS
                {
                    if repeats.get(&repeat_key).copied() == Some(MAX_IDENTICAL_TOOL_CALLS)
                        && loop_reported.insert(repeat_key.clone())
                    {
                        inner.store.record(
                            session,
                            "loop.detected",
                            json!({"run_id":run,"name":name,"repeats":MAX_IDENTICAL_TOOL_CALLS + 1}),
                        ).await?;
                    }
                    inner.store.tool_result(
                        session,
                        run,
                        id,
                        json!({"error": format!(
                            "Refusing to run {name} again: the same call has already executed {MAX_IDENTICAL_TOOL_CALLS} times for this input. Stop repeating it and change approach, or explain the blocker."
                        )}),
                        true,
                    ).await?;
                    let refused = refusals.entry(repeat_key).or_default();
                    *refused += 1;
                    if *refused > MAX_IDENTICAL_REFUSALS {
                        // The model ignored every corrective result. Asking it
                        // again only buys the same answer, and each turn is a
                        // full prompt on the whole context, so end the run with
                        // something the user can act on.
                        inner.store.record(
                            session,
                            "loop.stopped",
                            json!({"run_id":run,"name":name,"reason":"refused-tool-call","refusals":*refused}),
                        ).await?;
                        return Err(Error::Invalid(format!(
                            "the model kept re-issuing the same {name} call after {MAX_IDENTICAL_REFUSALS} refusals, so the run stopped instead of asking again. Change the approach in a new prompt, or switch models."
                        )));
                    }
                    continue;
                }
                let (output, is_error) = if let Some((output, is_error)) = reads.remove(id) {
                    (output, is_error)
                } else {
                    inner
                        .store
                        .record(
                            session,
                            crate::events::Lifecycle::PreToolUse.name(),
                            json!({"run_id":run,"call_id":id,"tool":name}),
                        )
                        .await?;
                    // Approval waits, hook runs and execution all sit between
                    // here and settlement, so the notice covers whichever of
                    // them the turn is actually blocked on.
                    let _waiting = WaitNotice::start(&inner.progress, session, run, step, id, name);
                    let block_input = block["input"].clone();
                    let recorded_read = match &inner.tool_replay {
                        Some(replay) => replay.read_receipt(name, &block_input).await?,
                        None => None,
                    };
                    // Paths resolve against the Session's own root. Without
                    // this scope a Session placed in a worktree would still
                    // read and write the engine's checkout.
                    let tools = inner.tools.clone().with_read_scope(session);
                    let prepared = match recorded_read {
                        Some(read) => tools.prepare_recorded_read(block_input, &read),
                        None => tools.prepare(name, block_input).await,
                    };
                    match prepared {
                        Err(error) => {
                            let schema = matches!(
                                error,
                                ToolError::InvalidInput | ToolError::InvalidArgs(_)
                            );
                            if schema {
                                schema_corrections += 1;
                            }
                            let mut result = json!({"error":inner.tools.rejection(name, &block["input"], &error)});
                            if schema {
                                // The call never executed; the rejection rides back to
                                // the model as a correction and the UI renders the row
                                // quiet instead of as a failure.
                                result["input_correction"] = json!(true);
                                inner
                                    .store
                                    .record(
                                        session,
                                        "tool.input_error",
                                        json!({"run_id":run,"step":step,"call_id":id,"tool":name,"reason":"input","attempt":schema_corrections}),
                                    )
                                    .await?;
                            }
                            (result, true)
                        }
                        Ok(prepared) => {
                            let auth_started = std::time::Instant::now();
                            let allowed = authorize(
                                inner,
                                session,
                                run,
                                id,
                                &prepared,
                                cancel.child_token(),
                                TurnAuthority {
                                    plan,
                                    policy: &policy,
                                    agent: manifest,
                                    delegated,
                                    lease,
                                },
                            )
                            .await?;
                            approval_ms = approval_ms
                                .saturating_add(auth_started.elapsed().as_millis() as u64);
                            if cancel.is_cancelled() {
                                return Ok(());
                            }
                            if !allowed {
                                (json!({"error":"permission denied"}), true)
                            } else {
                                let hook_started = std::time::Instant::now();
                                let pre_hook = run_hooks(
                                    inner,
                                    session,
                                    crate::events::Lifecycle::PreToolUse,
                                    effective_name,
                                    cancel.child_token(),
                                )
                                .await?;
                                hook_ms = hook_ms
                                    .saturating_add(hook_started.elapsed().as_millis() as u64);
                                if let Some(blocked) = pre_hook {
                                    (json!({"error":blocked}), true)
                                } else {
                                    inner
                                        .store
                                        .mark_dispatched_fenced(session, run, id, lease)
                                        .await?;
                                    verification_scope.observe(&prepared);
                                    // Snapshot the same normalized resources that passed
                                    // workspace containment and permission checks. Raw
                                    // tool input may contain an absolute path.
                                    let touched = match name {
                                        "write_file" | "edit_file" => {
                                            vec![prepared.resource().to_owned()]
                                        }
                                        "apply_patch" => prepared.targets().to_vec(),
                                        _ => Vec::new(),
                                    };
                                    let prepared_external =
                                        prepared.access() == crate::permission::Access::External;
                                    let replayed = if let Some(replay) = &inner.tool_replay {
                                        Some(
                                            replay
                                                .take(
                                                    session,
                                                    name,
                                                    if name == "tool_call" {
                                                        &block["input"]
                                                    } else {
                                                        prepared.input()
                                                    },
                                                )
                                                .await?,
                                        )
                                    } else {
                                        None
                                    };
                                    let (executed, replay_error) = if let Some((output, is_error)) =
                                        replayed
                                    {
                                        replayed_call = true;
                                        (Ok(output), Some(is_error))
                                    } else {
                                        inner.progress.send(json!({
                                            "session_id": session, "run_id": run, "step": step,
                                            "kind": "tool.started", "tool": name,
                                            "resource": prepared.resource(),
                                        }));
                                        (                                match name {
                                "cron_create" => {
                                    start_cron(inner, session, run, id, &prepared).await?
                                }
                                "cron_list" => {
                                    Ok(json!({"crons":inner.store.crons(session).await?}))
                                }
                                "cron_delete" => {
                                    let selector =
                                        crate::cron::Selector::parse(prepared.input().clone())
                                            .map_err(|_| {
                                                Error::Invalid("invalid cron selector".into())
                                            })?;
                                    Ok(
                                        json!({"accepted":cancel_cron(inner,session,&selector.id).await?}),
                                    )
                                }
                                "cron_edit" => {
                                    let change = crate::cron::Change::parse(prepared.input().clone())
                                        .map_err(|_| Error::Invalid("invalid cron change".into()))?;
                                    edit_cron(inner, session, change).await.map_err(external)
                                }
                                "schedule_wakeup" => {
                                    start_wakeup(inner, session, run, id, &prepared).await?
                                }
                                "cancel_wakeup" => {
                                    let selector =
                                        crate::wakeup::Selector::parse(prepared.input().clone())
                                            .map_err(|_| {
                                                Error::Invalid("invalid wakeup selector".into())
                                            })?;
                                    Ok(
                                        json!({"accepted":cancel_wakeup(inner,session,&selector.timer_id).await?}),
                                    )
                                }
                                "wakeup_edit" => {
                                    let change = crate::wakeup::Change::parse(prepared.input().clone())
                                        .map_err(|_| Error::Invalid("invalid wakeup change".into()))?;
                                    edit_wakeup(inner, session, change).await.map_err(external)
                                }
                                "question" => match ask_question(
                                    inner,
                                    session,
                                    run,
                                    id,
                                    &prepared,
                                    cancel.child_token(),
                                )
                                .await?
                                {
                                    Some(value) => Ok(value),
                                    None => Err(ToolError::Interrupted),
                                },
                                "session_state" => Ok(inner.store.state(session).await?),
                                // The host owns these names when it registers them:
                                // its implementation carries its own permission
                                // surface and its own receipt, so the built-in
                                // only answers where no host tool exists.
                                "list_sessions" if !inner.tools.is_product("list_sessions") => {
                                    list_peer_sessions(inner, session, &prepared).await
                                }
                                "send_message" if !inner.tools.is_product("send_message") => {
                                    send_peer_message(inner, session, &prepared).await
                                }
                                "read_session_context"
                                    if !inner.tools.is_product("read_session_context") =>
                                {
                                    read_peer_context(inner, session, &prepared).await
                                }
                                "knowledge"=>inner.tools.execute_knowledge(prepared,&policy,session,cancel.child_token()).await,
                                "memory_save"=>inner.tools.execute_memory_save(prepared,session,cancel.child_token()).await,
                                "memory_recall"=>inner.tools.execute_memory_recall(prepared,cancel.child_token()).await,
                                "todowrite" | "goal" | "planwrite" => match crate::state::Mutation::parse(
                                    name,
                                    prepared.input().clone(),
                                ) {
                                    Ok(mutation) => match (name == "goal")
                                        .then(|| {
                                            crate::budget::goal_token_cap(
                                                &mutation.value,
                                                policy.max_goal_tokens(),
                                            )
                                        })
                                        .flatten()
                                    {
                                        Some(refusal) => Err(ToolError::External(refusal)),
                                        None => match inner
                                            .store
                                            .update_state(session, &format!("{run}:{id}"), mutation)
                                            .await
                                        {
                                            Ok(value) => Ok(value),
                                            Err(Error::Conflict) => Err(ToolError::External(
                                                "Session state revision conflict; reload session_state"
                                                    .into(),
                                            )),
                                            Err(error) => return Err(error),
                                        },
                                    },
                                    Err(error) => Err(error),
                                },
                                "recall" => {
                                    match crate::recall::Query::parse(prepared.input().clone()) {
                                        Ok(query) => Ok(inner.store.recall(session, query).await?),
                                        Err(error) => Err(error),
                                    }
                                }
                                "task" => {
                                    delegate(
                                        inner,
                                        session,
                                        run,
                                        id,
                                        &prepared,
                                        cancel.child_token(),
                                        Delegation {target:None,referenced_agents:&[],agent:manifest,binding:binding.as_ref(),account:account.as_ref(),model_override:None,attachments:&[],agent_references:&[],turns_left:allowance,wallclock_left_ms:delegated_deadline.map(|deadline| deadline.saturating_duration_since(std::time::Instant::now()).as_millis() as u64)},
                                    )
                                    .await
                                }
                                "task_list" => match inner.store.subagents(session).await {
                                    Ok(tasks) => Ok(json!({"tasks":tasks})),
                                    Err(error) => Err(ToolError::External(error.to_string())),
                                },
                                "task_result" => {
                                    match crate::subagent::ResultSelector::parse(prepared.input().clone()) {
                                        Ok(selector) => {
                                            let timed_out = if selector.wait {
                                                wait_for_subagent(inner, session, &selector, cancel.child_token()).await?
                                            } else {
                                                false
                                            };
                                            match inner.store.subagents(session).await {
                                                Ok(tasks) => match tasks.into_iter().find(|task| task["id"].as_str() == Some(&selector.id)) {
                                                    Some(task) => {
                                                        // The child may have settled between the last poll and
                                                        // the deadline; a completed row is not a timeout.
                                                        let timed_out = timed_out && task["status"] == "running";
                                                        let text = task["text"].as_str().filter(|text| !text.is_empty()).unwrap_or(
                                                            // A failed task's answer is its cause: an empty report
                                                            // would read as one that finished saying nothing.
                                                            task["message"]
                                                                .as_str()
                                                                .unwrap_or(if task["status"] == "running" { "Background task is still running." } else { "(no output)" }),
                                                        );
                                                        Ok(json!({"task":task,"text":text,"waited":selector.wait,"timed_out":timed_out}))
                                                    }
                                                    None => Err(ToolError::External("Unknown background task for this Session.".into())),
                                                },
                                                Err(error) => Err(ToolError::External(error.to_string())),
                                            }
                                        }
                                        Err(error) => Err(error),
                                    }
                                }
                                "task_cancel" => {
                                    match crate::subagent::Selector::parse(prepared.input().clone()) {
                                        Ok(selector) => match inner.store.lineage_parent(&selector.id).await {
                                            Ok(parent) if parent.as_deref() == Some(session) => {
                                                match cancel_session(inner,&selector.id).await {
                                                    Ok(cancelled) => Ok(json!({"cancelled":cancelled})),
                                                    Err(error) => Err(ToolError::External(error.to_string())),
                                                }
                                            }
                                            Ok(_) => Err(ToolError::External("Unknown background task for this Session.".into())),
                                            Err(error) => Err(ToolError::External(error.to_string())),
                                        },
                                        Err(error) => Err(error),
                                    }
                                }
                                "start_job" => {
                                    start_background(inner, session, run, id, prepared).await
                                }
                                "monitor" => {
                                    start_monitor(inner, session, run, id, prepared).await
                                }
                                "terminal_start" => {
                                    inner.tools.start_terminal(&inner.terminals, session, prepared, cancel.child_token()).await
                                }
                                "terminal_read" | "terminal_write" | "terminal_resize" | "terminal_list" | "terminal_stop" => {
                                    inner.terminals.execute(session, name, prepared.input().clone()).await
                                }
                                "job_status" => {
                                    match crate::jobs::Selector::parse(prepared.input().clone()) {
                                        Ok(selector) => Ok(inner
                                            .store
                                            .job(session, &selector.job_id)
                                            .await?
                                            .unwrap_or(
                                                json!({"error":"job not found in this Session"}),
                                            )),
                                        Err(error) => Err(error),
                                    }
                                }
                                "job_list" => {
                                    let jobs = running_output(inner, inner.store.jobs(session).await?).await;
                                    Ok(json!({ "jobs": jobs }))
                                }
                                "job_wait" => {
                                    match crate::jobs::Wait::parse(prepared.input().clone()) {
                                        Ok(wait) => wait_background(inner, session, &wait, cancel.child_token()).await,
                                        Err(error) => Err(error),
                                    }
                                }
                                "cancel_job" => {
                                    match crate::jobs::Selector::parse(prepared.input().clone()) {
                                        Ok(selector) => Ok(
                                            json!({"accepted":cancel_background(inner,session,&selector.job_id).await?}),
                                        ),
                                        Err(error) => Err(error),
                                    }
                                }
                                name if inner.product.read().unwrap().has(name) => {
                                    let input = prepared.input().clone();
                                    let (bridge, host) = {
                                        let product = inner.product.read().unwrap();
                                        (product.bridge.clone(), product.host_context.clone().unwrap_or_else(|| crate::product::HostContext {
                                            directory: inner.tools.location().into(),
                                            cwd: std::env::current_dir().ok().and_then(|cwd| cwd.to_str().map(str::to_owned)),
                                        }))
                                    };
                                    match bridge {
                                        Some(bridge) => {
                                            // The host names a real permission source from
                                            // the calling assistant message and tool call; a
                                            // cancelled run must not leave it executing for a
                                            // parent that is gone.
                                            let context = crate::product::CallContext {
                                                message_seq: assistant_boundary,
                                                call_id: id.to_owned(),
                                            };
                                            tokio::select! {
                                                biased;
                                                _ = cancel.cancelled() => {
                                                    bridge.cancel_session(session).await;
                                                    Err(ToolError::Interrupted)
                                                }
                                                outcome = bridge.call_authorized(session, name, input, crate::product_permission::Authority {
                                                    run_id: run.into(),
                                                    lease_epoch: lease.epoch,
                                                    context,
                                                    policy_revision: policy.revision().into(),
                                                    configured: manifest.and_then(|agent| agent.ordered_permissions.as_ref()).map(|ordered| ordered.rules.iter().map(|rule| crate::permission_rules::Rule {
                                                        action: rule.action.clone(), resource: rule.resource.clone(), effect: rule.effect,
                                                    }).collect()),
                                                    auto: manifest.is_some_and(|agent| agent.permission_mode == Some(crate::session_agent::PermissionMode::Auto)),
                                                    host,
                                                    cancel: cancel.clone(),
                                                }) => match outcome {
                                                    Ok(output) => {
                                                        if output.get("moved").is_some_and(|value| value.as_bool() == Some(true)) {
                                                            moved = true;
                                                        }
                                                        Ok(output)
                                                    }
                                                    Err(error) => Err(error),
                                                },
                                            }
                                        }
                                        None => Err(ToolError::Unsupported),
                                    }
                                }
                                _ => {
                                    if prepared.access() != crate::permission::Access::Read {
                                        *tool_dispatched = true;
                                    }
                                    let progress =
                                        if prepared.access() == crate::permission::Access::Execute {
                                            let (tx, mut rx) = mpsc::channel::<Value>(16);
                                            let sink = inner.progress.clone();
                                            let session = session.to_owned();
                                            let run = run.to_owned();
                                            tokio::spawn(async move {
                                                while let Some(chunk) = rx.recv().await {
                                                    sink.send(json!({
                                                        "session_id": session, "run_id": run,
                                                        "step": step, "kind": "tool.progress",
                                                        "output": chunk,
                                                    }));
                                                }
                                            });
                                            Some(tx)
                                        } else {
                                            None
                                        };
                                    inner
                                        .tools
                                        .clone()
                                        .with_read_scope(session)
                                        .execute_prepared_with_progress(
                                            prepared,
                                            &policy,
                                            cancel.child_token(),
                                            progress,
                                            Some(&crate::worker::AskBridge {
                                                store: &inner.store,
                                                location: inner.tools.location(),
                                                session,
                                                run,
                                                call: id,
                                            }),
                                        )
                                        .await
                                }
                            }, None)
                                    };
                                    match executed {
                                        Ok(output) => {
                                            let is_error = replay_error.unwrap_or(
                                                (prepared_external && output["isError"] == true)
                                                || (name == "question"
                                                    && output["state"] != "answered")
                                                // Native tools signal rejection through a
                                                // structured error payload that carries
                                                // recovery data, not through Err.
                                                || (!prepared_external
                                                    && output
                                                        .get("error")
                                                        .is_some_and(Value::is_string)),
                                            );
                                            if !is_error {
                                                for path in &touched {
                                                    inner
                                                        .store
                                                        .record_file_touch(session, path)
                                                        .await?;
                                                }
                                            }
                                            (output, is_error)
                                        }
                                        Err(ToolError::Interrupted) => return Ok(()),
                                        Err(error) => {
                                            let schema = matches!(
                                                error,
                                                ToolError::InvalidInput | ToolError::InvalidArgs(_)
                                            );
                                            if schema {
                                                schema_corrections += 1;
                                            }
                                            let mut result = json!({"error":error.to_string()});
                                            if schema {
                                                // The call never executed; the rejection is
                                                // the same correction contract as the
                                                // prepare-time one: fed back to the model,
                                                // counted on the shared leash, rendered
                                                // quiet instead of as a hard failure.
                                                result["input_correction"] = json!(true);
                                                inner
                                                    .store
                                                    .record(
                                                        session,
                                                        "tool.input_error",
                                                        json!({"run_id":run,"step":step,"call_id":id,"tool":name,"reason":"input","attempt":schema_corrections}),
                                                    )
                                                    .await?;
                                            }
                                            (result, true)
                                        }
                                    }
                                }
                            }
                        }
                    }
                };
                let polling_terminal = name == "terminal_read"
                    && !is_error
                    && output.get("exit").is_some_and(Value::is_null);
                if !batched {
                    retire_shared_permission_sources(inner, session, Some(id)).await?;
                    inner
                        .store
                        .tool_result(session, run, id, output, is_error)
                        .await?;
                    inner
                        .store
                        .record(
                            session,
                            crate::events::Lifecycle::PostToolUse.name(),
                            json!({"run_id":run,"call_id":id,"tool":name,"is_error":is_error}),
                        )
                        .await?;
                }
                let post_hook_started = std::time::Instant::now();
                run_hooks(
                    inner,
                    session,
                    crate::events::Lifecycle::PostToolUse,
                    effective_name,
                    cancel.child_token(),
                )
                .await?;
                hook_ms = hook_ms.saturating_add(post_hook_started.elapsed().as_millis() as u64);
                if polling_terminal {
                    continue;
                }
                // Only real executions advance the bound: a replay restores a
                // recorded result, mirroring TS which drops replayed calls
                // before counting.
                if !replayed_call {
                    if !repeats.contains_key(&repeat_key)
                        && !matches!(name, "todowrite" | "goal" | "planwrite")
                    {
                        turn_new_calls = true;
                    }
                    let repeat = repeats.entry(repeat_key.clone()).or_default();
                    *repeat += 1;
                    if *repeat == MAX_IDENTICAL_TOOL_CALLS + 1 && loop_reported.insert(repeat_key) {
                        inner
                            .store
                            .record(
                                session,
                                "loop.detected",
                                json!({"run_id":run,"name":name,"repeats":*repeat}),
                            )
                            .await?;
                    }
                }
            }
        }
        if let Some(started) = tools_started {
            let elapsed = started.elapsed().as_millis() as u64;
            step_tool_ms = Some(elapsed);
            let _ = inner
                .store
                .record_tool_time(session, run, step as u64, elapsed)
                .await;
        }
        // A moved product-tool reply (the worktree bridge) means the Session's
        // identity now belongs to another owner process: settle this run
        // cleanly instead of taking another provider turn from a stale root.
        if moved {
            return Ok(());
        }
        let schema_this_turn = schema_corrections - schema_before;
        let input_recovery = invalid_input || schema_this_turn > 0;
        if input_recovery && input_corrections + schema_corrections <= 2 {
            inner
                .store
                .record(
                    session,
                    "tool.input_recovery.continuation",
                    json!({"run_id":run,"step":step,"attempt":input_corrections + schema_corrections}),
                )
                .await?;
        }
        // The allowance corrects a malformed call twice. A model still writing
        // malformed arguments after that will not recover inside this run, so
        // pause the drain the way an exhausted turn allowance does: the third
        // invalid reply is already settled as a visible error result, and the
        // Session stays usable instead of ending in a fatal provider error.
        if input_recovery && input_corrections + schema_corrections > 2 {
            inner.store.record(session, "tool.input_recovery.stopped", json!({"run_id":run,"step":step,"reason":"correction_budget","attempts":input_corrections + schema_corrections})).await?;
            inner
                .store
                .inject(
                    session,
                    &format!("correction-{run}"),
                    "Stopped after the model repeatedly produced invalid tool arguments. Send a message to continue.",
                    "engine",
                )
                .await?;
            return Ok(());
        }
        // Boundary reload always follows committed tool results. Steers promote
        // before continuation; queue only when this task would otherwise idle.
        if cancel.is_cancelled() {
            return Ok(());
        }
        // Settled tools do not close a provider continuation, but they are a
        // boundary: every tool call of this reply has returned by the time this
        // point is reached. The cut must land after the last result, though —
        // the assistant message that carries `tool_use` sits before its
        // results, so cutting at `assistant_boundary` would orphan them.
        let closed_answer = !reply.needs_tools
            && reply.content.as_array().is_some_and(|parts| {
                parts.iter().any(|part| {
                    part["type"] == "text"
                        && part["text"].as_str().is_some_and(|text| !text.is_empty())
                })
            });
        let settled = if closed_answer {
            Some(assistant_boundary)
        } else if reply.needs_tools {
            inner
                .store
                .last_tool_result_seq(session)
                .await?
                .map(|seq| seq.max(assistant_boundary))
        } else {
            None
        };
        // Automatic compaction needs configured limits; an operator request is
        // itself the trigger, so one forced pass runs without them. Both use the
        // same settled boundary and the same summarizer.
        let requested = match settled {
            Some(_) => inner.store.pending_compaction_request(session).await?,
            None => None,
        };
        // Which window this Session plans against, most specific first: the
        // operator's explicit `engine.context_limits`, the window the product
        // declares for the model this Session is served by, then one the endpoint
        // stated when it refused this history. `--context-limits` alone cannot
        // carry the last two: the engine is one process per Location, so it
        // describes the default model, and a Session on any other model used to
        // run with no trigger at
        // all until the endpoint refused it.
        let configured = inner
            .context
            .lock()
            .await
            .clone()
            .filter(|limits| limits.window > 0);
        // The identity that produced this reply, not the one the request was
        // sent with: a primary/secondary route reports which of the two answered,
        // and the window must be that model's.
        let model = served_model(binding.as_ref(), provider.reply_identity(&reply));
        let (declared, output_forwarded) = {
            let limits = inner.route_limits.lock().await;
            let model = model.as_deref().unwrap_or_default();
            (limits.limit_for(model), limits.output_forwarded_for(model))
        };
        let learned = inner.learned_limits(model.as_deref()).await;
        // The trigger plans against the input a turn can actually send, the
        // same window the request bound and the painted percentage use.
        // `effective_limits` owns the reduction, so a route's raw window cannot
        // arm the trigger above what a request can send.
        let limits = effective_limits(configured, declared, learned, output_forwarded);
        if limits.is_none() && closed_answer && requested.is_none() {
            // Nothing states this Session's window, so there is nothing to plan
            // against and automatic compaction cannot run for it. Name the model:
            // the fix is an operator `engine.context_limits`, or a provider that
            // reports an identity, and neither is guessable from silence. Said
            // once per Session: a line per settled turn buries the case it is
            // meant to explain, and the durable event is what a reader of the
            // journal can find afterwards.
            let noticed = inner
                .store
                .latest_event(session, "compaction.disabled")
                .await
                .ok()
                .flatten()
                .is_some();
            if !noticed {
                crate::diagnostics::warn(
                    "automatic compaction is off: no context window resolved",
                    &[
                        ("session", session.to_owned()),
                        ("model", model.clone().unwrap_or_else(|| "*".into())),
                    ],
                );
                let _ = inner
                    .store
                    .record(
                        session,
                        "compaction.disabled",
                        json!({
                            "reason": "no_window",
                            "model": model,
                            "fix": "declare the model's context limit, or set engine.context_limits",
                        }),
                    )
                    .await;
            }
        }
        let limits = limits.or_else(|| {
            requested
                .is_some()
                .then(crate::context_trigger::ContextLimits::operator_requested)
        });
        // VAL-04 ablates automatic compaction without removing an operator's own
        // request: `requested` is a durable command the operator issued, so the
        // switch only governs the automatic checkpoint.
        let compaction = requested.is_some()
            || inner.optimization(crate::optimization::Mechanism::AutoCompaction);
        let mut compact_ms = 0u64;
        if let Some(limits) = limits.filter(|_| settled.is_some() && compaction) {
            let primary = Arc::clone(&provider);
            let bindings = inner.roles.lock().await.clone();
            let (role_provider, resolution) =
                crate::roles::resolve(&primary, bindings.binding("summarize"));
            let spec_role_provider = Arc::clone(&role_provider);
            // A binding whose model cannot hold the retention slice is checked
            // against the host-declared capacity before the doomed request. The
            // capacity is the summarizer's input ceiling, not its raw window:
            // the endpoint counts the summary request's own output against the
            // same window, so a slice sized to the raw window still overflows.
            let role_capacity = match &resolution {
                crate::roles::Resolution::Bound { model } => {
                    let limits = inner.route_limits.lock().await;
                    declared_ceiling(limits.limit_for(model), limits.output_forwarded_for(model))
                }
                _ => None,
            };
            // How much history one summarizer call may carry: the window the
            // summarizer itself plans against, converted from tokens to the
            // engine's own conservative one-character-per-token estimate. A
            // bound role model is the narrower of the two, so it decides when it
            // is known. The floor follows the window instead of a fixed 16K:
            // a small bound model must not be asked to carry more text than its
            // ceiling can take.
            let summarizer_window = role_capacity.unwrap_or(limits.window).max(1);
            let segment_chars = (summarizer_window as usize).clamp(1_000, 4_000_000);
            if resolution != crate::roles::Resolution::Primary {
                let _ = inner
                    .store
                    .record(
                        session,
                        "role.bound",
                        json!({"run_id":run,"role":"summarize","resolution":resolution.to_evidence()}),
                    )
                    .await;
            }
            // The pass belongs to this run. With the process-wide token the
            // summarizer kept streaming after the operator interrupted the
            // turn, so an interrupt looked like a hung Session for as long as
            // the pass took: one summarizer call per `per_pass` messages is
            // thousands of tokens each and minutes on a long history.
            let stop = cancel.clone();
            let store = inner.store.clone();
            // An attempt already on the primary model — no binding, or a
            // substituted one — does not escalate to itself (ADR-14): only
            // an accepted binding earns the single retry on the primary.
            let escalate = matches!(resolution, crate::roles::Resolution::Bound { .. });
            let prefix_provider = Arc::clone(&role_provider);
            let prefix_allowed = prefix_provider.supports_tool_free_stream()
                && prefix_provider
                    .identity()
                    .zip(primary.identity())
                    .is_some_and(|(role, main)| role == main)
                && prefix_through.is_some();
            let mut summarize = move |body: String| {
                let role_provider = Arc::clone(&role_provider);
                let primary = Arc::clone(&primary);
                let stop = stop.clone();
                let store = store.clone();
                async move {
                    crate::roles::summarize_with_escalation(
                        &role_provider,
                        &primary,
                        &crate::roles::Settlement {
                            store: &store,
                            session,
                            run,
                        },
                        &stop,
                        &body,
                        escalate,
                        role_capacity,
                    )
                    .await
                }
            };
            let mut notify = |notice: Value| {
                inner.progress.send(notice);
            };
            // Gate ②: the runtime owns the provider, so the counter that prices
            // the messages appended since the anchor is bound here.
            let counting = Arc::clone(&provider);
            let mut count = move |messages: Vec<crate::protocol::Message>| -> std::pin::Pin<
                Box<dyn std::future::Future<Output = crate::provider::CountTokens> + Send>,
            > {
                let counting = Arc::clone(&counting);
                Box::pin(async move {
                    counting
                        .count_tokens(&ModelRequest {
                            system: String::new(),
                            messages,
                            tools: Vec::new(),
                        })
                        .await
                })
            };
            // Permissions are resolved before the breaker is taken: an early
            // return here must not drop a Session's failure streak.
            let permissions = permission_profile(inner, &policy).await?;
            let mut breaker = inner.take_breaker(session).await;
            let mut prefix = || {
                let provider = Arc::clone(&prefix_provider);
                let store = inner.store.clone();
                let stop = cancel.clone();
                let mut snapshot = request.clone();
                let permissions = permissions.clone();
                // The retention target is a `String`, so it is cloned for each
                // call: an `async move` inside an `FnMut` cannot take it out of
                // the closure's capture.
                let retention = limits.retention.clone();
                let speculative = inner.speculative_compaction.clone();
                let spec_progress = inner.progress.clone();
                let spec_key = crate::speculative_compaction::Key {
                    session: session.to_owned(),
                    cut_seq: settled.unwrap_or(assistant_boundary),
                    context_epoch,
                    model: binding
                        .as_ref()
                        .map(|b| b.model.clone())
                        .unwrap_or_default(),
                };
                async move {
                    if !prefix_allowed {
                        return None;
                    }
                    let (cached, outcome) = speculative.take(&spec_key);
                    if let Some(result) = cached {
                        spec_progress.send(json!({
                            "session_id": session,
                            "run_id": run,
                            "kind": "compaction.speculative",
                            "outcome": "hit",
                            "cut_seq": spec_key.cut_seq,
                        }));
                        return Some(result);
                    }
                    if outcome != crate::speculative_compaction::TakeOutcome::Miss {
                        spec_progress.send(json!({
                            "session_id": session,
                            "run_id": run,
                            "kind": "compaction.speculative",
                            "outcome": format!("{outcome:?}").to_ascii_lowercase(),
                            "cut_seq": spec_key.cut_seq,
                        }));
                    }
                    let tail = match store
                        .pending_context(session, prefix_through.unwrap_or(0))
                        .await
                    {
                        Ok((messages, _)) => messages,
                        Err(error) => return Some(Err(error.to_string())),
                    };
                    snapshot.messages.extend(tail);
                    // The exact request is the best summary input there is, but it
                    // has to fit the summarizer: elide tool output (the bulk of it,
                    // and the part `recall` can restore) rather than refusing the
                    // path whenever the Session is at the window's edge.
                    if !crate::context_trigger::fit_request(
                        &mut snapshot.messages,
                        summarizer_window,
                        limits.headroom,
                    ) {
                        return None;
                    }
                    Some(crate::runtime_profile::scoped(
                        crate::runtime_profile::Scope {
                            store:store.clone(),session:session.into(),run:run.into(),step,context_epoch,
                            agent:json!({"name":"native-summary","semantics":"prefix-summary-v1"}),permissions,
                        },
                        crate::roles::summarize_prefix(&provider,&crate::roles::Settlement { store:&store,session,run },&stop,snapshot,retention.as_deref()),
                    ).await)
                }
            };
            // A durable operator request forces one pass at this boundary even
            // when the budget gate is under threshold, and resets the breaker so
            // a repaired summarizer gets its fresh try — the same semantics the
            // host-supplied `compact` command has.
            if requested.is_some() {
                breaker.reset();
            }
            let compact_started = std::time::Instant::now();
            let pre_compact_blocked = Box::pin(run_hooks(
                inner,
                session,
                crate::events::Lifecycle::PreCompact,
                "*",
                cancel.child_token(),
            ))
            .await?;
            let compacted = if pre_compact_blocked.is_some() {
                false
            } else {
                crate::context_trigger::maybe_compact_with_prefix(
                    &inner.store,
                    crate::context_trigger::CompactRequest {
                        session,
                        run,
                        boundary: settled.unwrap_or(assistant_boundary),
                        forced: requested.is_some(),
                        through: requested.as_ref().and_then(|request| request.through),
                        focus: requested.as_ref().and_then(|request| request.focus.clone()),
                        retention: limits.retention.as_deref(),
                        prefix_scope: limits.prefix_scope,
                        budget: &limits.budget(),
                        per_pass: limits.per_pass,
                        segment_chars,
                        fold_at: limits.fold_threshold(),
                        cancel: cancel.clone(),
                        breaker: &mut breaker,
                        notify: &mut notify,
                        count: &mut count,
                    },
                    &mut summarize,
                    &mut prefix,
                )
                .await
                .unwrap_or(false)
            };
            compact_ms = compact_started.elapsed().as_millis() as u64;
            if compacted {
                breaker.committed();
                let _ = Box::pin(run_hooks(
                    inner,
                    session,
                    crate::events::Lifecycle::PostCompact,
                    "*",
                    cancel.child_token(),
                ))
                .await;
                inner.speculative_compaction.cancel_session(session);
            } else if !cancel.is_cancelled() && requested.is_none() {
                if let Some(window) = limits.budget().window {
                    if let Ok(Some((context_tokens, _))) = inner.store.context_anchor(session).await
                    {
                        if context_tokens.saturating_mul(100) >= window.saturating_mul(70) {
                            let spec_key = crate::speculative_compaction::Key {
                                session: session.to_owned(),
                                cut_seq: settled.unwrap_or(assistant_boundary),
                                context_epoch,
                                model: binding
                                    .as_ref()
                                    .map(|b| b.model.clone())
                                    .unwrap_or_default(),
                            };
                            let spec_store = inner.store.clone();
                            let spec_session = session.to_owned();
                            let spec_run = run.to_owned();
                            let spec_provider = Arc::clone(&spec_role_provider);
                            let spec_snapshot = request.clone();
                            let spec_retention = limits.retention.clone();
                            let spec_headroom = limits.headroom;
                            let spec_permissions = permissions.clone();
                            let spec_window = role_capacity.unwrap_or(window);
                            let spec_prefix_through = settled;
                            inner.speculative_compaction.maybe_start(spec_key, move |stop| {
                                Box::pin(async move {
                                    let mut snapshot = spec_snapshot;
                                    let tail = spec_store
                                        .pending_context(&spec_session, spec_prefix_through.unwrap_or(0))
                                        .await
                                        .map(|(messages, _)| messages)
                                        .map_err(|error| error.to_string())?;
                                    snapshot.messages.extend(tail);
                                    if !crate::context_trigger::fit_request(
                                        &mut snapshot.messages,
                                        spec_window,
                                        spec_headroom,
                                    ) {
                                        return Err("speculative request exceeds summarizer window".into());
                                    }
                                    crate::runtime_profile::scoped(
                                        crate::runtime_profile::Scope {
                                            store: spec_store.clone(),
                                            session: spec_session.clone(),
                                            run: spec_run.clone(),
                                            step,
                                            context_epoch,
                                            agent: json!({"name":"native-summary","semantics":"speculative-prefix-summary-v1"}),
                                            permissions: spec_permissions,
                                        },
                                        crate::roles::summarize_prefix(
                                            &spec_provider,
                                            &crate::roles::Settlement {
                                                store: &spec_store,
                                                session: &spec_session,
                                                run: &spec_run,
                                            },
                                            &stop,
                                            snapshot,
                                            spec_retention.as_deref(),
                                        ),
                                    )
                                    .await
                                })
                            });
                        }
                    }
                }
            }
            inner.keep_breaker(session, breaker).await;
            if compacted {
                // The history itself shrank, so the per-step bound it needed is
                // no longer evidence of anything.
                request_cap = None;
                // The next provider request rides the restore budget note.
                inner
                    .restore_pending
                    .lock()
                    .await
                    .insert(session.to_owned());
                // The pass rewrote the prefix, so the next read is a rebuild we
                // asked for, not a miss to investigate.
                let mut turns = inner.cache_turns.lock().await;
                turns
                    .entry(session.to_owned())
                    .or_default()
                    .after_compaction = true;
            }
            if let Some(request) = requested {
                // One attempt answers the request either way, so a summarizer the
                // provider keeps refusing cannot pin the Session: asking again is
                // what asks for another try.
                let _ = inner
                    .store
                    .settle_compaction_request(session, request.seq, compacted)
                    .await;
            }
        }
        Box::pin(record_step_timing(
            inner,
            session,
            run,
            step as u64,
            crate::store::TimingPhases {
                assembly_ms: Some(assembly_ms),
                stream_ms,
                approval_ms: Some(approval_ms),
                hook_ms: Some(hook_ms),
                compact_ms: Some(compact_ms),
            },
            ttft_ms,
            inference_ms,
            step_tool_ms,
        ))
        .await;
        let mut promoted = inner
            .store
            .promote_fenced(session, !reply.needs_tools, lease)
            .await?;
        let mut goal_stopped_this_turn = false;
        // A turn that executed a call it had not made before did work even
        // when it left the checklist alone. Counting that as debt is what made
        // a long implementation stretch and a wait on an external process read
        // as a stale list, so the debt only grows across turns that repeated
        // themselves.
        let worked_this_turn = std::mem::replace(&mut turn_new_calls, false);
        let state_now = inner.store.state(session).await?;
        if worked_this_turn {
            let revision = state_now["todos"]["revision"].as_u64().unwrap_or(0);
            ledger_turns.insert(session.to_owned(), (revision, 0));
        }
        // The text-only stall guard below never sees a tool-driven drain, so a
        // checklist that still has open items through many self-repeating turns
        // is stopped here: the operator reads the sidebar as current progress,
        // and one Session drifted for 176 turns that way.
        let stale_turns = ledger_turns
            .get(session)
            .map(|(_, turns)| *turns)
            .unwrap_or(0);
        if crate::state::todo_stale(stale_turns, &state_now) {
            inner
                .store
                .record(
                    session,
                    "loop.stopped",
                    json!({"run_id":run,"reason":"todo-stale","turns":stale_turns}),
                )
                .await?;
            inner
                .store
                .inject(
                    session,
                    &format!("todo-stale-{run}"),
                    &crate::state::todo_stale_note(stale_turns),
                    "engine",
                )
                .await?;
            return Ok(());
        }
        if !reply.needs_tools && !text_only && promoted.is_empty() && state_allowed {
            let state = inner.store.state(session).await?;
            let goal = &state["goal"]["value"];
            // Continuation is todo-driven, not goal-gated: runnable todos
            // keep the drain alive with or without an engagement goal, so a
            // text-only reply mid-task never hands the session back to the
            // operator. A recorded goal that is not active is the operator's
            // off switch; completion notifications arrive as promoted inputs
            // either way.
            // A pause only the operator can end: the message a pause injected
            // started the next drain, and without this the loop resumed with
            // fresh counters and repeated itself (a bound of 24 reached 48).
            let paused_for_operator = inner.store.loop_paused_for_operator(session).await?;
            // A block the engine wrote is a gate, not an off switch. Once an
            // arriving event has re-opened it, the goal says so again: the
            // Session resumes on its own, and the operator is not left with a
            // goal that still reads blocked while the work moves.
            let mut rearmed = false;
            if !paused_for_operator
                && goal["status"] == "blocked"
                && goal["evidence"]
                    .as_str()
                    .is_some_and(|text| text.starts_with("loop: "))
            {
                if let Some(blocked) = inner.store.latest_event(session, "loop.blocked").await? {
                    let key = signature_key(blocked.data["signature"].as_str().unwrap_or_default());
                    let round = blocked.data["round"].as_u64().unwrap_or(0);
                    inner
                        .store
                        .record(
                            session,
                            "loop.armed",
                            json!({"run_id":run,"block":key,"round":blocked.data["round"]}),
                        )
                        .await?;
                    let mut next = goal.clone();
                    next["status"] = json!("active");
                    next["evidence"] = json!(
                        "loop: re-armed by an arriving event; the block only holds while this todo list stays unchanged."
                    );
                    if let Ok(mutation) = crate::state::Mutation::parse("goal", next) {
                        inner
                            .store
                            .update_state(session, &format!("loop-armed-{key}-{round}"), mutation)
                            .await?;
                        rearmed = true;
                    }
                }
            }
            // The status this turn acts on: a block the engine just re-armed is
            // already active, even though the state read above predates it.
            let goal_status = if rearmed {
                json!("active")
            } else {
                goal["status"].clone()
            };
            let loop_allowed = goal_status.is_null() || goal_status == "active";
            if loop_allowed
                && !paused_for_operator
                && !crate::state::runnable_state(&state)?.is_empty()
            {
                let signature = serde_json::to_string(&state["todos"]["value"]["todos"])?;
                // The list's meaning, not its prose: a turn that rewrites a
                // todo's words or re-sends the same list in another shape has
                // made no progress, and counting that as progress is what let an
                // idle Session be re-prompted indefinitely.
                let flat = crate::state::todo_signature(&state);
                // Only a turn with no new call and no todo movement may feed
                // the cap; `worked_this_turn` carries that evidence.
                goal_flat = if goal_flat_signature.as_ref() == Some(&flat) && !worked_this_turn {
                    goal_flat + 1
                } else {
                    0
                };
                goal_flat_signature = Some(flat.clone());
                // Tool calls are real work *for the turn that dispatched
                // them*: a model that ran bash, read a file, or called any tool
                // between two text-only replies is not stalled, and that turn
                // resets the count. The flag is cleared here because a run
                // dispatches tools over its whole life: keeping it set once any
                // tool had ever run retired the guard for the remainder of the
                // run, so a Session that idled on an unfinished todo list was
                // continued indefinitely instead of being paused.
                // Tool calls are real work, and a long task can run many
                // turns without touching the todo list, so an unchanged
                // signature never stops the loop by itself: text-only
                // repetition counts toward the immediate no-progress stop,
                // while tool-backed repetition only feeds the backoff in the
                // injection below. Only a changed signature, or a turn that
                // executed a call it had not made before, is progress and
                // clears both counters.
                goal_stalls = if goal_signature.as_ref() == Some(&signature) && !worked_this_turn {
                    if *tool_dispatched {
                        goal_polls += 1;
                        goal_stalls
                    } else {
                        goal_stalls + 1
                    }
                } else {
                    goal_polls = 0;
                    0
                };
                *tool_dispatched = false;
                goal_stalled_since = match goal_stalls {
                    0 => None,
                    _ => goal_stalled_since.or_else(|| Some(std::time::Instant::now())),
                };
                goal_signature = Some(signature.clone());
                // A text-only reply while background jobs or background
                // subagent tasks are still pending is a yield, not a stall:
                // the model subscribed to that work and has nothing to do
                // until it finishes. Completion admits an input that wakes
                // this loop (jobs in `finish_job_tx`, subagent tasks in the
                // background delegation watcher), so stopping the drain here
                // parks the session without handing it back to the operator.
                // A no-progress pause needs the stall to have persisted, not
                // just two fast turns: operators legitimately wait minutes on
                // background work with an unchanged todo list. Seconds-level
                // windows misfired on orchestration sessions (see #2824).
                // Background jobs and delegated children now pause on their own
                // reason, so what remains here is the model repeating a
                // text-only reply on an unchanged list: it is saying it has
                // nothing it can do, and the window only billed a whole context
                // to every paced continuation to hear "waiting" again. The
                // window therefore defaults to zero — the second stall pauses —
                // and hosts that want a longer grace can still set it.
                let min_no_progress_secs = std::env::var("MIAO_NO_PROGRESS_MIN_SECS")
                    .ok()
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(0);
                let waited = goal_stalled_since
                    .map(|since| since.elapsed().as_secs())
                    .unwrap_or(0);
                // Background work this Session owns, counted rather than named:
                // a pause that enumerated every id printed 59 of them, mostly
                // duplicates and mostly other Sessions' children, and the reader
                // had to scan a paragraph to learn one number. Jobs are this
                // Session's own processes; children are read through their
                // lineage edge so only a child that still names this Session as
                // its parent counts, and each child counts once.
                let waiting_jobs = inner
                    .store
                    .jobs(session)
                    .await?
                    .into_iter()
                    .filter(|job| {
                        !matches!(
                            job["state"].as_str(),
                            Some("completed")
                                | Some("failed")
                                | Some("cancelled")
                                | Some("interrupted")
                                | Some("unknown")
                        )
                    })
                    .count();
                let running_children = inner.store.running_subagents(session).await?.len();
                // A pause names the bound that actually fired. The provider turn
                // allowance, the provider-billed token allowance, and the context
                // window are three different measures (#2870), so a drained turn
                // count is recorded as "turns" rather than as a spent budget.
                let reason = if allowance == Some(0) {
                    Some("turns")
                } else if waiting_jobs > 0 {
                    Some("waiting")
                } else if goal_stalls >= 2 && waited >= min_no_progress_secs {
                    Some("no-progress")
                } else if goal_flat >= MAX_FLAT_CONTINUATIONS {
                    Some("flat")
                } else {
                    None
                };
                // A reply that announces the window is exhausted while the
                // engine's own occupancy is under the threshold is describing
                // text, not state: the trigger compacts before the window
                // fills, so the loop corrects the claim with the measured
                // figures instead of parking the Session on them. Past the
                // correction bound the drain pauses naming the measurement,
                // so the operator reads the claim as the model's rather than
                // as engine state.
                let reply_text = reply
                    .content
                    .as_array()
                    .map(|blocks| {
                        blocks
                            .iter()
                            .filter_map(|block| block["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                let context_claim = allowance != Some(0)
                    && matches!(
                        (pressure, compaction_threshold),
                        (Some((_, counted)), Some(threshold)) if counted < threshold
                    )
                    && crate::context_trigger::claims_context_exhaustion(&reply_text);
                if context_claim && context_claim_corrections < CONTEXT_CLAIM_CORRECTIONS {
                    context_claim_corrections += 1;
                    goal_last = Some(std::time::Instant::now());
                    goal_iterations += 1;
                    let input_id = continuation_input_id("context-claim", run, goal_iterations);
                    let admission = inner
                        .store
                        .admit(Input {
                            agent_references: Default::default(),
                            command: None,
                            session_id: session.into(),
                            input_id: input_id.clone(),
                            prompt: crate::context_trigger::context_claim_correction(
                                pressure,
                                compaction_threshold,
                            ),
                            delivery: crate::protocol::Delivery::Queue,
                        })
                        .await?;
                    internal_inputs.insert(input_id.clone());
                    inner
                        .store
                        .record(
                            session,
                            "loop.continuation",
                            json!({"run_id":run,"input_id":input_id,"admitted_seq":admission.admitted_seq,"reason":"context-claim","correction":context_claim_corrections}),
                        )
                        .await?;
                    promoted = inner.store.promote_fenced(session, true, lease).await?;
                } else if context_claim {
                    inner
                        .store
                        .record(
                            session,
                            "loop.stopped",
                            json!({"run_id":run,"reason":"context-claim"}),
                        )
                        .await?;
                    for input_id in internal_inputs.iter() {
                        let _ = inner.store.cancel_input(session, input_id).await;
                    }
                    inner
                        .store
                        .inject(
                            session,
                            &format!("context-claim-{run}"),
                            &crate::context_trigger::context_claim_pause(
                                pressure,
                                compaction_threshold,
                            ),
                            "engine",
                        )
                        .await?;
                    return Ok(());
                } else if let Some(reason) = reason {
                    goal_stopped_this_turn = true;
                    inner
                        .store
                        .record(
                            session,
                            "loop.stopped",
                            json!({"run_id":run,"reason":reason}),
                        )
                        .await?;
                    // The pause outlives the run that raised it: it is keyed on
                    // the todo list's signature, so a later wake-up cannot start
                    // the same unchanged drain from fresh counters. A changed
                    // list releases it on its own.
                    let blocked_round = if matches!(reason, "flat" | "no-progress") {
                        let previous = inner.store.latest_event(session, "loop.blocked").await?;
                        let round = match previous {
                            Some(event)
                                if event.data["signature"].as_str() == Some(flat.as_str()) =>
                            {
                                event.data["round"].as_u64().unwrap_or(0) + 1
                            }
                            _ => 1,
                        };
                        inner
                            .store
                            .record(
                                session,
                                "loop.blocked",
                                json!({"run_id":run,"signature":&flat,"round":round,"reason":reason,"stalls":goal_stalls,"worked":goal_flat}),
                            )
                            .await?;
                        // Say it where the operator looks for state, with the
                        // evidence a blocked goal owes: it reads as a classified
                        // stop, and the next real event clears it.
                        if goal_status.is_null() || goal_status == "active" {
                            let evidence = format!(
                                "loop: no todo changed state and no new tool call ran for {goal_flat} continuation turns (round {round} of this list). It re-arms on its own with the next operator message, the next background notice, or a changed todo list."
                            );
                            let mut next = goal.clone();
                            next["status"] = json!("blocked");
                            next["evidence"] = json!(evidence);
                            let write =
                                note_identity("loop-blocked", &flat, round, &next.to_string());
                            if let Ok(mutation) = crate::state::Mutation::parse("goal", next) {
                                inner.store.update_state(session, &write, mutation).await?;
                            }
                        }
                        round
                    } else {
                        0
                    };
                    // Say what happened, that nothing is running now, and what
                    // the operator can do. A pause that only says "send a
                    // message" reads like the Session is still waiting on them.
                    // Say what the loop was waiting on, for how long, and what
                    // happens now. A pause that only reports "no progress" reads
                    // like a background failure the operator has to diagnose.
                    let pause = match reason {
                        "turns" => format!(
                            "Task paused: the provider turn allowance for this prompt ({} turns) is used up after {} continuation turns. This is a count of turns, not a token budget and not a context limit, so the window is unaffected. Nothing is running now and it will not resume on its own. Send a message to continue with a fresh allowance.",
                            allowance.unwrap_or(0),
                            goal_iterations
                        ),
                        "waiting" => {
                            // A running delegated subagent is not a background
                            // job: it finishes into its own notification, and an
                            // operator told "background job(s)" would go looking
                            // for a job that does not exist. Neither half lists
                            // its ids: the count is the whole decision, and the
                            // list made a one-number pause unreadable.
                            let mut pending: Vec<String> = Vec::new();
                            if waiting_jobs > 0 {
                                pending.push(format!(
                                    "{waiting_jobs} background job(s) still running"
                                ));
                            }
                            if running_children > 0 {
                                pending.push(format!(
                                    "{running_children} delegated subagent task(s) still running"
                                ));
                            }
                            format!(
                                "Task paused: {}. The session resumes automatically as each one finishes — no action needed.",
                                pending.join(" and ")
                            )
                        }
                        // The bound that a churning todo list cannot defeat: a
                        // turn that rewrote words, or ran tools without moving
                        // any todo's state, is not progress, and this is where
                        // the loop stops re-prompting itself for it.
                        "flat" => format!(
                            "Task paused: {goal_flat} continuation turns ran without any todo changing state and without a tool call it had not already made, so the loop stopped repeating itself (round {blocked_round} of this list). Nothing is running now. It re-arms on its own with your next message, the next background notice, or a change to a todo's state."
                        ),
                        _ => format!(
                            "Task paused: the todo list stayed unchanged for {goal_stalls} continuation turns over {waited}s, so the loop stopped waiting for it to move (round {blocked_round} of this list). Nothing is running now. It re-arms on its own with your next message, the next background notice, or a change to a todo's state."
                        ),
                    };
                    // A wait on a running job resolves itself, and the host
                    // reports it live (count, clock, command). Writing it into
                    // the transcript on every wait pushed a note that says "no
                    // action needed" into the history and the model's context,
                    // so the wait stays a lifecycle event; the pauses that do
                    // need the operator keep their note.
                    if reason != "waiting" {
                        inner
                            .store
                            .inject(
                                session,
                                &note_identity("loop-paused", &signature, blocked_round, &pause),
                                &pause,
                                "engine",
                            )
                            .await?;
                    }
                    // A continuation this run already admitted must not outlive
                    // the pause: a queued `goal:` input left behind is promoted by
                    // the next drain and starts a fresh run with fresh counters,
                    // which is how a paused loop used to restart itself and watch
                    // its own bound expire in instalments.
                    for input_id in internal_inputs.iter() {
                        let _ = inner.store.cancel_input(session, input_id).await;
                    }
                } else if running_children > 0 {
                    // A running child is not a bound this Session pauses on: it
                    // is work this Session delegated and no longer has to watch,
                    // and the note that used to name it froze the Session for it.
                    // It is not a continuation either. A completed child admits
                    // no input of its own (AGT-06), so nothing here finishes the
                    // wait, and re-injecting the continuation only re-requests a
                    // provider turn at every pace interval on an unchanged list
                    // until the no-progress bound — a Session that never finishes
                    // instead of one that waits. End this drain: a failed child
                    // still admits its own notice (#2862), and the operator's
                    // next message starts the next run without a pause to lift.
                    for input_id in internal_inputs.iter() {
                        let _ = inner.store.cancel_input(session, input_id).await;
                    }
                    return Ok(());
                } else {
                    // Pace the loop in wall-clock time: the model answers in
                    // seconds, so an unpaced drain re-prompts itself many
                    // times a minute while it is really only waiting. Polling
                    // (unchanged list, tools moving) backs off exponentially;
                    // skipped injections lose nothing because background
                    // completion notifications arrive as promoted inputs
                    // either way.
                    let base = inner.policy().continuation_min_interval_ms();
                    let floor = (base << goal_polls.min(5)) as u128;
                    let waited = goal_last
                        .map(|t| t.elapsed().as_millis())
                        .unwrap_or(u128::MAX);
                    if waited < floor {
                        // Re-entering the provider here with no new input asks
                        // the model the same question again. A model that
                        // answered with a wait line repeats it on every
                        // re-request — the "等待 CI 结论中。" flood — and the
                        // flat/no-progress bounds never run because this branch
                        // returns before they are counted. End the drain with a
                        // single visible pause instead: the next background
                        // notice or operator message re-arms the loop with real
                        // input.
                        inner
                            .store
                            .record(
                                session,
                                "loop.paced",
                                json!({"run_id":run,"waited_ms":waited,"floor_ms":floor}),
                            )
                            .await?;
                        inner
                            .store
                            .inject(
                                session,
                                &format!("loop-paced-{run}"),
                                "Task paused: the model answered with text only and the next continuation is not due yet. Nothing is running now; a background notice or your next message resumes the task.",
                                "engine",
                            )
                            .await?;
                        return Ok(());
                    }
                    goal_last = Some(std::time::Instant::now());
                    goal_iterations += 1;
                    let input_id = continuation_input_id("goal", run, goal_iterations);
                    let admission = inner.store.admit(Input {
agent_references: Default::default(),
command: None,
                            session_id: session.into(), input_id: input_id.clone(),
                            prompt: "Continue the next dependency-ready todo independently of background waits. Choose only tasks whose depends_on prerequisites are completed. Preserve completed operations, make concrete progress, and update the todo list. If no task is runnable, wait for existing completion notifications rather than polling.".into(),
                            delivery: crate::protocol::Delivery::Queue,
                        }).await?;
                    internal_inputs.insert(input_id.clone());
                    inner.store.record(session, "loop.continuation", json!({"run_id":run,"input_id":input_id,"admitted_seq":admission.admitted_seq,"iteration":goal_iterations})).await?;
                    promoted = inner.store.promote_fenced(session, true, lease).await?;
                }
            }
        }
        // An empty completion is a wasted turn: the provider ended its turn
        // with neither text nor tool calls, so nothing advanced. One bounded
        // reminder continues the run; a second consecutive empty completion is
        // a classified closure instead of a silent one.
        let reply_text_empty = reply.content.as_array().is_none_or(|blocks| {
            blocks.iter().all(|block| {
                block["type"] != "text"
                    || block["text"]
                        .as_str()
                        .is_none_or(|text| text.trim().is_empty())
            })
        });
        if reply.needs_tools || !reply_text_empty {
            empty_completions = 0;
        }
        if !reply.needs_tools
            && !text_only
            && promoted.is_empty()
            && !goal_stopped_this_turn
            && reply_text_empty
        {
            if empty_completions == 0 {
                empty_completions += 1;
                let input_id = continuation_input_id("empty", run, 0);
                let admission = inner
                    .store
                    .admit(Input {
agent_references: Default::default(),
command: None,
                        session_id: session.into(),
                        input_id: input_id.clone(),
                        prompt: "Your previous reply contained neither text nor tool calls, so nothing advanced. Continue the task now: act with a tool, or state the final result explicitly.".into(),
                        delivery: crate::protocol::Delivery::Queue,
                    })
                    .await?;
                internal_inputs.insert(input_id);
                inner
                    .store
                    .record(
                        session,
                        "loop.continuation",
                        json!({"run_id":run,"admitted_seq":admission.admitted_seq,"reason":"empty-completion"}),
                    )
                    .await?;
                promoted = inner.store.promote_fenced(session, true, lease).await?;
                record_promotions(inner, session, run, &promoted, lease).await?;
            } else {
                inner
                    .store
                    .record(
                        session,
                        "loop.stopped",
                        json!({"run_id":run,"reason":"empty-completion"}),
                    )
                    .await?;
                return Err(Error::Invalid(
                    "provider returned an empty completion twice".into(),
                ));
            }
        }
        // Task-specific completion check: when a verification command is
        // configured, a run may not finish until it passes. A failure is a
        // classified continuation carrying the bounded output, and the retry
        // budget turns a persistent failure into a classified closure.
        if !reply.needs_tools && !text_only && promoted.is_empty() && !goal_stopped_this_turn {
            let command = inner.verification.lock().await.clone();
            let verify_binding = inner
                .roles
                .lock()
                .await
                .binding("verify")
                .map(str::to_owned);
            // Read once, at the boundary that decides whether this turn may end:
            // the goal's own record is the only authority on whether the
            // operator's outcome is still open.
            let goal_live = inner.store.state(session).await?;
            let goal_active = goal_live["goal"]["status"] == "active";
            let goal_objective = goal_live["goal"]["objective"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if let Some(command) = command {
                // The configured value is a command line, so the check runs
                // through the platform shell inside the sandbox: cmd on
                // Windows, sh elsewhere. bash.exe is not guaranteed to exist or
                // to be reachable there.
                let argv = if cfg!(windows) {
                    json!(["cmd", "/c", command])
                } else {
                    json!(["sh", "-c", command])
                };
                let started_at = now_ms();
                let state = inner.store.state(session).await?;
                let task_before = json!({"goal_revision":state["goal"]["revision"],"todos_revision":state["todos"]["revision"]});
                let source_before = inner.tools.verification_source(&verification_scope).await;
                inner.store.record(session,"verification.started",json!({"run_id":run,"attempt":verification_failures+1,"command":command,"cwd":inner.tools.location(),"started_at":started_at,"source":source_before,"task":task_before})).await?;
                let result = match inner
                    .tools
                    .prepare("run_command", json!({"argv":argv}))
                    .await
                {
                    Err(error) => json!({"error":error.to_string()}),
                    Ok(prepared) => match inner
                        .tools
                        .execute_prepared(prepared, &policy, cancel.child_token(), None)
                        .await
                    {
                        Err(error) => json!({"error":error.to_string()}),
                        Ok(value) => value,
                    },
                };
                let source_after = inner.tools.verification_source(&verification_scope).await;
                let state = inner.store.state(session).await?;
                let task_after = json!({"goal_revision":state["goal"]["revision"],"todos_revision":state["todos"]["revision"]});
                let task_stable = task_before == task_after;
                let source_stable =
                    source_before == source_after && source_after["complete"] == true;
                let command_passed =
                    result.get("error").is_none() && result["exit_code"].as_i64() == Some(0);
                let cancelled = cancel.is_cancelled();
                let accepted = command_passed && source_stable && task_stable && !cancelled;
                // The receipt carries the review state a reviewer reads: it
                // is derived from this run's executed checks, never from the
                // model's account of them.
                let review = crate::verification::Review::of(
                    command_passed,
                    accepted,
                    cancelled,
                    verification_failures,
                );
                let receipt = inner.store.record(session,"verification.completed",json!({"review":review.snapshot(),"run_id":run,"attempt":verification_failures+1,"command":command,"started_at":started_at,"completed_at":now_ms(),"source_before":source_before,"source_after":source_after,"source_stable":source_stable,"task_before":task_before,"task_after":task_after,"task_stable":task_stable,"command_passed":command_passed,"accepted":accepted,"cancelled":cancelled,"result":result})).await?;
                if cancel.is_cancelled() {
                    return Ok(());
                }
                let detail = (!accepted).then(||json!({"result":result,"source_stable":source_stable,"task_stable":task_stable,"note":"A successful exit validates this check only at its recorded source/task scope; changed or unavailable tracked sources or changed task revisions require another check."}).to_string());
                if let Some(detail) = detail {
                    verification_failures += 1;
                    inner
                        .store
                        .record(
                            session,
                            "verification.failed",
                            json!({"run_id":run,"attempt":verification_failures,"receipt_seq":receipt.seq}),
                        )
                        .await?;
                    // One repair chance: the second consecutive failure closes
                    // the run instead of admitting another continuation.
                    if verification_failures >= 2 {
                        inner
                            .store
                            .record(
                                session,
                                "loop.stopped",
                                json!({"run_id":run,"reason":"verification-failed"}),
                            )
                            .await?;
                        return Err(Error::Invalid(
                            "verification failed after the retry budget".into(),
                        ));
                    }
                    let input_id = format!("verify:{run}:{verification_failures}");
                    let admission = inner
                        .store
                        .admit(Input {
                            agent_references: Default::default(),
                            command: None,
                            session_id: session.into(),
                            input_id: input_id.clone(),
                            prompt: format!(
                                "The completion check failed:\n{}\nRepair the cause, then stop.",
                                detail.chars().take(500).collect::<String>()
                            ),
                            delivery: crate::protocol::Delivery::Steer,
                        })
                        .await?;
                    internal_inputs.insert(input_id);
                    inner
                        .store
                        .record(
                            session,
                            "loop.continuation",
                            json!({"run_id":run,"admitted_seq":admission.admitted_seq,"reason":"verification-failed"}),
                        )
                        .await?;
                    promoted = inner.store.promote_fenced(session, true, lease).await?;
                    record_promotions(inner, session, run, &promoted, lease).await?;
                } else {
                    inner
                        .store
                        .record(
                            session,
                            "verification.passed",
                            json!({"run_id":run,"receipt_seq":receipt.seq}),
                        )
                        .await?;
                }
            } else if model_verifications == 0 && !goal_active {
                if let Some(binding) = verify_binding {
                    model_verifications += 1;
                    let state = inner.store.state(session).await?;
                    let body = format!(
                        "Goal:\n{}\n\nTask state:\n{}\n\nReview whether the task is finished.",
                        goal_objective.chars().take(2_000).collect::<String>(),
                        serde_json::to_string(&state)
                            .unwrap_or_default()
                            .chars()
                            .take(6_000)
                            .collect::<String>()
                    );
                    let (provider, resolution) =
                        crate::roles::resolve(&inner.provider(), Some(binding.as_str()));
                    let settlement = crate::roles::Settlement {
                        store: &inner.store,
                        session,
                        run,
                    };
                    let reviewed =
                        crate::roles::review_with(&provider, &settlement, &cancel, &body).await;
                    let (verdict, mut reason) = match &reviewed {
                        Ok(text) => crate::roles::verdict(text),
                        Err(error) => ("unverified", error.chars().take(500).collect()),
                    };
                    if verdict == "fail" && reason.trim().is_empty() {
                        reason = "the verifier did not name the open work".into();
                    }
                    let accepted = verdict == "pass" && !cancel.is_cancelled();
                    let review = match verdict {
                        "pass" => "verified",
                        "fail" => "found",
                        _ => "unverified",
                    };
                    let receipt = inner
                        .store
                        .record(
                            session,
                            "verification.completed",
                            json!({
                                "run_id":run,
                                "attempt":model_verifications,
                                "mode":"model",
                                "binding":resolution.to_evidence(),
                                "identity":provider.identity(),
                                "review":{"state":review,"reason":reason.clone()},
                                "verdict":verdict,
                            }),
                        )
                        .await?;
                    if cancel.is_cancelled() {
                        return Ok(());
                    }
                    if accepted {
                        inner
                            .store
                            .record(
                                session,
                                "verification.passed",
                                json!({"run_id":run,"receipt_seq":receipt.seq,"mode":"model"}),
                            )
                            .await?;
                    } else if verdict == "fail" {
                        verification_failures += 1;
                        inner
                            .store
                            .record(
                                session,
                                "verification.failed",
                                json!({"run_id":run,"attempt":verification_failures,"receipt_seq":receipt.seq,"mode":"model"}),
                            )
                            .await?;
                        let input_id = format!("verify:{run}:model");
                        let admission = inner
                            .store
                            .admit(Input {
                                agent_references: Default::default(),
                                command: None,
                                session_id: session.into(),
                                input_id: input_id.clone(),
                                prompt: format!(
                                    "The independent verify model found the task incomplete:\n{}\nFinish the remaining work or correct the evidence, then stop.",
                                    reason.chars().take(500).collect::<String>()
                                ),
                                delivery: crate::protocol::Delivery::Steer,
                            })
                            .await?;
                        internal_inputs.insert(input_id);
                        inner
                            .store
                            .record(
                                session,
                                "loop.continuation",
                                json!({"run_id":run,"admitted_seq":admission.admitted_seq,"reason":"model-verification-failed"}),
                            )
                            .await?;
                        promoted = inner.store.promote_fenced(session, true, lease).await?;
                        record_promotions(inner, session, run, &promoted, lease).await?;
                    }
                }
            } else if goal_active && goal_open_continuations == 0 {
                // The operator asked for an outcome and the goal is still
                // active: a text-only turn is not the end of it. This is the
                // reported "it listed the work, then stopped" case, and it is
                // bounded exactly like the verification check above — one
                // continuation, then a classified stop — so a model that will
                // not deliver parks visibly instead of being re-prompted.
                goal_open_continuations += 1;
                let input_id = format!("goal-open:{run}:1");
                let admission = inner
                    .store
                    .admit(Input {
                        agent_references: Default::default(),
                        command: None,
                        session_id: session.into(),
                        input_id: input_id.clone(),
                        prompt: format!(
                            "The goal is still active, so this turn is not the end. Deliver the remaining work with tools now, or mark the goal done with the evidence that proves it, or blocked with the external dependency that stops it. \"Too large to do at once\" is not a block. Goal: {goal_objective}"
                        ),
                        delivery: crate::protocol::Delivery::Steer,
                    })
                    .await?;
                internal_inputs.insert(input_id);
                inner
                    .store
                    .record(
                        session,
                        "loop.continuation",
                        json!({"run_id":run,"admitted_seq":admission.admitted_seq,"reason":"goal-open"}),
                    )
                    .await?;
                promoted = inner.store.promote_fenced(session, true, lease).await?;
                record_promotions(inner, session, run, &promoted, lease).await?;
            } else if goal_active {
                inner
                    .store
                    .record(
                        session,
                        "loop.stopped",
                        json!({"run_id":run,"reason":"goal-open"}),
                    )
                    .await?;
            }
        }
        // A text-only turn ends the drain even if the reply still names tools:
        // the surface was withheld, so none of them may run. The pause is
        // visible in history and the next external input re-arms it.
        if (text_only || !reply.needs_tools) && promoted.is_empty() {
            if let Some(allowance) = billed_allowance.filter(|_| billed_allowance_spent) {
                // The budget counts tokens billed across the prompt's turns,
                // which is not how full the context window is: an orchestration
                // prompt can bill tens of millions while its context stays well
                // inside a large window. Naming the quantity keeps a spent
                // billing cap from reading as an exhausted context, and the
                // window's own figures beside it say what the window actually
                // holds against the threshold compaction plans against (#2870).
                let note = format!(
                    "Task paused: this prompt's soft billed-token budget is spent ({billed_tokens_spent} tokens billed over {billed_turns} provider turns against a cap of {allowance}). That is a cumulative billing cap, not the context window: {}. Nothing is running now and it does not resume on its own. Send a message to continue with a fresh budget.",
                    crate::context_trigger::window_note(pressure, compaction_threshold)
                );
                inner
                    .store
                    .inject(session, &format!("prompt-budget-{run}"), &note, "engine")
                    .await?;
            } else if final_turn {
                // A delegated child has no operator to send "continue", so its
                // pause note must not ask for one.
                inner
                    .store
                    .inject(
                        session,
                        &format!("allowance-{run}"),
                        if delegated {
                            crate::subagent::TURN_BOUND_NOTE
                        } else {
                            "Reached the provider turn allowance for this prompt. Send a message to continue."
                        },
                        "engine",
                    )
                    .await?;
            }
            if let Some(replay) = &inner.tool_replay {
                replay.assert_consumed().await?;
            }
            return Ok(());
        }
        if !promoted.is_empty() {
            record_promotions(inner, session, run, &promoted, lease).await?;
            // Synthetic internal admissions are durable, but do not refill the
            // user-input provider allowance. External admissions still do.
            if promoted.iter().any(|event| {
                event.data["input_id"]
                    .as_str()
                    .is_none_or(|id| !internal_inputs.contains(id))
            }) {
                allowance = policy.max_provider_turns();
                reset_allowance = true;
                input_corrections = 0;
                schema_corrections = 0;
                transport_continuations = 0;
                empty_completions = 0;
                context_claim_corrections = 0;
                verification_failures = 0;
                model_verifications = 0;
                repeats.clear();
                // The refusal count is the other half of the same leash: an
                // operator prompt asks for a different approach, so a call that
                // was refused before it must start from zero rather than reach
                // the stop on its next refusal.
                refusals.clear();
                loop_reported.clear();
                goal_iterations = 0;
                goal_stalls = 0;
                goal_flat = 0;
                goal_flat_signature = None;
                goal_signature = None;
            }
        }
        step += 1;
    }
}

async fn saved_rules(inner: &Inner) -> Result<Vec<crate::permission_rules::Rule>, Error> {
    match &inner.shared_permissions {
        Some(binding) => {
            let snapshot = binding.snapshot().await?;
            Ok(snapshot
                .project
                .rules
                .into_iter()
                .map(|record| record.rule)
                .chain(snapshot.patterns.into_iter().map(|pattern| pattern.rule))
                .collect())
        }
        None => {
            inner
                .store
                .saved_rules(inner.tools.location().to_owned())
                .await
        }
    }
}

// Root changes invalidate only actual local sources. A journal cursor carries
// no execution authority: every refresh still enters the fenced transaction.
async fn refresh_shared_permissions(
    inner: &Inner,
    cursor: Option<crate::permission_changefeed::Cursor>,
) -> Result<crate::permission_changefeed::Cursor, Error> {
    let binding = inner
        .shared_permissions
        .as_ref()
        .ok_or_else(|| Error::Invalid("shared permissions are not selected".into()))?;
    binding.snapshot().await?;
    let next = match cursor {
        None => binding.context().observe().await?.cursor,
        Some(cursor) => {
            let page = binding
                .context()
                .changes(crate::permission_changefeed::Input {
                    after: cursor,
                    limit: 256,
                })
                .await?;
            page.cursor
        }
    };
    let sources = inner.permission_sources.lock().unwrap().clone();
    for source in sources {
        let active = {
            let product = inner.product.read().unwrap();
            product
                .bridge
                .as_ref()
                .is_some_and(|bridge| bridge.same_connection(&source.context.bridge))
                && !source.context.authority.cancel.is_cancelled()
                && source
                    .context
                    .bridge
                    .permission_authority(&source.context.source)
                    .is_some()
        };
        if !active {
            // Replaced/withdrawn bridges are cancelled even without a rule
            // change. Failure retains the handle and cursor for a later retry.
            binding.context().retire_source_requests(&source).await?;
            inner
                .permission_sources
                .lock()
                .unwrap()
                .retain(|held| held.context.source != source.context.source);
            continue;
        }
        // Deadlines must settle even without a rule invalidation or a host
        // status call. This also rechecks the captured execution claim.
        binding.context().pending_source_requests(&source).await?;
    }
    // Request replies have their own durable stream, independent of rule
    // changes. Projection is deduplicated and never creates a permission grant.
    project_shared_permission_events(inner).await?;
    Ok(next)
}

async fn project_shared_permission_events(inner: &Inner) -> Result<(), Error> {
    let Some(binding) = &inner.shared_permissions else {
        return Ok(());
    };
    while binding
        .context()
        .project_request_events(&inner.store, 256)
        .await?
        .has_more
    {}
    Ok(())
}

async fn retire_shared_permission_sources(
    inner: &Inner,
    session: &str,
    call: Option<&str>,
) -> Result<(), Error> {
    let Some(binding) = &inner.shared_permissions else {
        return Ok(());
    };
    let sources: Vec<_> = inner
        .permission_sources
        .lock()
        .unwrap()
        .iter()
        .filter(|source| {
            source.context.source.session_id == session
                && call.is_none_or(|call| source.context.source.call_id == call)
        })
        .cloned()
        .collect();
    for source in &sources {
        binding.context().retire_source_requests(source).await?;
    }
    // Retain handles until all Root cancellations committed, so a failed
    // cleanup remains retryable and blocks the durable completion boundary.
    inner.permission_sources.lock().unwrap().retain(|source| {
        !sources
            .iter()
            .any(|retired| retired.context.source == source.context.source)
    });
    project_shared_permission_events(inner).await
}

// Saved rules can change during a running turn. This is the provider boundary's
// diagnostic snapshot; each actual assertion still obtains its own native decision.
async fn permission_profile(inner: &Inner, policy: &Policy) -> Result<Value, Error> {
    let workspace = inner.tools.location();
    let saved = saved_rules(inner).await?;
    let mut profile = json!({
        "semantics": "native-permission-snapshot-v1",
        "snapshot": "provider-boundary",
        "workspace": workspace,
        "policy": policy.descriptor(),
        "boundary": inner.tools.authority_descriptor(),
        "saved": saved,
    });
    if let Some(binding) = &inner.shared_permissions {
        let snapshot = binding.snapshot().await?;
        profile["shared"] = json!({"authority":snapshot.project.authority,"project":snapshot.project.project,"directory":snapshot.directory,"workspace_id":snapshot.workspace_id});
    }
    Ok(profile)
}

/// Tell a delegating Session that a background child failed, and wake it.
///
/// A failed child leaves nothing to read by the time the parent notices, so the
/// notice names the child, carries the child's own words (bounded) and points at
/// `task_result` for the rest. A completed child admits nothing on purpose:
/// AGT-06 measured that, and its answer is read on demand.
async fn notify_child_failure(inner: &Arc<Inner>, parent: &str, child: &str, error: &str) {
    // A failed child usually leaves no assistant text, so the only record of
    // *why* it failed is its own terminal event: read it back instead of
    // notifying the parent with an empty reason.
    let reason = if error.trim().is_empty() {
        match inner.store.latest_event(child, "stop_failure").await {
            Ok(Some(event)) => event
                .data
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            _ => String::new(),
        }
    } else {
        error.to_owned()
    };
    if let Ok(Some(admitted)) = inner
        .store
        .admit_subagent_failure(parent, child, &reason)
        .await
    {
        let _ = notify_admission(
            inner,
            parent,
            &admitted,
            "subagent.failure_wake_failed",
            json!({"subagent_id": child}),
        )
        .await;
    }
}

async fn notify_admission(
    inner: &Inner,
    session: &str,
    admitted: &Admission,
    event: &str,
    data: Value,
) -> Result<(), Error> {
    if !admitted.pending || inner.stop.is_cancelled() {
        return Ok(());
    }
    let commands = inner
        .actors
        .lock()
        .await
        .get(session)
        .map(|actor| actor.commands.clone());
    let Some(commands) = commands else {
        inner.store.record(session, event, data).await?;
        return Ok(());
    };
    tokio::select! {biased;_=inner.stop.cancelled()=>{},result=commands.send(Command::Wake(false))=>{if result.is_err(){inner.store.record(session,event,data).await?;}}}
    Ok(())
}
async fn start_cron(
    inner: &Arc<Inner>,
    session: &str,
    run: &str,
    call: &str,
    prepared: &Prepared,
) -> Result<Result<Value, ToolError>, Error> {
    let input = crate::cron::Input::parse(prepared.input().clone())
        .map_err(|_| Error::Invalid("invalid cron input".into()))?;
    let anchor = chrono::Local::now();
    let anchor_ms = anchor.timestamp_millis() as u64;
    let first = match crate::cron::next(input.cron.clone(), anchor).await {
        Ok(next) => next.timestamp_millis() as u64,
        Err(error) => return Ok(Err(ToolError::External(error.to_string()))),
    };
    let expires = anchor_ms.saturating_add(crate::cron::LIFETIME_MS);
    if first >= expires {
        return Ok(Err(ToolError::External(
            "cron has no occurrence within seven-day lifetime".into(),
        )));
    }
    let mut timers = inner.timers.lock().await;
    timers.retain(|_, timer| !timer.join.is_finished());
    let mut crons = inner.crons.lock().await;
    crons.retain(|_, cron| !cron.join.is_finished());
    if timers.len() + crons.len() >= 64
        || timers
            .values()
            .chain(crons.values())
            .filter(|timer| timer.session == session)
            .count()
            >= 8
    {
        return Ok(Err(ToolError::External(
            "schedule capacity exceeded".into(),
        )));
    }
    let pattern = input.cron.clone();
    let recurring = input.recurring;
    let data = inner
        .store
        .create_cron(
            session,
            run,
            call,
            inner.tools.location(),
            input,
            first..expires,
        )
        .await?;
    let id = data["cron_id"]
        .as_str()
        .ok_or_else(|| Error::Invalid("cron id missing".into()))?
        .to_owned();
    if data["state"] != "scheduled" || crons.contains_key(&id) {
        return Ok(Ok(data));
    }
    let next = data["first_occurrence_ms"]
        .as_u64()
        .ok_or_else(|| Error::Invalid("cron occurrence missing".into()))?;
    let expires = data["expires_at_ms"]
        .as_u64()
        .ok_or_else(|| Error::Invalid("cron lifetime missing".into()))?;
    drop(crons);
    let background = spawn_cron_task(
        inner,
        session.to_owned(),
        id.clone(),
        pattern,
        recurring,
        next,
        expires,
    );
    let mut crons = inner.crons.lock().await;
    crons.insert(id, background);
    Ok(Ok(data))
}

/// (Re-)arm a durable cron from stored schedule fields. Shared by the
/// create path and process restart adoption.
#[allow(clippy::too_many_arguments)]
fn spawn_cron_task(
    inner: &Arc<Inner>,
    source: String,
    cron_id: String,
    pattern: String,
    recurring: bool,
    mut next: u64,
    expires: u64,
) -> Background {
    let anchor = chrono::Local::now();
    let anchor_ms = anchor.timestamp_millis() as u64;
    let clock = tokio::time::Instant::now();
    let cancel = inner.stop.child_token();
    let rearm = cancel.child_token();
    let token = cancel.clone();
    let rearm_token = rearm.clone();
    let owner = inner.clone();
    let background_source = source.clone();
    let source = source.clone();
    let join = tokio::spawn(async move {
        let result=async {
            loop {
                let deadline=clock+std::time::Duration::from_millis(next.saturating_sub(anchor_ms));
                let end=clock+std::time::Duration::from_millis(expires.saturating_sub(anchor_ms));
                tokio::select!{biased;_=token.cancelled()=>{owner.store.close_cron(&source,&cron_id,"cancelled").await?;return Ok::<_,Error>(());},_=rearm_token.cancelled()=>{return Ok(());},_=tokio::time::sleep_until(end)=>{owner.store.close_cron(&source,&cron_id,"expired").await?;return Ok(());},_=tokio::time::sleep_until(deadline)=>{}}
                if token.is_cancelled(){owner.store.close_cron(&source,&cron_id,"cancelled").await?;return Ok(());}
                let logical_now=anchor_ms.saturating_add(clock.elapsed().as_millis().min(u64::MAX as u128) as u64);
                if logical_now>=expires{owner.store.close_cron(&source,&cron_id,"expired").await?;return Ok(());}
                if let Some(admitted)=owner.store.fire_cron(&source,&cron_id,next).await? {notify_admission(&owner,&source,&admitted,"cron.wake_failed",json!({"cron_id":cron_id,"input_id":admitted.input_id})).await?;}
                if !recurring{return Ok(());}
                // Advance from current logical time, not from the prior tick:
                // suspension never floods the inbox with a catch-up burst.
                let advance_after=anchor_ms.saturating_add(clock.elapsed().as_millis().min(u64::MAX as u128) as u64);
                let after=chrono::Local.timestamp_millis_opt(advance_after as i64).single().ok_or_else(||Error::Invalid("cron clock out of range".into()))?;
                next=crate::cron::next(pattern.clone(),after).await?.timestamp_millis() as u64;
                owner.store.record(&source,"cron.next",json!({"cron_id":cron_id,"next_occurrence_ms":next,"advanced_after_ms":advance_after})).await?;
            }
        }.await;
        if let Err(error) = result {
            let _ = owner.store.close_cron(&source, &cron_id, "failed").await;
            let _ = owner
                .store
                .record(
                    &source,
                    "cron.failed",
                    json!({"cron_id":cron_id,"message":error.to_string()}),
                )
                .await;
        }
    });
    Background {
        session: background_source,
        cancel,
        rearm,
        join,
    }
}

/// Edit one schedule in place: the id, its request key, and its fired/skipped
/// history survive; only the definition moves. The armed loop is swapped
/// through the rearm token, so the old loop exits without resolving the
/// schedule it no longer defines.
async fn create_operator_cron(
    inner: &Arc<Inner>,
    session: &str,
    name: Option<String>,
    input: crate::cron::Input,
) -> Result<Value, Error> {
    let input = crate::cron::Input::parse(serde_json::to_value(input)?)
        .map_err(|_| Error::Invalid("cron input is invalid".into()))?;
    let name = match name {
        Some(raw) => {
            let trimmed = raw.trim().to_owned();
            if trimmed.len() > 160 {
                return Err(Error::Invalid("cron name is too long".into()));
            }
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        }
        None => None,
    };
    let anchor = chrono::Local::now();
    let anchor_ms = anchor.timestamp_millis() as u64;
    let first = crate::cron::next(input.cron.clone(), anchor)
        .await?
        .timestamp_millis() as u64;
    let expires = anchor_ms.saturating_add(crate::cron::LIFETIME_MS);
    if first >= expires {
        return Err(Error::Invalid(
            "cron has no occurrence within seven-day lifetime".into(),
        ));
    }
    let mut timers = inner.timers.lock().await;
    timers.retain(|_, timer| !timer.join.is_finished());
    let mut crons = inner.crons.lock().await;
    crons.retain(|_, cron| !cron.join.is_finished());
    if timers.len() + crons.len() >= 64
        || timers
            .values()
            .chain(crons.values())
            .filter(|timer| timer.session == session)
            .count()
            >= 8
    {
        return Err(Error::Invalid("schedule capacity exceeded".into()));
    }
    drop(crons);
    drop(timers);
    let pattern = input.cron.clone();
    let recurring = input.recurring;
    let data = inner
        .store
        .create_operator_cron(session, inner.tools.location(), name, input, first..expires)
        .await?;
    let id = data["cron_id"]
        .as_str()
        .ok_or_else(|| Error::Invalid("cron id missing".into()))?
        .to_owned();
    let next = data["first_occurrence_ms"]
        .as_u64()
        .ok_or_else(|| Error::Invalid("cron occurrence missing".into()))?;
    let expires = data["expires_at_ms"]
        .as_u64()
        .ok_or_else(|| Error::Invalid("cron lifetime missing".into()))?;
    let background = spawn_cron_task(
        inner,
        session.to_owned(),
        id.clone(),
        pattern,
        recurring,
        next,
        expires,
    );
    inner.crons.lock().await.insert(id.clone(), background);
    Ok(inner
        .store
        .crons(session)
        .await?
        .into_iter()
        .find(|row| row["cron_id"].as_str() == Some(id.as_str()))
        .unwrap_or(data))
}

async fn edit_cron(
    inner: &Arc<Inner>,
    session: &str,
    change: crate::cron::Change,
) -> Result<Value, Error> {
    let rows = inner.store.crons(session).await?;
    let Some(listed) = rows
        .into_iter()
        .find(|row| row["cron_id"].as_str() == Some(change.id.as_str()))
    else {
        return Err(Error::Invalid("cron not found in this Session".into()));
    };
    if listed["state"].as_str() != Some("scheduled") {
        return Err(Error::Invalid("only a scheduled cron can be edited".into()));
    }
    let mut input = listed["input"].clone();
    if let Some(prompt) = &change.prompt {
        input["prompt"] = json!(prompt);
    }
    if let Some(pattern) = &change.cron {
        input["cron"] = json!(pattern);
    }
    if let Some(recurring) = change.recurring {
        input["recurring"] = json!(recurring);
    }
    if let Some(delivery) = &change.delivery {
        input["delivery"] = json!(delivery);
    }
    let input = crate::cron::Input::parse(input)
        .map_err(|_| Error::Invalid("edited cron input is invalid".into()))?;
    let anchor = chrono::Local::now();
    let anchor_ms = anchor.timestamp_millis() as u64;
    let first = crate::cron::next(input.cron.clone(), anchor)
        .await?
        .timestamp_millis() as u64;
    let expires = anchor_ms.saturating_add(crate::cron::LIFETIME_MS);
    if first >= expires {
        return Err(Error::Invalid(
            "cron has no occurrence within seven-day lifetime".into(),
        ));
    }
    let pattern = input.cron.clone();
    let recurring = input.recurring;
    let id = change.id.clone();
    inner
        .store
        .edit_cron(session, &change.id, input, first..expires)
        .await?;
    let previous = inner.crons.lock().await.remove(&change.id);
    if let Some(previous) = previous {
        previous.rearm.cancel();
        let _ = previous.join.await;
    }
    let background = spawn_cron_task(
        inner,
        session.to_owned(),
        id.clone(),
        pattern,
        recurring,
        first,
        expires,
    );
    inner.crons.lock().await.insert(id, background);
    Ok(inner
        .store
        .crons(session)
        .await?
        .into_iter()
        .find(|row| row["cron_id"].as_str() == Some(change.id.as_str()))
        .unwrap_or(listed))
}
/// Stop every in-process task a Session owns, before its rows are deleted.
async fn stop_session(inner: &Arc<Inner>, session: &str) {
    let (jobs, timers, crons) = tokio::join!(
        take_session_background(&inner.jobs, session),
        take_session_background(&inner.timers, session),
        take_session_background(&inner.crons, session),
    );
    inner.started.lock().await.remove(session);
    inner.terminals.close_session(session).await;
    let backgrounds = jobs
        .into_iter()
        .chain(timers)
        .chain(crons)
        .collect::<Vec<_>>();
    for background in &backgrounds {
        background.cancel.cancel();
    }
    for background in backgrounds {
        let _ = background.join.await;
    }
}

/// Take the background tasks of one Session out of an id-keyed table.
async fn take_session_background(
    table: &Mutex<HashMap<String, Background>>,
    session: &str,
) -> Vec<Background> {
    let mut table = table.lock().await;
    let keys = table
        .iter()
        .filter(|(_, background)| background.session == session)
        .map(|(key, _)| key.clone())
        .collect::<Vec<_>>();
    keys.into_iter()
        .filter_map(|key| table.remove(&key))
        .collect()
}

async fn cancel_cron(inner: &Inner, session: &str, id: &str) -> Result<bool, Error> {
    let token = inner
        .crons
        .lock()
        .await
        .get(id)
        .filter(|cron| cron.session == session)
        .map(|cron| cron.cancel.clone());
    let Some(token) = token else {
        return Ok(false);
    };
    let accepted = inner.store.close_cron(session, id, "cancelled").await?;
    if accepted {
        token.cancel();
    }
    Ok(accepted)
}

async fn start_wakeup(
    inner: &Arc<Inner>,
    session: &str,
    run: &str,
    call: &str,
    prepared: &Prepared,
) -> Result<Result<Value, ToolError>, Error> {
    let input = crate::wakeup::Input::parse(prepared.input().clone())
        .map_err(|_| Error::Invalid("invalid wakeup input".into()))?;
    let mut timers = inner.timers.lock().await;
    timers.retain(|_, timer| !timer.join.is_finished());
    let mut crons = inner.crons.lock().await;
    crons.retain(|_, cron| !cron.join.is_finished());
    if timers.len() + crons.len() >= 64
        || timers
            .values()
            .chain(crons.values())
            .filter(|timer| timer.session == session)
            .count()
            >= 8
    {
        return Ok(Err(ToolError::External("wakeup capacity exceeded".into())));
    }
    drop(crons);
    let data = inner
        .store
        .create_wakeup(session, run, call, inner.tools.location(), input)
        .await?;
    let id = data["timer_id"]
        .as_str()
        .ok_or_else(|| Error::Invalid("timer id missing".into()))?
        .to_owned();
    if data["state"] != "scheduled" || timers.contains_key(&id) {
        return Ok(Ok(data));
    }
    drop(timers);
    let background = arm_wakeup(
        inner,
        session.to_owned(),
        id.clone(),
        data["due_at_ms"].as_u64().unwrap_or(now_ms()),
    );
    let mut timers = inner.timers.lock().await;
    timers.insert(id, background);
    Ok(Ok(data))
}
/// What a peer's persisted task state says, as far as a peer may trust it.
///
/// `unknown` is not `completed`: a Session that never recorded a goal or a
/// checklist says nothing about whether it finished, and the spec is explicit
/// that a peer's task record is not proof of live work either way.
fn task_observation(state: &Value) -> &'static str {
    crate::state::observation(
        state.get("todos").and_then(|value| value.get("value")),
        state.get("goal").and_then(|value| value.get("value")),
    )
}

/// A store failure inside a coordination tool reads as an external fault: the
/// model asked a question about other Sessions, not about this Session's data.
fn external(error: crate::protocol::Error) -> ToolError {
    ToolError::External(error.to_string())
}

/// Resolve a peer by Session id or `@id` within `root`.
///
/// A prefix is accepted only while it is unique: guessing between two Sessions
/// would deliver mail to the wrong conversation, which is worse than refusing.
/// The project a peer lookup is bounded to: the checkout every worktree of a
/// repository shares. A Session placed before that identity existed falls back
/// to its placement root until the runtime backfills it.
async fn peer_scope(inner: &Inner, session: &str) -> Result<String, ToolError> {
    let root = inner
        .store
        .location(session)
        .await
        .map_err(external)?
        .unwrap_or_default();
    let project = inner
        .store
        .session_project(session)
        .await
        .map_err(external)?;
    Ok(project
        .filter(|project| !project.is_empty())
        .unwrap_or(root))
}

/// One catalog row's project, with the placement root as the fallback for a row
/// written before project identity existed.
fn row_project(row: &Value) -> Option<&str> {
    row.get("project")
        .and_then(Value::as_str)
        .filter(|project| !project.is_empty())
        .or_else(|| row.get("location").and_then(Value::as_str))
}

async fn resolve_peer(inner: &Arc<Inner>, scope: &str, to: &str) -> Result<String, ToolError> {
    let needle = to.trim().trim_start_matches('@');
    if needle.is_empty() {
        return Err(ToolError::InvalidInput);
    }
    let mut matches = Vec::new();
    for row in inner.store.session_catalog().await.map_err(external)? {
        if row_project(&row) != Some(scope) {
            continue;
        }
        let Some(id) = row.get("session_id").and_then(Value::as_str) else {
            continue;
        };
        if id == needle || id.starts_with(needle) {
            matches.push(id.to_string());
        }
    }
    match matches.len() {
        1 => Ok(matches.remove(0)),
        0 => Err(ToolError::External(format!(
            "no Session in this project matches \"{to}\""
        ))),
        count => Err(ToolError::External(format!(
            "\"{to}\" matches {count} Sessions; pass the full Session id"
        ))),
    }
}

/// Whether a peer looks like it is doing something worth waking.
///
/// The same observations `list_sessions` reports, so the two tools cannot
/// disagree about a peer: live execution, unfinished recorded work, or a
/// background job still queued or running.
async fn peer_is_working(inner: &Arc<Inner>, peer: &str) -> Result<bool, Error> {
    let snapshot = inner.store.snapshot_with_metadata(peer, true).await?;
    if !snapshot.get("active_run").is_none_or(Value::is_null) {
        return Ok(true);
    }
    if inner
        .store
        .jobs(peer)
        .await?
        .iter()
        .any(|job| matches!(job["state"].as_str(), Some("queued" | "running")))
    {
        return Ok(true);
    }
    Ok(task_observation(&inner.store.state(peer).await?) == "unfinished")
}

/// Deliver one attributed message into a peer's durable inbox.
///
/// Delivery and execution stay separate, as `specs/v2/session-messaging.md`
/// requires: the mail is admitted either way, and only the chosen wake policy
/// asks for a drain.
async fn send_peer_message(
    inner: &Arc<Inner>,
    session: &str,
    prepared: &Prepared,
) -> Result<Value, ToolError> {
    /// Bounded so one caller cannot flood a peer's inbox.
    const MAX_INBOUND_QUEUE: usize = 16;
    /// How many replies one message may receive. Two Sessions answering each
    /// other is the loop this bounds; one answer per request ends it.
    const MAX_REPLIES_PER_MESSAGE: usize = 1;
    let input = prepared.input();
    let to = input.get("to").and_then(Value::as_str).unwrap_or_default();
    let message = input
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if message.is_empty() {
        return Err(ToolError::InvalidInput);
    }
    let delivery = match input.get("delivery").and_then(Value::as_str) {
        None | Some("steer") => Delivery::Steer,
        Some("queue") => Delivery::Queue,
        Some(other) => {
            return Err(ToolError::External(format!(
                "unknown delivery \"{other}\"; use steer or queue"
            )));
        }
    };
    let wake = input
        .get("wake")
        .and_then(Value::as_str)
        .unwrap_or("if_active");
    let reason = input
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let scope = peer_scope(inner, session).await?;
    let target = resolve_peer(inner, &scope, to).await?;
    if target == session {
        return Err(ToolError::External(
            "a Session cannot send a coordination message to itself".into(),
        ));
    }
    if let Err(denied) = peer_allowed(inner, "send_message", &target) {
        return Err(ToolError::External(denied));
    }
    let pending = inner
        .store
        .pending_inputs(&target, None, MAX_INBOUND_QUEUE + 1)
        .await
        .map_err(external)?;
    let queued = pending["inputs"].as_array().map(Vec::len).unwrap_or(0);
    if queued >= MAX_INBOUND_QUEUE {
        let detail = format!(
            "{target} already has {queued} messages waiting; let it catch up instead of queueing more"
        );
        // The refusal is durable: the stop reason survives the turn, so the
        // sender's ledger shows why the mail never landed.
        inner
            .store
            .record_peer_refusal(
                session,
                &target,
                None,
                crate::peer::STOP_INBOUND_FULL,
                &detail,
            )
            .await
            .map_err(external)?;
        return Err(ToolError::External(detail));
    }
    // A reply names the message it answers, so the recipient can tell a
    // follow-up from a fresh request. The id is the receipt a previous
    // `send_message` returned; an id this Session never received is refused
    // rather than written into the prompt, because a reply to a message that
    // does not exist reads as a real thread and is not one.
    let in_reply_to = input
        .get("in_reply_to")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty());
    if let Some(receipt) = in_reply_to {
        if !inner
            .store
            .peer_receipt_exists(session, &target, receipt)
            .await
            .map_err(external)?
        {
            return Err(ToolError::External(format!(
                "no message {receipt} was sent to this Session by {target}; a reply must answer a real receipt"
            )));
        }
        // A loop is two Sessions answering each other forever. The cheapest
        // honest bound is per message: one request is answered once. The
        // budget is a counted query over durable inbox rows, so it survives a
        // restart, and the refusal is recorded as the loop's stop reason.
        let already = inner
            .store
            .peer_reply_count(&target, receipt)
            .await
            .map_err(external)?;
        if already >= MAX_REPLIES_PER_MESSAGE as u64 {
            let detail = format!(
                "{receipt} already has {already} reply; a second one is how two Sessions loop. Send a new message without in_reply_to if the thread has moved on"
            );
            inner
                .store
                .record_peer_refusal(
                    session,
                    &target,
                    Some(receipt),
                    crate::peer::STOP_REPLY_BUDGET,
                    &detail,
                )
                .await
                .map_err(external)?;
            return Err(ToolError::External(detail));
        }
    }
    let working = match wake {
        "never" | "always" => false,
        _ => peer_is_working(inner, &target).await.map_err(external)?,
    };
    let requested = wake_requested(wake, working, &reason)
        .map_err(|reason| ToolError::External(reason.to_string()))?;
    // Attribution is part of the prompt: the recipient's history is the one
    // place every provider will show it, and the model must be able to tell a
    // peer's request from its operator's instruction. A reply carries its
    // target message the same way, so the thread is readable in the transcript
    // rather than only in a side table.
    let prompt = match in_reply_to {
        Some(receipt) => format!("Message from Session {session} (reply to {receipt}):\n{message}"),
        None => format!("Message from Session {session}:\n{message}"),
    };
    let admission = inner
        .store
        .admit_peer_message(
            session,
            in_reply_to,
            Input {
                agent_references: Default::default(),
                command: None,
                session_id: target.clone(),
                input_id: format!("msg_{}", uuid::Uuid::new_v4()),
                prompt,
                delivery,
            },
        )
        .await
        .map_err(external)?;
    if requested {
        wake_session(inner, &target, false)
            .await
            .map_err(external)?;
    }
    // `receipt` is the id a reply has to name. Without it the sender cannot
    // answer a specific message, which is what `in_reply_to` requires.
    let receipt = PeerReceipt {
        session_id: target,
        receipt: admission.input_id,
        duplicate: admission.duplicate,
        wake: if requested {
            PeerWake::Requested
        } else {
            PeerWake::NotRequested
        },
        reason: (!reason.is_empty()).then_some(reason),
        reply_to: in_reply_to.map(str::to_owned),
    };
    serde_json::to_value(receipt).map_err(|_| ToolError::InvalidInput)
}

/// Whether this Session may act on that peer, judged per target.
///
/// The peer is the resource, so a rule can allow one neighbour and deny another.
/// Only an explicit rule stops the call: the tool itself already passed its own
/// permission gate, and treating the policy's default as a denial here would
/// make coordination impossible without a rule nobody knew to write. Whether a
/// reply's `receipt` names real mail is answered by the store's
/// `peer_receipt_exists`, which checks the durable sender column (and the
/// prompt attribution of mail admitted before the column existed).
fn peer_allowed(inner: &Arc<Inner>, tool: &str, target: &str) -> Result<(), String> {
    // Only an explicit rule stops the call: the tool itself already passed its
    // own permission gate, and the policy's default for a name it has never
    // seen would otherwise make coordination impossible.
    match inner.policy().rule_denies(tool, target) {
        true => Err(format!("{target} is denied by this Session's permissions")),
        false => Ok(()),
    }
}

/// Whether the chosen policy asks for execution.
///
/// `wake: always` is the one case that can be refused: asking a peer to start
/// work needs a stated reason, and the spec is explicit that a similar title is
/// not one.
fn wake_requested(policy: &str, peer_working: bool, reason: &str) -> Result<bool, &'static str> {
    match policy {
        "never" => Ok(false),
        "always" => match reason.trim().is_empty() {
            true => Err(
                "wake: always needs a reason: explicit direction, an unresolved dependency, or unfinished shared work",
            ),
            false => Ok(true),
        },
        // `if_active` and any unset value follow what the peer is doing.
        _ => Ok(peer_working),
    }
}

/// A bounded window of a peer's recent transcript, text only.
async fn read_peer_context(
    inner: &Arc<Inner>,
    session: &str,
    prepared: &Prepared,
) -> Result<Value, ToolError> {
    /// Characters one read may return: enough for findings, not a transcript
    /// dump that would spend the caller's whole window on someone else's turn.
    const CONTEXT_CHARS: usize = 20_000;
    let input = prepared.input();
    let to = input.get("to").and_then(Value::as_str).unwrap_or_default();
    let limit = input
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(12)
        .clamp(1, 40) as usize;
    let scope = peer_scope(inner, session).await?;
    let target = resolve_peer(inner, &scope, to).await?;
    if let Err(denied) = peer_allowed(inner, "read_session_context", &target) {
        return Err(ToolError::External(denied));
    }
    let snapshot = inner.store.snapshot(&target).await.map_err(external)?;
    let title = snapshot
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let messages = snapshot["messages"].as_array().cloned().unwrap_or_default();
    let mut text = String::new();
    for message in messages.iter().rev().take(limit).rev() {
        let role = message.get("role").and_then(Value::as_str).unwrap_or("?");
        let body = message_text(message);
        if body.is_empty() {
            continue;
        }
        text.push_str(&format!("{role}: {body}\n"));
    }
    let truncated = text.chars().count() > CONTEXT_CHARS;
    let text = text.chars().take(CONTEXT_CHARS).collect::<String>();
    Ok(json!({
        "sessionID": target,
        "title": title,
        "text": text,
        "truncated": truncated,
    }))
}

/// The readable text of one projected message, without tool schemas or media.
fn message_text(message: &Value) -> String {
    let Some(content) = message.get("content") else {
        return String::new();
    };
    if let Some(text) = content.as_str() {
        return text.to_string();
    }
    content
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Peers in the same project, with what this engine can honestly observe.
///
/// Discovery stays separate from starting model execution: nothing here admits
/// mail or wakes a Session. `specs/v2/session-messaging.md` holds the contract.
async fn list_peer_sessions(
    inner: &Inner,
    session: &str,
    prepared: &Prepared,
) -> Result<Value, ToolError> {
    const PEER_LIMIT: usize = 50;
    let input = prepared.input();
    let include_history = input
        .get("includeHistory")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let search = input
        .get("search")
        .and_then(Value::as_str)
        .map(str::to_lowercase);
    let directory = input.get("directory").and_then(Value::as_str);
    let (project, rows) = inner.store.peer_sessions(session).await.map_err(external)?;
    let mut peers: Vec<Value> = Vec::new();
    for row in rows {
        let Some(id) = row.get("id").and_then(Value::as_str) else {
            continue;
        };
        if let Some(directory) = directory {
            let location = row
                .get("location")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !location.starts_with(directory) {
                continue;
            }
        }
        let title = row
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if search
            .as_ref()
            .is_some_and(|needle| !title.to_lowercase().contains(needle))
        {
            continue;
        }
        let busy = row.get("busy").and_then(Value::as_bool).unwrap_or(false);
        // The listing carries the same two state values the projection reads,
        // so `task_observation` and the objective fallback stay one rule.
        let state = json!({
            "todos": {"value": row.get("todos").cloned().unwrap_or(Value::Null)},
            "goal": {"value": row.get("goal").cloned().unwrap_or(Value::Null)},
        });
        let task = task_observation(&state);
        // "Prioritizing active execution or unfinished work" means idle
        // history stays out of the default answer. A parked checklist is still
        // worth seeing, labeled as parked rather than as unfinished work.
        if !include_history && !busy && !matches!(task, "unfinished" | "parked") {
            continue;
        }
        let objective = state["goal"]["value"]["objective"]
            .as_str()
            .or_else(|| {
                state["todos"]["value"]["todos"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .find(|todo| {
                        !matches!(todo["status"].as_str(), Some("completed" | "cancelled"))
                    })
                    .and_then(|todo| todo["content"].as_str())
            })
            .unwrap_or_default()
            .to_string();
        peers.push(json!({
            "id": id,
            "title": title,
            "parentID": row.get("parentID").cloned().unwrap_or(Value::Null),
            "execution": if busy { "busy" } else { "idle" },
            "task": task,
            "lastActivity": row.get("lastActivity").cloned().unwrap_or(Value::Null),
            "backgroundJobs": row.get("backgroundJobs").cloned().unwrap_or(Value::Null),
            "objective": (!objective.is_empty()).then_some(objective),
        }));
    }
    // The caller is looking for someone to coordinate with, so live work sorts
    // ahead of actionable work, which sorts ahead of parked work; recency
    // breaks the ties. A parked peer still appears, but does not outrank a peer
    // whose checklist has something to run.
    peers.sort_by(|a, b| {
        let rank = |row: &Value| match (row["execution"].as_str(), row["task"].as_str()) {
            (Some("busy"), _) => 0,
            (_, Some("unfinished")) => 1,
            (_, Some("parked")) => 2,
            _ => 3,
        };
        rank(a).cmp(&rank(b)).then_with(|| {
            b["lastActivity"]
                .as_u64()
                .unwrap_or(0)
                .cmp(&a["lastActivity"].as_u64().unwrap_or(0))
        })
    });
    peers.truncate(PEER_LIMIT);
    // An empty list is not the same answer as "the store is empty": peers are
    // deliberately limited to this project, and a Session started elsewhere
    // lives in another ledger file. Saying so stops the caller from concluding
    // its own history was lost and going looking on the disk for it.
    let note = if peers.is_empty() {
        Some(format!(
            "No peer sessions in this project ({project}). Other projects keep their own \
             ledgers; `miao session find <id>` locates a session started elsewhere."
        ))
    } else {
        None
    };
    Ok(json!({ "sessions": peers, "note": note }))
}

async fn cancel_wakeup(inner: &Inner, session: &str, id: &str) -> Result<bool, Error> {
    let token = inner
        .timers
        .lock()
        .await
        .get(id)
        .filter(|timer| timer.session == session)
        .map(|timer| timer.cancel.clone());
    let Some(token) = token else {
        return Ok(false);
    };
    let accepted = inner.store.close_wakeup(session, id, "cancelled").await?;
    if accepted {
        token.cancel();
    }
    Ok(accepted)
}

/// Edit one wakeup in place: the id and its history survive, and the due
/// time is recomputed from the edited delay. The armed timer swaps through
/// the rearm token, so the old timer exits without resolving.
async fn edit_wakeup(
    inner: &Arc<Inner>,
    session: &str,
    change: crate::wakeup::Change,
) -> Result<Value, Error> {
    let rows = inner.store.wakeups(session).await?;
    let Some(listed) = rows
        .into_iter()
        .find(|row| row["timer_id"].as_str() == Some(change.timer_id.as_str()))
    else {
        return Err(Error::Invalid("wakeup not found in this Session".into()));
    };
    if listed["state"].as_str() != Some("scheduled") {
        return Err(Error::Invalid(
            "only a scheduled wakeup can be edited".into(),
        ));
    }
    let mut input = listed["input"].clone();
    if let Some(prompt) = &change.prompt {
        input["prompt"] = json!(prompt);
    }
    if let Some(delay) = change.delay_seconds {
        input["delaySeconds"] = json!(delay);
    }
    if let Some(delivery) = &change.delivery {
        input["delivery"] = json!(delivery);
    }
    let input = crate::wakeup::Input::parse(input)
        .map_err(|_| Error::Invalid("edited wakeup input is invalid".into()))?;
    let due = now_ms().saturating_add(input.delay_seconds * 1000);
    let id = change.timer_id.clone();
    inner
        .store
        .edit_wakeup(session, &change.timer_id, input, due)
        .await?;
    let previous = inner.timers.lock().await.remove(&change.timer_id);
    if let Some(previous) = previous {
        previous.rearm.cancel();
        let _ = previous.join.await;
    }
    let background = arm_wakeup(inner, session.to_owned(), id.clone(), due);
    inner.timers.lock().await.insert(id, background);
    Ok(inner
        .store
        .wakeups(session)
        .await?
        .into_iter()
        .find(|row| row["timer_id"].as_str() == Some(change.timer_id.as_str()))
        .unwrap_or(listed))
}

/// (Re-)arm a durable wakeup from its stored due time. Shared by the
/// schedule tool path and process restart adoption.
fn arm_wakeup(inner: &Arc<Inner>, source: String, timer_id: String, due_at_ms: u64) -> Background {
    let delay = due_at_ms.saturating_sub(now_ms());
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(delay);
    let cancel = inner.stop.child_token();
    let rearm = cancel.child_token();
    let token = cancel.clone();
    let rearm_token = rearm.clone();
    let owner = inner.clone();
    let timer_id = timer_id.clone();
    let background_source = source.clone();
    let join = tokio::spawn(async move {
        let result=async {
            tokio::select!{biased;_=token.cancelled()=>{owner.store.close_wakeup(&source,&timer_id,"cancelled").await?;return Ok::<_,Error>(());},_=rearm_token.cancelled()=>{return Ok(());},_=tokio::time::sleep_until(deadline)=>{}}
            if token.is_cancelled(){owner.store.close_wakeup(&source,&timer_id,"cancelled").await?;return Ok(());}
            if let Some(admitted)=owner.store.fire_wakeup(&source,&timer_id).await? {
                notify_admission(&owner,&source,&admitted,"wakeup.wake_failed",json!({"timer_id":timer_id,"input_id":admitted.input_id})).await?;
            }
            Ok(())
        }.await;
        if let Err(error) = result {
            let _ = owner.store.close_wakeup(&source, &timer_id, "failed").await;
            let _ = owner
                .store
                .record(
                    &source,
                    "wakeup.failed",
                    json!({"timer_id":timer_id,"message":error.to_string()}),
                )
                .await;
        }
    });
    Background {
        session: background_source,
        cancel,
        rearm,
        join,
    }
}

async fn ask_question(
    inner: &Inner,
    session: &str,
    run: &str,
    call: &str,
    prepared: &Prepared,
    cancel: CancellationToken,
) -> Result<Option<Value>, Error> {
    let input = crate::question::Input::parse(prepared.input().clone())
        .map_err(|_| Error::Invalid("invalid question input".into()))?;
    let timeout = input.timeout_ms;
    let request = inner
        .store
        .request_question(session, run, call, inner.tools.location(), input)
        .await?;
    let id = request["question_id"]
        .as_str()
        .ok_or_else(|| Error::Invalid("question id missing".into()))?;
    // A question without an explicit timeout waits for the operator, as the
    // request documents; only a positive `timeout_ms` arms a local deadline,
    // and a request that names no expiry must not read as one that expired at
    // the epoch.
    let deadline = (timeout > 0)
        .then(|| tokio::time::Instant::now() + std::time::Duration::from_millis(timeout));
    loop {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        if let Some(resolved) = inner.store.question_resolution(session, id).await? {
            return Ok(Some(resolved));
        }
        if deadline.is_some_and(|deadline| tokio::time::Instant::now() >= deadline)
            || request["expires_at_ms"]
                .as_u64()
                .is_some_and(|expires| now_ms() >= expires)
        {
            inner.store.expire_question(session, id).await?;
            continue;
        }
        tokio::select! {_=cancel.cancelled()=>return Ok(None),_=tokio::time::sleep(std::time::Duration::from_millis(25))=>{}}
    }
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
async fn record_step_timing(
    inner: &Inner,
    session: &str,
    run: &str,
    step: u64,
    phases: crate::store::TimingPhases,
    ttft_ms: Option<u64>,
    turn_ms: u64,
    tool_ms: Option<u64>,
) {
    let _ = inner
        .store
        .record_timing_phases(session, run, step, phases)
        .await;
    inner.progress.send(json!({
        "session_id": session,
        "run_id": run,
        "step": step,
        "kind": "turn.timing",
        "assembly_ms": phases.assembly_ms,
        "ttft_ms": ttft_ms,
        "stream_ms": phases.stream_ms,
        "turn_ms": turn_ms,
        "tool_ms": tool_ms,
        "approval_ms": phases.approval_ms,
        "hook_ms": phases.hook_ms,
        "compact_ms": phases.compact_ms,
    }));
}

async fn run_hooks(
    inner: &Inner,
    session: &str,
    phase: crate::events::Lifecycle,
    tool: &str,
    cancel: CancellationToken,
) -> Result<Option<String>, Error> {
    let hooks = inner.tools.hooks();
    if hooks.is_empty() {
        return Ok(None);
    }
    let mut blocked = None;
    for hook in hooks
        .iter()
        .filter(|hook| hook.enabled && hook.matches(phase, tool))
    {
        if cancel.is_cancelled() {
            break;
        }
        let started = std::time::Instant::now();
        let result = inner.tools.run_hook(hook, cancel.child_token()).await;
        let (outcome, exit_code, reason, detail) = match &result {
            Ok(output) => {
                let exit = output["exit_code"].as_i64();
                let reason = output["reason"].as_str().unwrap_or("completed");
                let outcome = if exit == Some(0) && reason == "completed" {
                    "ok"
                } else {
                    "failed"
                };
                let detail = output["stderr"]
                    .as_str()
                    .filter(|text| !text.trim().is_empty())
                    .or_else(|| {
                        output["stdout"]
                            .as_str()
                            .filter(|text| !text.trim().is_empty())
                    })
                    .and_then(|text| text.lines().find(|line| !line.trim().is_empty()))
                    .map(|line| {
                        let trimmed = line.trim();
                        if trimmed.chars().count() > 200 {
                            format!("{}...", trimmed.chars().take(200).collect::<String>())
                        } else {
                            trimmed.to_owned()
                        }
                    });
                (outcome, exit, reason, detail)
            }
            Err(_) => ("error", None, "error", None),
        };
        inner
            .store
            .record(
                session,
                "hook.completed",
                json!({
                    "phase": phase.name(),
                    "tool": tool,
                    "outcome": outcome,
                    "exit_code": exit_code,
                    "reason": reason,
                    "detail": detail,
                    "duration_ms": started.elapsed().as_millis() as u64,
                }),
            )
            .await?;
        if hook.blocks_on_failure() && outcome != "ok" && blocked.is_none() {
            blocked = Some(match detail {
                Some(message) => {
                    format!(
                        "blocked by {} hook (outcome {outcome}): {message}",
                        phase.name()
                    )
                }
                None => format!("blocked by {} hook (outcome {outcome})", phase.name()),
            });
        }
    }
    Ok(blocked)
}

/// More restrictive wins when folding a multi-file tool's per-target verdicts.
fn severity(decision: Decision) -> u8 {
    match decision {
        Decision::Allow => 0,
        Decision::Ask => 1,
        Decision::Deny => 2,
    }
}

/// Delegate a task to a child Session: create the child with lineage, admit the
/// prompt, run it concurrently, and return its final assistant message. Bounded
/// by a lineage depth limit and a process-global concurrency permit; cancelling
/// the parent cancels the child. The child inherits the workspace and policy.
/// The read-only reference block a delegation carries: each handle is resolved
/// against the delegating Session's archive and the whole block is bounded.
async fn reference_block(
    inner: &Arc<Inner>,
    parent: &str,
    references: &[crate::subagent::Reference],
) -> String {
    let mut block = String::new();
    for reference in references {
        let handle = reference.tool_use_id.as_str();
        let resolved = inner
            .store
            .archived_output(parent, handle, reference.offset as usize)
            .await;
        match resolved {
            Ok(value) => match value["text"]
                .as_str()
                .filter(|_| !value["message_seq"].is_null())
            {
                Some(text) => block.push_str(&format!(
                    "--- {handle} window {}:\n{text}\n",
                    reference.offset
                )),
                None => block.push_str(&format!(
                    "--- {handle} window {}: not found in the delegating Session\n",
                    reference.offset
                )),
            },
            Err(_) => block.push_str(&format!(
                "--- {handle} window {}: unavailable\n",
                reference.offset
            )),
        }
    }
    if block.is_empty() {
        return String::new();
    }
    let header = "Referenced material from the delegating Session (read-only; it is not part of your history):\n";
    let room = crate::subagent::REFERENCE_BYTES.saturating_sub(header.len());
    if block.len() > room {
        let mut end = room;
        while end > 0 && !block.is_char_boundary(end) {
            end -= 1;
        }
        return format!("{header}{}[references truncated]\n", &block[..end]);
    }
    format!("{header}{block}")
}

struct Delegation<'a> {
    target: Option<&'a crate::session_agent::AgentManifest>,
    referenced_agents: &'a [crate::session_agent::AgentMention],
    agent: Option<&'a crate::session_agent::AgentManifest>,
    binding: Option<&'a crate::session_model::Binding>,
    account: Option<&'a crate::session_account::Selection>,
    model_override: Option<&'a crate::session_model::Binding>,
    attachments: &'a [Attachment],
    agent_references: &'a [crate::session_agent::AgentManifest],
    /// What the delegating turn still has left: a child's grant is capped by
    /// the parent's remaining allowance, so it can never outlive its delegator.
    turns_left: Option<u32>,
    wallclock_left_ms: Option<u64>,
}

async fn delegate(
    inner: &Arc<Inner>,
    parent: &str,
    run: &str,
    call: &str,
    prepared: &Prepared,
    cancel: CancellationToken,
    context: Delegation<'_>,
) -> Result<Value, ToolError> {
    let task = crate::subagent::Input::parse(prepared.input().clone())?;
    validate_deny_tools(inner, &task.deny_tools)?;
    // AGT-03: a rework settlement in this run means the same task was already
    // paid for twice; delegating again would compound it, so the run finishes
    // its remaining work in a single agent.
    let reworked = inner
        .store
        .delegation_settlements(parent, run)
        .await
        .map_err(|_| ToolError::External("delegation ledger unavailable".into()))?
        .iter()
        .any(|settlement| {
            settlement["verdict"] == json!(crate::subagent::VERDICT_INSUFFICIENT)
                && settlement["verdict_reason"] == json!(crate::subagent::BENEFIT_REWORK)
        });
    if reworked {
        return Err(ToolError::External(
            "delegation settled as rework in this run: the same task was already paid for twice, so finish the remaining work in this Session as a single agent".into(),
        ));
    }
    let catalog = inner
        .store
        .named_agents(parent)
        .await
        .map_err(|error| ToolError::External(error.to_string()))?;
    let selected = if let Some(target) = context.target {
        if task.agent.as_deref() != Some(&target.name) {
            return Err(ToolError::InvalidInput);
        }
        Some(target.clone())
    } else {
        match &task.agent {
            Some(name) => Some(
                catalog
                    .iter()
                    .find(|agent| &agent.name == name)
                    .cloned()
                    .ok_or_else(|| {
                        ToolError::External(
                            "named subagent was not registered by the trusted host".into(),
                        )
                    })?,
            ),
            None => context.agent.cloned(),
        }
    };
    let model = context
        .model_override
        .or(task.model.as_ref())
        .cloned()
        .or_else(|| {
            if task.agent.is_some() && selected.as_ref().is_some_and(|agent| agent.model.is_some())
            {
                None
            } else {
                context.binding.cloned()
            }
        });
    let effective = model
        .as_ref()
        .or_else(|| selected.as_ref().and_then(|agent| agent.model.as_ref()));
    let receipt = match context.account {
        Some(account) => crate::session_account::resolve(
            &inner.provider(),
            effective,
            account.credential_id.as_deref(),
        ),
        None => Ok(effective.cloned()),
    }
    .map_err(|error| ToolError::External(error.to_string()))?;
    let provider = crate::session_model::select(&inner.provider(), receipt.as_ref())
        .map_err(|error| ToolError::External(error.to_string()))?;
    if let Some(agent) = &selected {
        validate_agent(inner, agent).map_err(|error| ToolError::External(error.to_string()))?;
        if let Some(request) = &agent.request {
            provider
                .with_request_options(request.clone())
                .map_err(|error| ToolError::External(error.to_string()))?;
        }
    }

    let mut depth = 0u32;
    let mut current = parent.to_owned();
    while let Some(ancestor) = inner
        .store
        .lineage_parent(&current)
        .await
        .map_err(|_| ToolError::External("subagent lineage unavailable".into()))?
    {
        depth += 1;
        if depth >= crate::subagent::depth_limit() {
            return Err(ToolError::External("subagent depth limit reached".into()));
        }
        current = ancestor;
    }

    let permit = inner
        .subagent_pool
        .acquire(parent, &cancel)
        .await
        .map_err(|_| ToolError::Interrupted)?;

    let child = task
        .session_id
        .clone()
        .unwrap_or_else(|| format!("{parent}/sub-{}", uuid::Uuid::new_v4()));
    // A plain delegation forks empty: the child is handed its work, not this
    // Session. An exploration branch for a side question is the opposite — the
    // question is about work already in progress, so the child copies the
    // history up to a closed boundary and the parent states only the question.
    // An exact retry reuses the boundary it was created at, because the parent
    // may have committed more since and a different cursor is a conflict.
    let fork_at = match inner
        .store
        .lineage_point(&child)
        .await
        .map_err(|_| ToolError::External("subagent lineage unavailable".into()))?
    {
        Some(point) => point,
        None if task.explore => inner
            .store
            .fork_point(parent)
            .await
            .map_err(|_| ToolError::External("exploration boundary unavailable".into()))?,
        None => 0,
    };
    let fork = inner
        .store
        .fork(parent, &child, Some(fork_at))
        .await
        .map_err(|_| ToolError::External("subagent session could not be created".into()))?;
    if fork["duplicate"] != true {
        inner
            .store
            .inherit_delegation_profile(
                &child,
                selected.clone(),
                model,
                context.account.cloned(),
                receipt,
            )
            .await
            .map_err(|error| ToolError::External(error.to_string()))?;
    } else {
        if task.agent.is_some()
            && inner
                .store
                .agent(&child)
                .await
                .map_err(|error| ToolError::External(error.to_string()))?
                .map(|(agent, _)| agent)
                != selected
        {
            return Err(ToolError::External(
                "existing child Session has a different captured agent; adopt its authority explicitly"
                    .into(),
            ));
        }
        if let Some(requested) = &task.model {
            let existing = inner
                .store
                .model_selection(&child)
                .await
                .map_err(|error| ToolError::External(error.to_string()))?;
            if existing.as_ref() != Some(requested) {
                return Err(ToolError::External(
                    "existing child Session runs on a different model; adopt its selection explicitly"
                        .into(),
                ));
            }
        }
        // A subtask whose outcome is unknown has no finished run to settle:
        // delegating into it again would queue a second prompt behind a run
        // nobody has read. The parent settles the outcome first — task_result
        // for the report, task_cancel to stop it — then may redispatch.
        if inner
            .store
            .latest_run_state(&child)
            .await
            .map_err(|error| ToolError::External(error.to_string()))?
            .as_deref()
            == Some("running")
        {
            return Err(ToolError::External(
                "subtask outcome is unknown: the child Session is still running; settle it with task_result or task_cancel before delegating again"
                    .into(),
            ));
        }
    }
    let description: String = task
        .prompt
        .lines()
        .next()
        .unwrap_or("subagent")
        .chars()
        .take(256)
        .collect();
    let start = inner
        .store
        .record(
            parent,
            crate::events::Lifecycle::SubagentStart.name(),
            json!({"run_id":run,"subagent_id":child,"call_id":call,"background":task.background,
                   "agent":selected.as_ref().map(|agent|agent.name.as_str()).unwrap_or("subagent"),
                   "explore":task.explore,
                   "forked_at":fork_at,
                   "description":description}),
        )
        .await
        .map_err(|_| ToolError::External("subagent start could not be recorded".into()))?;
    // The boundary is the child's durable contract: what bounded it, and who
    // granted it. Recording it before the first wake means every delegated
    // run reads its own grant, not whatever the environment happens to say.
    let boundary = delegation_boundary(inner, parent, &task, &context).await?;
    inner
        .store
        .record(
            &child,
            "delegation.boundary",
            json!({
                "parent_session_id": parent,
                "call_id": call,
                "max_turns": boundary.max_turns,
                "wallclock_ms": boundary.wallclock_ms,
                "source": boundary.source,
                "deny_tools": task.deny_tools,
            }),
        )
        .await
        .map_err(|_| ToolError::External("delegation boundary could not be recorded".into()))?;

    // A plain child forks empty, so material of the delegating Session reaches
    // it by reference: each handle is resolved here and injected as a bounded
    // window. An exploration branch already holds that history, so a reference
    // there is only what the caller wants emphasised on top of the copy.
    let references = reference_block(inner, parent, &task.references).await;
    let admission = inner
        .store
        .admit_attachments_at(
            Input {
                agent_references: crate::session_agent::AgentReferences {
                    catalog: if context.agent_references.is_empty() {
                        catalog
                    } else {
                        context.agent_references.to_vec()
                    },
                    mentions: context.referenced_agents.to_vec(),
                },
                command: None,
                session_id: child.clone(),
                input_id: format!("{call}:subagent"),
                prompt: format!("{}{references}{}", task.package(), task.prompt),
                delivery: crate::protocol::Delivery::Steer,
            },
            context.attachments.to_vec(),
            Some(inner.tools.location().to_owned()),
        )
        .await
        .map_err(|_| ToolError::External("subagent prompt could not be admitted".into()))?;
    wake_session(inner, &child, true)
        .await
        .map_err(|_| ToolError::External("subagent could not be scheduled".into()))?;

    // The parent turn is the scarce resource. A child can outlive it without
    // harm — every result stays readable through task_list/task_result — so an
    // explicit `background` returns at once and a foreground call waits only up
    // to the threshold before the same settlement task carries on.
    let wait = if task.background {
        None
    } else {
        auto_background_after()
    };
    let handed_off = Arc::new(std::sync::atomic::AtomicBool::new(task.background));
    let settle_cancel = CancellationToken::new();
    let (settled_tx, mut settled_rx) = tokio::sync::oneshot::channel();
    {
        let background = inner.clone();
        let task_parent = parent.to_owned();
        let task_run = run.to_owned();
        let task_call = call.to_owned();
        let watcher_child = child.clone();
        let handed_off = handed_off.clone();
        let settle = settle_cancel.clone();
        let admitted_seq = admission.admitted_seq;
        let started_at_ms = start.recorded_at_ms;
        tokio::spawn(async move {
            let settled = finish_delegation(
                &background,
                &task_parent,
                &task_run,
                &task_call,
                &watcher_child,
                admitted_seq,
                started_at_ms,
                permit,
                settle,
            )
            .await;
            // Only a parent that already returned needs a notification; a
            // foreground caller receives the same failure inline.
            if handed_off.load(std::sync::atomic::Ordering::SeqCst) {
                report_settlement(
                    &background,
                    &task_parent,
                    &task_run,
                    &task_call,
                    &watcher_child,
                    &settled,
                )
                .await;
            }
            let _ = settled_tx.send(settled);
        });
    }
    // Until the child is handed to the background, the wait follows the turn's
    // cancellation; after that only process shutdown may stop it. The gate is
    // read at cancellation time, so a normal turn end cannot kill a child the
    // parent no longer waits for.
    {
        let settle = settle_cancel.clone();
        let handed_off = handed_off.clone();
        let turn = cancel.clone();
        let stop = inner.stop.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = turn.cancelled() => {
                    if !handed_off.load(std::sync::atomic::Ordering::SeqCst) {
                        settle.cancel();
                    }
                }
                _ = stop.cancelled() => settle.cancel(),
            }
        });
    }
    if task.background {
        return Ok(
            json!({"session_id":child,"background":true,"status":"running",
                         "explore":task.explore,"forked_at":fork_at}),
        );
    }
    let settled = match wait {
        Some(limit) => match tokio::time::timeout(limit, &mut settled_rx).await {
            Ok(settled) => settled,
            Err(_) => {
                handed_off.store(true, std::sync::atomic::Ordering::SeqCst);
                // The child becomes background work here, so `task_list` and
                // `task_result` must find it: a start row that said
                // `background:false` is not a listing entry on its own.
                inner
                    .store
                    .record(
                        parent,
                        "subagent_backgrounded",
                        json!({"run_id":run,"subagent_id":child,"call_id":call,
                               "background":true,"description":description}),
                    )
                    .await
                    .map_err(|_| {
                        ToolError::External("subagent handoff could not be recorded".into())
                    })?;
                // A child that settled between the timeout and this flag must
                // not also lose its failure notice.
                if let Ok(settled) = settled_rx.try_recv() {
                    report_settlement(inner, parent, run, call, &child, &settled).await;
                }
                return Ok(
                    json!({"session_id":child,"background":true,"auto_background":true,
                                 "status":"running","explore":task.explore,"forked_at":fork_at}),
                );
            }
        },
        None => settled_rx.await,
    };
    let mut result = match settled {
        Ok(settled) => settled?,
        Err(_) => {
            return Err(ToolError::External(
                "subagent settlement channel closed".into(),
            ))
        }
    };
    result["session_id"] = json!(child);
    // A side question's answer is the whole return, so the caller is told what
    // it is holding: a conclusion from a branch, not work done on its behalf.
    result["explore"] = json!(task.explore);
    result["forked_at"] = json!(fork_at);
    Ok(result)
}

/// How long a foreground `task` waits before its child becomes background
/// work. A child that finished in that window still returns inline; one that
/// has not keeps running and settles into its own notification.
fn auto_background_after() -> Option<std::time::Duration> {
    auto_background_after_ms(std::env::var("MIAO_TASK_BACKGROUND_MS").ok().as_deref())
}

fn auto_background_after_ms(raw: Option<&str>) -> Option<std::time::Duration> {
    let ms = raw
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(60_000);
    (ms > 0).then(|| std::time::Duration::from_millis(ms))
}

/// Tell the parent about a child it is no longer waiting for. A completed
/// child stays silent: AGT-06 pins that no input is admitted for it. A failed
/// one is reported the way a finished background job reports to its owner.
async fn report_settlement(
    inner: &Arc<Inner>,
    parent: &str,
    run: &str,
    call: &str,
    child: &str,
    settled: &Result<Value, ToolError>,
) {
    match settled {
        Ok(value) if value["report"]["status"] == json!("failed") => {
            let text = value["text"].as_str().unwrap_or_default().to_owned();
            notify_child_failure(inner, parent, child, &text).await;
        }
        Ok(_) => {}
        Err(error) => {
            let text = error.to_string();
            let _ = inner
                .store
                .record(
                    parent,
                    crate::events::Lifecycle::SubagentStop.name(),
                    json!({"run_id":run,"subagent_id":child,"call_id":call,"reason":"failed","text":text}),
                )
                .await;
            notify_child_failure(inner, parent, child, &text).await;
        }
    }
}

/// The boundary one delegation grants its child, resolved deterministically:
/// an explicit parent budget wins, then the parent's own goal budget (AGT-04),
/// then the host default fills in at the child's run. Every explicit grant is
/// capped by what the delegating turn still has left, so a child can never be
/// granted more than its delegator may still spend.
/// Settle every `tool_use` in a reply that has no result yet. A turn that stops
/// between committing the assistant message and dispatching its calls would
/// otherwise leave an unpaired call in history, which strict providers reject
/// on the next request.
async fn settle_unexecuted(
    inner: &Arc<Inner>,
    session: &str,
    run: &str,
    content: &Value,
    lease: &crate::store::SessionLease,
) -> Result<(), Error> {
    for block in content.as_array().into_iter().flatten() {
        if block["type"] != "tool_use" {
            continue;
        }
        let Some(id) = block["id"].as_str() else {
            continue;
        };
        if inner.store.tool_result_exists(session, id).await? {
            continue;
        }
        let name = block["name"].as_str().unwrap_or("tool");
        inner
            .store
            .tool_result_unexecuted_fenced(
                session,
                id,
                json!({
                    "error": format!(
                        "Tool '{name}' was not executed: the turn stopped before it ran. Call it again if it is still needed."
                    )
                }),
                lease,
            )
            .await?;
        inner
            .store
            .record(
                session,
                "tool.unexecuted",
                json!({"run_id":run,"call_id":id,"tool":name}),
            )
            .await?;
    }
    Ok(())
}

async fn delegation_boundary(
    inner: &Arc<Inner>,
    parent: &str,
    task: &crate::subagent::Input,
    context: &Delegation<'_>,
) -> Result<ResolvedBoundary, ToolError> {
    let stated_turns = task.budget.as_ref().and_then(|budget| budget.max_turns);
    // An exploration branch is a look-aside, not work: its small allowance is
    // the point, so the parent's goal budget does not inflate it. A budget the
    // parent states still wins, because a caller that asks for more is making a
    // decision this default should not overrule.
    let goal_turns = if stated_turns.is_none() && !task.explore {
        goal_budget_turns(inner, parent).await?
    } else {
        None
    };
    let capped = |turns: u32| turns.min(context.turns_left.unwrap_or(u32::MAX));
    let (max_turns, source) = match (stated_turns, goal_turns) {
        (Some(turns), _) => (Some(capped(turns)), "parent"),
        (None, _) if task.explore => (Some(capped(crate::subagent::EXPLORE_TURN_LIMIT)), "explore"),
        (None, Some(turns)) => (Some(capped(turns)), "goal"),
        (None, None) => (None, "default"),
    };
    let wallclock_ms = match task.budget.as_ref().and_then(|budget| budget.wallclock_ms) {
        Some(ms) => Some(ms.min(context.wallclock_left_ms.unwrap_or(u64::MAX))),
        None if task.explore => Some(
            (crate::subagent::EXPLORE_TIME_LIMIT_SECS * 1000)
                .min(context.wallclock_left_ms.unwrap_or(u64::MAX)),
        ),
        None => None,
    };
    Ok(ResolvedBoundary {
        max_turns,
        wallclock_ms,
        source,
    })
}

struct ResolvedBoundary {
    max_turns: Option<u32>,
    wallclock_ms: Option<u64>,
    source: &'static str,
}

/// The parent's active goal budget as a turn ceiling for its child: a Session
/// that promised the operator N iterations does not hand a child more than N.
async fn goal_budget_turns(inner: &Arc<Inner>, parent: &str) -> Result<Option<u32>, ToolError> {
    let state = inner
        .store
        .state(parent)
        .await
        .map_err(|_| ToolError::External("parent state unavailable".into()))?;
    Ok(state["goal"]["value"]["budget"]["iterations"]
        .as_u64()
        .map(|turns| turns.min(u32::MAX as u64) as u32))
}

/// Join one background child: poll its durable row until it settles or the
/// wait's own bound expires. Parent cancellation ends the join as interrupted.
/// An id this Session never delegated stays the same unknown-task error a
/// plain read answers, so a join never starts or adopts a child.
async fn wait_for_subagent(
    inner: &Arc<Inner>,
    session: &str,
    selector: &crate::subagent::ResultSelector,
    cancel: CancellationToken,
) -> Result<bool, Error> {
    let deadline = tokio::time::Instant::now()
        + std::time::Duration::from_millis(
            selector
                .timeout_ms
                .unwrap_or(crate::subagent::WAIT_TIMEOUT_MS),
        );
    loop {
        let tasks = inner.store.subagents(session).await?;
        let Some(task) = tasks
            .iter()
            .find(|task| task["id"].as_str() == Some(&selector.id))
        else {
            return Err(Error::Invalid(
                "Unknown background task for this Session.".into(),
            ));
        };
        if task["status"] != "running" {
            return Ok(false);
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(true);
        }
        tokio::select! {
            // A cancelled wait reports the child as still running; the drain
            // is ending, and failing here would turn a clean stop into a run
            // failure the operator never asked for.
            _ = cancel.cancelled() => return Ok(true),
            _ = tokio::time::sleep(std::time::Duration::from_millis(20)) => {}
        }
    }
}

/// A denied name that registers nothing narrows nothing, so a typo would
/// silently leave the tool enabled. Refuse the call instead.
fn validate_deny_tools(inner: &Arc<Inner>, deny_tools: &[String]) -> Result<(), ToolError> {
    if deny_tools.is_empty() {
        return Ok(());
    }
    let known: std::collections::HashSet<String> = inner
        .tools
        .definitions()
        .into_iter()
        .map(|tool| tool.name)
        .collect();
    if let Some(unknown) = deny_tools
        .iter()
        .find(|name| !known.contains(name.as_str()))
    {
        return Err(ToolError::InvalidArgs(format!(
            "deny_tools names a tool this engine does not register: {unknown}"
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn finish_delegation(
    inner: &Arc<Inner>,
    parent: &str,
    run: &str,
    call: &str,
    child: &str,
    admitted_seq: u64,
    started_at_ms: Option<u64>,
    permit: FairPermit,
    cancel: CancellationToken,
) -> Result<Value, ToolError> {
    let mut reason = "completed";
    // A child that outlives one event page would never show its finish: the
    // window is anchored at the admission sequence, so a fixed read returns
    // the same first page forever and the parent waits on a completion it can
    // never observe. Advance the cursor through every appended page instead.
    let mut after = admitted_seq;
    let mut ticks = 0usize;
    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = cancel_session(inner, child).await;
                reason = "interrupted";
                break;
            }
            _ = tokio::time::sleep(std::time::Duration::from_millis(20)) => {}
        }
        ticks += 1;
        if ticks.is_multiple_of(5) {
            // A parent the operator interrupted takes its background children
            // with it; a parent that finished its own turn on schedule leaves
            // them running, which is what makes a background task survive.
            // Cancellation belongs to the spawning run, not a later turn of
            // the same Session. Its persisted state cannot be hidden by newer events.
            let parent_state = inner
                .store
                .run_state(parent, run)
                .await
                .map_err(|_| ToolError::External("subagent run state unavailable".into()))?;
            // The row's `interrupted` state is transient: the drain can finish
            // and remove it between two polls. The durable finish event is the
            // second witness, and it says `completed` for a normal end — which
            // must leave the child running.
            let interrupted = if parent_state.as_deref() == Some("interrupted") {
                true
            } else {
                inner
                    .store
                    .latest_event(parent, "run.finished")
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|event| {
                        event.data["run_id"] == json!(run)
                            && event.data["reason"] == json!("interrupted")
                    })
            };
            if interrupted {
                let _ = cancel_session(inner, child).await;
                reason = "cancelled";
                break;
            }
        }
        let finished = loop {
            let events = inner
                .store
                .events(child, after, 500)
                .await
                .map_err(|_| ToolError::External("subagent events unavailable".into()))?;
            if events.iter().any(|event| event.kind == "run.finished") {
                break true;
            }
            let Some(last) = events.last() else {
                break false;
            };
            after = last.seq;
            if events.len() < 500 {
                break false;
            }
        };
        if finished {
            break;
        }
    }
    drop(permit);
    // The stop reason reflects how the child actually ended: a child the
    // operator cancelled is "cancelled", not a completed turn with no text.
    let mut failure: Option<String> = None;
    if reason == "completed" {
        if let Some(event) = inner
            .store
            .latest_event(child, "run.finished")
            .await
            .map_err(|_| ToolError::External("subagent events unavailable".into()))?
        {
            reason = match event.data["reason"].as_str() {
                Some("interrupted") => "cancelled",
                Some("failed") => "failed",
                _ => "completed",
            };
            failure = event.data["message"]
                .as_str()
                .filter(|message| !message.is_empty())
                .map(str::to_owned);
        }
    }
    let history = inner
        .store
        .history(child)
        .await
        .map_err(|_| ToolError::External("subagent history unavailable".into()))?;
    // A bound that closes the child leaves an engine note as its newest
    // message; the report the parent asked for is the child's own last
    // assistant text, so read back to it instead of returning the note.
    let text = history
        .iter()
        .rev()
        .filter_map(|message| {
            let text = message
                .content
                .as_array()?
                .iter()
                .find_map(|part| part["text"].as_str())?;
            Some((message.role.as_str(), text))
        })
        .find(|(role, _)| *role == "assistant")
        .map(|(_, text)| text.to_owned())
        .unwrap_or_default();
    let usage = inner
        .store
        .usage_report(child)
        .await
        .map_err(|_| ToolError::External("subagent usage report unavailable".into()))?;
    let parent_usage = inner
        .store
        .usage_report(parent)
        .await
        .map_err(|_| ToolError::External("parent usage report unavailable".into()))?;
    // Rework reads this run's ledger: the same child settling again after an
    // insufficient settlement means its first attempt was paid for twice.
    let redispatched = inner
        .store
        .delegation_settlements(parent, run)
        .await
        .map_err(|_| ToolError::External("delegation ledger unavailable".into()))?
        .iter()
        .any(|settlement| {
            settlement["subagent_id"] == json!(child)
                && settlement["verdict"] == json!(crate::subagent::VERDICT_INSUFFICIENT)
        });
    let benefit = crate::subagent::NetBenefit::judge(reason, &text, redispatched);
    let combined = crate::usage::combined(&parent_usage["providerUsage"], &usage["providerUsage"]);
    // An axis a provider never reported stays unknown in the settlement; a
    // zero would read as free.
    let observed = |report: &Value, key: &str| {
        (report["providerUsage"]["coverage"][key]
            .as_u64()
            .unwrap_or(0)
            > 0)
        .then(|| report["providerUsage"]["tokens"][key].as_u64().unwrap_or(0))
    };
    let child_cost = json!({
        "input_tokens": observed(&usage, "input"),
        "output_tokens": observed(&usage, "output"),
        "turns": usage["turns"],
    });
    let wallclock_ms = started_at_ms.map(|start| crate::approval::now_ms().saturating_sub(start));
    inner
        .store
        .record(
            parent,
            "delegation.settled",
            json!({"run_id":run,"subagent_id":child,"call_id":call,"reason":reason,
                   "child":child_cost,
                   "parent":{"input_tokens":observed(&parent_usage,"input"),"output_tokens":observed(&parent_usage,"output"),"turns":parent_usage["turns"]},
                   "combined":combined,
                   "wallclock_ms":wallclock_ms,
                   "redispatched":redispatched,
                   "verdict":benefit.verdict,"verdict_reason":benefit.reason,"recommendation":benefit.recommendation}),
        )
        .await
        .map_err(|_| ToolError::External("delegation settlement could not be recorded".into()))?;
    // The report is the settlement's structured side (AGT-03): status, result,
    // cost, wall clock, and a pointer to the child — whose history stays in
    // its own Session instead of being copied into the parent's transcript.
    let report = json!({
        "status":reason,
        "result":text,
        // The cause, when the child's run failed. `status` alone told the
        // waiting parent that something went wrong but not what, which it could
        // only answer by polling the worktree (issue #2862).
        "message":failure.as_deref(),
        "wallclock_ms":wallclock_ms,
        "cost":{"child":child_cost,"combined":combined},
        "history":format!("full trace in child Session {child}"),
    });
    inner
        .store
        .record(
            parent,
            crate::events::Lifecycle::SubagentStop.name(),
            json!({"run_id":run,"subagent_id":child,"call_id":call,"reason":reason,
                   "text":text,
                   "message":failure.as_deref(),
                   "tokens":{"input":usage["providerUsage"]["tokens"]["input"].as_u64().unwrap_or(0),"output":usage["providerUsage"]["tokens"]["output"].as_u64().unwrap_or(0)},
                   "usageCoverage":usage["providerUsage"],
                   "turns":usage["turns"]}),
        )
        .await
        .map_err(|_| ToolError::External("subagent stop could not be recorded".into()))?;
    if reason == "interrupted" {
        return Err(ToolError::Interrupted);
    }
    Ok(json!({"text":text,"report":report}))
}

async fn wake_session(inner: &Arc<Inner>, session: &str, force: bool) -> Result<(), Error> {
    let commands = {
        let mut actors = inner.actors.lock().await;
        if inner.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        if let Some(actor) = actors.get(session) {
            actor.commands.clone()
        } else {
            if actors.len() >= 64 {
                return Err(Error::Invalid(
                    "M0 runtime supports at most 64 attached Sessions".into(),
                ));
            }
            let (commands, receive) = mpsc::channel(32);
            let join = tokio::spawn(coordinate(session.to_owned(), inner.clone(), receive));
            actors.insert(
                session.to_owned(),
                Actor {
                    commands: commands.clone(),
                    join,
                },
            );
            commands
        }
    };
    tokio::select! {
        _ = inner.stop.cancelled() => Err(Error::Closed),
        result = commands.send(Command::Wake(force)) => result.map_err(|_| Error::Closed),
    }
}

async fn cancel_session(inner: &Arc<Inner>, session: &str) -> Result<bool, Error> {
    let commands = {
        let actors = inner.actors.lock().await;
        actors.get(session).map(|actor| actor.commands.clone())
    };
    let Some(commands) = commands else {
        return Ok(false);
    };
    let (reply, result) = oneshot::channel();
    commands
        .send(Command::Cancel("engine".to_string(), reply))
        .await
        .map_err(|_| Error::Closed)?;
    result.await.map_err(|_| Error::Closed)?
}

/// Whether this Session was forked by `task` and therefore runs as a leaf.
async fn is_delegated_child(inner: &Inner, session: &str) -> Result<bool, Error> {
    Ok(inner.store.lineage_parent(session).await?.is_some())
}

/// An agent's tool surface: `allow`/`deny` intersect the registered definitions
/// and never add a capability, because permission evaluation still runs per call.
fn agent_tools(
    tools: &Tools,
    agent: Option<&(crate::session_agent::AgentManifest, String)>,
    policy: &Policy,
    delegated: bool,
    deny: &[String],
) -> Vec<crate::protocol::ToolDefinition> {
    tools
        .definitions()
        .into_iter()
        .filter(|tool| {
            !(delegated && crate::subagent::is_delegation_tool(&tool.name))
                && !deny.contains(&tool.name)
                && agent.is_none_or(|(manifest, _)| manifest.permits(&tool.name))
                && policy.tool_visible(&tool.name)
        })
        .collect()
}

/// The budgets in force for one run (COST-02).
///
/// Each scope keeps its own accounting window: the Session counts every turn it
/// ever ran, a Goal counts the turns since the model recorded it, so a budget
/// stated for a stretch of work is not charged with the work that prompted it.
/// Both windows are read once from the ledger, then advanced turn by turn.
struct Budgets {
    session: Option<BudgetWindow>,
    goal: Option<BudgetWindow>,
    /// The Goal revision `goal` was opened at, so a rewritten Goal reopens its
    /// window instead of inheriting the old one's spend.
    goal_revision: Option<u64>,
}

struct BudgetWindow {
    declaration: crate::budget::Declaration,
    opened_ms: u64,
    observed: crate::budget::Observed,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Scope {
    Session,
    Goal,
}

impl Scope {
    fn name(self) -> &'static str {
        match self {
            Scope::Session => "Session",
            Scope::Goal => "Goal",
        }
    }
}

impl Budgets {
    /// Read both windows from their own starting point: the Session's first
    /// recorded turn, and the event that recorded the active Goal. `goal` is
    /// the VAL-04 switch: an arm that removes the Goal window still opens the
    /// Session's, so the two boundaries stay separable.
    async fn read(inner: &Arc<Inner>, session: &str, goal: bool) -> Result<Self, Error> {
        let session_window = match inner.policy().budget() {
            Some(declaration) => Some(BudgetWindow::open(inner, session, declaration, 0).await?),
            None => None,
        };
        let state = inner.store.state(session).await?;
        let goal_revision = state["goal"]["revision"].as_u64();
        let goal = match (goal, crate::budget::from_goal(&state), goal_revision) {
            (true, Some(declaration), Some(revision)) => {
                Some(BudgetWindow::open(inner, session, declaration, revision).await?)
            }
            _ => None,
        };
        Ok(Self {
            session: session_window,
            goal,
            goal_revision,
        })
    }

    /// A Goal recorded or rewritten mid-run takes effect at the next boundary.
    /// The revision is the whole check: the Goal row cannot change without it.
    async fn refresh(
        &mut self,
        inner: &Arc<Inner>,
        session: &str,
        goal: bool,
    ) -> Result<(), Error> {
        let state = inner.store.state(session).await?;
        let revision = state["goal"]["revision"].as_u64();
        if revision == self.goal_revision {
            return Ok(());
        }
        self.goal = match (goal, crate::budget::from_goal(&state), revision) {
            (true, Some(declaration), Some(revision)) => {
                Some(BudgetWindow::open(inner, session, declaration, revision).await?)
            }
            _ => None,
        };
        self.goal_revision = revision;
        Ok(())
    }

    /// Reopen the Goal's window at a newly promoted external input. A budget a
    /// model declared for one stretch of work is not a veto over the owner's
    /// next instruction: the next message starts a new window, so it runs even
    /// when the previous stretch spent its whole allowance. The Session's own
    /// declaration is the operator's and is deliberately left alone.
    async fn reopen_goal(
        &mut self,
        inner: &Arc<Inner>,
        session: &str,
        goal: bool,
        after_seq: u64,
    ) -> Result<(), Error> {
        let state = inner.store.state(session).await?;
        let revision = state["goal"]["revision"].as_u64();
        self.goal = match (goal, crate::budget::from_goal(&state), revision) {
            (true, Some(declaration), Some(_)) => {
                let after = after_seq.max(revision.unwrap_or(0));
                Some(BudgetWindow::open(inner, session, declaration, after).await?)
            }
            _ => None,
        };
        self.goal_revision = revision;
        Ok(())
    }

    /// Fold one settled provider turn into every window in force.
    fn advance(&mut self, usage: &Value, cost: Option<&Value>) {
        let now = crate::approval::now_ms();
        for window in [&mut self.session, &mut self.goal].into_iter().flatten() {
            window
                .observed
                .spend(usage, cost, now.saturating_sub(window.opened_ms));
        }
    }

    fn windows(&self) -> impl Iterator<Item = (Scope, &BudgetWindow)> {
        [
            self.session.as_ref().map(|window| (Scope::Session, window)),
            self.goal.as_ref().map(|window| (Scope::Goal, window)),
        ]
        .into_iter()
        .flatten()
    }

    fn is_empty(&self) -> bool {
        self.session.is_none() && self.goal.is_none()
    }

    /// The durable payload a client paints the remaining amount from.
    fn state(&self) -> Value {
        json!({
            "session": self.session.as_ref().map(|window| window.state(Scope::Session)),
            "goal": self.goal.as_ref().map(|window| window.state(Scope::Goal)),
        })
    }
}

impl BudgetWindow {
    async fn open(
        inner: &Arc<Inner>,
        session: &str,
        declaration: crate::budget::Declaration,
        after_seq: u64,
    ) -> Result<Self, Error> {
        let spend = inner.store.spend(session, after_seq).await?;
        let opened_ms = match after_seq {
            0 => spend.first_ms,
            seq => inner
                .store
                .event_time(session, seq)
                .await?
                .or(spend.first_ms),
        }
        .unwrap_or_else(crate::approval::now_ms);
        Ok(Self {
            declaration,
            opened_ms,
            observed: spend.observed(Some(opened_ms), crate::approval::now_ms()),
        })
    }

    fn state(&self, scope: Scope) -> Value {
        let level = self.declaration.evaluate(&self.observed);
        let mut state = self.declaration.state(&self.observed, level);
        state["scope"] = json!(scope.name());
        state["window_opened_ms"] = json!(self.opened_ms);
        state
    }
}

/// The budget gate at a provider-turn boundary (COST-02).
///
/// `false` ends the drain because a limit is spent: the next turn would spend
/// what the operator did not authorise. The stop records what was left, leaves
/// every admitted input in the durable inbox for the next run, and never
/// touches the model selection — a budget is not a reason to switch routes. A
/// warning is recorded once per scope and axis per run, at four fifths spent.
async fn budget_gate(
    inner: &Arc<Inner>,
    session: &str,
    run: &str,
    budgets: &Budgets,
    warned: &mut HashSet<(Scope, crate::budget::Axis)>,
) -> Result<bool, Error> {
    let level = |stopped: bool| {
        budgets
            .windows()
            .filter_map(|(scope, window)| {
                let level = window.declaration.evaluate(&window.observed);
                let axis = level.axis()?;
                (level.stopped() == stopped).then(|| {
                    (
                        scope,
                        window,
                        axis,
                        window.declaration.share(axis, &window.observed),
                    )
                })
            })
            .reduce(|worst, next| if next.3 > worst.3 { next } else { worst })
    };
    if let Some((scope, window, axis, _)) = level(false) {
        if warned.insert((scope, axis)) {
            inner
                .store
                .record(session, "budget.warning", window.state(scope))
                .await?;
            inner
                .store
                .inject(
                    session,
                    &format!(
                        "budget-warning-{run}-{}-{}",
                        scope.name().to_lowercase(),
                        axis.name()
                    ),
                    &crate::budget::warning_note(
                        scope.name(),
                        axis,
                        &window.declaration,
                        &window.observed,
                    ),
                    "engine",
                )
                .await?;
        }
    }
    let Some((scope, window, axis, _)) = level(true) else {
        return Ok(true);
    };
    inner
        .store
        .record(session, "budget.stopped", window.state(scope))
        .await?;
    inner
        .store
        .inject(
            session,
            &format!("budget-stop-{run}"),
            &crate::budget::stop_note(scope.name(), axis, &window.declaration, &window.observed),
            "engine",
        )
        .await?;
    Ok(false)
}

/// The configured `provider/model` family a turn was served from, which is what
/// the price table is keyed by. A route id names one credential of that family,
/// so the catalog's `model_key` is authoritative for it; a Session that inherits
/// the engine's default model carries no route, so the served identity picks the
/// family out of the catalog instead.
fn price_route(inner: &Inner, binding: Option<&crate::session_model::Binding>) -> Option<String> {
    let catalog = inner.provider().model_catalog();
    let family = |info: &crate::model_catalog::Info| {
        info.model_key.clone().or_else(|| {
            info.route_id
                .clone()
                .filter(|id| !id.starts_with("account/"))
        })
    };
    if let Some(route) = binding.and_then(|binding| binding.route_id.as_deref()) {
        return catalog
            .iter()
            .find(|info| info.route_id.as_deref() == Some(route))
            .and_then(family);
    }
    let identity = inner.provider().identity()?;
    catalog
        .iter()
        .filter(|info| info.protocol == identity.protocol && info.model == identity.model)
        .find_map(family)
}

/// Immutable authority chosen at the provider-turn boundary, shared by every
/// call that reply produces. Never rebuilt from a mid-turn agent switch.
struct TurnAuthority<'a> {
    lease: &'a SessionLease,
    plan: bool,
    policy: &'a Policy,
    agent: Option<&'a crate::session_agent::AgentManifest>,
    /// This Session is a delegated child, so it may not delegate again.
    delegated: bool,
}

async fn authorize(
    inner: &Arc<Inner>,
    session: &str,
    run: &str,
    call: &str,
    prepared: &Prepared,
    cancel: CancellationToken,
    authority: TurnAuthority<'_>,
) -> Result<bool, Error> {
    let TurnAuthority {
        plan,
        policy,
        agent,
        delegated,
        lease,
    } = authority;
    if let Some(binding) = &inner.shared_permissions {
        binding.require_run(run, &inner.id, lease).await?;
    }
    if agent.is_some_and(|agent| !agent.permits(prepared.name())) {
        inner.store.record(session, crate::events::Lifecycle::PermissionDenied.name(),
            json!({"run_id":run,"call_id":call,"tool":prepared.name(),"resource":prepared.resource(),"reason":"agent_tool_surface","policy_revision":policy.revision()})).await?;
        return Ok(false);
    }
    // The surface already withholds delegation from a child; a model that calls
    // it anyway is refused here rather than forking a grandchild.
    if delegated && crate::subagent::is_delegation_tool(prepared.name()) {
        inner.store.record(session,crate::events::Lifecycle::PermissionDenied.name(),json!({"run_id":run,"call_id":call,"tool":prepared.name(),"resource":prepared.resource(),"reason":"nested_delegation","policy_revision":policy.revision()})).await?;
        return Ok(false);
    }
    if plan
        && matches!(
            prepared.access(),
            crate::permission::Access::Write
                | crate::permission::Access::Execute
                | crate::permission::Access::Background
                | crate::permission::Access::Delegate
        )
    {
        inner.store.record(session,crate::events::Lifecycle::PermissionDenied.name(),json!({"run_id":run,"call_id":call,"tool":prepared.name(),"resource":prepared.resource(),"reason":"plan_mode"})).await?;
        return Ok(false);
    }
    let (decision, matcher) = if prepared.targets().is_empty() {
        policy.assess_input(
            prepared.name(),
            prepared.resource(),
            prepared.access(),
            Some(prepared.input()),
        )
    } else {
        prepared
            .targets()
            .iter()
            .map(|target| {
                policy.assess_input(
                    prepared.name(),
                    target,
                    prepared.access(),
                    Some(prepared.input()),
                )
            })
            .reduce(|acc, next| {
                if severity(next.0) > severity(acc.0) {
                    next
                } else {
                    acc
                }
            })
            .expect("a multi-target tool has at least one target")
    };
    match decision {
        Decision::Allow => return Ok(true),
        Decision::Deny => {
            inner.store.record(session,crate::events::Lifecycle::PermissionDenied.name(),json!({"run_id":run,"call_id":call,"tool":prepared.name(),"resource":prepared.resource(),"reason":"policy","policy_revision":policy.revision()})).await?;
            return Ok(false);
        }
        Decision::Ask => {
            let mut auto_targets = prepared.targets().to_vec();
            if auto_targets.is_empty() {
                auto_targets.push(prepared.resource().to_owned());
            }
            // Projected saved rules (S6 step 2) settle an ask the way the
            // product's decide() would: a configured deny never reaches this
            // branch, and a saved "always allow" lifts the remaining ask. The
            // whole call stays a question unless every target is covered.
            let saved = saved_rules(inner).await?;
            if !saved.is_empty() {
                let action = policy.bound_action(prepared.name());
                let covered = auto_targets.iter().all(|target| {
                    matches!(
                        crate::permission_rules::evaluate(&crate::permission_rules::Request {
                            actions: vec![action.clone()],
                            resources: vec![target.clone()],
                            explicit: false,
                            configured: Some(Vec::new()),
                            saved: Some(saved.clone()),
                        }),
                        Ok(outcome) if outcome.effect == Decision::Allow
                    )
                });
                if covered {
                    inner.store.record(session, "permission.saved_allowed", json!({"run_id":run,"call_id":call,"tool":prepared.name(),"resource":prepared.resource(),"saved":saved.len()})).await?;
                    return Ok(true);
                }
            }
            // A landing action that would move the protected branch is refused
            // here rather than asked: an approval prompt is not branch
            // discipline, and the destination is read from the words the shell
            // is about to execute. A configured allow rule, or a saved allow
            // rule the operator projected, already returned above; the floor
            // deliberately also precedes a durable grant, so a grant recorded
            // before this check existed cannot lift it.
            if let Some(finding) =
                crate::branch_discipline::refusal(prepared.input(), &inner.tools.head())
            {
                inner.store.record(session, crate::events::Lifecycle::PermissionDenied.name(), json!({"run_id":run,"call_id":call,"tool":prepared.name(),"resource":prepared.resource(),"reason":"branch_discipline","action":finding.action.as_str(),"target":finding.target.as_str(),"policy_revision":policy.revision()})).await?;
                return Ok(false);
            }
            if policy.auto_settles(prepared.name(), prepared.resource(), prepared.access()) {
                inner.store
                    .record(session, "permission.auto_allowed", json!({"run_id":run,"call_id":call,"tool":prepared.name(),"resource":prepared.resource(),"reason":"auto","policy_revision":policy.revision()}))
                    .await?;
                return Ok(true);
            }
        }
    }
    let input_hash = input_digest(
        inner.tools.location(),
        prepared.name(),
        prepared.resource(),
        prepared.input(),
    )?;
    let saved_authority = saved_rules(inner).await?;
    let shared_authority = match &inner.shared_permissions {
        Some(binding) => {
            let snapshot = binding.snapshot().await?;
            Some(
                json!({"authority":snapshot.project.authority,"project":snapshot.project.project,"directory":snapshot.directory,"workspace_id":snapshot.workspace_id,"migration":snapshot.migration}),
            )
        }
        None => None,
    };
    let mut descriptor = json!({
        "semantics":"exact-persistent-authority-v1","policy":policy.revision(),
        "boundary":inner.tools.grant_authority_descriptor(),"access":format!("{:?}",prepared.access()),
        "saved":saved_authority,
    });
    if let Some(shared) = shared_authority {
        descriptor["shared"] = shared;
    }
    let authority_revision = crate::permission::digest(&serde_json::to_vec(&descriptor)?);
    let mut targets = prepared.targets().to_vec();
    if targets.is_empty() {
        targets.push(prepared.resolved_path().to_string_lossy().into_owned());
    }
    let scope = crate::permission_grant::Scope::new(
        inner.tools.location().into(),
        authority_revision,
        prepared.name().into(),
        prepared.resource().into(),
        targets,
        input_hash.clone(),
    )?;
    if inner.store.has_permission_grant(scope.clone()).await? {
        inner.store.record(session,"permission.grant.used",json!({"run_id":run,"call_id":call,"tool":prepared.name(),"resource":prepared.resource(),"policy_revision":policy.revision()})).await?;
        return Ok(true);
    }
    let approval = Approval {
        request_id: uuid::Uuid::new_v4().to_string(),
        session_id: session.into(),
        run_id: run.into(),
        call_id: call.into(),
        location: inner.tools.location().into(),
        tool: prepared.name().into(),
        mcp: inner.tools.mcp_identity(prepared.name()),
        resource: prepared.resource().into(),
        input: prepared.input().clone(),
        input_hash,
        policy_revision: policy.revision().into(),
        matcher,
        expires_at_ms: now_ms().saturating_add(policy.timeout_ms()),
    };
    inner
        .store
        .request_approval_with_scope(approval.clone(), scope)
        .await?;
    inner.store.record(session,crate::events::Lifecycle::PermissionRequest.name(),json!({"run_id":run,"call_id":call,"tool":prepared.name(),"resource":prepared.resource()})).await?;
    let deadline =
        tokio::time::Instant::now() + std::time::Duration::from_millis(policy.timeout_ms());
    loop {
        if cancel.is_cancelled() {
            return Ok(false);
        }
        if let Some(binding) = &inner.shared_permissions {
            binding.require_run(run, &inner.id, lease).await?;
        }
        match inner
            .store
            .approval_state(&approval.request_id)
            .await?
            .as_str()
        {
            "allow" => {
                // The durable counterpart of the request record: a client
                // projecting the session status needs to know the wait ended,
                // or the phase reads as waiting for approval while a tool runs.
                inner.store.record(session,"permission.approved",json!({"run_id":run,"call_id":call,"tool":prepared.name(),"resource":prepared.resource()})).await?;
                return Ok(true);
            }
            "pending" => {}
            _ => {
                inner.store.record(session,crate::events::Lifecycle::PermissionDenied.name(),json!({"run_id":run,"call_id":call,"tool":prepared.name(),"resource":prepared.resource(),"reason":"approval_denied"})).await?;
                return Ok(false);
            }
        }
        if tokio::time::Instant::now() >= deadline || now_ms() >= approval.expires_at_ms {
            let expired = inner
                .store
                .resolve_approval(
                    session,
                    Response {
                        request_id: approval.request_id.clone(),
                        input_hash: approval.input_hash.clone(),
                        policy_revision: approval.policy_revision.clone(),
                        decision: Decision::Deny,
                        matcher: None,
                    },
                )
                .await;
            match expired {
                Ok(_) | Err(Error::ApprovalExpired | Error::ApprovalResolved) => {
                    inner.store.record(session,crate::events::Lifecycle::PermissionDenied.name(),json!({"run_id":run,"call_id":call,"tool":prepared.name(),"resource":prepared.resource(),"reason":"approval_expired"})).await?;
                    return Ok(false);
                }
                Err(error) => return Err(error),
            }
        }
        tokio::select! {_=cancel.cancelled()=>return Ok(false),_=tokio::time::sleep(std::time::Duration::from_millis(25))=>{}}
    }
}

/// Wait for a Session-owned job to settle, bounded by the tool contract and
/// the turn's cancellation. A missing job settles immediately, like a finished
/// one: the caller sees `job: null` instead of an error.
async fn wait_background(
    inner: &Inner,
    session: &str,
    wait: &crate::jobs::Wait,
    cancel: CancellationToken,
) -> Result<Value, ToolError> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(wait.timeout_ms);
    loop {
        let job = inner
            .store
            .job(session, &wait.job_id)
            .await
            .map_err(|error| ToolError::External(error.to_string()))?;
        let active = job
            .as_ref()
            .is_some_and(|job| matches!(job["state"].as_str(), Some("queued" | "running")));
        if !active {
            return Ok(json!({"job":job,"timedOut":false}));
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Ok(json!({"job":job,"timedOut":true}));
        }
        tokio::select! {
            _ = cancel.cancelled() => return Err(ToolError::Interrupted),
            _ = tokio::time::sleep(remaining.min(std::time::Duration::from_millis(50))) => {}
        }
    }
}

async fn cancel_background(inner: &Inner, session: &str, id: &str) -> Result<bool, Error> {
    let token = {
        let jobs = inner.jobs.lock().await;
        match jobs.get(id) {
            Some(job) => {
                if job.session != session {
                    return Err(Error::Invalid("job belongs to another Session".into()));
                }
                Some(job.cancel.clone())
            }
            None => None,
        }
    };
    let Some(token) = token else {
        return Ok(false);
    };
    if inner
        .store
        .job(session, id)
        .await?
        .is_none_or(|job| !matches!(job["state"].as_str(), Some("queued" | "running")))
    {
        return Ok(false);
    }
    token.cancel();
    Ok(true)
}

/// Admit a background command watch: durable job admission, live stdout
/// filtered by an optional regex, batched notices on the progress channel,
/// hard timeout kills the child. Cancel flows through cancel_job.
async fn start_monitor(
    inner: &Arc<Inner>,
    session: &str,
    run: &str,
    call: &str,
    prepared: Prepared,
) -> Result<Value, ToolError> {
    if inner.stop.is_cancelled() {
        return Err(ToolError::Interrupted);
    }
    let input = crate::monitor::Input::parse(prepared.input().clone())?;
    let matcher = input.matcher()?;
    let timeout = input.timeout();
    let description = input.description.clone();
    let output_description = description.clone();
    let mut jobs = inner.jobs.lock().await;
    let session_running = jobs.values().filter(|job| job.session == session).count();
    if let Err(reason) = crate::jobs::check_running_quota(jobs.len(), session_running) {
        return Ok(json!({"error": reason, "quota_exceeded": true}));
    }
    let admission = inner
        .store
        .create_job_for(session, run, call, prepared.input().clone(), "monitor")
        .await
        .map_err(|error| ToolError::Io(std::io::Error::other(error.to_string())))?;
    if admission["duplicate"] == true {
        return Ok(admission);
    }
    let id = admission["job_id"]
        .as_str()
        .ok_or(ToolError::InvalidInput)?
        .to_owned();
    let token = inner.stop.child_token();
    let owner = session.to_owned();
    let task_id = id.clone();
    let task_inner = inner.clone();
    let (job_owner, job_token, job_id) = (owner.clone(), token.clone(), id.clone());
    let join = tokio::spawn(async move {
        // The monitor work runs one task down so a panic in it cannot leave
        // the job's durable record running forever: the outer task settles it
        // failed through the same durable-input settle a stop would use
        // (#2984).
        let work_owner = owner.clone();
        let work_inner = task_inner.clone();
        let work_id = task_id.clone();
        let work = tokio::spawn(async move {
            let (mut group, stdout, _temp) =
                match spawn_sandboxed_monitor(&work_inner, &input, timeout).await {
                    Ok(spawned) => spawned,
                    Err(error) => {
                        let _ = work_inner
                            .store
                            .record(
                                &work_owner,
                                "monitor.failed",
                                json!({"job_id":work_id,"message":error.to_string()}),
                            )
                            .await;
                        let _ = finish_background_job(
                            &work_inner,
                            &work_owner,
                            &work_id,
                            "failed",
                            json!({"error":error.to_string()}),
                        )
                        .await;
                        work_inner.jobs.lock().await.remove(&work_id);
                        return;
                    }
                };
            if let Err(error) = work_inner.store.start_job(&work_owner, &work_id).await {
                let _ = work_inner
                    .store
                    .record(
                        &work_owner,
                        "monitor.failed",
                        json!({"job_id":work_id,"message":error.to_string()}),
                    )
                    .await;
                work_inner.jobs.lock().await.remove(&work_id);
                return;
            }
            let mut reader = tokio::io::BufReader::new(stdout).lines();
            let mut batcher = crate::monitor::Batcher::default();
            let mut window = tokio::time::interval(tokio::time::Duration::from_millis(
                crate::monitor::BATCH_WINDOW_MS,
            ));
            window.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            window.reset();
            let deadline =
                tokio::time::Instant::now() + std::time::Duration::from_millis(input.timeout());
            let mut stdout_open = true;
            loop {
                tokio::select! {
                    biased;
                    _ = token.cancelled() => {
                        group.terminate();
                        // An explicit cancel_job result already told the model;
                        // a session stop means nobody is listening. Either way a
                        // durable "job finished" wake would be pure noise.
                        let _ = work_inner
                            .store
                            .finish_job_quiet(
                                &work_owner,
                                &work_id,
                                "cancelled",
                                json!({"reason":"cancelled_by_request"}),
                            )
                            .await;
                        work_inner.jobs.lock().await.remove(&work_id);
                        return;
                    }
                    _ = tokio::time::sleep_until(deadline) => {
                        group.terminate();
                        let _ = work_inner
                            .store
                            .record(&work_owner, "monitor.timeout", json!({"job_id":work_id,"timeout_ms":input.timeout()}))
                            .await;
                        let notice = batcher.flush(true, &work_id, description.as_deref());
                        finish_monitor_job(
                            &work_inner,
                            &work_owner,
                            &work_id,
                            "failed",
                            format!("timed out after {} ms (state failed)", input.timeout()),
                            notice,
                            json!({"timed_out":true}),
                        )
                        .await;
                        break;
                    }
                    _ = window.tick() => {
                        if let Some(notice) = batcher.flush(true, &work_id, description.as_deref()) {
                            emit_monitor_notice(&work_inner, &work_owner, &work_id, notice).await;
                        }
                    }
                    line = reader.next_line(), if stdout_open => {
                        match line {
                            Ok(Some(line)) => { batcher.feed(matcher.as_ref(), &line); }
                            // Closing stdout is not process exit. Keep polling
                            // cancellation and timeout while waiting for the child.
                            _ => { stdout_open = false; }
                        }
                    }
                    // Drain stdout before settling so a short-lived command's last
                    // matching lines cannot lose a race against process exit.
                    status = group.child.wait(), if !stdout_open => {
                        let code = status.map(|status| status.code().unwrap_or(-1)).unwrap_or(-1);
                        let _ = work_inner.store.record(&work_owner, "monitor.exited", json!({"job_id":work_id,"code":code})).await;
                        let notice = batcher.flush(true, &work_id, description.as_deref());
                        let state = if code == 0 { "completed" } else { "failed" };
                        finish_monitor_job(
                            &work_inner,
                            &work_owner,
                            &work_id,
                            state,
                            format!("finished (exit code {code})"),
                            notice,
                            json!({"exit_code":code}),
                        )
                        .await;
                        break;
                    }
                }
            }
            group.terminate();
            work_inner.jobs.lock().await.remove(&work_id);
        });
        if work.await.is_err() {
            // The task died mid-flight: settle through the same durable input
            // a stop would admit, so the Session learns the watch ended and
            // the job's record is terminal (#2984).
            finish_monitor_job(
                &task_inner,
                &owner,
                &task_id,
                "failed",
                "the monitor task panicked (state failed)".to_string(),
                None,
                json!({"error":"job execution task panicked"}),
            )
            .await;
            task_inner.jobs.lock().await.remove(&task_id);
        }
    });
    jobs.insert(
        job_id,
        Background {
            session: job_owner,
            cancel: job_token,
            rearm: CancellationToken::new(),
            join,
        },
    );
    Ok(json!({
        "job_id":id,
        "description":output_description,
        "output":"watching stdout; matching lines arrive as monitor.notice progress events; cancel with cancel_job",
        "timeout_ms":timeout,
    }))
}

async fn emit_monitor_notice(inner: &Inner, session: &str, job: &str, notice: Value) {
    let admitted = inner
        .store
        .admit(Input {
            agent_references: Default::default(),
            command: None,
            session_id: session.to_owned(),
            input_id: format!("monitor:{job}:{}", uuid::Uuid::new_v4()),
            prompt: crate::monitor::render_notice_text(job, &notice),
            delivery: Delivery::Steer,
        })
        .await;
    let admitted = match admitted {
        Ok(admitted) => admitted,
        Err(error) => {
            let _ = inner
                .store
                .record(
                    session,
                    "monitor.notice_failed",
                    json!({"job_id":job,"message":error.to_string()}),
                )
                .await;
            return;
        }
    };
    inner.progress.send(notice);
    let _ = notify_admission(
        inner,
        session,
        &admitted,
        "monitor.wake_failed",
        json!({"job_id":job,"input_id":admitted.input_id}),
    )
    .await;
}

/// Settle a finished monitor with ONE durable input: the terminal state plus
/// the final matched lines. The generic job-finished admission would double-
/// wake the Session even though the notice already carries the output.
async fn finish_monitor_job(
    inner: &Inner,
    session: &str,
    job: &str,
    state: &str,
    state_text: String,
    notice: Option<Value>,
    result: Value,
) {
    if let Some(notice) = &notice {
        inner.progress.send(notice.clone());
    }
    // A completed run that matched nothing since its last notice has nothing
    // new to say: the match already woke the session once, and a second
    // "finished" message only repeats the envelope. Abnormal settles and
    // settles that carry fresh lines still speak.
    if state == "completed" && notice.is_none() {
        if let Err(error) = inner
            .store
            .finish_job_quiet(session, job, state, result)
            .await
        {
            let _ = inner
                .store
                .record(
                    session,
                    "monitor.notice_failed",
                    json!({"job_id":job,"message":error.to_string()}),
                )
                .await;
        }
        return;
    }
    let prompt = crate::monitor::render_finish_text(job, &state_text, notice.as_ref());
    let admitted = inner
        .store
        .admit(Input {
            agent_references: Default::default(),
            command: None,
            session_id: session.to_owned(),
            // Per-admission identity: the finish text varies with the notice and
            // state snapshot, so a fixed "monitor:{job}:finished" collides with
            // itself on a second delivery and surfaces as Error::Conflict
            // ("input id conflicts with an existing admission"). The notice path
            // above already appends a uuid for the same reason.
            input_id: format!("monitor:{job}:finished:{}", uuid::Uuid::new_v4()),
            prompt,
            delivery: Delivery::Steer,
        })
        .await;
    if let Err(error) = &admitted {
        let _ = inner
            .store
            .record(
                session,
                "monitor.notice_failed",
                json!({"job_id":job,"message":error.to_string()}),
            )
            .await;
    }
    if let Err(error) = inner
        .store
        .finish_job_quiet(session, job, state, result)
        .await
    {
        let _ = inner
            .store
            .record(
                session,
                "monitor.settle_failed",
                json!({"job_id":job,"message":error.to_string()}),
            )
            .await;
        return;
    }
    if let Ok(admitted) = admitted {
        let _ = notify_admission(
            inner,
            session,
            &admitted,
            "monitor.wake_failed",
            json!({"job_id":job,"input_id":admitted.input_id}),
        )
        .await;
    }
}

/// Launch a monitor command through the same sandboxed runner the process
/// tools use: seatbelt on macOS, Landlock on Linux, AppContainer on Windows.
/// stdout stays piped so the caller can stream matching lines; the minimal
/// environment matches the previous direct spawn.
async fn spawn_sandboxed_monitor(
    inner: &Arc<Inner>,
    input: &crate::monitor::Input,
    timeout_ms: u64,
) -> Result<
    (
        crate::process::Group,
        tokio::process::ChildStdout,
        tempfile::TempDir,
    ),
    ToolError,
> {
    let runner = inner
        .tools
        .process_runner()
        .ok_or(ToolError::Unsupported)?
        .to_owned();
    let workspace = inner.tools.location().to_owned();
    let envs: Vec<(String, String)> = if cfg!(windows) {
        std::env::vars()
            .filter(|(key, _)| {
                matches!(
                    key.to_ascii_uppercase().as_str(),
                    "PATH"
                        | "PATHEXT"
                        | "SYSTEMROOT"
                        | "SYSTEMDRIVE"
                        | "WINDIR"
                        | "COMSPEC"
                        | "USERPROFILE"
                        | "HOMEDRIVE"
                        | "HOMEPATH"
                        | "TEMP"
                        | "TMP"
                )
            })
            .collect()
    } else {
        vec![
            (
                "PATH".into(),
                "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin".into(),
            ),
            (
                "HOME".into(),
                std::env::var("HOME").unwrap_or_else(|_| "/root".into()),
            ),
            ("LANG".into(), "C.UTF-8".into()),
        ]
    };
    let argv = if cfg!(windows) {
        vec![
            std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
            "/d".into(),
            "/s".into(),
            "/c".into(),
            input.command.clone(),
        ]
    } else {
        vec!["/bin/sh".into(), "-c".into(), input.command.clone()]
    };
    let (mut group, master, temp) = crate::process::spawn(
        std::path::Path::new(&runner),
        std::path::Path::new(&workspace),
        std::path::Path::new(&workspace),
        argv,
        timeout_ms,
        false,
        false,
        inner.tools.process_network_allowed(),
        inner.tools.process_sandbox(),
        &envs,
        &inner.tools.writable_roots(),
    )
    .await?;
    if master.is_some() {
        return Err(ToolError::Unsupported);
    }
    let stdout = group.child.stdout.take().ok_or(ToolError::Unsupported)?;
    Ok((group, stdout, temp))
}

async fn start_background(
    inner: &Arc<Inner>,
    session: &str,
    run: &str,
    call: &str,
    prepared: Prepared,
) -> Result<Value, ToolError> {
    if inner.stop.is_cancelled() {
        return Err(ToolError::Interrupted);
    }
    let mut jobs = inner.jobs.lock().await;
    let session_running = jobs.values().filter(|job| job.session == session).count();
    if let Err(reason) = crate::jobs::check_running_quota(jobs.len(), session_running) {
        return Ok(json!({"error": reason, "quota_exceeded": true}));
    }
    let admission = inner
        .store
        .create_job(session, run, call, prepared.input().clone())
        .await
        .map_err(|error| ToolError::Io(std::io::Error::other(error.to_string())))?;
    if admission["duplicate"] == true {
        return Ok(admission);
    }
    let id = admission["job_id"]
        .as_str()
        .ok_or(ToolError::InvalidInput)?
        .to_owned();
    let token = inner.stop.child_token();
    let task_token = token.clone();
    let owner = session.to_owned();
    let task_owner = owner.clone();
    let task_id = id.clone();
    let task_inner = inner.clone();
    let join = tokio::spawn(async move {
        let work_inner = task_inner.clone();
        let work_owner = task_owner.clone();
        let work_id = task_id.clone();
        let work = tokio::spawn(async move {
            background(work_inner, &work_owner, &work_id, prepared, task_token).await
        });
        let result = match work.await {
            Ok(result) => result,
            Err(_) => {
                // A panic is a defect, not an open question: the durable
                // record settles failed instead of an unknowable limbo.
                finish_background_job(
                    &task_inner,
                    &task_owner,
                    &task_id,
                    "failed",
                    json!({"error":"job execution task panicked"}),
                )
                .await
            }
        };
        if let Err(error) = result {
            task_inner.progress.send(json!({"session_id":task_owner,"kind":"job.error","job_id":task_id,"message":error.to_string()}));
        }
        task_inner.jobs.lock().await.remove(&task_id);
    });
    jobs.insert(
        id,
        Background {
            session: owner,
            cancel: token,
            rearm: CancellationToken::new(),
            join,
        },
    );
    Ok(admission)
}

/// Fill `output` on listed jobs from the in-memory tail of a running one: the
/// stored answer only has a tail once the job's result lands, and the question
/// the list answers — what is it saying — is asked while it runs (#1962).
async fn running_output(inner: &Inner, mut jobs: Vec<Value>) -> Vec<Value> {
    let tails = inner.job_output.lock().await;
    for job in jobs.iter_mut() {
        if job["output"]
            .as_str()
            .is_some_and(|output| !output.is_empty())
        {
            continue;
        }
        let Some(tail) = job["job_id"].as_str().and_then(|id| tails.get(id)) else {
            continue;
        };
        job["output"] = json!(tail.text);
        // When it last said anything, so a host can show the wait as moving
        // rather than as a bare clock beside a job that stopped talking.
        job["last_output_at_ms"] = json!(tail.at_ms);
    }
    jobs
}

async fn background(
    inner: Arc<Inner>,
    session: &str,
    id: &str,
    prepared: Prepared,
    cancel: CancellationToken,
) -> Result<(), Error> {
    let permit = inner.job_pool.acquire(session, &cancel).await.ok();
    let Some(_permit) = permit else {
        finish_background_job(
            &inner,
            session,
            id,
            "cancelled",
            json!({"reason":"cancelled_before_dispatch"}),
        )
        .await?;
        return Ok(());
    };
    inner.store.start_job(session, id).await?;
    // Keep the newest text a running job produced, so `job_list` can answer
    // what it is saying before its result exists (#1962).
    let (output_tx, mut output_rx) = mpsc::channel::<Value>(64);
    let tail_inner = inner.clone();
    let tail_id = id.to_owned();
    let tail = tokio::spawn(async move {
        while let Some(part) = output_rx.recv().await {
            let Some(text) = part["text"].as_str() else {
                continue;
            };
            let mut tails = tail_inner.job_output.lock().await;
            let entry = tails.entry(tail_id.clone()).or_default();
            entry.text.push_str(text);
            entry.at_ms = crate::approval::now_ms();
            let count = entry.text.chars().count();
            if count > LIVE_OUTPUT_CHARS {
                entry.text = entry.text.chars().skip(count - LIVE_OUTPUT_CHARS).collect();
            }
        }
    });
    let result = inner
        .tools
        .clone()
        .with_read_scope(session)
        .execute_background(prepared, cancel.clone(), Some(output_tx))
        .await;
    let _ = tail.await;
    inner.job_output.lock().await.remove(id);
    let (state, output) = match result {
        Ok(output) => {
            let state = if output["reason"] == "cancelled" {
                "cancelled"
            } else if output["reason"] == "completed" && output["exit_code"] == 0 {
                "completed"
            } else {
                "failed"
            };
            (state, output)
        }
        Err(ToolError::Interrupted) => ("cancelled", json!({"reason":"cancelled_before_dispatch"})),
        Err(error) => ("failed", json!({"error":error.to_string()})),
    };
    finish_background_job(&inner, session, id, state, output).await?;
    Ok(())
}

async fn finish_background_job(
    inner: &Inner,
    session: &str,
    id: &str,
    state: &str,
    output: Value,
) -> Result<(), Error> {
    let admitted = inner.store.finish_job(session, id, state, output).await?;
    notify_admission(
        inner,
        session,
        &admitted,
        "job.wake_failed",
        json!({"job_id":id,"input_id":admitted.input_id}),
    )
    .await
}

fn parallel_tool_concurrency() -> usize {
    std::env::var("MIAO_TOOL_PARALLEL_CONCURRENCY")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .map_or(4, |n| n.clamp(1, 16))
}

/// Conflict-aware bounded parallel read wave: starting from the current tool
/// index, collects the contiguous run of approved, hook-free native reads up to
/// the next write/unknown barrier and runs them concurrently up to the bounded
/// pool concurrency. Any write or non-batchable tool acts as an ordering barrier
/// so later reads never run ahead of earlier writes, while subsequent read runs
/// after a write still overlap as their own parallel wave.
async fn execute_read_batch_slice(
    inner: &Inner,
    session: &str,
    run: &str,
    blocks: &[&Value],
    cancel: CancellationToken,
    policy: &Policy,
    agent: Option<&crate::session_agent::AgentManifest>,
) -> Result<HashMap<String, (Value, bool)>, Error> {
    if cancel.is_cancelled() || !inner.tools.hooks().is_empty() || inner.tool_replay.is_some() {
        return Ok(HashMap::new());
    }
    let concurrency = parallel_tool_concurrency();
    let mut prepared = Vec::new();
    for &block in blocks {
        let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str()) else {
            break;
        };
        if block["input_error"].is_string() || block["provider_executed"] == true {
            break;
        }
        let Ok(tool) = inner
            .tools
            .clone()
            .with_read_scope(session)
            .prepare(name, block["input"].clone())
            .await
        else {
            break;
        };
        // Membership is declaration-driven (ADR-13): a call joins the batch
        // when its own declaration says it only reads a named resource, not
        // because of its name. Anything that declares a write — or anything
        // undeclared — conflicts with the batch and stays serial.
        if agent.is_some_and(|agent| !agent.permits(tool.name()))
            || !tool.batchable_read()
            || tool.access() != crate::permission::Access::Read
            || tool.resource().is_empty()
            || policy
                .assess_input(
                    tool.name(),
                    tool.resource(),
                    tool.access(),
                    Some(tool.input()),
                )
                .0
                != Decision::Allow
        {
            break;
        }
        prepared.push((id.to_owned(), tool));
        if prepared.len() == 16 {
            break;
        }
    }
    if !(2..=16).contains(&prepared.len()) || cancel.is_cancelled() {
        return Ok(HashMap::new());
    }
    inner
        .store
        .record(
            session,
            "tool.parallel.started",
            json!({"run_id":run,"call_ids":prepared.iter().map(|(id,_)| id).collect::<Vec<_>>(),"resources":prepared.iter().map(|(_,tool)| tool.resource()).collect::<Vec<_>>(),"concurrency":concurrency}),
        )
        .await?;
    for (id, tool) in &prepared {
        inner
            .store
            .record(
                session,
                crate::events::Lifecycle::PreToolUse.name(),
                json!({"run_id":run,"call_id":id,"tool":tool.name()}),
            )
            .await?;
        inner.store.mark_dispatched(session, run, id).await?;
    }
    let order: Vec<_> = prepared
        .iter()
        .map(|(id, tool)| (id.clone(), tool.name().to_owned()))
        .collect();
    // The started event declares a bound; this gauge is the settlement receipt
    // that the declared reads actually overlapped — admission alone does not
    // prove it, and a serialized execution would report 1.
    let admitted = prepared.len();
    let in_flight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let mut pending = futures_util::stream::iter(prepared.into_iter().map(|(id, tool)| {
        let cancel = cancel.child_token();
        let in_flight = in_flight.clone();
        let peak = peak.clone();
        async move {
            let now = in_flight.fetch_add(1, Ordering::Relaxed) + 1;
            peak.fetch_max(now, Ordering::Relaxed);
            // Instant tools would otherwise settle inside their first poll and
            // the receipt would report a serialization the executor never
            // imposed. Yield after entering so the batch's futures interleave
            // deterministically on the first poll round.
            tokio::task::yield_now().await;
            let ask = crate::worker::AskBridge {
                store: &inner.store,
                location: inner.tools.location(),
                session,
                run,
                call: &id,
            };
            let result = inner
                .tools
                .clone()
                .with_read_scope(session)
                .execute_prepared(tool, policy, cancel, Some(&ask))
                .await;
            in_flight.fetch_sub(1, Ordering::Relaxed);
            (id, result)
        }
    }))
    .buffer_unordered(concurrency);
    let mut results = HashMap::new();
    while let Some((id, result)) = pending.next().await {
        let outcome = match result {
            Ok(output) => (output, false),
            Err(error) => (json!({"error":error.to_string()}), true),
        };
        results.insert(id, outcome);
    }
    inner
        .store
        .record(
            session,
            "tool.parallel.finished",
            json!({"run_id":run,"admitted":admitted,"concurrency":concurrency,"peak_in_flight":peak.load(Ordering::Relaxed)}),
        )
        .await?;
    // Settle every admitted read before the runner can return on cancellation
    // or a repeat limit; projected receipts preserve the provider's call order.
    for (id, name) in order {
        let (output, is_error) = &results[&id];
        inner
            .store
            .tool_result(session, run, &id, output.clone(), *is_error)
            .await?;
        inner
            .store
            .record(
                session,
                crate::events::Lifecycle::PostToolUse.name(),
                json!({"run_id":run,"call_id":id,"tool":name,"is_error":is_error}),
            )
            .await?;
    }
    Ok(results)
}

/// Repeats `tool.waiting` on the progress channel while a serial call has not
/// settled, so a client can tell a slow tool or a pending approval from a wedged
/// engine. The guard owns one task: dropping it — the normal path, an early
/// return on cancellation, or a panic — stops the notices at once.
struct WaitNotice(JoinHandle<()>);

impl WaitNotice {
    fn start(
        progress: &crate::progress::Fanout,
        session: &str,
        run: &str,
        step: usize,
        call: &str,
        tool: &str,
    ) -> Self {
        // The notice is progress, never provider output: it is not durable, it
        // does not count toward the turn's completion, and a replay never sees
        // it.
        let progress = progress.clone();
        let payload = json!({
            "session_id": session, "run_id": run, "step": step,
            "kind": "tool.waiting", "call_id": call, "tool": tool,
        });
        Self(tokio::spawn(async move {
            let started = std::time::Instant::now();
            loop {
                tokio::time::sleep(TOOL_WAIT_NOTICE).await;
                if progress.receiver_count() == 0 {
                    continue;
                }
                let mut frame = payload.clone();
                frame["elapsed_ms"] = json!(started.elapsed().as_millis() as u64);
                progress.send(frame);
            }
        }))
    }
}

impl Drop for WaitNotice {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn validate_agent(inner: &Inner, agent: &crate::session_agent::AgentManifest) -> Result<(), Error> {
    agent.validate()?;
    inner.policy().for_agent(Some(agent))?;
    if let Some(model) = &agent.model {
        crate::session_model::select(&inner.provider(), Some(model))?;
    }
    if let Some(surface) = &agent.tools {
        let known = inner
            .tools
            .definitions()
            .into_iter()
            .map(|tool| tool.name)
            .collect::<std::collections::HashSet<_>>();
        for name in surface.allow.iter().chain(surface.deny.iter()) {
            if !known.contains(name) {
                return Err(Error::Invalid(format!(
                    "agent references an unknown tool: {name}"
                )));
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod continuation_id_tests {
    use super::*;

    #[test]
    fn every_self_continuation_attempt_gets_its_own_identity() {
        // Two activations of one run restart the attempt counter, and a pause
        // between them cancels the rows the first activation admitted. Shared
        // ids turned that sequence into Error::Conflict, which failed the
        // whole run; the fresh suffix per attempt is what keeps the second
        // activation's admission independent.
        let first = continuation_input_id("goal", "run-1", 1);
        let second = continuation_input_id("goal", "run-1", 1);
        assert_ne!(first, second);
        assert!(first.starts_with("goal:run-1:1:"));
        assert_ne!(
            continuation_input_id("empty", "run-1", 0),
            continuation_input_id("empty", "run-1", 0)
        );
    }
}

#[cfg(test)]
mod note_identity_tests {
    use super::*;
    use crate::protocol::{Delivery, Input};
    use crate::state::Mutation;

    #[test]
    fn one_note_identity_dedupes_a_repeat_but_not_changed_text() {
        let signature = json!({"todos":[]}).to_string();
        let first = "Task paused: 2 background job(s) still running.";
        let second = "Task paused: 1 background job(s) still running.";
        assert_eq!(
            note_identity("loop-paused", &signature, 0, first),
            note_identity("loop-paused", &signature, 0, first)
        );
        assert_ne!(
            note_identity("loop-paused", &signature, 0, first),
            note_identity("loop-paused", &signature, 0, second)
        );
    }

    /// The observed failure: a Session paused twice on the same unchanged todo
    /// list while its running-job count fell from two to one. Both pauses
    /// derived the same signature and round, so the second write collided with
    /// the first and failed the run instead of recording the new count.
    #[tokio::test]
    async fn a_pause_whose_counts_changed_is_a_new_note_not_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let store = session_store(dir.path()).await;
        let signature = json!({"todos":[]}).to_string();
        let texts = [
            "Task paused: 2 background job(s) still running. The session resumes automatically as each one finishes — no action needed.",
            "Task paused: 1 background job(s) still running. The session resumes automatically as each one finishes — no action needed.",
        ];
        for text in texts {
            store
                .inject(
                    "s",
                    &note_identity("loop-paused", &signature, 0, text),
                    text,
                    "engine",
                )
                .await
                .unwrap();
        }
        // The identical repeat still dedupes instead of doubling the transcript.
        store
            .inject(
                "s",
                &note_identity("loop-paused", &signature, 0, texts[1]),
                texts[1],
                "engine",
            )
            .await
            .unwrap();
        let notes = store
            .events("s", 0, 500)
            .await
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "message.synthetic")
            .count();
        assert_eq!(notes, 2);
    }

    /// A block write carries changing stall counters too, and a re-arm of the
    /// same list carries whichever arrival lifted it, so their state operation
    /// ids must not make a changed payload look like a conflicting rewrite.
    #[tokio::test]
    async fn a_block_and_a_rearm_whose_payloads_changed_are_new_writes() {
        let dir = tempfile::tempdir().unwrap();
        let store = session_store(dir.path()).await;
        let signature = json!({"todos":[]}).to_string();
        for worked in [3, 4] {
            let mut goal = json!({"objective":"Finish tasks","status":"blocked","autonomous":true});
            goal["evidence"] = json!(format!(
                "loop: no todo changed state for {worked} continuation turns (round 2 of this list)."
            ));
            store
                .update_state(
                    "s",
                    &note_identity("loop-blocked", &signature, 2, &goal.to_string()),
                    Mutation::parse("goal", goal).unwrap(),
                )
                .await
                .unwrap();
        }
        for arriving in ["operator message", "background notification"] {
            let mut goal = json!({"objective":"Finish tasks","status":"active","autonomous":true});
            goal["evidence"] = json!(format!(
                "loop: resumed automatically by an arriving {arriving}."
            ));
            store
                .update_state(
                    "s",
                    &note_identity("loop-armed", &signature, 2, &goal.to_string()),
                    Mutation::parse("goal", goal).unwrap(),
                )
                .await
                .unwrap();
        }
        assert_eq!(
            store.state("s").await.unwrap()["goal"]["value"]["status"],
            "active"
        );
    }

    async fn session_store(dir: &std::path::Path) -> Store {
        let store = Store::open(dir.join("engine.db")).await.unwrap();
        store
            .admit_attachments_at(
                Input {
                    agent_references: Default::default(),
                    command: None,
                    session_id: "s".into(),
                    input_id: "one".into(),
                    prompt: "Work on the authorized tasks".into(),
                    delivery: Delivery::Steer,
                },
                Vec::new(),
                Some(
                    std::fs::canonicalize(dir)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                ),
            )
            .await
            .unwrap();
        store
    }
}

#[cfg(test)]
mod peer_tests {
    use super::*;

    #[test]
    fn a_peer_with_no_task_record_is_unknown_not_completed() {
        // "Nothing recorded" and "finished" are different answers: the second
        // would tell a caller its work is done.
        assert_eq!(
            task_observation(&json!({"todos":null,"goal":null})),
            "unknown"
        );
        assert_eq!(
            task_observation(&json!({"todos":{"value":{"todos":[]}},"goal":null})),
            "unknown"
        );
    }

    #[test]
    fn a_waiting_todo_is_parked_and_an_active_goal_is_unfinished() {
        let waiting = json!({"todos":{"value":{"todos":[
            {"content":"first","status":"completed"},
            {"content":"second","status":"waiting"}
        ]}},"goal":null});
        assert_eq!(task_observation(&waiting), "parked");
        let goal = json!({
            "todos":{"value":{"todos":[{"content":"only","status":"completed"}]}},
            "goal":{"value":{"objective":"ship it","status":"active"}}
        });
        assert_eq!(task_observation(&goal), "unfinished");
    }

    #[test]
    fn cancelled_work_and_a_blocked_goal_are_not_unfinished() {
        // A cancelled item is history, not a task the peer still owes. A list
        // that only has cancelled items is completed, not unfinished.
        let cancelled = json!({"todos":{"value":{"todos":[
            {"content":"first","status":"cancelled"}
        ]}},"goal":null});
        assert_eq!(task_observation(&cancelled), "completed");
        // An externally blocked goal parks the Session even when the checklist
        // has not been rewritten yet.
        let blocked = json!({
            "todos":{"value":{"todos":[{"content":"only","status":"pending"}]}},
            "goal":{"value":{"objective":"ship it","status":"blocked"}}
        });
        assert_eq!(task_observation(&blocked), "parked");
        // One runnable item is still work, even beside a held one.
        let mixed = json!({"todos":{"value":{"todos":[
            {"content":"first","status":"waiting"},
            {"content":"second","status":"pending"}
        ]}},"goal":null});
        assert_eq!(task_observation(&mixed), "unfinished");
    }

    #[test]
    fn wake_never_leaves_mail_without_starting_the_peer() {
        assert_eq!(wake_requested("never", true, ""), Ok(false));
    }

    #[test]
    fn wake_always_needs_a_stated_reason() {
        assert!(wake_requested("always", false, "   ").is_err());
        assert_eq!(
            wake_requested("always", false, "the operator asked"),
            Ok(true)
        );
    }

    /// `if_active` is the default, so an unset policy has to behave like it.
    #[test]
    fn wake_if_active_follows_what_the_peer_is_doing() {
        assert_eq!(wake_requested("if_active", true, ""), Ok(true));
        assert_eq!(wake_requested("if_active", false, ""), Ok(false));
        assert_eq!(wake_requested("", true, ""), Ok(true));
    }

    /// The receipt is the product surface a reply must name, so its wire shape
    /// is pinned: the resolved recipient travels as `sessionID`, the wake uses
    /// the spec's vocabulary, and absent linkage is omitted rather than null.
    #[test]
    fn a_peer_receipt_serializes_to_the_documented_wire_shape() {
        use crate::protocol::{PeerReceipt, PeerWake};
        let receipt = PeerReceipt {
            session_id: "b".into(),
            receipt: "msg_1".into(),
            duplicate: false,
            wake: PeerWake::Requested,
            reason: Some("the operator asked".into()),
            reply_to: None,
        };
        let value = serde_json::to_value(&receipt).unwrap();
        assert_eq!(value["sessionID"], "b");
        assert_eq!(value["receipt"], "msg_1");
        assert_eq!(value["wake"], "requested");
        assert_eq!(value["reason"], "the operator asked");
        assert!(value.get("reply_to").is_none(), "{value}");
        assert_eq!(value["duplicate"], false);
        let round: PeerReceipt = serde_json::from_value(value).unwrap();
        assert_eq!(round, receipt);
        let quiet = PeerReceipt {
            wake: PeerWake::NotRequested,
            reason: None,
            ..receipt
        };
        assert_eq!(
            serde_json::to_value(&quiet).unwrap()["wake"],
            "not_requested"
        );
        assert!(
            !serde_json::to_string(&quiet).unwrap().contains("reason"),
            "an unstated reason is omitted, not null"
        );
    }

    /// A peer read returns what the peer said, not its tool schemas or its
    /// private reasoning.
    #[test]
    fn a_peer_read_keeps_only_the_readable_text() {
        let message = json!({"role":"assistant","content":[
            {"type":"reasoning","text":"hidden"},
            {"type":"text","text":"the finding"},
            {"type":"tool_use","id":"call_1","name":"bash","input":{"command":"ls"}}
        ]});
        assert_eq!(message_text(&message), "the finding");
        assert_eq!(
            message_text(&json!({"role":"user","content":"plain"})),
            "plain"
        );
    }

    #[test]
    fn every_recorded_todo_completed_with_no_goal_is_completed() {
        let done = json!({"todos":{"value":{"todos":[
            {"content":"first","status":"completed"}
        ]}},"goal":{"value":{"objective":"ship it","status":"completed"}}});
        assert_eq!(task_observation(&done), "completed");
    }
}

#[cfg(test)]
mod window_tests {
    use super::*;

    fn window(of: u64) -> ContextLimits {
        window_limits(of)
    }

    #[test]
    fn an_operator_override_beats_every_other_window() {
        let resolved = resolve_limits(Some(window(200_000)), Some(1_000_000), Some(window(90_000)));
        assert_eq!(resolved.map(|limits| limits.window), Some(200_000));
    }

    #[test]
    fn a_sessions_own_declaration_beats_a_learned_window() {
        let resolved = resolve_limits(None, Some(1_000_000), Some(window(90_000)));
        assert_eq!(resolved.map(|limits| limits.window), Some(1_000_000));
    }

    #[test]
    fn a_learned_window_is_the_last_resort() {
        assert_eq!(
            resolve_limits(None, None, Some(window(90_000))).map(|limits| limits.window),
            Some(90_000)
        );
        assert_eq!(
            resolve_limits(None, None, None).map(|limits| limits.window),
            None
        );
    }

    #[test]
    fn a_window_plans_the_way_the_product_plans_the_default_model() {
        let limits = window(1_000_000);
        assert_eq!(limits.window, 1_000_000);
        assert_eq!(limits.headroom, 40_000 + 2_048 + 20_000);
        // A pass is planned by the size one summarizer call can carry, not by a
        // message count, so the message cap stays off; folding is the operator's
        // choice and stays off by default.
        assert_eq!(limits.per_pass, 0);
        assert_eq!(limits.fold_ratio, 0.0);
        assert_eq!(limits.protect_turns, 2);
    }

    #[test]
    fn a_refusal_bounds_the_request_even_when_the_count_says_it_fits() {
        // The endpoint refused this history, and the only count available is a
        // local estimate that reads under the window. That must still bound:
        // nothing else can shrink a Session whose recent requests were all refused.
        let budget = bound_budget(1_048_576, 62_048, true, Some(1_046_000), false, 900_000);
        assert_eq!(budget, Some(1_048_576 - 62_048));
    }

    #[test]
    fn a_count_over_the_window_bounds_the_request_without_a_refusal() {
        let budget = bound_budget(1_000_000, 20_000, false, Some(1_000_001), false, 900_000);
        assert_eq!(budget, Some(980_000));
    }

    #[test]
    fn a_request_that_fits_and_was_never_refused_is_left_alone() {
        assert_eq!(
            bound_budget(1_000_000, 20_000, false, Some(500_000), false, 900_000),
            None
        );
        assert_eq!(
            bound_budget(1_000_000, 20_000, false, None, false, 900_000),
            None
        );
    }

    #[test]
    fn only_a_refusal_lets_a_request_be_bounded_before_it_is_sent() {
        // A window the shipped catalog declares is a budget to plan against; it
        // is not evidence that the history does not fit, and treating it as a
        // refusal capped requests below the trigger's own threshold, where
        // compaction could never fire.
        assert!(!refusal_evidence(false, None, None));
        // The endpoint stated a window when it refused this history.
        assert!(refusal_evidence(false, None, Some(128_000)));
        // An operator override and a host declaration each describe what to plan
        // against, and neither was a refusal.
        assert!(!refusal_evidence(true, None, Some(128_000)));
        assert!(!refusal_evidence(false, Some(128_000), Some(128_000)));
    }

    #[test]
    fn a_tripped_summarizer_bounds_the_request_once_the_trigger_threshold_is_crossed() {
        // The summarizer was refused three times, so the planned shrink cannot
        // run. Past the trigger threshold the deterministic bound is the only
        // protection left; waiting for the endpoint to refuse costs the turn.
        assert_eq!(
            bound_budget(1_000_000, 62_048, false, Some(900_000), true, 900_000),
            Some(1_000_000 - 62_048)
        );
    }

    #[test]
    fn a_tripped_summarizer_below_the_threshold_leaves_a_fitting_request_alone() {
        // A broken summarizer is not a reason to shorten a Session that is
        // nowhere near its window.
        assert_eq!(
            bound_budget(1_000_000, 62_048, false, Some(120_000), true, 900_000),
            None
        );
        assert_eq!(
            bound_budget(1_000_000, 62_048, false, None, true, 900_000),
            None
        );
    }

    #[test]
    fn a_trimmed_request_lands_below_the_window_that_refused_it() {
        assert!(request_budget(1_048_576, 62_048) < 1_048_576);
        assert_eq!(request_budget(1_000, 5_000), 1);
    }
}

#[cfg(test)]
mod input_ceiling_tests {
    use super::{input_ceiling, DEFAULT_OUTPUT_RESERVE_RATIO};

    /// The session that started this: a 1M window with no declared output
    /// capacity must not arm compaction at 880K while requests can only send
    /// 616K.
    #[test]
    fn an_undeclared_reserve_is_not_unlimited() {
        let window = 1_048_576;
        let ceiling = input_ceiling(window, None, true);
        assert_eq!(
            ceiling,
            window - (window as f64 * DEFAULT_OUTPUT_RESERVE_RATIO) as u64
        );
        assert!(ceiling < 880_000, "compaction must arm below the raw ratio");
    }

    #[test]
    fn a_declared_reserve_is_honoured() {
        assert_eq!(input_ceiling(1_048_576, Some(393_216), true), 655_360);
    }

    /// The declaration is the model's maximum, not a per-turn reservation.
    /// OpenAIChat sends no `max_tokens`, so a route that declares 393K on a 1M
    /// window must not arm compaction at 59% of it: the endpoint accepted 941K
    /// input for this model, and the trigger belongs under that, not at 622K.
    #[test]
    fn an_unforwarded_declaration_does_not_reserve_the_model_maximum() {
        let ceiling = input_ceiling(1_048_576, Some(393_216), false);
        assert_eq!(ceiling, 983_040);
        let budget = crate::context_trigger::Budget {
            window: Some(ceiling),
            ratio: 0.95,
            headroom: 62_048,
        };
        assert_eq!(budget.threshold(), 933_888);
        assert!(
            budget.threshold() > 900_000,
            "an unforwarded declaration must not compact near 60% of a 1M window"
        );
    }

    /// A small declaration still governs when it is smaller than the default
    /// share: the provider's own completion default is what the reserve covers.
    #[test]
    fn an_unforwarded_small_declaration_keeps_its_own_reserve() {
        assert_eq!(input_ceiling(1_000_000, Some(8_192), false), 991_808);
        assert_eq!(input_ceiling(100_000, Some(8_192), false), 93_750);
    }

    #[test]
    fn an_absurd_declaration_cannot_erase_the_budget() {
        assert_eq!(input_ceiling(1_000, Some(900), true), 500);
        assert_eq!(input_ceiling(1_000, Some(900), false), 938);
        assert_eq!(input_ceiling(0, Some(10), true), 0);
    }
}

#[cfg(test)]
mod auto_background_tests {
    use super::*;

    #[test]
    fn a_foreground_task_hands_off_after_a_minute_and_zero_disables_it() {
        assert_eq!(
            auto_background_after_ms(None),
            Some(std::time::Duration::from_secs(60))
        );
        assert_eq!(
            auto_background_after_ms(Some("1500")),
            Some(std::time::Duration::from_millis(1500))
        );
        assert_eq!(auto_background_after_ms(Some("0")), None);
        assert_eq!(
            auto_background_after_ms(Some("nonsense")),
            Some(std::time::Duration::from_secs(60))
        );
    }
}

#[cfg(test)]
mod unexecuted_tool_tests {
    use super::*;
    use crate::provider::{Provider, ProviderError, Reply};
    use crate::tools::Tools;
    use async_trait::async_trait;
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    struct NoProvider;

    #[async_trait]
    impl Provider for NoProvider {
        async fn stream(
            &self,
            _: crate::protocol::ModelRequest,
            _: mpsc::Sender<Value>,
            _: CancellationToken,
        ) -> Result<Reply, ProviderError> {
            Err(ProviderError::Interrupted)
        }
    }

    async fn harness() -> (
        Runtime,
        crate::store::Store,
        crate::store::SessionLease,
        std::path::PathBuf,
    ) {
        let dir = std::env::temp_dir().join(format!("miao-unexecuted-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = crate::store::Store::open(dir.join("engine.db"))
            .await
            .unwrap();
        store.ensure("s").await.unwrap();
        let runtime = Runtime::new(
            store.clone(),
            Arc::new(NoProvider),
            Tools::new(&dir).await.unwrap(),
        )
        .await
        .unwrap();
        let lease = store.claim_session("s", 30_000).await.unwrap();
        (runtime, store, lease, dir)
    }

    #[tokio::test]
    async fn a_call_without_a_result_gets_an_actionable_one() {
        let (runtime, store, lease, dir) = harness().await;
        let content = json!([
            {"type":"tool_use","id":"a","name":"bash","input":{}},
            {"type":"tool_use","id":"b","name":"read_file","input":{}}
        ]);
        settle_unexecuted(&runtime.inner, "s", "run", &content, &lease)
            .await
            .unwrap();
        assert!(store.tool_result_exists("s", "a").await.unwrap());
        assert!(store.tool_result_exists("s", "b").await.unwrap());
        let history = store.history("s").await.unwrap();
        let results: Vec<&Value> = history
            .iter()
            .flat_map(|message| message.content.as_array().into_iter().flatten())
            .filter(|part| part["type"] == "tool_result")
            .collect();
        assert_eq!(results.len(), 2);
        assert!(results
            .iter()
            .all(|part| part["content"].to_string().contains("not executed")));
        let events = store.events("s", 0, 500).await.unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == "tool.unexecuted")
                .count(),
            2
        );
        runtime.shutdown().await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn an_existing_result_is_not_settled_again() {
        let (runtime, store, lease, dir) = harness().await;
        let content = json!([{"type":"tool_use","id":"a","name":"bash","input":{}}]);
        settle_unexecuted(&runtime.inner, "s", "run", &content, &lease)
            .await
            .unwrap();
        let count = |events: &[crate::protocol::Event]| {
            events
                .iter()
                .filter(|event| event.kind == "tool.unexecuted")
                .count()
        };
        let first = count(&store.events("s", 0, 500).await.unwrap());
        settle_unexecuted(&runtime.inner, "s", "run", &content, &lease)
            .await
            .unwrap();
        let second = count(&store.events("s", 0, 500).await.unwrap());
        assert_eq!(first, 1);
        assert_eq!(second, 1, "an existing result is left alone");
        runtime.shutdown().await;
        let _ = std::fs::remove_dir_all(dir);
    }
}
