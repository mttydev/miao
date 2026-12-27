//! Atomic turn-level checkpoints backed by hidden Git refs (`refs/miao/turn/*`).
//!
//! In a Git repository, each turn snapshot is written via a temporary
//! `GIT_INDEX_FILE` into Git's native zlib-compressed object database and
//! anchored at a hidden ref under `refs/miao/turn/`. This keeps `git status`,
//! the user's index, `HEAD`, and `refs/heads/*` completely untouched.
//!
//! Outside a Git repository, checkpoint capture and rewind explicitly degrade
//! to conversation-only mode without creating `.miao/checkpoints/` files in the
//! workspace.
//!
//! All Git and filesystem work executes on Tokio's blocking thread pool via
//! `tokio::task::spawn_blocking`, never on an async coordinator thread.

use crate::permission::digest;
use crate::protocol::Error;
use crate::store::{append, recompute_preview, write_tx, Store};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;

/// Hidden ref namespace for turn checkpoints (outside `refs/heads/*`).
pub const REF_PREFIX: &str = "refs/miao/turn/";
/// Temporary hidden ref namespace used to guarantee atomic rollback on rewind.
pub const PRE_REWIND_PREFIX: &str = "refs/miao/pre-rewind/";
/// Legacy workspace directory kept only for `.gitignore` safety.
pub const LEGACY_CHECKPOINTS_DIR: &str = ".miao/checkpoints";

/// Default maximum turn refs retained per session by bounded async GC.
pub const DEFAULT_MAX_REFS_PER_SESSION: usize = 50;
/// Default maximum total `refs/miao/turn/*` refs retained in one repository.
pub const DEFAULT_MAX_TOTAL_REFS: usize = 500;
/// Maximum content preview length carried in a conflict report (64 KiB).
const MAX_CONFLICT_PREVIEW_BYTES: usize = 64 * 1024;
/// Upper bound on concurrent background GC tasks across the process.
const MAX_CONCURRENT_GC: usize = 2;
/// Bounded wall-clock budget for individual git subprocess calls.
const GIT_TIMEOUT: Duration = Duration::from_secs(15);

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
static GC_SEMAPHORE: OnceLock<Semaphore> = OnceLock::new();

fn gc_semaphore() -> &'static Semaphore {
    GC_SEMAPHORE.get_or_init(|| Semaphore::new(MAX_CONCURRENT_GC))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Bounded retention settings for asynchronous hidden-ref GC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcPolicy {
    pub max_refs_per_session: usize,
    pub max_total_refs: usize,
}

impl Default for GcPolicy {
    fn default() -> Self {
        Self {
            max_refs_per_session: DEFAULT_MAX_REFS_PER_SESSION,
            max_total_refs: DEFAULT_MAX_TOTAL_REFS,
        }
    }
}

/// Metadata for a captured hidden-ref turn checkpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnSnapshot {
    pub git_ref: String,
    pub commit_sha: String,
    pub tree_sha: String,
    pub turn: u64,
    pub files: usize,
    pub created_at_ms: u64,
    #[serde(skip)]
    pub worker_thread_id: Option<std::thread::ThreadId>,
}

/// Result of attempting to capture a turn checkpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CaptureOutcome {
    Captured(TurnSnapshot),
    Degraded { reason: String, message: String },
}

/// Details of one file whose on-disk SHA-256 conflicts with the expected
/// baseline or rollback target. Both sides are reported so the caller can show
/// the operator what would be overwritten before choosing `force`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileConflict {
    pub path: String,
    pub expected_sha256: Option<String>,
    pub actual_sha256: Option<String>,
    pub target_sha256: Option<String>,
    pub target_content: Option<String>,
    pub current_content: Option<String>,
}

/// Options governing an atomic rewind.
#[derive(Clone, Debug, Default)]
pub struct RewindOptions {
    /// Overwrite conflicting files instead of rejecting with `Conflict`.
    pub force: bool,
    /// Optional explicit per-path expected on-disk SHA-256 values (`None` means
    /// expected absent). When supplied for a path, a mismatch with disk causes
    /// a conflict even if no newer checkpoint ref exists.
    pub expected_sha256: BTreeMap<String, Option<String>>,
    /// Optional hidden ref representing the last known state written by this
    /// session. When `None`, the newest turn ref for the session (or the target
    /// ref itself) is used as the baseline.
    pub baseline_ref: Option<String>,
}

/// Outcome of an atomic rewind (git hidden ref + conversation ledger, or
/// explicit non-git conversation-only degradation).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RewindReport {
    pub mode: String,
    pub degraded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_ref: Option<String>,
    pub restored: Vec<String>,
    pub removed: Vec<String>,
    pub conflicts_overwritten: Vec<FileConflict>,
    #[serde(skip)]
    pub worker_thread_id: Option<std::thread::ThreadId>,
}

/// Errors returned by checkpoint operations.
#[derive(Debug)]
pub enum CheckpointError {
    Conflict(Vec<FileConflict>),
    Git(String),
    Io(std::io::Error),
    Ledger(String),
    Invalid(String),
}

impl fmt::Display for CheckpointError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict(conflicts) => {
                let summary = conflicts
                    .iter()
                    .map(|c| {
                        format!(
                            "{} (expected={}, actual={}, target={})",
                            c.path,
                            c.expected_sha256.as_deref().unwrap_or("<absent>"),
                            c.actual_sha256.as_deref().unwrap_or("<absent>"),
                            c.target_sha256.as_deref().unwrap_or("<absent>"),
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                write!(
                    f,
                    "checkpoint rewind conflict on {} file(s): {summary}",
                    conflicts.len()
                )
            }
            Self::Git(msg) => write!(f, "checkpoint git error: {msg}"),
            Self::Io(err) => write!(f, "checkpoint io error: {err}"),
            Self::Ledger(msg) => write!(f, "checkpoint ledger error: {msg}"),
            Self::Invalid(msg) => write!(f, "invalid checkpoint request: {msg}"),
        }
    }
}

impl std::error::Error for CheckpointError {}

impl From<std::io::Error> for CheckpointError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl CheckpointError {
    pub fn into_protocol_error(self) -> Error {
        match self {
            Self::Conflict(conflicts) => {
                let payload = serde_json::json!({
                    "error": "checkpoint_conflict",
                    "message": format!(
                        "refusing to rewind over {} conflicting file(s); pass force=true to overwrite",
                        conflicts.len()
                    ),
                    "conflicts": conflicts,
                });
                Error::Invalid(payload.to_string())
            }
            Self::Invalid(msg) => Error::Invalid(msg),
            Self::Git(msg) | Self::Ledger(msg) => Error::Invalid(msg),
            Self::Io(err) => Error::Io(err),
        }
    }
}

/// Build the hidden ref name under `refs/miao/turn/`.
///
/// Always produces a single flat ref component beneath `refs/miao/turn/` so
/// session-scoped and unscoped refs can never hit Git directory/file ref
/// collisions.
pub fn turn_ref_name(session: Option<&str>, turn: u64) -> String {
    match session
        .map(sanitize_ref_component)
        .filter(|s| !s.is_empty())
    {
        Some(prefix) => format!("{REF_PREFIX}{prefix}-{turn}"),
        None => format!("{REF_PREFIX}{turn}"),
    }
}

fn session_ref_prefix(session: Option<&str>) -> String {
    match session
        .map(sanitize_ref_component)
        .filter(|s| !s.is_empty())
    {
        Some(prefix) => format!("{REF_PREFIX}{prefix}-"),
        None => REF_PREFIX.to_owned(),
    }
}

fn sanitize_ref_component(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c| c == '-' || c == '.');
    trimmed.chars().take(48).collect()
}

/// Check asynchronously (via `spawn_blocking`) whether `root` resides inside a
/// Git repository.
pub async fn is_git_repo(root: PathBuf) -> bool {
    tokio::task::spawn_blocking(move || resolve_git_layout(&root).is_some())
        .await
        .unwrap_or(false)
}

/// Capture a turn checkpoint into a hidden Git ref (`refs/miao/turn/*`) using a
/// temporary index file, leaving `git status`, `HEAD`, and `refs/heads/*`
/// completely untouched. Non-Git workspaces explicitly degrade.
pub async fn capture_turn(
    root: PathBuf,
    session: Option<String>,
    turn: u64,
) -> Result<CaptureOutcome, CheckpointError> {
    tokio::task::spawn_blocking(move || capture_turn_sync(&root, session.as_deref(), turn))
        .await
        .map_err(|err| CheckpointError::Git(format!("blocking task failed: {err}")))?
}

/// Delete a hidden checkpoint ref (used for transaction rollback and GC).
pub async fn delete_ref(root: PathBuf, git_ref: String) -> Result<(), CheckpointError> {
    tokio::task::spawn_blocking(move || delete_ref_sync(&root, &git_ref))
        .await
        .map_err(|err| CheckpointError::Git(format!("blocking task failed: {err}")))?
}

/// List hidden turn checkpoint refs in reverse chronological order.
pub async fn list_turn_refs(
    root: PathBuf,
    session: Option<String>,
) -> Result<Vec<String>, CheckpointError> {
    tokio::task::spawn_blocking(move || list_turn_refs_sync(&root, session.as_deref()))
        .await
        .map_err(|err| CheckpointError::Git(format!("blocking task failed: {err}")))?
}

/// Atomically capture a hidden Git ref and commit its metadata to the ledger.
///
/// Order: write hidden ref first, then execute `ledger_write`. If
/// `ledger_write` fails, the hidden ref is immediately deleted so Git refs and
/// the SQLite ledger never diverge. On success, bounded async GC is scheduled
/// in the background without blocking the caller.
pub async fn capture_turn_atomic<F, Fut, T>(
    root: PathBuf,
    session: Option<String>,
    turn: u64,
    gc: GcPolicy,
    ledger_write: F,
) -> Result<(CaptureOutcome, T), CheckpointError>
where
    F: FnOnce(CaptureOutcome) -> Fut,
    Fut: Future<Output = Result<T, CheckpointError>>,
{
    let outcome = capture_turn(root.clone(), session.clone(), turn).await?;
    match ledger_write(outcome.clone()).await {
        Ok(value) => {
            if matches!(outcome, CaptureOutcome::Captured(_)) {
                drop(spawn_gc(root, session, gc));
            }
            Ok((outcome, value))
        }
        Err(err) => {
            if let CaptureOutcome::Captured(snapshot) = &outcome {
                let _ = delete_ref(root, snapshot.git_ref.clone()).await;
            }
            Err(err)
        }
    }
}

/// Atomically rewind workspace files and conversation history within one
/// transaction boundary.
///
/// - Outside a Git repository: executes `ledger_rewind` (conversation-only) and
///   returns an explicit degraded report (`mode: "conversation_only"`,
///   `degraded: true`) without touching files.
/// - Inside a Git repository:
///   1. Computes SHA-256 conflicts against the baseline/expected file hashes;
///      refuses with `CheckpointError::Conflict` (carrying both sides' hashes
///      and content previews) unless `options.force` is true.
///   2. Captures a temporary hidden pre-rewind ref (`refs/miao/pre-rewind/*`).
///   3. Restores workspace files from `target_ref`.
///   4. Executes `ledger_rewind`. If it fails, workspace files are restored
///      back from the pre-rewind ref and the temporary ref is deleted so both
///      files and ledger remain completely consistent.
pub async fn rewind_turn_atomic<F, Fut, T>(
    root: PathBuf,
    session: Option<String>,
    target_ref: Option<String>,
    options: RewindOptions,
    ledger_rewind: F,
) -> Result<(RewindReport, T), CheckpointError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<T, CheckpointError>>,
{
    let is_git = is_git_repo(root.clone()).await;
    if !is_git {
        let ledger_value = ledger_rewind().await?;
        return Ok((
            RewindReport {
                mode: "conversation_only".into(),
                degraded: true,
                reason: Some("not_a_git_repository".into()),
                notice: Some(
                    "Workspace is not a git repository; rewound conversation history only without modifying files."
                        .into(),
                ),
                target_ref: None,
                restored: Vec::new(),
                removed: Vec::new(),
                conflicts_overwritten: Vec::new(),
                worker_thread_id: None,
            },
            ledger_value,
        ));
    }

    let target_ref = target_ref.ok_or_else(|| {
        CheckpointError::Invalid("target checkpoint git ref is required for git workspace".into())
    })?;

    let root_for_stage = root.clone();
    let session_for_stage = session.clone();
    let target_for_stage = target_ref.clone();
    let staged = tokio::task::spawn_blocking(move || {
        prepare_and_apply_rewind_sync(
            &root_for_stage,
            session_for_stage.as_deref(),
            &target_for_stage,
            &options,
        )
    })
    .await
    .map_err(|err| CheckpointError::Git(format!("blocking task failed: {err}")))??;

    match ledger_rewind().await {
        Ok(ledger_value) => {
            let _ = delete_ref(root, staged.pre_rewind_ref).await;
            Ok((staged.report, ledger_value))
        }
        Err(err) => {
            let rollback_root = root.clone();
            let pre_ref = staged.pre_rewind_ref.clone();
            let rollback_target = target_ref.clone();
            let _ = tokio::task::spawn_blocking(move || {
                rollback_applied_rewind_sync(&rollback_root, &pre_ref, &rollback_target)
            })
            .await;
            let _ = delete_ref(root, staged.pre_rewind_ref).await;
            Err(err)
        }
    }
}

/// Schedule a bounded asynchronous GC pass that prunes old `refs/miao/turn/*`
/// refs without blocking the caller or coordinator thread.
pub fn spawn_gc(
    root: PathBuf,
    session: Option<String>,
    policy: GcPolicy,
) -> tokio::task::JoinHandle<usize> {
    tokio::spawn(async move {
        let Ok(_permit) = gc_semaphore().try_acquire() else {
            return 0;
        };
        tokio::task::spawn_blocking(move || gc_refs_sync(&root, session.as_deref(), policy))
            .await
            .unwrap_or(0)
    })
}

struct GitLayout {
    git_dir: PathBuf,
    work_tree: PathBuf,
}

#[derive(Clone, Debug)]
struct TreeEntry {
    mode: String,
    oid: String,
}

struct StagedRewind {
    pre_rewind_ref: String,
    report: RewindReport,
}

fn resolve_git_layout(root: &Path) -> Option<GitLayout> {
    if !root.exists() {
        return None;
    }
    let git_dir =
        run_git_bytes(root, &["rev-parse", "--absolute-git-dir"], &[], GIT_TIMEOUT).ok()?;
    let work_tree =
        run_git_bytes(root, &["rev-parse", "--show-toplevel"], &[], GIT_TIMEOUT).ok()?;
    let git_dir = PathBuf::from(String::from_utf8_lossy(git_dir.trim_ascii_end()).into_owned());
    let work_tree = PathBuf::from(String::from_utf8_lossy(work_tree.trim_ascii_end()).into_owned());
    if git_dir.as_os_str().is_empty() || work_tree.as_os_str().is_empty() {
        return None;
    }
    Some(GitLayout { git_dir, work_tree })
}

fn run_git_bytes(
    cwd: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    timeout: Duration,
) -> Result<Vec<u8>, CheckpointError> {
    let mut cmd = ProcessCommand::new("git");
    cmd.arg("-C")
        .arg(cwd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().map_err(CheckpointError::Io)?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait().map_err(CheckpointError::Io)? {
            Some(_) => break,
            None if start.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CheckpointError::Git(format!(
                    "git {:?} timed out after {:?}",
                    args, timeout
                )));
            }
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    let output = child.wait_with_output().map_err(CheckpointError::Io)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(CheckpointError::Git(format!(
            "git {} failed: {stderr}",
            args.join(" ")
        )));
    }
    Ok(output.stdout)
}

fn capture_tree_to_ref_sync(
    layout: &GitLayout,
    git_ref: &str,
    message: &str,
) -> Result<(String, String, usize), CheckpointError> {
    let temp_dir = tempfile::tempdir()?;
    // Git requires the path in GIT_INDEX_FILE not to exist as a 0-byte file;
    // pointing inside a fresh tempdir lets git initialize a clean index.
    let index_path = temp_dir.path().join("index");
    let index_str = index_path
        .to_str()
        .ok_or_else(|| CheckpointError::Invalid("non-utf8 temp index path".into()))?;
    let git_dir_str = layout
        .git_dir
        .to_str()
        .ok_or_else(|| CheckpointError::Invalid("non-utf8 git dir".into()))?;
    let work_tree_str = layout
        .work_tree
        .to_str()
        .ok_or_else(|| CheckpointError::Invalid("non-utf8 work tree".into()))?;

    let index_envs = [
        ("GIT_INDEX_FILE", index_str),
        ("GIT_DIR", git_dir_str),
        ("GIT_WORK_TREE", work_tree_str),
    ];

    run_git_bytes(&layout.work_tree, &["add", "-A"], &index_envs, GIT_TIMEOUT)?;
    let tree_bytes = run_git_bytes(&layout.work_tree, &["write-tree"], &index_envs, GIT_TIMEOUT)?;
    let tree_sha = String::from_utf8_lossy(tree_bytes.trim_ascii_end()).into_owned();
    let entries = list_tree_entries(layout, &tree_sha)?;

    let commit_envs = [
        ("GIT_DIR", git_dir_str),
        ("GIT_AUTHOR_NAME", "miao"),
        ("GIT_AUTHOR_EMAIL", "miao@local"),
        ("GIT_COMMITTER_NAME", "miao"),
        ("GIT_COMMITTER_EMAIL", "miao@local"),
    ];
    let commit_bytes = run_git_bytes(
        &layout.work_tree,
        &["commit-tree", &tree_sha, "-m", message],
        &commit_envs,
        GIT_TIMEOUT,
    )?;
    let commit_sha = String::from_utf8_lossy(commit_bytes.trim_ascii_end()).into_owned();

    run_git_bytes(
        &layout.work_tree,
        &["update-ref", git_ref, &commit_sha],
        &[("GIT_DIR", git_dir_str)],
        GIT_TIMEOUT,
    )?;
    Ok((commit_sha, tree_sha, entries.len()))
}

fn capture_turn_sync(
    root: &Path,
    session: Option<&str>,
    turn: u64,
) -> Result<CaptureOutcome, CheckpointError> {
    let Some(layout) = resolve_git_layout(root) else {
        return Ok(CaptureOutcome::Degraded {
            reason: "not_a_git_repository".into(),
            message: "Workspace is not a git repository; file checkpoints are disabled and only conversation history rewind is available."
                .into(),
        });
    };
    let git_ref = turn_ref_name(session, turn);
    let message = match session {
        Some(s) if !s.is_empty() => format!("miao checkpoint session={s} turn={turn}"),
        _ => format!("miao checkpoint turn={turn}"),
    };
    let (commit_sha, tree_sha, files) = capture_tree_to_ref_sync(&layout, &git_ref, &message)?;
    Ok(CaptureOutcome::Captured(TurnSnapshot {
        git_ref,
        commit_sha,
        tree_sha,
        turn,
        files,
        created_at_ms: now_ms(),
        worker_thread_id: Some(std::thread::current().id()),
    }))
}

fn delete_ref_sync(root: &Path, git_ref: &str) -> Result<(), CheckpointError> {
    if !git_ref.starts_with("refs/miao/") {
        return Err(CheckpointError::Invalid(format!(
            "refusing to delete non-miao ref: {git_ref}"
        )));
    }
    let Some(layout) = resolve_git_layout(root) else {
        return Ok(());
    };
    let git_dir_str = layout
        .git_dir
        .to_str()
        .ok_or_else(|| CheckpointError::Invalid("non-utf8 git dir".into()))?;
    let _ = run_git_bytes(
        &layout.work_tree,
        &["update-ref", "-d", git_ref],
        &[("GIT_DIR", git_dir_str)],
        GIT_TIMEOUT,
    );
    Ok(())
}

fn list_turn_refs_sync(root: &Path, session: Option<&str>) -> Result<Vec<String>, CheckpointError> {
    let Some(layout) = resolve_git_layout(root) else {
        return Ok(Vec::new());
    };
    let prefix = session_ref_prefix(session);
    let git_dir_str = layout
        .git_dir
        .to_str()
        .ok_or_else(|| CheckpointError::Invalid("non-utf8 git dir".into()))?;
    let out = run_git_bytes(
        &layout.work_tree,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)",
            REF_PREFIX,
        ],
        &[("GIT_DIR", git_dir_str)],
        GIT_TIMEOUT,
    )?;
    let mut refs: Vec<String> = String::from_utf8_lossy(&out)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && line.starts_with(&prefix))
        .map(str::to_owned)
        .collect();
    // Sort deterministically by numeric turn suffix descending so multiple
    // turns captured within the same second always order newest-first.
    refs.sort_by(|a, b| {
        let turn_of = |r: &str| {
            r.strip_prefix(REF_PREFIX)
                .and_then(|rest| rest.rsplit('-').next())
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0)
        };
        turn_of(b).cmp(&turn_of(a)).then_with(|| b.cmp(a))
    });
    Ok(refs)
}

fn list_tree_entries(
    layout: &GitLayout,
    rev: &str,
) -> Result<BTreeMap<String, TreeEntry>, CheckpointError> {
    let git_dir_str = layout
        .git_dir
        .to_str()
        .ok_or_else(|| CheckpointError::Invalid("non-utf8 git dir".into()))?;
    let bytes = run_git_bytes(
        &layout.work_tree,
        &["ls-tree", "-r", "-z", rev],
        &[("GIT_DIR", git_dir_str)],
        GIT_TIMEOUT,
    )?;
    let mut map = BTreeMap::new();
    for record in bytes.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let Some(tab_pos) = record.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let header = std::str::from_utf8(&record[..tab_pos])
            .map_err(|_| CheckpointError::Git("non-utf8 ls-tree header".into()))?;
        let path = std::str::from_utf8(&record[tab_pos + 1..])
            .map_err(|_| CheckpointError::Git("non-utf8 ls-tree path".into()))?;
        let mut parts = header.split_whitespace();
        let (Some(mode), Some(kind), Some(oid)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if kind != "blob" {
            continue;
        }
        if !is_safe_rel_path(path) {
            continue;
        }
        map.insert(
            path.to_owned(),
            TreeEntry {
                mode: mode.to_owned(),
                oid: oid.to_owned(),
            },
        );
    }
    Ok(map)
}

fn read_blob_bytes(layout: &GitLayout, oid: &str) -> Result<Vec<u8>, CheckpointError> {
    let git_dir_str = layout
        .git_dir
        .to_str()
        .ok_or_else(|| CheckpointError::Invalid("non-utf8 git dir".into()))?;
    run_git_bytes(
        &layout.work_tree,
        &["cat-file", "blob", oid],
        &[("GIT_DIR", git_dir_str)],
        GIT_TIMEOUT,
    )
}

fn is_safe_rel_path(rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with('/') || rel.starts_with('\\') {
        return false;
    }
    let path = Path::new(rel);
    let mut components = path.components();
    let Some(first) = components.next() else {
        return false;
    };
    if matches!(first, Component::Normal(name) if name == ".git") {
        return false;
    }
    matches!(first, Component::Normal(_))
        && components.all(|part| matches!(part, Component::Normal(_)))
}

fn rel_to_path(root: &Path, rel: &str) -> PathBuf {
    let mut out = root.to_path_buf();
    for segment in rel.split('/') {
        if !segment.is_empty() {
            out.push(segment);
        }
    }
    out
}

fn bounded_preview(bytes: Option<&[u8]>) -> Option<String> {
    let bytes = bytes?;
    let slice = if bytes.len() > MAX_CONFLICT_PREVIEW_BYTES {
        &bytes[..MAX_CONFLICT_PREVIEW_BYTES]
    } else {
        bytes
    };
    Some(String::from_utf8_lossy(slice).into_owned())
}

fn prepare_and_apply_rewind_sync(
    root: &Path,
    session: Option<&str>,
    target_ref: &str,
    options: &RewindOptions,
) -> Result<StagedRewind, CheckpointError> {
    let layout = resolve_git_layout(root)
        .ok_or_else(|| CheckpointError::Invalid("workspace is not a git repository".into()))?;
    let target_entries = list_tree_entries(&layout, target_ref)?;

    // Determine baseline tree: explicit baseline_ref -> newest turn ref -> target_ref.
    let baseline_ref = match &options.baseline_ref {
        Some(r) => r.clone(),
        None => list_turn_refs_sync(root, session)?
            .into_iter()
            .next()
            .unwrap_or_else(|| target_ref.to_owned()),
    };
    let baseline_entries = list_tree_entries(&layout, &baseline_ref)?;

    // Capture a safety pre-rewind snapshot before mutating any file on disk.
    let pre_rewind_ref = format!("{PRE_REWIND_PREFIX}{}", uuid::Uuid::new_v4());
    capture_tree_to_ref_sync(&layout, &pre_rewind_ref, "miao pre-rewind safety snapshot")?;
    let pre_entries = list_tree_entries(&layout, &pre_rewind_ref)?;

    // Collect every path affected by the rewind or named in expected_sha256.
    let mut candidate_paths = BTreeSet::new();
    candidate_paths.extend(target_entries.keys().cloned());
    candidate_paths.extend(baseline_entries.keys().cloned());
    candidate_paths.extend(pre_entries.keys().cloned());
    candidate_paths.extend(options.expected_sha256.keys().cloned());

    let mut conflicts = Vec::new();
    let mut to_write: Vec<(String, Vec<u8>, String)> = Vec::new();
    let mut to_remove: Vec<String> = Vec::new();

    for path in &candidate_paths {
        if !is_safe_rel_path(path) {
            continue;
        }
        let disk_path = rel_to_path(&layout.work_tree, path);
        let disk_bytes = fs::read(&disk_path).ok();
        let actual_sha = disk_bytes.as_deref().map(digest);

        let target_bytes = match target_entries.get(path) {
            Some(entry) => Some((read_blob_bytes(&layout, &entry.oid)?, entry.mode.clone())),
            None => None,
        };
        let target_sha = target_bytes.as_ref().map(|(bytes, _)| digest(bytes));

        let explicit_expected = options.expected_sha256.get(path);
        let baseline_sha = match baseline_entries.get(path) {
            Some(entry) => Some(digest(&read_blob_bytes(&layout, &entry.oid)?)),
            None => None,
        };

        let needs_change = actual_sha != target_sha;
        let expected_for_check = match explicit_expected {
            Some(expected) => expected.clone(),
            None => baseline_sha.clone(),
        };

        let has_conflict = match explicit_expected {
            Some(expected) => actual_sha != *expected,
            None => needs_change && actual_sha != baseline_sha,
        };

        if has_conflict {
            conflicts.push(FileConflict {
                path: path.clone(),
                expected_sha256: expected_for_check,
                actual_sha256: actual_sha.clone(),
                target_sha256: target_sha.clone(),
                target_content: bounded_preview(target_bytes.as_ref().map(|(b, _)| b.as_slice())),
                current_content: bounded_preview(disk_bytes.as_deref()),
            });
        }

        if needs_change {
            match target_bytes {
                Some((bytes, mode)) => to_write.push((path.clone(), bytes, mode)),
                None => {
                    if disk_path.exists() {
                        to_remove.push(path.clone());
                    }
                }
            }
        }
    }

    if !conflicts.is_empty() && !options.force {
        let _ = delete_ref_sync(root, &pre_rewind_ref);
        return Err(CheckpointError::Conflict(conflicts));
    }

    let mut restored = Vec::new();
    for (path, bytes, mode) in to_write {
        let abs = rel_to_path(&layout.work_tree, &path);
        write_file_atomic(&abs, &bytes, &mode)?;
        restored.push(path);
    }

    let mut removed = Vec::new();
    for path in to_remove {
        let abs = rel_to_path(&layout.work_tree, &path);
        if abs.exists() {
            fs::remove_file(&abs)?;
            removed.push(path);
        }
    }

    Ok(StagedRewind {
        pre_rewind_ref,
        report: RewindReport {
            mode: "atomic_git_ref".into(),
            degraded: false,
            reason: None,
            notice: None,
            target_ref: Some(target_ref.to_owned()),
            restored,
            removed,
            conflicts_overwritten: conflicts,
            worker_thread_id: Some(std::thread::current().id()),
        },
    })
}

fn rollback_applied_rewind_sync(
    root: &Path,
    pre_rewind_ref: &str,
    applied_target_ref: &str,
) -> Result<(), CheckpointError> {
    let Some(layout) = resolve_git_layout(root) else {
        return Ok(());
    };
    let pre_entries = list_tree_entries(&layout, pre_rewind_ref)?;
    let target_entries = list_tree_entries(&layout, applied_target_ref).unwrap_or_default();

    for (path, entry) in &pre_entries {
        if !is_safe_rel_path(path) {
            continue;
        }
        let bytes = read_blob_bytes(&layout, &entry.oid)?;
        let abs = rel_to_path(&layout.work_tree, path);
        write_file_atomic(&abs, &bytes, &entry.mode)?;
    }

    for path in target_entries.keys() {
        if !pre_entries.contains_key(path) && is_safe_rel_path(path) {
            let abs = rel_to_path(&layout.work_tree, path);
            if abs.exists() {
                let _ = fs::remove_file(&abs);
            }
        }
    }
    Ok(())
}

fn write_file_atomic(target: &Path, bytes: &[u8], mode: &str) -> Result<(), CheckpointError> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let staging = target.with_file_name(format!(
        ".{file_name}.miao-ckpt-{}-{seq}",
        std::process::id()
    ));
    fs::write(&staging, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if mode == "100755" {
            let _ = fs::set_permissions(&staging, fs::Permissions::from_mode(0o755));
        }
    }
    #[cfg(not(unix))]
    let _ = mode;
    fs::rename(&staging, target)?;
    Ok(())
}

fn gc_refs_sync(root: &Path, session: Option<&str>, policy: GcPolicy) -> usize {
    let Some(layout) = resolve_git_layout(root) else {
        return 0;
    };
    let mut deleted = 0usize;

    // 1. Per-session cap.
    if let Ok(session_refs) = list_turn_refs_sync(root, session) {
        for stale in session_refs.into_iter().skip(policy.max_refs_per_session) {
            if delete_ref_sync(root, &stale).is_ok() {
                deleted += 1;
            }
        }
    }

    // 2. Global repo cap across all `refs/miao/turn/*`.
    if let Ok(all_refs) = list_turn_refs_sync(root, None) {
        for stale in all_refs.into_iter().skip(policy.max_total_refs) {
            if delete_ref_sync(root, &stale).is_ok() {
                deleted += 1;
            }
        }
    }

    // Touch layout to ensure we checked a valid git repo.
    let _ = &layout.git_dir;
    deleted
}

impl Store {
    /// Capture a turn-level hidden Git ref checkpoint (`refs/miao/turn/*`) and
    /// persist its ledger metadata in one atomic boundary. If the SQLite write
    /// fails, the hidden ref is rolled back immediately. Outside a Git
    /// repository, records an explicit degraded checkpoint without touching
    /// workspace files.
    pub async fn capture_turn_checkpoint(
        &self,
        session: &str,
        boundary_seq: u64,
    ) -> Result<Value, Error> {
        let session_owned = session.to_owned();
        let (root, next_turn): (Option<String>, u64) = self
            .call(move |conn| {
                let root: Option<String> = conn
                    .query_row(
                        "SELECT root FROM engine_location WHERE session_id=?1",
                        [&session_owned],
                        |row| row.get(0),
                    )
                    .optional()?;
                let last_turn: u64 = conn
                    .query_row(
                        "SELECT COALESCE(MAX(turn), 0) FROM engine_turn_checkpoint WHERE session_id=?1",
                        [&session_owned],
                        |row| row.get(0),
                    )
                    .unwrap_or(0);
                Ok((root, last_turn + 1))
            })
            .await?;

        let Some(root) = root else {
            return Ok(json!({
                "status": "degraded",
                "degraded": true,
                "reason": "no_location",
                "message": "Session has no workspace location; file checkpoints are disabled.",
            }));
        };

        let store_clone = self.clone();
        let session_for_ledger = session.to_owned();
        let (outcome, _) = capture_turn_atomic(
            PathBuf::from(root),
            Some(session.to_owned()),
            next_turn,
            GcPolicy::default(),
            move |outcome| async move {
                let outcome_for_db = outcome.clone();
                store_clone
                    .call(move |conn| {
                        let tx = write_tx(conn)?;
                        match &outcome_for_db {
                            CaptureOutcome::Captured(snap) => {
                                tx.execute(
                                    "INSERT OR REPLACE INTO engine_turn_checkpoint(session_id,boundary_seq,turn,git_ref,commit_sha,tree_sha,degraded,reason,created_at_ms) VALUES(?1,?2,?3,?4,?5,?6,0,NULL,?7)",
                                    params![
                                        session_for_ledger,
                                        boundary_seq as i64,
                                        snap.turn as i64,
                                        snap.git_ref,
                                        snap.commit_sha,
                                        snap.tree_sha,
                                        snap.created_at_ms as i64,
                                    ],
                                )?;
                                append(
                                    &tx,
                                    &session_for_ledger,
                                    "checkpoint.captured",
                                    json!({
                                        "boundary_seq": boundary_seq,
                                        "turn": snap.turn,
                                        "git_ref": snap.git_ref,
                                        "commit_sha": snap.commit_sha,
                                        "tree_sha": snap.tree_sha,
                                        "files": snap.files,
                                    }),
                                )?;
                            }
                            CaptureOutcome::Degraded { reason, message } => {
                                let created = now_ms();
                                tx.execute(
                                    "INSERT OR REPLACE INTO engine_turn_checkpoint(session_id,boundary_seq,turn,git_ref,commit_sha,tree_sha,degraded,reason,created_at_ms) VALUES(?1,?2,?3,NULL,NULL,NULL,1,?4,?5)",
                                    params![
                                        session_for_ledger,
                                        boundary_seq as i64,
                                        next_turn as i64,
                                        reason,
                                        created as i64,
                                    ],
                                )?;
                                append(
                                    &tx,
                                    &session_for_ledger,
                                    "checkpoint.degraded",
                                    json!({
                                        "boundary_seq": boundary_seq,
                                        "turn": next_turn,
                                        "reason": reason,
                                        "message": message,
                                    }),
                                )?;
                            }
                        }
                        tx.commit()?;
                        Ok(())
                    })
                    .await
                    .map_err(|err| CheckpointError::Ledger(err.to_string()))
            },
        )
        .await
        .map_err(CheckpointError::into_protocol_error)?;

        match outcome {
            CaptureOutcome::Captured(snap) => Ok(json!({
                "status": "captured",
                "degraded": false,
                "boundary_seq": boundary_seq,
                "turn": snap.turn,
                "git_ref": snap.git_ref,
                "commit_sha": snap.commit_sha,
                "tree_sha": snap.tree_sha,
                "files": snap.files,
            })),
            CaptureOutcome::Degraded { reason, message } => Ok(json!({
                "status": "degraded",
                "degraded": true,
                "boundary_seq": boundary_seq,
                "turn": next_turn,
                "reason": reason,
                "message": message,
            })),
        }
    }

    /// List all turn checkpoints recorded for a Session.
    pub async fn list_turn_checkpoints(&self, session: &str) -> Result<Value, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT boundary_seq,turn,git_ref,commit_sha,tree_sha,degraded,reason,created_at_ms
                 FROM engine_turn_checkpoint
                 WHERE session_id=?1
                 ORDER BY turn ASC",
            )?;
            let rows = stmt
                .query_map([&session], |row| {
                    Ok(json!({
                        "boundary_seq": row.get::<_, u64>(0)?,
                        "turn": row.get::<_, u64>(1)?,
                        "git_ref": row.get::<_, Option<String>>(2)?,
                        "commit_sha": row.get::<_, Option<String>>(3)?,
                        "tree_sha": row.get::<_, Option<String>>(4)?,
                        "degraded": row.get::<_, i64>(5)? != 0,
                        "reason": row.get::<_, Option<String>>(6)?,
                        "created_at_ms": row.get::<_, u64>(7)?,
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(json!({
                "session_id": session,
                "checkpoints": rows,
            }))
        })
        .await
    }

    /// Atomically rewind workspace files (from a hidden `refs/miao/turn/*` ref)
    /// and conversation history in one transaction boundary.
    ///
    /// - Outside a Git repo: explicitly degrades to conversation-only rewind
    ///   and returns `degraded: true` with an explanatory `notice`.
    /// - Inside a Git repo: detects SHA-256 conflicts against the baseline
    ///   checkpoint ref and refuses (reporting both sides) unless `force` is
    ///   true; if the ledger write fails, workspace files are restored from a
    ///   safety pre-rewind ref so files and conversation never diverge.
    pub async fn rewind_turn_checkpoint(
        &self,
        session: &str,
        boundary_seq: Option<u64>,
        checkpoint: Option<&str>,
        force: bool,
    ) -> Result<Value, Error> {
        let session_owned = session.to_owned();
        let checkpoint_owned = checkpoint.map(str::to_owned);

        let (root, from_seq, target_ref, baseline_ref): (
            Option<String>,
            u64,
            Option<String>,
            Option<String>,
        ) = self
            .call(move |conn| {
                let running: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM engine_run WHERE session_id=?1 AND state='running')",
                    [&session_owned],
                    |row| row.get(0),
                )?;
                if running {
                    return Err(Error::Invalid("checkpoint rewind requires an idle Session".into()));
                }
                let root: Option<String> = conn
                    .query_row(
                        "SELECT root FROM engine_location WHERE session_id=?1",
                        [&session_owned],
                        |row| row.get(0),
                    )
                    .optional()?;

                let (lookup_seq, from_seq) = match (boundary_seq, checkpoint_owned.as_deref()) {
                    (Some(seq), _) => {
                        let is_user: bool = conn
                            .query_row(
                                "SELECT EXISTS(SELECT 1 FROM engine_message WHERE session_id=?1 AND seq=?2 AND role='user')",
                                params![session_owned, seq as i64],
                                |row| row.get(0),
                            )
                            .unwrap_or(false);
                        let from = if is_user { seq } else { seq.saturating_add(1) };
                        (seq, from)
                    }
                    (None, Some(cp)) => {
                        if cp.is_empty() || cp.len() > 256 {
                            return Err(Error::Invalid("invalid revert checkpoint".into()));
                        }
                        let seq: u64 = conn
                            .query_row(
                                "SELECT seq FROM engine_message WHERE session_id=?1 AND checkpoint=?2 AND role='user'",
                                params![session_owned, cp],
                                |row| row.get(0),
                            )
                            .optional()?
                            .ok_or_else(|| Error::Invalid("revert checkpoint not found".into()))?;
                        (seq, seq)
                    }
                    (None, None) => {
                        return Err(Error::Invalid(
                            "checkpoint rewind requires boundary_seq or checkpoint".into(),
                        ));
                    }
                };

                let target_ref: Option<String> = conn
                    .query_row(
                        "SELECT git_ref FROM engine_turn_checkpoint
                         WHERE session_id=?1 AND boundary_seq<=?2 AND git_ref IS NOT NULL
                         ORDER BY boundary_seq DESC, turn DESC LIMIT 1",
                        params![session_owned, lookup_seq as i64],
                        |row| row.get(0),
                    )
                    .optional()?
                    .flatten();

                let baseline_ref: Option<String> = conn
                    .query_row(
                        "SELECT git_ref FROM engine_turn_checkpoint
                         WHERE session_id=?1 AND git_ref IS NOT NULL
                         ORDER BY turn DESC LIMIT 1",
                        [&session_owned],
                        |row| row.get(0),
                    )
                    .optional()?
                    .flatten();

                Ok((root, from_seq, target_ref, baseline_ref))
            })
            .await?;

        let store_for_rewind = self.clone();
        let session_for_rewind = session.to_owned();
        let checkpoint_for_event = checkpoint.map(str::to_owned);

        let ledger_rewind = move || async move {
            store_for_rewind
                .call(move |conn| {
                    let tx = write_tx(conn)?;
                    let running: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM engine_run WHERE session_id=?1 AND state='running')",
                        [&session_for_rewind],
                        |row| row.get(0),
                    )?;
                    if running {
                        return Err(Error::Invalid(
                            "checkpoint rewind requires an idle Session".into(),
                        ));
                    }
                    let reverted = tx.execute(
                        "UPDATE engine_message SET reverted=1 WHERE session_id=?1 AND seq>=?2 AND reverted=0",
                        params![session_for_rewind, from_seq as i64],
                    )?;
                    tx.execute(
                        "DELETE FROM engine_compaction WHERE session_id=?1 AND through_seq>=?2",
                        params![session_for_rewind, from_seq as i64],
                    )?;
                    append(
                        &tx,
                        &session_for_rewind,
                        "session.reverted",
                        json!({
                            "checkpoint": checkpoint_for_event,
                            "from_seq": from_seq,
                            "reverted": reverted,
                        }),
                    )?;
                    recompute_preview(&tx, &session_for_rewind)?;
                    tx.commit()?;
                    Ok(reverted)
                })
                .await
                .map_err(|err| CheckpointError::Ledger(err.to_string()))
        };

        let Some(root) = root else {
            let reverted = ledger_rewind()
                .await
                .map_err(CheckpointError::into_protocol_error)?;
            return Ok(json!({
                "mode": "conversation_only",
                "degraded": true,
                "reason": "no_location",
                "notice": "Session has no workspace location; rewound conversation history only.",
                "from_seq": from_seq,
                "reverted": reverted,
                "restored": [],
                "removed": [],
                "conflicts_overwritten": [],
            }));
        };

        let (report, reverted) = rewind_turn_atomic(
            PathBuf::from(root),
            Some(session.to_owned()),
            target_ref,
            RewindOptions {
                force,
                baseline_ref,
                ..Default::default()
            },
            ledger_rewind,
        )
        .await
        .map_err(CheckpointError::into_protocol_error)?;

        Ok(json!({
            "mode": report.mode,
            "degraded": report.degraded,
            "reason": report.reason,
            "notice": report.notice,
            "target_ref": report.target_ref,
            "from_seq": from_seq,
            "reverted": reverted,
            "restored": report.restored,
            "removed": report.removed,
            "conflicts_overwritten": report.conflicts_overwritten,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = ProcessCommand::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "test")
            .env("GIT_AUTHOR_EMAIL", "test@local")
            .env("GIT_COMMITTER_NAME", "test")
            .env("GIT_COMMITTER_EMAIL", "test@local")
            .output()
            .expect("git command should run");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn init_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-b", "main"]);
        git(dir.path(), &["config", "core.autocrlf", "false"]);
        fs::write(dir.path().join("hello.txt"), "initial\n").unwrap();
        git(dir.path(), &["add", "hello.txt"]);
        git(dir.path(), &["commit", "-m", "initial"]);
        dir
    }

    /// Gate 1: Zero pollution — `git status --porcelain` and `refs/heads/*` stay
    /// untouched while hidden `refs/miao/turn/*` exist.
    #[tokio::test]
    async fn zero_workspace_and_branch_pollution() {
        let dir = init_repo();
        let before_status = git(dir.path(), &["status", "--porcelain"]);
        let before_branches = git(dir.path(), &["for-each-ref", "refs/heads"]);

        let outcome = capture_turn(dir.path().to_path_buf(), Some("s1".into()), 1)
            .await
            .unwrap();
        let CaptureOutcome::Captured(snap1) = outcome else {
            panic!("expected captured git ref");
        };
        assert_eq!(snap1.git_ref, "refs/miao/turn/s1-1");
        assert!(!dir.path().join(LEGACY_CHECKPOINTS_DIR).exists());

        // Modify file and capture turn 2.
        fs::write(dir.path().join("hello.txt"), "turn 2 content\n").unwrap();
        let CaptureOutcome::Captured(_snap2) =
            capture_turn(dir.path().to_path_buf(), Some("s1".into()), 2)
                .await
                .unwrap()
        else {
            panic!("expected captured git ref");
        };

        // Rewind to turn 1 atomically.
        let (report, ()) = rewind_turn_atomic(
            dir.path().to_path_buf(),
            Some("s1".into()),
            Some(snap1.git_ref.clone()),
            RewindOptions::default(),
            || async { Ok(()) },
        )
        .await
        .unwrap();
        assert!(!report.degraded);
        assert_eq!(report.mode, "atomic_git_ref");
        assert_eq!(
            fs::read_to_string(dir.path().join("hello.txt")).unwrap(),
            "initial\n"
        );

        let after_status = git(dir.path(), &["status", "--porcelain"]);
        let after_branches = git(dir.path(), &["for-each-ref", "refs/heads"]);
        let miao_refs = git(
            dir.path(),
            &["for-each-ref", "--format=%(refname)", "refs/miao"],
        );

        assert_eq!(before_status, after_status);
        assert_eq!(before_branches, after_branches);
        assert!(miao_refs.contains("refs/miao/turn/s1-1"));
        assert!(!after_branches.contains("refs/miao"));
        assert!(!dir.path().join(LEGACY_CHECKPOINTS_DIR).exists());
    }

    /// Gate 2: Atomicity — injected ledger write failure rolls back the hidden
    /// ref on capture, and restores workspace files + cleans up temp ref on rewind.
    #[tokio::test]
    async fn atomic_rollback_on_ledger_failure() {
        let dir = init_repo();

        // 2a. Capture ledger failure deletes the newly created hidden ref.
        let err = capture_turn_atomic(
            dir.path().to_path_buf(),
            Some("s1".into()),
            1,
            GcPolicy::default(),
            |_| async {
                Err::<(), _>(CheckpointError::Ledger(
                    "injected ledger write failure".into(),
                ))
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, CheckpointError::Ledger(_)));
        let refs_after_failed_capture = git(
            dir.path(),
            &["for-each-ref", "--format=%(refname)", "refs/miao"],
        );
        assert!(
            refs_after_failed_capture.trim().is_empty(),
            "failed capture must leave no orphan ref, got: {refs_after_failed_capture}"
        );

        // 2b. Successful turn 1 & turn 2, then injected ledger failure during rewind.
        let (CaptureOutcome::Captured(snap1), ()) = capture_turn_atomic(
            dir.path().to_path_buf(),
            Some("s1".into()),
            1,
            GcPolicy::default(),
            |_| async { Ok(()) },
        )
        .await
        .unwrap() else {
            panic!("expected captured");
        };
        fs::write(dir.path().join("hello.txt"), "turn 2 content\n").unwrap();
        fs::write(dir.path().join("added.txt"), "new file in turn 2\n").unwrap();
        let _ = capture_turn_atomic(
            dir.path().to_path_buf(),
            Some("s1".into()),
            2,
            GcPolicy::default(),
            |_| async { Ok(()) },
        )
        .await
        .unwrap();

        let rewind_err = rewind_turn_atomic(
            dir.path().to_path_buf(),
            Some("s1".into()),
            Some(snap1.git_ref.clone()),
            RewindOptions::default(),
            || async {
                Err::<(), _>(CheckpointError::Ledger(
                    "injected rewind ledger failure".into(),
                ))
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(rewind_err, CheckpointError::Ledger(_)));

        // Workspace files must be restored to their pre-rewind (turn 2) state!
        assert_eq!(
            fs::read_to_string(dir.path().join("hello.txt")).unwrap(),
            "turn 2 content\n"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("added.txt")).unwrap(),
            "new file in turn 2\n"
        );
        // Temporary pre-rewind ref must be cleaned up.
        let pre_refs = git(
            dir.path(),
            &["for-each-ref", "--format=%(refname)", PRE_REWIND_PREFIX],
        );
        assert!(pre_refs.trim().is_empty());
    }

    /// Gate 3: Conflict detection — when on-disk SHA-256 diverges from expected
    /// baseline/target, rewind refuses and reports both sides' hashes & contents.
    #[tokio::test]
    async fn conflict_refuses_and_reports_both_sides() {
        let dir = init_repo();
        let CaptureOutcome::Captured(snap1) =
            capture_turn(dir.path().to_path_buf(), Some("s1".into()), 1)
                .await
                .unwrap()
        else {
            panic!("expected captured");
        };

        // Simulate an external edit not captured by any session turn.
        fs::write(dir.path().join("hello.txt"), "external user edit\n").unwrap();

        let err = rewind_turn_atomic(
            dir.path().to_path_buf(),
            Some("s1".into()),
            Some(snap1.git_ref.clone()),
            RewindOptions::default(),
            || async { Ok(()) },
        )
        .await
        .unwrap_err();

        let CheckpointError::Conflict(conflicts) = err else {
            panic!("expected conflict error, got {err:?}");
        };
        assert_eq!(conflicts.len(), 1);
        let c = &conflicts[0];
        assert_eq!(c.path, "hello.txt");
        assert_eq!(c.target_content.as_deref(), Some("initial\n"));
        assert_eq!(c.current_content.as_deref(), Some("external user edit\n"));
        assert_ne!(c.actual_sha256, c.target_sha256);
        assert_eq!(c.expected_sha256, c.target_sha256);

        // Disk file must remain untouched after conflict refusal.
        assert_eq!(
            fs::read_to_string(dir.path().join("hello.txt")).unwrap(),
            "external user edit\n"
        );

        // Force rewind succeeds and records the overwritten conflict.
        let (report, ()) = rewind_turn_atomic(
            dir.path().to_path_buf(),
            Some("s1".into()),
            Some(snap1.git_ref),
            RewindOptions {
                force: true,
                ..Default::default()
            },
            || async { Ok(()) },
        )
        .await
        .unwrap();
        assert_eq!(report.conflicts_overwritten.len(), 1);
        assert_eq!(
            fs::read_to_string(dir.path().join("hello.txt")).unwrap(),
            "initial\n"
        );
    }

    /// Gate 4: Async offloading & bounded GC — snapshot writes execute on a
    /// `spawn_blocking` thread (never the coordinator thread) and GC prunes
    /// older hidden refs asynchronously.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn snapshot_runs_off_coordinator_thread_and_gc_bounds_refs() {
        let dir = init_repo();
        let caller_thread = std::thread::current().id();

        for turn in 1..=6u64 {
            fs::write(dir.path().join("hello.txt"), format!("v{turn}\n")).unwrap();
            let CaptureOutcome::Captured(snap) =
                capture_turn(dir.path().to_path_buf(), Some("s1".into()), turn)
                    .await
                    .unwrap()
            else {
                panic!("expected captured");
            };
            assert_ne!(
                snap.worker_thread_id,
                Some(caller_thread),
                "snapshot I/O must run on spawn_blocking, not coordinator thread"
            );
            // Distinct committer timestamp ordering isn't required to prune to cap,
            // just that total count is bounded.
        }

        let deleted = spawn_gc(
            dir.path().to_path_buf(),
            Some("s1".into()),
            GcPolicy {
                max_refs_per_session: 3,
                max_total_refs: 3,
            },
        )
        .await
        .unwrap();
        assert_eq!(deleted, 3);
        let remaining = list_turn_refs(dir.path().to_path_buf(), Some("s1".into()))
            .await
            .unwrap();
        assert_eq!(remaining.len(), 3);
    }

    /// Gate 5: Non-Git directory graceful degradation — explicit degraded
    /// answer, zero `.miao/checkpoints/` pollution, and conversation-only
    /// rewind still executes.
    #[tokio::test]
    async fn non_git_directory_degrades_to_conversation_only() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("note.txt"), "untouched\n").unwrap();

        let capture = capture_turn(dir.path().to_path_buf(), Some("s1".into()), 1)
            .await
            .unwrap();
        assert!(matches!(
            capture,
            CaptureOutcome::Degraded { ref reason, .. } if reason == "not_a_git_repository"
        ));
        assert!(!dir.path().join(LEGACY_CHECKPOINTS_DIR).exists());

        let mut ledger_rewound = false;
        let (report, rewound_count) = rewind_turn_atomic(
            dir.path().to_path_buf(),
            Some("s1".into()),
            None,
            RewindOptions::default(),
            || {
                ledger_rewound = true;
                async { Ok(2usize) }
            },
        )
        .await
        .unwrap();

        assert!(ledger_rewound);
        assert_eq!(rewound_count, 2);
        assert!(report.degraded);
        assert_eq!(report.mode, "conversation_only");
        assert_eq!(report.reason.as_deref(), Some("not_a_git_repository"));
        assert!(report.notice.is_some());
        assert!(report.restored.is_empty());
        assert_eq!(
            fs::read_to_string(dir.path().join("note.txt")).unwrap(),
            "untouched\n"
        );
    }
}
