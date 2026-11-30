//! Read-only projection of what the engine already owns.
//!
//! The home list and the transcript are views over two engine answers:
//! `snapshot` (metadata-only for list rows, full for one Session) and the
//! committed event stream (`tool.completed` carries the display diff). Nothing
//! here decides Session state; an unknown field is ignored so a protocol that
//! only grew stays readable.

use std::collections::HashMap;

use serde_json::Value;

/// One home-list row, projected from a `metadata_only` snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub id: String,
    pub title: Option<String>,
    pub parent_id: Option<String>,
    pub updated_at_ms: Option<u64>,
    pub archived_at_ms: Option<u64>,
    /// When the operator pinned this Session. The engine owns the timestamp so
    /// every client sorts the same shared catalog the same way.
    pub pinned_at_ms: Option<u64>,
    pub directory: Option<String>,
    /// The Session's explicit model pin. `None` means the engine's default.
    pub model: Option<ModelPin>,
    /// The account every turn of this Session runs on, when one is pinned.
    pub credential_id: Option<String>,
    /// The engine's bounded "what this conversation last said", for the list
    /// preview. `None` when the Session has no readable text yet.
    pub preview: Option<String>,
    /// The run still going in this Session, straight from the catalog. `Some`
    /// is the one-screen agent view's "this row is alive" marker.
    pub active_run: Option<String>,
    /// Todo entries that are neither completed nor cancelled. `None` when the
    /// catalog ran before this field existed.
    pub todos_open: Option<u64>,
    /// The engine's peer-facing task observation: unfinished, parked,
    /// completed, or unknown. `None` when the catalog ran before this field.
    pub task: Option<String>,
    /// Whether the Session's goal is still armed.
    pub goal_armed: Option<bool>,
}

/// The model a Session is pinned to, kept in the parts the engine reports
/// instead of one pre-joined string: a route id names the provider that serves
/// the model, and a client holding the catalog can name the provider and the
/// account behind it. Folding the parts early lost both, which is why a row
/// read `Claude-Opus-4.5` and never said who answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPin {
    pub protocol: String,
    pub model: String,
    pub route_id: Option<String>,
    pub variant: Option<String>,
}

impl ModelPin {
    /// The pin as one string: the route when the catalog names one, otherwise
    /// `model · protocol`, with the variant appended. Selections are matched by
    /// this, and a client that knows no catalog still has something to print.
    pub fn label(&self) -> String {
        let head = match &self.route_id {
            Some(route_id) => route_id.clone(),
            None => format!("{} · {}", self.model, self.protocol),
        };
        match &self.variant {
            Some(variant) => format!("{head} · {variant}"),
            None => head,
        }
    }
}

impl SessionSummary {
    pub fn from_snapshot(snapshot: &Value) -> Option<Self> {
        let id = snapshot.get("session_id")?.as_str()?.to_string();
        let selection = snapshot.get("model_selection");
        let model = selection.and_then(|selection| {
            Some(ModelPin {
                protocol: selection
                    .get("protocol")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                model: selection.get("model")?.as_str()?.to_string(),
                route_id: selection
                    .get("route_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                variant: selection
                    .get("variant")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        });
        Some(Self {
            id,
            title: text(snapshot.get("title")),
            parent_id: text(snapshot.get("parent_session_id")),
            updated_at_ms: snapshot.get("updated_at_ms").and_then(Value::as_u64),
            archived_at_ms: snapshot.get("archived_at_ms").and_then(Value::as_u64),
            pinned_at_ms: snapshot.get("pinned_at_ms").and_then(Value::as_u64),
            // The engine snapshot carries the workspace root as a string.
            directory: snapshot
                .get("location")
                .and_then(Value::as_str)
                .map(str::to_string),
            model,
            credential_id: snapshot
                .get("account_selection")
                .and_then(|selection| selection.get("credential_id"))
                .and_then(Value::as_str)
                .map(str::to_string),
            preview: snapshot
                .get("preview")
                .and_then(|preview| preview.get("text"))
                .and_then(Value::as_str)
                .map(str::to_string),
            active_run: snapshot
                .get("active_run")
                .and_then(Value::as_str)
                .map(str::to_string),
            todos_open: snapshot.get("todos_open").and_then(Value::as_u64),
            task: snapshot
                .get("task")
                .and_then(Value::as_str)
                .map(str::to_string),
            goal_armed: snapshot.get("goal_armed").and_then(Value::as_bool),
        })
    }

    /// What the list shows for a Session with no title yet.
    pub fn label(&self) -> &str {
        self.title.as_deref().unwrap_or("untitled")
    }
}

/// Only root, unarchived Sessions, pinned first and then most recently updated.
/// The engine answers `sessions` in id order, which is stable but not what a
/// picker needs.
pub fn home_rows(mut rows: Vec<SessionSummary>) -> Vec<SessionSummary> {
    rows.retain(|row| row.parent_id.is_none() && row.archived_at_ms.is_none());
    sort_rows(&mut rows);
    rows
}

/// Root Sessions including archived ones, for the Session dialog. Archived
/// Sessions stay reachable so they can be opened again or un-archived.
pub fn catalog_rows(mut rows: Vec<SessionSummary>) -> Vec<SessionSummary> {
    rows.retain(|row| row.parent_id.is_none());
    sort_rows(&mut rows);
    rows
}

fn sort_rows(rows: &mut [SessionSummary]) {
    // A pin is an explicit list preference, so it outranks recency even for a
    // Session that has not been touched in days; within each group the most
    // recently updated Session comes first.
    rows.sort_by(|a, b| {
        a.pinned_at_ms
            .is_none()
            .cmp(&b.pinned_at_ms.is_none())
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// One blocking approval the engine is waiting on.
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalView {
    pub request_id: String,
    pub tool: String,
    pub resource: String,
    pub input: Value,
    pub input_hash: String,
    pub policy_revision: String,
    pub matcher: Option<Value>,
    pub expires_at_ms: Option<u64>,
    /// The deterministic reviewer's reading of this ask. Present on every ask;
    /// `None` only for a request the engine recorded before the reviewer
    /// existed, which must not read as "safe".
    pub review: Option<ApprovalReview>,
}

/// What the engine's reviewer concluded, in the words the panel paints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalReview {
    /// `safe` or `unknown`.
    pub verdict: String,
    /// Why — the operation class the classifier settled on.
    pub reason: String,
}

impl ApprovalView {
    pub fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            request_id: value.get("request_id")?.as_str()?.to_string(),
            tool: value.get("tool")?.as_str()?.to_string(),
            resource: value
                .get("resource")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            input: value.get("input").cloned().unwrap_or(Value::Null),
            input_hash: value.get("input_hash")?.as_str()?.to_string(),
            policy_revision: value.get("policy_revision")?.as_str()?.to_string(),
            matcher: value.get("matcher").cloned(),
            expires_at_ms: value.get("expires_at_ms").and_then(Value::as_u64),
            review: value.get("review").and_then(|review| {
                Some(ApprovalReview {
                    verdict: review.get("verdict")?.as_str()?.to_string(),
                    reason: review.get("reason")?.as_str()?.to_string(),
                })
            }),
        })
    }

    /// The exact response the engine binds to this request.
    pub fn response(&self, decision: &str) -> Value {
        let mut response = serde_json::json!({
            "request_id": self.request_id,
            "input_hash": self.input_hash,
            "policy_revision": self.policy_revision,
            "decision": decision,
        });
        if let Some(matcher) = &self.matcher {
            response["matcher"] = matcher.clone();
        }
        response
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionItem {
    pub question: String,
    pub header: String,
    pub options: Vec<Choice>,
    pub multi_select: bool,
    /// The tool allows a typed answer (default true, as the question tool
    /// documents). The Rust panel offers it as one extra row on single-select
    /// questions.
    pub custom: bool,
}

/// One pending `question` tool call, projected from `snapshot.questions`.
#[derive(Debug, Clone, PartialEq)]
pub struct QuestionView {
    pub question_id: String,
    pub input_hash: String,
    pub questions: Vec<QuestionItem>,
    /// When the engine stops accepting an answer.
    ///
    /// The engine enforces this itself: past the deadline `answer_question`
    /// and `reject_question` resolve the question as `expired` and refuse.
    /// Without the deadline here the panel outlived the question it asked —
    /// a blocking panel whose only two outcomes both failed with
    /// "question is already resolved", which reads as a frozen TUI.
    pub expires_at_ms: Option<u64>,
}

impl QuestionView {
    pub fn from_value(value: &Value) -> Option<Self> {
        let input = value.get("input")?;
        let questions = input
            .get("questions")?
            .as_array()?
            .iter()
            .filter_map(|item| {
                Some(QuestionItem {
                    question: item.get("question")?.as_str()?.to_string(),
                    header: item
                        .get("header")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    options: item
                        .get("options")?
                        .as_array()?
                        .iter()
                        .filter_map(|option| {
                            Some(Choice {
                                label: option.get("label")?.as_str()?.to_string(),
                                description: option
                                    .get("description")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_string(),
                            })
                        })
                        .collect(),
                    custom: item.get("custom").and_then(Value::as_bool).unwrap_or(true),
                    multi_select: item
                        .get("multiSelect")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                })
            })
            .collect::<Vec<_>>();
        if questions.is_empty() {
            return None;
        }
        Some(Self {
            question_id: value.get("question_id")?.as_str()?.to_string(),
            input_hash: value.get("input_hash")?.as_str()?.to_string(),
            questions,
            expires_at_ms: value.get("expires_at_ms").and_then(Value::as_u64),
        })
    }

    pub fn answer(&self, answers: Vec<Vec<String>>) -> Value {
        serde_json::json!({
            "question_id": self.question_id,
            "input_hash": self.input_hash,
            "answers": answers,
        })
    }

    pub fn rejection(&self) -> Value {
        serde_json::json!({
            "question_id": self.question_id,
            "input_hash": self.input_hash,
        })
    }
}

/// One todo row projected from the engine's Session state: the sidebar shows
/// the same list the model owns, never a TUI-side copy.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TodoView {
    pub content: String,
    pub status: String,
}

/// The Session's persistent Goal, which the engine keeps apart from the todo
/// list: the checklist says what this turn is doing, the Goal says why the
/// Session exists and what would prove it finished. The engine refuses `done`
/// and `blocked` without evidence, so this view never invents one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalView {
    pub objective: String,
    pub status: String,
    pub budget: Option<String>,
    pub evidence: Option<String>,
}

impl GoalView {
    fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            objective: value.get("objective")?.as_str()?.to_string(),
            status: value.get("status")?.as_str()?.to_string(),
            budget: value
                .get("budget")
                .and_then(Value::as_str)
                .map(str::to_string),
            evidence: value
                .get("evidence")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }
}

/// The pending plan: how the Session means to get there, kept in its own
/// durable row apart from the checklist. `status` is the engine's word for
/// whether it is a draft, transcribed into the checklist, or retired.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanView {
    pub summary: String,
    pub status: String,
    /// How many steps the plan declares. The steps themselves live in the
    /// checklist, so the row counts them instead of repeating them.
    pub steps: usize,
}

impl PlanView {
    fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            summary: value.get("summary")?.as_str()?.to_string(),
            status: value.get("status")?.as_str()?.to_string(),
            steps: value
                .get("steps")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0),
        })
    }
}

/// What the Session is doing and what it is waiting on, re-read from every
/// snapshot. Action state (which option is highlighted) stays in the UI.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionState {
    pub todos: Vec<TodoView>,
    /// The engine's own `state.todos` projection, untouched. Continuation reads
    /// this exact shape, so the composer asks the engine's readiness rule
    /// rather than re-deriving it from the display rows above.
    pub todos_state: Value,
    /// The durable Goal, separate from the checklist. `None` when the Session
    /// never recorded one.
    pub goal: Option<GoalView>,
    /// The pending plan, also separate from the checklist. `None` when the
    /// Session never drafted one, or when the last one was retired.
    pub plan: Option<PlanView>,
    pub active_run: Option<String>,
    pub pending: usize,
    /// What the operator typed that the engine still holds un-promoted, in
    /// admission order. The snapshot caps each preview at 200 characters; a
    /// longer prompt keeps its ellipsis. Without this the submitted text is
    /// invisible for as long as a busy turn holds it in the queue.
    pub pending_prompts: Vec<String>,
    /// The id under which each `pending_prompts` entry was admitted. The
    /// composer echoes a prompt before the engine has it, and matches its echo
    /// against these ids so one prompt is never on screen twice.
    pub pending_input_ids: Vec<String>,
    /// The journal cursor this snapshot was built at. An input admitted at or
    /// below it is already reflected in `pending`, so an echo missing from that
    /// list was promoted before the snapshot.
    pub cursor: u64,
    pub approvals: Vec<ApprovalView>,
    pub questions: Vec<QuestionView>,
    /// Messages a redo would restore. The engine keeps reverted rows in its
    /// ledger, so this count is the durable answer to "can I redo?".
    pub reverted: usize,
}

impl SessionState {
    pub fn from_snapshot(snapshot: &Value) -> Self {
        let todos = snapshot
            .get("state")
            .and_then(|state| state.get("todos"))
            .and_then(|todos| todos.get("value"))
            .and_then(|value| value.get("todos"))
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        Some(TodoView {
                            content: item.get("content")?.as_str()?.to_string(),
                            status: item.get("status")?.as_str()?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            todos,
            todos_state: snapshot.get("state").cloned().unwrap_or(Value::Null),
            goal: snapshot
                .get("state")
                .and_then(|state| state.get("goal"))
                .and_then(|goal| goal.get("value"))
                .filter(|value| !value.is_null())
                .and_then(GoalView::from_value),
            plan: snapshot
                .get("state")
                .and_then(|state| state.get("plan"))
                .and_then(|plan| plan.get("value"))
                .filter(|value| !value.is_null())
                .and_then(PlanView::from_value),
            active_run: snapshot
                .get("active_run")
                .and_then(Value::as_str)
                .map(str::to_string),
            pending: snapshot
                .get("pending")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0),
            pending_prompts: snapshot
                .get("pending")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let preview = item.get("preview")?.as_str()?;
                            let suffix =
                                if item.get("truncated").and_then(Value::as_bool) == Some(true) {
                                    "…"
                                } else {
                                    ""
                                };
                            Some(format!("{preview}{suffix}"))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            pending_input_ids: snapshot
                .get("pending")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            item.get("input_id")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                        })
                        .collect()
                })
                .unwrap_or_default(),
            cursor: snapshot.get("cursor").and_then(Value::as_u64).unwrap_or(0),
            approvals: snapshot
                .get("approvals")
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(ApprovalView::from_value).collect())
                .unwrap_or_default(),
            questions: snapshot
                .get("questions")
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(QuestionView::from_value).collect())
                .unwrap_or_default(),
            reverted: snapshot
                .get("reverted_count")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize,
        }
    }
}

/// What a revert at one boundary would change, projected from the engine's
/// `revert_preview`. The engine decides every path; the TUI only says what it
/// was told and asks before touching the workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RevertPlan {
    /// False when the boundary has no recorded file state. The revert is then
    /// history-only, which the engine still performs.
    pub available: bool,
    /// Why a file plan is missing, as the engine names it.
    pub reason: String,
    pub restore: Vec<String>,
    pub remove: Vec<String>,
    /// Paths whose disk content differs from what the Session last recorded.
    /// Restoring them overwrites an edit this Session did not make.
    pub conflicts: Vec<String>,
}

impl RevertPlan {
    pub fn from_value(value: &Value) -> Self {
        let available = value
            .get("available")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let paths = |field: &str| {
            value
                .get(field)
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        Self {
            available,
            reason: value
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            restore: paths("restore"),
            remove: paths("remove"),
            conflicts: value
                .get("conflicts")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let path = item.get("path")?.as_str()?;
                            let disk = item
                                .get("disk")
                                .and_then(Value::as_str)
                                .unwrap_or("modified");
                            Some(format!("{path} ({disk})"))
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// One sentence for the confirm dialog. The dialog renders a single
    /// wrapped line, so this stays a paragraph rather than a list. `history`
    /// says whether the transcript is rewound as well: a code-only revert must
    /// never claim the conversation leaves.
    pub fn summary(&self, history: bool) -> String {
        let head = match history {
            true => "Revert to this message: it and everything after it leave the transcript.",
            false => {
                "Revert this Session's file changes to this boundary: the transcript stays as it is."
            }
        };
        if !self.available {
            return format!(
                "{head} The Session recorded no file changes at this boundary, so the workspace stays as it is. Shell commands and other side effects cannot be undone."
            );
        }
        let mut text = format!(
            "{head} Restore {} file(s), remove {}.",
            self.restore.len(),
            self.remove.len()
        );
        if !self.conflicts.is_empty() {
            text.push_str(&format!(
                " {} path(s) changed outside this Session will be overwritten: {}.",
                self.conflicts.len(),
                listed(&self.conflicts)
            ));
        }
        text.push_str(" Shell commands and other side effects cannot be undone.");
        text
    }

    /// Whether the staged revert should restore files. The engine refuses a
    /// file revert at a boundary that has no file record.
    pub fn files(&self) -> bool {
        self.available
    }
}

/// At most three names, so one outside edit does not push the rest of the
/// message out of the dialog.
fn listed(paths: &[String]) -> String {
    let shown = paths.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    match paths.len() {
        0..=3 => shown,
        _ => format!("{shown}, and {} more", paths.len() - 3),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolPart {
    pub id: String,
    pub name: String,
    pub input: Value,
    /// The tool result arrives as a separate `role:"user"` message and is
    /// joined here by `tool_use_id`.
    pub output: Option<String>,
    pub failed: bool,
    /// The turn this call belonged to has ended without a result ever arriving
    /// (an interrupted turn, or a call the engine closed bare). Kept apart from
    /// `failed`, which is a result the engine marked as an error: a row with
    /// neither a result nor this flag is genuinely still running.
    pub unreturned: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reasoning {
    pub text: String,
    /// Provider timestamps for the part, in epoch milliseconds. The gap is the
    /// "Thought for Xs" the TS header prints; a part that never closed (an
    /// interrupted turn, or history written before timestamps) has neither.
    pub created_ms: Option<u64>,
    pub completed_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    Reasoning(Reasoning),
    Tool(ToolPart),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    User {
        text: String,
        /// The message's sequence, which is the revert boundary that removes it
        /// and everything after it.
        seq: u64,
    },
    Assistant {
        agent: Option<String>,
        model: Option<String>,
        parts: Vec<Part>,
    },
    /// Context an engine injected into the Session's history: compaction
    /// notes, a paused autonomous loop, a reminder. It reaches the provider as
    /// a user message (`session_synthetic` wraps it so the model can attribute
    /// it), but the operator never typed it, so the transcript must not paint
    /// it behind a prompt marker.
    Context {
        /// Which producer injected it, e.g. `engine`.
        source: String,
        text: String,
    },
    /// A summarizing compaction replaced the turns above with a summary. The
    /// old turns stay on screen (they are what the operator read), and this
    /// marks where the provider prefix now starts, so a shrunken context reads
    /// as a fact rather than as a conversation that lost its history.
    Compacted {
        /// Characters of summary the model now works from.
        summary_chars: usize,
    },
    /// A drain that ended in failure. A failed turn commits no assistant
    /// message, so the snapshot cannot project this: it comes from the
    /// `stop_failure` event and is carried across refreshes like `displays`.
    Error { message: String },
    /// A drain that was stopped rather than finished. The transcript used to
    /// end at the last tool output with nothing saying the turn had been cut
    /// short, which reads as a crash or a hang; this row names the stop and the
    /// origin the engine recorded for it.
    Interrupted { by: Option<String> },
}

/// Why a run was stopped, as far as the engine recorded it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Interrupted {
    /// The origin the engine wrote with the cancel request: `operator`,
    /// `take_back`, `shutdown`, … `None` when the journal predates it.
    pub by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayFile {
    pub path: String,
    pub action: String,
    pub patch: String,
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Transcript {
    pub entries: Vec<Entry>,
    /// Display diffs by tool-call id. They live on the committed event, not in
    /// the message content the snapshot projects.
    pub displays: HashMap<String, Vec<DisplayFile>>,
    /// Terminal failure of the newest run, with the event's sequence. Also
    /// event-only: `push_failure` turns it into an entry.
    pub failure: Option<(u64, String)>,
    /// Sequence of the newest projected message. Messages and events share one
    /// sequence, so it says whether a failure still trails the conversation.
    pub tail_seq: u64,
    /// Sequence of the newest projected assistant message, `0` when the
    /// projection carries none.
    ///
    /// A streamed draft retires against this sequence rather than against the
    /// number of assistant entries: a projection is a sliding window, so one
    /// commit can push an older entry off its front and leave the count
    /// unchanged — which kept a completed turn painted beside the draft it had
    /// just replaced. A sequence only grows as messages commit.
    pub last_assistant_seq: u64,
    /// The last classified loop stop, with the sequence that reported it.
    ///
    /// The engine ends a drain for a reason — a blocked item, a list that did
    /// not move, a goal still open — and records `loop.stopped`. Without this
    /// the screen showed a quiet idle Session and the operator had to guess why
    /// nothing moved, which is the "it stopped and I cannot tell why" report.
    pub paused: Option<(u64, String)>,
    /// The last run that an interrupt ended, with the sequence that reported
    /// it. Event-only, like `failure`: `push_interrupted` turns it into a tail
    /// entry, so it shows while it is the newest thing that happened.
    pub interrupted: Option<(u64, Interrupted)>,
    /// Why the newest run was cancelled, from `run.cancel_requested`: the run
    /// id the request named and the engine's origin (`operator`, `shutdown`,
    /// `take_back`, …). A local cancel used to leave no trace at all.
    pub cancel_request: Option<(String, String)>,
}

impl Transcript {
    /// The entries of one older page, built through the same path as a
    /// snapshot's messages so a page and a projection render identically.
    pub fn page(page: &Value) -> Self {
        let mut transcript = Self::default();
        for message in page
            .get("messages")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            transcript.push_message(message);
        }
        transcript
    }

    /// Put a page of older entries in front of what is on screen. Display
    /// diffs travel per tool call, so an older page keeps the ones it brought
    /// and never displaces a newer one.
    pub fn prepend(&mut self, older: &Transcript) {
        if older.entries.is_empty() {
            return;
        }
        let mut entries = older.entries.clone();
        entries.append(&mut self.entries);
        self.entries = entries;
        for (call, files) in &older.displays {
            self.displays
                .entry(call.clone())
                .or_insert_with(|| files.clone());
        }
    }

    /// Close every tool call that will never get a result. Called when the run
    /// that owned them is over: the row's state is inferred from the result
    /// alone, so an unanswered call otherwise kept the running glyph forever.
    pub fn settle_unreturned(&mut self) {
        for entry in &mut self.entries {
            let Entry::Assistant { parts, .. } = entry else {
                continue;
            };
            for part in parts {
                let Part::Tool(tool) = part else { continue };
                if tool.output.is_none() {
                    tool.unreturned = true;
                }
            }
        }
    }
}

impl Transcript {
    pub fn from_snapshot(snapshot: &Value) -> Self {
        let mut transcript = Transcript::default();
        // An empty summary is the operator's explicit clear: the engine keeps the
        // rows for audit but the provider prefix starts after that checkpoint, so
        // the pane starts there too. Without the cut every re-projection — a
        // transport resync, a quiet-frames recovery — rebuilt the whole
        // conversation and the cleared turns came back. A summarising compaction
        // carries text and keeps the transcript as it was.
        let cut = snapshot
            .get("selection")
            .filter(|selection| selection.get("summary").and_then(Value::as_str) == Some(""))
            .and_then(|selection| selection.get("through_seq"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        transcript.tail_seq = cut;
        // A summarizing compaction keeps every turn on screen, so the transcript
        // has to say where the provider prefix now starts: without the marker a
        // compacted Session simply looked as though it had lost its history.
        let summarized = snapshot
            .get("selection")
            .filter(|selection| {
                selection
                    .get("summary")
                    .and_then(Value::as_str)
                    .is_some_and(|summary| !summary.is_empty())
            })
            .and_then(|selection| {
                let through = selection.get("through_seq").and_then(Value::as_u64)?;
                let chars = selection
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(|summary| summary.chars().count())
                    .unwrap_or(0);
                Some((through, chars))
            });
        let Some(messages) = snapshot.get("messages").and_then(Value::as_array) else {
            return transcript;
        };
        let mut marked = summarized.is_none();
        for message in messages {
            // Only a message that carries a sequence can be on the cleared side
            // of the cut; a projection without one is never dropped.
            if message
                .get("seq")
                .and_then(Value::as_u64)
                .is_some_and(|seq| seq <= cut)
            {
                continue;
            }
            if !marked
                && summarized.is_some_and(|(through, _)| {
                    message
                        .get("seq")
                        .and_then(Value::as_u64)
                        .is_some_and(|seq| seq > through)
                })
            {
                transcript.entries.push(Entry::Compacted {
                    summary_chars: summarized.map(|(_, chars)| chars).unwrap_or(0),
                });
                marked = true;
            }
            transcript.push_message(message);
        }
        if !marked {
            transcript.entries.push(Entry::Compacted {
                summary_chars: summarized.map(|(_, chars)| chars).unwrap_or(0),
            });
        }
        transcript
    }

    fn push_message(&mut self, message: &Value) {
        let seq = message.get("seq").and_then(Value::as_u64).unwrap_or(0);
        self.tail_seq = self.tail_seq.max(seq);
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let blocks = message
            .get("content")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        match role {
            "user" => self.push_user(message, blocks),
            "assistant" => {
                // Recorded even when the message projects no entry (a reasoning-
                // only turn): the draft it replaces still has to retire, and
                // the projection that carries it is the only proof it committed.
                self.last_assistant_seq = self.last_assistant_seq.max(seq);
                self.push_assistant(message, blocks);
            }
            _ => {}
        }
    }

    fn push_user(&mut self, message: &Value, blocks: &[Value]) {
        let content = message.get("content");
        let text = content
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                let joined = blocks
                    .iter()
                    .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|block| block.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n");
                (!joined.is_empty()).then_some(joined)
            });
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            let seq = message.get("seq").and_then(Value::as_u64).unwrap_or(0);
            match Self::injected_context(&text) {
                Some((source, body)) => self.entries.push(Entry::Context { source, text: body }),
                None => self.entries.push(Entry::User { text, seq }),
            }
        }
        for block in blocks {
            if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            let Some(id) = block.get("tool_use_id").and_then(Value::as_str) else {
                continue;
            };
            let output = match block.get("content") {
                Some(Value::String(text)) => text.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            };
            let failed = block
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            self.attach_result(id, output, failed);
        }
    }

    /// Split the wrapper `session_synthetic` writes for the provider.
    ///
    /// The engine stores injected context as an ordinary user message so the
    /// model sees it with its attribution, which leaves this as the one place
    /// that can tell it apart from something the operator typed.
    fn injected_context(text: &str) -> Option<(String, String)> {
        let rest = text.strip_prefix("<injected-context source=")?;
        let (source, rest) = rest.split_once('>')?;
        let body = rest.strip_suffix("</injected-context>")?;
        let source = serde_json::from_str::<String>(source).ok()?;
        Some((source, body.trim_matches('\n').to_string()))
    }

    fn attach_result(&mut self, id: &str, output: String, failed: bool) {
        for entry in self.entries.iter_mut().rev() {
            let Entry::Assistant { parts, .. } = entry else {
                continue;
            };
            for part in parts.iter_mut().rev() {
                let Part::Tool(tool) = part else { continue };
                if tool.id != id {
                    continue;
                }
                tool.output = Some(output);
                tool.failed = failed;
                return;
            }
        }
    }

    fn push_assistant(&mut self, message: &Value, blocks: &[Value]) {
        let identity = message.get("identity");
        let agent = identity
            .and_then(|identity| identity.get("agent"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let model = identity
            .and_then(|identity| identity.get("provider"))
            .and_then(|provider| provider.get("model"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut parts = Vec::new();
        if let Some(text) = message.get("content").and_then(Value::as_str) {
            parts.push(Part::Text(text.to_string()));
        }
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        parts.push(Part::Text(text.to_string()));
                    }
                }
                Some("reasoning") => {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        let time = block.get("time");
                        parts.push(Part::Reasoning(Reasoning {
                            text: text.to_string(),
                            created_ms: time
                                .and_then(|time| time.get("created"))
                                .and_then(Value::as_u64),
                            completed_ms: time
                                .and_then(|time| time.get("completed"))
                                .and_then(Value::as_u64),
                        }));
                    }
                }
                Some("tool_use") => {
                    let Some(name) = block.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    parts.push(Part::Tool(ToolPart {
                        id: block
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        name: name.to_string(),
                        input: block.get("input").cloned().unwrap_or(Value::Null),
                        output: None,
                        failed: false,
                        unreturned: false,
                    }));
                }
                _ => {}
            }
        }
        if !parts.is_empty() {
            self.entries.push(Entry::Assistant {
                agent,
                model,
                parts,
            });
        }
    }

    /// Fold one committed event into the view. Message content is re-read from
    /// a snapshot, which is the engine's own projection and cannot drift from
    /// the journal; only the display diff and the terminal failure live on
    /// events alone, so both are carried here.
    /// Forget a classified stop. A pause is a state, not a message: it says
    /// what the loop is waiting on right now, and it ends the moment the loop
    /// re-arms or the next drain starts.
    fn clear_pause(&mut self) {
        self.paused = None;
    }

    pub fn apply_event(&mut self, seq: u64, kind: &str, data: &Value) {
        match kind {
            "stop_failure" => self.failure = failure_of(seq, data),
            // A later drain that ended any other way supersedes the failure.
            "stop" => self.failure = None,
            "tool.completed" => self.push_display(data),
            // The engine records who asked for a stop before it cancels the
            // run. Keeping it keyed by run id means a late request cannot
            // explain a different run's finish.
            "run.cancel_requested" => {
                if let (Some(run), Some(reason)) = (
                    data.get("run_id").and_then(Value::as_str),
                    data.get("reason").and_then(Value::as_str),
                ) {
                    self.cancel_request = Some((run.to_string(), reason.to_string()));
                    // On a contended store the finish can be written before the
                    // origin that explains it. The interruption is still the
                    // same run, so name it now that the origin arrived instead
                    // of leaving a generic row behind.
                    if let Some((_, interruption)) = self.interrupted.as_mut() {
                        if interruption.by.is_none() {
                            interruption.by = Some(reason.to_string());
                        }
                    }
                }
            }
            "run.finished" if interrupted(data) => {
                let run = data.get("run_id").and_then(Value::as_str);
                let by = self
                    .cancel_request
                    .as_ref()
                    .filter(|(id, _)| run.is_none_or(|run| id == run))
                    .map(|(_, reason)| reason.clone());
                self.interrupted = Some((seq, Interrupted { by }));
            }
            // A classified stop is a status fact, not a message: the engine
            // already persists the full notice as an injected-context message,
            // so this only records what the loop is waiting on. It is painted
            // beside the composer, not in the transcript: a row there would be
            // re-synthesized at every drain end and read as a message that
            // never clears while a background job is still running.
            "loop.stopped" if self.paused.as_ref().is_none_or(|(at, _)| *at < seq) => {
                let reason = data["reason"].as_str().unwrap_or("stopped");
                let text = match data["item"].as_str() {
                    Some(item) => format!("{reason} · {item}"),
                    None => reason.to_string(),
                };
                self.paused = Some((seq, text));
            }
            // The state ended: the loop re-armed itself, or the next drain
            // started. The engine's own notice stays in the history.
            "loop.continuation" | "loop.armed" => self.clear_pause(),
            // A newer run means the last stop no longer describes what the
            // screen is doing; the row it painted belongs to the turn before.
            "run.started" => {
                self.clear_pause();
                if self.interrupted.as_ref().is_some_and(|(at, _)| *at < seq) {
                    self.interrupted = None;
                }
            }
            // A message committed after the stop means the operator (or the
            // engine) moved past that turn; its notice no longer describes the
            // tail. The row is dropped for the same reason `push_failure`
            // stops painting a failure once history continues.
            "message.committed" if self.interrupted.as_ref().is_some_and(|(at, _)| *at < seq) => {
                self.interrupted = None;
            }
            _ => {}
        }
    }

    /// The user turns this transcript can rewind to, oldest first. Reverting at
    /// a boundary removes that message and everything after it, so the newest
    /// boundary is "undo the last turn".
    pub fn boundaries(&self) -> Vec<(u64, String)> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                // A projected user message without a sequence cannot be named
                // as a boundary, so it is not offered as one.
                Entry::User { text, seq } if *seq > 0 => Some((*seq, text.clone())),
                _ => None,
            })
            .collect()
    }

    /// Append the failure once the snapshot and the replayed events are folded
    /// in. It belongs to the transcript only while it is the tail: a message
    /// committed after it means the user has already moved past that turn.
    pub fn push_failure(&mut self) {
        let Some((seq, message)) = self.failure.clone() else {
            return;
        };
        if seq <= self.tail_seq {
            return;
        }
        self.entries.push(Entry::Error { message });
    }

    /// Append the interruption once the snapshot and the replayed events are
    /// folded in. Like the failure row it belongs to the transcript only while
    /// it is the tail: a message committed after it means the operator already
    /// moved past that turn.
    pub fn push_interrupted(&mut self) {
        let Some((seq, interruption)) = self.interrupted.clone() else {
            return;
        };
        if seq <= self.tail_seq {
            return;
        }
        if matches!(self.entries.last(), Some(Entry::Interrupted { .. })) {
            return;
        }
        self.entries.push(Entry::Interrupted {
            by: interruption.by,
        });
    }

    fn push_display(&mut self, data: &Value) {
        let Some(call_id) = data.get("call_id").and_then(Value::as_str) else {
            return;
        };
        let files = data
            .pointer("/display/files")
            .and_then(Value::as_array)
            .map(|files| {
                files
                    .iter()
                    .filter_map(|file| {
                        Some(DisplayFile {
                            path: file.get("path")?.as_str()?.to_string(),
                            action: file
                                .get("action")
                                .and_then(Value::as_str)
                                .unwrap_or("update")
                                .to_string(),
                            patch: file
                                .get("patch")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string(),
                            additions: file.get("additions").and_then(Value::as_u64).unwrap_or(0),
                            deletions: file.get("deletions").and_then(Value::as_u64).unwrap_or(0),
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if files.is_empty() {
            return;
        }
        // The engine prefixes the run id: "<run_id>/<call_id>".
        let id = call_id.rsplit('/').next().unwrap_or(call_id);
        self.displays.insert(id.to_string(), files);
    }
}

fn text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// What the operator reads once the screen comes back: the Session they were in
/// and the command that opens it again. Quitting used to leave no way to name
/// the Session except scrolling back through the transcript, and `--session`
/// (or its `-s` short spelling) answers only if the identifier is written down.
pub fn epilogue(session: &SessionSummary) -> String {
    let title = session.title.as_deref().unwrap_or_default().trim();
    let head = match title.is_empty() {
        true => format!("  Session   {}", session.id),
        false => format!("  Session   {title}\n  ID        {}", session.id),
    };
    format!("{head}\n  Continue  miao -s {}\n", session.id)
}

/// The epilogue as the terminal receives it.
///
/// The rows it lands on can still hold text from before the alternate screen
/// (engine notices, an earlier transcript). The banner is shorter than those
/// lines, so their tails stayed visible beside it and a copied `miao -s`
/// carried them as part of the Session ID (`ses_…1980` became `ses_…19800e`,
/// which names no Session). Every row it writes is erased to its end, and the
/// block comes back as one string so it can be written in a single call.
pub fn epilogue_on_screen(session: &SessionSummary) -> String {
    // `\r\n`, not `\n`: after the alternate screen is gone the terminal may
    // still be raw, where a bare line feed keeps the column and the next banner
    // row would start beside the stale text instead of over it.
    let mut text = epilogue(session).replace('\n', "\x1b[K\r\n");
    text.insert_str(0, "\x1b[K\r\n");
    text.push_str("\x1b[K");
    text
}

/// The drain's own error text, which `stop_failure` carries. A payload without
/// one must not render an empty block.
fn failure_of(seq: u64, data: &Value) -> Option<(u64, String)> {
    Some((seq, text(data.get("message"))?))
}

/// Whether this `run.finished`/`stop` ended because the run was interrupted.
fn interrupted(data: &Value) -> bool {
    data.get("reason").and_then(Value::as_str) == Some("interrupted")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A page of older messages lands in front of what is on screen, in the
    /// order it was read, and nothing newer moves.
    #[test]
    fn an_older_page_prepends_in_order() {
        let older = Transcript::page(&json!({
            "messages": [
                {"seq": 1, "role": "user", "content": [{"type": "text", "text": "first"}]},
                {"seq": 2, "role": "user", "content": [{"type": "text", "text": "second"}]}
            ]
        }));
        let mut current = Transcript::page(&json!({
            "messages": [
                {"seq": 9, "role": "user", "content": [{"type": "text", "text": "newest"}]}
            ]
        }));
        current.prepend(&older);
        let users: Vec<&str> = current
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::User { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(users, vec!["first", "second", "newest"]);
    }

    /// An empty page is what the first page of a short Session looks like back
    /// to front: it must leave the transcript alone rather than blank it.
    #[test]
    fn an_empty_page_leaves_the_transcript_alone() {
        let mut current = Transcript::page(&json!({
            "messages": [{"seq": 3, "role": "user", "content": [{"type": "text", "text": "kept"}]}]
        }));
        current.prepend(&Transcript::page(&json!({ "messages": [] })));
        assert_eq!(current.entries.len(), 1);
    }

    /// A finished run closes the calls that never got a result, and leaves the
    /// ones that did exactly as they were.
    #[test]
    fn a_finished_turn_settles_the_calls_it_never_answered() {
        let answered = ToolPart {
            id: "call_1".into(),
            name: "read_file".into(),
            input: Value::Null,
            output: Some("ok".into()),
            failed: false,
            unreturned: false,
        };
        let unanswered = ToolPart {
            id: "call_2".into(),
            name: "apply_patch".into(),
            input: Value::Null,
            output: None,
            failed: false,
            unreturned: false,
        };
        let mut transcript = Transcript {
            entries: vec![Entry::Assistant {
                agent: None,
                model: None,
                parts: vec![Part::Tool(answered), Part::Tool(unanswered)],
            }],
            ..Default::default()
        };
        transcript.settle_unreturned();
        let Entry::Assistant { parts, .. } = &transcript.entries[0] else {
            panic!("assistant entry");
        };
        let [Part::Tool(answered), Part::Tool(unanswered)] = parts.as_slice() else {
            panic!("two tool parts");
        };
        assert!(
            !answered.unreturned,
            "a call that got its result is untouched"
        );
        assert!(unanswered.unreturned, "an unanswered call is settled");
    }

    fn snapshot(
        id: &str,
        title: &str,
        updated: u64,
        parent: Option<&str>,
        archived: Option<u64>,
    ) -> Value {
        json!({
            "session_id": id,
            "title": title,
            "updated_at_ms": updated,
            "parent_session_id": parent,
            "archived_at_ms": archived,
            "location": "/work/miao",
        })
    }

    #[test]
    fn home_rows_keep_roots_and_sort_by_recency() {
        let rows = home_rows(vec![
            SessionSummary::from_snapshot(&snapshot("ses_a", "older", 10, None, None))
                .expect("row"),
            SessionSummary::from_snapshot(&snapshot("ses_child", "child", 99, Some("ses_a"), None))
                .expect("row"),
            SessionSummary::from_snapshot(&snapshot("ses_archived", "archived", 50, None, Some(5)))
                .expect("row"),
            SessionSummary::from_snapshot(&snapshot("ses_b", "newer", 30, None, None))
                .expect("row"),
        ]);
        let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["ses_b", "ses_a"]);
        assert_eq!(rows[0].label(), "newer");
        assert_eq!(rows[0].directory.as_deref(), Some("/work/miao"));
    }

    /// Quitting names the Session again. It used to print nothing, so the only
    /// way back into the conversation was remembering an identifier that was
    /// never shown.
    #[test]
    fn the_epilogue_names_the_session_and_how_to_continue_it() {
        let titled =
            SessionSummary::from_snapshot(&snapshot("ses_a", "修复退出提示", 10, None, None))
                .expect("row");
        assert_eq!(
            epilogue(&titled),
            "  Session   修复退出提示\n  ID        ses_a\n  Continue  miao -s ses_a\n"
        );
        let untitled =
            SessionSummary::from_snapshot(&snapshot("ses_b", "   ", 10, None, None)).expect("row");
        assert_eq!(
            epilogue(&untitled),
            "  Session   ses_b\n  Continue  miao -s ses_b\n"
        );
    }

    #[test]
    fn the_on_screen_epilogue_erases_every_row_it_writes() {
        let session =
            SessionSummary::from_snapshot(&snapshot("ses_a", "修复退出提示", 10, None, None))
                .expect("row");
        assert_eq!(
            epilogue_on_screen(&session),
            "\x1b[K\r\n  Session   修复退出提示\x1b[K\r\n  ID        ses_a\x1b[K\r\n  \
             Continue  miao -s ses_a\x1b[K\r\n\x1b[K"
        );
    }

    /// Text the restored screen still held on the banner's rows used to survive
    /// to the right of the shorter line, and scanning the terminal selected it
    /// as part of the Session ID (`ses_…1980` + `0e`). The block now erases each
    /// row it writes.
    #[test]
    fn a_stale_tail_cannot_survive_beside_the_banner() {
        let session =
            SessionSummary::from_snapshot(&snapshot("ses_a", "修复退出提示", 10, None, None))
                .expect("row");
        let mut screen = vt100::Parser::new(8, 80, 0);
        screen.process(b"row0\r\nSTALE-TAIL-0e\r\nSTALE-TAIL-0e\r\nSTALE-TAIL-0e\r\n\x1b[H");
        screen.process(epilogue_on_screen(&session).as_bytes());
        let rendered = screen.screen().contents();
        let banner: Vec<&str> = rendered
            .lines()
            .filter(|line| line.contains("Continue  miao -s"))
            .collect();
        assert_eq!(banner, ["  Continue  miao -s ses_a"]);
        assert!(!rendered.contains("STALE-TAIL"));
    }

    /// #1969: the pending plan is the third durable state row, and the view
    /// must keep it apart from both the checklist and the Goal.
    #[test]
    fn the_pending_plan_is_decoded_apart_from_the_goal_and_the_checklist() {
        let state = SessionState::from_snapshot(&json!({
            "state": {
                "todos": {
                    "revision": 4,
                    "value": { "todos": [{ "content": "wire the parser", "status": "pending" }] }
                },
                "goal": {
                    "revision": 7,
                    "value": { "objective": "ship the offset reporting", "status": "active" }
                },
                "plan": {
                    "revision": 2,
                    "value": {
                        "summary": "read the ledger, then replay it",
                        "status": "pending",
                        "steps": ["read the ledger", "replay it"]
                    }
                }
            }
        }));
        let plan = state.plan.expect("plan");
        assert_eq!(plan.summary, "read the ledger, then replay it");
        assert_eq!(plan.status, "pending");
        assert_eq!(plan.steps, 2);
        // The other two rows are untouched by it.
        assert_eq!(state.todos.len(), 1);
        assert_eq!(
            state.goal.expect("goal").objective,
            "ship the offset reporting"
        );
    }

    /// A retired plan is `null` in the snapshot, which must read as "no plan"
    /// rather than as an empty section.
    #[test]
    fn a_retired_plan_is_absent_rather_than_empty() {
        let state = SessionState::from_snapshot(&json!({
            "state": { "todos": null, "goal": null, "plan": null }
        }));
        assert!(state.plan.is_none());
        assert!(state.goal.is_none());
        assert!(state.todos.is_empty());
    }

    #[test]
    fn the_goal_is_decoded_apart_from_the_todo_list() {
        // The engine keeps the Goal and the checklist in separate state rows;
        // the view must not fold one into the other.
        let state = SessionState::from_snapshot(&json!({
            "state": {
                "todos": {
                    "revision": 4,
                    "value": { "todos": [{ "content": "wire the parser", "status": "completed" }] }
                },
                "goal": {
                    "revision": 7,
                    "value": {
                        "objective": "ship the offset reporting",
                        "status": "active",
                        "budget": "two hours",
                        "evidence": null
                    }
                }
            }
        }));
        assert_eq!(state.todos.len(), 1);
        let goal = state.goal.expect("goal");
        assert_eq!(goal.objective, "ship the offset reporting");
        assert_eq!(goal.status, "active");
        assert_eq!(goal.budget.as_deref(), Some("two hours"));
        assert_eq!(goal.evidence, None);
    }

    #[test]
    fn a_session_without_a_goal_has_none() {
        let state = SessionState::from_snapshot(&json!({
            "state": { "todos": null, "goal": null }
        }));
        assert!(state.goal.is_none());
        assert!(state.todos.is_empty());
    }

    #[test]
    fn a_pin_outranks_recency_in_both_lists() {
        let pinned = |id: &str, updated: u64, pinned: Option<u64>| {
            SessionSummary::from_snapshot(&json!({
                "session_id": id,
                "title": id,
                "updated_at_ms": updated,
                "pinned_at_ms": pinned,
            }))
            .expect("row")
        };
        let rows = home_rows(vec![
            pinned("ses_newer", 900, None),
            pinned("ses_pinned_old", 10, Some(1)),
            pinned("ses_pinned_new", 20, Some(2)),
        ]);
        let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
        // The pin groups come first, newest pin first; an unpinned, fresher
        // Session stays below them.
        assert_eq!(ids, ["ses_pinned_new", "ses_pinned_old", "ses_newer"]);
        let catalog = catalog_rows(vec![
            pinned("ses_newer", 900, None),
            pinned("ses_pinned_old", 10, Some(1)),
        ]);
        assert_eq!(
            catalog
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["ses_pinned_old", "ses_newer"]
        );
    }

    #[test]
    fn catalog_rows_keep_archived_roots_and_drop_children() {
        let rows = catalog_rows(vec![
            SessionSummary::from_snapshot(&snapshot("ses_a", "older", 10, None, None))
                .expect("row"),
            SessionSummary::from_snapshot(&snapshot("ses_child", "child", 99, Some("ses_a"), None))
                .expect("row"),
            SessionSummary::from_snapshot(&snapshot("ses_archived", "archived", 50, None, Some(5)))
                .expect("row"),
        ]);
        let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["ses_archived", "ses_a"]);
    }

    #[test]
    fn a_summary_carries_the_model_and_account_pins() {
        let value = json!({
            "session_id": "ses_a",
            "model_selection": {"protocol": "chat", "model": "glm-5", "variant": "high"},
            "account_selection": {"credential_id": "cred_1"},
        });
        let row = SessionSummary::from_snapshot(&value).expect("row");
        assert_eq!(
            row.model.as_ref().map(ModelPin::label).as_deref(),
            Some("glm-5 · chat · high")
        );
        assert_eq!(row.credential_id.as_deref(), Some("cred_1"));
        let bare = SessionSummary::from_snapshot(&json!({"session_id": "ses_b"})).expect("row");
        assert_eq!(bare.model, None);
        assert_eq!(bare.credential_id, None);
    }

    #[test]
    fn a_snapshot_preview_becomes_the_list_preview() {
        let value = json!({
            "session_id": "ses_p",
            "preview": { "text": "it was the stub config", "truncated": true },
        });
        let row = SessionSummary::from_snapshot(&value).expect("row");
        assert_eq!(row.preview.as_deref(), Some("it was the stub config"));

        let bare = SessionSummary::from_snapshot(&json!({"session_id": "ses_b"})).expect("row");
        assert_eq!(bare.preview, None);
    }

    #[test]
    fn transcript_joins_tool_results_by_call_id() {
        let snapshot = json!({
            "session_id": "ses_a",
            "messages": [
                { "role": "user", "content": "hello" },
                {
                    "role": "assistant",
                    "identity": { "agent": "build", "provider": { "model": "glm-5.3-flash" } },
                    "content": [
                        { "type": "reasoning", "text": "thinking about it" },
                        { "type": "text", "text": "running the tool" },
                        { "type": "tool_use", "id": "call_1", "name": "bash", "input": { "command": "ls" } }
                    ]
                },
                {
                    "role": "user",
                    "content": [
                        { "type": "tool_result", "tool_use_id": "call_1", "content": "a.txt", "is_error": false }
                    ]
                }
            ]
        });
        let transcript = Transcript::from_snapshot(&snapshot);
        assert_eq!(transcript.entries.len(), 2);
        assert_eq!(
            transcript.entries[0],
            Entry::User {
                text: "hello".into(),
                seq: 0
            }
        );
        let Entry::Assistant {
            agent,
            model,
            parts,
        } = &transcript.entries[1]
        else {
            panic!("expected assistant entry");
        };
        assert_eq!(agent.as_deref(), Some("build"));
        assert_eq!(model.as_deref(), Some("glm-5.3-flash"));
        assert_eq!(
            parts[0],
            Part::Reasoning(Reasoning {
                text: "thinking about it".into(),
                created_ms: None,
                completed_ms: None,
            })
        );
        assert_eq!(parts[1], Part::Text("running the tool".into()));
        let Part::Tool(tool) = &parts[2] else {
            panic!("expected tool part");
        };
        assert_eq!(tool.name, "bash");
        assert_eq!(tool.output.as_deref(), Some("a.txt"));
        assert!(!tool.failed);
    }

    /// Providers that never stream thinking text still commit the block:
    /// Bedrock's opaque reasoning arrives with an empty `text`, while a
    /// transparent block carries the timestamps the duration header reads.
    /// Both must survive the projection as reasoning parts.
    #[test]
    fn an_opaque_reasoning_block_keeps_its_header_facts() {
        let snapshot = json!({
            "session_id": "ses_a",
            "messages": [
                {
                    "role": "assistant",
                    "content": [
                        { "type": "reasoning", "text": "" },
                        {
                            "type": "reasoning",
                            "text": "weighing it",
                            "time": { "created": 111, "completed": 222 }
                        },
                        { "type": "text", "text": "the answer" }
                    ]
                }
            ]
        });
        let transcript = Transcript::from_snapshot(&snapshot);
        let Entry::Assistant { parts, .. } = &transcript.entries[0] else {
            panic!("expected assistant entry");
        };
        assert_eq!(
            parts[0],
            Part::Reasoning(Reasoning {
                text: String::new(),
                created_ms: None,
                completed_ms: None,
            }),
            "an empty `text` is still a reasoning block"
        );
        assert_eq!(
            parts[1],
            Part::Reasoning(Reasoning {
                text: "weighing it".into(),
                created_ms: Some(111),
                completed_ms: Some(222),
            })
        );
        assert_eq!(parts[2], Part::Text("the answer".into()));
    }

    #[test]
    fn a_summarizing_compaction_marks_where_the_provider_prefix_starts() {
        let transcript = Transcript::from_snapshot(&json!({
            "session_id": "ses_a",
            "selection": { "through_seq": 2, "summary": "words" },
            "messages": [
                { "seq": 1, "role": "user", "content": "first" },
                { "seq": 2, "role": "assistant", "content": [{ "type": "text", "text": "answer" }] },
                { "seq": 3, "role": "user", "content": "third" }
            ]
        }));
        assert_eq!(
            transcript.entries,
            vec![
                Entry::User {
                    text: "first".into(),
                    seq: 1
                },
                Entry::Assistant {
                    agent: None,
                    model: None,
                    parts: vec![Part::Text("answer".into())]
                },
                Entry::Compacted { summary_chars: 5 },
                Entry::User {
                    text: "third".into(),
                    seq: 3
                },
            ],
            "the rule sits exactly where the summarized turns end"
        );
    }

    #[test]
    fn a_cleared_history_is_not_marked_as_compacted() {
        let transcript = Transcript::from_snapshot(&json!({
            "session_id": "ses_a",
            "selection": { "through_seq": 2, "summary": "" },
            "messages": [
                { "seq": 1, "role": "user", "content": "gone" },
                { "seq": 2, "role": "assistant", "content": [{ "type": "text", "text": "gone too" }] },
                { "seq": 3, "role": "user", "content": "kept" }
            ]
        }));
        assert_eq!(
            transcript.entries,
            vec![Entry::User {
                text: "kept".into(),
                seq: 3
            }],
            "an explicit clear drops the turns and has no summary to mark"
        );
    }

    #[test]
    fn a_session_that_was_never_compacted_has_no_rule() {
        let transcript = Transcript::from_snapshot(&json!({
            "session_id": "ses_a",
            "messages": [{ "seq": 1, "role": "user", "content": "hello" }]
        }));
        assert!(
            !transcript
                .entries
                .iter()
                .any(|entry| matches!(entry, Entry::Compacted { .. })),
            "nothing was summarized, so nothing is marked"
        );
    }

    #[test]
    fn a_failed_tool_result_is_marked() {
        let snapshot = json!({
            "session_id": "ses_a",
            "messages": [
                {
                    "role": "assistant",
                    "content": [{ "type": "tool_use", "id": "call_1", "name": "bash", "input": {} }]
                },
                {
                    "role": "user",
                    "content": [
                        { "type": "tool_result", "tool_use_id": "call_1", "content": "boom", "is_error": true }
                    ]
                }
            ]
        });
        let transcript = Transcript::from_snapshot(&snapshot);
        let Entry::Assistant { parts, .. } = &transcript.entries[0] else {
            panic!("expected assistant entry");
        };
        let Part::Tool(tool) = &parts[0] else {
            panic!("expected tool part");
        };
        assert!(tool.failed);
        assert_eq!(tool.output.as_deref(), Some("boom"));
    }

    /// A drain can end for a reason the operator must be able to read: blocked
    /// item, unchanged list, goal still open. It is a state, so the transcript
    /// records it instead of painting a message: the engine already keeps its
    /// own notice in history, and a synthesized row was rebuilt at every drain
    /// end for as long as the reason held, reading like a message that never
    /// cleared.
    #[test]
    fn a_classified_stop_is_a_state_not_a_transcript_row() {
        let mut transcript = Transcript::default();
        transcript.apply_event(
            7,
            "loop.stopped",
            &json!({"reason": "blocked", "item": "memory domain"}),
        );
        let (at, text) = transcript.paused.clone().expect("a pause");
        assert_eq!(at, 7);
        assert!(text.contains("blocked"), "{text}");
        assert!(text.contains("memory domain"), "{text}");
        assert!(
            transcript.entries.is_empty(),
            "a stop is state, not a message: {:?}",
            transcript.entries
        );

        // Replaying the same event keeps one state, and a continuation clears
        // it because the Session is moving again.
        transcript.apply_event(
            7,
            "loop.stopped",
            &json!({"reason": "blocked", "item": "memory domain"}),
        );
        assert_eq!(transcript.paused.as_ref().map(|(at, _)| *at), Some(7));
        transcript.apply_event(9, "loop.continuation", &json!({}));
        assert!(transcript.paused.is_none());
        assert!(transcript.entries.is_empty(), "{:?}", transcript.entries);
    }

    /// The pause is a state, not a message. A "waiting" stop that auto-resumed
    /// used to leave `paused: waiting` above the composer for the rest of the
    /// Session, beside a turn that had already finished.
    #[test]
    fn a_new_run_clears_the_pause_it_supersedes() {
        let mut transcript = Transcript::default();
        transcript.apply_event(4, "loop.stopped", &json!({"reason": "waiting"}));
        assert!(transcript.paused.is_some());
        transcript.apply_event(9, "run.started", &json!({}));
        assert!(transcript.paused.is_none());
        assert!(
            transcript.entries.is_empty(),
            "a resumed run is not paused: {:?}",
            transcript.entries
        );
    }

    /// A session that pauses once per turn records one stop each time, and a
    /// resume replays all of them. Only the newest pause survives; the engine's
    /// own notice still keeps the detail in history.
    #[test]
    fn replaying_many_stops_keeps_only_the_newest_pause() {
        let mut transcript = Transcript::default();
        transcript.apply_event(4, "loop.stopped", &json!({"reason": "waiting"}));
        transcript.apply_event(8, "loop.continuation", &json!({}));
        transcript.apply_event(12, "loop.stopped", &json!({"reason": "todo-stale"}));
        transcript.apply_event(19, "loop.stopped", &json!({"reason": "waiting"}));
        assert_eq!(
            transcript.paused,
            Some((19, "waiting".to_string())),
            "{:?}",
            transcript.entries
        );
        assert!(transcript.entries.is_empty(), "{:?}", transcript.entries);
    }

    #[test]
    fn a_display_event_attaches_its_files_to_the_call() {
        let mut transcript = Transcript::default();
        transcript.apply_event(
            12,
            "tool.completed",
            &json!({
                "call_id": "run-1/call_1",
                "display": { "files": [{ "path": "src/lib.rs", "action": "update", "patch": "@@ -1 +1 @@\n-a\n+b\n", "additions": 1, "deletions": 1 }] }
            }),
        );
        let files = transcript.displays.get("call_1").expect("display files");
        assert_eq!(files[0].path, "src/lib.rs");
        assert_eq!(files[0].additions, 1);
    }

    #[test]
    fn session_state_projects_run_status_and_blocked_requests() {
        let snapshot = json!({
            "session_id": "ses_a",
            "active_run": "run-1",
            "pending": [
                {"input_id": "in_1", "delivery": "steer", "preview": "继续", "truncated": false},
                {"input_id": "in_2", "delivery": "queued", "preview": "a long prompt that the snapshot capped", "truncated": true},
            ],
            "approvals": [{
                "request_id": "run-1/call_1",
                "tool": "bash",
                "resource": "rm -rf build",
                "input": {"command": "rm -rf build"},
                "input_hash": "a".repeat(64),
                "policy_revision": "rev-1",
                "matcher": {"kind": "builtin"},
                "expires_at_ms": 123
            }, { "tool": "broken" }],
            "questions": [{
                "question_id": "run-1/call_2",
                "input_hash": "b".repeat(64),
                "input": {"questions": [{
                    "question": "Proceed?",
                    "header": "Confirm",
                    "options": [{"label": "yes"}, {"label": "no", "description": "stop"}],
                    "multiSelect": false
                }], "timeout_ms": 60000}
            }]
        });
        let state = SessionState::from_snapshot(&snapshot);
        assert_eq!(state.active_run.as_deref(), Some("run-1"));
        assert_eq!(state.pending, 2);
        assert_eq!(state.pending_prompts[0], "继续");
        assert_eq!(state.pending_input_ids, ["in_1", "in_2"]);
        assert!(
            state.pending_prompts[1].ends_with('…'),
            "a truncated preview keeps its ellipsis: {:?}",
            state.pending_prompts[1]
        );
        assert_eq!(state.approvals.len(), 1, "malformed approvals are skipped");
        assert_eq!(state.approvals[0].tool, "bash");
        assert_eq!(state.questions[0].questions[0].header, "Confirm");
        assert_eq!(state.questions[0].questions[0].options[1].label, "no");
        assert_eq!(
            state.approvals[0].response("deny")["decision"],
            "deny",
            "the response carries the decision"
        );
        assert_eq!(
            state.questions[0].answer(vec![vec!["yes".into()]])["answers"],
            json!([["yes"]])
        );
        assert_eq!(state.questions[0].rejection()["input_hash"], "b".repeat(64));
    }

    #[test]
    fn a_snapshot_without_blocking_state_is_idle() {
        let state = SessionState::from_snapshot(&json!({"session_id": "ses_a"}));
        assert_eq!(state, SessionState::default());
    }

    #[test]
    fn the_session_model_names_the_provider_when_a_route_does() {
        let summary = SessionSummary::from_snapshot(&json!({
            "session_id": "ses_a",
            "model_selection": {
                "protocol": "openai-chat",
                "model": "deepseek-v4-1-flash-261017",
                "route_id": "zhipuai-coding-plan/deepseek-v4-1-flash-261017",
            },
        }))
        .expect("summary");
        assert_eq!(
            summary.model.as_ref().map(ModelPin::label).as_deref(),
            Some("zhipuai-coding-plan/deepseek-v4-1-flash-261017"),
            "the strip names the provider as well"
        );
        let summary = SessionSummary::from_snapshot(&json!({
            "session_id": "ses_a",
            "model_selection": {"protocol": "anthropic", "model": "claude-x"},
        }))
        .expect("summary");
        assert_eq!(
            summary.model.as_ref().map(ModelPin::label).as_deref(),
            Some("claude-x · anthropic")
        );
    }

    #[test]
    fn an_event_without_a_display_is_ignored() {
        let mut transcript = Transcript::default();
        transcript.apply_event(9, "tool.completed", &json!({ "call_id": "run-1/call_1" }));
        assert!(transcript.displays.is_empty());
    }

    /// `/clear` writes an empty-summary checkpoint and keeps the rows. The
    /// projection has to start after it, otherwise the next refresh repainted
    /// every cleared turn.
    #[test]
    fn a_clear_checkpoint_cuts_the_projected_transcript() {
        let mut transcript = Transcript::from_snapshot(&json!({
            "session_id": "ses_a",
            "selection": { "through_seq": 4, "summary": "", "seq": 9 },
            "messages": [
                { "seq": 2, "role": "user", "content": "cleared ask" },
                { "seq": 4, "role": "assistant", "content": [{ "type": "text", "text": "cleared answer" }] },
                { "seq": 6, "role": "user", "content": "after the clear" }
            ]
        }));
        assert_eq!(
            transcript.entries,
            vec![Entry::User {
                text: "after the clear".into(),
                seq: 6
            }]
        );
        assert_eq!(transcript.tail_seq, 6);
        // A failure from before the cut belongs to the cleared run, so it must
        // not trail the empty transcript as if it had just happened.
        transcript.apply_event(
            3,
            "stop_failure",
            &json!({ "run_id": "run-1", "reason": "failed", "message": "provider unavailable" }),
        );
        transcript.push_failure();
        assert!(!transcript
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::Error { .. })));
    }

    /// A summarising compaction re-plans the provider prefix; it does not erase
    /// what the operator is reading.
    #[test]
    fn a_summarising_checkpoint_keeps_the_projected_transcript() {
        let transcript = Transcript::from_snapshot(&json!({
            "session_id": "ses_a",
            "selection": { "through_seq": 4, "summary": "earlier work", "seq": 9 },
            "messages": [
                { "seq": 4, "role": "user", "content": "compacted ask" },
                { "seq": 6, "role": "user", "content": "after it" }
            ]
        }));
        // Both turns stay, and the rule says which side of the cut the provider
        // now starts from — the transcript used to shrink silently instead.
        assert_eq!(transcript.entries.len(), 3);
        assert_eq!(
            transcript.entries[1],
            Entry::Compacted {
                summary_chars: "earlier work".chars().count()
            }
        );
    }

    #[test]
    fn a_failed_run_reaches_the_transcript_as_an_error_entry() {
        let mut transcript = Transcript::from_snapshot(&json!({
            "session_id": "ses_a",
            "messages": [{ "seq": 4, "role": "user", "content": "hello" }]
        }));
        transcript.apply_event(
            9,
            "stop_failure",
            &json!({ "run_id": "run-1", "reason": "failed", "message": "provider unavailable" }),
        );
        transcript.push_failure();
        assert_eq!(
            transcript.entries.last(),
            Some(&Entry::Error {
                message: "provider unavailable".into()
            })
        );
    }

    #[test]
    fn an_interrupted_run_reaches_the_transcript_with_its_origin() {
        let mut transcript = Transcript::from_snapshot(&json!({
            "session_id": "ses_a",
            "messages": [{ "seq": 4, "role": "user", "content": "hello" }]
        }));
        transcript.apply_event(9, "run.started", &json!({ "run_id": "run-1" }));
        transcript.apply_event(
            10,
            "run.cancel_requested",
            &json!({ "run_id": "run-1", "reason": "operator" }),
        );
        transcript.apply_event(
            11,
            "run.finished",
            &json!({ "run_id": "run-1", "reason": "interrupted" }),
        );
        transcript.apply_event(
            12,
            "stop",
            &json!({ "run_id": "run-1", "reason": "interrupted" }),
        );
        transcript.push_interrupted();
        assert_eq!(
            transcript.entries.last(),
            Some(&Entry::Interrupted {
                by: Some("operator".into())
            })
        );

        // The run boundary is what stops a turn; `stop` is the lifecycle hook
        // that shadows it, not a second interruption.
        assert_eq!(transcript.interrupted.as_ref().map(|(at, _)| *at), Some(11));
        // The next run is not explained by the old stop.
        transcript.apply_event(20, "run.started", &json!({ "run_id": "run-2" }));
        assert!(transcript.interrupted.is_none());
    }

    #[test]
    fn a_late_origin_still_names_the_interruption_it_explains() {
        let mut transcript = Transcript::from_snapshot(&json!({
            "session_id": "ses_a",
            "messages": [{ "seq": 4, "role": "user", "content": "hello" }]
        }));
        // A contended store can serialize the finish before the origin write,
        // so the row has to become specific when the request lands late.
        transcript.apply_event(
            9,
            "run.finished",
            &json!({ "run_id": "run-1", "reason": "interrupted" }),
        );
        assert_eq!(transcript.interrupted, Some((9, Interrupted { by: None })));
        transcript.apply_event(
            10,
            "run.cancel_requested",
            &json!({ "run_id": "run-1", "reason": "shutdown" }),
        );
        assert_eq!(
            transcript.interrupted,
            Some((
                9,
                Interrupted {
                    by: Some("shutdown".into())
                }
            ))
        );
        transcript.push_interrupted();
        assert_eq!(
            transcript.entries.last(),
            Some(&Entry::Interrupted {
                by: Some("shutdown".into())
            })
        );
    }

    #[test]
    fn an_interrupted_run_does_not_trail_history_the_operator_moved_past() {
        let mut transcript = Transcript::from_snapshot(&json!({
            "session_id": "ses_a",
            "messages": [{ "seq": 4, "role": "user", "content": "hello" }]
        }));
        transcript.apply_event(
            9,
            "stop",
            &json!({ "run_id": "run-1", "reason": "interrupted" }),
        );
        transcript.apply_event(10, "message.committed", &json!({}));
        assert!(transcript.interrupted.is_none());
    }

    /// Context the engine injected reaches the provider as a user message, so
    /// the projection has to tell it apart from a prompt the operator typed.
    #[test]
    fn engine_context_is_a_note_not_an_operator_prompt() {
        let transcript = Transcript::from_snapshot(&json!({
            "session_id": "ses_a",
            "messages": [
                {
                    "seq": 4,
                    "role": "user",
                    "content": [{
                        "type": "text",
                        "text": "<injected-context source=\"engine\">\nTask paused: no todo moved.\n</injected-context>"
                    }]
                },
                { "seq": 6, "role": "user", "content": "carry on" }
            ]
        }));
        assert_eq!(
            transcript.entries[0],
            Entry::Context {
                source: "engine".into(),
                text: "Task paused: no todo moved.".into()
            }
        );
        // A prompt that merely mentions the wrapper is still a prompt.
        assert_eq!(
            transcript.entries[1],
            Entry::User {
                text: "carry on".into(),
                seq: 6
            }
        );
    }

    #[test]
    fn a_failure_before_the_newest_message_is_history() {
        let mut transcript = Transcript::from_snapshot(&json!({
            "session_id": "ses_a",
            "messages": [{ "seq": 12, "role": "user", "content": "try again" }]
        }));
        transcript.apply_event(
            9,
            "stop_failure",
            &json!({ "run_id": "run-1", "reason": "failed", "message": "provider unavailable" }),
        );
        transcript.push_failure();
        assert_eq!(
            transcript.entries,
            vec![Entry::User {
                text: "try again".into(),
                seq: 12
            }],
            "the retry has already moved past the old failure"
        );
    }

    #[test]
    fn boundaries_are_the_user_turns_the_session_can_rewind_to() {
        let transcript = Transcript::from_snapshot(&json!({
            "session_id": "ses_a",
            "messages": [
                { "seq": 2, "role": "user", "content": "first" },
                { "seq": 3, "role": "assistant", "content": [{ "type": "text", "text": "answer" }] },
                // A projected message without a sequence cannot name a
                // boundary, so it is not offered as one.
                { "role": "user", "content": "unanchored" },
                { "seq": 8, "role": "user", "content": "second" }
            ]
        }));
        assert_eq!(
            transcript.boundaries(),
            vec![(2, "first".to_string()), (8, "second".to_string())]
        );
        assert_eq!(transcript.boundaries().last().map(|(seq, _)| *seq), Some(8));
    }

    #[test]
    fn a_revert_plan_names_the_paths_an_outside_edit_loses() {
        let plan = RevertPlan::from_value(&json!({
            "available": true,
            "boundary_seq": 8,
            "restore": ["a.txt", "b.txt"],
            "remove": ["c.txt"],
            "conflicts": [{ "path": "a.txt", "action": "restore", "disk": "modified" }]
        }));
        assert!(plan.files());
        let summary = plan.summary(true);
        assert!(summary.contains("Restore 2 file(s), remove 1"));
        assert!(summary.contains("a.txt (modified)"), "got {summary}");
        assert!(summary.contains("cannot be undone"), "got {summary}");
    }

    #[test]
    fn a_boundary_without_a_file_record_reverts_history_only() {
        let plan = RevertPlan::from_value(&json!({
            "available": false,
            "reason": "no-file-snapshot"
        }));
        assert!(!plan.files(), "the engine would refuse a file revert");
        assert!(plan.summary(true).contains("workspace stays as it is"));
    }

    #[test]
    fn a_shell_only_boundary_names_the_side_effects_a_revert_leaves_alone() {
        // HIS-03: a boundary that only ran shell commands has no file record,
        // so the undo prompt has to say the session's side effects stay.
        let plan = RevertPlan::from_value(&json!({
            "available": false,
            "reason": "no-file-snapshot"
        }));
        let summary = plan.summary(true);
        assert!(
            summary.contains("Shell commands and other side effects cannot be undone."),
            "got {summary}"
        );
        assert!(
            !summary.contains("Restore"),
            "a boundary with no file record must not claim file work: {summary}"
        );
    }

    #[test]
    fn a_file_boundary_reports_files_and_still_disclaims_side_effects() {
        let plan = RevertPlan::from_value(&json!({
            "available": true,
            "boundary_seq": 8,
            "restore": ["a.txt"],
            "remove": []
        }));
        let summary = plan.summary(true);
        assert!(
            summary.contains("Shell commands and other side effects cannot be undone."),
            "got {summary}"
        );
        assert!(
            !summary.contains("no file changes"),
            "a file boundary must not claim the workspace stays as it is: {summary}"
        );
    }

    #[test]
    fn a_code_only_revert_says_the_transcript_stays() {
        // HIS-03: the third boundary. The same file plan, a prompt that does
        // not claim the conversation leaves, and the side-effect disclaimer
        // that no boundary can lift.
        let plan = RevertPlan::from_value(&json!({
            "available": true,
            "boundary_seq": 8,
            "restore": ["a.txt"],
            "remove": [],
            "conflicts": []
        }));
        let summary = plan.summary(false);
        assert!(
            summary.contains("the transcript stays as it is"),
            "got {summary}"
        );
        assert!(
            !summary.contains("leave the transcript"),
            "a code-only revert must not claim the conversation is rewound: {summary}"
        );
        assert!(
            summary.contains("Restore 1 file(s), remove 0"),
            "got {summary}"
        );
        assert!(
            summary.contains("Shell commands and other side effects cannot be undone."),
            "got {summary}"
        );
        // The combined boundary keeps saying the opposite, so the two cannot be
        // confused for one another.
        assert!(plan
            .summary(true)
            .contains("it and everything after it leave the transcript"));
    }

    #[test]
    fn the_snapshot_reverted_count_says_whether_a_redo_is_possible() {
        assert_eq!(
            SessionState::from_snapshot(&json!({ "reverted_count": 3 })).reverted,
            3
        );
        assert_eq!(SessionState::from_snapshot(&json!({})).reverted, 0);
    }

    #[test]
    fn a_stop_that_did_not_fail_clears_the_failure() {
        let mut transcript = Transcript::default();
        transcript.apply_event(
            9,
            "stop_failure",
            &json!({ "run_id": "run-1", "reason": "failed", "message": "boom" }),
        );
        transcript.apply_event(
            11,
            "stop",
            &json!({ "run_id": "run-2", "reason": "completed" }),
        );
        assert_eq!(transcript.failure, None);
    }
}
