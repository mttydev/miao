use crate::{approval::Response, question::Answer};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    #[default]
    Steer,
    Queue,
}

/// Collaboration mode of a Session. `Build` is the default; `Plan` is a
/// read-only planning mode: file writes, command execution and background work
/// are denied even when the permission policy would otherwise allow them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollaborationMode {
    #[default]
    Build,
    Plan,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    /// Trusted host-resolved names; never manifests supplied by a model tool.
    #[serde(
        default,
        skip_serializing_if = "crate::session_agent::AgentReferences::is_empty"
    )]
    pub agent_references: crate::session_agent::AgentReferences,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Box<crate::session_command::Reference>>,
    pub session_id: String,
    pub input_id: String,
    pub prompt: String,
    #[serde(default)]
    pub delivery: Delivery,
}

/// An inline media attachment carried on a prompt. `data` is base64 without a
/// `data:` prefix; `mime` is the media type (for example `image/png`). The
/// canonical message part has type `image` or `file`; providers normalize a
/// request copy according to protocol and host-declared model input modalities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    pub mime: String,
    pub data: String,
    /// Presentation metadata belongs to admission identity, not model instructions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<serde_json::Map<String, Value>>,
}

impl Attachment {
    pub fn validate(&self) -> Result<(), Error> {
        if self.metadata.as_ref().is_some_and(|metadata| {
            serde_json::to_vec(metadata).map_or(true, |bytes| bytes.len() > 64 * 1024)
        }) {
            return Err(Error::Invalid("attachment metadata exceeds 64 KiB".into()));
        }
        if !matches!(
            self.mime.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "application/pdf"
        ) && !(self.mime.starts_with("text/")
            && self.mime.len() <= 128
            && self.mime.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'+' | b'.')
            }))
        {
            return Err(Error::Invalid("unsupported attachment media type".into()));
        }
        if (self.data.is_empty() && !self.mime.starts_with("text/"))
            || self.data.len() > 12 * 1024 * 1024
        {
            return Err(Error::Invalid("attachment data must be 1..12 MiB".into()));
        }
        if !self
            .data
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        {
            return Err(Error::Invalid("attachment data must be base64".into()));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&self.data)
            .map_err(|_| Error::Invalid("attachment data must be canonical base64".into()))?;
        if self.mime.starts_with("text/") && std::str::from_utf8(&bytes).is_err() {
            return Err(Error::Invalid("text attachment must be UTF-8".into()));
        }
        if self.mime == "application/pdf" && !bytes.starts_with(b"%PDF-") {
            return Err(Error::Invalid("PDF attachment has no PDF header".into()));
        }
        Ok(())
    }

    pub fn part(&self) -> Value {
        let mut part = serde_json::json!({"type":if self.mime.starts_with("image/") {"image"} else {"file"},"mime":self.mime,"data":self.data});
        if let Some(metadata) = &self.metadata {
            part["metadata"] = serde_json::json!(metadata);
        }
        part
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub session_id: String,
    pub seq: u64,
    pub kind: String,
    pub data: Value,
    /// Persisted UNIX milliseconds; null means unknown on pre-timestamp data.
    #[serde(default)]
    pub recorded_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: Value,
    /// Stable checkpoint UUID for a promoted user message; None on assistant and
    /// tool-result projections. Providers ignore it and map only role/content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<String>,
    /// Original commit time, preserved through replay and fork.
    #[serde(default)]
    pub recorded_at_ms: Option<u64>,
}

/// One operator compaction request's scope. The default scope is the behaviour
/// a bare `request_compact` has always had: cut at the boundary that honours
/// the request and summarize the whole selected history.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct CompactScope {
    /// Message sequence the checkpoint must cut at. Messages after it stay
    /// verbatim, so this is also the retention target: everything newer is kept.
    pub through: Option<u64>,
    /// What the summary must keep, in the operator's own words. Carried into
    /// the summarizer prompt and recorded with the durable request.
    pub focus: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Admission {
    pub input_id: String,
    pub admitted_seq: u64,
    pub duplicate: bool,
    pub pending: bool,
}

/// Whether a cross-Session send asked its recipient to drain now. The
/// vocabulary is the spec's (`specs/v2/session-messaging.md`): a wake is
/// advisory, so `requested` never means execution started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerWake {
    Requested,
    NotRequested,
}

/// The accountable answer to one cross-Session send: where the mail landed,
/// whether the recipient was asked to act, and which earlier message this one
/// answers. A reply names `receipt` as its `in_reply_to`, and the recipient's
/// inbox row carries the same sender and linkage as durable columns, so the
/// thread is queryable data rather than prompt text to re-parse and a reply
/// loop is bounded by a counted query (AGT-05).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerReceipt {
    /// The resolved recipient, not the alias the sender typed.
    #[serde(rename = "sessionID")]
    pub session_id: String,
    /// The durable id the mail carries in the recipient's inbox.
    pub receipt: String,
    pub duplicate: bool,
    pub wake: PeerWake,
    /// The stated coordination reason, when the sender gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The receipt this message answers, when it is a reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("input id conflicts with an existing admission")]
    Conflict,
    /// The same rejection, carrying the id and the state it ran into. A bare
    /// "input id conflicts" left every investigation guessing which producer
    /// re-admitted what, so the run-failure journal could not name the cause.
    #[error("input id conflicts with an existing admission: {0}")]
    AdmissionConflict(String),
    #[error("runtime already owns this store")]
    Busy,
    #[error("session lease was superseded by another owner")]
    Fenced,
    #[error("invalid request: {0}")]
    Invalid(String),
    /// The provider endpoint refused, stalled, or exhausted its retries. This
    /// is availability, not a malformed request; surfacing it as "invalid
    /// request" sends operators debugging the wrong thing.
    #[error("provider unavailable: {0}")]
    Provider(String),
    #[error("storage: {0}")]
    Storage(#[from] rusqlite::Error),
    #[error("IO: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("runtime has stopped")]
    Closed,
    #[error("approval identity or authority does not match")]
    ApprovalMismatch,
    #[error("approval is already resolved or no longer active")]
    ApprovalResolved,
    #[error("approval has expired")]
    ApprovalExpired,
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Conflict => "input_conflict",
            Self::Busy => "store_busy",
            Self::Fenced => "store_fenced",
            Self::Invalid(_) => "invalid_request",
            Self::Closed => "runtime_closed",
            Self::ApprovalMismatch => "approval_mismatch",
            Self::ApprovalResolved => "approval_resolved",
            Self::ApprovalExpired => "approval_expired",
            _ => "storage_error",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// The core contract carries messages and capabilities, not provider URLs,
/// auth, Session identity or provider-specific transport options.
#[derive(Debug, Clone)]
pub struct ModelRequest {
    pub system: String,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDefinition>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextBundle {
    pub system: String,
    pub fingerprint: String,
    pub sources: Vec<Value>,
}

/// A framed host request: a client-supplied `id` plus the command vocabulary.
/// The stdio adapter parses this from JSONL; other transports map their own
/// envelope onto the same [`Command`] values.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: Value,
    #[serde(flatten)]
    pub command: Command,
}

/// The transport-agnostic host command vocabulary. Every adapter maps its
/// envelope onto these commands and dispatches them through
/// [`crate::host::Host`], so the domain operations and controller authority are
/// shared instead of reimplemented per transport.
#[derive(Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Command {
    /// Create an idle Session without admitting a prompt or invoking a model.
    Initialize {
        session_id: String,
        title: String,
        /// The wire protocol the client speaks. Absent means a client too old
        /// to negotiate at all, which the engine refuses rather than serves.
        #[serde(default)]
        protocol: u32,
    },
    Admit {
        input: Input,
        #[serde(default = "yes")]
        resume: bool,
        #[serde(default)]
        attachments: Vec<Attachment>,
    },
    /// One suggested next prompt for this Session, without admitting anything.
    ///
    /// A suggestion is advisory: it costs one one-shot call on the Session's own
    /// route and never enters the transcript, so a client may ask for it as
    /// often as its own debounce allows.
    Predict {
        session_id: String,
        /// What the operator has typed so far, when they have typed anything.
        #[serde(default)]
        draft: Option<String>,
    },
    Shell {
        session_id: String,
        #[serde(default)]
        call_id: Option<String>,
        command: String,
        #[serde(default = "shell_timeout")]
        timeout_ms: u64,
    },
    ShellStatus {
        session_id: String,
        call_id: String,
    },
    Inject {
        session_id: String,
        #[serde(default)]
        input_id: Option<String>,
        text: String,
        source: String,
    },
    /// Advisory wake: drain eligible inbox work without forcing continuation.
    Wake {
        session_id: String,
    },
    Resume {
        session_id: String,
    },
    /// Inputs durably admitted and still waiting for promotion, oldest first.
    /// A natively placed Session owns this inbox instead of the TypeScript
    /// input table, so the product needs this read to show queued prompts.
    PendingInputs {
        session_id: String,
        #[serde(default)]
        after: Option<u64>,
        #[serde(default = "pending_input_limit")]
        limit: usize,
    },
    /// Drop one durably admitted input before promotion. The admission row is
    /// retained as cancelled evidence, so an exact retry cannot resurrect a
    /// prompt the operator dropped; an unknown or already promoted input is
    /// reported as not accepted instead.
    CancelInput {
        session_id: String,
        input_id: String,
    },
    /// Where one admitted input is now: waiting for promotion (with its place
    /// in that delivery's queue), promoted into a message, or cancelled. An id
    /// this Session never admitted answers `state: "unknown"` rather than
    /// failing, because another Session's admission is not this caller's fact.
    InputStatus {
        session_id: String,
        input_id: String,
    },
    /// Rewrite a still-pending input in place. The id, delivery class and
    /// admission order stay; only the text the eventual user message carries
    /// changes (RUN-02).
    EditInput {
        session_id: String,
        input_id: String,
        prompt: String,
    },
    ModelCatalog,
    /// The full provider directory the models snapshot names, merged with the
    /// configured-route status, so a picker can offer providers this engine
    /// does not serve yet.
    ProviderCatalog,
    SelectModel {
        session_id: String,
        binding: Option<crate::session_model::Binding>,
    },
    /// `/sandbox`: flip the operator's sandbox switch for this engine process.
    /// `None` toggles; the reply carries the new value.
    SetSandbox {
        enabled: Option<bool>,
    },
    SelectAccount {
        session_id: String,
        credential_id: Option<String>,
    },
    Recoveries {
        session_id: String,
        #[serde(default)]
        after: String,
    },
    /// Sessions with unresolved timers whose engine is gone; the supervisor
    /// re-owns them so the child's startup re-arm can fire.
    TimerSessions,
    ResolveRecovery {
        session_id: String,
        call_id: String,
        operation_id: String,
        decision: crate::recovery::Decision,
        #[serde(default)]
        resume: bool,
    },
    RecoveryGet {
        session_id: String,
        call_id: String,
    },
    Mode {
        session_id: String,
        mode: CollaborationMode,
    },
    Rename {
        session_id: String,
        title: String,
    },
    /// The operator's label for a Session. Empty clears it.
    Tag {
        session_id: String,
        tag: String,
    },
    /// Set or clear a Session's archive timestamp. Archiving is a catalog fact:
    /// it changes no message, run or inbox row, so a Session can be archived
    /// while a drain is active and un-archived later.
    Archive {
        session_id: String,
        archived: bool,
    },
    /// Set or clear a Session's pin. A pin is a catalog preference, owned here
    /// so every client orders the shared catalog the same way; it changes no
    /// message, run or inbox row and leaves `updated_at_ms` untouched, so
    /// pinning does not make a Session look recently used.
    Pin {
        session_id: String,
        pinned: bool,
    },
    /// Delete everything a Session owns. Not a tombstone: the conversation,
    /// inbox, runs, approvals, jobs and schedules are gone and the identity can
    /// be re-created. Children keep their Sessions; only their lineage rows are
    /// dropped, matching the product rule that removing a Session does not
    /// delete its forks.
    Remove {
        session_id: String,
    },
    /// Ask for one compaction at the next settled assistant boundary, even when
    /// the automatic trigger's budget gate is under its threshold. The request is
    /// durable and idempotent; one attempt answers it, either way. `through` and
    /// `focus` are refusals-or-honoured, never silently adjusted.
    RequestCompact {
        session_id: String,
        #[serde(default)]
        through: Option<u64>,
        #[serde(default)]
        focus: Option<String>,
    },
    /// Build a human-facing recap of the Session. A review artifact only: it
    /// appends no message and writes no checkpoint, so unlike `request_compact`
    /// it never changes what the next provider request carries.
    Recap {
        session_id: String,
    },
    /// Raise the turns a Goal's own budget allows (operator authority).
    ///
    /// A Goal is recorded by a tool, so its budget has one writer: a provider
    /// turn. A spent Goal budget stops the drain before that turn exists, which
    /// left the advice a budget stop carries ("raise the budget and send a
    /// message") without a surface. Writing a new Goal revision reopens its
    /// accounting window; the objective, status, evidence, stop-when list and
    /// every other budget axis stay as the model recorded them.
    GoalBudget {
        session_id: String,
        turns: u64,
    },
    /// Apply a host-resolved agent manifest to this Session's subsequent
    /// provider turns (ADR-0017). Resolution stays with the host; the engine
    /// records the manifest and applies it at the turn boundary.
    SelectAgent {
        session_id: String,
        agent: Box<crate::session_agent::AgentManifest>,
    },
    Cancel {
        session_id: String,
    },
    CancelIf {
        session_id: String,
        run_id: String,
    },
    /// Interrupt the run a client last showed the operator.
    ///
    /// A screen can lag the journal — a slow ledger delays the projection that
    /// retires a finished run — so a second Escape can arrive while a successor
    /// drain is already carrying a queued prompt. The run id that is no longer
    /// active is ignored instead of stopping that successor.
    InterruptIf {
        session_id: String,
        run_id: String,
    },
    Compact {
        session_id: String,
        compaction_id: String,
        through_message_seq: u64,
        summary: String,
    },
    Recall {
        session_id: String,
        #[serde(default)]
        query: String,
        #[serde(default = "recall_limit")]
        limit: usize,
        #[serde(default)]
        before_message_seq: Option<u64>,
        #[serde(default)]
        tool_use_id: Option<String>,
        #[serde(default)]
        offset: usize,
    },
    Crons {
        session_id: String,
    },
    /// List durable schedules across all Sessions in this engine, optionally
    /// filtered to one workspace location.
    AllCrons {
        #[serde(default)]
        location: Option<String>,
    },
    /// Create a durable operator-managed schedule directly on an initialized
    /// Session without going through a model tool call.
    CreateCron {
        session_id: String,
        #[serde(default)]
        name: Option<String>,
        input: crate::cron::Input,
    },
    CancelCron {
        session_id: String,
        cron_id: String,
    },
    /// Change one schedule in place: the fields given replace the scheduled
    /// ones, the id and its fired/skipped history stay. The change is the same
    /// partial edit the `cron_edit` tool makes, so a client and the model
    /// cannot drift into two vocabularies for one operation.
    ChangeCron {
        session_id: String,
        change: crate::cron::Change,
    },
    Wakeups {
        session_id: String,
    },
    /// Change one wakeup in place. Absent fields keep their scheduled value, and
    /// the timer id stays stable so a restart still adopts the same timer.
    ChangeWakeup {
        session_id: String,
        change: crate::wakeup::Change,
    },
    CancelWakeup {
        session_id: String,
        timer_id: String,
    },
    Questions {
        session_id: String,
    },
    AnswerQuestion {
        session_id: String,
        answer: Answer,
    },
    RejectQuestion {
        session_id: String,
        rejection: crate::question::Rejection,
    },
    State {
        session_id: String,
    },
    Usage {
        session_id: String,
    },
    /// Billed usage bucketed by whole hour over a trailing window, for the
    /// sidebar's last-24-hours strip. `hours` bounds the window so the strip
    /// and this answer cannot disagree about which hours it covers.
    UsageHourly {
        hours: u64,
    },
    /// Subscription plan windows for every stored credential the engine can
    /// meter (智谱/Z.ai coding plan, opencode-go). The answer is a list because
    /// one operator can hold several accounts, and a missing entry means that
    /// account has no plan endpoint rather than an empty plan.
    Quota,
    /// Devices the host's remote-control administration knows about. The
    /// engine serves the host's list read-only; pairing and revocation stay
    /// with the host that owns that authority.
    Devices,
    /// The operator starts over: checkpoint the Session's provider context
    /// through the newest assistant message with an empty summary. Durable
    /// rows stay for audit; the next request carries only what is sent after
    /// the clear. Idle-only — the compaction guards apply unchanged.
    SessionClear {
        session_id: String,
    },
    /// Delegate one prompt to a fresh child Session with its own turn budget
    /// (AGT-01 slice 1, same-workspace form; per-session worktree isolation is
    /// slice 2 behind specs/worktree-delegate-design.md §5). The lineage edge
    /// lands so the parent's children view shows the worker, and `turns`
    /// becomes the child Goal's iteration budget.
    SessionDelegate {
        session_id: String,
        prompt: String,
        #[serde(default)]
        turns: Option<u64>,
        #[serde(default)]
        title: Option<String>,
    },
    /// Read-only Git state of the Session's workspace (WSP-02). A location that
    /// is not inside a repository answers `{"repository": false}` rather than
    /// failing, because "there is no repository here" is a normal answer.
    VcsStatus {
        session_id: String,
    },
    /// Read-only patch for one changed file in the Session's workspace, as the
    /// working tree (including staged content) differs from HEAD (WSP-02).
    /// Untracked files have no HEAD version; the diff answers `null` for them
    /// rather than inventing one.
    VcsDiff {
        session_id: String,
        path: String,
    },
    /// Read-only forge / Git remote metadata for the Session's workspace.
    RepoInfo {
        session_id: String,
    },
    /// Read-only list of pull requests for the Session's repository.
    PrList {
        session_id: String,
        #[serde(default)]
        state: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Read-only structured pull request details (checks, statuses, reviews,
    /// recent comments). When `number` is omitted, looks up the open PR for
    /// the current Git branch.
    PrDetail {
        session_id: String,
        #[serde(default)]
        number: Option<u64>,
    },
    /// Every forge credential the engine resolved for the Session's host
    /// (env tier, `gh` CLI tier), wire-shaped with the login each belongs to.
    /// Token material never appears in the answer.
    RepoAccounts {
        session_id: String,
    },
    /// Open one pull request. Writes never run without a resolved credential:
    /// an empty chain answers an explicit error instead of a doomed request.
    PrCreate {
        session_id: String,
        title: String,
        head: String,
        base: String,
        #[serde(default)]
        body: Option<String>,
    },
    /// Comment on one pull request (the forge's issue-comment channel).
    /// The caller confirms; this executes.
    PrComment {
        session_id: String,
        number: u64,
        body: String,
    },
    /// Merge one pull request. The caller confirms; a refused merge carries
    /// the forge's own reason (branch protection, dirty tree) instead of a
    /// silent false.
    PrMerge {
        session_id: String,
        number: u64,
        #[serde(default)]
        method: Option<String>,
    },
    /// Close one pull request without merging.
    PrClose {
        session_id: String,
        number: u64,
    },
    /// Drive one Session-scoped browser action (open, snapshot, screenshot,
    /// click, type) through the engine's resident Chrome pool.
    BrowserAction {
        session_id: String,
        input: Value,
    },
    /// Probe common loopback development server ports concurrently so Desktop,
    /// TUI, and CLI can offer one-click local web previews.
    BrowserDetectPorts,
    /// Move a drained Session's storage to another workspace directory. The
    /// transfer is the existing export-move: the host names its product
    /// database (as it names model routes and MCP), and the engine writes and
    /// consumes the bundle itself.
    MoveSession {
        session_id: String,
        target_directory: String,
    },
    /// Copy a Session's committed history into a fresh Session so an operator
    /// can resume the same work twice (`--fork` with `--session`/`--continue`).
    /// The client names the target, the way it names an initialized Session;
    /// the parent must be idle, and `None` copies history to its latest
    /// committed message.
    ForkSession {
        session_id: String,
        target_session_id: String,
    },
    /// Workspaces the host prepared for this Location. The engine serves the
    /// host's list read-only, the same way it serves model routes and MCP: it
    /// never invents workspace authority of its own.
    Workspaces,
    /// The git worktrees of one checkout. The client names the checkout, the
    /// way `MoveSession` names its target, because one engine serves many
    /// Locations.
    Worktrees {
        root: String,
    },
    /// Add a worktree named `name` under the checkout's worktree directory.
    WorktreeCreate {
        root: String,
        name: String,
    },
    /// Remove one worktree. A tree that still anchors Sessions is refused
    /// unless `force` asks for them to be pointed back at the checkout first.
    WorktreeRemove {
        root: String,
        name: String,
        #[serde(default)]
        force: bool,
    },
    /// Start an interactive operator PTY terminal scoped to a Session's
    /// workspace/worktree. Uses the engine's cross-platform PTY registry
    /// (openpty on Unix, ConPTY on Windows) and is reaped on Session close or
    /// runtime shutdown.
    TerminalStart {
        session_id: String,
        #[serde(default)]
        argv: Option<Vec<String>>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        rows: Option<u16>,
        #[serde(default)]
        cols: Option<u16>,
    },
    /// List interactive PTY terminals owned by a Session.
    TerminalList {
        session_id: String,
    },
    /// Read incremental PTY output from a Session-owned terminal.
    TerminalRead {
        session_id: String,
        id: String,
        #[serde(default)]
        cursor: Option<u64>,
    },
    /// Write input bytes/text to a Session-owned interactive PTY terminal.
    TerminalWrite {
        session_id: String,
        id: String,
        input: String,
    },
    /// Resize a Session-owned interactive PTY terminal.
    TerminalResize {
        session_id: String,
        id: String,
        rows: u16,
        cols: u16,
    },
    /// Stop and reap a Session-owned interactive PTY terminal.
    TerminalStop {
        session_id: String,
        id: String,
    },
    /// Build a deterministic, tamper-evident Proof-Carrying Delivery card
    /// combining OS-kernel sandbox attestation, executed verification receipts,
    /// Git working-tree diff scope, and KV-cache efficiency.
    DeliveryProof {
        session_id: String,
    },
    /// Launch 2–3 competing speculative branches forked from one Session's
    /// closed prefix (sharing KV-cache affinity) into isolated Git worktrees.
    BranchRaceStart {
        session_id: String,
        prompt: String,
        candidates: Vec<crate::race::RaceCandidateSpec>,
        #[serde(default)]
        verify_command: Option<String>,
    },
    /// Inspect live status, diff stats, token cost, and cache hit ratio of
    /// speculative race candidates in one round trip.
    BranchRaceStatus {
        candidates: Vec<crate::race::RaceCandidateRef>,
    },
    /// Run a verification command (e.g. `bun test`, `cargo test`) inside one
    /// isolated race candidate's worktree.
    BranchRaceVerify {
        worktree_path: String,
        command: String,
        #[serde(default)]
        timeout_ms: Option<u64>,
    },
    /// Apply the winning race branch's patch onto the parent checkout and
    /// garbage-collect all race worktrees and losing sessions.
    BranchRaceAdopt {
        parent_session_id: String,
        winner_session_id: String,
        winner_worktree_path: String,
        #[serde(default)]
        cleanup_worktrees: Vec<String>,
        #[serde(default)]
        cleanup_sessions: Vec<String>,
    },
    /// Cancel and clean up an active or finished speculative race without
    /// modifying the parent checkout.
    BranchRaceDiscard {
        parent_session_id: String,
        #[serde(default)]
        cleanup_worktrees: Vec<String>,
        #[serde(default)]
        cleanup_sessions: Vec<String>,
    },
    /// Report opt-in sync configuration and detected external agent sources
    /// (Codex, Antigravity/Gemini, Claude Code, DeepSeek Harness, Cursor/Copilot).
    ExternalSyncStatus {
        #[serde(default)]
        workspace: Option<String>,
    },
    /// Inspect explicit opt-in `miao serve --service` ownership, single-home
    /// lock status, active Sessions, and recent Mini Bot trigger records.
    ServiceStatus,
    /// Poll GitHub PR check failures and labeled issues and launch isolated
    /// worktree Sessions (deduplicated durably in SQLite).
    MiniBotPoll {
        #[serde(default)]
        workspace: Option<String>,
        #[serde(default)]
        issue_label: Option<String>,
        #[serde(default)]
        max_triggers: Option<usize>,
        #[serde(default)]
        dry_run: bool,
    },
    /// List persisted Mini Bot trigger records across service restarts.
    MiniBotHistory {
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Persist which external agent sources the operator opted into syncing.
    ExternalSyncConfigure {
        enabled: Vec<String>,
        #[serde(default)]
        auto_sync_on_startup: Option<bool>,
        #[serde(default)]
        sync_memories: Option<bool>,
        #[serde(default)]
        workspace: Option<String>,
    },
    /// Idempotently sync opted-in (or explicitly named) external agent sessions
    /// and workspace rules/memories into the engine store.
    ExternalSyncRun {
        #[serde(default)]
        sources: Option<Vec<String>>,
        #[serde(default)]
        workspace: Option<String>,
    },
    /// List configured and installed external ACP agents plus built-in catalog
    /// entries with source/trust metadata.
    AcpList,
    /// Add (and optionally download + SHA-256 verify + atomically install) an
    /// external ACP agent under `~/.miao/tools/<agent>/<version>`.
    AcpAdd {
        name: String,
        #[serde(default)]
        command: Vec<String>,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        sha256: Option<String>,
        #[serde(default)]
        version: Option<String>,
        #[serde(default)]
        binary_name: Option<String>,
        #[serde(default)]
        trust: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        auto_approve: bool,
    },
    /// Remove a configured/installed external ACP agent.
    AcpRemove {
        name: String,
    },
    /// Probe an external ACP agent via `initialize` and return its honest
    /// capabilities matrix (never fabricating undeclared capabilities).
    AcpProbe {
        name: String,
        #[serde(default)]
        workspace: Option<String>,
    },
    /// Fetch official subscription quota usage for an external ACP CLI
    /// (e.g. `agy usage --json`) without accessing OAuth tokens directly.
    AcpQuota {
        name: String,
        #[serde(default)]
        workspace: Option<String>,
    },
    /// Start an isolated external ACP prompt turn asynchronously and return
    /// a `run_id` for streaming status polling and cancellation.
    AcpRunStart {
        name: String,
        #[serde(default)]
        prompt: String,
        #[serde(default)]
        workspace: Option<String>,
        #[serde(default)]
        ceiling: Option<String>,
        #[serde(default)]
        external_session_id: Option<String>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        thought_level: Option<String>,
        #[serde(default)]
        attachments: Vec<crate::acp_client::AcpPromptAttachment>,
    },
    /// Poll live streaming text, tool calls, capabilities, and terminal state
    /// of an external ACP run started by `AcpRunStart`.
    AcpRunStatus {
        run_id: String,
    },
    /// Cancel a running external ACP turn and terminate its subprocess tree.
    AcpRunCancel {
        run_id: String,
    },
    /// Sessions forked from or delegated to by this one, with the latest run
    /// that decides whether a child is still working (AGT-01). A Session with
    /// no children answers an empty list; an unknown Session is an error.
    SessionChildren {
        session_id: String,
    },
    UpdateState {
        session_id: String,
        operation_id: String,
        tool: String,
        input: Value,
    },
    History {
        session_id: String,
        #[serde(default)]
        selected: bool,
    },
    /// One bounded page of the stored transcript, newest page first (AGT-01
    /// C2, TUI paging). `history` answers with the whole Session because the
    /// model needs it; a preview only needs the recent tail.
    HistoryPage {
        session_id: String,
        #[serde(default)]
        before_seq: Option<u64>,
        #[serde(default = "history_page_limit")]
        limit: usize,
    },
    Job {
        session_id: String,
        job_id: String,
    },
    Jobs {
        session_id: String,
    },
    CancelJob {
        session_id: String,
        job_id: String,
    },
    /// Stop every background job one Session owns. The answer names the ids
    /// actually cancelled, so the caller reports what stopped instead of a
    /// bare `true` that hides whether anything was running.
    StopAllJobs {
        session_id: String,
    },
    Context {
        session_id: String,
        #[serde(default)]
        epoch: Option<u64>,
    },
    Snapshot {
        session_id: String,
        #[serde(default)]
        metadata_only: bool,
    },
    TransferTimeline {
        session_id: String,
        #[serde(default)]
        after: usize,
    },
    TransferContext {
        session_id: String,
        #[serde(default)]
        after: usize,
        #[serde(default)]
        cursor: Option<u64>,
    },
    TransferValidate {
        path: std::path::PathBuf,
        bundle_sha256: String,
        identity: crate::provider::Identity,
        #[serde(default)]
        route_id: Option<String>,
        #[serde(default)]
        agent: Option<crate::session_agent::AgentManifest>,
    },
    TransferStage {
        import_id: String,
        path: std::path::PathBuf,
        bundle_sha256: String,
        identity: crate::provider::Identity,
        #[serde(default)]
        route_id: Option<String>,
        #[serde(default)]
        agent: Option<crate::session_agent::AgentManifest>,
    },
    TransferActivate {
        import_id: String,
        bundle_sha256: String,
        product_database: std::path::PathBuf,
    },
    TransferExport {
        import_id: String,
        path: std::path::PathBuf,
    },
    TransferExportMove {
        session_id: String,
        product_database: std::path::PathBuf,
        target_directory: String,
        path: std::path::PathBuf,
    },
    TransferStageNative {
        import_id: String,
        path: std::path::PathBuf,
        bundle_sha256: String,
        identity: crate::provider::Identity,
        #[serde(default)]
        route_id: Option<String>,
        #[serde(default)]
        agent: Option<crate::session_agent::AgentManifest>,
    },
    TransferExportDelta {
        import_id: String,
        #[serde(default)]
        session_id: Option<String>,
        path: std::path::PathBuf,
    },
    TransferAbort {
        import_id: String,
    },
    Sessions,
    /// Every Session's catalog row in one transaction.
    ///
    /// A client that wants the list used to ask for one `snapshot` per Session,
    /// so a store with a hundred Sessions cost a hundred round trips and a few
    /// thousand queries before the first frame. Each row carries the same field
    /// names a snapshot does, so one parser reads both.
    SessionCatalog,
    /// Re-derive the configuration sections the engine owns and reconcile them
    /// in place. The reply names what changed, what kept its connection, and
    /// what this build cannot reload yet.
    ConfigReload,
    /// Flip the launch-time auto-approve choice and re-derive the policy the
    /// same way a config reload does: the stored origin and mode stay, the
    /// bool moves. The reply is the reload summary.
    AutoApprove {
        auto_approve: bool,
    },
    /// Re-derive and return the normalized document the engine reads from the
    /// same ordered sources it was started with. Read-only: a host that wants
    /// to compare its own reader has no other way to ask.
    ConfigNormalized,
    Fork {
        session_id: String,
        target_session_id: String,
        #[serde(default)]
        message_seq: Option<u64>,
    },
    Revert {
        session_id: String,
        checkpoint: String,
    },
    Unrevert {
        session_id: String,
    },
    RevertStage {
        session_id: String,
        boundary_seq: u64,
        /// Restore the recorded file set with the conversation rewind. `false`
        /// stages a history-only revert, for a caller that wants the transcript
        /// rewound and the workspace left as it is.
        #[serde(default = "yes")]
        files: bool,
        /// Let the commit that follows rewind the conversation. `false` with
        /// `files: true` is a code-only revert: the workspace goes back to the
        /// boundary and the transcript stays. Both `false` moves nothing and is
        /// refused.
        #[serde(default = "yes")]
        history: bool,
        /// Overwrite paths that changed outside this Session. A caller sets it
        /// only after showing the preview's `conflicts` to the operator.
        #[serde(default)]
        force: bool,
    },
    /// What a revert at `boundary_seq` would change, including paths that
    /// changed outside the Session since it last recorded them.
    RevertPreview {
        session_id: String,
        boundary_seq: u64,
    },
    RevertClear {
        session_id: String,
    },
    RevertCommit {
        session_id: String,
    },
    /// List hidden Git-ref turn checkpoints recorded for a Session.
    CheckpointList {
        session_id: String,
    },
    /// Atomically rewind workspace files (via hidden `refs/miao/turn/*`) and
    /// conversation history within one transaction boundary. Outside a Git
    /// repository this explicitly degrades to conversation-only rewind.
    CheckpointRewind {
        session_id: String,
        #[serde(default)]
        boundary_seq: Option<u64>,
        #[serde(default)]
        checkpoint: Option<String>,
        #[serde(default)]
        force: bool,
    },
    Events {
        session_id: String,
        #[serde(default)]
        after: u64,
    },
    Subscribe {
        session_id: String,
        #[serde(default)]
        after: u64,
    },
    Unsubscribe {
        session_id: String,
    },
    /// Evaluate layered permission rules (S6 step 1): a pure query carrying no
    /// Session state. The host aligns against it and later retires its own
    /// evaluation path; grants derived from an outcome must cite its
    /// `authority_revision`.
    PermissionEvaluate {
        request: crate::permission_rules::Request,
    },
    /// Query only the Runtime-owned authority of a live reverse product call.
    ProductPermissionEvaluate {
        source: crate::product_permission::Source,
        request: crate::product_permission::Request,
    },
    ProductPermissionAdmit {
        source: crate::product_permission::Source,
        input: crate::product_permission_request::Input,
    },
    ProductPermissionStatus {
        source: crate::product_permission::Source,
        request_id: String,
    },
    /// Withdraw only this source's assertion without rejecting sibling requests.
    ProductPermissionCancel {
        source: crate::product_permission::Source,
        request_id: String,
    },
    ProductPermissionReply {
        source: crate::product_permission::Source,
        response: crate::product_permission_request::Response,
    },
    ProductPermissionPending {
        session_id: String,
    },
    /// Standing allow patterns owned by this Runtime's canonical workspace.
    SharedPermissionSnapshot,
    SharedPermissionChanges(crate::permission_changefeed::Input),
    PermissionImportSnapshot,
    PermissionImportChanges(crate::permission_import_changes::Input),
    PermissionSavedMigrate(crate::permission_migration::Input),
    PermissionSavedMigration,
    PermissionSavedImported,
    PermissionSavedRemove(crate::permission_migration::Remove),
    PermissionPatternList,
    PermissionPatternSnapshot,
    PermissionPatternChanges(crate::permission_pattern_changes::Input),
    PermissionPatternPut(crate::permission_patterns::Put),
    PermissionPatternRemove(crate::permission_patterns::Remove),
    /// Project the product's saved "always allow" rules into the engine store
    /// (S6 step 2). Idempotent by rule digest; scoped to one workspace.
    PermissionSavedProject {
        workspace: String,
        rules: Vec<crate::permission_rules::Rule>,
    },
    /// Replace the complete managed saved-allowance snapshot, including empty.
    /// A distinct command prevents an old additive-only engine ignoring revocation.
    PermissionSavedSnapshot {
        workspace: String,
        rules: Vec<crate::permission_rules::Rule>,
    },
    Approve {
        session_id: String,
        response: Response,
    },
    ApprovePersistent {
        session_id: String,
        response: Response,
    },
    Shutdown,
}

fn recall_limit() -> usize {
    10
}

fn pending_input_limit() -> usize {
    50
}

fn history_page_limit() -> usize {
    50
}

fn yes() -> bool {
    true
}

fn shell_timeout() -> u64 {
    120_000
}
