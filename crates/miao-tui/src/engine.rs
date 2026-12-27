//! The TUI's one engine child and the projection work it asks for.
//!
//! The UI thread never awaits the engine: it sends a [`Request`] and receives
//! [`AppEvent`]s on the same bus as terminal input. A Session is re-projected
//! from a fresh snapshot after committed activity, so the transcript always
//! matches the engine's own projection instead of a second reducer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::dialogs::{AccountInfo, ModelInfo};
use crate::event::{AppEvent, Bus, JobRow, ScheduleRow, SubagentRow, SubagentTool};

use crate::platform::attention;
use crate::session::{
    catalog_rows, home_rows, DisplayFile, RevertPlan, SessionState, SessionSummary, Transcript,
};
use crate::status::UsageSummary;
use crate::transport::{self, Connection, EngineClient, EngineSpawn, TransportEvent};

/// Committed events that change what the transcript shows. Coalesced so one
/// assistant turn does not trigger a snapshot per event. The first pending
/// event fixes the deadline; sustained activity must not postpone progress.
const REFRESH_DELAY: Duration = Duration::from_millis(150);

/// Silence that triggers a request-path re-projection, and the ceiling its
/// backoff grows to. The status line starts saying "no engine signal" after
/// 15 seconds (`app.rs`), so by the time the first re-projection lands the
/// operator has already been told the stream went quiet.
const RESYNC_AFTER: Duration = Duration::from_secs(30);
const RESYNC_CEILING: Duration = Duration::from_secs(300);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const EVENTS_PAGE: usize = 100;

/// How many messages one projection window carries. A pane shows a few
/// screenfuls; older pages arrive through `Request::LoadOlder` when the
/// operator scrolls to the top, so this bounds the view, not the Session.
const TRANSCRIPT_WINDOW: usize = 200;

/// A windowed open should not take this long. Beyond it the operator is told
/// what was read, because a slow attach otherwise looks like a stalled one.
const SLOW_OPEN: std::time::Duration = std::time::Duration::from_millis(1000);
/// Inputs read per `pending_inputs` page while looking for the newest one.
const PENDING_INPUT_PAGE: usize = 100;
/// The engine names every method after its variant (`rename_all =
/// "snake_case"` in `miao_engine::protocol`), so a dotted spelling is not a
/// method at all: `usage.hourly` was answered with `unknown method` and the
/// sidebar's strip stayed empty no matter what the UI asked for.
const USAGE_HOURLY_METHOD: &str = "usage_hourly";
const AUTO_APPROVE_METHOD: &str = "auto_approve";

/// Plan quotas for the stored credentials the engine can meter. It is its own
/// method because a provider endpoint is a network round trip: the billed
/// usage ledger must not wait behind it.
const QUOTA_METHOD: &str = "quota";

#[derive(Debug)]
pub enum Request {
    VcsChanges {
        generation: u64,
        session_id: String,
    },
    VcsDiff {
        generation: u64,
        session_id: String,
        path: String,
    },
    SavedPermissions {
        generation: u64,
    },
    RevokePermission {
        generation: u64,
        id: String,
    },
    RefreshSessions,
    /// Restore one archived tool output by the handle its marker named.
    Recall {
        session_id: String,
        handle: String,
    },
    /// Set the operator's label on a Session; an empty tag clears it.
    Tag {
        session_id: String,
        tag: String,
    },
    /// Raise the turns a Goal's own budget allows. A spent Goal budget stops
    /// the drain before the `goal` tool could rewrite it, so the operator needs
    /// this path to continue the Session.
    GoalBudget {
        session_id: String,
        turns: u64,
    },
    /// Ask for a suggested next prompt. Advisory: nothing is admitted for it,
    /// and it costs one one-shot call on the Session's own route.
    Predict {
        session_id: String,
        draft: Option<String>,
    },
    Open(String),
    /// Ask for the page of messages older than `before_seq`, so a long Session
    /// is read backwards one screenful at a time.
    LoadOlder {
        session_id: String,
        before_seq: u64,
    },
    Refresh,
    /// Ask the engine to promote input it still holds unpromoted. The engine
    /// promotes queued input at a boundary a client asks for, so a Session
    /// opened after a restart would otherwise keep its queued message forever.
    Wake {
        session_id: String,
    },
    /// Admit one prompt with its inline media attachments into a Session and
    /// wake it. `input_id` is minted by the caller, so the prompt is on screen
    /// before this request leaves the queue and the engine's later events can
    /// name it.
    Prompt {
        session_id: String,
        text: String,
        attachments: Vec<Value>,
        input_id: String,
    },
    /// Admit a rendered template command: the engine captures the reference,
    /// prepares its placeholders after promotion, and records the command.
    Command {
        session_id: String,
        text: String,
        /// The text the composer held, restored if admission fails.
        original: String,
        command: Value,
    },
    NewSession,
    /// Cancel the newest still-pending input and hand its text back. Escape
    /// uses this before it touches the running turn: a queued prompt is cheaper
    /// to take back than an interrupted turn is to resume.
    CancelLastInput {
        session_id: String,
    },
    /// One `!` command for the host shell. It records in the Session without
    /// starting a provider turn, so nothing here touches the model.
    Shell {
        session_id: String,
        command: String,
    },
    /// Interrupt the active run; idle Sessions answer `accepted: false`.
    Cancel {
        session_id: String,
    },
    /// Interrupt the run the screen showed. The engine ignores an id that has
    /// already settled, so a stale Escape cannot stop the successor a queued
    /// prompt started.
    InterruptIf {
        session_id: String,
        run_id: String,
    },
    /// Ask for one checkpoint at the next settled boundary. The request is
    /// durable and also closes the compaction breaker, so this is what makes an
    /// explicit `/compact` work on a Session whose summarizer kept failing.
    Compact {
        session_id: String,
    },
    /// Resolve one pending approval, optionally remembering the decision.
    Approve {
        session_id: String,
        response: Value,
        persistent: bool,
    },
    Answer {
        session_id: String,
        answer: Value,
    },
    RejectQuestion {
        session_id: String,
        rejection: Value,
    },
    /// Read the engine's model catalog for the model dialog.
    Catalog,
    /// Restart the engine so it re-prepares its routes and credentials, then
    /// reload everything that restart can change. A provider key stored while
    /// the engine runs is otherwise invisible: routes are built at startup.
    ReloadProviderRoutes,
    SelectModel {
        session_id: String,
        binding: Value,
    },
    /// `/sandbox`: flip the engine's sandbox switch; the reply names the new
    /// state and the TUI persists it into the operator's global config.
    SetSandbox,
    /// The host's workspace list, served by the engine (TUI-09).
    Workspaces,
    /// Host authority the engine does not own (workspace creation, remote
    /// pairing); the shim answers it, never the engine.
    HostCall {
        op: String,
        params: Value,
    },
    /// The host's remote-control devices, served by the engine (TUI-10).
    Devices,
    Jobs {
        session_id: String,
    },
    /// The Session's delegated children, for the sidebar's subagent block.
    Subagents {
        session_id: String,
    },
    /// The Session's running jobs, for the waiting line rather than a dialog.
    JobStatus {
        session_id: String,
    },
    CancelJob {
        session_id: String,
        job_id: String,
    },
    /// Every background job of the open Session at once.
    StopAllJobs {
        session_id: String,
    },
    /// The Session's scheduled wakeups and cron jobs.
    Schedule {
        session_id: String,
    },
    /// The Session's active wakeups and cron jobs, for the active tasks tray
    /// rather than the schedule panel.
    ScheduleStatus {
        session_id: String,
    },
    /// Cancel one scheduled wakeup or cron, named `kind:id`.
    CancelSchedule {
        session_id: String,
        kind: String,
        id: String,
    },
    /// Change one scheduled wakeup or cron in place: a cron takes a new
    /// expression, a wakeup a new delay in seconds.
    ChangeSchedule {
        session_id: String,
        kind: String,
        id: String,
        value: String,
    },
    /// Move the open Session to another workspace directory (TUI-09).
    MoveSession {
        session_id: String,
        target_directory: String,
    },
    /// The git worktrees of `root`, the checkout itself first.
    Worktrees {
        root: String,
    },
    /// Add a worktree named `name` under `root`, then list again so the dialog
    /// shows the tree that now exists.
    WorktreeCreate {
        root: String,
        name: String,
    },
    /// Remove one worktree, then list again.
    WorktreeRemove {
        root: String,
        name: String,
    },
    /// Copy a Session's committed history into a fresh Session (CLI-01
    /// `--fork`); the executor opens the fresh copy on success.
    ForkSession {
        session_id: String,
    },
    /// Read the open Session's billed usage for the status dialog.
    Usage {
        session_id: String,
    },
    /// The trailing hourly window the sidebar paints, workspace-wide.
    UsageHourly {
        hours: u64,
    },
    AutoApprove {
        auto_approve: bool,
    },
    /// Plan windows (5h / weekly / monthly) for every metered credential.
    Quota,
    /// Pin the account every turn of this Session runs on; `None` restores the
    /// engine default.
    SelectAccount {
        session_id: String,
        credential_id: Option<String>,
    },
    Rename {
        session_id: String,
        title: String,
    },
    Archive {
        session_id: String,
        archived: bool,
    },
    Pin {
        session_id: String,
        pinned: bool,
    },
    /// Clear the Session's provider context: the next prompt starts fresh.
    Clear {
        session_id: String,
    },
    /// Ask what a revert at this boundary would change, without changing it.
    RevertPreview {
        session_id: String,
        boundary_seq: u64,
    },
    /// Stage and commit a revert: the file set (when the engine has one) and
    /// the conversation rewind land together, unless `history` is false, which
    /// restores the files and leaves the transcript alone. `force` overwrites
    /// paths whose conflicts the confirmation already showed.
    Revert {
        session_id: String,
        boundary_seq: u64,
        files: bool,
        history: bool,
        force: bool,
    },
    /// Restore the messages the last revert hid.
    Redo {
        session_id: String,
    },
    Remove {
        session_id: String,
    },
}

#[derive(Clone)]
pub struct Handle {
    tx: mpsc::UnboundedSender<Request>,
}

#[cfg(test)]
impl Handle {
    /// A handle with no engine task behind it. Sends are dropped, which is
    /// enough for tests that only assert the UI's own state.
    pub fn inert() -> Self {
        let (tx, _rx) = mpsc::unbounded_channel();
        Self { tx }
    }

    /// A handle that keeps the channel open so a test can assert what the UI
    /// asked the engine to do.
    pub fn recording() -> (Self, mpsc::UnboundedReceiver<Request>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }
}

impl Handle {
    pub fn vcs_changes(&self, generation: u64, session_id: &str) {
        let _ = self.tx.send(Request::VcsChanges {
            generation,
            session_id: session_id.into(),
        });
    }

    pub fn vcs_diff(&self, generation: u64, session_id: &str, path: &str) {
        let _ = self.tx.send(Request::VcsDiff {
            generation,
            session_id: session_id.into(),
            path: path.into(),
        });
    }

    pub fn saved_permissions(&self, generation: u64) {
        let _ = self.tx.send(Request::SavedPermissions { generation });
    }
    pub fn revoke_permission(&self, generation: u64, id: String) {
        let _ = self.tx.send(Request::RevokePermission { generation, id });
    }
    pub fn refresh_sessions(&self) {
        let _ = self.tx.send(Request::RefreshSessions);
    }

    pub fn tag(&self, session_id: &str, tag: &str) {
        let _ = self.tx.send(Request::Tag {
            session_id: session_id.to_string(),
            tag: tag.to_string(),
        });
    }

    /// Ask for a suggested next prompt; the answer arrives as
    /// [`AppEvent::Predicted`]. Advisory, and nothing is admitted for it.
    pub fn predict(&self, session_id: &str, draft: Option<String>) {
        let _ = self.tx.send(Request::Predict {
            session_id: session_id.to_string(),
            draft,
        });
    }

    pub fn recall(&self, session_id: &str, handle: &str) {
        let _ = self.tx.send(Request::Recall {
            session_id: session_id.to_string(),
            handle: handle.to_string(),
        });
    }

    pub fn open(&self, session_id: &str) {
        let _ = self.tx.send(Request::Open(session_id.to_string()));
    }

    pub fn load_older(&self, session_id: &str, before_seq: u64) {
        let _ = self.tx.send(Request::LoadOlder {
            session_id: session_id.to_string(),
            before_seq,
        });
    }

    pub fn refresh(&self) {
        let _ = self.tx.send(Request::Refresh);
    }

    /// Ask for the input this Session still holds unpromoted to be sent.
    pub fn wake(&self, session_id: &str) {
        let _ = self.tx.send(Request::Wake {
            session_id: session_id.to_string(),
        });
    }

    /// Queue one prompt and return the `input_id` it will be admitted under.
    pub fn prompt(&self, session_id: &str, text: &str, attachments: Vec<Value>) -> String {
        let input_id = new_id("in");
        let _ = self.tx.send(Request::Prompt {
            session_id: session_id.to_string(),
            text: text.to_string(),
            attachments,
            input_id: input_id.clone(),
        });
        input_id
    }

    pub fn command(
        &self,
        session_id: &str,
        prompt: &str,
        original: &str,
        name: &str,
        arguments: &str,
    ) {
        let _ = self.tx.send(Request::Command {
            session_id: session_id.to_string(),
            text: prompt.to_string(),
            original: original.to_string(),
            command: json!({ "name": name, "arguments": arguments }),
        });
    }

    pub fn new_session(&self) {
        let _ = self.tx.send(Request::NewSession);
    }

    pub fn cancel_last_input(&self, session_id: &str) {
        let _ = self.tx.send(Request::CancelLastInput {
            session_id: session_id.to_string(),
        });
    }

    pub fn shell(&self, session_id: &str, command: &str) {
        let _ = self.tx.send(Request::Shell {
            session_id: session_id.to_string(),
            command: command.to_string(),
        });
    }

    pub fn cancel(&self, session_id: &str) {
        let _ = self.tx.send(Request::Cancel {
            session_id: session_id.to_string(),
        });
    }

    pub fn interrupt_if(&self, session_id: &str, run_id: &str) {
        let _ = self.tx.send(Request::InterruptIf {
            session_id: session_id.to_string(),
            run_id: run_id.to_string(),
        });
    }

    pub fn compact(&self, session_id: &str) {
        let _ = self.tx.send(Request::Compact {
            session_id: session_id.to_string(),
        });
    }

    pub fn approve(&self, session_id: &str, response: Value, persistent: bool) {
        let _ = self.tx.send(Request::Approve {
            session_id: session_id.to_string(),
            response,
            persistent,
        });
    }

    pub fn answer(&self, session_id: &str, answer: Value) {
        let _ = self.tx.send(Request::Answer {
            session_id: session_id.to_string(),
            answer,
        });
    }

    pub fn reject_question(&self, session_id: &str, rejection: Value) {
        let _ = self.tx.send(Request::RejectQuestion {
            session_id: session_id.to_string(),
            rejection,
        });
    }

    pub fn catalog(&self) {
        let _ = self.tx.send(Request::Catalog);
    }

    /// Ask for a new engine process so a provider key stored a moment ago can
    /// serve its models.
    pub fn reload_provider_routes(&self) {
        let _ = self.tx.send(Request::ReloadProviderRoutes);
    }

    pub fn select_model(&self, session_id: &str, binding: Value) {
        let _ = self.tx.send(Request::SelectModel {
            session_id: session_id.to_string(),
            binding,
        });
    }

    /// Raise the turns this Session's Goal budget allows (`/goal budget`).
    pub fn goal_budget(&self, session_id: &str, turns: u64) {
        let _ = self.tx.send(Request::GoalBudget {
            session_id: session_id.to_string(),
            turns,
        });
    }

    pub fn set_sandbox(&self) {
        let _ = self.tx.send(Request::SetSandbox);
    }

    pub fn move_session(&self, session_id: &str, target_directory: &str) {
        let _ = self.tx.send(Request::MoveSession {
            session_id: session_id.to_string(),
            target_directory: target_directory.to_string(),
        });
    }

    /// The git worktrees of the checkout `root` names.
    pub fn worktrees(&self, root: &str) {
        let _ = self.tx.send(Request::Worktrees {
            root: root.to_string(),
        });
    }

    /// Add a worktree and re-list in one step: the dialog then shows the tree
    /// that now exists instead of waiting for a second keystroke.
    pub fn worktree_create(&self, root: &str, name: &str) {
        let _ = self.tx.send(Request::WorktreeCreate {
            root: root.to_string(),
            name: name.to_string(),
        });
    }

    /// Remove one worktree and re-list. The engine refuses while Sessions still
    /// work in the tree, and that refusal arrives as a notice.
    pub fn worktree_remove(&self, root: &str, name: &str) {
        let _ = self.tx.send(Request::WorktreeRemove {
            root: root.to_string(),
            name: name.to_string(),
        });
    }

    pub fn fork_session(&self, session_id: &str) {
        let _ = self.tx.send(Request::ForkSession {
            session_id: session_id.to_string(),
        });
    }

    pub fn devices(&self) {
        let _ = self.tx.send(Request::Devices);
    }

    /// List the open Session's background jobs, newest first.
    pub fn jobs(&self, session_id: &str) {
        let _ = self.tx.send(Request::Jobs {
            session_id: session_id.into(),
        });
    }

    /// Re-read the open Session's jobs for the waiting line. Same answer as the
    /// dialog's list, delivered without opening it.
    pub fn job_status(&self, session_id: &str) {
        let _ = self.tx.send(Request::JobStatus {
            session_id: session_id.into(),
        });
    }

    /// Refresh the sidebar's list of delegated children.
    pub fn subagents(&self, session_id: &str) {
        let _ = self.tx.send(Request::Subagents {
            session_id: session_id.into(),
        });
    }

    /// List this Session's scheduled wakeups and cron jobs.
    pub fn schedule(&self, session_id: &str) {
        let _ = self.tx.send(Request::Schedule {
            session_id: session_id.into(),
        });
    }

    /// Re-read the open Session's scheduled wakeups and cron jobs for the
    /// active tasks tray without opening the schedule dialog.
    pub fn schedule_status(&self, session_id: &str) {
        let _ = self.tx.send(Request::ScheduleStatus {
            session_id: session_id.into(),
        });
    }

    /// Change one scheduled item in place, then ask for the list again so the
    /// panel shows what the engine actually stored.
    pub fn change_schedule(&self, session_id: &str, kind: &str, id: &str, value: &str) {
        let _ = self.tx.send(Request::ChangeSchedule {
            session_id: session_id.into(),
            kind: kind.into(),
            id: id.into(),
            value: value.into(),
        });
    }

    /// Cancel one scheduled item, then ask for the list again so the panel
    /// shows the state the engine reached.
    pub fn cancel_schedule(&self, session_id: &str, kind: &str, id: &str) {
        let _ = self.tx.send(Request::CancelSchedule {
            session_id: session_id.into(),
            kind: kind.into(),
            id: id.into(),
        });
    }

    /// Stop one background job, then ask for the list again so the dialog shows
    /// the state the engine actually reached.
    pub fn cancel_job(&self, session_id: &str, job_id: &str) {
        let _ = self.tx.send(Request::CancelJob {
            session_id: session_id.into(),
            job_id: job_id.into(),
        });
    }

    /// Stop every background job of the open Session, then ask for the list
    /// again so the dialog shows the state the engine actually reached.
    pub fn stop_all_jobs(&self, session_id: &str) {
        let _ = self.tx.send(Request::StopAllJobs {
            session_id: session_id.into(),
        });
    }

    pub fn host_call(&self, op: &str, params: Value) {
        let _ = self.tx.send(Request::HostCall {
            op: op.to_string(),
            params,
        });
    }

    pub fn workspaces(&self) {
        let _ = self.tx.send(Request::Workspaces);
    }

    pub fn usage(&self, session_id: &str) {
        let _ = self.tx.send(Request::Usage {
            session_id: session_id.to_string(),
        });
    }

    /// The trailing hourly window the sidebar paints. It is not Session
    /// scoped: the ledger answers for every Session in this workspace.
    pub fn usage_hourly(&self, hours: u64) {
        let _ = self.tx.send(Request::UsageHourly { hours });
    }

    /// Flip the auto-approve policy on the running engine. The strip
    /// relabels when the reply lands, not on the click.
    pub fn set_auto_approve(&self, auto_approve: bool) {
        let _ = self.tx.send(Request::AutoApprove { auto_approve });
    }

    /// Ask for the plan windows behind the stored credentials. A provider that
    /// publishes no meter simply contributes no rows.
    pub fn quota(&self) {
        let _ = self.tx.send(Request::Quota);
    }

    pub fn select_account(&self, session_id: &str, credential_id: Option<&str>) {
        let _ = self.tx.send(Request::SelectAccount {
            session_id: session_id.to_string(),
            credential_id: credential_id.map(str::to_string),
        });
    }

    pub fn rename(&self, session_id: &str, title: &str) {
        let _ = self.tx.send(Request::Rename {
            session_id: session_id.to_string(),
            title: title.to_string(),
        });
    }

    pub fn archive(&self, session_id: &str, archived: bool) {
        let _ = self.tx.send(Request::Archive {
            session_id: session_id.to_string(),
            archived,
        });
    }

    /// Pin or unpin a Session. The engine records the timestamp, so the list
    /// order survives a restart and is shared with every other client.
    pub fn pin(&self, session_id: &str, pinned: bool) {
        let _ = self.tx.send(Request::Pin {
            session_id: session_id.to_string(),
            pinned,
        });
    }

    pub fn remove(&self, session_id: &str) {
        let _ = self.tx.send(Request::Remove {
            session_id: session_id.to_string(),
        });
    }

    pub fn revert_preview(&self, session_id: &str, boundary_seq: u64) {
        let _ = self.tx.send(Request::RevertPreview {
            session_id: session_id.to_string(),
            boundary_seq,
        });
    }

    pub fn clear(&self, session_id: &str) {
        let _ = self.tx.send(Request::Clear {
            session_id: session_id.to_string(),
        });
    }

    pub fn revert(
        &self,
        session_id: &str,
        boundary_seq: u64,
        files: bool,
        history: bool,
        force: bool,
    ) {
        let _ = self.tx.send(Request::Revert {
            session_id: session_id.to_string(),
            boundary_seq,
            files,
            history,
            force,
        });
    }

    pub fn redo(&self, session_id: &str) {
        let _ = self.tx.send(Request::Redo {
            session_id: session_id.to_string(),
        });
    }
}

/// Where the engine binary, its database, and the requested model come from.
/// The TUI refuses to guess a database: the product's location-hashed storage
/// path is host-side knowledge and a wrong guess would read another profile.
#[derive(Debug, Clone)]
pub struct Settings {
    pub spawn: EngineSpawn,
    pub model: String,
    /// The engine ledger the window drives. The Remote Control sidecar
    /// publishes its registration beside this file.
    pub db: PathBuf,
    /// `--remote-host <control.json>`; absent leaves Remote Control off.
    pub remote_host: Option<PathBuf>,
    /// Run the engine inside this process instead of spawning `miao-engine`.
    /// The argv in `spawn` is reused verbatim, so the in-process engine is
    /// configured by exactly the flags the child would have received.
    pub embedded: bool,
    /// The caller named an engine binary or launcher prefix. Only then is a
    /// spawn a real alternative when the in-process engine cannot be
    /// configured: the packaged binary names nothing and ships no separate
    /// `miao-engine`, so spawning there could only fail.
    pub named_engine: bool,
}

/// The stand-in model a Session uses when nothing supplied a route. The engine
/// resolves it to whatever provider its defaults name, so a turn through it
/// fails on the upstream instead of on the missing route.
pub const UNROUTED_MODEL: &str = "unavailable/model";

/// A startup notice for a Session that has no model route. The product launcher
/// runs the engine through a shim (`MIAO_ENGINE_REAL_BIN`) that builds the
/// product's routes and credentials, so only a TUI started directly is
/// unrouted — and it would otherwise fail its first prompt with an
/// authentication error from a provider the operator never chose.
pub fn unrouted_notice(args: &[String], model: &str, supplied_by_shim: bool) -> Option<String> {
    if supplied_by_shim || model != UNROUTED_MODEL {
        return None;
    }
    // An argv without `--model` asks the engine for the configured model, so the
    // placeholder in the TUI says nothing about what will run: telling the
    // operator to "start the product with miao" would be wrong advice, and the
    // landing screen painted it in red on every native start.
    if !args.iter().any(|arg| arg == "--model") {
        return None;
    }
    if args.iter().any(|arg| arg == "--model-routes-config") {
        return Some("no model selected: choose one with /model".to_string());
    }
    Some(
        "no model routes: start the product with `miao`, or set MIAO_ENGINE_MODEL_ROUTES_CONFIG"
            .to_string(),
    )
}

pub(crate) fn settings(
    workspace: &Path,
    db: Option<PathBuf>,
    model: Option<String>,
    config: ConfigSource<'_>,
    auto_approve: bool,
    agent: Option<&str>,
    remote_host: Option<PathBuf>,
) -> Result<Settings, String> {
    let db = db
        .or_else(|| std::env::var_os("MIAO_ENGINE_DB").map(PathBuf::from))
        // Naming no database is the normal single-binary start: the engine's own
        // placement decides which ledger this workspace uses.
        .or_else(|| miao_engine::placement::default_database(workspace))
        .ok_or("pass --db <engine.db>, set MIAO_ENGINE_DB, or set MIAO_ENGINE_STORAGE")?;
    // The engine creates and migrates the database on first use. A freshly
    // installed product has no database yet, and requiring one here would make
    // the first launch of the Rust TUI fail before the engine can initialize.
    let model = model
        .or_else(|| std::env::var("MIAO_TUI_MODEL").ok())
        .unwrap_or_else(|| UNROUTED_MODEL.to_string());
    // A direct TUI start names no directory; it still gets the product's
    // global configuration unless the launcher resolved a plan.
    let default_dir = crate::config::global_dir();
    let config = match config {
        ConfigSource::Plan(plan) => ConfigSource::Plan(plan),
        ConfigSource::Dir(dir) => ConfigSource::Dir(dir.or(default_dir.as_deref())),
    };
    let spawn = EngineSpawn {
        program: engine_binary(),
        args: launch_args(
            args(
                &db,
                workspace,
                &model,
                config,
                auto_approve,
                agent,
                |name| std::env::var(name).ok(),
            ),
            std::env::var("MIAO_ENGINE_LAUNCH_PREFIX").ok().as_deref(),
        )?,
        env: Vec::new(),
    };
    // A named engine is the only thing a spawn could reach: this package links
    // the engine in and ships no separate `miao-engine`.
    let named_engine = std::env::var_os("MIAO_ENGINE_BIN").is_some()
        || std::env::var_os("MIAO_ENGINE_LAUNCH_PREFIX").is_some();
    Ok(Settings {
        spawn,
        model,
        db,
        remote_host,
        // In-process is the default now: the engine is linked in, so a start
        // costs one process. `MIAO_TUI_EMBEDDED=0` restores the spawned engine.
        //
        // An explicit engine binary or launcher prefix names a *child* process.
        // Running in-process would silently ignore it, and a launcher prefix in
        // the in-process argv makes the embedded engine parse `literal prefix`
        // as its subcommand — which is what the launcher-prefix smoke test hit.
        // Those configurations keep spawning unless embedding is asked for.
        named_engine,
        embedded: std::env::var("MIAO_TUI_EMBEDDED")
            .map(|value| value != "0")
            .unwrap_or(!named_engine),
    })
}

// The product passes a literal executable prefix on Windows, where a POSIX
// wrapper cannot stand in for the engine. Never interpret it through a shell.
fn launch_args(args: Vec<String>, prefix: Option<&str>) -> Result<Vec<String>, String> {
    let mut prefix: Vec<String> = match prefix {
        Some(value) => serde_json::from_str(value)
            .map_err(|_| "MIAO_ENGINE_LAUNCH_PREFIX must be a JSON array of strings")?,
        None => return Ok(args),
    };
    if prefix.iter().any(|argument| argument.contains('\0')) {
        return Err("MIAO_ENGINE_LAUNCH_PREFIX arguments cannot contain NUL".into());
    }
    prefix.extend(args);
    Ok(prefix)
}

/// The argv the engine is started with. Mirrors the product host's
/// `engineArgs` and `nativeEngineOptions` mapping: the TypeScript host passes
/// the configuration directory plus the operator's `MIAO_ENGINE_*` knobs to the
/// engine, and a Rust-run Session has to read the same configuration or it
/// would run with a different policy, provider route, or tool set.
/// Where the engine reads its configuration: the host's ordered plan when the
/// launcher resolved one, otherwise a single directory (or nothing, which lets
/// the engine's own defaults decide).
pub(crate) enum ConfigSource<'a> {
    Plan(&'a str),
    Dir(Option<&'a Path>),
}

fn args(
    db: &Path,
    workspace: &Path,
    model: &str,
    config: ConfigSource<'_>,
    auto_approve: bool,
    agent: Option<&str>,
    env: impl Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut args = vec![
        "serve".into(),
        "--db".into(),
        db.display().to_string(),
        "--workspace".into(),
        workspace.display().to_string(),
    ];
    // The placeholder means no model was chosen: naming it would route nowhere,
    // so the engine reads the configured model instead.
    if model != UNROUTED_MODEL {
        push(&mut args, "--model", model.to_string());
    }
    match config {
        ConfigSource::Plan(plan) => push(&mut args, "--config-sources", plan.to_string()),
        ConfigSource::Dir(dir) => {
            if let Some(dir) = dir {
                push(&mut args, "--config-dir", dir.display().to_string());
            }
        }
    }
    // A valueless flag: the engine parses its presence as the operator's
    // launch-wide classifier approval.
    if auto_approve {
        args.push("--auto-approve".into());
    }
    // `--agent <name>`: the engine resolves the merged configuration's
    // `agents` entry into the default manifest, so the Session starts under
    // that agent the way the product host starts one.
    if let Some(agent) = agent {
        push(&mut args, "--agent-name", agent.to_string());
    }
    // Every name in this table is accepted by `miao-engine serve`; a flag the
    // engine does not know would end the child process at startup.
    for (variable, flag) in [
        ("MIAO_ENGINE_PROVIDER", "--provider"),
        ("MIAO_ENGINE_ENDPOINT", "--endpoint"),
        ("MIAO_ENGINE_POLICY", "--policy"),
        ("MIAO_ENGINE_AGENT_CONFIG", "--agent-config"),
        ("MIAO_ENGINE_CREDENTIAL_DB", "--credential-db"),
        ("MIAO_ENGINE_CREDENTIAL_ID", "--credential-id"),
        (
            "MIAO_ENGINE_CREDENTIAL_INTEGRATION",
            "--credential-integration",
        ),
        ("MIAO_ENGINE_CONTEXT_CONFIG", "--context-config"),
        ("MIAO_ENGINE_MCP_CONFIG", "--mcp-config"),
        ("MIAO_ENGINE_LSP_CONFIG", "--lsp-config"),
        ("MIAO_ENGINE_FORMATTER_CONFIG", "--formatter-config"),
        ("MIAO_ENGINE_SKILLS_CONFIG", "--skills-config"),
        ("MIAO_ENGINE_REFERENCES_CONFIG", "--references-config"),
        ("MIAO_ENGINE_HOOKS_CONFIG", "--hooks-config"),
        ("MIAO_ENGINE_FALLBACK_MODEL", "--fallback-model"),
        ("MIAO_ENGINE_TOOL_DISCLOSURE", "--tool-disclosure"),
        ("MIAO_ENGINE_PROMPT_CACHE", "--prompt-cache"),
        ("MIAO_ENGINE_VERIFY_COMMAND", "--verify-command"),
        ("MIAO_CONTEXT_LIMITS", "--context-limits"),
        ("MIAO_OPTIMIZATIONS", "--optimizations"),
    ] {
        if let Some(value) = env(variable) {
            push(&mut args, flag, value);
        }
    }
    // The explicit route config wins over the resolved convenience variable,
    // matching `nativeEngineOptions`.
    if let Some(routes) =
        env("MIAO_ENGINE_MODEL_ROUTES_CONFIG").or_else(|| env("MIAO_ENGINE_MODEL_ROUTES"))
    {
        push(&mut args, "--model-routes-config", routes);
    }
    args
}

fn push(args: &mut Vec<String>, flag: &str, value: String) {
    args.push(flag.to_string());
    args.push(value);
}

/// Prefer the operator override, then the engine retained beside this TUI,
/// then installed locations and `PATH`.
fn engine_binary() -> PathBuf {
    if let Some(explicit) = std::env::var_os("MIAO_ENGINE_BIN") {
        return PathBuf::from(explicit);
    }
    let name = if cfg!(windows) {
        "miao-engine.exe"
    } else {
        "miao-engine"
    };
    if let Some(paired) = std::env::current_exe()
        .ok()
        .and_then(|executable| executable.parent().map(|dir| dir.join(name)))
        .filter(|candidate| candidate.is_file())
    {
        return paired;
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .into_iter()
        .flat_map(|home| {
            [
                home.join(".miao/bin").join(name),
                home.join(".local/share/miao-engine/bin").join(name),
                home.join(".local/bin").join(name),
            ]
        })
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

pub fn attach(settings: &Settings, bus: Bus) -> Result<Handle, String> {
    if settings.embedded {
        // Same argv, same transport contract, no child process: the engine is
        // built here and dispatched in-process. A caller that named an engine
        // keeps that spawn as a fallback; the packaged binary names nothing, so
        // its only engine is this one and the refusal below is the answer.
        let argv = settings.spawn.args.clone();
        let spawn = settings.spawn.clone();
        let named = settings.named_engine;
        let db = settings.db.clone();
        let remote_config = settings.remote_host.clone();
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            // A schema upgrade needs the store alone. Another miao process that
            // still has it open makes the engine refuse; that is a wait, not a
            // start failure, so this window keeps trying and comes up by itself
            // once the other one closes.
            let mut waiting = false;
            loop {
                match miao_engine::cli::configure(&argv).await {
                    Ok(configured) => {
                        let remote = match remote_config.as_deref() {
                            Some(config) => {
                                start_remote_host(configured.runtime.clone(), config, &db, &bus)
                                    .await
                            }
                            None => None,
                        };
                        match Connection::start_embedded(configured.runtime, REQUEST_TIMEOUT) {
                            Ok((connection, events)) => {
                                // Hold the sidecar and its endpoint for as long
                                // as this window drives the engine, and withdraw
                                // the pane's Runtime context when it ends.
                                let announced = remote.is_some();
                                let quit_bus = bus.clone();
                                {
                                    let _remote = remote;
                                    run(connection, events, rx, bus).await;
                                }
                                if announced {
                                    quit_bus.send(AppEvent::RuntimeContext(None));
                                }
                            }
                            Err(error) => {
                                drop(remote);
                                bus.send(AppEvent::EngineFailure(format!(
                                    "cannot start the in-process engine: {error}"
                                )))
                            }
                        }
                        return;
                    }
                    Err(error) if storage_held(&error.to_string()) => {
                        if !waiting {
                            waiting = true;
                            bus.send(AppEvent::Notice(
                                "another miao window is using this workspace's storage; this window starts when it closes"
                                    .into(),
                            ));
                        }
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                    // Nothing named an engine, so there is nothing to spawn: the
                    // package links this engine in and ships no separate
                    // `miao-engine`. Reporting the spawn's "program not found"
                    // instead buried the reason a Windows start without `HOME`
                    // could not resolve its model or credential.
                    Err(error) if !named => {
                        bus.send(AppEvent::EngineFailure(format!(
                            "cannot start the engine: {error}"
                        )));
                        return;
                    }
                    Err(error) => match Connection::start(spawn.clone(), REQUEST_TIMEOUT) {
                        Ok((connection, events)) => {
                            bus.send(AppEvent::EngineFailure(format!(
                                "in-process engine unavailable ({error}); using the spawned engine"
                            )));
                            run(connection, events, rx, bus).await;
                            return;
                        }
                        Err(spawn_error) => {
                            bus.send(AppEvent::EngineFailure(format!(
                                "cannot start the engine: {error}; the named miao-engine could not start either ({spawn_error})"
                            )));
                            return;
                        }
                    },
                }
            }
        });
        return Ok(Handle { tx });
    }
    match Connection::start(settings.spawn.clone(), REQUEST_TIMEOUT) {
        Ok((connection, events)) => {
            if settings.remote_host.is_some() {
                bus.send(AppEvent::ActionFailed(
                    "Remote Control needs the in-process engine; unset MIAO_TUI_EMBEDDED and MIAO_ENGINE_BIN".into(),
                ));
            }
            let (tx, rx) = mpsc::unbounded_channel();
            tokio::spawn(run(connection, events, rx, bus));
            Ok(Handle { tx })
        }
        Err(error) => {
            // A host that names an engine binary we cannot find must not cost
            // the start: the Windows product passes a launch prefix where no
            // POSIX wrapper exists, which reads as "program not found" while
            // the engine itself is linked in and perfectly able to run here.
            let argv = settings.spawn.args.clone();
            let db = settings.db.clone();
            let remote_config = settings.remote_host.clone();
            let (tx, rx) = mpsc::unbounded_channel();
            tokio::spawn(async move {
                let mut waiting = false;
                loop {
                    match miao_engine::cli::configure(&argv).await {
                        Ok(configured) => {
                            let remote = match remote_config.as_deref() {
                                Some(config) => {
                                    start_remote_host(configured.runtime.clone(), config, &db, &bus)
                                        .await
                                }
                                None => None,
                            };
                            match Connection::start_embedded(configured.runtime, REQUEST_TIMEOUT) {
                                Ok((connection, events)) => {
                                    let announced = remote.is_some();
                                    let quit_bus = bus.clone();
                                    bus.send(AppEvent::EngineFailure(format!(
                                        "the named engine could not start ({error}); using the in-process engine"
                                    )));
                                    {
                                        let _remote = remote;
                                        run(connection, events, rx, bus).await;
                                    }
                                    if announced {
                                        quit_bus.send(AppEvent::RuntimeContext(None));
                                    }
                                }
                                Err(error) => {
                                    drop(remote);
                                    bus.send(AppEvent::EngineFailure(format!(
                                        "cannot start the engine: {error}"
                                    )))
                                }
                            }
                            return;
                        }
                        Err(error) if storage_held(&error.to_string()) => {
                            if !waiting {
                                waiting = true;
                                bus.send(AppEvent::Notice(
                                    "another miao window is using this workspace's storage; this window starts when it closes"
                                        .into(),
                                ));
                            }
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                        Err(error) => {
                            bus.send(AppEvent::EngineFailure(format!(
                                "cannot start the engine: {error}"
                            )));
                            return;
                        }
                    }
                }
            });
            Ok(Handle { tx })
        }
    }
}

/// The store refuses a schema upgrade while another process still has it open:
/// that is a start that should wait for the other window, not one that failed.
fn storage_held(message: &str) -> bool {
    message.contains("cannot upgrade Session storage")
}

/// The Remote Control sidecar and the loopback endpoint it drives.
///
/// The window owns both. Dropping the guard stops them, so a host never
/// outlives the screen that published it and a later `miao runtime access`
/// cannot resolve a registration with no process behind it.
struct RemoteHost {
    child: std::process::Child,
    server: tokio::task::JoinHandle<()>,
    registration: PathBuf,
}

impl Drop for RemoteHost {
    fn drop(&mut self) {
        self.server.abort();
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.registration);
    }
}

/// Publish this window's engine to the sidecar over loopback HTTP.
///
/// The endpoint serves the same `Runtime` the window drives, so the host sees
/// exactly the Sessions and tools this window does. The database path also
/// names the registration file `miao runtime access` looks for.
async fn start_remote_host(
    runtime: miao_engine::runtime::Runtime,
    config: &Path,
    db: &Path,
    bus: &Bus,
) -> Option<RemoteHost> {
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", 0)).await {
        Ok(listener) => listener,
        Err(error) => {
            bus.send(AppEvent::ActionFailed(format!(
                "Remote Control could not open its loopback endpoint: {error}"
            )));
            return None;
        }
    };
    let address = match listener.local_addr() {
        Ok(address) => address,
        Err(error) => {
            bus.send(AppEvent::ActionFailed(format!(
                "Remote Control could not read its loopback address: {error}"
            )));
            return None;
        }
    };
    // The token is generated here and travels in the sidecar's environment; it
    // never reaches argv, which other local users can read.
    let token =
        std::env::var("MIAO_SERVER_PASSWORD").unwrap_or_else(|_| uuid::Uuid::new_v4().to_string());
    let runtime_id = uuid::Uuid::new_v4().to_string();
    let server_token = token.clone();
    let server_bus = bus.clone();
    let server = tokio::spawn(async move {
        if let Err(error) = miao_engine::http::serve(runtime, listener, server_token).await {
            server_bus.send(AppEvent::ActionFailed(format!(
                "Remote Control endpoint stopped: {error}"
            )));
        }
    });
    let registration = PathBuf::from(format!("{}.remote-host-{runtime_id}.json", db.display()));
    let log = PathBuf::from(format!("{}.remote-host-{runtime_id}.log", db.display()));
    match miao_engine::remote_host::spawn(
        config,
        db,
        &format!("http://{address}"),
        &token,
        &runtime_id,
        Some(&log),
    ) {
        Ok(child) => {
            // mtty accepts the pane's owned Runtime only from this context; it
            // carries no credential, just the identity and storage the private
            // pipe needs to find the host's registration.
            bus.send(AppEvent::RuntimeContext(Some(
                crate::mtty_state::RuntimeContext {
                    runtime_id: runtime_id.clone(),
                    storage: db.display().to_string(),
                },
            )));
            bus.send(AppEvent::Notice(format!(
                "Remote Control host started for this window (runtime {runtime_id})"
            )));
            Some(RemoteHost {
                child,
                server,
                registration,
            })
        }
        Err(error) => {
            server.abort();
            bus.send(AppEvent::ActionFailed(format!("Remote Control: {error}")));
            None
        }
    }
}

/// What the TUI remembers about the open Session between snapshots: the last
/// replayed event and the display diffs that only events carry. Message content
/// is always re-read from the snapshot, so nothing here can drift from the
/// journal.
struct Opened {
    id: String,
    seen: u64,
    /// Committed sequence covered by the last snapshot. Events at or below it
    /// are replay, not news, so they must not fire attention sounds.
    live_after: u64,
    displays: HashMap<String, Vec<DisplayFile>>,
    /// The newest `stop_failure`, carried the same way: the snapshot has no
    /// assistant message for a failed turn.
    failure: Option<(u64, String)>,
}

async fn run(
    mut connection: Connection,
    mut events: transport::EventRx,
    mut requests: mpsc::UnboundedReceiver<Request>,
    bus: Bus,
) {
    let mut open: Option<Opened> = None;
    let mut dirty: Option<Instant> = None;
    // The event channel can die without either side noticing: a forwarding task
    // that panicked leaves requests flowing (they take another path) while no
    // frame ever reaches this loop again, and the composer waits forever. When
    // the frames go quiet for this long, re-project through the request path —
    // request/response does not depend on the stream — so the composer shows
    // the durable truth (the run finished, failed, or is still running) instead
    // of an unbounded "no engine signal". Back off so a session that is truly
    // between frames is not hammered, and reset as soon as any frame arrives.
    let mut last_frame = Instant::now();
    let mut resync_backoff = RESYNC_AFTER;
    // The assembled prompt can be degraded by the context budget: an
    // instruction file skipped, or the agent's own block cut short. The
    // transcript never shows that, so it is announced once per distinct
    // degradation rather than on every turn.
    let mut context_degradation: Option<String> = None;
    loop {
        let deadline = dirty.map(|start| start + REFRESH_DELAY);
        let quiet = open.is_some().then(|| last_frame + resync_backoff);
        tokio::select! {
            request = requests.recv() => {
                let Some(request) = request else {
                    connection.close().await;
                    return;
                };
                let client = match connection.connect().await {
                    Ok(client) => client,
                    Err(error) => {
                        // The engine died (idle reclaim, a crash, or a binary swap
                        // under a release update). Explain it and let the next
                        // prompt try again instead of dying on a closed pipe with
                        // nothing said.
                        bus.send(AppEvent::EngineFailure(format!(
                            "engine restart failed: {error}"
                        )));
                        continue;
                    }
                };
                match request {
                // The engine keeps the routes it built at startup, so a provider
                // key stored afterwards needs a new engine process before its
                // models can be served. Restarting is a `connection` operation,
                // not a client request, so this arm reads no live client.
                Request::ReloadProviderRoutes => {
                    reload_provider_routes(&mut connection, &bus, &mut open).await
                }
                Request::RefreshSessions => refresh_sessions_later(client, &bus),
                Request::Recall {
                    session_id,
                    handle,
                } => recall_archived(client, &bus, &session_id, &handle).await,
                Request::Predict { session_id, draft } => {
                    let answer = client
                        .request("predict", json!({ "session_id": session_id, "draft": draft }))
                        .await;
                    let text = answer.ok().and_then(|value| {
                        value
                            .get("prediction")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    });
                    bus.send(AppEvent::Predicted { session_id, text });
                }
                Request::Tag { session_id, tag } => {
                    match client
                        .request("tag", json!({ "session_id": session_id, "tag": tag }))
                        .await
                    {
                        // The list renders the catalog, so re-read it rather than
                        // patching one row: the tag has to come from the same
                        // place every other row field comes from.
                        Ok(_) => refresh_sessions_later(client, &bus),
                        Err(error) => bus.send(AppEvent::TagFailed(error.to_string())),
                    }
                }
                Request::Refresh => {
                    dirty = None;
                    if let Some(state) = open.as_mut() {
                        project(client, &bus, state, false).await;
                    }
                }
                Request::Open(session_id) => {
                    dirty = None;
                    open_session(client, &bus, &mut open, session_id).await;
                }
                Request::LoadOlder {
                    session_id,
                    before_seq,
                } => {
                    if open.as_ref().is_some_and(|state| state.id == session_id) {
                        match client
                            .history_page(&session_id, Some(before_seq), TRANSCRIPT_WINDOW)
                            .await
                        {
                            Ok(page) => bus.send(AppEvent::HistoryPrepended {
                                older: Box::new(Transcript::page(&page)),
                                next_before: page.get("next_before").and_then(Value::as_u64),
                                has_more: page
                                    .get("has_more")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                            }),
                            Err(error) => bus.send(AppEvent::Notice(format!(
                                "could not load earlier history: {error}"
                            ))),
                        }
                    }
                }
                Request::Prompt {
                    session_id,
                    text,
                    attachments,
                    input_id,
                } => {
                    let input = json!({
                        "session_id": session_id.clone(),
                        "input_id": input_id,
                        "prompt": text,
                        // Steer, never queue: a message typed while the agent
                        // works is handed over as soon as the tool calls in
                        // flight finish, within the same turn. `queue` would
                        // hold it until the Session is completely idle, which a
                        // goal loop can postpone for many turns.
                        "delivery": "steer",
                    });
                    match client.admit(input, true, attachments.clone()).await {
                        Ok(admission) => {
                            if open.as_ref().is_some_and(|state| state.id == session_id) {
                                dirty.get_or_insert_with(Instant::now);
                            }
                            if let Some(admitted_seq) =
                                admission.get("admitted_seq").and_then(Value::as_u64)
                            {
                                bus.send(AppEvent::PromptAdmitted {
                                    session_id,
                                    input_id,
                                    admitted_seq,
                                });
                            }
                        }
                        Err(error) => bus.send(AppEvent::PromptFailed {
                            text,
                            attachments,
                            message: format!("send failed: {error}"),
                        }),
                    }
                }
                Request::Command {
                    session_id,
                    text,
                    original,
                    command,
                } => {
                    let input = json!({
                        "session_id": session_id.clone(),
                        "input_id": new_id("in"),
                        "prompt": text,
                        "delivery": "steer",
                        "command": command,
                    });
                    match client.admit(input, true, Vec::new()).await {
                        Ok(_) => {
                            if open.as_ref().is_some_and(|state| state.id == session_id) {
                                dirty.get_or_insert_with(Instant::now);
                            }
                        }
                        Err(error) => bus.send(AppEvent::PromptFailed {
                            text: original,
                            attachments: Vec::new(),
                            message: format!("command failed: {error}"),
                        }),
                    }
                }
                Request::CancelLastInput { session_id } => {
                    match cancel_last_input(client, &session_id).await {
                        Ok(Some(retrieved)) => {
                            dirty.get_or_insert_with(Instant::now);
                            let text = |key: &str| {
                                retrieved
                                    .get(key)
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_string()
                            };
                            bus.send(AppEvent::InputRetrieved {
                                prompt: text("prompt"),
                                delivery: text("delivery"),
                            });
                        }
                        Ok(None) => bus.send(AppEvent::InputNotRetrieved {
                            reason: "no queued input to take back".into(),
                        }),
                        Err(error) => bus.send(AppEvent::InputNotRetrieved {
                            reason: format!("could not read the queue: {error}"),
                        }),
                    }
                }
                Request::Shell {
                    session_id,
                    command,
                } => match client.shell(&session_id, &new_id("sh"), &command).await {
                    Ok(_) => {
                        if open.as_ref().is_some_and(|state| state.id == session_id) {
                            dirty.get_or_insert_with(Instant::now);
                        }
                    }
                    Err(error) => bus.send(AppEvent::ShellFailed {
                        command,
                        message: format!("shell failed: {error}"),
                    }),
                },
                Request::Cancel { session_id } => {
                    match client.cancel(&session_id).await {
                        Ok(_) => {
                            dirty.get_or_insert_with(Instant::now);
                        }
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("interrupt failed: {error}")))
                        }
                    }
                }
                Request::InterruptIf { session_id, run_id } => {
                    match client.interrupt_if(&session_id, &run_id).await {
                        Ok(_) => {
                            dirty.get_or_insert_with(Instant::now);
                        }
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("interrupt failed: {error}")))
                        }
                    }
                }
                // The engine keeps this request durable and answers it at the
                // next settled boundary, so the call only has to reach it.
                Request::Compact { session_id } => {
                    let result = client
                        .request("request_compact", json!({ "session_id": session_id }))
                        .await;
                    if let Err(error) = result {
                        bus.send(AppEvent::ActionFailed(format!(
                            "compaction request failed: {error}"
                        )));
                    }
                }
                Request::Wake { session_id } => {
                    if let Err(error) = client.request("wake", json!({ "session_id": session_id })).await {
                        bus.send(AppEvent::ActionFailed(format!("wake failed: {error}")));
                    }
                }
                Request::Approve {
                    session_id,
                    response,
                    persistent,
                } => {
                    let method = if persistent { "approve_persistent" } else { "approve" };
                    let result = client
                        .request(method, json!({ "session_id": session_id, "response": response }))
                        .await;
                    match result {
                        Ok(_) => {
                            dirty.get_or_insert_with(Instant::now);
                        }
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("approval failed: {error}")))
                        }
                    }
                }
                Request::Answer { session_id, answer } => {
                    match client.answer_question(&session_id, answer).await {
                        Ok(_) => {
                            dirty.get_or_insert_with(Instant::now);
                        }
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("answer failed: {error}")))
                        }
                    }
                }
                Request::RejectQuestion {
                    session_id,
                    rejection,
                } => {
                    let result = client
                        .request(
                            "reject_question",
                            json!({ "session_id": session_id, "rejection": rejection }),
                        )
                        .await;
                    match result {
                        Ok(_) => {
                            dirty.get_or_insert_with(Instant::now);
                        }
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("reject failed: {error}")))
                        }
                    }
                }
                Request::Clear { session_id } => {
                    match client
                        .request("session_clear", json!({ "session_id": session_id }))
                        .await
                    {
                        Ok(_) => bus.send(AppEvent::ContextCleared),
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("clear failed: {error}")))
                        }
                    }
                }
                Request::VcsChanges { generation, session_id } => {
                    let result = client
                        .request("vcs_status", json!({ "session_id": session_id }))
                        .await
                        .map_err(|error| error.to_string())
                        .and_then(crate::workspace_changes::decode);
                    bus.send(AppEvent::WorkspaceChanges { generation, result });
                }
                Request::VcsDiff {
                    generation,
                    session_id,
                    path,
                } => {
                    let result = client
                        .request(
                            "vcs_diff",
                            json!({ "session_id": session_id, "path": path }),
                        )
                        .await
                        .map_err(|error| error.to_string())
                        .and_then(crate::workspace_changes::decode_diff);
                    bus.send(AppEvent::WorkspaceDiff {
                        generation,
                        path,
                        result,
                    });
                }
                Request::SavedPermissions { generation } => {
                    let result = client.command("permission_pattern_list").await
                        .map_err(|error| error.to_string())
                        .and_then(crate::saved_permissions::decode);
                    bus.send(AppEvent::SavedPermissions { generation, result });
                }
                Request::RevokePermission { generation, id } => {
                    let result = client.request("permission_pattern_remove", json!({ "rule_id": id })).await
                        .map_err(|error| error.to_string())
                        .and_then(|value| match value.get("removed").and_then(Value::as_bool) {
                            Some(_) => Ok(()),
                            None => Err("Invalid permission revocation response".into()),
                        });
                    bus.send(AppEvent::PermissionRevoked { generation, id, result });
                }
                Request::Catalog => {
                    match client.command("model_catalog").await {
                        Ok(value) => {
                            bus.send(AppEvent::Accounts(AccountInfo::catalog(&value)));
                            bus.send(AppEvent::Models(ModelInfo::catalog(&value)));
                        }
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("models failed: {error}")))
                        }
                    }
                    if let Ok(value) = client.command("provider_catalog").await {
                        bus.send(AppEvent::ProviderCatalog(value));
                    }
                }
                Request::SelectModel {
                    session_id,
                    binding,
                } => {
                    let result = client
                        .request(
                            "select_model",
                            json!({ "session_id": session_id, "binding": binding }),
                        )
                        .await;
                    match result {
                        Ok(_) => {
                            if open.as_ref().is_some_and(|state| state.id == session_id) {
                                dirty.get_or_insert_with(Instant::now);
                            }
                        }
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("select failed: {error}")))
                        }
                    }
                }
                Request::GoalBudget { session_id, turns } => {
                    let result = client
                        .request(
                            "goal_budget",
                            json!({ "session_id": session_id, "turns": turns }),
                        )
                        .await;
                    match result {
                        Ok(_) => bus.send(AppEvent::Notice(format!(
                            "Goal budget raised to {turns} turns"
                        ))),
                        Err(error) => {
                            bus.send(AppEvent::Notice(format!("goal budget failed: {error}")))
                        }
                    }
                }
                Request::SetSandbox => {
                    let result = client.request("set_sandbox", json!({ "enabled": null })).await;
                    let state = result
                        .as_ref()
                        .ok()
                        .and_then(|value| value.get("sandbox"))
                        .and_then(Value::as_bool)
                        .map(|enabled| {
                            let name = if enabled { "enabled" } else { "disabled" };
                            match crate::config::persist_sandbox(enabled) {
                                Ok(path) => {
                                    format!("Sandbox {name} (saved to {})", path.display())
                                }
                                Err(error) => {
                                    format!("Sandbox {name} (config not saved: {error})")
                                }
                            }
                        });
                    match (result, state) {
                        (Ok(_), Some(notice)) => bus.send(AppEvent::Notice(notice)),
                        (Ok(_), None) => {
                            bus.send(AppEvent::ActionFailed("sandbox reply missing state".into()))
                        }
                        (Err(error), _) => {
                            bus.send(AppEvent::ActionFailed(format!("sandbox failed: {error}")))
                        }
                    }
                }
                Request::MoveSession {
                    session_id,
                    target_directory,
                } => {
                    let result = client
                        .request(
                            "move_session",
                            json!({ "session_id": session_id, "target_directory": target_directory }),
                        )
                        .await;
                    match result {
                        Ok(_) => bus.send(AppEvent::SessionMoved),
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("move failed: {error}")))
                        }
                    }
                }
                Request::Worktrees { root } => match client
                    .request("worktrees", json!({ "root": &root }))
                    .await
                {
                    Ok(value) => bus.send(AppEvent::Worktrees(crate::worktrees::decode(&value))),
                    Err(error) => bus.send(AppEvent::ActionFailed(format!("worktrees: {error}"))),
                },
                Request::WorktreeCreate { root, name } => {
                    match client
                        .request("worktree_create", json!({ "root": &root, "name": &name }))
                        .await
                    {
                        Ok(_) => match client.request("worktrees", json!({ "root": &root })).await {
                            Ok(value) => {
                                bus.send(AppEvent::Worktrees(crate::worktrees::decode(&value)))
                            }
                            Err(error) => {
                                bus.send(AppEvent::ActionFailed(format!("worktrees: {error}")))
                            }
                        },
                        Err(error) => bus.send(AppEvent::ActionFailed(format!(
                            "cannot create the worktree {name}: {error}"
                        ))),
                    }
                }
                Request::WorktreeRemove { root, name } => {
                    match client
                        .request("worktree_remove", json!({ "root": &root, "name": &name }))
                        .await
                    {
                        Ok(_) => match client.request("worktrees", json!({ "root": &root })).await {
                            Ok(value) => {
                                bus.send(AppEvent::Worktrees(crate::worktrees::decode(&value)))
                            }
                            Err(error) => {
                                bus.send(AppEvent::ActionFailed(format!("worktrees: {error}")))
                            }
                        },
                        Err(error) => bus.send(AppEvent::ActionFailed(format!(
                            "cannot remove the worktree {name}: {error}"
                        ))),
                    }
                }
                Request::ForkSession { session_id } => {
                    // The client names the target the way it names an
                    // initialized Session, so the fresh copy is openable before
                    // the copy itself answers.
                    let target = new_id("ses");
                    let result = client
                        .request(
                            "fork_session",
                            json!({ "session_id": session_id, "target_session_id": target }),
                        )
                        .await;
                    match result {
                        Ok(_) => {
                            dirty = None;
                            open_session(client, &bus, &mut open, target).await
                        }
                        Err(error) => {
                            bus.send(AppEvent::EngineFailure(format!(
                                "cannot fork the Session: {error}"
                            )));
                        }
                    }
                }
                Request::Jobs { session_id } => refresh_jobs(client, &bus, &session_id).await,
                Request::JobStatus { session_id } => {
                    refresh_job_status(client, &bus, &session_id).await
                }
                Request::Subagents { session_id } => {
                    refresh_subagents(client, &bus, &session_id).await
                }
                Request::Schedule { session_id } => {
                    refresh_schedule(client, &bus, &session_id).await
                }
                Request::ScheduleStatus { session_id } => {
                    refresh_schedule_status(client, &bus, &session_id).await
                }
                Request::CancelSchedule {
                    session_id,
                    kind,
                    id,
                } => {
                    let method = match kind.as_str() {
                        "cron" => "cancel_cron",
                        _ => "cancel_wakeup",
                    };
                    let id_field = match kind.as_str() {
                        "cron" => "cron_id",
                        _ => "timer_id",
                    };
                    let result = client
                        .request(
                            method,
                            json!({ "session_id": session_id, id_field: id }),
                        )
                        .await;
                    match result {
                        Ok(_) => refresh_schedule(client, &bus, &session_id).await,
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("cancel failed: {error}")))
                        }
                    }
                }
                Request::ChangeSchedule {
                    session_id,
                    kind,
                    id,
                    value,
                } => {
                    let (method, params) = match kind.as_str() {
                        "cron" => (
                            "change_cron",
                            json!({ "session_id": session_id, "change": { "id": id, "cron": value } }),
                        ),
                        _ => match value.trim().parse::<u64>() {
                            Ok(seconds) => (
                                "change_wakeup",
                                json!({ "session_id": session_id, "change": { "timer_id": id, "delaySeconds": seconds } }),
                            ),
                            Err(_) => {
                                bus.send(AppEvent::EngineFailure(
                                    "a wakeup edit needs a delay in seconds".into(),
                                ));
                                return;
                            }
                        },
                    };
                    match client.request(method, params).await {
                        Ok(_) => refresh_schedule(client, &bus, &session_id).await,
                        Err(error) => bus.send(AppEvent::EngineFailure(format!(
                            "cannot change the schedule: {error}"
                        ))),
                    }
                }
                Request::CancelJob {
                    session_id,
                    job_id,
                } => {
                    let result = client
                        .request(
                            "cancel_job",
                            json!({ "session_id": session_id, "job_id": job_id }),
                        )
                        .await;
                    match result {
                        Ok(_) => refresh_jobs(client, &bus, &session_id).await,
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("stop failed: {error}")))
                        }
                    }
                }
                Request::StopAllJobs { session_id } => {
                    let result = client
                        .request("stop_all_jobs", json!({ "session_id": session_id }))
                        .await;
                    match result {
                        Ok(_) => refresh_jobs(client, &bus, &session_id).await,
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("stop failed: {error}")))
                        }
                    }
                }
                Request::Devices => {
                    let result = client.request("devices", Value::Null).await;
                    match result {
                        Ok(value) => bus.send(AppEvent::Devices(value)),
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("devices failed: {error}")))
                        }
                    }
                }
                Request::HostCall { op, params } => {
                    let result = client
                        .request("host_call", json!({ "op": op, "params": params }))
                        .await;
                    match result {
                        Ok(value) => bus.send(AppEvent::HostResult { op, result: value }),
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("{op} failed: {error}")))
                        }
                    }
                }
                Request::Workspaces => {
                    // `workspaces` is a unit command: the engine's envelope is
                    // adjacently tagged, so a `params` key would be rejected as
                    // an invalid request instead of reading as no arguments.
                    let result = client.command("workspaces").await;
                    match result {
                        Ok(value) => bus.send(AppEvent::Workspaces(pairs(&value))),
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("workspaces failed: {error}")))
                        }
                    }
                }
                Request::Usage { session_id } => {
                    let result = client
                        .request("usage", json!({ "session_id": session_id }))
                        .await;
                    match result {
                        Ok(value) => bus.send(AppEvent::Usage(UsageSummary::from_value(&value))),
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("usage failed: {error}")))
                        }
                    }
                }
                Request::AutoApprove { auto_approve } => {
                    let result = client
                        .request(AUTO_APPROVE_METHOD, json!({ "auto_approve": auto_approve }))
                        .await;
                    match result {
                        Ok(_) => bus.send(AppEvent::AutoApproveSet(auto_approve)),
                        Err(error) => bus
                            .send(AppEvent::ActionFailed(format!(
                                "auto-approve failed: {error}"
                            ))),
                    }
                }
                Request::UsageHourly { hours } => {
                    let result = client
                        .request(USAGE_HOURLY_METHOD, json!({ "hours": hours }))
                        .await;
                    // A window nobody has written yet is an empty strip, not a
                    // failure the operator has to dismiss — and an engine that
                    // predates this read must not replace the notice the
                    // operator is actually reading with one about the strip.
                    if let Ok(value) = result {
                        bus.send(AppEvent::UsageHourly(
                            crate::status::HourlyUsage::from_value(&value),
                        ));
                    }
                }
                Request::Quota => {
                    // A provider without a meter, an unreachable endpoint, or an
                    // engine that predates this read all answer the same way:
                    // nothing to draw. The billed-usage strip already shows
                    // what the Session actually spent.
                    //
                    // `Quota` is a unit variant. A `{}` params object is not a
                    // unit and the engine rejects the call, which is why this
                    // block painted nothing in every build that shipped it.
                    if let Ok(value) = client.request(QUOTA_METHOD, Value::Null).await {
                        // The engine answers `pending` while its background task
                        // fills the cache. That is not an empty plan: keep the
                        // short retry instead of marking the meter answered.
                        if value["pending"].as_bool() != Some(true) {
                            bus.send(AppEvent::Quota(crate::status::PlanQuota::from_value(
                                &value,
                            )));
                        }
                    }
                }
                Request::SelectAccount {
                    session_id,
                    credential_id,
                } => {
                    let result = client
                        .request(
                            "select_account",
                            json!({ "session_id": session_id, "credential_id": credential_id }),
                        )
                        .await;
                    match result {
                        Ok(result) => {
                            if open.as_ref().is_some_and(|state| state.id == session_id) {
                                dirty.get_or_insert_with(Instant::now);
                            }
                            // The switch is invisible otherwise: the account
                            // row moves, and the model it lands on may be a
                            // different one when the account does not serve
                            // what the Session was running.
                            let model = result
                                .get("binding")
                                .and_then(|binding| binding.get("model"))
                                .and_then(Value::as_str);
                            let changed = result
                                .get("changed")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let notice = match (changed, model) {
                                (false, _) => "already on that account".to_string(),
                                (true, Some(model)) => {
                                    format!("account switched · the next prompt runs {model}")
                                }
                                (true, None) => {
                                    "account switched · back to the provider default".to_string()
                                }
                            };
                            bus.send(AppEvent::Notice(notice));
                        }
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("account failed: {error}")))
                        }
                    }
                }
                Request::Rename { session_id, title } => {
                    let result = client
                        .request(
                            "rename",
                            json!({ "session_id": session_id, "title": title }),
                        )
                        .await;
                    match result {
                        Ok(_) => {
                            refresh_sessions_later(client, &bus);
                            if open.as_ref().is_some_and(|state| state.id == session_id) {
                                dirty.get_or_insert_with(Instant::now);
                            }
                        }
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("rename failed: {error}")))
                        }
                    }
                }
                Request::Archive {
                    session_id,
                    archived,
                } => {
                    let result = client
                        .request(
                            "archive",
                            json!({ "session_id": session_id, "archived": archived }),
                        )
                        .await;
                    match result {
                        Ok(_) => refresh_sessions_later(client, &bus),
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("archive failed: {error}")))
                        }
                    }
                }
                Request::Pin {
                    session_id,
                    pinned,
                } => {
                    let result = client
                        .request(
                            "pin",
                            json!({ "session_id": session_id, "pinned": pinned }),
                        )
                        .await;
                    match result {
                        Ok(_) => refresh_sessions_later(client, &bus),
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("pin failed: {error}")))
                        }
                    }
                }
                Request::Remove { session_id } => {
                    match client
                        .request("remove", json!({ "session_id": session_id }))
                        .await
                    {
                        Ok(_) => {
                            if open.as_ref().is_some_and(|state| state.id == session_id) {
                                open = None;
                                bus.send(AppEvent::SessionRemoved(session_id));
                            }
                            refresh_sessions_later(client, &bus);
                        }
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("delete failed: {error}")))
                        }
                    }
                }
                Request::RevertPreview {
                    session_id,
                    boundary_seq,
                } => {
                    let result = client
                        .request(
                            "revert_preview",
                            json!({ "session_id": session_id, "boundary_seq": boundary_seq }),
                        )
                        .await;
                    match result {
                        Ok(value) => bus.send(AppEvent::RevertPreview {
                            session_id,
                            boundary_seq,
                            plan: RevertPlan::from_value(&value),
                        }),
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("preview failed: {error}")))
                        }
                    }
                }
                Request::Revert {
                    session_id,
                    boundary_seq,
                    files,
                    history,
                    force,
                } => {
                    let staged = client
                        .request(
                            "revert_stage",
                            json!({
                                "session_id": session_id,
                                "boundary_seq": boundary_seq,
                                "files": files,
                                "history": history,
                                "force": force,
                            }),
                        )
                        .await;
                    // A stage that never commits would leave the workspace
                    // restored with no visible rewind, so the two land
                    // together or not at all.
                    let result = match staged {
                        Ok(_) => client
                            .request("revert_commit", json!({ "session_id": session_id }))
                            .await
                            .map(|_| ()),
                        Err(error) => Err(error),
                    };
                    match result {
                        Ok(_) => {
                            if open.as_ref().is_some_and(|state| state.id == session_id) {
                                dirty.get_or_insert_with(Instant::now);
                            }
                        }
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("revert failed: {error}")))
                        }
                    }
                }
                Request::Redo { session_id } => {
                    let result = client
                        .request("unrevert", json!({ "session_id": session_id }))
                        .await;
                    match result {
                        Ok(_) => {
                            if open.as_ref().is_some_and(|state| state.id == session_id) {
                                dirty.get_or_insert_with(Instant::now);
                            }
                        }
                        Err(error) => {
                            bus.send(AppEvent::ActionFailed(format!("redo failed: {error}")))
                        }
                    }
                }
                Request::NewSession => {
                    dirty = None;
                    let id = new_id("ses");
                    match client.initialize(&id, "New session").await {
                        Ok(_) => open_session(client, &bus, &mut open, id).await,
                        Err(error) => {
                            bus.send(AppEvent::EngineFailure(format!(
                                "cannot create a Session: {error}"
                            )));
                        }
                    }
                }
                }
            },
            event = events.recv() => {
                last_frame = Instant::now();
                resync_backoff = RESYNC_AFTER;
                match event {
                None => {
                    bus.send(AppEvent::EngineFailure("engine transport closed".into()));
                    return;
                }
                Some(TransportEvent::Event(event)) => {
                    let watched = open.as_ref().is_some_and(|state| state.id == event.session_id);
                    // The composer shows a submitted prompt from the moment it
                    // was sent. Only the engine can say when that echo is
                    // superseded: by the projection that lists the input as
                    // admitted, or by its promotion into a message. A
                    // cancellation projects nothing, so it retires the echo
                    // itself.
                    if matches!(event.kind.as_str(), "input.promoted" | "input.cancelled") {
                        if let Some(input_id) = event.data.get("input_id").and_then(Value::as_str) {
                            bus.send(AppEvent::InputSettled {
                                session_id: event.session_id.clone(),
                                input_id: input_id.to_owned(),
                                cancelled: event.kind == "input.cancelled",
                            });
                        }
                    }
                    if watched && open.as_ref().is_some_and(|state| event.seq > state.live_after) {
                        // Replay stops at the snapshot cursor: only events past
                        // it describe something that just happened.
                        if let Some((kind, id)) = attention_event(&event) {
                            bus.send(AppEvent::Attention { kind, id });
                        }
                        if event.kind == "instructions_loaded" {
                            let notice = context_degradation_notice(&event);
                            if notice != context_degradation {
                                if let Some(text) = &notice {
                                    bus.send(AppEvent::Notice(text.clone()));
                                }
                                context_degradation = notice;
                            }
                        }
                        // The attention path is filtered by the snapshot cursor,
                        // so an approval that predates it would surface nowhere.
                        // Refreshing on the event itself keeps the panel honest.
                        if matches!(
                            event.kind.as_str(),
                            "approval.requested" | "approval.resolved" | "question.requested"
                        ) {
                            dirty.get_or_insert_with(Instant::now);
                        }
                        // Retries, refusals and tool calls are durable, so the live
                        // status reads them from the journal rather than the
                        // ephemeral progress channel.
                        match event.kind.as_str() {
                            "provider.retry" | "provider.window" | "tool.planned"
                            | "tool.completed" => {
                                bus.send(AppEvent::Provider(json!({
                                    "kind": event.kind.as_str(),
                                    "run_id": event.data.get("run_id").cloned().unwrap_or(Value::Null),
                                    "attempt": event.data.get("attempt").cloned().unwrap_or(Value::Null),
                                    "name": event.data.get("name").cloned().unwrap_or(Value::Null),
                                    "cause": event.data.get("cause").cloned().unwrap_or(Value::Null),
                                    "note": event.data.get("note").cloned().unwrap_or(Value::Null),
                                    "requested_ms": event.data.get("requested_ms").cloned().unwrap_or(Value::Null),
                                    "remaining_ms": event.data.get("remaining_ms").cloned().unwrap_or(Value::Null),
                                    "delay_ms": event.data.get("delay_ms").cloned().unwrap_or(Value::Null),
                                    "extended_ms": event.data.get("extended_ms").cloned().unwrap_or(Value::Null),
                                    "source": event.data.get("source").cloned().unwrap_or(Value::Null),
                                    "status": event.data.get("status").cloned().unwrap_or(Value::Null),
                                    "reason": event.data.get("reason").cloned().unwrap_or(Value::Null),
                                })));
                            }
                            _ => {}
                        }
                    }
                    // Anything that changes run status, the transcript, a
                    // pending decision, or the Session's own state settles into
                    // the next snapshot.
                    if watched && settles_into_snapshot(event.kind.as_str()) {
                        dirty.get_or_insert_with(Instant::now);
                    }
                }
                Some(TransportEvent::Restart) => {
                    // A clean exit is the engine restarting itself. The client
                    // respawns on the next request and replays its cursors, so
                    // the Session stays open; say so instead of failing it.
                    bus.send(AppEvent::Notice(
                        "engine restarted · it respawns on the next request".into(),
                    ));
                }
                Some(TransportEvent::Failure(failure)) => {
                    bus.send(AppEvent::EngineFailure(format!(
                        "engine {}: {}",
                        failure.code, failure.message
                    )));
                    return;
                }
                Some(TransportEvent::Progress(params)) => {
                    // Ephemeral provider progress is what keeps a waiting status
                    // honest; a frame for another Session has no status to update.
                    if open.as_ref().is_some_and(|state| {
                        state.id == params.get("session_id").and_then(Value::as_str).unwrap_or_default()
                    }) {
                        bus.send(AppEvent::Provider(params));
                    }
                }
                Some(TransportEvent::Config(report)) => {
                    // The engine reloads its own files in standalone mode, so
                    // this arrives without any user action.
                    if let Some(notice) = config_notice(&report) {
                        bus.send(AppEvent::Notice(notice));
                    }
                }
                // The transport's progress buffer overflowed: at least one
                // stream delta between the last painted frame and the next
                // commit is gone, and it will never be re-sent. Ignoring this
                // left a turn that arrived in two pieces — the head silently
                // dropped, the tail painted — which reads as an answer that
                // "piled up" and never showed its steps.
                //
                // Re-projecting is the repair: the snapshot plus the durable
                // journal are the authoritative state, and `dirty` is the
                // existing 150 ms-debounced path to it.
                Some(TransportEvent::Resync(_)) => {
                    dirty.get_or_insert_with(Instant::now);
                }
                }
            }
            _ = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                dirty = None;
                if let Some(state) = open.as_mut() {
                    if let Ok(client) = connection.connect().await {
                        project(client, &bus, state, false).await;
                    }
                }
            }
            _ = tokio::time::sleep_until(quiet.unwrap_or_else(Instant::now)), if quiet.is_some() => {
                // The frames have been quiet past the threshold. One re-projection
                // through the request path, then back off — the next projection
                // lands when a frame finally arrives or the backoff elapses again.
                last_frame = Instant::now();
                resync_backoff = (resync_backoff * 2).min(RESYNC_CEILING);
                if let Some(state) = open.as_mut() {
                    if let Ok(client) = connection.connect().await {
                        project(client, &bus, state, false).await;
                        bus.send(AppEvent::Notice(
                            "engine frames went quiet · recovered state from the journal".into(),
                        ));
                    }
                }
            }
        }
    }
}

/// The kinds whose effect arrives through the next snapshot rather than the
/// frame itself. Two families are named here: the transcript's arrival contract
/// (a message, a tool row, a run boundary) and the Session's own state — the
/// checklist written by `todowrite` (`session.state.updated`), the goal beside
/// it, the selected model/agent/account, the title and a revert. A state event
/// used to sit outside this list, so the sidebar kept the snapshot it read when
/// the Session opened and a live checklist rendered as `Todo 0/0`.
fn settles_into_snapshot(kind: &str) -> bool {
    matches!(
        kind,
        "message.committed"
            | "tool.completed"
            | "tool.dispatched"
            | "tool.started"
            | "run.started"
            | "run.finished"
            | "run.usage"
            | "stop_failure"
            | "run.cancel_requested"
            | "input.admitted"
            | "input.promoted"
            | "compaction.started"
            | "compaction.finished"
            | "provider.failed"
            | "approval.requested"
            | "approval.resolved"
            | "question.requested"
            | "question.resolved"
            | "session.state.updated"
            | "session.model.selected"
            | "session.agent.selected"
            | "session.account.selected"
            | "session.renamed"
            | "session.reverted"
            | "session.unreverted"
    )
}

/// What an `instructions_loaded` frame says about a degraded prompt. The engine
/// keeps a Session runnable by skipping instruction files or cutting the agent's
/// own block, and both silently reduce what the model knows: name them once, so
/// a thin answer has a visible cause instead of looking like a model failure.
fn context_degradation_notice(event: &transport::EngineEvent) -> Option<String> {
    if event.kind != "instructions_loaded" {
        return None;
    }
    let sources = event.data.get("sources")?.as_array()?;
    let skipped = sources
        .iter()
        .filter(|source| {
            source.get("status").and_then(Value::as_str) == Some("skipped")
                && matches!(
                    source.get("reason").and_then(Value::as_str),
                    Some("context_budget") | Some("file_too_large")
                )
        })
        .count();
    let truncated: u64 = sources
        .iter()
        .filter_map(|source| source.get("truncated_bytes").and_then(Value::as_u64))
        .sum();
    let mut parts = Vec::new();
    if skipped > 0 {
        parts.push(format!(
            "{skipped} instruction {} skipped",
            if skipped == 1 { "file" } else { "files" }
        ));
    }
    if truncated > 0 {
        parts.push(format!(
            "agent instructions truncated by {:.1} KiB",
            truncated as f64 / 1024.0
        ));
    }
    (!parts.is_empty()).then(|| format!("context budget: {}", parts.join(" · ")))
}

/// What a `config` frame means for the user: the sections that moved, or why
/// the engine refused the reload. A frame with nothing changed says nothing.
fn config_notice(report: &Value) -> Option<String> {
    if let Some(error) = report.get("error").and_then(Value::as_str) {
        return Some(format!("configuration reload failed: {error}"));
    }
    let changed = report.get("changed")?.as_array()?;
    let names = changed.iter().filter_map(Value::as_str).collect::<Vec<_>>();
    if names.is_empty() {
        return None;
    }
    Some(format!("configuration reloaded: {}", names.join(", ")))
}

/// Fetch one archived tool output the context manager elided from a request.
/// The engine answers with an empty window when it cannot resolve the handle;
/// that is reported as a failure, never as empty text.
async fn recall_archived(client: &EngineClient, bus: &Bus, session: &str, handle: &str) {
    let window = match client
        .request(
            "recall",
            json!({ "session_id": session, "tool_use_id": handle }),
        )
        .await
    {
        Ok(window) => window,
        Err(error) => {
            bus.send(AppEvent::RecallFailed(error.to_string()));
            return;
        }
    };
    let text = window.get("text").and_then(Value::as_str);
    let Some(text) = text else {
        bus.send(AppEvent::RecallFailed(format!(
            "no archived output named {handle} in this Session"
        )));
        return;
    };
    bus.send(AppEvent::Recalled {
        handle: handle.to_string(),
        text: text.to_string(),
        total_bytes: window
            .get("total_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        truncated: window
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        next_offset: window.get("next_offset").and_then(Value::as_u64),
    });
}

/// Ask the engine for the Session's background jobs and hand the rows to the
/// dialog. Newest first, as the engine answers.
async fn refresh_jobs(client: &EngineClient, bus: &Bus, session_id: &str) {
    match client
        .request("jobs", json!({ "session_id": session_id }))
        .await
    {
        Ok(value) => {
            let mut rows = parse_job_rows(&value);
            rows.extend(parse_subagent_rows(&value));
            bus.send(AppEvent::Jobs(rows));
        }
        Err(error) => bus.send(AppEvent::ActionFailed(format!("jobs failed: {error}"))),
    }
}

/// Ask the engine for the Session's jobs and hand the rows to the waiting
/// line. Nothing opens: this is the read that keeps a paused Session's state
/// moving on screen, so it stays quiet when it fails.
async fn refresh_job_status(client: &EngineClient, bus: &Bus, session_id: &str) {
    // A read that fails is reported as `None`, not swallowed. Keeping the last
    // rows would leave a finished job drawn as running for as long as the read
    // keeps failing: the waiting clock stops only once every cached row is
    // terminal, and a failed read never refreshes them.
    let rows = match client
        .request("jobs", json!({ "session_id": session_id }))
        .await
    {
        Ok(value) => {
            let mut rows = parse_job_rows(&value);
            rows.extend(parse_subagent_rows(&value));
            Some(rows)
        }
        Err(_) => None,
    };
    bus.send(AppEvent::JobStatus(rows));
}

/// Read the Session's delegated children for the sidebar's subagent block.
///
/// The jobs answer already carries them beside the jobs, so this shares that
/// read instead of asking the engine for a second shape. A failed read leaves
/// the block as it was: it is advisory, and an error line over the operator's
/// conversation would cost more than a stale row.
async fn refresh_subagents(client: &EngineClient, bus: &Bus, session_id: &str) {
    if let Ok(value) = client
        .request("jobs", json!({ "session_id": session_id }))
        .await
    {
        bus.send(AppEvent::Subagents(parse_subagents(&value)));
    }
}

/// The `subagents` side list of a `jobs` answer, as the sidebar reads it.
fn parse_subagents(value: &Value) -> Vec<SubagentRow> {
    value
        .get("subagents")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let id = row.get("id")?.as_str()?.to_string();
                    Some(SubagentRow {
                        id,
                        title: row
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        busy: row.get("status").and_then(Value::as_str) == Some("busy"),
                        started_at_ms: row
                            .get("run")
                            .and_then(|run| run.get("started_at_ms"))
                            .and_then(Value::as_u64),
                        idle_ms: row.get("idle_ms").and_then(Value::as_u64),
                        stalled: row.get("stalled").and_then(Value::as_bool).unwrap_or(false),
                        messages: row
                            .get("message_count")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                        explore: row.get("explore").and_then(Value::as_bool).unwrap_or(false),
                        tokens: row
                            .get("tokens")
                            .and_then(|tokens| tokens.get("total"))
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                        tools: row
                            .get("tools")
                            .and_then(Value::as_array)
                            .map(|tools| {
                                tools
                                    .iter()
                                    .filter_map(|tool| {
                                        Some(SubagentTool {
                                            name: tool.get("name")?.as_str()?.to_string(),
                                            detail: tool
                                                .get("detail")
                                                .and_then(Value::as_str)
                                                .unwrap_or_default()
                                                .to_string(),
                                            state: tool
                                                .get("state")
                                                .and_then(Value::as_str)
                                                .unwrap_or_default()
                                                .to_string(),
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The engine answers a bare array of job rows. A stand-in that serves the
/// whole dialog from one call may instead wrap the array beside a `subagents`
/// side list; both shapes parse, and a missing field is no rows.
fn parse_job_rows(value: &Value) -> Vec<JobRow> {
    let empty = Vec::new();
    let jobs = match value.as_array() {
        Some(jobs) => jobs,
        None => value
            .get("jobs")
            .and_then(Value::as_array)
            .unwrap_or(&empty),
    };
    jobs.iter()
        .filter_map(|row| {
            let id = row.get("job_id")?.as_str()?.to_string();
            let command = row
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default();
            // The tail of what the job has produced: the list answers "what is
            // it saying" without a round trip per row, and the preview still
            // fills the full result in for the selected one.
            let output = row
                .get("output")
                .and_then(Value::as_str)
                .unwrap_or_default();
            Some(JobRow {
                owner: owner_short(row.get("session_id").and_then(Value::as_str)),
                state: row
                    .get("state")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                // The output is what the operator asked to see; a long command
                // must not push it out of the row.
                detail: if output.is_empty() {
                    command.to_string()
                } else {
                    format!("{output} · {command}")
                },
                id,
                command: command.to_string(),
                started_at_ms: row.get("started_at_ms").and_then(Value::as_u64),
                eta_ms: row.get("eta_ms").and_then(Value::as_u64),
                timeout_ms: row.get("timeout_ms").and_then(Value::as_u64),
                last_output_at_ms: row.get("last_output_at_ms").and_then(Value::as_u64),
                subagent: false,
            })
        })
        .collect()
}

/// The Session's subagent runs, taken from the same answer's `subagents`
/// list, which the engine composes from the Session's delegated children.
fn parse_subagent_rows(value: &Value) -> Vec<JobRow> {
    value
        .get("subagents")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let id = row.get("id")?.as_str()?.to_string();
                    Some(JobRow {
                        owner: owner_short(row.get("session_id").and_then(Value::as_str)),
                        state: row
                            .get("status")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        detail: row
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        id,
                        command: String::new(),
                        started_at_ms: None,
                        eta_ms: None,
                        timeout_ms: None,
                        last_output_at_ms: None,
                        subagent: true,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The owner column shows the head of the owning Session's id, not its whole
/// length.
fn owner_short(session_id: Option<&str>) -> String {
    session_id.unwrap_or_default().chars().take(8).collect()
}

/// The single line a jobs row shows for its selected job: the state it reached
/// and what it produced. The engine answers `null` for a job it does not know,
/// and `result` stays null while the job is queued or running.
/// Ask the engine for the Session's scheduled wakeups and cron jobs and hand
/// them to the panel. Each row is `kind:id` so a cancel names the right kind,
/// with the timing the engine reported as its detail.
async fn refresh_schedule(client: &EngineClient, bus: &Bus, session_id: &str) {
    let wakeups = client
        .request("wakeups", json!({ "session_id": session_id }))
        .await;
    let crons = client
        .request("crons", json!({ "session_id": session_id }))
        .await;
    let (wakeups, crons) = match (wakeups, crons) {
        (Ok(wakeups), Ok(crons)) => (wakeups, crons),
        (Err(error), _) => {
            bus.send(AppEvent::ActionFailed(format!("wakeups failed: {error}")));
            return;
        }
        (_, Err(error)) => {
            bus.send(AppEvent::ActionFailed(format!("crons failed: {error}")));
            return;
        }
    };
    bus.send(AppEvent::Schedule(schedule_rows(&wakeups, &crons)));
}

/// Ask the engine for the Session's active wakeups and cron jobs and hand them
/// to the active tasks tray. Quiet on failure, matching `refresh_job_status`.
async fn refresh_schedule_status(client: &EngineClient, bus: &Bus, session_id: &str) {
    let wakeups = client
        .request("wakeups", json!({ "session_id": session_id }))
        .await;
    let crons = client
        .request("crons", json!({ "session_id": session_id }))
        .await;
    let rows = match (wakeups, crons) {
        (Ok(wakeups), Ok(crons)) => Some(parse_schedule_status(&wakeups, &crons)),
        _ => None,
    };
    bus.send(AppEvent::ScheduleStatus(rows));
}

/// Active wakeups and cron jobs for the tray below the composer. Only rows
/// still waiting to fire are kept; terminal rows belong to history, not live
/// tasks.
fn parse_schedule_status(wakeups: &Value, crons: &Value) -> Vec<ScheduleRow> {
    let mut rows = Vec::new();
    for row in wakeups.as_array().into_iter().flatten() {
        let Some(id) = row.get("timer_id").and_then(Value::as_str) else {
            continue;
        };
        let state = row
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("scheduled");
        if !matches!(state, "scheduled" | "pending") {
            continue;
        }
        let due_at_ms = row.get("due_at_ms").and_then(Value::as_u64);
        let delay_secs = row
            .get("input")
            .and_then(|input| input.get("delaySeconds"))
            .and_then(Value::as_u64);
        let created_at_ms = due_at_ms
            .zip(delay_secs)
            .and_then(|(due, secs)| due.checked_sub(secs.saturating_mul(1000)));
        let prompt = row
            .get("input")
            .and_then(|input| input.get("prompt"))
            .and_then(Value::as_str)
            .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|text| !text.is_empty());
        let base = match delay_secs {
            Some(secs) if secs > 0 => {
                format!(
                    "{} timer",
                    crate::pane::duration_ms(secs.saturating_mul(1000))
                )
            }
            _ => format!("timer {id}"),
        };
        let label = match prompt {
            Some(prompt) => format!("{base} · {prompt}"),
            None => base,
        };
        rows.push(ScheduleRow {
            id: id.to_string(),
            kind: "wakeup".into(),
            state: state.to_string(),
            label,
            created_at_ms,
            due_at_ms,
        });
    }
    for row in crons.as_array().into_iter().flatten() {
        let Some(id) = row.get("cron_id").and_then(Value::as_str) else {
            continue;
        };
        let state = row
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("scheduled");
        if !matches!(state, "scheduled" | "pending") {
            continue;
        }
        let expression = row
            .get("cron")
            .or_else(|| row.get("input").and_then(|input| input.get("cron")))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let prompt = row
            .get("input")
            .and_then(|input| input.get("prompt"))
            .and_then(Value::as_str)
            .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|text| !text.is_empty());
        let base = if expression.is_empty() {
            format!("cron {id}")
        } else {
            format!("cron {expression}")
        };
        let label = match prompt {
            Some(prompt) => format!("{base} · {prompt}"),
            None => base,
        };
        rows.push(ScheduleRow {
            id: id.to_string(),
            kind: "cron".into(),
            state: state.to_string(),
            label,
            created_at_ms: None,
            due_at_ms: row.get("next_occurrence_ms").and_then(Value::as_u64),
        });
    }
    rows
}

/// The schedule panel's rows: `kind:id`, the line that names the row, and the
/// detail under it. Kept pure so the fields a row shows are testable without an
/// engine connection: a row says what it is scheduled by, the zone its
/// occurrences were computed in, when it next runs, how often it has fired or
/// been skipped, and — when the engine set one — when it expires.
fn schedule_rows(wakeups: &Value, crons: &Value) -> Vec<(String, String, String)> {
    let mut rows = Vec::new();
    for row in wakeups.as_array().into_iter().flatten() {
        let Some(id) = row.get("timer_id").and_then(Value::as_str) else {
            continue;
        };
        let state = row
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("pending");
        let mut detail = vec![due_in(row.get("due_at_ms").and_then(Value::as_u64))];
        detail.extend(zone(row));
        detail.extend(expiry(row));
        rows.push((
            format!("wakeup:{id}"),
            format!("wakeup {id} · {state}"),
            detail
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
        ));
    }
    for row in crons.as_array().into_iter().flatten() {
        let Some(id) = row.get("cron_id").and_then(Value::as_str) else {
            continue;
        };
        let state = row
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("scheduled");
        let expression = row.get("cron").and_then(Value::as_str).unwrap_or("");
        let fired = row.get("fired_count").and_then(Value::as_u64).unwrap_or(0);
        let skipped = row
            .get("skipped_count")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let next = match row.get("next_occurrence_ms").and_then(Value::as_u64) {
            Some(next) => format!("next {}", due_in(Some(next))),
            None => String::new(),
        };
        let mut detail = vec![expression.to_string()];
        detail.extend(zone(row));
        detail.push(next);
        detail.extend(expiry(row));
        detail.push(format!("{fired} fired · {skipped} skipped"));
        rows.push((
            format!("cron:{id}"),
            format!("cron {id} · {state}"),
            detail
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
        ));
    }
    rows
}

/// The zone the occurrences were computed in. A row scheduled before zones were
/// recorded has none, and the row simply does not claim one.
fn zone(row: &Value) -> Option<String> {
    row.get("timezone")
        .and_then(Value::as_str)
        .filter(|zone| !zone.trim().is_empty())
        .map(str::to_string)
}

/// When the schedule stops existing, when the engine recorded one. It is the
/// other half of "when does this run": a recurring row whose lifetime is over
/// reads as expired rather than as merely idle.
fn expiry(row: &Value) -> Option<String> {
    let at = row.get("expires_at_ms").and_then(Value::as_u64)?;
    Some(format!("expires {}", due_in(Some(at))))
}

/// How far away a scheduled wakeup is, in the same coarse units the rest of the
/// TUI uses for time. A due timer reads as overdue rather than as a negative
/// duration, because it means the engine has not fired it yet.
fn due_in(due_at_ms: Option<u64>) -> String {
    let Some(due_at_ms) = due_at_ms else {
        return String::new();
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0);
    if due_at_ms <= now {
        return "due now".into();
    }
    let seconds = (due_at_ms - now) / 1000;
    match seconds {
        0..=59 => format!("in {seconds}s"),
        60..=3599 => format!("in {}m", seconds / 60),
        3600..=86_399 => format!("in {}h", seconds / 3600),
        _ => format!("in {}d", seconds / 86_400),
    }
}

/// Replace the engine process and reload what only a restart can change.
///
/// The engine builds its model routes and credential sources at startup, from
/// the product shim's plan. A provider key stored while it runs therefore has
/// no route to serve, and the operator's only remaining step used to be
/// restarting miao itself. Restarting just this engine re-runs that plan, and
/// the replay cursor keeps the open Session gapless across the respawn.
async fn reload_provider_routes(connection: &mut Connection, bus: &Bus, open: &mut Option<Opened>) {
    if !connection.restart().await {
        // An in-process engine cannot be respawned, so the routes it built at
        // startup are rebuilt in place: `config_reload` re-derives them from the
        // configuration and the key store, which is what makes the first key of
        // a fresh install reach the picker without restarting miao.
        let client = match connection.connect().await {
            Ok(client) => client,
            Err(error) => {
                bus.send(AppEvent::ActionFailed(format!(
                    "this engine cannot rebuild its routes: {error}; restart miao to load the stored key"
                )));
                return;
            }
        };
        match client.command("config_reload").await {
            Ok(report)
                if !report["unsupported"]
                    .as_array()
                    .is_some_and(|sections| {
                        sections
                            .iter()
                            .any(|section| section.as_str() == Some("models"))
                    }) =>
            {
                republish(client, bus, open).await;
            }
            Ok(_) => bus.send(AppEvent::ActionFailed(
                "this engine cannot rebuild its routes; restart miao to load the stored key".into(),
            )),
            Err(error) => bus.send(AppEvent::ActionFailed(format!(
                "this engine cannot rebuild its routes: {error}; restart miao to load the stored key"
            ))),
        }
        return;
    }
    let client = match connection.connect().await {
        Ok(client) => client,
        Err(error) => {
            bus.send(AppEvent::EngineFailure(format!(
                "engine restart failed: {error}"
            )));
            return;
        }
    };
    republish(client, bus, open).await;
}

/// Re-read what a restarted or reloaded engine now serves.
async fn republish(client: &EngineClient, bus: &Bus, open: &mut Option<Opened>) {
    // The new routes answer both catalogs, and both are worth re-reading even
    // when the answer is unchanged.
    if let Ok(value) = client.command("model_catalog").await {
        bus.send(AppEvent::Accounts(AccountInfo::catalog(&value)));
        bus.send(AppEvent::Models(ModelInfo::catalog(&value)));
    }
    if let Ok(value) = client.command("provider_catalog").await {
        bus.send(AppEvent::ProviderCatalog(value));
    }
    refresh_sessions_later(client, bus);
    if let Some(state) = open.as_mut() {
        project(client, bus, state, false).await;
    }
}

/// Which request for the Session list is the newest. Reads overlap once they
/// have left the request loop, and a slower one can be older than a faster
/// one: only the newest may publish, or a stale list would overwrite a fresh
/// one.
static LIST_REQUESTED: AtomicU64 = AtomicU64::new(0);

/// Read the Session list off the request loop. The catalog is one read of the
/// whole store, seconds while the cache is cold, and the loop serves one
/// request at a time: awaited inline, the list held every prompt, approval and
/// cancel queued behind it. The engine answers it off its own loop as well.
fn refresh_sessions_later(client: &EngineClient, bus: &Bus) {
    let generation = LIST_REQUESTED.fetch_add(1, Ordering::SeqCst) + 1;
    let client = client.clone();
    let bus = bus.clone();
    tokio::spawn(async move {
        if generation == LIST_REQUESTED.load(Ordering::SeqCst) {
            refresh_sessions(&client, &bus, generation).await;
        }
    });
}

/// `generation` is this read's place among the list requests; see
/// [`refresh_sessions_later`].
async fn refresh_sessions(client: &EngineClient, bus: &Bus, generation: u64) {
    // One transaction answers the whole list. Asking for a `snapshot` per
    // Session turned a startup with a hundred Sessions into a hundred request
    // round trips and a few thousand queries before the home list could paint,
    // which is exactly the slow first frame an operator notices.
    //
    // The catalog is a pure read, so a request that times out under
    // concurrent load is retried instead of leaving the landing screen on its
    // spinner for good; a malformed answer is not retried.
    let mut rows = None;
    let mut last_error = None;
    for attempt in 0..4 {
        match client.command("session_catalog").await {
            Ok(Value::Array(found)) => {
                rows = Some(found);
                break;
            }
            Ok(_) => {
                last_error = Some("engine answered session_catalog with a non-array".to_string());
                break;
            }
            Err(error) => {
                last_error = Some(error.to_string());
                if attempt + 1 < 4 {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    }
    if generation != LIST_REQUESTED.load(Ordering::SeqCst) {
        return;
    }
    let Some(rows) = rows else {
        bus.send(AppEvent::EngineFailure(
            last_error.unwrap_or_else(|| "session catalog unavailable".to_string()),
        ));
        return;
    };
    let rows = rows
        .iter()
        .filter_map(SessionSummary::from_snapshot)
        .collect::<Vec<_>>();
    bus.send(AppEvent::Catalog(catalog_rows(rows.clone())));
    bus.send(AppEvent::Sessions(home_rows(rows)));
}

async fn open_session(
    client: &EngineClient,
    bus: &Bus,
    open: &mut Option<Opened>,
    session_id: String,
) {
    if let Some(previous) = open.take() {
        let _ = client.unsubscribe(&previous.id).await;
    }
    let mut state = Opened {
        id: session_id,
        seen: 0,
        live_after: 0,
        displays: HashMap::new(),
        failure: None,
    };
    project(client, bus, &mut state, true).await;
    *open = Some(state);
}

/// Open the Session at its tail. The state anchor comes from a metadata-only
/// snapshot; the transcript comes from one bounded page of the newest
/// messages, and the journal is replayed only across that page. Opening a
/// long Session therefore costs the screenful it shows instead of its whole
/// history; older pages arrive through `Request::LoadOlder`.
async fn project(client: &EngineClient, bus: &Bus, state: &mut Opened, initial: bool) {
    let started = Instant::now();
    let snapshot = match client.snapshot_metadata(&state.id).await {
        Ok(snapshot) => snapshot,
        Err(error) => {
            bus.send(projection_failure(&error, initial));
            return;
        }
    };
    let window = match client
        .history_page(&state.id, None, TRANSCRIPT_WINDOW)
        .await
    {
        Ok(window) => window,
        Err(error) => {
            bus.send(projection_failure(&error, initial));
            return;
        }
    };
    // One projection path serves both: `from_snapshot` reads the compaction
    // cut and the messages, so the page replaces the snapshot's transcript.
    let mut projected = snapshot.clone();
    projected["messages"] = window
        .get("messages")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let mut transcript = Transcript::from_snapshot(&projected);
    transcript.displays = state.displays.clone();
    transcript.failure = state.failure.clone();
    // Replay starts at the window's first message: everything older is off
    // screen, so its events cannot change a row the pane draws.
    let first = window
        .get("messages")
        .and_then(Value::as_array)
        .and_then(|messages| messages.first())
        .and_then(|message| message.get("seq"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    state.seen = first.saturating_sub(1);
    loop {
        let page = client
            .request(
                "events",
                json!({ "session_id": state.id, "after": state.seen }),
            )
            .await;
        let Ok(Value::Array(items)) = page else { break };
        let Some(last) = items
            .last()
            .and_then(|item| item.get("seq"))
            .and_then(Value::as_u64)
        else {
            break;
        };
        for item in &items {
            let kind = item.get("kind").and_then(Value::as_str).unwrap_or_default();
            let seq = item.get("seq").and_then(Value::as_u64).unwrap_or(0);
            transcript.apply_event(seq, kind, item.get("data").unwrap_or(&Value::Null));
        }
        state.seen = state.seen.max(last);
        if items.len() < EVENTS_PAGE {
            break;
        }
    }
    state.displays = transcript.displays.clone();
    state.failure = transcript.failure.clone();
    transcript.push_failure();
    transcript.push_interrupted();
    let cursor = snapshot.get("cursor").and_then(Value::as_u64).unwrap_or(0);
    state.live_after = cursor.max(state.live_after);
    let _ = client.subscribe(&state.id, cursor).await;
    bus.send(AppEvent::HistoryWindow {
        next_before: window.get("next_before").and_then(Value::as_u64),
        has_more: window
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    });
    bus.send(AppEvent::SessionOpened {
        summary: SessionSummary::from_snapshot(&snapshot),
        transcript: Box::new(transcript),
        state: Box::new(SessionState::from_snapshot(&snapshot)),
    });
    let elapsed = started.elapsed();
    if elapsed > SLOW_OPEN {
        bus.send(AppEvent::Notice(format!(
            "opened {} messages from seq {} in {} ms",
            window
                .get("messages")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0),
            first,
            elapsed.as_millis()
        )));
    }
}

/// A read that timed out is not a dead engine. A refresh keeps the projection
/// already on screen; only the first projection of a Session has nothing to
/// show and has to report the failure.
fn projection_failure(error: &transport::TransportError, initial: bool) -> AppEvent {
    if !initial && matches!(error, transport::TransportError::Timeout { .. }) {
        return AppEvent::Notice(format!(
            "state refresh timed out · showing the last projection ({error})"
        ));
    }
    AppEvent::EngineFailure(error.to_string())
}

/// An event the user should hear about if attention is enabled. Approval and
/// question ids deduplicate repeated notifications for one pending request.
fn attention_event(event: &transport::EngineEvent) -> Option<(attention::Kind, Option<String>)> {
    match event.kind.as_str() {
        "approval.requested" => Some((
            attention::Kind::Permission,
            event
                .data
                .get("request_id")
                .and_then(Value::as_str)
                .map(str::to_string),
        )),
        "question.requested" => Some((
            attention::Kind::Question,
            event
                .data
                .get("question_id")
                .and_then(Value::as_str)
                .map(str::to_string),
        )),
        "run.finished" => match event.data.get("reason").and_then(Value::as_str) {
            Some("failed") => Some((attention::Kind::Error, None)),
            Some("interrupted") => None,
            _ => Some((attention::Kind::Done, None)),
        },
        _ => None,
    }
}

/// Session and input ids are only opaque keys to the engine; hex keeps them
/// readable and sorted by creation.
/// Take back the newest input that is still waiting for promotion.
///
/// The inbox pages oldest first, so this walks to the end before choosing the
/// last row. The cancel then decides: only an accepted cancel hands the text
/// back, because an input that was promoted meanwhile is the running turn's
/// history, not a draft.
async fn cancel_last_input(
    client: &EngineClient,
    session_id: &str,
) -> Result<Option<Value>, transport::TransportError> {
    let mut after = None;
    let mut newest: Option<Value> = None;
    loop {
        let page = client
            .pending_inputs(session_id, after, PENDING_INPUT_PAGE)
            .await?;
        let inputs = page
            .get("inputs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let Some(last) = inputs.last() else { break };
        let next = last.get("admitted_seq").and_then(Value::as_u64);
        newest = Some(last.clone());
        let has_more = page
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // A page that cannot advance would loop forever; stop instead.
        if !has_more || next.is_none() || next == after {
            break;
        }
        after = next;
    }
    let Some(newest) = newest else {
        return Ok(None);
    };
    let input_id = newest.get("id").and_then(Value::as_str).unwrap_or_default();
    let receipt = client.cancel_input(session_id, input_id).await?;
    if receipt.get("accepted").and_then(Value::as_bool) != Some(true) {
        return Ok(None);
    }
    Ok(Some(newest))
}

fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!(
        "{prefix}_{nanos:x}{:x}{:x}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Name plus detail from the host's export, the shape every read-only panel
/// uses. Anything else is dropped rather than shown as a broken row.
fn pairs(value: &Value) -> Vec<(String, String, String)> {
    value
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    Some((
                        row.get("name")?.as_str()?.to_string(),
                        row.get("detail")?.as_str().unwrap_or_default().to_string(),
                        row.get("directory")?
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wire name must be the protocol's own: a dotted `usage.hourly` is not
    /// a method, and the engine answered every hourly read with `unknown
    /// method`, which is why the sidebar's strip never showed a figure.
    #[test]
    fn the_hourly_usage_read_names_the_method_the_engine_serves() {
        let request: miao_engine::protocol::Request = serde_json::from_value(serde_json::json!({
            "id": 1,
            "method": USAGE_HOURLY_METHOD,
            "params": { "hours": 24 },
        }))
        .expect("the engine parses this method");
        assert!(matches!(
            request.command,
            miao_engine::protocol::Command::UsageHourly { hours: 24 }
        ));
    }

    /// The strip's mode flip names the method the engine serves: a dotted or
    /// renamed method would answer `unknown method` and leave the strip
    /// stale after a click.
    #[test]
    fn the_auto_approve_flip_names_the_method_the_engine_serves() {
        let request: miao_engine::protocol::Request = serde_json::from_value(serde_json::json!({
            "id": 7,
            "method": AUTO_APPROVE_METHOD,
            "params": { "auto_approve": false },
        }))
        .expect("the engine parses this method");
        assert!(matches!(
            request.command,
            miao_engine::protocol::Command::AutoApprove {
                auto_approve: false
            }
        ));
    }

    fn environment(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: std::collections::HashMap<String, String> = pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        move |name| pairs.get(name).cloned()
    }

    #[test]
    fn an_unrouted_model_is_announced_unless_the_product_supplied_routes() {
        let bare = vec![
            "serve".to_string(),
            "--model".to_string(),
            UNROUTED_MODEL.to_string(),
        ];
        assert_eq!(
            unrouted_notice(&bare, UNROUTED_MODEL, false).as_deref(),
            Some("no model routes: start the product with `miao`, or set MIAO_ENGINE_MODEL_ROUTES_CONFIG")
        );
        // The product's shim replaces the engine's model with the default route,
        // so the placeholder in argv says nothing about this Session.
        assert_eq!(unrouted_notice(&bare, UNROUTED_MODEL, true), None);
        // A native start omits `--model` and lets the engine read the configured
        // one, so there is nothing unrouted to complain about.
        let native = vec!["serve".to_string(), "--db".to_string(), "db".to_string()];
        assert_eq!(unrouted_notice(&native, UNROUTED_MODEL, false), None);
        // A manifest makes the picker usable; the Session just has no model yet.
        let mut routed = bare.clone();
        routed.extend([
            "--model-routes-config".to_string(),
            "/routes.json".to_string(),
        ]);
        assert_eq!(
            unrouted_notice(&routed, UNROUTED_MODEL, false).as_deref(),
            Some("no model selected: choose one with /model")
        );
        assert_eq!(
            unrouted_notice(&routed, "google/gemini-3.8-flash", false),
            None
        );
    }

    #[test]
    fn a_todo_update_settles_into_the_session_view() {
        // The sidebar reads the checklist from the snapshot, so the event that
        // writes it has to mark the view dirty. Without this the panel kept the
        // list it read when the Session opened: a live todo list rendered as
        // "Todo 0/0 no todo list" until something else forced a refresh.
        assert!(settles_into_snapshot("session.state.updated"));
        assert!(settles_into_snapshot("message.committed"));
        assert!(!settles_into_snapshot("progress.delta"));
    }

    #[test]
    fn the_engine_argv_carries_the_configuration_directory() {
        let args = args(
            Path::new("/data/miao.db"),
            Path::new("/work"),
            "openai/gpt-5",
            ConfigSource::Dir(Some(Path::new("/config"))),
            false,
            None,
            environment(&[]),
        );
        assert_eq!(
            args,
            [
                "serve",
                "--db",
                "/data/miao.db",
                "--workspace",
                "/work",
                "--model",
                "openai/gpt-5",
                "--config-dir",
                "/config",
            ]
        );
    }

    #[test]
    fn the_engine_argv_carries_the_configuration_plan_instead_of_a_directory() {
        let argv = args(
            Path::new("/data/miao.db"),
            Path::new("/work"),
            "openai/gpt-5",
            ConfigSource::Plan(r#"[{"dir":"/config"},{"dir":"/work/.miao"}]"#),
            false,
            None,
            environment(&[]),
        );
        assert!(argv.windows(2).any(|pair| pair[0] == "--config-sources"
            && pair[1] == r#"[{"dir":"/config"},{"dir":"/work/.miao"}]"#));
        assert!(!argv.iter().any(|arg| arg == "--config-dir"));
    }

    #[test]
    fn the_agent_option_rides_to_the_engine_as_agent_name() {
        let argv = args(
            Path::new("/data/miao.db"),
            Path::new("/work"),
            "openai/gpt-5",
            ConfigSource::Dir(None),
            false,
            Some("reviewer"),
            environment(&[]),
        );
        assert!(argv.contains(&"--agent-name".to_string()));
        let position = argv.iter().position(|arg| arg == "--agent-name").unwrap();
        assert_eq!(argv[position + 1], "reviewer");
        let without = args(
            Path::new("/data/miao.db"),
            Path::new("/work"),
            "openai/gpt-5",
            ConfigSource::Dir(None),
            false,
            None,
            environment(&[]),
        );
        assert!(!without.contains(&"--agent-name".to_string()));
    }

    #[test]
    fn launcher_prefix_preserves_literal_arguments_and_engine_flags() {
        let args = vec![
            "serve".into(),
            "--db".into(),
            "C:\\profile dir\\engine.db".into(),
        ];
        assert_eq!(launch_args(args.clone(), None).unwrap(), args);
        assert_eq!(launch_args(args.clone(), Some("[]")).unwrap(), args);
        let mut expected = vec!["C:\\source dir\\index.ts".into(), "__engine-shim".into()];
        expected.extend(args.clone());
        assert_eq!(
            launch_args(
                args.clone(),
                Some(r#"["C:\\source dir\\index.ts","__engine-shim"]"#)
            )
            .unwrap(),
            expected
        );
        for invalid in ["{}", "[1]", "not-json", r#"["bad\u0000argument"]"#] {
            assert!(launch_args(args.clone(), Some(invalid)).is_err());
        }
    }

    #[test]
    fn operator_environment_reaches_the_engine_as_flags() {
        let args = args(
            Path::new("/data/miao.db"),
            Path::new("/work"),
            "openai/gpt-5",
            ConfigSource::Dir(None),
            false,
            None,
            environment(&[
                ("MIAO_ENGINE_CREDENTIAL_DB", "/data/miao.db"),
                ("MIAO_ENGINE_CREDENTIAL_ID", "cred_1"),
                ("MIAO_ENGINE_PROVIDER", "openai-chat"),
                ("MIAO_ENGINE_PROMPT_CACHE", "on"),
                ("MIAO_ENGINE_MODEL_ROUTES", "/routes.json"),
                ("MIAO_ENGINE_MODEL_ROUTES_CONFIG", "/explicit.json"),
            ]),
        );
        // `serve` is a lone leading word; every option after it is a pair.
        let pairs: Vec<(&str, &str)> = args[1..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| (pair[0].as_str(), pair[1].as_str()))
            .collect();
        assert!(!pairs.iter().any(|(flag, _)| *flag == "--config-dir"));
        assert!(pairs.contains(&("--credential-db", "/data/miao.db")));
        assert!(pairs.contains(&("--credential-id", "cred_1")));
        assert!(pairs.contains(&("--provider", "openai-chat")));
        assert!(pairs.contains(&("--prompt-cache", "on")));
        assert!(pairs.contains(&("--model-routes-config", "/explicit.json")));
        assert!(!pairs.iter().any(|(flag, _)| *flag == "--model-routes"));
    }

    #[test]
    fn unset_options_never_appear() {
        let args = args(
            Path::new("/data/miao.db"),
            Path::new("/work"),
            "m",
            ConfigSource::Dir(None),
            false,
            None,
            environment(&[]),
        );
        assert_eq!(args.len(), 7);
        assert!(!args.iter().any(|arg| arg == "--credential-db"));
    }
}

#[cfg(test)]
mod context_notice_tests {
    use super::*;

    fn event(kind: &str, sources: Value) -> transport::EngineEvent {
        transport::EngineEvent {
            session_id: "s".into(),
            seq: 1,
            kind: kind.into(),
            data: json!({ "sources": sources }),
            recorded_at_ms: None,
        }
    }

    #[test]
    fn a_degraded_prompt_is_named_with_what_was_lost() {
        let degraded = event(
            "instructions_loaded",
            json!([
                { "label": "AGENTS.md", "status": "loaded" },
                { "label": "nested-1", "status": "skipped", "reason": "context_budget" },
                { "label": "nested-2", "status": "skipped", "reason": "file_too_large" },
                { "type": "agent", "truncated_bytes": 4096 },
            ]),
        );
        assert_eq!(
            context_degradation_notice(&degraded).unwrap(),
            "context budget: 2 instruction files skipped · agent instructions truncated by 4.0 KiB"
        );
        let truncated_only = event(
            "instructions_loaded",
            json!([{ "type": "agent", "truncated_bytes": 512 }]),
        );
        assert_eq!(
            context_degradation_notice(&truncated_only).unwrap(),
            "context budget: agent instructions truncated by 0.5 KiB"
        );
    }

    #[test]
    fn a_clean_assembly_and_other_frames_say_nothing() {
        let clean = event(
            "instructions_loaded",
            json!([
                { "label": "AGENTS.md", "status": "loaded" },
                { "label": "copy", "status": "skipped", "reason": "duplicate_content" },
            ]),
        );
        assert!(context_degradation_notice(&clean).is_none());
        assert!(context_degradation_notice(&event("tool.completed", json!([]))).is_none());
        assert!(context_degradation_notice(&event("instructions_loaded", json!({}))).is_none());
    }
}

#[cfg(test)]
mod schedule_tests {
    use super::*;

    /// The panel's row text is what carries a schedule's operative facts, so it
    /// is asserted directly rather than through a rendered dialog: the zone the
    /// occurrences were computed in, when it next runs, and when it expires.
    #[test]
    fn a_cron_row_states_its_zone_next_run_and_expiry() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_millis() as u64)
            .unwrap_or(0);
        let rows = schedule_rows(
            &json!([]),
            &json!([{
                "cron_id": "c1",
                "state": "scheduled",
                "cron": "*/5 * * * *",
                "timezone": "Asia/Shanghai",
                "next_occurrence_ms": now + 330_000,
                "expires_at_ms": now + 7_300_000,
                "fired_count": 2,
                "skipped_count": 1
            }]),
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "cron:c1");
        assert_eq!(rows[0].1, "cron c1 · scheduled");
        assert_eq!(
            rows[0].2,
            "*/5 * * * * · Asia/Shanghai · next in 5m · expires in 2h · 2 fired · 1 skipped"
        );
    }

    /// A schedule recorded before zones existed, or one without a lifetime,
    /// must not invent either: the row simply omits the part it has no fact for.
    #[test]
    fn a_cron_row_omits_parts_the_engine_did_not_record() {
        let rows = schedule_rows(
            &json!([]),
            &json!([{
                "cron_id": "c2",
                "state": "scheduled",
                "cron": "0 9 * * 1",
                "fired_count": 0,
                "skipped_count": 0
            }]),
        );
        assert_eq!(rows[0].2, "0 9 * * 1 · 0 fired · 0 skipped");
    }

    #[test]
    fn a_wakeup_row_states_its_due_time_and_zone() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_millis() as u64)
            .unwrap_or(0);
        let rows = schedule_rows(
            &json!([{
                "timer_id": "t1",
                "state": "pending",
                "due_at_ms": now + 90_000,
                "timezone": "Europe/Berlin"
            }]),
            &json!([]),
        );
        assert_eq!(rows[0].0, "wakeup:t1");
        assert_eq!(rows[0].2, "in 1m · Europe/Berlin");
    }

    /// A read that timed out is not a dead engine. Treating it as one replaced
    /// a scrolled transcript with the failure line, losing the history the
    /// operator was reading; a refresh now keeps the last projection.
    #[test]
    fn a_timed_out_refresh_keeps_the_last_projection() {
        let timeout = transport::TransportError::Timeout {
            method: "snapshot".into(),
            millis: 60_000,
        };
        match projection_failure(&timeout, false) {
            AppEvent::Notice(message) => {
                assert!(message.contains("last projection"), "{message}");
            }
            _ => panic!("a refresh timeout must not end the transport"),
        }
        // The first projection of a Session has nothing to keep, so it still
        // reports the failure instead of showing an empty pane.
        assert!(matches!(
            projection_failure(&timeout, true),
            AppEvent::EngineFailure(_)
        ));
        // A closed transport really is terminal and must stay one.
        let closed = transport::TransportError::Closed(transport::EngineFailure {
            code: "engine_closed".into(),
            message: "gone".into(),
        });
        assert!(matches!(
            projection_failure(&closed, false),
            AppEvent::EngineFailure(_)
        ));
    }
}

#[cfg(test)]
mod storage_held_tests {
    use super::storage_held;

    /// The store's upgrade refusal is the one start failure that is a wait: the
    /// other miao window holds the store and will let go when it closes.
    #[test]
    fn a_store_held_by_another_process_is_a_wait_not_a_failure() {
        assert!(storage_held(
            "invalid request: cannot upgrade Session storage while another miao process still has it open; \
             close these windows first: pid 69237 (still has this storage open)"
        ));
        assert!(!storage_held(
            "cannot start the engine: --model is required; the separate miao-engine could not start either (program not found)"
        ));
        assert!(!storage_held(
            "cannot start the engine: invalid default model route"
        ));
    }

    #[test]
    fn parse_schedule_status_keeps_active_timers_and_crons_only() {
        let wakeups = serde_json::json!([
            {
                "timer_id": "t1",
                "state": "scheduled",
                "due_at_ms": 1_700_000_090_000u64,
                "input": { "delaySeconds": 90, "prompt": "check build" }
            },
            {
                "timer_id": "t2",
                "state": "fired",
                "due_at_ms": 1_700_000_000_000u64,
                "input": { "delaySeconds": 30, "prompt": "done" }
            }
        ]);
        let crons = serde_json::json!([
            {
                "cron_id": "c1",
                "state": "scheduled",
                "cron": "*/5 * * * *",
                "next_occurrence_ms": 1_700_000_300_000u64,
                "input": { "prompt": "poll ci" }
            },
            {
                "cron_id": "c2",
                "state": "cancelled",
                "cron": "0 * * * *"
            }
        ]);
        let rows = super::parse_schedule_status(&wakeups, &crons);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, "wakeup");
        assert_eq!(rows[0].created_at_ms, Some(1_700_000_000_000));
        assert!(rows[0].label.contains("1m 30s timer"), "{}", rows[0].label);
        assert!(rows[0].label.contains("check build"), "{}", rows[0].label);
        assert_eq!(rows[1].kind, "cron");
        assert!(rows[1].label.contains("*/5 * * * *"), "{}", rows[1].label);
        assert!(rows[1].label.contains("poll ci"), "{}", rows[1].label);
    }
}
