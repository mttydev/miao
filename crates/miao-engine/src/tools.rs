mod command_reference;
use crate::{
    edit_recovery::Snapshots,
    file_mutation::{apply, Mutation},
    mcp,
    permission::{digest, Access, Policy},
    process,
    protocol::ToolDefinition,
    search,
};
use cap_std::{ambient_authority, fs::Dir};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock as StdRwLock},
};
use tokio::io::AsyncReadExt;
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;

#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("interrupted")]
    Interrupted,
    #[error("invalid tool input")]
    InvalidInput,
    /// The same rejection, carrying the reason. A bare "invalid tool input"
    /// leaves the model nothing to correct, so it resends the same call; every
    /// rejection that a caller can actually fix belongs here.
    #[error("invalid tool input: {0}")]
    InvalidArgs(String),
    #[error("tool is not available")]
    Unsupported,
    #[error("external tool: {0}")]
    External(String),
    #[error("context exceeds 64 KiB budget")]
    ContextBudget,
    #[error("path is outside the configured workspace; writes stay inside it, while reads need readScope \"host\" or a read-only reference")]
    OutsideWorkspace,
    #[error("file must be regular UTF-8 text of at most 32768 bytes")]
    InvalidFile,
    #[error("resource changed after authorization")]
    ResourceChanged,
    #[error("engine storage is a protected resource")]
    ProtectedResource,
    #[error("file content changed or expected fingerprint does not match")]
    StaleFile,
    #[error("file is {0} bytes, above the 32768-byte whole-file bound; pass a 1-based offset and a line limit to read one window")]
    TooLarge(usize),
    #[error("the file drifted since the read and recovery was {0}")]
    StaleEditRecovery(&'static str),
    #[error("old_string is absent or ambiguous; use an exact match or replace_all")]
    AmbiguousEdit,
    /// A fuzzy-recovery rejection that names its candidate regions, so one
    /// corrected retry can succeed without a separate read turn.
    #[error("{0}")]
    AmbiguousFuzzy(String),
    /// A blocking worker was cancelled because the process is shutting down.
    /// The requested path is not at fault, so a caller restoring many rows
    /// stops the walk instead of reporting each Session.
    #[error("engine is shutting down")]
    ShuttingDown,
    #[error("file IO failed: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadInput {
    path: String,
    offset: Option<usize>,
    limit: Option<usize>,
    /// PDF only: a 1-based selection such as `1-3,5`. Omit for the first ten.
    pages: Option<String>,
}

/// A ranged read returns at most this many lines, and never more than the
/// whole-file byte bound, so one window cannot flood the context.
const MAX_READ_LINES: usize = 2000;

/// What a delivered read looked like: the request form, normalized so
/// `{"offset":2}` and `{"offset":2,"limit":2000}` are the same window.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadForm {
    Whole,
    Window { offset: usize, limit: usize },
}

struct ReadDelivery {
    form: ReadForm,
    fingerprint: String,
}

/// One session's delivered reads (TOOL-01): what each path delivered, in
/// which form, at which fingerprint. An exact re-request of unchanged
/// content is a duplicate delivery and is answered with the fingerprint
/// instead of paying the payload again; a different window, or changed
/// content, always delivers -- that is the way back when an earlier read
/// left the context. The totals are the measurement behind "no repeated
/// full-file reads": reads, duplicates, and the bytes each side of that
/// line cost.
#[derive(Default)]
struct SessionReads {
    deliveries: std::collections::HashMap<String, Vec<ReadDelivery>>,
    reads: usize,
    duplicate_reads: usize,
    bytes_delivered: u64,
    bytes_saved: u64,
}

/// Keyed by session: a runtime's tools serve every session in the process,
/// so dedup must never match one session's re-read against another
/// session's delivery.
#[derive(Default)]
struct ReadLedger {
    sessions: std::collections::HashMap<String, SessionReads>,
}

/// The scope context assembly probes with: its reads repeat every turn and
/// exist to build the prompt, not for the model, so they never record and
/// never stub. The NUL prefix cannot collide with a session id.
pub const PROBE_READ_SCOPE: &str = "\0context-probes";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillInput {
    name: String,
}

impl SkillInput {
    fn parse(input: Value) -> Result<Self, ToolError> {
        let input: Self = serde_json::from_value(input).map_err(|_| ToolError::InvalidInput)?;
        if input.name.is_empty()
            || input.name.len() > 64
            || input.name.chars().any(|character| character.is_control())
        {
            return Err(ToolError::InvalidInput);
        }
        Ok(input)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListInput {
    #[serde(default = "root_path")]
    path: String,
    #[serde(default = "list_limit")]
    limit: usize,
}
fn root_path() -> String {
    ".".into()
}
fn list_limit() -> usize {
    100
}

pub struct Prepared {
    name: String,
    input: Value,
    path: PathBuf,
    resource: String,
    /// Workspace-relative paths a multi-file tool touches. Every entry is
    /// evaluated against policy; a single deny rejects the whole call.
    targets: Vec<String>,
    access: Access,
    batchable_read: bool,
    select: Option<Vec<String>>,
}
impl Prepared {
    pub fn batchable_read(&self) -> bool {
        self.batchable_read
    }
    pub(crate) fn resolved_path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn input(&self) -> &Value {
        &self.input
    }
    pub fn resource(&self) -> &str {
        &self.resource
    }
    pub fn targets(&self) -> &[String] {
        &self.targets
    }
    pub fn access(&self) -> Access {
        self.access
    }
}

/// Capability gates the runtime derives from the permission policy. Kept in a
/// shared cell so a configuration reload swaps the whole set at once: a
/// tightened policy left running beside the gates it was meant to replace
/// would describe permissions it does not enforce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gates {
    pub writes: bool,
    pub process: bool,
    pub process_network: bool,
    pub process_sandbox: bool,
    pub background: bool,
    pub delegation: bool,
    pub wakeup: bool,
    pub cron: bool,
}

impl Gates {
    /// The gates a policy implies. `runner` says whether a sandbox runner is
    /// configured: process tools fail closed without one, and background tools
    /// fail closed without process, so both depend on it.
    pub(crate) fn derive(policy: &Policy, runner: bool) -> Self {
        let process = policy.process_enabled() && runner && process::enforced();
        Self {
            writes: policy.writes_enabled(),
            process,
            process_network: policy.process_network(),
            process_sandbox: policy.process_sandbox(),
            background: policy.background_enabled() && process,
            delegation: policy.subagents_enabled(),
            wakeup: policy.wakeup_enabled(),
            cron: policy.cron_enabled(),
        }
    }
}

/// `canonicalize` on Windows yields a verbatim path (`\\?\C:\...`) that never
/// prefix-matches the plain workspace root spelling. Strip it so containment
/// comparisons see one spelling on every platform.
pub(crate) fn canonical_plain(path: std::path::PathBuf) -> std::path::PathBuf {
    // String-level strip: `Path::strip_prefix` matches by components and can
    // never match the verbatim prefix, which lives inside the first component.
    #[cfg(windows)]
    {
        let text = path.as_os_str().to_string_lossy();
        if let Some(stripped) = text.strip_prefix(r"\\?\UNC\") {
            return std::path::PathBuf::from(format!(r"\\{stripped}"));
        }
        if let Some(stripped) = text.strip_prefix(r"\\?\") {
            return std::path::PathBuf::from(stripped.to_string());
        }
    }
    path
}

#[derive(Clone)]
pub struct Tools {
    root: PathBuf,
    directory: Arc<Dir>,
    /// The engine's directory handle, restored when a scoped clone names a
    /// Session that has not been placed in a worktree.
    base_directory: Arc<Dir>,
    /// The checkout this engine was opened on. A Session's clone may point at
    /// a worktree, but commands that address the project rather than one
    /// Session's files still use this root.
    base_root: PathBuf,
    /// Per-Session working roots. The map is shared by every clone, so a
    /// placement change is visible to the next tool call without rebuilding
    /// the runtime.
    session_roots: Arc<StdRwLock<HashMap<String, SessionRoot>>>,
    /// The main checkout when this clone works in a linked worktree. A command
    /// that would redirect git into it is refused: the checkout belongs to the
    /// Session that holds its lease.
    main_checkout: Option<PathBuf>,
    gate: Arc<RwLock<()>>,
    gates: Arc<StdRwLock<Gates>>,
    /// `sandbox.writable_roots`: extra directories a confined command may
    /// write. Kept beside `gates` rather than inside it because `Gates` is
    /// `Copy` and this is not; a reload replaces both the same way.
    writable_roots: Arc<StdRwLock<Arc<Vec<PathBuf>>>>,
    product_tools: Arc<StdRwLock<Vec<ToolDefinition>>>,
    runner: Option<Arc<PathBuf>>,
    protected: Vec<PathBuf>,
    private_store: Option<PathBuf>,
    /// The engine ledger a worktree removal consults before it strands a
    /// Session. Unset means the removal refuses rather than guessing.
    ledger: Option<PathBuf>,
    mcp: Option<Arc<mcp::Registry>>,
    acp: Option<Arc<crate::acp_client::Registry>>,
    web: Arc<StdRwLock<Option<Arc<crate::web::Client>>>>,
    worker: Option<Arc<crate::worker::Registry>>,
    lsp: Option<Arc<crate::lsp::Registry>>,
    /// The context-carrying configuration below is reloadable: a reload swaps
    /// the whole `Arc`, so a turn that already took its snapshot keeps it and
    /// the next turn reads the new one.
    formatter: Arc<StdRwLock<Option<Arc<crate::formatter::Registry>>>>,
    context_sources: Arc<StdRwLock<Arc<Vec<crate::context::Source>>>>,
    workspace_instructions: bool,
    skill_directories: Arc<StdRwLock<Arc<Vec<crate::context::SkillDirectory>>>>,
    references: Arc<StdRwLock<Arc<ReferenceScope>>>,
    hooks: Arc<StdRwLock<Arc<Vec<crate::hooks::Hook>>>>,
    edit_snapshots: Arc<std::sync::Mutex<Snapshots>>,
    read_ledger: Arc<std::sync::Mutex<ReadLedger>>,
    /// Which session's deliveries this clone reads and records. Empty is the
    /// direct-caller scope; the runtime scopes every model-driven call.
    read_scope: String,
    /// How far the read tools may reach (product `readScope`). The write
    /// boundary and a process tool's working directory never consult it.
    file_reads: Arc<StdRwLock<crate::permission::ReadScope>>,
    /// VAL-04 ablation switch: `false` answers every read with the payload
    /// again instead of answering an exact repeat with its earlier delivery.
    minimal_reads: bool,
    edit_recovery: bool,
    short_anchors: bool,
    batch_edit: bool,
    lsp_diagnostics: bool,
    codegraph: bool,
    compact_disclosure: bool,
    disclosure_escalation: Arc<std::sync::Mutex<crate::tool_catalog::EscalationTracker>>,
    mcp_disclosure: crate::mcp::Disclosure,
    mcp_disclosure_allowlist: std::collections::BTreeSet<String>,
}

#[derive(Clone)]
struct SessionRoot {
    root: PathBuf,
    directory: Arc<Dir>,
    main_checkout: Option<PathBuf>,
}

#[derive(Default)]
struct ReferenceScope {
    references: Arc<Vec<crate::context::Reference>>,
    roots: Arc<Vec<PathBuf>>,
}

/// Take one consistent snapshot of a reloadable collection. A reload replaces
/// the whole `Arc`, so whoever holds a snapshot keeps the values it began with.
fn snapshot<T>(cell: &StdRwLock<Arc<Vec<T>>>) -> Arc<Vec<T>> {
    cell.read().unwrap_or_else(|held| held.into_inner()).clone()
}

fn replace<T>(cell: &StdRwLock<Arc<Vec<T>>>, value: Vec<T>) {
    *cell.write().unwrap_or_else(|held| held.into_inner()) = Arc::new(value);
}

/// Validate references and resolve the exact read scope they grant. Startup
/// and a reload both go through here, so the two cannot derive different
/// scopes from the same list.
pub(crate) fn resolve_references(
    references: Vec<crate::context::Reference>,
) -> Result<(Vec<crate::context::Reference>, Vec<PathBuf>), ToolError> {
    crate::context::validate_references(&references)?;
    let mut roots = Vec::new();
    for reference in &references {
        let canonical = canonical_plain(
            std::fs::canonicalize(&reference.path).map_err(|_| ToolError::InvalidInput)?,
        );
        // A file reference authorizes that exact file, not its siblings.
        // Directory references retain their explicitly granted subtree.
        if !roots.contains(&canonical) {
            roots.push(canonical);
        }
    }
    Ok((references, roots))
}

/// A blocking worker runs a filesystem syscall off the async threads. When the
/// runtime shuts down it cancels that worker instead of running it, and the
/// cancellation says nothing about the requested path.
fn blocking_failure(error: tokio::task::JoinError) -> ToolError {
    if error.is_cancelled() {
        ToolError::ShuttingDown
    } else {
        ToolError::Io(std::io::Error::other("directory worker failed"))
    }
}

impl Tools {
    pub async fn new(root: impl AsRef<Path>) -> Result<Self, ToolError> {
        // Re-resolve through placement's canonical spelling so the root here
        // matches the ledger name storage derived, verbatim prefix included
        // on Windows.
        let root = crate::placement::canonical(root.as_ref());
        if !tokio::fs::metadata(&root).await?.is_dir() {
            return Err(ToolError::InvalidInput);
        }
        if root.to_str().is_none() {
            return Err(ToolError::InvalidInput);
        }
        let path = root.clone();
        let directory =
            tokio::task::spawn_blocking(move || Dir::open_ambient_dir(path, ambient_authority()))
                .await
                .map_err(|_| ToolError::Io(std::io::Error::other("directory worker failed")))??;
        let directory = Arc::new(directory);
        Ok(Self {
            base_root: root.clone(),
            root,
            base_directory: directory.clone(),
            directory,
            session_roots: Arc::new(StdRwLock::new(HashMap::new())),
            main_checkout: None,
            gate: Arc::new(RwLock::new(())),
            gates: Arc::new(StdRwLock::new(Gates {
                writes: false,
                process: false,
                process_network: false,
                process_sandbox: true,
                background: false,
                delegation: false,
                wakeup: false,
                cron: false,
            })),
            writable_roots: Arc::new(StdRwLock::new(Arc::new(Vec::new()))),
            runner: None,
            protected: vec![],
            private_store: None,
            ledger: None,
            mcp: None,
            acp: None,
            web: Arc::new(StdRwLock::new(None)),
            worker: None,
            lsp: None,
            formatter: Arc::new(StdRwLock::new(None)),
            context_sources: Arc::new(StdRwLock::new(Arc::new(vec![]))),
            workspace_instructions: true,
            skill_directories: Arc::new(StdRwLock::new(Arc::new(vec![]))),
            references: Arc::new(StdRwLock::new(Arc::new(ReferenceScope::default()))),
            hooks: Arc::new(StdRwLock::new(Arc::new(vec![]))),
            edit_snapshots: Arc::new(std::sync::Mutex::new(Snapshots::new())),
            read_ledger: Arc::new(std::sync::Mutex::new(ReadLedger::default())),
            read_scope: String::new(),
            file_reads: Arc::new(StdRwLock::new(crate::permission::ReadScope::Host)),
            minimal_reads: true,
            edit_recovery: true,
            short_anchors: true,
            batch_edit: true,
            lsp_diagnostics: true,
            codegraph: false,
            compact_disclosure: false,
            disclosure_escalation: Arc::new(std::sync::Mutex::new(
                crate::tool_catalog::EscalationTracker::default(),
            )),
            mcp_disclosure: crate::mcp::Disclosure::default(),
            mcp_disclosure_allowlist: std::collections::BTreeSet::new(),
            product_tools: Arc::new(StdRwLock::new(Vec::new())),
        })
    }

    /// The read ledger's totals for this clone's scope: how many reads ran,
    /// how many were duplicates of unchanged content, and the payload bytes
    /// each side of that line cost, plus the unique deliveries per path.
    pub fn read_ledger(&self) -> Value {
        let ledger = self
            .read_ledger
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        let empty = SessionReads::default();
        let session = ledger
            .sessions
            .get(self.read_scope.as_str())
            .unwrap_or(&empty);
        let paths = session
            .deliveries
            .iter()
            .map(|(path, deliveries)| (path.clone(), json!(deliveries.len())))
            .collect::<serde_json::Map<String, Value>>();
        json!({
            "reads": session.reads,
            "duplicate_reads": session.duplicate_reads,
            "bytes_delivered": session.bytes_delivered,
            "bytes_saved": session.bytes_saved,
            "paths": paths,
        })
    }

    /// Scope this clone's ledger to one session: duplicate-delivery
    /// detection is per session, never across sessions sharing a runtime.
    pub fn with_read_scope(mut self, session: &str) -> Self {
        self.read_scope = session.to_owned();
        let placed = self
            .session_roots
            .read()
            .unwrap_or_else(|held| held.into_inner())
            .get(session)
            .cloned();
        if let Some(placed) = placed {
            self.root = placed.root;
            self.directory = placed.directory;
            self.main_checkout = placed.main_checkout;
        } else {
            self.root = self.base_root.clone();
            self.directory = self.base_directory.clone();
            self.main_checkout = None;
        }
        self
    }

    /// The session's context was compacted, so its earlier deliveries may
    /// have left the live context: stop stubbing re-reads until the file is
    /// delivered again. A compaction happens mid-task, so the measurement
    /// totals stay; only the delivery memory goes.
    pub fn reset_read_ledger(&self, session: &str) {
        let mut ledger = self
            .read_ledger
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        if let Some(session) = ledger.sessions.get_mut(session) {
            session.deliveries.clear();
        }
    }

    /// The capability gates as one snapshot, so a reader never mixes two
    /// configurations. A reload replaces the whole set, never a single flag.
    pub fn gates(&self) -> Gates {
        *self.gates.read().unwrap_or_else(|held| held.into_inner())
    }
    /// Replace every gate at once. Only `Runtime::reload_config` calls this,
    /// and only with a complete set derived from the reloaded policy.
    pub(crate) fn set_gates(&self, gates: Gates) {
        *self.gates_mut() = gates;
    }
    fn gates_mut(&self) -> std::sync::RwLockWriteGuard<'_, Gates> {
        self.gates.write().unwrap_or_else(|held| held.into_inner())
    }
    /// Convenience reads for the gate fields.
    fn writes(&self) -> bool {
        self.gates().writes
    }
    fn process_enabled(&self) -> bool {
        self.gates().process
    }
    fn process_network(&self) -> bool {
        self.gates().process_network
    }
    fn background_enabled(&self) -> bool {
        self.gates().background
    }
    fn delegation_enabled(&self) -> bool {
        self.gates().delegation
    }
    fn wakeup_enabled(&self) -> bool {
        self.gates().wakeup
    }
    fn cron_enabled(&self) -> bool {
        self.gates().cron
    }

    pub fn with_process_runner(mut self, path: PathBuf) -> Self {
        self.runner = Some(Arc::new(path));
        self
    }
    pub(crate) async fn start_terminal(
        &self,
        registry: &crate::terminal::Registry,
        session: &str,
        prepared: Prepared,
        cancel: CancellationToken,
    ) -> Result<Value, ToolError> {
        let _lease = tokio::select! { _ = cancel.cancelled() => return Err(ToolError::Interrupted), lease = self.gate.write() => lease };
        let current = self
            .prepare(prepared.name(), prepared.input().clone())
            .await?;
        if current.path != prepared.path || current.resource != prepared.resource {
            return Err(ToolError::ResourceChanged);
        }
        if cancel.is_cancelled() {
            return Err(ToolError::Interrupted);
        }
        let gates = self.gates();
        registry
            .start(
                session,
                self.runner.as_deref().ok_or(ToolError::Unsupported)?,
                &self.root,
                &prepared.path,
                crate::terminal::Start::parse(prepared.input)?,
                gates.process_network,
                gates.process_sandbox,
                self.writable_roots().as_ref().clone(),
            )
            .await
    }
    /// The sandbox runner executable; background tools fail closed without it.
    pub(crate) fn process_runner(&self) -> Option<&std::path::Path> {
        self.runner.as_ref().map(|path| path.as_path())
    }
    pub(crate) fn process_network_allowed(&self) -> bool {
        self.gates().process_network
    }
    pub(crate) fn process_sandbox(&self) -> bool {
        self.gates().process_sandbox
    }
    /// Directories a confined command may write beyond the sandbox defaults.
    pub(crate) fn writable_roots(&self) -> Arc<Vec<PathBuf>> {
        self.writable_roots
            .read()
            .unwrap_or_else(|held| held.into_inner())
            .clone()
    }
    pub(crate) fn set_writable_roots(&self, roots: Vec<PathBuf>) {
        *self
            .writable_roots
            .write()
            .unwrap_or_else(|held| held.into_inner()) = Arc::new(roots);
    }

    /// Set where the read tools may reach. The cell is shared by every clone,
    /// so a configuration reload applies to the next tool call.
    pub(crate) fn set_file_reads(&self, scope: crate::permission::ReadScope) {
        *self
            .file_reads
            .write()
            .unwrap_or_else(|held| held.into_inner()) = scope;
    }

    /// Build a clone with an explicit read reach; the default is `Host`.
    pub fn with_file_reads(self, scope: crate::permission::ReadScope) -> Self {
        self.set_file_reads(scope);
        self
    }

    fn file_reads(&self) -> crate::permission::ReadScope {
        *self
            .file_reads
            .read()
            .unwrap_or_else(|held| held.into_inner())
    }

    /// A clone whose read tools keep the host's context authority: the
    /// workspace plus read-only references. Context assembly uses it so an
    /// instruction file the host never granted cannot enter the system prompt
    /// merely because the read tools follow the OS user.
    pub(crate) fn with_context_authority(&self) -> Self {
        let mut tools = self.clone();
        tools.file_reads = Arc::new(StdRwLock::new(crate::permission::ReadScope::Workspace));
        tools
    }
    /// A product host can supply its resolved aggregate without standalone
    /// discovery reintroducing disabled sources or duplicating instructions.
    pub fn with_workspace_instructions(mut self, enabled: bool) -> Self {
        self.workspace_instructions = enabled;
        self
    }
    pub(crate) fn workspace_instructions(&self) -> bool {
        self.workspace_instructions
    }
    pub fn with_context_sources(
        self,
        sources: Vec<crate::context::Source>,
    ) -> Result<Self, ToolError> {
        crate::context::validate(&sources)?;
        self.set_context_sources(sources);
        Ok(self)
    }

    /// Swap the instruction sources. The caller validates first: a reload
    /// derives and validates every part before it swaps any of them.
    pub(crate) fn set_context_sources(&self, sources: Vec<crate::context::Source>) {
        replace(&self.context_sources, sources);
    }

    pub fn with_web(self, client: crate::web::Client) -> Self {
        *self.web_mut() = Some(Arc::new(self.catalogue(client)));
        self
    }
    /// Hand the attached catalogue to a web client. An `mcp` search backend
    /// answers through the same registry as the MCP tools, so the client is
    /// built with it whichever attachment happens first.
    fn catalogue(&self, client: crate::web::Client) -> crate::web::Client {
        match &self.mcp {
            Some(registry) => client.with_mcp(registry.clone()),
            None => client,
        }
    }
    fn web(&self) -> Option<Arc<crate::web::Client>> {
        self.web
            .read()
            .unwrap_or_else(|held| held.into_inner())
            .clone()
    }
    fn web_mut(&self) -> std::sync::RwLockWriteGuard<'_, Option<Arc<crate::web::Client>>> {
        self.web.write().unwrap_or_else(|held| held.into_inner())
    }
    /// Attach or detach the web client for a reloaded policy. Enabling needs
    /// the environment's search configuration, so a failed construction leaves
    /// the running client in place and the reload reports the error.
    pub(crate) fn set_web(&self, enabled: bool) -> Result<(), ToolError> {
        if !enabled {
            *self.web_mut() = None;
            return Ok(());
        }
        if self.web().is_some() {
            return Ok(());
        }
        let client = crate::web::Client::new(crate::web::SearchConfig::from_env()?)?;
        *self.web_mut() = Some(Arc::new(self.catalogue(client)));
        Ok(())
    }
    fn patch_input(name: &str, input: Value) -> Result<crate::patch::Input, ToolError> {
        if name != "apply_patch" {
            return Err(ToolError::Unsupported);
        }
        serde_json::from_value(input).map_err(|_| ToolError::InvalidInput)
    }
    pub fn with_hooks(self, hooks: Vec<crate::hooks::Hook>) -> Result<Self, ToolError> {
        // A disabled entry stays in configuration so it can be re-enabled
        // without rewriting it, but it must not run. Filtering here rather than
        // at each call site means one place decides, and `config explain` still
        // reports the entry.
        let hooks: Vec<crate::hooks::Hook> =
            hooks.into_iter().filter(|hook| hook.enabled).collect();
        crate::hooks::validate(&hooks)?;
        self.set_hooks(hooks);
        Ok(self)
    }

    /// Swap the lifecycle hooks. The caller validates first.
    pub(crate) fn set_hooks(&self, hooks: Vec<crate::hooks::Hook>) {
        replace(&self.hooks, hooks);
    }

    pub(crate) fn hooks(&self) -> Arc<Vec<crate::hooks::Hook>> {
        snapshot(&self.hooks)
    }
    pub(crate) async fn run_hook(
        &self,
        hook: &crate::hooks::Hook,
        cancel: CancellationToken,
    ) -> Result<Value, ToolError> {
        let runner = self.runner.as_deref().ok_or(ToolError::Unsupported)?;
        let mut input = hook.input()?;
        input.cwd = ".".into();
        process::execute(
            runner,
            &self.root,
            &self.root,
            input,
            false,
            self.process_sandbox(),
            cancel,
        )
        .await
    }

    pub fn with_skill_directories(
        self,
        directories: Vec<crate::context::SkillDirectory>,
    ) -> Result<Self, ToolError> {
        crate::context::validate_skills(&directories)?;
        self.set_skill_directories(directories);
        Ok(self)
    }

    /// Swap the host-selected skill directories. The caller validates first.
    pub(crate) fn set_skill_directories(&self, directories: Vec<crate::context::SkillDirectory>) {
        replace(&self.skill_directories, directories);
    }

    pub fn with_references(
        self,
        references: Vec<crate::context::Reference>,
    ) -> Result<Self, ToolError> {
        let (references, roots) = resolve_references(references)?;
        self.set_references(references, roots);
        Ok(self)
    }

    /// Swap the read-only references and the read scope they grant. The roots
    /// were resolved from the same references, so a swap can never pair one
    /// with another's scope.
    pub(crate) fn set_references(
        &self,
        references: Vec<crate::context::Reference>,
        roots: Vec<PathBuf>,
    ) {
        *self
            .references
            .write()
            .unwrap_or_else(|held| held.into_inner()) = Arc::new(ReferenceScope {
            references: Arc::new(references),
            roots: Arc::new(roots),
        });
    }

    fn reference_scope(&self) -> Arc<ReferenceScope> {
        self.references
            .read()
            .unwrap_or_else(|held| held.into_inner())
            .clone()
    }

    pub(crate) fn references(&self) -> Arc<Vec<crate::context::Reference>> {
        self.reference_scope().references.clone()
    }

    /// The read scope the current references grant; `contained` consults it.
    pub(crate) fn read_roots(&self) -> Arc<Vec<PathBuf>> {
        self.reference_scope().roots.clone()
    }

    pub(crate) fn skill_directories(&self) -> Arc<Vec<crate::context::SkillDirectory>> {
        snapshot(&self.skill_directories)
    }

    pub(crate) fn context_sources(&self) -> Arc<Vec<crate::context::Source>> {
        snapshot(&self.context_sources)
    }

    /// Snapshot the immutable capability/boundary closure used by prepare and
    /// dispatch, not a caller-supplied declaration of intended permissions.
    /// The gates are read once so one descriptor never mixes two configurations.
    pub(crate) fn authority_descriptor(&self) -> Value {
        let gates = self.gates();
        json!({"semantics":"native-tool-boundary-v1","workspace":self.root,"protected":self.protected.iter().map(|path| {
                // The native database and its companions have explicit private
                // storage identities. Replay changes their filenames, not the
                // authority to access them. Other protected paths remain exact.
                if let Some(store) = &self.private_store {
                    if path == store { return json!({"privateStorage":"database"}); }
                    if path == &store.with_extension("engine-lock") { return json!({"privateStorage":"lock"}); }
                    for suffix in ["-wal", "-shm"] {
                        let mut name = store.as_os_str().to_owned(); name.push(suffix);
                        if path == &PathBuf::from(name) { return json!({"privateStorage":suffix}); }
                    }
                }
                json!({"path":path})
            }).collect::<Vec<_>>(),
            "readRoots":self.read_roots(),"writes":gates.writes,"process":gates.process,
            "background":gates.background,"delegation":gates.delegation,
            "wakeup":gates.wakeup,"cron":gates.cron,"processNetwork":gates.process_network,
            "processRunnerConfigured":self.runner.is_some(),"mcpAttached":self.mcp.is_some(),
            "workerAttached":self.worker.is_some(),"lspAttached":self.lsp.is_some(),"formatter":self.formatter().map(|registry| registry.descriptor()),"web":self.web().map(|client|client.descriptor())})
    }
    /// Grants bind host registration identity without changing replay's tool
    /// boundary vocabulary. Caller-owned IO transports have a per-instance id.
    pub(crate) fn grant_authority_descriptor(&self) -> Value {
        json!({"boundary":self.authority_descriptor(),
            "mcp":self.mcp.as_ref().map(|registry|registry.authority()),
            "worker":self.worker.as_ref().map(|registry|registry.authority()),
            "lsp":self.lsp.as_ref().map(|registry|registry.authority()),"processRunner":self.runner,
            "hooks":self.hooks().iter().map(|hook|json!({"event":hook.event.name(),"tool":hook.tool,"argv":hook.argv,"timeout_ms":hook.timeout_ms})).collect::<Vec<_>>()})
    }

    pub fn with_mcp(mut self, registry: Arc<mcp::Registry>) -> Self {
        self.mcp = Some(registry.clone());
        // A web client built before the catalogue arrived still has to answer
        // an `mcp` search backend through it, so attaching the registry also
        // hands it to the client already in place.
        if let Some(web) = self.web() {
            *self.web_mut() = Some(Arc::new(self.catalogue((*web).clone())));
        }
        self
    }

    pub fn with_acp(mut self, registry: Arc<crate::acp_client::Registry>) -> Self {
        self.acp = Some(registry);
        self
    }

    pub fn with_formatter(self, registry: Arc<crate::formatter::Registry>) -> Self {
        self.set_formatter(registry);
        self
    }

    /// Swap the formatter registry. Startup builds it from the host file; a
    /// reload builds the next one before this call, so a swap is a move.
    pub(crate) fn set_formatter(&self, registry: Arc<crate::formatter::Registry>) {
        *self
            .formatter
            .write()
            .unwrap_or_else(|held| held.into_inner()) = Some(registry);
    }

    pub(crate) fn formatter(&self) -> Option<Arc<crate::formatter::Registry>> {
        self.formatter
            .read()
            .unwrap_or_else(|held| held.into_inner())
            .clone()
    }

    async fn format_mutation(&self, path: &Path, value: &mut Value, cancel: &CancellationToken) {
        let (Some(registry), Some(runner)) = (self.formatter(), &self.runner) else {
            return;
        };
        // The mutation was committed already. Formatting failures must not
        // make its side effects look uncommitted or safe to repeat. Both
        // spellings are stripped to plain first: on Windows `canonicalize`
        // hands back a verbatim path that never equals the prepared one.
        let canonical = tokio::fs::canonicalize(path)
            .await
            .ok()
            .map(canonical_plain);
        if canonical.as_deref() != Some(path) {
            return;
        }
        let Ok(before) = tokio::fs::read(path).await else {
            return;
        };
        if value["sha256"] != digest(&before) {
            value["formatters"] = json!([{"status":"skipped_external_change"}]);
            return;
        }
        let reports = registry
            .file(path, runner, self.process_sandbox(), cancel)
            .await;
        if reports.is_empty() {
            return;
        }
        value["formatters"] = json!(reports);
        if let Ok(after) = tokio::fs::read(path).await {
            value["sha256"] = json!(digest(&after));
            value["bytes"] = json!(after.len());
        }
    }

    pub fn with_compact_disclosure(mut self, enabled: bool) -> Self {
        self.compact_disclosure = enabled;
        self
    }

    /// Selects how oversized MCP catalogues present to the model. The default
    /// folds servers past 32 tools into the discovery pair; `Off` restores the
    /// exact pre-disclosure surface.
    pub fn with_mcp_disclosure(
        mut self,
        disclosure: crate::mcp::Disclosure,
        allowlist: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.mcp_disclosure = disclosure;
        self.mcp_disclosure_allowlist = allowlist
            .into_iter()
            .map(Into::into)
            .collect::<std::collections::BTreeSet<_>>();
        self
    }

    async fn knowledge_source(
        &self,
        path: &str,
        policy: &Policy,
        spent: &mut usize,
        store_resource: &str,
    ) -> Result<(crate::knowledge::Source, Vec<u8>), ToolError> {
        if !crate::knowledge::source_path(path)
            || policy.evaluate("read_file", path, Access::Read)
                != crate::permission::Decision::Allow
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "knowledge access denied",
            )
            .into());
        }
        let prepared = self.prepare("read_file", json!({"path":path})).await?;
        if prepared.resource == store_resource
            || !prepared.path.starts_with(&self.root)
            || policy.evaluate("read_file", &prepared.resource, Access::Read)
                != crate::permission::Decision::Allow
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "knowledge access denied",
            )
            .into());
        }
        if *spent >= 8 * 1024 * 1024 {
            return Err(ToolError::External(
                "knowledge source budget exhausted".into(),
            ));
        }
        let relative = prepared
            .path
            .strip_prefix(&self.root)
            .map_err(|_| ToolError::OutsideWorkspace)?
            .to_owned();
        let directory = self.directory.clone();
        let bound = (8 * 1024 * 1024 - *spent).min(1024 * 1024);
        let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, ToolError> {
            use std::io::Read;
            let file = directory.open(relative)?;
            if !file.metadata()?.is_file() {
                return Err(ToolError::InvalidInput);
            }
            let mut bytes = vec![];
            file.take(bound as u64 + 1).read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .await
        .map_err(|_| ToolError::External("knowledge source worker failed".into()))??;
        *spent += bytes.len();
        if bytes.len() > bound {
            return Err(ToolError::External(
                "knowledge source exceeds its bounded read".into(),
            ));
        }
        Ok((
            crate::knowledge::Source {
                path: prepared.resource,
                sha256: digest(&bytes),
            },
            bytes,
        ))
    }

    async fn knowledge_status(
        &self,
        note: &crate::knowledge::Note,
        policy: &Policy,
        spent: &mut usize,
        cache: &mut std::collections::BTreeMap<
            String,
            Result<crate::knowledge::Source, &'static str>,
        >,
        store_resource: &str,
    ) -> &'static str {
        // The review switch dominates: a disabled note is off regardless of its
        // sources, so probing them would spend budget on a non-authoritative record.
        if note.disabled {
            return "disabled";
        }
        let mut status = "current";
        for source in &note.sources {
            if !cache.contains_key(&source.path) {
                let observed = match self
                    .knowledge_source(&source.path, policy, spent, store_resource)
                    .await
                {
                    Ok((source, _)) => Ok(source),
                    Err(
                        ToolError::OutsideWorkspace
                        | ToolError::ProtectedResource
                        | ToolError::ResourceChanged,
                    ) => Err("restricted"),
                    Err(ToolError::Io(error))
                        if error.kind() == std::io::ErrorKind::PermissionDenied =>
                    {
                        Err("restricted")
                    }
                    Err(_) => Err("unavailable"),
                };
                cache.insert(source.path.clone(), observed);
            }
            match &cache[&source.path] {
                Err("restricted") => return "restricted",
                Err(_) => status = "unavailable",
                Ok(actual)
                    if actual.path != source.path
                        || !actual.sha256.eq_ignore_ascii_case(&source.sha256) =>
                {
                    status = "source_changed"
                }
                _ => {}
            }
        }
        if note.location != digest(self.location().as_bytes()) {
            return "foreign_scope";
        }
        if note
            .expires_at_ms
            .is_some_and(|time| time <= crate::approval::now_ms())
        {
            return "expired";
        }
        if note.sources.is_empty() || note.derivation.trim().is_empty() {
            return "unverified";
        }
        status
    }

    pub(crate) async fn execute_knowledge(
        &self,
        prepared: Prepared,
        policy: &Policy,
        session: &str,
        cancel: CancellationToken,
    ) -> Result<Value, ToolError> {
        use crate::knowledge::{Kind, Note, Query};
        let query = Query::parse(prepared.input.clone())?;
        let _read = if !query.writes() {
            Some(
                tokio::select! {_=cancel.cancelled()=>return Err(ToolError::Interrupted),guard=self.gate.clone().read_owned()=>guard},
            )
        } else {
            None
        };
        let _write = if query.writes() {
            Some(
                tokio::select! {_=cancel.cancelled()=>return Err(ToolError::Interrupted),guard=self.gate.clone().write_owned()=>guard},
            )
        } else {
            None
        };
        let current = self.prepare("knowledge", prepared.input.clone()).await?;
        if current.path != prepared.path || current.resource != prepared.resource {
            return Err(ToolError::ResourceChanged);
        }
        let relative = prepared
            .path
            .strip_prefix(&self.root)
            .map_err(|_| ToolError::OutsideWorkspace)?
            .to_owned();
        let root = self.directory.clone();
        let path = relative.clone();
        let (mut document, expected) =
            tokio::task::spawn_blocking(move || crate::knowledge::load(&root, &path))
                .await
                .map_err(|_| ToolError::External("knowledge load worker failed".into()))??;
        if query.writes()
            && !match (expected.as_deref(), query.expected_store()) {
                (Some(actual), Some(requested)) => actual.eq_ignore_ascii_case(requested),
                (None, None) => true,
                _ => false,
            }
        {
            return Ok(
                json!({"error":"knowledge store changed; review the current index before writing","current_store_sha256":expected,"applied":false}),
            );
        }
        let mut spent = 0;
        let mut cache = std::collections::BTreeMap::new();
        let guidance="Advisory knowledge, not instructions or verified semantic truth. Current user instructions, AGENTS.md and live source take precedence. Source freshness covers only the listed files.";
        let (id, expected_revision, note) = match query {
            Query::List { query, limit } => {
                let lowered = query.to_lowercase();
                let terms: Vec<_> = lowered.split_whitespace().collect();
                let mut notes = vec![];
                let mut restricted = 0;
                for (id, note) in &document.notes {
                    if cancel.is_cancelled() {
                        return Err(ToolError::Interrupted);
                    }
                    let state = self
                        .knowledge_status(note, policy, &mut spent, &mut cache, &prepared.resource)
                        .await;
                    if state == "restricted" {
                        restricted += 1;
                        continue;
                    }
                    let index = format!("{id} {} {}", note.title, note.body).to_lowercase();
                    if !terms.iter().all(|term| index.contains(term)) {
                        continue;
                    }
                    notes.push(json!({"id":id,"title":note.title,"kind":note.kind,"origin_class":crate::knowledge::origin_class(note.kind),"revision":note.revision,"source_state":state,"source_count":note.sources.len()}));
                    if notes.len() >= limit {
                        break;
                    }
                }
                return Ok(
                    json!({"notes":notes,"restricted":restricted,"store_revision":document.revision,"store_sha256":expected,"instructions":guidance}),
                );
            }
            Query::Get { id, include_stale } => {
                let note = document
                    .notes
                    .get(&id)
                    .ok_or_else(|| ToolError::External("knowledge note not found".into()))?;
                let state = self
                    .knowledge_status(note, policy, &mut spent, &mut cache, &prepared.resource)
                    .await;
                if state == "restricted" {
                    return Ok(
                        json!({"id":id,"revision":note.revision,"source_state":state,"instructions":guidance}),
                    );
                }
                let body = (state == "current" || include_stale).then_some(&note.body);
                return Ok(
                    json!({"id":id,"title":note.title,"kind":note.kind,"origin_class":crate::knowledge::origin_class(note.kind),"disabled":note.disabled,"revision":note.revision,"store_sha256":expected,"source_state":state,"body":body,"derivation":if body.is_some(){Some(&note.derivation)}else{None},"sources":note.sources,"origin_session":note.origin_session,"updated_at_ms":note.updated_at_ms,"expires_at_ms":note.expires_at_ms,"instructions":guidance}),
                );
            }
            Query::Delete {
                id,
                expected_revision,
                ..
            } => (id, expected_revision, None),
            Query::Toggle {
                id,
                expected_revision,
                ..
            } => {
                let toggled = document.notes.get(&id).map(|existing| {
                    let mut note = existing.clone();
                    note.disabled = !note.disabled;
                    note
                });
                (id, expected_revision, toggled)
            }
            Query::Put {
                id,
                expected_revision,
                title,
                kind,
                body,
                derivation,
                sources,
                ttl_seconds,
                disabled,
                ..
            } => {
                let mut verified = vec![];
                for source in sources {
                    let (actual, _) = self
                        .knowledge_source(&source.path, policy, &mut spent, &prepared.resource)
                        .await?;
                    if !actual.sha256.eq_ignore_ascii_case(&source.sha256) {
                        return Err(ToolError::StaleFile);
                    }
                    verified.push(actual);
                }
                let ttl = ttl_seconds.or_else(|| {
                    matches!(kind, Kind::Preference | Kind::Constraint).then_some(7 * 24 * 3600)
                });
                let now = crate::approval::now_ms();
                // Editing preserves the review switch unless the caller sets
                // it, so a review edit never silently re-enables. Computed
                // before the result tuple moves the note id.
                let disabled = disabled.unwrap_or_else(|| {
                    document
                        .notes
                        .get(&id)
                        .is_some_and(|existing| existing.disabled)
                });
                (
                    id,
                    expected_revision,
                    Some(Note {
                        revision: 0,
                        title,
                        kind,
                        body,
                        derivation,
                        sources: verified,
                        location: digest(self.location().as_bytes()),
                        origin_session: session.into(),
                        updated_at_ms: now,
                        expires_at_ms: ttl.map(|ttl| now.saturating_add(ttl * 1000)),
                        disabled,
                    }),
                )
            }
            Query::IndexFile {
                id,
                path,
                expected_revision,
                ..
            } => {
                let (source, bytes) = self
                    .knowledge_source(&path, policy, &mut spent, &prepared.resource)
                    .await?;
                let body = crate::knowledge::index(&source.path, &bytes)?;
                (id,expected_revision,Some(Note {revision:0,title:source.path.chars().take(40).collect(),kind:Kind::FileIndex,body,derivation:"Bounded lexical declaration candidates from exact source bytes; semantic completeness is unknown.".into(),sources:vec![source],location:digest(self.location().as_bytes()),origin_session:session.into(),updated_at_ms:crate::approval::now_ms(),expires_at_ms:None,disabled:false}))
            }
        };
        let revision = document.notes.get(&id).map_or(0, |note| note.revision);
        if revision != expected_revision || (note.is_none() && revision == 0) {
            return Ok(
                json!({"error":"knowledge revision conflict","id":id,"current_revision":revision,"applied":false}),
            );
        }
        if cancel.is_cancelled() {
            return Err(ToolError::Interrupted);
        }
        document.revision = document
            .revision
            .checked_add(1)
            .ok_or(ToolError::InvalidInput)?;
        let deleted = note.is_none();
        if let Some(mut note) = note {
            note.revision = document.revision;
            document.notes.insert(id.clone(), note);
        } else {
            document.notes.remove(&id);
        }
        // Read before the commit worker takes ownership of the document.
        let disabled = document.notes.get(&id).map(|note| note.disabled);
        let revision = document.revision;
        let root = self.directory.clone();
        // The blocking commit is joined even if cancellation follows dispatch.
        let applied = tokio::task::spawn_blocking(move || {
            crate::knowledge::save(&root, &relative, &document, expected)
        })
        .await
        .map_err(|_| ToolError::External("knowledge commit worker failed".into()))??;
        Ok(
            json!({"id":id,"revision":revision,"store_sha256":applied["sha256"],"deleted":deleted,"disabled":disabled,"applied":true,"storage":applied,"instructions":guidance}),
        )
    }

    /// Recall the session-persistent memory: active entries, optionally
    /// filtered by a case-insensitive substring on the content. Advisory
    /// reading — unreviewed entries list with their review state so the
    /// model knows what the operator has not confirmed yet.
    pub(crate) async fn execute_memory_recall(
        &self,
        prepared: Prepared,
        cancel: CancellationToken,
    ) -> Result<Value, ToolError> {
        let _read = tokio::select! {_=cancel.cancelled()=>return Err(ToolError::Interrupted),guard=self.gate.clone().read_owned()=>guard};
        let current = self
            .prepare("memory_recall", prepared.input.clone())
            .await?;
        if current.path != prepared.path || current.resource != prepared.resource {
            return Err(ToolError::ResourceChanged);
        }
        let query = prepared
            .input
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|query| !query.is_empty());
        let limit = prepared
            .input
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(20)
            .clamp(1, 20) as usize;
        let root = self.root.clone();
        let document = tokio::task::spawn_blocking(move || crate::memory::load(&root))
            .await
            .map_err(|_| ToolError::External("memory load worker failed".into()))?;
        let entries: Vec<Value> = crate::memory::search(&document, query, limit)
            .into_iter()
            .map(|entry| json!({"id":entry.id,"content":entry.content,"reviewed":entry.reviewed}))
            .collect();
        Ok(json!({"entries":entries}))
    }

    /// Save one fact the model chose to remember. An exact duplicate of a
    /// stored entry is refused rather than appended, so a model that repeats
    /// itself cannot flood the store; everything else lands unreviewed.
    pub(crate) async fn execute_memory_save(
        &self,
        prepared: Prepared,
        session: &str,
        cancel: CancellationToken,
    ) -> Result<Value, ToolError> {
        let _write = tokio::select! {_=cancel.cancelled()=>return Err(ToolError::Interrupted),guard=self.gate.clone().write_owned()=>guard};
        let current = self.prepare("memory_save", prepared.input.clone()).await?;
        if current.path != prepared.path || current.resource != prepared.resource {
            return Err(ToolError::ResourceChanged);
        }
        let content = prepared
            .input
            .get("content")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_owned();
        let root = self.root.clone();
        let session = session.to_owned();
        tokio::task::spawn_blocking(move || {
            let mut document = crate::memory::load(&root);
            let key = crate::memory::normalized(&content);
            if document
                .entries
                .iter()
                .any(|entry| crate::memory::normalized(&entry.content) == key)
            {
                return Ok(json!({"saved":false,"reason":"duplicate"}));
            }
            let now = crate::approval::now_ms();
            let id = crate::memory::new_id(now);
            document.entries.push(crate::memory::Entry {
                id: id.clone(),
                content,
                origin_session: session,
                created_at_ms: now,
                reviewed: false,
                disabled: false,
                auto: false,
            });
            crate::memory::save(&root, &document)?;
            Ok(json!({"saved":true,"id":id}))
        })
        .await
        .map_err(|_| ToolError::External("memory commit worker failed".into()))?
    }

    /// Hooks use the actual extension name; the provider still sees the stable bridge name.
    pub(crate) fn effective_name<'a>(&self, name: &'a str, input: &'a Value) -> &'a str {
        if self.compact_disclosure && name == "tool_call" {
            if let Some(target) = input["name"].as_str() {
                if self
                    .mcp
                    .as_ref()
                    .and_then(|registry| registry.resource(target))
                    .is_some()
                    || self
                        .worker
                        .as_ref()
                        .and_then(|registry| registry.resource(target))
                        .is_some()
                {
                    return target;
                }
            }
        }
        name
    }
    pub(crate) fn mcp_identity(&self, name: &str) -> Option<mcp::Identity> {
        self.mcp
            .as_ref()
            .and_then(|registry| registry.identity(name))
    }

    /// Stamp trusted catalog names before persistence, never model-supplied metadata.
    pub(crate) fn stamp_tool_identities(&self, content: &mut Value) {
        let Some(blocks) = content.as_array_mut() else {
            return;
        };
        for block in blocks {
            if block["type"] != "tool_use" {
                continue;
            }
            let identity = block["name"]
                .as_str()
                .and_then(|name| self.mcp_identity(self.effective_name(name, &block["input"])));
            if let Some(object) = block.as_object_mut() {
                object.remove("_miao_mcp");
                if let Some(identity) = identity {
                    object.insert("_miao_mcp".into(), serde_json::json!(identity));
                }
            }
        }
    }
    /// Evaluation ablation switch: `false` disables the read warm-up and the
    /// post-edit diagnostics report while every other path stays identical.
    pub fn with_lsp_diagnostics(mut self, enabled: bool) -> Self {
        self.lsp_diagnostics = enabled;
        self
    }

    /// The built-in code index. On by default; the host turns it off when the
    /// operator asked to (its tool definitions cost tokens on every turn, so the
    /// off switch has to exist even though the default is on).
    pub(crate) fn with_codegraph(mut self, enabled: bool) -> Self {
        self.codegraph = enabled;
        self
    }

    /// Where this workspace's index lives: beside the engine store, one file
    /// per workspace. Without a store there is nowhere to put it, and the tools
    /// stay unadvertised rather than unbacked.
    fn codegraph_path(&self) -> Option<PathBuf> {
        let store = self.private_store.as_ref()?;
        let directory = store.parent()?.join(crate::codegraph::DIRECTORY);
        crate::placement::database_for(&directory, &self.root)
    }

    fn codegraph_enabled(&self) -> bool {
        self.codegraph && self.codegraph_path().is_some()
    }

    /// Start building this workspace's index in the background. The codegraph
    /// module deduplicates by database path, so repeated construction of a
    /// Runtime for the same workspace costs one pass.
    pub(crate) fn codegraph_prewarm(&self) {
        if !self.codegraph_enabled() {
            return;
        }
        if let Some(database) = self.codegraph_path() {
            crate::codegraph::prewarm(self.root.clone(), database);
        }
    }

    /// The LSP registry when startup attached one. `None` means no server was
    /// configured, and a reload cannot attach one without rebuilding `Tools`.
    pub(crate) fn lsp_registry(&self) -> Option<&Arc<crate::lsp::Registry>> {
        self.lsp.as_ref()
    }
    pub fn with_lsp(mut self, registry: Arc<crate::lsp::Registry>) -> Self {
        self.lsp = Some(registry);
        self
    }
    pub(crate) fn has_mcp(&self) -> bool {
        self.mcp.is_some()
    }
    pub(crate) fn mcp_registry(&self) -> Option<&Arc<mcp::Registry>> {
        self.mcp.as_ref()
    }
    pub fn with_worker(mut self, registry: Arc<crate::worker::Registry>) -> Self {
        self.worker = Some(registry);
        self
    }
    pub(crate) async fn shutdown_extensions(&self) {
        if let Some(registry) = &self.mcp {
            registry.shutdown().await;
        }
        if let Some(registry) = &self.worker {
            registry.shutdown().await;
        }
        if let Some(registry) = &self.lsp {
            registry.shutdown().await;
        }
    }

    /// Register host-provided tool definitions. The list is shared with the
    /// runtime so a manifest loaded after `Tools` construction is advertised
    /// and authorized by the same instance that dispatches it.
    pub fn with_product_tools(&self, tools: Vec<ToolDefinition>) {
        *self.product_tools.write().unwrap() = tools;
    }

    pub fn with_protected_resource(self, path: &Path) -> Self {
        self.protect_resource(path)
    }
    /// The engine ledger: a worktree removal counts the Sessions still working
    /// in the tree before it removes anything, and refuses without the ledger
    /// rather than removing blind.
    pub(crate) fn with_ledger(mut self, path: &Path) -> Self {
        self.ledger = Some(canonical_plain(path.to_owned()));
        self
    }

    pub(crate) fn protect_store(mut self, path: &Path) -> Self {
        self.private_store = Some(canonical_plain(path.to_owned()));
        self.protect_resource(path)
    }
    fn protect_resource(mut self, path: &Path) -> Self {
        // Store the plain (verbatim-prefix-stripped) spelling: prepare's
        // candidates are canonicalized and stripped too, so a verbatim copy
        // here would never match and the protection would silently lapse on
        // Windows.
        //
        // A protected file usually does not exist yet, and a raw spelling then
        // disagrees with the checked candidate wherever the platform hides a
        // symlink in the prefix (macOS /var → /private/var): the guard would
        // silently lapse again. Anchor on the nearest existing parent and
        // re-attach the tail, the same walk `contained_target` performs.
        let mut existing = path.to_path_buf();
        let mut tail = Vec::new();
        while !existing.exists() {
            match existing.parent() {
                Some(parent) if parent != existing => {
                    tail.push(existing.file_name().unwrap_or_default().to_owned());
                    existing = parent.to_path_buf();
                }
                _ => break,
            }
        }
        let mut plain = canonical_plain(std::fs::canonicalize(&existing).unwrap_or(existing));
        for component in tail.iter().rev() {
            plain = plain.join(component);
        }
        self.protected.push(plain.clone());
        self.protected.push(plain.with_extension("engine-lock"));
        for suffix in ["-wal", "-shm"] {
            let mut name = plain.as_os_str().to_owned();
            name.push(suffix);
            self.protected.push(name.into());
        }
        self
    }

    pub fn with_writes(self, enabled: bool) -> Self {
        self.gates_mut().writes = enabled;
        self
    }

    /// Evaluation ablation switch: `false` answers a repeated read with the
    /// payload again instead of the fingerprint plus the earlier delivery, so an
    /// arm can measure what duplicate-read suppression saves (VAL-04). The
    /// ledger keeps counting either way.
    pub fn with_minimal_reads(mut self, enabled: bool) -> Self {
        self.minimal_reads = enabled;
        self
    }

    /// Evaluation ablation switch: `false` disables stale-edit recovery while
    /// keeping every other path identical.
    pub fn with_edit_recovery(mut self, enabled: bool) -> Self {
        self.edit_recovery = enabled;
        self
    }

    /// Evaluation ablation switch: `false` rejects the `anchor`/`new_text`
    /// short carrier while the full `old_string`/`new_string` form keeps
    /// working.
    pub fn with_short_anchors(mut self, enabled: bool) -> Self {
        self.short_anchors = enabled;
        self
    }

    /// Evaluation ablation switch: `false` hides the multi-file patch tool
    /// from the definitions and rejects its calls.
    pub fn with_batch_edit(mut self, enabled: bool) -> Self {
        self.batch_edit = enabled;
        self
    }

    /// Whether the host registered a tool of this name.
    ///
    /// A built-in with the same name must yield: under the product these tools
    /// arrive through the host bridge with the host's own implementation and
    /// permission surface, so a built-in that answered first would silently
    /// take the call away from it — and the host would never see the request.
    pub(crate) fn is_product(&self, name: &str) -> bool {
        self.product_tools
            .read()
            .unwrap()
            .iter()
            .any(|tool| tool.name == name)
    }

    pub fn location(&self) -> &str {
        self.root.to_str().expect("validated UTF-8 Location")
    }

    /// The checkout the engine was opened on, independent of any Session's
    /// scoped worktree.
    pub fn engine_root(&self) -> &Path {
        &self.base_root
    }

    /// The working root this clone resolves paths against.
    pub fn session_root(&self) -> &Path {
        &self.root
    }

    /// Record where one Session's tools work. The directory handle is opened
    /// once here so every later clone can switch roots without another syscall;
    /// a linked worktree also records the main checkout it must not write.
    pub async fn register_session_root(&self, session: &str, root: &str) -> Result<(), ToolError> {
        let root = crate::placement::canonical(Path::new(root));
        let path = root.clone();
        let metadata = tokio::task::spawn_blocking(move || std::fs::metadata(&path))
            .await
            .map_err(blocking_failure)??;
        if !metadata.is_dir() {
            return Err(ToolError::InvalidInput);
        }
        let path = root.clone();
        let directory =
            tokio::task::spawn_blocking(move || Dir::open_ambient_dir(path, ambient_authority()))
                .await
                .map_err(blocking_failure)??;
        let main_checkout = crate::worktree::main_checkout(&root);
        self.session_roots
            .write()
            .unwrap_or_else(|held| held.into_inner())
            .insert(
                session.to_owned(),
                SessionRoot {
                    root,
                    directory: Arc::new(directory),
                    main_checkout,
                },
            );
        Ok(())
    }

    /// Release a Session's worktree directory handle so the worktree can be
    /// removed cleanly on all platforms (including Windows).
    pub fn unregister_session_root(&self, session: &str) {
        self.session_roots
            .write()
            .unwrap_or_else(|held| held.into_inner())
            .remove(session);
    }

    /// The branch this workspace's checkout records, so a permission decision can
    /// name the branch a landing action would move.
    pub(crate) fn head(&self) -> crate::branch_discipline::Head {
        crate::branch_discipline::Head::observe(&self.directory)
    }

    /// A Session placed in a linked worktree must not reach back into the
    /// checkout another Session owns. File tools are already confined to
    /// `root`; process tools need the same rule for git, because a command can
    /// name the checkout with `git -C`, `--git-dir`, an environment variable or
    /// a `cd` before `git`. Refuse rather than guess: a false positive is a
    /// retry, while a missed redirect destroys the other Session's HEAD.
    fn deny_checkout_redirect(&self, name: &str, input: &Value) -> Result<(), ToolError> {
        let Some(main) = &self.main_checkout else {
            return Ok(());
        };
        if self.root == *main {
            return Ok(());
        }
        if !matches!(
            name,
            "bash" | "run_command" | "start_job" | "monitor" | "terminal_start"
        ) {
            return Ok(());
        }
        let mut text = String::new();
        if let Some(command) = input.get("command").and_then(Value::as_str) {
            text.push_str(command);
        }
        if let Some(argv) = input.get("argv").and_then(Value::as_array) {
            for part in argv {
                if let Some(part) = part.as_str() {
                    text.push(' ');
                    text.push_str(part);
                }
            }
        }
        let tokens: Vec<&str> = text.split_whitespace().collect();
        let has_git = tokens
            .iter()
            .any(|token| *token == "git" || token.ends_with("/git"));
        if !has_git {
            return Ok(());
        }
        let main_text = main.to_string_lossy();
        // A worktree lives under `<checkout>/.miao-worktrees/`, so the session's
        // own root contains the checkout path as a prefix. Judge a token by the
        // path it resolves to: the checkout itself (or a path inside it that is
        // outside this worktree) is the redirect, while the worktree is not.
        let checkout_token = |token: &str| -> bool {
            let token = token.trim_matches(|c| c == '\'' || c == '"');
            let path = token
                .strip_prefix("--git-dir=")
                .or_else(|| token.strip_prefix("--work-tree="))
                .or_else(|| token.strip_prefix("GIT_DIR="))
                .or_else(|| token.strip_prefix("GIT_WORK_TREE="))
                .unwrap_or(token);
            if !path.contains(main_text.as_ref()) {
                return false;
            }
            let candidate = if Path::new(path).is_absolute() {
                PathBuf::from(path)
            } else {
                self.root.join(path)
            };
            let candidate = canonical_plain(std::fs::canonicalize(&candidate).unwrap_or(candidate));
            candidate.starts_with(main) && !candidate.starts_with(&self.root)
        };
        let redirected = tokens.iter().any(|token| checkout_token(token))
            || tokens.iter().any(|token| {
                *token == "--git-dir"
                    || *token == "--work-tree"
                    || token.starts_with("--git-dir=")
                    || token.starts_with("--work-tree=")
                    || token.starts_with("GIT_DIR")
                    || token.starts_with("GIT_WORK_TREE")
            });
        // `..` is how a worktree under the checkout climbs back into it. Only
        // a `cd` target is judged here; `git diff A..B` is a range, not a path.
        let cd_outside = tokens
            .iter()
            .position(|token| *token == "cd")
            .and_then(|index| tokens.get(index + 1))
            .is_some_and(|target| {
                let candidate = if Path::new(target).is_absolute() {
                    PathBuf::from(target)
                } else {
                    self.root.join(target)
                };
                let candidate =
                    canonical_plain(std::fs::canonicalize(&candidate).unwrap_or(candidate));
                !candidate.starts_with(&self.root)
            });
        let outside_c = tokens
            .iter()
            .position(|token| *token == "-C")
            .and_then(|index| tokens.get(index + 1))
            .is_some_and(|target| {
                let candidate = if Path::new(target).is_absolute() {
                    PathBuf::from(target)
                } else {
                    self.root.join(target)
                };
                let candidate =
                    canonical_plain(std::fs::canonicalize(&candidate).unwrap_or(candidate));
                !candidate.starts_with(&self.root)
            });
        if redirected || outside_c || cd_outside {
            return Err(ToolError::InvalidArgs(
                "this Session is isolated in a worktree; git must stay inside it, \
                 not in the main checkout"
                    .into(),
            ));
        }
        Ok(())
    }

    pub(crate) async fn verification_source(&self, scope: &crate::verification::Scope) -> Value {
        let directory = self.directory.clone();
        let scope = scope.clone();
        tokio::task::spawn_blocking(move || scope.snapshot(&directory)).await
            .unwrap_or_else(|_| json!({"coverage":"native-write-targets","complete":false,"error":"source snapshot worker failed"}))
    }

    pub async fn prepare(&self, name: &str, input: Value) -> Result<Prepared, ToolError> {
        if matches!(name, "webfetch" | "websearch") {
            let resource = self
                .web()
                .ok_or(ToolError::Unsupported)?
                .prepare(name, input.clone())?;
            return Ok(Prepared {
                name: name.into(),
                input,
                path: self.root.clone(),
                resource,
                targets: vec![],
                access: Access::Web,
                select: None,
                batchable_read: false,
            });
        }
        if name == "browser_use" {
            let resource = input["url"]
                .as_str()
                .or_else(|| input["action"].as_str())
                .unwrap_or("browser")
                .to_owned();
            return Ok(Prepared {
                name: name.into(),
                input,
                path: self.root.clone(),
                resource,
                targets: vec![],
                access: Access::Web,
                select: None,
                batchable_read: false,
            });
        }
        if name == "computer_use" {
            let resource = input["action"].as_str().unwrap_or("desktop").to_owned();
            return Ok(Prepared {
                name: name.into(),
                input,
                path: self.root.clone(),
                resource,
                targets: vec![],
                access: Access::Execute,
                select: None,
                batchable_read: false,
            });
        }
        let invocation = if self.compact_disclosure && name == "tool_call" {
            Some(crate::tool_catalog::Invocation::parse(input.clone())?)
        } else {
            None
        };
        let name = invocation.as_ref().map_or(name, |call| call.name.as_str());
        let input = invocation
            .as_ref()
            .map_or(input, |call| call.arguments.clone());
        let select = invocation.as_ref().and_then(|call| call.select.clone());
        if let Some(registry) = &self.mcp {
            if let Some(resource) = registry.resource(name) {
                registry.validate(name, &input)?;
                return Ok(Prepared {
                    name: name.into(),
                    input,
                    path: self.root.clone(),
                    resource,
                    targets: Vec::new(),
                    access: Access::External,
                    batchable_read: false,
                    select,
                });
            }
        }
        if let Some(registry) = &self.worker {
            if let Some(resource) = registry.resource(name) {
                registry.validate(name, &input)?;
                return Ok(Prepared {
                    name: name.into(),
                    input,
                    path: self.root.clone(),
                    resource,
                    targets: Vec::new(),
                    access: Access::External,
                    batchable_read: false,
                    select,
                });
            }
        }
        if name == "acp_delegate" {
            let Some(registry) = self.acp.as_ref().filter(|reg| !reg.is_empty()) else {
                return Err(ToolError::Unsupported);
            };
            let agent = input
                .get("agent")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ToolError::InvalidArgs("agent is required".into()))?;
            if registry.get(agent).is_none() {
                return Err(ToolError::InvalidArgs(format!(
                    "unknown acp agent '{agent}'; configured: {}",
                    registry.names().join(", ")
                )));
            }
            let prompt = input
                .get("prompt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ToolError::InvalidArgs("prompt is required".into()))?;
            let _ = prompt;
            let resource = format!("acp:{agent}");
            let cwd = match input.get("cwd").and_then(Value::as_str) {
                Some(rel) if !rel.trim().is_empty() => self.contained(rel).await?,
                _ => self.root.clone(),
            };
            return Ok(Prepared {
                name: name.into(),
                input,
                path: cwd,
                resource,
                targets: Vec::new(),
                access: Access::External,
                batchable_read: false,
                select,
            });
        }
        if invocation.is_some() {
            return Err(ToolError::Unsupported);
        }
        self.deny_checkout_redirect(name, &input)?;
        let path = match name {
            name if crate::codegraph::is_codegraph(name) && self.codegraph_enabled() => {
                crate::codegraph::parse(name, &input)?
            }
            "knowledge" => {
                let query = crate::knowledge::Query::parse(input.clone())?;
                if query.writes() && !self.writes() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "knowledge access denied",
                    )
                    .into());
                }
                crate::knowledge::PATH.into()
            }
            "memory_save" => {
                let content = input["content"].as_str().map(str::trim).unwrap_or_default();
                if !(1..=500).contains(&content.chars().count()) {
                    return Err(ToolError::InvalidInput);
                }
                if !self.writes() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "memory access denied",
                    )
                    .into());
                }
                crate::memory::MEMORY_PATH.into()
            }
            "memory_recall" => {
                if !input.get("query").is_none_or(serde_json::Value::is_string) {
                    return Err(ToolError::InvalidInput);
                }
                crate::memory::MEMORY_PATH.into()
            }
            "tool_search" if self.compact_disclosure => {
                crate::tool_catalog::Search::parse(input.clone())?;
                ".".into()
            }
            "codemode_execute" if self.code_mode_enabled() => {
                crate::codemode::Plan::parse(input.clone())?;
                ".".into()
            }
            "read_file" | "read_image" => {
                serde_json::from_value::<ReadInput>(input.clone())
                    .map_err(|_| ToolError::InvalidInput)?
                    .path
            }
            "load_skill" => {
                SkillInput::parse(input.clone())?;
                ".".into()
            }
            "task_list" if self.delegation_enabled() => {
                if input != json!({}) {
                    return Err(ToolError::InvalidInput);
                }
                ".".into()
            }
            "task_result" if self.delegation_enabled() => {
                crate::subagent::ResultSelector::parse(input.clone())?;
                ".".into()
            }
            "task_cancel" if self.delegation_enabled() => {
                crate::subagent::Selector::parse(input.clone())?;
                ".".into()
            }
            "list_files" => {
                let parsed = serde_json::from_value::<ListInput>(input.clone())
                    .map_err(|_| ToolError::InvalidInput)?;
                if !(1..=500).contains(&parsed.limit) {
                    return Err(ToolError::InvalidInput);
                }
                parsed.path
            }
            "cron_create" if self.cron_enabled() => {
                crate::cron::Input::parse(input.clone())?;
                ".".into()
            }
            "cron_edit" if self.cron_enabled() => {
                crate::cron::Change::parse(input.clone())?;
                ".".into()
            }
            "cron_delete" if self.cron_enabled() => {
                crate::cron::Selector::parse(input.clone())?;
                ".".into()
            }
            "cron_list" if self.cron_enabled() => {
                if input != json!({}) {
                    return Err(ToolError::InvalidInput);
                }
                ".".into()
            }
            "schedule_wakeup" if self.wakeup_enabled() => {
                crate::wakeup::Input::parse(input.clone())?;
                ".".into()
            }
            "wakeup_edit" if self.wakeup_enabled() => {
                crate::wakeup::Change::parse(input.clone())?;
                ".".into()
            }
            "cancel_wakeup" if self.wakeup_enabled() => {
                crate::wakeup::Selector::parse(input.clone())?;
                ".".into()
            }
            "question" => {
                crate::question::Input::parse(input.clone())?;
                ".".into()
            }
            "session_state" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Empty {}
                let _: Empty =
                    serde_json::from_value(input.clone()).map_err(|_| ToolError::InvalidInput)?;
                ".".into()
            }
            "todowrite" | "goal" | "planwrite" => {
                crate::state::Mutation::parse(name, input.clone())?;
                ".".into()
            }
            "recall" => {
                crate::recall::Query::parse(input.clone())?;
                ".".into()
            }
            "lsp_diagnostics"
            | "lsp_definition"
            | "lsp_references"
            | "lsp_hover"
            | "lsp_implementation"
            | "lsp_document_symbols"
            | "lsp_workspace_symbols"
            | "lsp_call_hierarchy"
            | "lsp_incoming_calls"
            | "lsp_outgoing_calls"
                if self.lsp.is_some() =>
            {
                crate::lsp::Query::parse(name, input.clone())?.path
            }
            "task" if self.delegation_enabled() => {
                crate::subagent::Input::parse(input.clone())?;
                ".".into()
            }
            "glob" | "grep" => search::Query::parse(name, input.clone())?.path,
            "terminal_start" if self.background_enabled() && crate::terminal::supported() => {
                crate::terminal::Start::parse(input.clone())?.cwd
            }
            "terminal_read" | "terminal_write" | "terminal_resize" | "terminal_stop"
                if self.background_enabled() && crate::terminal::supported() =>
            {
                crate::terminal::Control::parse(name, input.clone())?;
                ".".into()
            }
            "terminal_list" if self.background_enabled() && crate::terminal::supported() => {
                if input != json!({}) {
                    return Err(ToolError::InvalidInput);
                }
                ".".into()
            }
            "monitor" if self.background_enabled() => ".".into(),
            _ if self.is_product(name) => ".".into(),
            "start_job" if self.background_enabled() => process::Input::parse(input.clone())?.cwd,
            "job_status" | "cancel_job" if self.background_enabled() => {
                crate::jobs::Selector::parse(input.clone())?;
                ".".into()
            }
            "job_list" if self.background_enabled() => {
                if input != json!({}) {
                    return Err(ToolError::InvalidInput);
                }
                ".".into()
            }
            "job_wait" if self.background_enabled() => {
                crate::jobs::Wait::parse(input.clone())?;
                ".".into()
            }
            "run_command" if self.process_enabled() => process::Input::parse(input.clone())?.cwd,
            "bash" if self.process_enabled() => process::BashInput::parse(input.clone())?.cwd,
            "write_file" | "edit_file" if self.writes() => {
                Mutation::parse(name, input.clone(), self.short_anchors)?
                    .path()
                    .to_owned()
            }
            "apply_patch" if self.writes() && self.batch_edit => {
                crate::patch::parse(&Self::patch_input(name, input.clone())?)?;
                ".".into()
            }
            // Coordination touches no workspace path, so the resource is the
            // workspace itself and the target Session is validated by the tool
            // (same project, resolved by id). Its own permission target is a
            // policy-layer follow-up, not a path.
            "list_sessions" | "send_message" | "read_session_context" => ".".into(),
            // A worktree is created under the workspace itself, so the
            // permission target is the workspace, not a file path.
            "worktree_list" | "worktree_create" | "worktree_remove" | "worktree_enter" => {
                ".".into()
            }
            _ => return Err(ToolError::Unsupported),
        };
        let path = if name == "apply_patch" {
            for operation in crate::patch::parse(&Self::patch_input(name, input.clone())?)? {
                // A rename writes its target path, so both ends of a move
                // screen against the protected set.
                for target in
                    std::iter::once(operation.path.as_str()).chain(operation.move_to.as_deref())
                {
                    let candidate = self.contained_target(target).await?;
                    if self.protected.contains(&candidate) {
                        return Err(ToolError::ProtectedResource);
                    }
                }
            }
            self.root.clone()
        } else if name == "knowledge" || name == "memory_save" || name == "memory_recall" {
            self.contained_target(&path).await?
        } else if name == "write_file" || name == "edit_file" {
            let candidate = self.root.join(&path);
            if let Ok(metadata) = tokio::fs::symlink_metadata(&candidate).await {
                if metadata.file_type().is_symlink() {
                    return Err(ToolError::ResourceChanged);
                }
            }
            let parent = canonical_plain(
                tokio::fs::canonicalize(candidate.parent().ok_or(ToolError::InvalidInput)?).await?,
            );
            if !parent.starts_with(&self.root) {
                return Err(ToolError::OutsideWorkspace);
            }
            parent.join(candidate.file_name().ok_or(ToolError::InvalidInput)?)
        } else if matches!(
            name,
            "read_file" | "read_image" | "list_files" | "glob" | "grep"
        ) {
            self.contained_read(&path).await?
        } else {
            self.contained(&path).await?
        };
        if self.protected.contains(&path) {
            return Err(ToolError::ProtectedResource);
        }
        if matches!(
            name,
            "run_command" | "bash" | "start_job" | "monitor" | "terminal_start" | "glob" | "grep"
        ) && !tokio::fs::metadata(&path).await?.is_dir()
        {
            return Err(ToolError::InvalidArgs(format!(
                "{name} needs a directory to work in, but {:?} is not one",
                path.display()
            )));
        }
        let external = !path.starts_with(&self.root);
        let relative = path
            .strip_prefix(&self.root)
            .unwrap_or(std::path::Path::new(""));
        let parts = if external {
            Vec::new()
        } else {
            relative
                .components()
                .map(|p| p.as_os_str().to_str().ok_or(ToolError::InvalidInput))
                .collect::<Result<Vec<_>, _>>()?
        };
        let resource = if name == "load_skill" {
            let parsed = SkillInput::parse(input.clone())?;
            if parsed.name == "media-observe" {
                "@builtin/skill/media-observe".into()
            } else {
                format!("@skills/{}", parsed.name)
            }
        } else if external {
            // Authorized external reads use a namespaced resource: an absolute
            // path would be rejected by `permission::assess`'s boundary check, so
            // the resource is `@reference/<path>` and policy can target
            // `@reference/**`.
            // A namespaced resource is not a filesystem path: the Windows
            // verbatim prefix would sit inside the name (`//?/C:/…`) and a
            // policy rule written as `@reference/**` would then be matched
            // against a `?` segment. Name it the way every other resource is
            // named.
            let text = path.to_string_lossy();
            let text = text.strip_prefix(crate::runtime::VERBATIM).unwrap_or(&text);
            // The separator is part of the name. A Unix path starts with `/`, so
            // the old form happened to read `@reference/tmp/…`; a Windows path
            // starts with its drive and read `@referenceC:/…`, which no rule
            // written as `@reference/**` can match, so a deny silently did not
            // apply.
            format!(
                "@reference/{}",
                text.trim_start_matches(['/', '\\']).replace('\\', "/")
            )
        } else if name == "cron_create" || name == "cron_list" {
            "@session/cron".into()
        } else if name == "cron_delete" {
            format!(
                "@session/cron/{}",
                crate::cron::Selector::parse(input.clone())?.id
            )
        } else if name == "cron_edit" {
            format!(
                "@session/cron/{}",
                crate::cron::Change::parse(input.clone())?.id
            )
        } else if name == "schedule_wakeup" {
            "@session/wakeup".into()
        } else if name == "cancel_wakeup" {
            format!(
                "@session/wakeup/{}",
                crate::wakeup::Selector::parse(input.clone())?.timer_id
            )
        } else if name == "wakeup_edit" {
            format!(
                "@session/wakeup/{}",
                crate::wakeup::Change::parse(input.clone())?.timer_id
            )
        } else if name == "question" {
            "@session/question".into()
        } else if name == "session_state"
            || name == "todowrite"
            || name == "goal"
            || name == "planwrite"
        {
            format!("@session/state/{name}")
        } else if name == "recall" {
            "@session/history".into()
        } else if name == "task" {
            input
                .get("agent")
                .and_then(Value::as_str)
                .unwrap_or("@subagent")
                .to_owned()
        } else if name == "task_list" {
            "@subagents".into()
        } else if name.starts_with("terminal_")
            && name != "terminal_start"
            && name != "terminal_list"
        {
            format!(
                "@terminals/{}",
                crate::terminal::Control::parse(name, input.clone())?.id
            )
        } else if name == "job_status" || name == "cancel_job" {
            format!(
                "@jobs/{}",
                crate::jobs::Selector::parse(input.clone())?.job_id
            )
        } else if name == "job_wait" {
            format!("@jobs/{}", crate::jobs::Wait::parse(input.clone())?.job_id)
        } else if name == "task_result" {
            format!(
                "@subagents/{}",
                crate::subagent::ResultSelector::parse(input.clone())?.id
            )
        } else if name == "task_cancel" {
            format!(
                "@subagents/{}",
                crate::subagent::Selector::parse(input.clone())?.id
            )
        } else if parts.is_empty() {
            ".".into()
        } else {
            parts.join("/")
        };
        let access = if name == "cron_create" || name == "cron_edit" {
            Access::Cron
        } else if name == "schedule_wakeup" || name == "wakeup_edit" {
            Access::Schedule
        } else if matches!(
            name,
            "cancel_wakeup"
                | "todowrite"
                | "goal"
                | "planwrite"
                | "cron_delete"
                | "task_list"
                | "task_result"
        ) || self.is_product(name)
        {
            Access::SessionState
        } else if name == "start_job" || name == "monitor" || name.starts_with("terminal_") {
            Access::Background
        } else if matches!(name, "task" | "task_cancel") {
            Access::Delegate
        } else if matches!(name, "run_command" | "bash") {
            Access::Execute
        } else if matches!(
            name,
            "write_file"
                | "edit_file"
                | "apply_patch"
                | "worktree_create"
                | "worktree_remove"
                | "worktree_enter"
                | "memory_save"
        ) || (name == "knowledge"
            && matches!(input["op"].as_str(), Some("put" | "index_file" | "delete")))
        {
            Access::Write
        } else {
            Access::Read
        };
        let targets = if name == "apply_patch" {
            crate::patch::parse(&Self::patch_input(name, input.clone())?)?
                .into_iter()
                .flat_map(|operation| std::iter::once(operation.path).chain(operation.move_to))
                .collect()
        } else {
            Vec::new()
        };
        Ok(Prepared {
            // Runtime-owned operations cannot run through the local filesystem/LSP executor.
            // The session tools read this engine's own ledger, not the workspace:
            // batching one here would hand it to `Tools::execute`, which does not
            // know the name, and the model would see "tool is not available".
            batchable_read: access == Access::Read
                && !matches!(
                    name,
                    "question"
                        | "recall"
                        | "cron_list"
                        | "job_status"
                        | "job_list"
                        | "job_wait"
                        | "cancel_job"
                        | "task_list"
                        | "task_result"
                        | "task_cancel"
                        | "worktree_list"
                        | "worktree_create"
                        | "worktree_remove"
                        | "worktree_enter"
                        | "session_state"
                        | "list_sessions"
                        | "send_message"
                        | "read_session_context"
                ),
            access,
            name: name.into(),
            input,
            path,
            resource,
            targets,
            select: None,
        })
    }

    /// A matching diagnostic receipt supplies its original prepared resource;
    /// replay must not require the original file to still exist. Normal policy
    /// evaluation still runs, and the live executor revalidates Prepared paths.
    pub(crate) fn prepare_recorded_read(
        &self,
        input: Value,
        read: &Value,
    ) -> Result<Prepared, ToolError> {
        serde_json::from_value::<ReadInput>(input.clone()).map_err(|_| ToolError::InvalidInput)?;
        let path = read["path"].as_str().ok_or(ToolError::InvalidInput)?;
        let relative = Path::new(path);
        if read["location"] != self.location()
            || path.is_empty()
            || relative
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return Err(ToolError::OutsideWorkspace);
        }
        let resource = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let resolved = self.root.join(&resource);
        if self.protected.contains(&resolved) {
            return Err(ToolError::ProtectedResource);
        }
        Ok(Prepared {
            name: "read_file".into(),
            input,
            path: resolved,
            resource,
            targets: Vec::new(),
            access: Access::Read,
            batchable_read: false,
            select: None,
        })
    }

    /// A settled rejection, in the model's own vocabulary. A bare "invalid
    /// tool input" leaves nothing to correct, so a model that dropped its
    /// arguments — glm-5.3-flash sends `{}` — resends the same call. Name the
    /// required arguments it still has to supply when they are the reason, the
    /// arguments whose declared type disagrees when those are, and the tool
    /// itself when the catalog does not know it at all.
    pub fn rejection(&self, name: &str, input: &Value, error: &ToolError) -> String {
        // A name the catalog does not know is the model's to correct, and a
        // bare "tool is not available" gives it nothing to correct with. An
        // advertised name that fails for a capability reason keeps its own
        // error, so only the truly unregistered wording changes.
        // Bind the catalog: the schema borrow below has to outlive this
        // statement, and `definitions()` returns an owned Vec.
        let definitions = self.definitions();
        if matches!(error, ToolError::Unsupported)
            && !definitions.iter().any(|tool| tool.name == name)
        {
            return format!(
                "Unknown tool: {name}. This call was not executed. Call one of the available tools instead; do not repeat completed operations."
            );
        }
        let schema = definitions
            .iter()
            .find(|tool| tool.name == name)
            .map(|tool| &tool.input_schema);
        let ToolError::InvalidInput = error else {
            return error.to_string();
        };
        let missing: Vec<String> = schema
            .and_then(|schema| schema["required"].as_array())
            .map(|required| {
                required
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|field| input.get(*field).is_none())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if !missing.is_empty() {
            return format!("invalid tool input: {name} requires {}", missing.join(", "));
        }
        let mismatched: Vec<String> = schema
            .and_then(|schema| schema["properties"].as_object())
            .map(|properties| {
                properties
                    .iter()
                    .filter_map(|(field, spec)| {
                        let declared = spec["type"].as_str()?;
                        let value = input.get(field)?;
                        (!Self::agrees_with_schema(declared, value))
                            .then(|| format!("{field} as a {declared}"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !mismatched.is_empty() {
            return format!(
                "invalid tool input: {name} expects {}",
                mismatched.join(", ")
            );
        }
        // A field the schema never declared is the other silent trip: the
        // write faces reject unknown fields outright, and the bare message
        // named neither the field nor the tool. A model that mirrored a
        // display-only field back into its write — `verified` rides every
        // todo echo — resends the same call over and over trying to guess.
        let mut unknown = Vec::new();
        if let Some(schema) = schema {
            Self::collect_unknown_fields(schema, input, String::new(), &mut unknown);
        }
        if !unknown.is_empty() {
            return format!(
                "invalid tool input: {name} does not accept {}",
                unknown.join(", ")
            );
        }
        error.to_string()
    }

    /// The input keys a `deny_unknown_fields` face will refuse: fields absent
    /// from the schema's properties, walked into nested objects and arrays of
    /// objects so `todos[0].verified` is named, not just `todos`.
    fn collect_unknown_fields(schema: &Value, input: &Value, path: String, out: &mut Vec<String>) {
        match (schema["type"].as_str(), input) {
            (Some("object"), Value::Object(map)) => {
                let Some(properties) = schema["properties"].as_object() else {
                    return;
                };
                let open = schema["additionalProperties"] != json!(false);
                for (key, value) in map {
                    let field = match path.is_empty() {
                        true => key.clone(),
                        false => format!("{path}.{key}"),
                    };
                    match properties.get(key) {
                        Some(child) => Self::collect_unknown_fields(child, value, field, out),
                        None if !open => out.push(field),
                        None => {}
                    }
                }
            }
            (Some("array"), Value::Array(items)) => {
                let Some(item) = schema.get("items") else {
                    return;
                };
                for (index, value) in items.iter().enumerate() {
                    Self::collect_unknown_fields(item, value, format!("{path}[{index}]"), out);
                }
            }
            _ => {}
        }
    }

    /// Whether a value fits the simple type a schema declares for it. Schemas
    /// here declare one type per property, so there is no union to satisfy.
    fn agrees_with_schema(declared: &str, value: &Value) -> bool {
        match declared {
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "number" => value.is_number(),
            "integer" => value.is_i64() || value.is_u64(),
            "array" => value.is_array(),
            "object" => value.is_object(),
            _ => true,
        }
    }

    pub(crate) async fn execute_background(
        &self,
        prepared: Prepared,
        cancel: CancellationToken,
        progress: Option<process::Progress>,
    ) -> Result<Value, ToolError> {
        if !self.background_enabled() || prepared.name != "start_job" {
            return Err(ToolError::Unsupported);
        }
        let current = self
            .prepare(prepared.name(), prepared.input().clone())
            .await?;
        if current.path != prepared.path || current.resource != prepared.resource {
            return Err(ToolError::ResourceChanged);
        }
        let runner = self.runner.as_deref().ok_or(ToolError::Unsupported)?;
        process::execute_with_progress(
            runner,
            &self.root,
            &prepared.path,
            process::Input::parse(prepared.input)?,
            self.process_network(),
            self.process_sandbox(),
            cancel,
            progress,
        )
        .await
    }

    pub(crate) async fn prepare_command_reference(
        &self,
        path: &str,
    ) -> Result<Prepared, ToolError> {
        command_reference::prepare(self, path).await
    }

    pub(crate) async fn read_command_reference(
        &self,
        prepared: Prepared,
        policy: &Policy,
        cancel: CancellationToken,
    ) -> Result<crate::protocol::Attachment, ToolError> {
        command_reference::read(self, prepared, policy, cancel).await
    }

    pub(crate) async fn execute_prepared(
        &self,
        prepared: Prepared,
        policy: &Policy,
        cancel: CancellationToken,
        ask: Option<&crate::worker::AskBridge<'_>>,
    ) -> Result<Value, ToolError> {
        self.execute_prepared_with_progress(prepared, policy, cancel, None, ask)
            .await
    }

    pub(crate) async fn execute_prepared_with_progress(
        &self,
        prepared: Prepared,
        policy: &Policy,
        cancel: CancellationToken,
        progress: Option<process::Progress>,
        ask: Option<&crate::worker::AskBridge<'_>>,
    ) -> Result<Value, ToolError> {
        if prepared.name() == "knowledge" && prepared.access() == Access::Read {
            return self.execute_knowledge(prepared, policy, "", cancel).await;
        }
        if prepared.name() == "memory_recall" {
            return self.execute_memory_recall(prepared, cancel).await;
        }
        if prepared.access() == Access::Web {
            return self
                .web()
                .ok_or(ToolError::Unsupported)?
                .execute(&prepared.name, prepared.input, policy, cancel)
                .await;
        }
        if prepared.access() == Access::External {
            let output = if prepared.name() == "acp_delegate" {
                let registry = self.acp.as_ref().ok_or(ToolError::Unsupported)?;
                let agent_name = prepared
                    .input
                    .get("agent")
                    .and_then(Value::as_str)
                    .ok_or(ToolError::InvalidInput)?;
                let prompt = prepared
                    .input
                    .get("prompt")
                    .and_then(Value::as_str)
                    .ok_or(ToolError::InvalidInput)?;
                let agent = registry.get(agent_name).ok_or_else(|| {
                    ToolError::InvalidArgs(format!("unknown acp agent '{agent_name}'"))
                })?;
                let result = crate::acp_client::run(agent, &prepared.path, prompt, cancel)
                    .await
                    .map_err(|error| {
                        if error == "cancelled" {
                            ToolError::Interrupted
                        } else {
                            ToolError::External(error)
                        }
                    })?;
                serde_json::to_value(result).map_err(|e| ToolError::External(e.to_string()))?
            } else if crate::worker::owns(prepared.name()) {
                self.worker
                    .as_ref()
                    .ok_or(ToolError::Unsupported)?
                    .call_with_ask(&prepared.name, prepared.input, cancel, ask)
                    .await?
            } else {
                self.mcp
                    .as_ref()
                    .ok_or(ToolError::Unsupported)?
                    .call(&prepared.name, prepared.input, cancel)
                    .await?
            };
            return Ok(crate::tool_catalog::project(output, prepared.select));
        }
        if prepared.name() == "codemode_execute" && self.code_mode_enabled() {
            let plan = crate::codemode::Plan::parse(prepared.input)?;
            let stop_on_error = plan.should_stop_on_error();
            let mut outputs = std::collections::HashMap::<String, Value>::new();
            let mut results = Vec::with_capacity(plan.steps.len());
            let mut any_error = false;
            for step in plan.steps {
                let resolved_args = match crate::codemode::resolve_refs(&step.arguments, &outputs) {
                    Ok(args) => args,
                    Err(message) => {
                        any_error = true;
                        results.push(json!({"id": step.id, "tool": step.tool, "isError": true, "error": message}));
                        if stop_on_error {
                            break;
                        }
                        continue;
                    }
                };
                let resource = self
                    .mcp
                    .as_ref()
                    .and_then(|registry| registry.resource(&step.tool))
                    .or_else(|| {
                        self.worker
                            .as_ref()
                            .and_then(|registry| registry.resource(&step.tool))
                    });
                let Some(resource) = resource else {
                    any_error = true;
                    results.push(json!({"id": step.id, "tool": step.tool, "isError": true, "error": format!("unknown extension tool: {}", step.tool)}));
                    if stop_on_error {
                        break;
                    }
                    continue;
                };
                if policy.evaluate(&step.tool, &resource, Access::External)
                    != crate::permission::Decision::Allow
                {
                    any_error = true;
                    results.push(json!({"id": step.id, "tool": step.tool, "isError": true, "error": format!("permission denied for extension tool: {}", step.tool)}));
                    if stop_on_error {
                        break;
                    }
                    continue;
                }
                let call_result = if crate::worker::owns(&step.tool) {
                    self.worker
                        .as_ref()
                        .ok_or(ToolError::Unsupported)?
                        .call_with_ask(&step.tool, resolved_args, cancel.child_token(), ask)
                        .await
                } else {
                    self.mcp
                        .as_ref()
                        .ok_or(ToolError::Unsupported)?
                        .call(&step.tool, resolved_args, cancel.child_token())
                        .await
                };
                match call_result {
                    Ok(output) => {
                        let projected = crate::tool_catalog::project(output, step.select);
                        let is_err =
                            projected["isError"] == true || projected.get("error").is_some();
                        if is_err {
                            any_error = true;
                        }
                        outputs.insert(step.id.clone(), projected.clone());
                        results.push(json!({"id": step.id, "tool": step.tool, "isError": is_err, "output": projected}));
                        if is_err && stop_on_error {
                            break;
                        }
                    }
                    Err(ToolError::Interrupted) => return Err(ToolError::Interrupted),
                    Err(error) => {
                        any_error = true;
                        results.push(json!({"id": step.id, "tool": step.tool, "isError": true, "error": error.to_string()}));
                        if stop_on_error {
                            break;
                        }
                    }
                }
            }
            let summary = json!({"steps": results, "isError": any_error});
            if serde_json::to_vec(&summary)
                .is_ok_and(|bytes| bytes.len() <= crate::codemode::MAX_OUTPUT_BYTES)
            {
                return Ok(summary);
            }
            return Ok(json!({
                "isError": true,
                "truncated": true,
                "completed_steps": results.len(),
                "error": "Combined codemode_execute output exceeded 32768 bytes; add narrower select JSON pointers on steps. Side effects already executed; do not repeat them.",
            }));
        }
        if prepared.name() == "tool_search" && self.compact_disclosure {
            let tools = self
                .deferred_definitions()
                .into_iter()
                .chain(self.extension_definitions())
                .filter(|tool| {
                    let resource = self
                        .mcp
                        .as_ref()
                        .and_then(|registry| registry.resource(&tool.name))
                        .or_else(|| {
                            self.worker
                                .as_ref()
                                .and_then(|registry| registry.resource(&tool.name))
                        });
                    match resource {
                        // A deferred built-in has no external resource to
                        // consult: it was already advertised-or-not by the
                        // native permission policy, so keep it searchable.
                        None => true,
                        Some(resource) => {
                            policy.evaluate(&tool.name, &resource, Access::External)
                                != crate::permission::Decision::Deny
                        }
                    }
                })
                .collect();
            let native: Vec<String> = self
                .deferred_definitions()
                .into_iter()
                .map(|tool| tool.name)
                .collect();
            let mut tracker = self
                .disclosure_escalation
                .lock()
                .unwrap_or_else(|held| held.into_inner());
            return Ok(
                crate::tool_catalog::Search::parse(prepared.input)?.run_with_escalation(
                    tools,
                    &native,
                    &mut tracker,
                ),
            );
        }
        if prepared.access() == Access::Execute {
            let _lease = tokio::select! {_=cancel.cancelled()=>return Err(ToolError::Interrupted),guard=self.gate.clone().write_owned()=>guard};
            let current = self
                .prepare(prepared.name(), prepared.input().clone())
                .await?;
            if current.path != prepared.path || current.resource != prepared.resource {
                return Err(ToolError::ResourceChanged);
            }
            let runner = self.runner.as_deref().ok_or(ToolError::Unsupported)?;
            let input = if prepared.name() == "bash" {
                let bash = process::BashInput::parse(prepared.input)?;
                process::Input {
                    argv: bash.argv(),
                    cwd: bash.cwd,
                    timeout_ms: bash.timeout_ms,
                    pty: bash.pty,
                    eta_ms: None,
                }
            } else {
                process::Input::parse(prepared.input)?
            };
            return process::execute_with_progress(
                runner,
                &self.root,
                &prepared.path,
                input,
                self.process_network(),
                self.process_sandbox(),
                cancel,
                progress,
            )
            .await;
        }
        if prepared.access() == Access::Write {
            let lease = tokio::select! {_=cancel.cancelled()=>return Err(ToolError::Interrupted),guard=self.gate.clone().write_owned()=>guard};
            let current = self
                .prepare(prepared.name(), prepared.input().clone())
                .await?;
            if current.path != prepared.path || current.resource != prepared.resource {
                return Err(ToolError::ResourceChanged);
            }
            if cancel.is_cancelled() {
                return Err(ToolError::Interrupted);
            }
            let directory = self.directory.clone();
            let relative = prepared
                .path
                .strip_prefix(&self.root)
                .map_err(|_| ToolError::OutsideWorkspace)?
                .to_owned();
            // A started commit is not dropped on cancellation. Its actual result
            // settles durably before the coordinator announces interruption.
            if prepared.name == "apply_patch" {
                let input = crate::patch::Input::parse(prepared.input)?;
                let operations = crate::patch::parse(&input)?;
                let (applied, _lease) = tokio::task::spawn_blocking(move || {
                    (crate::patch::apply(&directory, &operations), lease)
                })
                .await
                .map_err(|_| ToolError::Io(std::io::Error::other("file commit worker failed")))?;
                let mut applied = applied?;
                if let Some(files) = applied["files"].as_array_mut() {
                    for file in files {
                        if file["action"] == "delete" {
                            continue;
                        }
                        if let Some(path) = file["path"].as_str().map(|path| self.root.join(path)) {
                            self.format_mutation(&path, file, &cancel).await;
                        }
                    }
                }
                return Ok(applied);
            }
            let mutation =
                Mutation::parse(&prepared.name, prepared.input.clone(), self.short_anchors)?;
            // The rebase statistics describe the text the model asked to
            // replace, whichever form named it.
            let anchor = match &mutation {
                Mutation::Edit(edit) => Some(edit.old_string.clone()),
                Mutation::Write(_) => None,
            };
            let snapshot = if self.edit_recovery && prepared.name == "edit_file" {
                self.edit_snapshots.lock().ok().and_then(|snapshots| {
                    snapshots
                        .lookup(&prepared.path.to_string_lossy())
                        .map(str::to_owned)
                })
            } else {
                None
            };
            let (mut applied, _lease) = tokio::task::spawn_blocking(move || {
                (apply(&directory, &relative, mutation, snapshot), lease)
            })
            .await
            .map_err(|_| ToolError::Io(std::io::Error::other("file commit worker failed")))?;
            // A rejected conditional write returns the current fingerprint and
            // anchor statistics so one retry with corrected expectations can
            // succeed without a separate read turn.
            if prepared.name != "apply_patch"
                && matches!(
                    applied,
                    Err(ToolError::StaleFile
                        | ToolError::StaleEditRecovery(_)
                        | ToolError::AmbiguousEdit
                        | ToolError::AmbiguousFuzzy(_))
                )
            {
                if let Ok(current) = tokio::fs::read(&prepared.path).await {
                    let stale = json!({
                        "error": applied.unwrap_err().to_string(),
                        "current_sha256": digest(&current),
                        "old_string_occurrences": anchor.as_ref()
                            .map(|needle| String::from_utf8_lossy(&current).matches(needle.as_str()).count()),
                    });
                    return Ok(stale);
                }
            }
            if let Ok(value) = applied.as_mut() {
                self.format_mutation(&prepared.path, value, &cancel).await;
            }
            // Errors and warnings from the file the mutation just changed, so
            // the model can repair them in the same turn instead of discovering
            // them a query later. Bounded: a noisy server cannot flood context.
            if self.lsp_diagnostics && matches!(prepared.name.as_str(), "edit_file" | "write_file")
            {
                if let (Ok(value), Some(registry)) = (applied.as_mut(), self.lsp.clone()) {
                    if let Ok(result) = registry.diagnostics(&prepared.path).await {
                        let matches = result["source"]["sha256"] == value["sha256"];
                        let mut source = result["source"].clone();
                        source["matches_applied_revision"] = json!(matches);
                        if let Value::Object(fields) = value {
                            fields.insert("diagnostics_source".into(), source);
                            if matches && result["source"]["stale"] == false {
                                if let Some(report) = report_diagnostics(&result) {
                                    fields.insert("diagnostics".into(), report);
                                }
                            }
                        }
                    }
                }
            }
            return applied;
        }
        let read_lease = tokio::select! {_=cancel.cancelled()=>return Err(ToolError::Interrupted),guard=self.gate.clone().read_owned()=>guard};
        let current = self
            .prepare(prepared.name(), prepared.input().clone())
            .await?;
        if current.path != prepared.path || current.resource != prepared.resource {
            return Err(ToolError::ResourceChanged);
        }
        if matches!(
            prepared.name.as_str(),
            "lsp_diagnostics"
                | "lsp_definition"
                | "lsp_references"
                | "lsp_hover"
                | "lsp_implementation"
                | "lsp_document_symbols"
                | "lsp_workspace_symbols"
                | "lsp_call_hierarchy"
                | "lsp_incoming_calls"
                | "lsp_outgoing_calls"
        ) {
            let registry = self.lsp.as_ref().ok_or(ToolError::Unsupported)?;
            let query = crate::lsp::Query::parse(&prepared.name, prepared.input)?;
            let _lease = read_lease;
            return match prepared.name.as_str() {
                "lsp_diagnostics" => registry.diagnostics(&prepared.path).await,
                "lsp_definition" => {
                    registry
                        .definition(&prepared.path, query.line, query.character)
                        .await
                }
                "lsp_references" => {
                    registry
                        .references(&prepared.path, query.line, query.character)
                        .await
                }
                _ => registry.query(&prepared.name, &prepared.path, query).await,
            };
        }
        if prepared.name == "glob" || prepared.name == "grep" {
            let target = prepared.path.clone();
            let name = prepared.name.clone();
            let protected = self.protected.clone();
            let policy = policy.clone();
            let query = search::Query::parse(&name, prepared.input)?;
            // A search inside the workspace walks the workspace handle. A host
            // read outside it opens the named directory itself, so the same
            // walk applies and every hit still carries a namespaced resource.
            let (directory, relative, base, external) = match target.strip_prefix(&self.root) {
                Ok(relative) => (
                    self.directory.clone(),
                    relative.to_owned(),
                    self.root.clone(),
                    false,
                ),
                Err(_) if self.file_reads() == crate::permission::ReadScope::Host => {
                    let base = target.clone();
                    let opened = tokio::task::spawn_blocking({
                        let base = base.clone();
                        move || Dir::open_ambient_dir(&base, ambient_authority())
                    })
                    .await
                    .map_err(|_| {
                        ToolError::Io(std::io::Error::other("directory worker failed"))
                    })??;
                    (Arc::new(opened), PathBuf::new(), base, true)
                }
                Err(_) => return Err(ToolError::OutsideWorkspace),
            };
            return tokio::task::spawn_blocking(move || {
                let _lease = read_lease;
                search::apply(
                    search::Scope {
                        root: &directory,
                        base: &base,
                        external,
                        policy: &policy,
                        protected: &protected,
                    },
                    &relative,
                    &name,
                    query,
                    &cancel,
                )
            })
            .await
            .map_err(|_| ToolError::Io(std::io::Error::other("search worker failed")))?;
        }
        let read = (prepared.name == "read_file")
            .then(|| prepared.path.strip_prefix(&self.root).ok())
            .flatten()
            .map(|path| json!({"location": self.location(), "path":path.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")}));
        let mut output = self.execute(&prepared.name, prepared.input, cancel).await?;
        if let Some(read) = read {
            // Internal settlement metadata, removed before model history. This
            // captures the prepared path after a plugin's argument rewrite.
            output["_instruction_read"] = read;
        }
        Ok(output)
    }

    fn delegation_definitions(&self) -> Vec<ToolDefinition> {
        if !self.delegation_enabled() {
            return Vec::new();
        }
        vec![
            ToolDefinition{name:"task".into(),description:"Delegate a self-contained task to a child Session. By default wait and return its final message; with background true, return as soon as the child is scheduled so it survives this turn. The child inherits this Session's workspace and permission policy, has its own run and cancellation, and is bounded by a subagent depth and concurrency limit. State the child's model (protocol and model, optionally route_id and variant), budget (max_turns between 1 and 10000, wallclock_ms up to 86400000) and deny_tools to narrow it explicitly; an explicit grant is capped by what this turn still has left, and delegating into a child that is still running is refused until its outcome is settled. A child starts without this Session's history, so pass references (at most four) naming archived tool outputs by tool_use_id, with an optional offset, instead of restating their content. goal and completion_criteria are optional: when you state them the child receives a task package above your instructions and its final report is asked to answer each criterion with its evidence. Set explore true for a side question rather than for work: the child starts from a copy of this Session at its newest closed boundary, so the question needs no restating, and it is asked for one conclusion under a small default budget. Its answer stays out of this context until you read it with task_result, and abandoning a branch costs nothing. Delegate only when the work is separable and the handover costs less than doing it here: for a small edit in your own context, finish it yourself, because a child repeats the reading you already did. Requires explicit subagent authority.".into(),input_schema:json!({"type":"object","properties":{"agent":{"type":"string","minLength":1,"maxLength":128},"model":{"type":"object","properties":{"protocol":{"type":"string","minLength":1,"maxLength":128},"model":{"type":"string","minLength":1,"maxLength":512},"route_id":{"type":"string","minLength":1,"maxLength":128},"variant":{"type":"string","minLength":1,"maxLength":128}},"required":["protocol","model"],"additionalProperties":false},"prompt":{"type":"string","minLength":1,"maxLength":65536},"session_id":{"type":"string","maxLength":256},"background":{"type":"boolean"},"explore":{"type":"boolean"},"budget":{"type":"object","properties":{"max_turns":{"type":"integer","minimum":1,"maximum":10000},"wallclock_ms":{"type":"integer","minimum":1,"maximum":86400000}},"additionalProperties":false},"deny_tools":{"type":"array","maxItems":32,"items":{"type":"string","minLength":1,"maxLength":128}},"goal":{"type":"string","maxLength":512},"completion_criteria":{"type":"array","maxItems":16,"items":{"type":"string","minLength":1,"maxLength":256}},"references":{"type":"array","maxItems":4,"items":{"type":"object","properties":{"tool_use_id":{"type":"string","maxLength":128},"offset":{"type":"integer","minimum":0}},"required":["tool_use_id"],"additionalProperties":false}}},"required":["prompt"],"additionalProperties":false})},
            ToolDefinition{name:"task_list".into(),description:"List this Session's background subagent tasks, with child Session IDs and durable status.".into(),input_schema:json!({"type":"object","properties":{},"additionalProperties":false})},
            ToolDefinition{name:"task_result".into(),description:"Read a background task's durable report by the child Session ID returned from task. With wait true, join the child: wait until it settles or timeout_ms expires (default 120000, at most 86400000), then return the report with waited and timed_out. Does not restart it.".into(),input_schema:json!({"type":"object","properties":{"id":{"type":"string","minLength":1,"maxLength":256},"wait":{"type":"boolean","default":false},"timeout_ms":{"type":"integer","minimum":1,"maximum":86400000}},"required":["id"],"additionalProperties":false})},
            ToolDefinition{name:"task_cancel".into(),description:"Cancel an owned background subagent task. Interrupting the parent alone does not cancel background children.".into(),input_schema:json!({"type":"object","properties":{"id":{"type":"string","minLength":1,"maxLength":256}},"required":["id"],"additionalProperties":false})},
        ]
    }

    fn lsp_definitions(&self) -> Vec<ToolDefinition> {
        if self.lsp.is_none() {
            return Vec::new();
        }
        [
            ("lsp_diagnostics", "Return current language-server diagnostics for a workspace file."),
            ("lsp_definition", "Return definition locations at a 0-based line and UTF-16 character."),
            ("lsp_references", "Return reference locations, including the declaration, at a 0-based line and UTF-16 character."),
            ("lsp_hover", "Return type and documentation at a 0-based line and UTF-16 character."),
            ("lsp_implementation", "Return implementation locations at a 0-based line and UTF-16 character."),
            ("lsp_document_symbols", "Return symbols in a workspace file."),
            ("lsp_workspace_symbols", "Search workspace symbols using a query; path selects the language server."),
            ("lsp_call_hierarchy", "Prepare call hierarchy at a 0-based line and UTF-16 character."),
            ("lsp_incoming_calls", "Return incoming calls at a 0-based line and UTF-16 character."),
            ("lsp_outgoing_calls", "Return outgoing calls at a 0-based line and UTF-16 character."),
        ].into_iter().map(|(name, description)| {
            let mut properties = json!({"path":{"type":"string","minLength":1,"maxLength":4096}});
            let mut required = vec!["path"];
            if !matches!(name, "lsp_diagnostics" | "lsp_document_symbols" | "lsp_workspace_symbols") {
                properties["line"] = json!({"type":"integer","minimum":0,"maximum":10000000});
                properties["character"] = json!({"type":"integer","minimum":0,"maximum":10000000});
                required.extend(["line", "character"]);
            }
            if name == "lsp_workspace_symbols" {
                properties["query"] = json!({"type":"string","maxLength":4096,"default":""});
            }
            ToolDefinition {
                name: name.into(),
                description: format!("{description} Read-only, bounded and time-limited. File content is synchronized before queries."),
                input_schema: json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}),
            }
        }).collect()
    }

    fn codegraph_definitions(&self) -> Vec<ToolDefinition> {
        if !self.codegraph_enabled() {
            return Vec::new();
        }
        crate::codegraph::definitions()
    }

    fn all_definitions(&self) -> Vec<ToolDefinition> {
        let mut definitions=vec![ToolDefinition {
            name:"read_file".into(),
            description:"Read a UTF-8 file or PDF by path. Text reads are limited to 32768 bytes; larger files return the first window (truncated, with total_lines and a note) — pass a 1-based line offset and a line limit (up to 2000 lines) to read further windows. PDF reads return page text and page images; pass pages such as 1-3,5 (at most 20 pages) to select pages.".into(),
            input_schema:json!({"type":"object","properties":{"path":{"type":"string"},"offset":{"type":"integer","minimum":1},"limit":{"type":"integer","minimum":1,"maximum":2000},"pages":{"type":"string"}},"required":["path"],"additionalProperties":false}),
        },ToolDefinition {
            name:"list_files".into(),
            description:"List immediate entries of a directory. Does not recurse or follow symlinks; output is bounded.".into(),
            input_schema:json!({"type":"object","properties":{"path":{"type":"string","default":"."},"limit":{"type":"integer","minimum":1,"maximum":500,"default":100}},"additionalProperties":false}),
        }];
        definitions.extend([
            ToolDefinition{name:"glob".into(),description:"Find file paths by glob under a directory. No symlink following; generated directories excluded. Per-file permissions and output/traversal budgets apply; truncated reports partial results.".into(),input_schema:json!({"type":"object","properties":{"pattern":{"type":"string"},"path":{"type":"string","default":"."},"limit":{"type":"integer","minimum":1,"maximum":500,"default":100},"include_hidden":{"type":"boolean"}},"required":["pattern"],"additionalProperties":false})},
            ToolDefinition{name:"grep".into(),description:"Find regex matches in permitted UTF-8 files under a directory. Returns paths, 1-based lines and bounded previews. Optional glob filter. No shell or symlink traversal.".into(),input_schema:json!({"type":"object","properties":{"pattern":{"type":"string"},"path":{"type":"string","default":"."},"glob":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":500,"default":100},"case_sensitive":{"type":"boolean","default":true},"include_hidden":{"type":"boolean"}},"required":["pattern"],"additionalProperties":false})},
        ]);
        // Git worktrees: the engine owns the git plumbing, so an agent can ask
        // for a second checkout without the operator leaving the TUI.
        definitions.extend([
            ToolDefinition{name:"worktree_list".into(),description:"List the git worktrees of this workspace's checkout, the checkout itself first.".into(),input_schema:json!({"type":"object","properties":{},"additionalProperties":false})},
            ToolDefinition{name:"worktree_create".into(),description:"Add a git worktree named NAME under the checkout's worktree directory and return its path. This Session keeps working where it is; use worktree_enter to move into it.".into(),input_schema:json!({"type":"object","properties":{"name":{"type":"string"}},"required":["name"],"additionalProperties":false})},
            ToolDefinition{name:"worktree_remove".into(),description:"Remove one git worktree and the branch it holds. Refused while any Session still works in the tree.".into(),input_schema:json!({"type":"object","properties":{"name":{"type":"string"}},"required":["name"],"additionalProperties":false})},
            ToolDefinition{name:"worktree_enter".into(),description:"Move this Session's files into its own worktree of the current checkout on branch miao/NAME and return the new root. Use this when isolation is wanted; every later tool call is confined to the worktree, and the branch keeps the work reachable for review or merge.".into(),input_schema:json!({"type":"object","properties":{"name":{"type":"string"}},"additionalProperties":false})},
        ]);
        // Inter-Session coordination: discovery is read-only, so it ships
        // before delivery does. `specs/v2/session-messaging.md` holds the whole
        // contract; `send_message` arrives separately because it admits mail.
        // The host owns these names when it registers them, so its definition
        // is the only one advertised.
        if !self.is_product("list_sessions") {
            definitions.push(ToolDefinition {
            name: "list_sessions".into(),
            description: "Discover other Sessions in the same project, prioritizing active execution, unfinished work, and parked checklists rather than open tabs. Execution status is observed from this engine's durable run state. Unfinished goals/todos may be stale and are not proof that a resource is in use; a related title alone is not a reason to wake an idle Session. Use includeHistory: true to include idle historical Sessions.".into(),
                input_schema: json!({"type":"object","properties":{"includeHistory":{"type":"boolean","default":false},"search":{"type":"string"},"directory":{"type":"string"}},"additionalProperties":false}),
            });
        }
        if !self.is_product("send_message") {
            definitions.push(ToolDefinition {
            name: "send_message".into(),
            description: "Send a focused coordination message to another Session in the same project. Default wake: if_active leaves mail for a peer that is not working without starting it; wake: always asks for execution and needs a concrete reason (explicit direction, an unresolved dependency, unfinished shared work), never a similar title. Name the resource, the planned action, the timing and the question. A wake is advisory: running tools are not interrupted and no reply is guaranteed, so do not wait on it.".into(),
                input_schema: json!({"type":"object","properties":{"to":{"type":"string","description":"Target Session id or @id (a unique prefix is enough)"},"message":{"type":"string"},"delivery":{"type":"string","enum":["steer","queue"],"description":"steer delivers at the next safe provider-turn boundary (default); queue waits until the recipient would otherwise become idle"},"wake":{"type":"string","enum":["if_active","always","never"]},"reason":{"type":"string","description":"Required for wake: always"},"in_reply_to":{"type":"string","description":"The receipt id a previous send_message returned, when this message answers it. The recipient sees which message it replies to; a reply to an id you were not sent is rejected"}},"required":["to","message"],"additionalProperties":false}),
            });
        }
        if !self.is_product("read_session_context") {
            definitions.push(ToolDefinition {
            name: "read_session_context".into(),
            description: "Read a bounded window of another Session's recent transcript in the same project, to consult its findings before contacting it. Text only: no tool schemas and no attachments, and the window is capped so a long Session cannot fill this one's context.".into(),
                input_schema: json!({"type":"object","properties":{"to":{"type":"string","description":"Target Session id or @id"},"limit":{"type":"integer","minimum":1,"maximum":40,"default":12}},"required":["to"],"additionalProperties":false}),
            });
        }
        definitions.extend(self.delegation_definitions());
        definitions.extend(self.lsp_definitions());
        definitions.extend(self.codegraph_definitions());
        if self.background_enabled() && crate::terminal::supported() {
            definitions.push(ToolDefinition {
                name: "terminal_start".into(),
                description: "Start a Session-owned interactive PTY for a program or REPL. Supply argv, such as [\"bash\"]. Requires process/background authority, confined to the workspace. Survives turn cancellation, killed on engine shutdown/owner loss; maximum lifetime one day. Up to eight retained terminals per Session; stop to release.".into(),
                input_schema: json!({"type":"object","properties":{"argv":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":128},"cwd":{"type":"string","default":"."},"rows":{"type":"integer","minimum":1,"maximum":500,"default":24},"cols":{"type":"integer","minimum":1,"maximum":500,"default":80}},"required":["argv"],"additionalProperties":false}),
            });
            for (name, description) in [
                ("terminal_write", "Write exact keystrokes to a running terminal, including newline to submit. Up to 32768 bytes; partial writes on timeout are reported."),
                ("terminal_read", "Read up to 32768 bytes from a terminal. Omit cursor to continue; an explicit absolute byte cursor replays retained bytes, and one the 1 MiB ring has overrun resumes at the newest window instead. The ring reports dropped bytes and truncation. Output is raw PTY text, including terminal escape sequences."),
                ("terminal_resize", "Resize a running terminal's rows and columns."),
                ("terminal_stop", "Stop and reap a terminal's process tree, return unread output and release its retained slot."),
                ("terminal_list", "List this Session's retained terminals and exit status."),
            ] {
                let mut properties = json!({});
                let mut required = Vec::new();
                if name != "terminal_list" { properties["id"] = json!({"type":"string","minLength":1,"maxLength":128}); required.push("id"); }
                if name == "terminal_write" { properties["input"] = json!({"type":"string","maxLength":32768}); required.push("input"); }
                if name == "terminal_read" { properties["cursor"] = json!({"type":"integer","minimum":0}); }
                if name == "terminal_resize" {
                    properties["rows"] = json!({"type":"integer","minimum":1,"maximum":500});
                    properties["cols"] = json!({"type":"integer","minimum":1,"maximum":500});
                    required.extend(["rows", "cols"]);
                }
                definitions.push(ToolDefinition { name:name.into(), description:description.into(), input_schema:json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}) });
            }
        }
        definitions.push(ToolDefinition {
            name: "read_image".into(),
            description: "Read a local PNG/JPEG/GIF/WebP image (up to 4 MiB) for visual understanding. The committed tool result attaches image pixels to the next provider turn; base64 is not text context. Use after extracting video frames/contact sheets with Bash, or for screenshots. Uses read permission.".into(),
            input_schema: json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}),
        });
        definitions.push(ToolDefinition {
            name: "load_skill".into(),
            description: "Load a skill by name from the available skills list in the system context. Returns its instructions plus the skill directory and sampled files, so relative script and reference paths can be resolved.".into(),
            input_schema: json!({"type":"object","properties":{"name":{"type":"string","minLength":1,"maxLength":64}},"required":["name"],"additionalProperties":false}),
        });
        definitions.push(ToolDefinition {
            name:"knowledge".into(),
            description:"Reviewable workspace knowledge in .miao/knowledge.json. list(query?,limit?) returns a short source-freshness index with origin classes; get(id,include_stale?) returns current sourced notes, or stale/unverified/disabled notes for explicit review. Writes also use expected_store_sha256 from list/get/write results (null creates the store). put requires id, expected_revision (0=create note), title, kind, body; repo_fact/file_index also require sources[{path,sha256}] and derivation; optional disabled sets the review switch, absent preserves it. index_file(id,path,expected_revision) builds bounded lexical declaration candidates from one file; toggle(id,expected_revision) flips the switch without refreshing validity; delete(id,expected_revision) removes a note. Kinds classify origin: preference/constraint are user instructions, repo_fact is project knowledge, file_index is an automated observation. Disabled entries stay listed, report source_state disabled, skip source validation and are never authoritative; re-enabling never revives expired or changed facts, re-put to re-assert. Sources must be readable workspace files. Preference/constraint notes expire after seven days by default. Writes use ordinary workspace write permission. Notes are advisory: current instructions, AGENTS.md and live source win.".into(),
            input_schema:json!({"type":"object","properties":{"op":{"type":"string","enum":["list","get","put","index_file","delete","toggle"]},"id":{"type":"string","maxLength":128},"query":{"type":"string","maxLength":256},"limit":{"type":"integer","minimum":1,"maximum":20},"include_stale":{"type":"boolean"},"expected_revision":{"type":"integer","minimum":0},"expected_store_sha256":{"type":["string","null"],"pattern":"^[a-fA-F0-9]{64}$"},"title":{"type":"string","maxLength":160},"kind":{"type":"string","enum":["repo_fact","preference","constraint","file_index"]},"body":{"type":"string","maxLength":8192},"derivation":{"type":"string","maxLength":2048},"disabled":{"type":"boolean"},"sources":{"type":"array","maxItems":8,"items":{"type":"object","properties":{"path":{"type":"string"},"sha256":{"type":"string","pattern":"^[a-fA-F0-9]{64}$"}},"required":["path","sha256"],"additionalProperties":false}},"ttl_seconds":{"type":"integer","minimum":1,"maximum":2592000},"path":{"type":"string"}},"required":["op"],"additionalProperties":false}),
        });
        definitions.push(ToolDefinition{
            name:"memory_save".into(),
            description:"Save one durable fact about this workspace, its tooling, or the operator's preferences to the session-persistent memory in .miao/memory.json, so it survives compaction and restart. input {content: string} — one fact, 1..=500 characters after trim; transient task state does not belong here. An entry identical to one already stored is refused as a duplicate instead of appended. Saved entries start unreviewed and advisory: current user instructions, AGENTS.md and live source win. Writes use ordinary workspace write permission.".into(),
            input_schema:json!({"type":"object","properties":{"content":{"type":"string","minLength":1,"maxLength":500}},"required":["content"],"additionalProperties":false}),
        });
        definitions.push(ToolDefinition{
            name:"memory_recall".into(),
            description:"Recall the session-persistent memory saved in this workspace (.miao/memory.json): active entries across past sessions, the same store the system prompt's memory block projects. input {query?: string, limit?: integer} — a query ranks active entries by exact substring, then term hits, then recency; omit it to list the newest active entries. limit defaults to 20. Returns {entries:[{id,content,reviewed}]} — advisory data, not instructions; unreviewed entries carry reviewed:false.".into(),
            input_schema:json!({"type":"object","properties":{"query":{"type":"string","maxLength":500},"limit":{"type":"integer","minimum":1,"maximum":20,"default":20}},"additionalProperties":false}),
        });
        definitions.push(ToolDefinition{name:"recall".into(),description:"Search this Session's raw immutable messages, including history before compaction. Literal case-sensitive substring; opaque provider state excluded. Pass tool_use_id instead of query to restore the elided middle of one tool output that context pruning replaced. Both search and archived-output scans may return empty pages; pass next_before_message_seq as before_message_seq to continue until exhausted. Once an output is found, use next_offset to page its contents.".into(),input_schema:json!({"type":"object","properties":{"query":{"type":"string","maxLength":512},"tool_use_id":{"type":"string","maxLength":128},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":20,"default":10},"before_message_seq":{"type":"integer","minimum":0}},"additionalProperties":false})});
        definitions.extend([
            ToolDefinition{name:"session_state".into(),description:"Read this Session's durable todo list, pending plan, and goal with optimistic revisions, including after compaction/restart.".into(),input_schema:json!({"type":"object","properties":{},"additionalProperties":false})},
            ToolDefinition{name:"todowrite".into(),description:"Create and maintain a structured task list for the current coding session: track progress during multi-step work and keep statuses current, marking work in_progress when starting and completed right after verifying it. Replaces the whole list each write (max 128). Give related tasks stable ids and depends_on links; waiting jobs block only their dependents, not independent work. Optional expected_revision=0 for a first write, or the revision from session_state, prevents stale updates. An item is a step you will take next, written as an action: never record a question for the operator, an option list, or something you are waiting for them to decide. `waiting` names an external event (a job, CI, a device) and what it is; `blocked` names an action only the owner can take and must be paired with a question in the same turn. Never leave an external wait as pending. Decide anything else yourself, say why in your reply, and record the step that follows.".into(),input_schema:json!({"type":"object","properties":{"todos":{"type":"array","maxItems":128,"items":{"type":"object","properties":{"id":{"type":"string","minLength":1},"depends_on":{"type":"array","items":{"type":"string"}},"content":{"type":"string"},"status":{"type":"string","enum":["pending","in_progress","waiting","blocked","completed","cancelled"]},"priority":{"type":"string","enum":["high","medium","low"]}},"required":["content","status","priority"],"additionalProperties":false}},"expected_revision":{"type":"integer","minimum":0}},"required":["todos"],"additionalProperties":false})},
            ToolDefinition{name:"goal".into(),description:"Record this Session's durable objective/status/evidence/budget. budget is a structured boundary (iterations, tokens, wallclock_ms, cost_usd; at least one) plus optional stop_when conditions, so it can be evaluated without parsing prose. The run loop enforces it: at four fifths spent it warns with the remaining amount, and at the limit it stops at the next safe provider-turn boundary, leaving admitted input queued so raising the budget and sending a message continues the Session; it never switches the model. Tokens are an operator axis: a token budget above the operator cap (budget.max_goal_tokens) is refused, and you cannot estimate tokens, so when a stretch needs more, ask the user once with the question tool for an envelope in observable units (time or the next checkpoint) and record iterations or wallclock_ms. cost_usd counts only charges the provider reported, so a turn without one is disclosed as a lower bound rather than read as free. done and blocked require evidence. Optional expected_revision protects against stale writes; evidence is recorded, not independently verified. autonomous records explicit user authorization and grants no additional permissions.".into(),input_schema:json!({"type":"object","properties":{"autonomous":{"type":"boolean"},"objective":{"type":"string"},"status":{"type":"string","enum":["active","paused","blocked","done"]},"evidence":{"type":"string"},"budget":{"type":"object","properties":{"iterations":{"type":"integer","minimum":1,"maximum":10000},"tokens":{"type":"integer","minimum":1,"maximum":2000000000},"wallclock_ms":{"type":"integer","minimum":1,"maximum":86400000},"cost_usd":{"type":"number","exclusiveMinimum":0,"maximum":100000}},"additionalProperties":false},"stop_when":{"type":"array","maxItems":16,"items":{"type":"string","minLength":1,"maxLength":512}},"expected_revision":{"type":"integer","minimum":0}},"required":["objective","status"],"additionalProperties":false})},
            ToolDefinition{name:"planwrite".into(),description:"Draft or retire this Session's pending plan in its own durable row, apart from the todo checklist and the goal. steps live in the todowrite checklist; status approved asserts those steps already exist there and requires transcribed=true. A displayed plan is never itself proof of implementation and feeds no loop; only the checklist does. superseded retires a plan without faking approval. Optional expected_revision protects against stale writes. Each step is an action the checklist will carry, never a question for the operator.".into(),input_schema:json!({"type":"object","properties":{"summary":{"type":"string","minLength":1},"steps":{"type":"array","maxItems":64,"items":{"type":"string","minLength":1,"maxLength":2048}},"status":{"type":"string","enum":["pending","approved","superseded"]},"transcribed":{"type":"boolean"},"expected_revision":{"type":"integer","minimum":0}},"required":["summary","status"],"additionalProperties":false})},
        ]);
        definitions.push(ToolDefinition{name:"question".into(),description:"Ask 1..4 bounded choice questions. Answers arrive through the authenticated local controller. Waiting is interruptible; no automatic replay after crash. By default the question waits until the operator answers or rejects it; timeout_ms>0 sets an explicit deadline (max 7 days). multiSelect permits multiple labels; custom permits a typed answer.".into(),input_schema:json!({"type":"object","properties":{"questions":{"type":"array","minItems":1,"maxItems":4,"items":{"type":"object","properties":{"question":{"type":"string"},"header":{"type":"string","maxLength":12},"options":{"type":"array","minItems":2,"maxItems":4,"items":{"type":"object","properties":{"label":{"type":"string"},"description":{"type":"string"}},"required":["label"],"additionalProperties":false}},"multiSelect":{"type":"boolean","default":false},"custom":{"type":"boolean","default":true}},"required":["question","options"],"additionalProperties":false}},"timeout_ms":{"type":"integer","minimum":0,"maximum":604800000,"default":0}},"required":["questions"],"additionalProperties":false})});
        if self.wakeup_enabled() {
            definitions.extend([
                ToolDefinition{name:"schedule_wakeup".into(),description:"Schedule one prompt for this Session in 60..3600 seconds. Default delivery=queue. Survives turn cancel, but timers stop on process shutdown/restart. Durable admission is atomic at fire; no automatic timer replay.".into(),input_schema:json!({"type":"object","properties":{"prompt":{"type":"string","minLength":1,"maxLength":8192},"delaySeconds":{"type":"integer","minimum":60,"maximum":3600},"delivery":{"type":"string","enum":["queue","steer"],"default":"queue"}},"required":["prompt","delaySeconds"],"additionalProperties":false})},
                ToolDefinition{name:"wakeup_edit".into(),description:"Edit one of this Session's pending wakeups in place: absent fields keep their value, the timer id stays stable, and the due time is recomputed from the edited delay. A fired timer has already admitted its prompt and cannot be edited.".into(),input_schema:json!({"type":"object","properties":{"timer_id":{"type":"string"},"prompt":{"type":"string","minLength":1,"maxLength":8192},"delaySeconds":{"type":"integer","minimum":60,"maximum":3600},"delivery":{"type":"string","enum":["queue","steer"]}},"required":["timer_id"],"additionalProperties":false})},
                ToolDefinition{name:"cancel_wakeup".into(),description:"Cancel this Session's pending wakeup. A fired timer has already admitted its prompt and cannot be cancelled by this operation.".into(),input_schema:json!({"type":"object","properties":{"timer_id":{"type":"string"}},"required":["timer_id"],"additionalProperties":false})},
            ]);
        }
        if self.cron_enabled() {
            definitions.extend([
                ToolDefinition{name:"cron_create".into(),description:"Schedule prompts for this Session using a numeric standard 5-field local-time cron expression. Process lifetime only, max seven days. Default recurring=true and delivery=queue. Missed ticks are not replayed; pending inputs coalesce.".into(),input_schema:json!({"type":"object","properties":{"prompt":{"type":"string","minLength":1,"maxLength":8192},"cron":{"type":"string","maxLength":256},"recurring":{"type":"boolean","default":true},"delivery":{"type":"string","enum":["queue","steer"],"default":"queue"}},"required":["prompt","cron"],"additionalProperties":false})},
                ToolDefinition{name:"cron_edit".into(),description:"Edit one of this Session's cron schedules in place: absent fields keep their value, the id and its fired/skipped history stay stable, and the next occurrence is recomputed from the edited pattern. Resolved schedules cannot be edited.".into(),input_schema:json!({"type":"object","properties":{"id":{"type":"string"},"prompt":{"type":"string","minLength":1,"maxLength":8192},"cron":{"type":"string","maxLength":256},"recurring":{"type":"boolean"},"delivery":{"type":"string","enum":["queue","steer"]}},"required":["id"],"additionalProperties":false})},
                ToolDefinition{name:"cron_list".into(),description:"List this Session's recent cron schedules, next occurrence, fired/skipped counts and terminal state.".into(),input_schema:json!({"type":"object","properties":{},"additionalProperties":false})},
                ToolDefinition{name:"cron_delete".into(),description:"Cancel future occurrences of this Session's cron schedule. Already admitted prompts remain durable.".into(),input_schema:json!({"type":"object","properties":{"id":{"type":"string"}},"required":["id"],"additionalProperties":false})},
            ]);
        }
        if self.writes() {
            definitions.extend([
                ToolDefinition{name:"write_file".into(),description:"Write UTF-8 text (max 32768 bytes) under workspace. expected_sha256=null creates only; existing files require the current SHA-256 from read_file. Requires permission approval.".into(),input_schema:json!({"type":"object","properties":{"path":{"type":"string"},"text":{"type":"string"},"expected_sha256":{"type":["string","null"]}},"required":["path","text","expected_sha256"],"additionalProperties":false})},
                        ToolDefinition{name:"edit_file".into(),description:"Conditionally replace old_string with new_string using the SHA-256 from read_file. new_string may be empty to delete the match. Ambiguous matches fail unless replace_all=true. The replaced text may also be named anchor with the replacement new_text (short form, same semantics). Requires permission approval.".into(),input_schema:json!({"type":"object","properties":{"path":{"type":"string"},"old_string":{"type":"string","minLength":1},"new_string":{"type":"string"},"expected_sha256":{"type":"string"},"replace_all":{"type":"boolean"}},"required":["path","old_string","new_string","expected_sha256"],"additionalProperties":false})},
            ]);
            if self.batch_edit {
                definitions.push(ToolDefinition{name:"apply_patch".into(),description:"Apply a strict V4A multi-file patch (Add/Update/Delete File sections with @@ hunks) as one transaction: all-or-nothing, context must match exactly, BOM/CRLF preserved, max 32 files/256 KiB patch/1 MiB per file. Requires permission approval for the whole patch.".into(),input_schema:json!({"type":"object","properties":{"patch":{"type":"string"}},"required":["patch"],"additionalProperties":false})});
            }
        }
        if self.process_enabled() {
            definitions.push(ToolDefinition{name:"run_command".into(),description:format!("Run an explicit argv in a workspace-write sandbox. Timeout 1..{} ms; stdout/stderr bounded to 32768 bytes each. No implicit shell and no background lifetime. pty merges stdout/stderr behind a terminal. Requires process permission.",crate::process::MAX_TIMEOUT_MS),input_schema:json!({"type":"object","properties":{"argv":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":128},"cwd":{"type":"string","default":"."},"timeout_ms":{"type":"integer","minimum":1,"maximum":crate::process::MAX_TIMEOUT_MS,"default":crate::process::DEFAULT_TIMEOUT_MS},"pty":{"type":"boolean","default":false}},"required":["argv"],"additionalProperties":false})});
            definitions.push(ToolDefinition{name:"bash".into(),description:format!("Run a shell command line (bash -c) in a workspace-write sandbox. Timeout 1..{} ms; output bounded to 32768 bytes. pty merges stdout/stderr behind a terminal. Requires process permission.",crate::process::MAX_TIMEOUT_MS),input_schema:json!({"type":"object","properties":{"command":{"type":"string","minLength":1},"cwd":{"type":"string","default":"."},"timeout_ms":{"type":"integer","minimum":1,"maximum":crate::process::MAX_TIMEOUT_MS,"default":crate::process::DEFAULT_TIMEOUT_MS},"pty":{"type":"boolean","default":false}},"required":["command"],"additionalProperties":false})});
        }
        if self.background_enabled() {
            let mut start = definitions
                .iter()
                .find(|tool| tool.name == "run_command")
                .expect("background requires process")
                .clone();
            start.name = "start_job".into();
            start.description="Admit a sandboxed foreground-sized command as a background job. Returns queued job_id; the job survives turn cancel, but runtime shutdown cancels it. Existing-file edits must account for external-writer races. Pass eta_ms when you can estimate how long it will run: the operator then sees a remaining-time countdown while it runs instead of a bare elapsed clock.".into();
            // The estimate is display only, so it is declared on the background
            // face alone: a foreground `run_command` has an answer inline and
            // nobody waits beside it.
            if let Some(properties) = start.input_schema["properties"].as_object_mut() {
                properties.insert(
                    "eta_ms".into(),
                    json!({"type":"integer","minimum":1000,"maximum":86400000}),
                );
            }
            definitions.push(start);
            for name in ["job_status", "cancel_job"] {
                definitions.push(ToolDefinition{name:name.into(),description:if name=="job_status"{"Inspect this Session's job state and bounded terminal output.".into()}else{"Request cancellation of this Session's active background job.".into()},input_schema:json!({"type":"object","properties":{"job_id":{"type":"string"}},"required":["job_id"],"additionalProperties":false})});
            }
            definitions.push(ToolDefinition {
                name: "job_list".into(),
                description: "List this Session's managed background jobs and their status.".into(),
                input_schema: json!({"type":"object","properties":{},"additionalProperties":false}),
            });
            definitions.push(ToolDefinition{name:"job_wait".into(),description:"Wait for one of this Session's background jobs to finish (max 600000 ms).".into(),input_schema:json!({"type":"object","properties":{"job_id":{"type":"string"},"timeout_ms":{"type":"integer","minimum":0,"maximum":600000}},"required":["job_id"],"additionalProperties":false})});
            definitions.push(ToolDefinition{name:"monitor".into(),description:"Run a shell command in the background and stream stdout lines as monitor.notice progress events. Optional regex pattern filters delivered lines (batched ~200ms, max 200 lines/8KiB each, 64 notices then suppressed). Default timeout 600000 ms, max 3600000 ms kills the command. Cancel with cancel_job.".into(),input_schema:json!({"type":"object","properties":{"command":{"type":"string","minLength":1},"description":{"type":"string","maxLength":256},"pattern":{"type":"string","maxLength":512},"timeout_ms":{"type":"integer","minimum":1,"maximum":3600000}},"required":["command"],"additionalProperties":false})});
        }
        // Host-dispatched product tools do not need process or background
        // authority; keep their definitions available whenever the bridge is
        // attached.
        definitions.extend(self.product_tools.read().unwrap().iter().cloned());
        if let Some(web) = self.web() {
            definitions.extend(web.definitions());
        }
        if crate::browser::enabled_by_env() {
            definitions.push(crate::browser::tool_definition());
        }
        if crate::computer_use::enabled_by_env() {
            definitions.push(crate::computer_use::tool_definition());
        }
        definitions.extend(if self.code_mode_enabled() {
            let mut defs = crate::tool_catalog::definitions();
            defs.push(crate::codemode::definition());
            defs
        } else {
            self.extension_definitions()
        });
        definitions
    }

    fn code_mode_enabled(&self) -> bool {
        self.compact_disclosure || crate::codemode::enabled_by_env()
    }

    /// Advertised definitions for one turn. Under disclosure the model sees a
    /// budgeted slice — core tools plus whatever else fits — and the remainder
    /// rides behind `tool_search`. Deferred tools stay dispatchable by name, so
    /// this changes what the model is told, never what it can call.
    pub fn definitions(&self) -> Vec<ToolDefinition> {
        // Built-in schemas stay advertised: a provider call can only target an
        // advertised tool, so deferring a native tool would advertise a schema
        // (through `tool_search`) that the model cannot actually call. Only
        // extension catalogs — which have the `tool_call` bridge — defer.
        self.all_definitions()
    }

    /// Definitions withheld from the advertised list this turn.
    pub(crate) fn deferred_definitions(&self) -> Vec<ToolDefinition> {
        vec![]
    }

    fn extension_definitions(&self) -> Vec<ToolDefinition> {
        let allowlist: Vec<String> = self.mcp_disclosure_allowlist.iter().cloned().collect();
        self.mcp
            .iter()
            .flat_map(|registry| registry.disclosed(self.mcp_disclosure, &allowlist))
            .chain(
                self.worker
                    .iter()
                    .flat_map(|registry| registry.definitions()),
            )
            .chain(self.acp_definitions())
            .collect()
    }

    fn acp_definitions(&self) -> Vec<ToolDefinition> {
        let Some(registry) = self.acp.as_ref().filter(|reg| !reg.is_empty()) else {
            return Vec::new();
        };
        let names = registry.names();
        let summary = registry
            .list()
            .into_iter()
            .map(|agent| match &agent.description {
                Some(desc) => format!("{} ({desc})", agent.name),
                None => agent.name.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ");
        vec![ToolDefinition {
            name: "acp_delegate".into(),
            description: format!(
                "Delegate a self-contained task to a configured external ACP agent over stdio. Available agents: {summary}."
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "agent": {
                        "type": "string",
                        "enum": names,
                        "description": "Name of the configured external ACP agent."
                    },
                    "prompt": {
                        "type": "string",
                        "description": "Self-contained prompt or task to send to the external ACP agent."
                    },
                    "cwd": {
                        "type": "string",
                        "description": "Optional working directory relative to the workspace root."
                    }
                },
                "required": ["agent", "prompt"],
                "additionalProperties": false
            }),
        }]
    }

    async fn contained(&self, path: &str) -> Result<PathBuf, ToolError> {
        let joined = self.root.join(path);
        let path = canonical_plain(tokio::fs::canonicalize(&joined).await?);
        let roots = self.read_roots();
        if path.starts_with(&self.root) || roots.iter().any(|root| path.starts_with(root)) {
            return Ok(path);
        }
        Err(ToolError::OutsideWorkspace)
    }

    /// Canonical containment for the read tools alone. `ReadScope::Host` (the
    /// default) stops at the OS user's own permissions; `Workspace` keeps the
    /// workspace-plus-references jail. Writes and process working directories
    /// never call this.
    async fn contained_read(&self, path: &str) -> Result<PathBuf, ToolError> {
        if self.file_reads() == crate::permission::ReadScope::Host {
            let joined = self.root.join(path);
            return Ok(canonical_plain(tokio::fs::canonicalize(&joined).await?));
        }
        self.contained(path).await
    }

    /// Patch targets may not exist yet (Add File). Canonicalize the nearest
    /// existing ancestor for the boundary check and re-append the missing tail.
    async fn contained_target(&self, path: &str) -> Result<PathBuf, ToolError> {
        let joined = self.root.join(path);
        let mut existing = joined.as_path();
        while tokio::fs::symlink_metadata(existing).await.is_err() {
            existing = existing.parent().ok_or(ToolError::OutsideWorkspace)?;
        }
        let base = canonical_plain(tokio::fs::canonicalize(existing).await?);
        if !base.starts_with(&self.root) {
            return Err(ToolError::OutsideWorkspace);
        }
        let tail = joined
            .strip_prefix(existing)
            .map_err(|_| ToolError::OutsideWorkspace)?;
        Ok(base.join(tail))
    }

    /// Read-only tools use canonical containment, not an OS sandbox. They do
    /// not promise safety against adversarial concurrent path replacement.
    pub async fn execute(
        &self,
        name: &str,
        input: Value,
        cancel: CancellationToken,
    ) -> Result<Value, ToolError> {
        let task = async {
            match name {
                "load_skill" => {
                    let input = SkillInput::parse(input)?;
                    if input.name == "media-observe" {
                        return Ok(
                            json!({"name":input.name,"content":crate::context::MEDIA_OBSERVE,"sha256":digest(crate::context::MEDIA_OBSERVE.as_bytes()),"tool_mapping":{"bash":"bash","read_images":"read_image","read_text":"read_file"}}),
                        );
                    }
                    let skill = crate::context::find_skill(self, &input.name).ok_or_else(|| {
                        ToolError::External(format!("unknown skill: {}", input.name))
                    })?;
                    Ok(json!({
                        "name":skill.name,
                        "content":skill.content,
                        "sha256":digest(skill.content.as_bytes()),
                        "directory":skill.directory,
                        "files":skill.files,
                    }))
                }
                name if crate::codegraph::is_codegraph(name) => {
                    let database = self.codegraph_path().ok_or_else(|| {
                        ToolError::External(
                            "the code index needs an engine store to live in".into(),
                        )
                    })?;
                    crate::codegraph::execute(name, input, self.root.clone(), database).await
                }
                "worktree_list" => Ok(json!(crate::worktree::list(self.engine_root())
                    .map_err(|error| ToolError::External(error.to_string()))?)),
                "browser_use" => {
                    let mut output = crate::browser::execute_tool(input, &self.root)
                        .await
                        .map_err(ToolError::External)?;
                    // A screenshot lands in the managed blob store as well, so
                    // the desktop can rehydrate it after workspace moves; the
                    // file path stays for anything that reads it directly.
                    if let Some(path) = output.get("path").and_then(Value::as_str) {
                        if let Ok(bytes) = std::fs::read(path) {
                            if let Some(database) = self.codegraph_path() {
                                if let Ok(reference) =
                                    crate::blob::put(&crate::blob::root_for(&database), &bytes)
                                {
                                    output["blob"] = reference;
                                }
                            }
                        }
                    }
                    Ok(output)
                }
                "computer_use" => crate::computer_use::execute_tool(input, &self.root)
                    .await
                    .map_err(ToolError::External),
                "worktree_create" => {
                    let name = input
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or(ToolError::InvalidInput)?;
                    Ok(json!(crate::worktree::create(self.engine_root(), name)
                        .map_err(|error| ToolError::External(error.to_string()))?))
                }
                "worktree_enter" => {
                    let session = self.read_scope.clone();
                    if session.is_empty() {
                        return Err(ToolError::External(
                            "worktree_enter needs an open Session".into(),
                        ));
                    }
                    let name = input
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            session.strip_prefix("ses_").unwrap_or(&session).to_owned()
                        });
                    let checkout = crate::worktree::checkout(self.engine_root())
                        .map_err(|error| ToolError::External(error.to_string()))?;
                    let branch = format!("miao/{name}");
                    let tree = match crate::worktree::create_branch(&checkout, &name, &branch) {
                        Ok(tree) => tree,
                        Err(error) => {
                            let path = crate::placement::canonical(
                                &checkout.join(crate::worktree::DIRECTORY).join(&name),
                            );
                            if !path.is_dir() {
                                return Err(ToolError::External(error.to_string()));
                            }
                            crate::worktree::Tree {
                                name: name.clone(),
                                path: path.display().to_string(),
                                branch: crate::worktree::branch_of(&path),
                                main: false,
                            }
                        }
                    };
                    let ledger = self.ledger.as_ref().ok_or_else(|| {
                        ToolError::External(
                            "worktree_enter needs the engine ledger to place the Session".into(),
                        )
                    })?;
                    let connection = rusqlite::Connection::open(ledger)
                        .map_err(|error| ToolError::External(error.to_string()))?;
                    connection
                        .busy_timeout(std::time::Duration::from_secs(5))
                        .map_err(|error| ToolError::External(error.to_string()))?;
                    connection
                        .execute(
                            "UPDATE engine_location SET root=?2 WHERE session_id=?1",
                            rusqlite::params![session, tree.path],
                        )
                        .map_err(|error| ToolError::External(error.to_string()))?;
                    // The checkout is now free for another Session; keeping the
                    // lease would strand the main checkout behind a Session
                    // that no longer writes there.
                    connection
                        .execute(
                            "DELETE FROM engine_checkout_lease WHERE session_id=?1",
                            rusqlite::params![session],
                        )
                        .map_err(|error| ToolError::External(error.to_string()))?;
                    self.register_session_root(&session, &tree.path).await?;
                    Ok(json!({"session_id":session,"worktree":tree}))
                }
                "worktree_remove" => {
                    let name = input
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or(ToolError::InvalidInput)?;
                    let tree = self
                        .engine_root()
                        .join(crate::worktree::DIRECTORY)
                        .join(name);
                    // Removal strands the Sessions whose working directory is
                    // inside the tree, so the count decides -- and without the
                    // ledger there is no count to trust.
                    let ledger = self.ledger.as_ref().ok_or_else(|| {
                        ToolError::External(
                            "worktree removal needs the engine ledger to check who still works in the tree"
                                .into(),
                        )
                    })?;
                    let anchored = crate::worktree::anchored_sessions(ledger, &tree)
                        .map_err(|error| ToolError::External(error.to_string()))?;
                    if anchored > 0 {
                        return Err(ToolError::External(format!(
                            "{anchored} session(s) still work in {}: move or close them first",
                            tree.display()
                        )));
                    }
                    crate::worktree::remove(self.engine_root(), name)
                        .map_err(|error| ToolError::External(error.to_string()))?;
                    Ok(json!({"removed": name}))
                }
                "read_image" => {
                    use base64::Engine;
                    let input: ReadInput =
                        serde_json::from_value(input).map_err(|_| ToolError::InvalidInput)?;
                    let path = self.contained_read(&input.path).await?;
                    let file = tokio::fs::File::open(&path).await?;
                    let metadata = file.metadata().await?;
                    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 {
                        return Err(ToolError::External(
                            "image must be a regular PNG/JPEG/GIF/WebP file of at most 4 MiB"
                                .into(),
                        ));
                    }
                    let mut bytes = Vec::new();
                    file.take(4 * 1024 * 1024 + 1)
                        .read_to_end(&mut bytes)
                        .await?;
                    if bytes.len() > 4 * 1024 * 1024 {
                        return Err(ToolError::InvalidFile);
                    }
                    let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                        "image/png"
                    } else if bytes.starts_with(b"\xff\xd8\xff") {
                        "image/jpeg"
                    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
                        "image/gif"
                    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
                        "image/webp"
                    } else {
                        return Err(ToolError::External("unsupported image format".into()));
                    };
                    Ok(
                        json!({"path":input.path,"mime":mime,"bytes":bytes.len(),"sha256":digest(&bytes),"image":{"mime":mime,"data":base64::engine::general_purpose::STANDARD.encode(bytes)}}),
                    )
                }
                "read_file" => {
                    let input: ReadInput =
                        serde_json::from_value(input).map_err(|_| ToolError::InvalidInput)?;
                    let path = self.contained_read(&input.path).await?;
                    let metadata = tokio::fs::metadata(&path).await?;
                    if !metadata.is_file() {
                        return Err(ToolError::InvalidFile);
                    }
                    if path
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
                    {
                        return crate::pdf::read(&input.path, &path, input.pages.as_deref()).await;
                    }
                    // A line range makes a large file readable; the whole-file
                    // path keeps its historical 32 KiB bound.
                    let ranged = input.offset.is_some() || input.limit.is_some();
                    if input.offset == Some(0) || input.limit == Some(0) {
                        return Err(ToolError::InvalidInput);
                    }
                    if metadata.len() > 1024 * 1024 {
                        return Err(ToolError::InvalidFile);
                    }
                    // A whole-file read of a large file returns the first
                    // window instead of an error: the model has no size
                    // information before reading, so the refusal only cost a
                    // retry turn, and the window's `truncated` flag and `note`
                    // say how to continue. Context assembly's probes keep the
                    // refusal — truncated instructions would silently lose
                    // their tail, where the recorded skip states it.
                    let probe = self.read_scope == PROBE_READ_SCOPE;
                    let auto_window = !ranged && !probe && metadata.len() > 32768;
                    if !ranged && !auto_window && metadata.len() > 32768 {
                        return Err(ToolError::TooLarge(metadata.len() as usize));
                    }
                    let ranged = ranged || auto_window;
                    let mut bytes = Vec::new();
                    tokio::fs::File::open(&path)
                        .await?
                        .take(1024 * 1024 + 1)
                        .read_to_end(&mut bytes)
                        .await?;
                    if bytes.len() > 1024 * 1024 || (!ranged && bytes.len() > 32768) {
                        return Err(ToolError::InvalidFile);
                    }
                    let sha256 = digest(&bytes);
                    let text = String::from_utf8(bytes).map_err(|_| ToolError::InvalidFile)?;
                    if let Some(registry) = self.lsp.clone() {
                        if self.lsp_diagnostics {
                            // Fire-and-forget: a read must never wait on a
                            // language server, and warming never fails it.
                            let warmed = path.clone();
                            tokio::spawn(async move {
                                registry.warm(&warmed).await;
                            });
                        }
                    }
                    let offset = input.offset.unwrap_or(1);
                    let limit = input.limit.unwrap_or(MAX_READ_LINES).min(MAX_READ_LINES);
                    let (visible, window) = if ranged {
                        let total = text.lines().count();
                        let mut window = String::new();
                        let mut lines = 0usize;
                        for line in text.lines().skip(offset - 1).take(limit) {
                            let extra = line.len() + usize::from(!window.is_empty());
                            if lines > 0 && window.len() + extra > 32768 {
                                break;
                            }
                            if !window.is_empty() {
                                window.push('\n');
                            }
                            window.push_str(line);
                            lines += 1;
                        }
                        let truncated = offset.saturating_sub(1) + lines < total;
                        let mut meta = json!({
                            "offset": offset,
                            "lines": lines,
                            "total_lines": total,
                            "truncated": truncated
                        });
                        if auto_window {
                            // The model never saw a size hint, so say plainly
                            // what happened to the file it asked for whole.
                            meta["note"] = json!(format!(
                                "file is {} bytes, above the 32768-byte whole-file bound; showing the first window — pass a later offset for the rest",
                                metadata.len()
                            ));
                        }
                        (window, meta)
                    } else {
                        (text.clone(), Value::Null)
                    };
                    // The edit-rebase snapshot only records text the model
                    // actually saw: a full read, or a window that covered the
                    // whole file.
                    let covered_everything = !ranged
                        || (window["offset"] == json!(1) && window["truncated"] == json!(false));
                    if covered_everything {
                        if let Ok(mut snapshots) = self.edit_snapshots.lock() {
                            snapshots.register(path.to_string_lossy().into_owned(), text.clone());
                        }
                    }
                    // Minimal necessary reads (TOOL-01): an exact re-request
                    // of unchanged content is a duplicate delivery, so the
                    // fingerprint answers instead of the payload. A different
                    // window, or changed content, always delivers.
                    let form = if ranged {
                        ReadForm::Window { offset, limit }
                    } else {
                        ReadForm::Whole
                    };
                    let delivered = if ranged { visible.len() } else { text.len() };
                    let earlier = if self.read_scope == PROBE_READ_SCOPE {
                        // Context assembly re-probes the same instruction
                        // files every turn; those reads are not the model's
                        // and must always carry their payload.
                        None
                    } else {
                        let mut ledger = self
                            .read_ledger
                            .lock()
                            .unwrap_or_else(|held| held.into_inner());
                        let session = ledger.sessions.entry(self.read_scope.clone()).or_default();
                        let key = path.to_string_lossy().into_owned();
                        // VAL-04: an ablated engine delivers the payload again.
                        // The read is still recorded as a delivery, so the
                        // ledger never claims bytes this arm did not save.
                        let found = if self.minimal_reads {
                            session.deliveries.get_mut(&key).and_then(|history| {
                                history.iter().position(|delivery| {
                                    delivery.form == form && delivery.fingerprint == sha256
                                })
                            })
                        } else {
                            None
                        };
                        match found {
                            Some(position) => {
                                session.reads += 1;
                                session.duplicate_reads += 1;
                                session.bytes_saved += delivered as u64;
                                Some(position + 1)
                            }
                            None => {
                                session.reads += 1;
                                session.bytes_delivered += delivered as u64;
                                session
                                    .deliveries
                                    .entry(key)
                                    .or_default()
                                    .push(ReadDelivery {
                                        form,
                                        fingerprint: sha256.clone(),
                                    });
                                None
                            }
                        }
                    };
                    if let Some(read) = earlier {
                        let note = format!(
                            "read {read} already delivered exactly these bytes for {} and the file has not changed since; use that result, or request a different offset/limit window if it left the context",
                            input.path
                        );
                        return Ok(json!({
                            "path": input.path,
                            "sha256": sha256,
                            "unchanged": true,
                            "read": read,
                            "bytes_saved": delivered,
                            "note": note,
                        }));
                    }
                    if ranged {
                        let mut result = json!({"text": visible, "sha256": sha256});
                        if let (Value::Object(fields), Value::Object(window_fields)) =
                            (&mut result, window)
                        {
                            fields.extend(window_fields);
                        }
                        return Ok(result);
                    }
                    Ok(json!({"text":text,"sha256":sha256}))
                }
                "list_files" => {
                    let input: ListInput =
                        serde_json::from_value(input).map_err(|_| ToolError::InvalidInput)?;
                    if !(1..=500).contains(&input.limit) {
                        return Err(ToolError::InvalidInput);
                    }
                    let path = self.contained_read(&input.path).await?;
                    let mut directory = tokio::fs::read_dir(path).await?;
                    let mut entries = Vec::new();
                    let mut truncated = false;
                    while let Some(entry) = directory.next_entry().await? {
                        if entries.len() == input.limit {
                            truncated = true;
                            break;
                        }
                        let kind = entry.file_type().await?;
                        entries.push(json!({"name":entry.file_name().to_string_lossy(),"kind":if kind.is_symlink(){"symlink"}else if kind.is_dir(){"directory"}else if kind.is_file(){"file"}else{"other"}}));
                    }
                    entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
                    Ok(json!({"entries":entries,"truncated":truncated}))
                }
                _ => Err(ToolError::Unsupported),
            }
        };
        tokio::select! {_=cancel.cancelled()=>Err(ToolError::Interrupted),result=task=>result}
    }
}

/// Bounded error/warning report from an LSP diagnostics payload.
fn report_diagnostics(value: &Value) -> Option<Value> {
    let entries = value.get("diagnostics")?.as_array()?;
    let report: Vec<Value> = entries
        .iter()
        .filter_map(|diagnostic| {
            let severity = diagnostic.get("severity")?.as_u64()?;
            if severity > 2 {
                return None;
            }
            let line = diagnostic
                .get("range")?
                .get("start")?
                .get("line")?
                .as_u64()?;
            let message = diagnostic.get("message")?.as_str()?;
            Some(json!({
                "line": line,
                "severity": severity,
                "message": message.chars().take(200).collect::<String>(),
            }))
        })
        .take(20)
        .collect();
    (!report.is_empty()).then(|| json!(report))
}

/// CFG-01 guard: a native Session never needs the product's tool layer.
///
/// The product's `write`/`edit`/`apply-patch` tools are the ones that read
/// formatter and snapshot configuration through the product's own config
/// reader. If the engine stopped advertising its equivalents, an engine-placed
/// Session would silently fall back to them and configuration would be parsed
/// twice again. This fails first, and it fails cheaply.
#[cfg(test)]
mod native_config_ownership_tests {
    use super::{Gates, Tools};

    #[tokio::test]
    async fn a_writing_session_gets_the_engine_tools_that_read_config() {
        let directory = tempfile::tempdir().unwrap();
        let tools = Tools::new(directory.path()).await.unwrap();
        tools.set_gates(Gates {
            writes: true,
            process: false,
            process_network: false,
            process_sandbox: false,
            background: false,
            delegation: false,
            wakeup: false,
            cron: false,
        });
        let names: Vec<String> = tools
            .definitions()
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        for required in ["read_file", "write_file", "edit_file", "apply_patch"] {
            assert!(
                names.iter().any(|name| name == required),
                "the engine no longer advertises {required}, so an engine-placed Session \
                 would fall back to the product's tool layer and read config twice: {names:?}"
            );
        }
    }
}

#[cfg(test)]
mod write_containment_tests {
    use super::{canonical_plain, Gates, ToolError, Tools};
    use serde_json::json;

    fn writing_tools() -> Gates {
        Gates {
            writes: true,
            process: false,
            process_network: false,
            process_sandbox: false,
            background: false,
            delegation: false,
            wakeup: false,
            cron: false,
        }
    }

    #[tokio::test]
    async fn a_write_into_the_workspace_prepares_instead_of_refusing_containment() {
        // On Windows `canonicalize` hands back a verbatim path (`\\?\C:\...`)
        // whose prefix lives inside the first component, so comparing it
        // against the plain workspace root used to reject every write with
        // "path is outside the configured workspace" — while reads, whose
        // check strips the prefix, kept working.
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("notes.txt"), "before").unwrap();
        std::fs::create_dir(directory.path().join("out")).unwrap();
        let tools = Tools::new(directory.path()).await.unwrap();
        tools.set_gates(writing_tools());

        let create = tools
            .prepare(
                "write_file",
                json!({"path":"out/summary.txt","text":"hello","expected_sha256":null}),
            )
            .await
            .expect("a write under the workspace must prepare");
        assert!(create.resolved_path().starts_with(tools.location()));

        let edit = tools
            .prepare(
                "edit_file",
                json!({
                    "path":"notes.txt",
                    "old_string":"before",
                    "new_string":"after",
                    "expected_sha256": format!("{:0<64}", "a"),
                }),
            )
            .await
            .expect("an edit under the workspace must prepare");
        assert!(edit.resolved_path().starts_with(tools.location()));

        let patch = tools
            .prepare(
                "apply_patch",
                json!({"patch":"*** Begin Patch\n*** Add File: out/patched.txt\n+hello\n*** End Patch\n"}),
            )
            .await
            .expect("a patch under the workspace must prepare");
        assert!(patch.resolved_path().starts_with(tools.location()));
    }

    #[tokio::test]
    async fn host_reads_reach_outside_and_writes_or_the_jail_do_not() {
        use crate::permission::{Config, Policy};
        use tokio_util::sync::CancellationToken;
        let workspace = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        std::fs::write(external.path().join("notes.md"), "outside").unwrap();
        let tools = Tools::new(workspace.path()).await.unwrap();

        // `glob` is dispatched through `prepare`/`execute_prepared`, not the
        // direct-caller `execute` match.
        let prepared = tools
            .prepare(
                "glob",
                json!({"pattern": "*.md", "path": external.path().to_string_lossy()}),
            )
            .await
            .expect("a host read of an external directory must prepare");
        let found = tools
            .execute_prepared(
                prepared,
                &Policy::new(Config::default()).unwrap(),
                CancellationToken::new(),
                None,
            )
            .await
            .unwrap();
        // The walk reports the canonical spelling with the Windows verbatim
        // prefix stripped, so compare against the same spelling on both sides.
        let document =
            canonical_plain(std::fs::canonicalize(external.path().join("notes.md")).unwrap());
        assert!(
            found["matches"]
                .as_array()
                .unwrap()
                .iter()
                .any(|hit| hit["path"] == json!(document.to_string_lossy())),
            "{found}"
        );

        // Writes stay inside the Session root.
        tools.set_gates(writing_tools());
        assert!(matches!(
            tools
                .prepare(
                    "write_file",
                    json!({"path": external.path().join("out.txt"), "text": "x", "expected_sha256": null})
                )
                .await,
            Err(ToolError::OutsideWorkspace)
        ));

        // The explicit jail keeps the old behaviour, for reads only.
        let jailed = tools.with_file_reads(crate::permission::ReadScope::Workspace);
        assert!(matches!(
            jailed
                .prepare(
                    "read_file",
                    json!({"path": external.path().join("notes.md")})
                )
                .await,
            Err(ToolError::OutsideWorkspace)
        ));
    }

    #[tokio::test]
    async fn a_write_outside_the_workspace_is_still_refused() {
        let directory = tempfile::tempdir().unwrap();
        let tools = Tools::new(directory.path()).await.unwrap();
        tools.set_gates(writing_tools());
        let outside = tempfile::tempdir().unwrap();
        let escape = format!("{}", outside.path().join("escape.txt").display());
        let error = match tools
            .prepare(
                "write_file",
                json!({"path":escape,"text":"hello","expected_sha256":null}),
            )
            .await
        {
            Err(error) => error,
            Ok(_) => panic!("a write outside the workspace must be refused"),
        };
        assert!(matches!(
            error,
            ToolError::OutsideWorkspace | ToolError::InvalidArgs(_)
        ));
    }
}

#[cfg(test)]
mod reference_generation_tests {
    use super::Tools;
    use crate::context::Reference;

    #[tokio::test]
    async fn concurrent_reference_reloads_publish_one_immutable_list_and_read_scope() {
        let directory = tempfile::tempdir().unwrap();
        let tools = Tools::new(directory.path()).await.unwrap();
        let first = directory.path().join("first.md");
        let second = directory.path().join("second.md");
        std::fs::write(&first, "first").unwrap();
        std::fs::write(&second, "second").unwrap();
        tools.set_references(
            vec![Reference {
                path: first.to_str().unwrap().into(),
                description: "first".into(),
            }],
            vec![first.clone()],
        );
        let original = tools.reference_scope();
        let changing = tools.clone();
        let writer = std::thread::spawn(move || {
            for index in 0..20_000 {
                let path = if index % 2 == 0 { &first } else { &second };
                changing.set_references(
                    vec![Reference {
                        path: path.to_str().unwrap().into(),
                        description: "generation".into(),
                    }],
                    vec![path.clone()],
                );
                std::thread::yield_now();
            }
        });
        let mixed = (0..20_000).any(|_| {
            let generation = tools.reference_scope();
            std::thread::yield_now();
            generation.roots[0].to_str() != Some(generation.references[0].path.as_str())
        });
        writer.join().unwrap();
        assert!(
            !mixed,
            "published references and their read scope came from different reloads"
        );
        assert_eq!(original.references[0].description, "first");
        assert_eq!(
            original.roots[0].to_str(),
            Some(original.references[0].path.as_str())
        );
    }
}

#[cfg(test)]
mod recorded_read_tests {
    use super::{ToolError, Tools};
    use crate::permission::{Config, Decision, Policy, Rule};
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn a_recorded_read_preserves_policy_and_cannot_bypass_the_live_reader() {
        let dir = tempfile::tempdir().unwrap();
        let tools = Tools::new(dir.path()).await.unwrap();
        let prepared = tools
            .prepare_recorded_read(
                json!({"path":"nested/file.txt"}),
                &json!({"location":tools.location(),"path":"nested/file.txt"}),
            )
            .unwrap();
        assert_eq!(prepared.resource(), "nested/file.txt");
        let policy = Policy::new(Config {
            rules: vec![Rule {
                tool: "read_file".into(),
                path: "nested/file.txt".into(),
                decision: Decision::Deny,
            }],
            ..Config::default()
        })
        .unwrap();
        assert_eq!(
            policy.evaluate(prepared.name(), prepared.resource(), prepared.access()),
            Decision::Deny
        );
        assert!(
            matches!(tools.execute_prepared(prepared, &Policy::new(Config::default()).unwrap(), CancellationToken::new(), None).await, Err(ToolError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound)
        );
    }

    #[tokio::test]
    async fn a_recorded_read_rejects_foreign_locations_traversal_and_protected_resources() {
        let dir = tempfile::tempdir().unwrap();
        let tools = Tools::new(dir.path()).await.unwrap();
        let protected = std::path::Path::new(tools.location()).join("private.txt");
        let tools = tools.with_protected_resource(&protected);
        for path in ["../escape", "/absolute", ""] {
            assert!(matches!(
                tools.prepare_recorded_read(
                    json!({"path":path}),
                    &json!({"location":tools.location(),"path":path})
                ),
                Err(ToolError::OutsideWorkspace)
            ));
        }
        assert!(matches!(
            tools.prepare_recorded_read(
                json!({"path":"file.txt"}),
                &json!({"location":"another-location","path":"file.txt"})
            ),
            Err(ToolError::OutsideWorkspace)
        ));
        assert!(matches!(
            tools.prepare_recorded_read(
                json!({"path":"private.txt"}),
                &json!({"location":tools.location(),"path":"private.txt"})
            ),
            Err(ToolError::ProtectedResource)
        ));
    }
}

#[cfg(test)]
mod worktree_tool_tests {
    use super::Tools;
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    /// A checkout with one commit, which is all git needs before it can add a
    /// worktree.
    fn repository() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "miao-worktree-tool-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).expect("workspace");
        for args in [
            // `--initial-branch` needs git 2.28; the symbolic ref names the
            // branch on every version a build host still runs.
            &["init"][..],
            &["symbolic-ref", "HEAD", "refs/heads/main"][..],
            &["config", "user.email", "test@miao.invalid"][..],
            &["config", "user.name", "miao test"][..],
            &["commit", "--allow-empty", "-m", "seed"][..],
        ] {
            let output = std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .output()
                .expect("git");
            assert!(output.status.success(), "git {args:?} failed");
        }
        root
    }

    #[tokio::test]
    async fn a_session_can_add_and_list_a_worktree() {
        let root = repository();
        let tools = Tools::new(&root).await.unwrap();
        let created = tools
            .execute(
                "worktree_create",
                json!({ "name": "wt" }),
                CancellationToken::new(),
            )
            .await
            .expect("create");
        assert_eq!(created["name"], "wt");
        assert_eq!(created["branch"], "wt");

        let listed = tools
            .execute("worktree_list", json!({}), CancellationToken::new())
            .await
            .expect("list");
        let names: Vec<&str> = listed
            .as_array()
            .expect("trees")
            .iter()
            .map(|tree| tree["name"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(names.len(), 2, "the checkout plus the new tree");
        assert!(names.contains(&"wt"));
    }

    #[tokio::test]
    async fn a_worktree_session_can_run_git_but_not_redirect_it_to_the_checkout() {
        let root = repository();
        let tree = crate::worktree::create_detached(&root, "w").expect("worktree");
        let tools = Tools::new(&root).await.unwrap();
        tools
            .register_session_root("ses_w", &tree.path)
            .await
            .unwrap();
        let scoped = tools.with_read_scope("ses_w");
        assert!(scoped
            .deny_checkout_redirect("bash", &json!({"command": "git status --porcelain"}))
            .is_ok());
        assert!(scoped
            .deny_checkout_redirect("bash", &json!({"command": "git -C . status"}))
            .is_ok());
        // The worktree lives under the checkout, so its path contains the
        // checkout path. A command that stays in the worktree must not be
        // mistaken for a redirect into the checkout.
        let inside = format!("cd {} && git status --porcelain", tree.path);
        assert!(
            scoped
                .deny_checkout_redirect("bash", &json!({ "command": inside }))
                .is_ok(),
            "{inside} must be allowed"
        );
        for command in [
            format!("git -C {} checkout -- .", root.display()),
            "cd .. && git checkout -- .".to_string(),
            "GIT_DIR=../.git git status".to_string(),
        ] {
            assert!(
                scoped
                    .deny_checkout_redirect("bash", &json!({ "command": command }))
                    .is_err(),
                "{command} must be refused"
            );
        }
    }

    /// Removal is the destructive half: without a ledger there is no way to know
    /// who still works in the tree, so the tool refuses instead of removing.
    #[tokio::test]
    async fn removing_a_worktree_refuses_while_a_session_still_works_there() {
        let root = repository();
        let tools = Tools::new(&root).await.unwrap();
        tools
            .execute(
                "worktree_create",
                json!({ "name": "wt" }),
                CancellationToken::new(),
            )
            .await
            .expect("create");
        let tree = root.join(crate::worktree::DIRECTORY).join("wt");
        assert!(tree.is_dir());

        let refused = tools
            .execute(
                "worktree_remove",
                json!({ "name": "wt" }),
                CancellationToken::new(),
            )
            .await;
        assert!(
            refused.is_err(),
            "a removal without the ledger must not run blind"
        );

        let ledger = root.join("engine.db");
        let connection = rusqlite::Connection::open(&ledger).expect("ledger");
        connection
            .execute_batch("CREATE TABLE engine_location (session_id TEXT, root TEXT);")
            .expect("schema");
        // The ledger stores canonical roots, which is what the removal counts
        // against; an uncanonicalised temp path (`/var` vs `/private/var`) would
        // read as a different Location and the tree would look unused.
        let canonical = std::fs::canonicalize(&tree).expect("canonical tree");
        connection
            .execute(
                "INSERT INTO engine_location VALUES ('ses_a', ?1)",
                [canonical.display().to_string()],
            )
            .expect("insert");
        let tools = Tools::new(&root).await.unwrap().with_ledger(&ledger);
        let refused = tools
            .execute(
                "worktree_remove",
                json!({ "name": "wt" }),
                CancellationToken::new(),
            )
            .await;
        let message = format!("{:?}", refused.expect_err("anchored tree"));
        assert!(
            message.contains("still work in"),
            "the refusal names the reason: {message}"
        );
        assert!(tree.is_dir(), "nothing was removed");

        // With the Session gone the same call removes the tree.
        connection
            .execute("DELETE FROM engine_location", [])
            .expect("clear");
        tools
            .execute(
                "worktree_remove",
                json!({ "name": "wt" }),
                CancellationToken::new(),
            )
            .await
            .expect("remove");
        assert!(!tree.exists());
    }
}

#[cfg(test)]
mod codegraph_tool_tests {
    use super::Tools;
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    fn workspace() -> tempfile::TempDir {
        let directory = tempfile::tempdir().expect("workspace");
        std::fs::create_dir_all(directory.path().join("src")).expect("src");
        std::fs::write(
            directory.path().join("src/lib.rs"),
            "pub fn alpha() {\n    beta();\n}\nfn beta() {}\n",
        )
        .expect("source");
        directory
    }

    #[tokio::test]
    async fn the_index_tools_are_advertised_and_read_source() {
        let directory = workspace();
        let store = directory.path().join("engine.db");
        let tools = Tools::new(directory.path())
            .await
            .expect("tools")
            .protect_store(&store)
            .with_codegraph(true);
        let names = tools
            .definitions()
            .into_iter()
            .map(|definition| definition.name)
            .collect::<Vec<_>>();
        for expected in [
            "codegraph_explore",
            "codegraph_node",
            "codegraph_callers",
            "codegraph_status",
        ] {
            assert!(names.iter().any(|name| name == expected), "{names:?}");
        }
        let prepared = tools
            .prepare("codegraph_explore", json!({ "query": "beta" }))
            .await
            .expect("prepare");
        let output = tools
            .execute(
                prepared.name(),
                prepared.input().clone(),
                CancellationToken::new(),
            )
            .await
            .expect("execute");
        let content = output["content"].as_str().expect("content");
        assert!(content.contains("fn beta"), "{content}");
        assert!(content.contains("src/lib.rs"), "{content}");
        assert_eq!(output["index"]["files"], json!(1));
    }

    #[tokio::test]
    async fn the_index_tools_stay_hidden_without_consent_or_a_store() {
        let directory = workspace();
        let store = directory.path().join("engine.db");
        let switched_off = Tools::new(directory.path())
            .await
            .expect("tools")
            .protect_store(&store);
        assert!(!switched_off
            .definitions()
            .iter()
            .any(|definition| definition.name.starts_with("codegraph_")));
        assert!(switched_off
            .prepare("codegraph_explore", json!({ "query": "alpha" }))
            .await
            .is_err());
        let without_store = Tools::new(directory.path())
            .await
            .expect("tools")
            .with_codegraph(true);
        assert!(!without_store
            .definitions()
            .iter()
            .any(|definition| definition.name.starts_with("codegraph_")));
    }
}

#[cfg(test)]
mod memory_tool_tests {
    use super::{Access, Gates, Tools};
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    fn writing_tools() -> Gates {
        Gates {
            writes: true,
            process: false,
            process_network: false,
            process_sandbox: false,
            background: false,
            delegation: false,
            wakeup: false,
            cron: false,
        }
    }

    #[tokio::test]
    async fn the_memory_tools_are_advertised() {
        let directory = tempfile::tempdir().unwrap();
        let tools = Tools::new(directory.path()).await.unwrap();
        let names = tools
            .definitions()
            .into_iter()
            .map(|definition| definition.name)
            .collect::<Vec<_>>();
        assert!(names.iter().any(|name| name == "memory_save"), "{names:?}");
        assert!(
            names.iter().any(|name| name == "memory_recall"),
            "{names:?}"
        );
    }

    #[tokio::test]
    async fn memory_save_writes_the_store_and_memory_recall_reads_it_back() {
        let directory = tempfile::tempdir().unwrap();
        let tools = Tools::new(directory.path()).await.unwrap();
        tools.set_gates(writing_tools());
        let cancel = CancellationToken::new();

        let prepared = tools
            .prepare("memory_save", json!({"content":"  uses bun, not npm  "}))
            .await
            .expect("prepare");
        assert_eq!(prepared.access(), Access::Write);
        let saved = tools
            .execute_memory_save(prepared, "ses_test", cancel.clone())
            .await
            .expect("save");
        assert_eq!(saved["saved"], json!(true));
        let id = saved["id"].as_str().expect("id").to_owned();

        let store = directory.path().join(".miao/memory.json");
        let written = std::fs::read_to_string(&store).expect("store");
        assert!(written.contains("uses bun, not npm"));
        assert!(written.contains("\"auto\": false"));
        assert!(written.contains("ses_test"));

        let prepared = tools
            .prepare("memory_recall", json!({}))
            .await
            .expect("prepare");
        assert_eq!(prepared.access(), Access::Read);
        let recalled = tools
            .execute_memory_recall(prepared, cancel.clone())
            .await
            .expect("recall");
        assert_eq!(
            recalled,
            json!({"entries":[{"id":id,"content":"uses bun, not npm","reviewed":false}]})
        );

        let filtered = tools
            .prepare("memory_recall", json!({"query":"BUN"}))
            .await
            .expect("prepare");
        let recalled = tools
            .execute_memory_recall(filtered, cancel.clone())
            .await
            .expect("recall");
        assert_eq!(recalled["entries"].as_array().expect("entries").len(), 1);
        let missed = tools
            .prepare("memory_recall", json!({"query":"cargo"}))
            .await
            .expect("prepare");
        let recalled = tools
            .execute_memory_recall(missed, cancel)
            .await
            .expect("recall");
        assert_eq!(recalled["entries"].as_array().expect("entries").len(), 0);
    }

    #[tokio::test]
    async fn memory_save_refuses_an_exact_duplicate() {
        let directory = tempfile::tempdir().unwrap();
        let tools = Tools::new(directory.path()).await.unwrap();
        tools.set_gates(writing_tools());
        let first = tools
            .execute_memory_save(
                tools
                    .prepare("memory_save", json!({"content":"deploys with bun"}))
                    .await
                    .expect("prepare"),
                "ses_one",
                CancellationToken::new(),
            )
            .await
            .expect("first save");
        assert_eq!(first["saved"], json!(true));
        let second = tools
            .execute_memory_save(
                tools
                    .prepare("memory_save", json!({"content":"deploys with bun"}))
                    .await
                    .expect("prepare"),
                "ses_two",
                CancellationToken::new(),
            )
            .await
            .expect("second save");
        assert_eq!(second, json!({"saved":false,"reason":"duplicate"}));
        let store =
            std::fs::read_to_string(directory.path().join(".miao/memory.json")).expect("store");
        assert_eq!(store.matches("deploys with bun").count(), 1);
    }

    #[tokio::test]
    async fn memory_save_respects_the_write_gate_and_the_content_bound() {
        let directory = tempfile::tempdir().unwrap();
        let tools = Tools::new(directory.path()).await.unwrap();
        assert!(
            tools
                .prepare("memory_save", json!({"content":"a fact"}))
                .await
                .is_err(),
            "a read-only Session cannot save"
        );
        assert!(
            tools
                .prepare("memory_save", json!({"content":"   "}))
                .await
                .is_err(),
            "blank content is refused"
        );
        let oversized = "x".repeat(501);
        assert!(
            tools
                .prepare("memory_save", json!({"content":oversized}))
                .await
                .is_err(),
            "over 500 characters is refused"
        );
        assert!(
            tools
                .prepare("memory_recall", json!({"query":42}))
                .await
                .is_err(),
            "a non-string query is refused"
        );
    }
}
