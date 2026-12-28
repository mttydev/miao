use crate::{
    approval::{now_ms, Approval, Response},
    permission::{context_digest, input_digest, Decision},
    protocol::{
        Admission, Attachment, CollaborationMode, ContextBundle, Delivery, Error, Event, Input,
        Message,
    },
};
use fs2::FileExt;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs::OpenOptions,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use tokio::sync::{mpsc, oneshot, watch};

pub(crate) const APPLICATION_ID: u32 = 0x4d494145;
// Older readers do not understand inactive semantic imports and could execute
// a destination before its host has switched the authoritative placement.
// 26 adds `engine_staged_revert.scope` (additive: an older engine keeps writing
// the combined phases the default already names).
pub const SCHEMA_VERSION: u32 = 28;

/// Critical-path sub-phase durations for one settled step, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimingPhases {
    pub assembly_ms: Option<u64>,
    pub stream_ms: Option<u64>,
    pub approval_ms: Option<u64>,
    pub hook_ms: Option<u64>,
    pub compact_ms: Option<u64>,
}

/// How long a second engine waits for whoever holds the migration lock before
/// giving up. The host times an engine request out at 60 s, so a wait that long
/// only reports a timeout with no hint about the cause; this leaves room for a
/// real migration on a large storage to finish and then names the holder.
const MIGRATION_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

/// The engine that holds (or last held) the migration lock, written next to the
/// storage so a waiting engine can name it. Diagnostic only: the kernel lock is
/// the sole authority, and a stale file never blocks acquisition.
fn record_owner(storage: &Path) {
    let owner = json!({
        "pid": std::process::id(),
        "directory": std::env::current_dir().ok().map(|dir| dir.display().to_string()).unwrap_or_default(),
    });
    let _ = std::fs::write(
        storage.with_extension("engine-owner.json"),
        owner.to_string(),
    );
}

fn owner_pid(storage: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(storage.with_extension("engine-owner.json")).ok()?;
    serde_json::from_str::<Value>(&text).ok()?["pid"]
        .as_u64()
        .map(|pid| pid as u32)
}

/// Take the exclusive migration lock, waiting a bounded time for its holder.
///
/// This used to block indefinitely. Several engines can serve one Location -- the
/// process that spawned each keeps its own until it exits -- so a new engine
/// queued behind a stuck or long migration and the host reported "engine
/// sessions request timed out after 60000 ms" without saying why. A bounded wait
/// keeps the ordinary case (a live old owner finishing its schema work) working,
/// and the timeout names the holder instead.
fn acquire_migration_lock(lock: &std::fs::File, storage: &Path) -> Result<(), Error> {
    let deadline = std::time::Instant::now() + MIGRATION_LOCK_WAIT;
    loop {
        match lock.try_lock_exclusive() {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if std::time::Instant::now() >= deadline {
                    let holder = owner_pid(storage)
                        .map(|pid| format!("miao-engine (pid {pid})"))
                        .unwrap_or_else(|| "another miao-engine".into());
                    return Err(Error::Invalid(format!(
                        "{holder} is still upgrading this storage; wait for it to exit, or close that window and retry"
                    )));
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

// Every schema upgrade runs while no other process still serves the store.
//
// "Additive" was never safe on its own: an older binary that writes a row
// positionally (`INSERT INTO engine_tool VALUES(?1,…,?5)`) breaks as soon as a
// migration adds a column to that table, even though nothing it reads changed.
// There is no way to know which older binaries are still running, so the only
// safe rule is exclusive ownership for the whole upgrade. The cost is one
// refusal naming the windows to close; the alternative is a live Session whose
// every write fails with `N columns but M values were supplied`.

type Work = Box<dyn FnOnce(&mut Connection) + Send>;

/// The catalog columns a listing needs, in query order; a store written before
/// one of them existed reads that column as NULL.
type CatalogFields = (
    String,
    String,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
);

/// A durable, fenced claim on one Session's execution. Every claim advances
/// `epoch`, so a writer whose ownership was superseded is rejected even while
/// it is still running. This is the fence later cross-process ownership uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLease {
    pub session: String,
    pub epoch: u64,
}

/// In-process guard on the set of locked store paths. The OS file lock provides
/// the cross-process guarantee; this additionally rejects a second open in the
/// same process on platforms whose file locks do not (for example Windows), and
/// fails fast without touching the database.
fn locked_paths() -> &'static Mutex<HashSet<PathBuf>> {
    static LOCKED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    LOCKED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Process-lifetime ownership of one store path. Several processes may open the
/// same database; this only keeps one owner per path inside a process.
struct PathLease {
    path: PathBuf,
}
impl Drop for PathLease {
    fn drop(&mut self) {
        if let Ok(mut locked) = locked_paths().lock() {
            locked.remove(&self.path);
        }
    }
}

/// One dedicated SQLite worker owns both the connection and store lease. Async
/// callers never block a Tokio worker on SQLite locks or filesystem operations.
/// A tag is a short operator label, not a second title.
const MAX_TAG_BYTES: usize = 64;

#[derive(Clone)]
pub struct Store {
    work: mpsc::Sender<Work>,
    closed: watch::Receiver<()>,
    runtime_owner: Arc<AtomicBool>,
    path: Arc<std::path::PathBuf>,
    /// Cached usage reports per Session: `(last_event_seq, report)`. A report
    /// is only recomputed when new usage-bearing events appear.
    usage_cache: std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, (u64, Value)>>>,
    /// The lease renewal's own connection. The shared worker also runs `git`
    /// probes and whole projections, and a renewal that queues behind them (or
    /// gives up at the first busy lock) used to end a healthy turn.
    renewal: Arc<std::sync::Mutex<Option<rusqlite::Connection>>>,
}

pub(crate) struct RuntimeLease {
    owner: Arc<AtomicBool>,
}
impl Drop for RuntimeLease {
    fn drop(&mut self) {
        self.owner.store(false, Ordering::Release);
    }
}

/// Facts about a run that stopped early, read back from the journal it wrote. A
/// run that never committed an assistant reply is indistinguishable from a dead
/// engine in the transcript, so the note that explains it needs both answers:
/// whether anything was shown, and what the provider did before the stop.
pub(crate) struct RunInterruption {
    pub replied: bool,
    pub attempts: u64,
    pub last_failure: Option<String>,
}

impl Store {
    /// Read committed catalog facts without migrations, leases, or a Runtime.
    pub async fn open_reader(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref().to_path_buf();
        let (work, mut receive) = mpsc::channel::<Work>(64);
        let (ready, started) = oneshot::channel();
        let (stopped, closed) = watch::channel(());
        std::thread::spawn(move || {
            let _stopped = stopped;
            let opened = (|| -> Result<_, Error> {
                let canonical = path.canonicalize()?;
                let conn = Connection::open_with_flags(
                    &canonical,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )?;
                conn.busy_timeout(std::time::Duration::from_secs(2))?;
                let application: u32 =
                    conn.query_row("PRAGMA application_id", [], |row| row.get(0))?;
                let version: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
                if application != APPLICATION_ID || version > SCHEMA_VERSION {
                    return Err(Error::Invalid("unsupported engine catalog database".into()));
                }
                Ok((conn, canonical))
            })();
            match opened {
                Ok((mut conn, canonical)) => {
                    if ready.send(Ok(canonical)).is_err() {
                        return;
                    }
                    while let Some(job) = receive.blocking_recv() {
                        job(&mut conn);
                    }
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            }
        });
        let path = started.await.map_err(|_| Error::Closed)??;
        Ok(Self {
            work,
            closed,
            runtime_owner: Arc::new(AtomicBool::new(false)),
            usage_cache: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::BTreeMap::new(),
            )),
            renewal: Arc::new(std::sync::Mutex::new(None)),
            path: Arc::new(path),
        })
    }

    /// Only the fields needed for catalog projection; never materialize inbox,
    /// transcript, tool payloads, questions, or context-source contents.
    ///
    /// `None` means this store does not know the Session. A placement can
    /// outlive the storage it names — a release or smoke run that wrote its
    /// own storage root, a temp checkout that was deleted — and a listing has
    /// to tell that apart from a storage it cannot read at all. Reading the
    /// absence as an error made every listing refresh warn about rows no one
    /// can ever read.
    pub async fn catalog_info(&self, session: &str) -> Result<Option<Value>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let tx = conn.transaction()?;
            // Catalog reads must not migrate an older store just to display
            // it. Metadata added by newer writers remains unknown until then.
            let columns = {
                let mut statement = tx.prepare("SELECT name FROM pragma_table_info('engine_session')")?;
                let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
                rows.collect::<Result<HashSet<_>, _>>()?
            };
            let fields = ["title", "tag", "created_at_ms", "updated_at_ms", "archived_at_ms", "pinned_at_ms"].map(|name| {
                if columns.contains(name) {
                    name
                } else if name == "title" || name == "tag" {
                    "''"
                } else {
                    "NULL"
                }
            });
            let row: Option<CatalogFields> = tx.query_row(
                &format!("SELECT {} FROM engine_session WHERE id=?1", fields.join(",")), [&session],
                |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?)),
            ).optional()?;
            let Some((title, tag, created, updated, archived, pinned)) = row else { return Ok(None) };
            let parent: Option<String> = tx.query_row("SELECT parent_session_id FROM engine_lineage WHERE session_id=?1", [&session], |row| row.get(0)).optional()?;
            let model = crate::session_model::selected(&tx, &session)?;
            let account = crate::session_account::selected_at(&tx, &session, i64::MAX as u64)?;
            let agent = crate::session_agent::selected(&tx, &session)?.map(|(agent, _)| json!({"name":agent.name}));
            tx.commit()?;
            Ok(Some(json!({"session_id":session,"title":title,"tag":tag,"created_at_ms":created,"updated_at_ms":updated,"archived_at_ms":archived,"pinned_at_ms":pinned,"parent_session_id":parent,"model_selection":model,"account_selection":account,"agent":agent})))
        }).await
    }

    pub(crate) fn claim_runtime(&self) -> Result<RuntimeLease, Error> {
        self.runtime_owner
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Error::Busy)?;
        Ok(RuntimeLease {
            owner: self.runtime_owner.clone(),
        })
    }

    pub async fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref().to_path_buf();
        let (work, mut receive) = mpsc::channel::<Work>(64);
        let (ready, started) = oneshot::channel();
        let (stopped, closed) = watch::channel(());
        std::thread::spawn(move || {
            // Dropped after the worker connection and file lease, including on panic.
            let _stopped = stopped;
            let opened = (|| -> Result<_, Error> {
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent)?;
                }
                // Canonicalize the DB itself when present (including symlinks),
                // otherwise its parent; aliases must contend for the same lease.
                let canonical = if path.exists() {
                    path.canonicalize()?
                } else {
                    let parent = path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(Path::new("."));
                    parent.canonicalize()?.join(
                        path.file_name()
                            .ok_or_else(|| Error::Invalid("store path".into()))?,
                    )
                };
                // One process may hold a path once, but several processes may
                // open the same database: execution ownership is fenced per
                // Session instead of by whole-store exclusion.
                if !locked_paths()
                    .lock()
                    .map_err(|_| Error::Busy)?
                    .insert(canonical.clone())
                {
                    return Err(Error::Busy);
                }
                let lease = PathLease {
                    path: canonical.clone(),
                };
                // Only schema checks and migrations are exclusive across
                // processes. The lease is released before this store serves, so
                // a second runtime can open the same database while the first is
                // executing its own Sessions.
                let migration = OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .read(true)
                    .write(true)
                    .open(canonical.with_extension("engine-migrate-lock"))?;
                // Read the previous owner before this open overwrites the
                // record: an upgrade must not run while that process still
                // holds the store, and a refusal has to keep naming it.
                let previous_owner = owner_pid(&canonical);
                acquire_migration_lock(&migration, &canonical)?;
                let conn = Connection::open(&canonical)?;
                // Concurrent writers wait for SQLite's write lock instead of
                // failing the statement with SQLITE_BUSY. The window has to
                // cover a checkpoint on a ledger of this product's grown size:
                // five seconds turned an ordinary maintenance pass into a failed
                // write, and a failed write is a visible error in the turn.
                conn.busy_timeout(std::time::Duration::from_secs(20))?;
                let app_id: u32 = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
                let engine:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='engine_session' AND type='table')",[],|r|r.get(0))?;
                let existing:u32=conn.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",[],|r|r.get(0))?;
                if (app_id != 0 && app_id != APPLICATION_ID) || (!engine && existing != 0) {
                    return Err(Error::Invalid(
                        "not a miao-engine database; use a separate path".into(),
                    ));
                }
                let version: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
                if version > SCHEMA_VERSION {
                    return Err(Error::Invalid(format!(
                        "database schema {version} was written by a newer miao-engine (this binary supports {SCHEMA_VERSION}); reinstall the newer release or point this Session at a separate storage path"
                    )));
                }

                // A brand-new database can still choose its free-page policy;
                // an existing one would need a full VACUUM to change it, so it is
                // left alone. Incremental vacuum hands the free pages back as the
                // file shrinks instead of letting them accumulate until someone
                // remembers to run `miao db vacuum`.
                if existing == 0 {
                    conn.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;")?;
                }
                conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; BEGIN IMMEDIATE;")?;
                // Keep old-format run creation outside this schema transaction.
                // A live old owner keeps its unchanged database until it exits;
                // the guard above refuses to upgrade while it is still alive.
                // A replayed development build published schema 22 without the
                // run epoch column; repairing that shape is also a migration.
                let has_run_epoch: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_run') WHERE name='lease_epoch')",
                    [], |row| row.get(0),
                )?;
                if engine && (version < SCHEMA_VERSION || !has_run_epoch) {
                    // Name every live writer instead of one: a bare "stop the
                    // older engine" left the operator guessing which of several
                    // windows the refusal meant, and the previous owner is the
                    // one a calm Session does not show in engine_run.
                    let mut live: Vec<String> = Vec::new();
                    if let Some(pid) =
                        previous_owner.filter(|pid| *pid != std::process::id() && pid_alive(*pid))
                    {
                        live.push(format!("pid {pid} (still has this storage open)"));
                    }
                    let has_owner_pid: bool = conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_lease') WHERE name='owner_pid')", [], |row| row.get(0),
                    )?;
                    if has_owner_pid {
                        let mut statement = conn.prepare("SELECT DISTINCT l.owner_pid, r.session_id FROM engine_run r JOIN engine_lease l ON l.session_id=r.session_id WHERE r.state='running' AND l.owner_pid IS NOT NULL")?;
                        let owners = statement.query_map([], |row| {
                            Ok((row.get::<_, u32>(0)?, row.get::<_, String>(1)?))
                        })?;
                        for owner in owners {
                            let (pid, session) = owner?;
                            if pid_alive(pid) {
                                live.push(format!("pid {pid} (session {session})"));
                            }
                        }
                    }
                    if !live.is_empty() {
                        return Err(Error::Invalid(format!(
                            "cannot upgrade Session storage while another miao process still has it open; close these windows first: {}",
                            live.join(", ")
                        )));
                    }
                }
                // This process holds the migration lock from here; name it for
                // a waiter that times out on the next open.
                // Whether the preview table predates this open has to be read
                // before the schema batch creates it below; only a store that
                // never had one needs its lines filled.
                let has_preview: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='engine_preview')",
                    [], |row| row.get(0))?;
                record_owner(&canonical);
                conn.execute_batch(&format!("PRAGMA application_id={APPLICATION_ID};
                    CREATE TABLE IF NOT EXISTS engine_session(id TEXT PRIMARY KEY, next_seq INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL DEFAULT 'build');
                    CREATE TABLE IF NOT EXISTS engine_preview(session_id TEXT PRIMARY KEY REFERENCES engine_session(id), text TEXT NOT NULL, truncated INTEGER NOT NULL);
                    CREATE TABLE IF NOT EXISTS engine_event(session_id TEXT NOT NULL REFERENCES engine_session(id), seq INTEGER NOT NULL, kind TEXT NOT NULL, data TEXT NOT NULL, PRIMARY KEY(session_id,seq));
                    CREATE TABLE IF NOT EXISTS engine_retention(session_id TEXT NOT NULL REFERENCES engine_session(id), through_seq INTEGER NOT NULL, removed INTEGER NOT NULL, created_ms INTEGER NOT NULL, PRIMARY KEY(session_id, through_seq));
                    CREATE INDEX IF NOT EXISTS engine_event_kind ON engine_event(kind);
                    CREATE INDEX IF NOT EXISTS engine_event_selection ON engine_event(session_id,kind,seq);
                    CREATE TABLE IF NOT EXISTS engine_input(id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES engine_session(id), prompt TEXT NOT NULL, delivery TEXT NOT NULL, state TEXT NOT NULL, admitted_seq INTEGER NOT NULL);
                    CREATE TABLE IF NOT EXISTS engine_message(session_id TEXT NOT NULL REFERENCES engine_session(id), seq INTEGER NOT NULL, role TEXT NOT NULL, content TEXT NOT NULL, checkpoint TEXT, kind TEXT, PRIMARY KEY(session_id,seq));
                    CREATE TABLE IF NOT EXISTS engine_run(id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES engine_session(id), state TEXT NOT NULL);
                    CREATE UNIQUE INDEX IF NOT EXISTS engine_active_run ON engine_run(session_id) WHERE state='running';
                    CREATE TABLE IF NOT EXISTS engine_timing(session_id TEXT NOT NULL REFERENCES engine_session(id), run_id TEXT NOT NULL, step INTEGER NOT NULL, ttft_ms INTEGER NOT NULL, tool_ms INTEGER, PRIMARY KEY(session_id,run_id,step));
                    CREATE TABLE IF NOT EXISTS engine_cache_prefix(session_id TEXT PRIMARY KEY REFERENCES engine_session(id), affinity_session TEXT NOT NULL, route_hash TEXT NOT NULL, parameters_hash TEXT NOT NULL, history_hash TEXT NOT NULL, message_count INTEGER NOT NULL, session_seq INTEGER NOT NULL);
                    CREATE TABLE IF NOT EXISTS engine_tool(id TEXT PRIMARY KEY, run_id TEXT NOT NULL REFERENCES engine_run(id), name TEXT NOT NULL, input TEXT NOT NULL, state TEXT NOT NULL);
                    CREATE TABLE IF NOT EXISTS engine_location(session_id TEXT PRIMARY KEY REFERENCES engine_session(id),root TEXT NOT NULL);
                    CREATE TABLE IF NOT EXISTS engine_session_project(session_id TEXT PRIMARY KEY REFERENCES engine_session(id), project TEXT NOT NULL);
                    CREATE TABLE IF NOT EXISTS engine_checkout_lease(root TEXT PRIMARY KEY, session_id TEXT NOT NULL, pid INTEGER, acquired_at_ms INTEGER NOT NULL);
                    CREATE TABLE IF NOT EXISTS engine_approval(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES engine_session(id),run_id TEXT NOT NULL REFERENCES engine_run(id),call_id TEXT NOT NULL REFERENCES engine_tool(id),binding TEXT NOT NULL,expires_at INTEGER NOT NULL,state TEXT NOT NULL);
                    CREATE UNIQUE INDEX IF NOT EXISTS engine_pending_approval ON engine_approval(call_id) WHERE state='pending';
                    CREATE TABLE IF NOT EXISTS engine_lineage(session_id TEXT PRIMARY KEY REFERENCES engine_session(id),parent_session_id TEXT NOT NULL REFERENCES engine_session(id),message_seq INTEGER NOT NULL);
                    CREATE INDEX IF NOT EXISTS engine_pending_inputs ON engine_input(session_id,state,admitted_seq);
                    CREATE INDEX IF NOT EXISTS engine_tool_run ON engine_tool(run_id,state);
                    CREATE TABLE IF NOT EXISTS engine_context(session_id TEXT NOT NULL REFERENCES engine_session(id),epoch INTEGER NOT NULL,fingerprint TEXT NOT NULL,system TEXT NOT NULL,sources TEXT NOT NULL,selected_seq INTEGER NOT NULL,PRIMARY KEY(session_id,epoch));
                    CREATE TABLE IF NOT EXISTS engine_job(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES engine_session(id),request_key TEXT UNIQUE NOT NULL REFERENCES engine_tool(id),state TEXT NOT NULL,input TEXT NOT NULL,result TEXT);
                    CREATE TABLE IF NOT EXISTS engine_compaction(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES engine_session(id),through_seq INTEGER NOT NULL,summary TEXT NOT NULL,created_seq INTEGER NOT NULL);CREATE TABLE IF NOT EXISTS engine_lease(session_id TEXT PRIMARY KEY REFERENCES engine_session(id),interval_ms INTEGER NOT NULL,last_ms INTEGER NOT NULL,epoch INTEGER NOT NULL,owner_pid INTEGER);"))?;
                crate::permission_grant::initialize(&conn)?;
                crate::permission_legacy::initialize(&conn, version, engine)?;
                crate::permission_saved::initialize(&conn)?;
                crate::permission_patterns::initialize(&conn)?;
                crate::permission_migration::initialize(&conn)?;
                crate::product_permission_request::initialize(&conn)?;
                crate::shared_permission_events::initialize_source(&conn)?;
                // ADR-0019: content-addressed Session file snapshots and the one
                // staged revert intent. Blobs live beside the database.
                conn.execute_batch(
                    "CREATE TABLE IF NOT EXISTS engine_file_snapshot(id INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT NOT NULL REFERENCES engine_session(id),boundary_seq INTEGER NOT NULL,kind TEXT NOT NULL,manifest TEXT NOT NULL);
                     CREATE INDEX IF NOT EXISTS engine_snapshot_boundary ON engine_file_snapshot(session_id,boundary_seq);
                     CREATE TABLE IF NOT EXISTS engine_file_touch(session_id TEXT NOT NULL REFERENCES engine_session(id),path TEXT NOT NULL,PRIMARY KEY(session_id,path));
                     CREATE TABLE IF NOT EXISTS engine_staged_revert(session_id TEXT PRIMARY KEY REFERENCES engine_session(id),boundary_seq INTEGER NOT NULL,snapshot_id INTEGER NOT NULL,scope TEXT NOT NULL DEFAULT 'both',restored TEXT NOT NULL,created TEXT NOT NULL,removed TEXT NOT NULL,previous TEXT NOT NULL);
                     CREATE TABLE IF NOT EXISTS engine_turn_checkpoint(session_id TEXT NOT NULL REFERENCES engine_session(id) ON DELETE CASCADE,boundary_seq INTEGER NOT NULL,turn INTEGER NOT NULL,git_ref TEXT,commit_sha TEXT,tree_sha TEXT,degraded INTEGER NOT NULL DEFAULT 0,reason TEXT,created_at_ms INTEGER NOT NULL,PRIMARY KEY(session_id,boundary_seq));
                     CREATE INDEX IF NOT EXISTS engine_turn_checkpoint_turn ON engine_turn_checkpoint(session_id,turn DESC);
                     CREATE TABLE IF NOT EXISTS engine_minibot_trigger(idempotency_key TEXT PRIMARY KEY,kind TEXT NOT NULL,repo TEXT NOT NULL,number INTEGER NOT NULL,sha TEXT,session_id TEXT,worktree_name TEXT,status TEXT NOT NULL,created_at_ms INTEGER NOT NULL);
                     CREATE INDEX IF NOT EXISTS engine_minibot_trigger_created ON engine_minibot_trigger(created_at_ms DESC);
                     CREATE TABLE IF NOT EXISTS engine_migration(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES engine_session(id),direction TEXT NOT NULL,state TEXT NOT NULL,bundle_sha256 TEXT NOT NULL,source_high_seq INTEGER NOT NULL,created_ms INTEGER NOT NULL,updated_ms INTEGER NOT NULL);
                     CREATE INDEX IF NOT EXISTS engine_migration_session ON engine_migration(session_id,state);",
                )?;
                // ADR-0019 follow-up: a stage now records which halves its commit
                // may move, so a code-only revert leaves the transcript alone.
                // A stage written before the column existed was always a
                // combined one, and the default says exactly that.
                let has_scope:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_staged_revert') WHERE name='scope')",[],|r|r.get(0))?;
                if !has_scope {
                    conn.execute(
                        "ALTER TABLE engine_staged_revert ADD COLUMN scope TEXT NOT NULL DEFAULT 'both'",
                        [],
                    )?;
                }
                let has_mode:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_session') WHERE name='mode')",[],|r|r.get(0))?;
                if !has_mode {
                    conn.execute(
                        "ALTER TABLE engine_session ADD COLUMN mode TEXT NOT NULL DEFAULT 'build'",
                        [],
                    )?;
                }
                let has_title:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_session') WHERE name='title')",[],|r|r.get(0))?;
                if !has_title {
                    conn.execute(
                        "ALTER TABLE engine_session ADD COLUMN title TEXT NOT NULL DEFAULT ''",
                        [],
                    )?;
                }
                let has_tag:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_session') WHERE name='tag')",[],|r|r.get(0))?;
                if !has_tag {
                    conn.execute(
                        "ALTER TABLE engine_session ADD COLUMN tag TEXT NOT NULL DEFAULT ''",
                        [],
                    )?;
                }
                // Nullable on purpose: sessions that predate the columns keep an
                // unknown creation/update/pin time instead of a fabricated one.
                for column in [
                    "created_at_ms",
                    "updated_at_ms",
                    "archived_at_ms",
                    "pinned_at_ms",
                ] {
                    let has_time:bool=conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_session') WHERE name=?1)",
                        [column],|r|r.get(0))?;
                    if !has_time {
                        conn.execute(
                            &format!("ALTER TABLE engine_session ADD COLUMN {column} INTEGER"),
                            [],
                        )?;
                    }
                }
                let has_turn_ms:bool=conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_timing') WHERE name='turn_ms')",
                    [],|r|r.get(0))?;
                if !has_turn_ms {
                    conn.execute("ALTER TABLE engine_timing ADD COLUMN turn_ms INTEGER", [])?;
                }
                let has_tool_ms:bool=conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_timing') WHERE name='tool_ms')",
                    [],|r|r.get(0))?;
                if !has_tool_ms {
                    conn.execute("ALTER TABLE engine_timing ADD COLUMN tool_ms INTEGER", [])?;
                }
                for column in [
                    "assembly_ms",
                    "stream_ms",
                    "approval_ms",
                    "hook_ms",
                    "compact_ms",
                ] {
                    let has_phase: bool = conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_timing') WHERE name=?1)",
                        [column],
                        |r| r.get(0),
                    )?;
                    if !has_phase {
                        conn.execute(
                            &format!("ALTER TABLE engine_timing ADD COLUMN {column} INTEGER"),
                            [],
                        )?;
                    }
                }
                let has_checkpoint:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_message') WHERE name='checkpoint')",[],|r|r.get(0))?;
                if !has_checkpoint {
                    conn.execute("ALTER TABLE engine_message ADD COLUMN checkpoint TEXT", [])?;
                }
                let has_attachments:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_input') WHERE name='attachments')",[],|r|r.get(0))?;
                if !has_attachments {
                    conn.execute("ALTER TABLE engine_input ADD COLUMN attachments TEXT", [])?;
                }
                let has_peer_sender:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_input') WHERE name='sender')",[],|r|r.get(0))?;
                if !has_peer_sender {
                    conn.execute("ALTER TABLE engine_input ADD COLUMN sender TEXT", [])?;
                }
                let has_peer_reply:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_input') WHERE name='reply_to')",[],|r|r.get(0))?;
                if !has_peer_reply {
                    conn.execute("ALTER TABLE engine_input ADD COLUMN reply_to TEXT", [])?;
                }
                let has_reverted:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_message') WHERE name='reverted')",[],|r|r.get(0))?;
                if !has_reverted {
                    conn.execute(
                        "ALTER TABLE engine_message ADD COLUMN reverted INTEGER NOT NULL DEFAULT 0",
                        [],
                    )?;
                }
                let has_quarantined:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_message') WHERE name='quarantined')",[],|r|r.get(0))?;
                if !has_quarantined {
                    conn.execute(
                        "ALTER TABLE engine_message ADD COLUMN quarantined INTEGER NOT NULL DEFAULT 0",
                        [],
                    )?;
                }
                let has_fingerprint:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_tool') WHERE name='fingerprint')",[],|r|r.get(0))?;
                if !has_fingerprint {
                    conn.execute("ALTER TABLE engine_tool ADD COLUMN fingerprint TEXT", [])?;
                }
                // The one-time unknown-call guard runs before every tool call and
                // looks a tool up by (state, fingerprint) inside a write
                // transaction. Without this index that lookup scanned the whole
                // tool table while holding the cross-process write lock: on a
                // 3.6 GB ledger the 98k-row/92 MB scan stalled every other
                // writer for up to 12 s. The idempotent schema batch cannot
                // create it because a store written before `fingerprint` existed
                // has no such column yet, so the index is built right after the
                // column arrives.
                conn.execute(
                    "CREATE INDEX IF NOT EXISTS engine_tool_unknown_lookup ON engine_tool(state,fingerprint)",
                    [],
                )?;
                let has_owner_pid: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_lease') WHERE name='owner_pid')",
                    [], |row| row.get(0),
                )?;
                if !has_owner_pid {
                    conn.execute("ALTER TABLE engine_lease ADD COLUMN owner_pid INTEGER", [])?;
                }
                // Nullable migration deliberately leaves historical times unknown.
                for table in ["engine_event", "engine_message"] {
                    let has_time: bool = conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name='recorded_at_ms')",
                        [table], |row| row.get(0),
                    )?;
                    if !has_time {
                        conn.execute(
                            &format!("ALTER TABLE {table} ADD COLUMN recorded_at_ms INTEGER"),
                            [],
                        )?;
                    }
                }
                // The hourly usage strip reads `kind` + `recorded_at_ms` over a
                // 24-hour window. The column arrives in the migration above, so
                // the index has to be created here and not in the schema batch:
                // a fresh database has no `recorded_at_ms` when that batch runs.
                conn.execute(
                    "CREATE INDEX IF NOT EXISTS engine_event_usage_time ON engine_event(kind,recorded_at_ms)",
                    [],
                )?;
                // The message's own copy of its event kind. History reads used to
                // INNER JOIN engine_event for it, which means truncating that log
                // below a compaction baseline would delete every historical message
                // from the read. Backfill once from the event the row was written
                // with; a null kind degrades to an unlabelled message instead of a
                // missing one.
                let has_kind:bool=conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_message') WHERE name='kind')",
                    [],|r|r.get(0))?;
                if !has_kind {
                    conn.execute("ALTER TABLE engine_message ADD COLUMN kind TEXT", [])?;
                    conn.execute(
                        "UPDATE engine_message SET kind=(SELECT e.kind FROM engine_event e WHERE e.session_id=engine_message.session_id AND e.seq=engine_message.seq) WHERE kind IS NULL",
                        [],
                    )?;
                }
                // The retention cut point: retention writes one row per session
                // it truncates, and the export cursor refuses ranges below it.
                conn.execute(
                    "CREATE TABLE IF NOT EXISTS engine_retention(session_id TEXT NOT NULL REFERENCES engine_session(id), through_seq INTEGER NOT NULL, removed INTEGER NOT NULL, created_ms INTEGER NOT NULL, PRIMARY KEY(session_id, through_seq))",
                    [],
                )?;
                if version < 18 {
                    // Schema 17 overwrote the request watermark with the stage
                    // event's sequence. The original request is in that event.
                    conn.execute_batch("UPDATE engine_migration SET source_high_seq=COALESCE(
                        (SELECT json_extract(data,'$.source_high_seq') FROM engine_event
                         WHERE session_id=engine_migration.session_id AND kind='migration.staged'
                         AND json_extract(data,'$.migration_id')=engine_migration.id ORDER BY seq LIMIT 1),
                        source_high_seq);")?;
                }
                // Older native writers do not honor migration freezes at the
                // durable-event boundary. Keep this fence in SQLite as well.
                conn.execute_batch("CREATE TRIGGER IF NOT EXISTS engine_migration_event_fence
                    BEFORE INSERT ON engine_event
                    WHEN NEW.kind NOT IN ('migration.staged','migration.cutover','migration.completed','migration.aborted')
                    AND EXISTS(SELECT 1 FROM engine_migration WHERE session_id=NEW.session_id
                        AND (state IN ('staged','cutover') OR (state='completed' AND direction='rust_to_ts')))
                    BEGIN SELECT RAISE(ABORT,'Session is frozen for migration'); END;")?;
                conn.execute_batch("CREATE TABLE IF NOT EXISTS engine_transfer_import(
                    id TEXT PRIMARY KEY, session_id TEXT UNIQUE NOT NULL REFERENCES engine_session(id),
                    bundle_sha256 TEXT NOT NULL, bundle TEXT NOT NULL, state TEXT NOT NULL,
                    created_ms INTEGER NOT NULL);
                    CREATE TABLE IF NOT EXISTS engine_transfer_preparation(
                    import_id TEXT PRIMARY KEY REFERENCES engine_transfer_import(id),data TEXT NOT NULL);
                    CREATE TABLE IF NOT EXISTS engine_transfer_snapshot(
                    import_id TEXT NOT NULL REFERENCES engine_transfer_import(id),snapshot_id TEXT NOT NULL,
                    boundary_message_id TEXT,manifest TEXT NOT NULL,order_index INTEGER,PRIMARY KEY(import_id,snapshot_id));
                    CREATE TABLE IF NOT EXISTS engine_transfer_message(
                    import_id TEXT NOT NULL REFERENCES engine_transfer_import(id),source_message_id TEXT NOT NULL,seq INTEGER NOT NULL,
                    PRIMARY KEY(import_id,seq));
                    CREATE TRIGGER IF NOT EXISTS engine_transfer_import_event_fence
                    BEFORE INSERT ON engine_event
                    WHEN EXISTS(SELECT 1 FROM engine_transfer_import WHERE session_id=NEW.session_id AND state!='active')
                    BEGIN SELECT RAISE(ABORT,'Imported Session has no execution authority'); END;")?;
                let has_run_epoch: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_run') WHERE name='lease_epoch')",
                    [], |row| row.get(0),
                )?;
                if !has_run_epoch {
                    conn.execute("ALTER TABLE engine_run ADD COLUMN lease_epoch INTEGER", [])?;
                }
                let has_shared_authority: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('engine_run') WHERE name='shared_permission')", [], |row| row.get(0))?;
                if !has_shared_authority {
                    conn.execute(
                        "ALTER TABLE engine_run ADD COLUMN shared_permission TEXT",
                        [],
                    )?;
                }
                crate::permission_source::initialize(&conn)?;
                // The catalog's one line per Session used to scan the newest
                // messages of every Session — tens of megabytes on a cold
                // store. A store from before this table gets its rows filled
                // once, here; a fresh one has no Sessions to fill.
                if !has_preview {
                    let sessions: Vec<String> = {
                        let mut stmt = conn.prepare("SELECT id FROM engine_session")?;
                        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
                        rows.collect::<Result<Vec<_>, _>>()?
                    };
                    for session in sessions {
                        recompute_preview(&conn, &session)?;
                    }
                }
                conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
                conn.execute_batch("COMMIT")?;
                // The schema is current; serving is shared from here on.
                fs2::FileExt::unlock(&migration)?;
                drop(migration);
                Ok((conn, lease, canonical))
            })();
            match opened {
                Ok((mut conn, _lease, canonical)) => {
                    if ready.send(Ok(canonical)).is_err() {
                        return;
                    }
                    while let Some(job) = receive.blocking_recv() {
                        job(&mut conn);
                    }
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            }
        });
        let path = started.await.map_err(|_| Error::Closed)??;
        Ok(Self {
            work,
            closed,
            runtime_owner: Arc::new(AtomicBool::new(false)),
            usage_cache: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::BTreeMap::new(),
            )),
            renewal: Arc::new(std::sync::Mutex::new(None)),
            path: Arc::new(path),
        })
    }

    /// Close the last Store handle and wait for SQLite and the file lease to
    /// finish teardown. Dropping a Store only starts asynchronous worker exit.
    /// A live clone (including a Runtime) must be released before calling this.
    pub async fn close(self) -> Result<(), Error> {
        if self.work.strong_count() != 1 {
            return Err(Error::Busy);
        }
        let Self {
            work, mut closed, ..
        } = self;
        drop(work);
        let _ = closed.changed().await;
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Point every Session anchored to `from` at `to` instead, and answer how
    /// many moved. A forced worktree removal uses this so the Sessions it would
    /// otherwise strand keep a working directory that still exists.
    pub async fn repoint_root(&self, from: PathBuf, to: PathBuf) -> Result<u64, Error> {
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let moved = tx.execute(
                "UPDATE engine_location SET root = ?2 WHERE root = ?1 OR root LIKE ?1 || '/%'",
                params![from.display().to_string(), to.display().to_string()],
            )? as u64;
            tx.commit()?;
            Ok(moved)
        })
        .await
    }

    /// Collect deterministic delivery-proof evidence from one Session's ledger.
    pub async fn delivery_proof_ledger(
        &self,
        session: &str,
    ) -> Result<crate::proof::LedgerEvidence, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let row: Option<(String, String)> = conn
                .query_row(
                    "SELECT COALESCE(title,''), COALESCE(mode,'build') \
                     FROM engine_session WHERE id=?1",
                    [&session],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((title, mode)) = row else {
                return Err(Error::Invalid("Session does not exist".into()));
            };

            let mut evidence = crate::proof::LedgerEvidence {
                title,
                mode,
                ..Default::default()
            };

            let mut planned_cmds = std::collections::HashMap::<String, String>::new();
            let mut stmt = conn.prepare(
                "SELECT kind, data FROM engine_event WHERE session_id=?1 \
                 AND kind IN (\
                   'permission.approved','permission.auto_allowed',\
                   'permission.saved_allowed','permission_denied',\
                   'shell.ended','tool.planned','tool.completed'\
                 ) ORDER BY seq",
            )?;
            let rows = stmt.query_map([&session], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for item in rows {
                let (kind, raw) = item?;
                let data: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
                match kind.as_str() {
                    "permission.approved" => evidence.approvals_count += 1,
                    "permission.auto_allowed" | "permission.saved_allowed" => {
                        evidence.auto_allowed_count += 1
                    }
                    "permission_denied" => evidence.denied_escalations += 1,
                    "shell.ended" => {
                        let cmd = data["command"].as_str().unwrap_or("").trim();
                        if crate::proof::looks_like_verification_command(cmd) {
                            let code = data["exit_code"].as_i64();
                            evidence
                                .verifications
                                .push(crate::proof::VerificationReceipt {
                                    source: "shell".into(),
                                    command: cmd.chars().take(160).collect(),
                                    ok: code == Some(0),
                                    exit_code: code,
                                });
                        }
                    }
                    "tool.planned" => {
                        let name = data["name"].as_str().unwrap_or("");
                        if matches!(name, "bash" | "run_command") {
                            if let Some(call_id) = data["call_id"].as_str() {
                                let cmd = data["input"]["command"]
                                    .as_str()
                                    .or_else(|| data["input"]["cmd"].as_str())
                                    .unwrap_or("")
                                    .trim();
                                if crate::proof::looks_like_verification_command(cmd) {
                                    planned_cmds.insert(
                                        call_id.to_string(),
                                        cmd.chars().take(160).collect(),
                                    );
                                }
                            }
                        }
                    }
                    "tool.completed" => {
                        if let Some(call_id) = data["call_id"].as_str() {
                            if let Some(cmd) = planned_cmds.remove(call_id) {
                                let is_err = data["is_error"].as_bool().unwrap_or(false);
                                evidence
                                    .verifications
                                    .push(crate::proof::VerificationReceipt {
                                        source: "agent".into(),
                                        command: cmd,
                                        ok: !is_err,
                                        exit_code: Some(if is_err { 1 } else { 0 }),
                                    });
                            }
                        }
                    }
                    _ => {}
                }
            }

            if evidence.verifications.len() > 16 {
                let keep = evidence.verifications.len() - 16;
                evidence.verifications = evidence.verifications.split_off(keep);
            }
            Ok(evidence)
        })
        .await
    }

    /// Update a single Session's recorded workspace Location (e.g. placing a
    /// freshly forked speculative race branch into its own isolated worktree).
    pub async fn set_session_location(&self, session: &str, root: &str) -> Result<(), Error> {
        let (session, root) = (session.to_owned(), root.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let updated = tx.execute(
                "UPDATE engine_location SET root = ?2 WHERE session_id = ?1",
                params![session, root],
            )?;
            if updated == 0 {
                return Err(Error::Invalid("Session location does not exist".into()));
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub(crate) async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let (send, receive) = oneshot::channel();
        self.work
            .send(Box::new(move |conn| {
                let _ = send.send(f(conn));
            }))
            .await
            .map_err(|_| Error::Closed)?;
        receive.await.map_err(|_| Error::Closed)?
    }

    /// Committed before acknowledgement. Duplicate IDs reconcile the entire
    /// admission, never just its prompt text; a lost ack cannot duplicate work.
    pub async fn admit(&self, input: Input) -> Result<Admission, Error> {
        self.admit_at(input, None).await
    }

    /// Admit a prompt together with bounded inline media attachments. The
    /// attachments are part of the admission identity: a retry with different
    /// media conflicts instead of silently changing the committed prompt.
    pub async fn admit_with(
        &self,
        input: Input,
        attachments: Vec<Attachment>,
    ) -> Result<Admission, Error> {
        self.admit_attachments_at(input, attachments, None).await
    }

    pub async fn admit_at(&self, input: Input, root: Option<String>) -> Result<Admission, Error> {
        self.admit_attachments_at(input, Vec::new(), root).await
    }

    pub async fn admit_attachments_at(
        &self,
        input: Input,
        attachments: Vec<Attachment>,
        root: Option<String>,
    ) -> Result<Admission, Error> {
        self.admit_attachments_with_agent_at(input, attachments, root, None)
            .await
    }

    pub(crate) async fn admit_attachments_with_agent_at(
        &self,
        input: Input,
        attachments: Vec<Attachment>,
        root: Option<String>,
        agent: Option<crate::session_agent::AgentManifest>,
    ) -> Result<Admission, Error> {
        if let Some(agent) = &agent {
            agent.validate()?;
        }
        if attachments.len() > 8 {
            return Err(Error::Invalid("attachment count limit".into()));
        }
        for attachment in &attachments {
            attachment.validate()?;
        }
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let admission = admit_input(&tx, &input, root.as_deref(), &attachments)?;
            if let Some(agent) = &agent {
                crate::session_agent::ensure_default_agent_tx(&tx, &input.session_id, agent)?;
            }
            tx.commit()?;
            Ok(admission)
        })
        .await
    }

    /// Inputs still waiting for promotion, oldest first, with the time their
    /// admission event was recorded.
    ///
    /// A natively placed Session owns its inbox, so the TypeScript input table
    /// stays empty for it; the product reads queued receipts from here instead.
    /// `after` is the last `admitted_seq` the caller already saw.
    pub async fn pending_inputs(
        &self,
        session: &str,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Value, Error> {
        if session.is_empty() || session.len() > 256 {
            return Err(Error::Invalid("invalid Session id".into()));
        }
        let session = session.to_owned();
        let after = after.map(|value| value as i64);
        let limit = limit.clamp(1, 1000);
        self.call(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT i.id,i.prompt,i.delivery,i.admitted_seq,e.recorded_at_ms,i.attachments,i.sender,i.reply_to
                 FROM engine_input i
                 LEFT JOIN engine_event e ON e.session_id=i.session_id AND e.seq=i.admitted_seq
                 WHERE i.session_id=?1 AND i.state='pending' AND (?2 IS NULL OR i.admitted_seq > ?2)
                 ORDER BY i.admitted_seq LIMIT ?3",
            )?;
            let rows = stmt.query_map(params![&session, after, limit as i64 + 1], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, u64>(3)?,
                    row.get::<_, Option<u64>>(4)?.unwrap_or_default(),
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                ))
            })?;
            let mut inputs = Vec::new();
            for row in rows {
                let (id, prompt, delivery, admitted_seq, recorded_at_ms, attachments, sender, reply_to) = row?;
                let mut input = json!({
                    "id": id,
                    "session_id": session,
                    "prompt": prompt,
                    "delivery": delivery,
                    "admitted_seq": admitted_seq,
                    "recorded_at_ms": recorded_at_ms,
                    "attachments": attachments
                        .map(|value| serde_json::from_str::<Value>(&value))
                        .transpose()?
                        .unwrap_or_else(|| json!([])),
                });
                // Peer attribution and reply linkage travel with the mail so
                // an inbox reader sees the thread, not only the text.
                if let Some(sender) = sender {
                    input["sender"] = json!(sender);
                }
                if let Some(reply_to) = reply_to {
                    input["reply_to"] = json!(reply_to);
                }
                inputs.push(input);
            }
            let has_more = inputs.len() > limit;
            inputs.truncate(limit);
            Ok(json!({"inputs": inputs, "has_more": has_more}))
        })
        .await
    }

    /// Drop one durably admitted input before promotion.
    ///
    /// The row is retained as `cancelled` evidence instead of being deleted, so
    /// an exact retry of the same admission identity reports `duplicate` with
    /// `pending:false` rather than resurrecting the prompt. An unknown id, or
    /// one already promoted, is reported as not accepted: cancelling a promoted
    /// prompt is the turn `cancel` operation, not this one.
    pub async fn cancel_input(&self, session: &str, input_id: &str) -> Result<Value, Error> {
        if session.is_empty() || input_id.is_empty() || session.len() > 256 || input_id.len() > 256
        {
            return Err(Error::Invalid(
                "session_id and input_id must be nonempty".into(),
            ));
        }
        let (session, input_id) = (session.to_owned(), input_id.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let state: Option<String> = tx
                .query_row(
                    "SELECT state FROM engine_input WHERE id=?1 AND session_id=?2",
                    params![input_id, session],
                    |row| row.get(0),
                )
                .optional()?;
            let reply = match state.as_deref() {
                None => json!({"accepted": false, "reason": "unknown"}),
                Some("promoted") => json!({"accepted": false, "reason": "promoted"}),
                // A retry of a completed cancel reports the same accepted
                // outcome without appending a second event.
                Some("cancelled") => json!({"accepted": true, "duplicate": true}),
                Some("pending") => {
                    tx.execute(
                        "UPDATE engine_input SET state='cancelled' WHERE id=?1",
                        [&input_id],
                    )?;
                    append(
                        &tx,
                        &session,
                        "input.cancelled",
                        json!({"input_id": input_id}),
                    )?;
                    json!({"accepted": true, "duplicate": false})
                }
                Some(other) => return Err(Error::Invalid(format!("unknown input state: {other}"))),
            };
            tx.commit()?;
            Ok(reply)
        })
        .await
    }

    /// One admitted input's durable receipt.
    ///
    /// A reconnecting client can page `pending_inputs`, but it cannot learn
    /// what happened to a prompt it sent earlier without replaying every
    /// `input.*` event: this answers "where is my prompt now" from the inbox
    /// row and the one event that settled it. Execution and failure are not
    /// part of the receipt — promotion starts a run whose outcome belongs to
    /// that run, not to the admission.
    pub async fn input_status(&self, session: &str, input_id: &str) -> Result<Value, Error> {
        if session.is_empty() || input_id.is_empty() || session.len() > 256 || input_id.len() > 256
        {
            return Err(Error::Invalid(
                "session_id and input_id must be nonempty".into(),
            ));
        }
        let (session, input_id) = (session.to_owned(), input_id.to_owned());
        self.call(move |conn| {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)",
                [&session],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(Error::Invalid("Session does not exist".into()));
            }
            let row = conn
                .query_row(
                    "SELECT i.delivery,i.state,i.admitted_seq,e.recorded_at_ms,i.sender,i.reply_to
                     FROM engine_input i
                     LEFT JOIN engine_event e ON e.session_id=i.session_id AND e.seq=i.admitted_seq
                     WHERE i.session_id=?1 AND i.id=?2",
                    params![session, input_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, u64>(2)?,
                            row.get::<_, Option<u64>>(3)?,
                            row.get::<_, Option<String>>(4)?,
                            row.get::<_, Option<String>>(5)?,
                        ))
                    },
                )
                .optional()?;
            let Some((delivery, state, admitted_seq, admitted_at_ms, sender, reply_to)) = row else {
                // Another Session's admission is not this caller's receipt.
                return Ok(json!({
                    "session_id": session,
                    "input_id": input_id,
                    "state": "unknown",
                }));
            };
            let mut receipt = json!({
                "session_id": &session,
                "input_id": &input_id,
                "state": &state,
                "delivery": &delivery,
                "admitted_seq": admitted_seq,
                "admitted_at_ms": admitted_at_ms,
            });
            if let Some(sender) = sender {
                receipt["sender"] = json!(sender);
            }
            if let Some(reply_to) = reply_to {
                receipt["reply_to"] = json!(reply_to);
            }
            match state.as_str() {
                "pending" => {
                    // Promotions run steer-first, then at most one queued item
                    // per idle boundary, so position only means something
                    // inside one delivery class.
                    receipt["pending_ahead"] = json!(conn.query_row(
                        "SELECT COUNT(*) FROM engine_input
                         WHERE session_id=?1 AND delivery=?2 AND state='pending' AND admitted_seq<?3",
                        params![&session, &delivery, admitted_seq],
                        |row| row.get::<_, u64>(0),
                    )?);
                }
                "promoted" => {
                    let promoted: Option<(u64, Option<u64>, Option<String>)> = conn
                        .query_row(
                            "SELECT e.seq,e.recorded_at_ms,json_extract(e.data,'$.checkpoint')
                             FROM engine_event e
                             WHERE e.session_id=?1 AND e.kind='input.promoted'
                               AND json_extract(e.data,'$.input_id')=?2
                             ORDER BY e.seq LIMIT 1",
                            params![&session, &input_id],
                            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                        )
                        .optional()?;
                    // The projected user message occupies the promotion's seq,
                    // so this is the message a transcript can scroll to.
                    receipt["promoted"] = match &promoted {
                        Some((seq, recorded_at_ms, checkpoint)) => json!({
                            "seq": seq,
                            "recorded_at_ms": recorded_at_ms,
                            "checkpoint": checkpoint,
                        }),
                        None => Value::Null,
                    };
                                 // The receipt reports the latest run started after this
                    // promotion: start-run commits the promotion and the run row
                    // in one transaction, and a continuation or retry opens a
                    // newer run that supersedes the older one's picture. The
                    // run state IS the finish reason ("failed" included), which
                    // is how a receipt tells a turn in flight from one that
                    // failed.
                    if let Some((seq, _, _)) = &promoted {
                        let consuming: Option<(String, String)> = conn
                            .query_row(
                                "SELECT json_extract(e.data,'$.run_id'),r.state
                                 FROM engine_event e
                                 JOIN engine_run r ON r.session_id=e.session_id
                                   AND r.id=json_extract(e.data,'$.run_id')
                                 WHERE e.session_id=?1 AND e.kind='run.started'
                                   AND e.seq>?2
                                 ORDER BY e.seq DESC LIMIT 1",
                                params![&session, *seq],
                                |row| Ok((row.get(0)?, row.get(1)?)),
                            )
                            .optional()?;
                        if let Some((run_id, run_state)) = consuming {
                            receipt["run"] = match run_state.as_str() {
                                "running" => json!({"run_id":run_id,"state":"executing"}),
                                other => json!({"run_id":run_id,"state":other}),
                            };
                        }
                    }
                }
                "cancelled" => {
                    let cancelled: Option<(u64, Option<u64>)> = conn
                        .query_row(
                            "SELECT e.seq,e.recorded_at_ms FROM engine_event e
                             WHERE e.session_id=?1 AND e.kind='input.cancelled'
                               AND json_extract(e.data,'$.input_id')=?2
                             ORDER BY e.seq LIMIT 1",
                            params![&session, &input_id],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .optional()?;
                    receipt["cancelled"] = match cancelled {
                        Some((seq, recorded_at_ms)) => json!({
                            "seq": seq,
                            "recorded_at_ms": recorded_at_ms,
                        }),
                        None => Value::Null,
                    };
                }
                _ => {}
            }
            Ok(receipt)
        })
        .await
    }

    /// Rewrite the text of an input that has not been promoted yet, keeping its
    /// identity, delivery class and queue position.
    ///
    /// Admission identity is the retry key, so a second `admit` with the same
    /// id and different text conflicts; this is the operator's explicit way to
    /// change a committed prompt without silently reordering the inbox. Only
    /// pending work is editable: a promoted input is already a transcript
    /// message, and a cancelled one is a settled decision.
    pub async fn edit_input(
        &self,
        session: &str,
        input_id: &str,
        prompt: &str,
    ) -> Result<Value, Error> {
        if session.is_empty()
            || input_id.is_empty()
            || prompt.is_empty()
            || session.len() > 256
            || input_id.len() > 256
            || prompt.len() > 1024 * 1024
        {
            return Err(Error::Invalid(
                "session_id, input_id and prompt must be nonempty".into(),
            ));
        }
        let (session, input_id, prompt) =
            (session.to_owned(), input_id.to_owned(), prompt.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let row: Option<(String, String, String)> = tx
                .query_row(
                    "SELECT state,prompt,delivery FROM engine_input WHERE id=?1 AND session_id=?2",
                    params![input_id, session],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            let Some((state, previous, delivery)) = row else {
                return Err(Error::Invalid("input does not exist".into()));
            };
            if state != "pending" {
                return Err(Error::Invalid(format!("input is {state}")));
            }
            // An edit that changes nothing is a retry, not a new history fact.
            let duplicate = previous == prompt;
            if !duplicate {
                tx.execute(
                    "UPDATE engine_input SET prompt=?1 WHERE id=?2",
                    params![prompt, input_id],
                )?;
                // The transcript never shows this event; it is an audit of how
                // the queued text changed, so it carries digests rather than a
                // second copy of the prompt.
                append(
                    &tx,
                    &session,
                    "input.edited",
                    json!({
                        "input_id": input_id,
                        "previous_digest": crate::permission::digest(previous.as_bytes()),
                        "prompt_digest": crate::permission::digest(prompt.as_bytes()),
                    }),
                )?;
            }
            tx.commit()?;
            Ok(json!({
                "session_id": session,
                "input_id": input_id,
                "delivery": delivery,
                "duplicate": duplicate,
            }))
        })
        .await
    }

    pub async fn active_run(&self, session: &str) -> Result<Option<String>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT id FROM engine_run WHERE session_id=?1 AND state='running'",
                    [&session],
                    |row| row.get(0),
                )
                .optional()?)
        })
        .await
    }

    /// The durable state of one run, even after its Session starts another run.
    pub(crate) async fn run_state(
        &self,
        session: &str,
        run: &str,
    ) -> Result<Option<String>, Error> {
        let (session, run) = (session.to_owned(), run.to_owned());
        self.call(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT state FROM engine_run WHERE session_id=?1 AND id=?2",
                    params![session, run],
                    |row| row.get(0),
                )
                .optional()?)
        })
        .await
    }

    /// What an interrupted run left in the journal: whether the operator saw any
    /// assistant reply from it, and how its provider attempts fared before the
    /// stop. An interruption that produced nothing is the one that reads like the
    /// engine died, so the note explaining it is written from these facts.
    pub(crate) async fn run_interruption(
        &self,
        session: &str,
        run: &str,
    ) -> Result<RunInterruption, Error> {
        let (session, run) = (session.to_owned(), run.to_owned());
        self.call(move |conn| {
            let replied: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_event WHERE session_id=?1 AND kind='assistant.identity' AND json_extract(data,'$.run_id')=?2)",
                params![session, run],
                |row| row.get(0),
            )?;
            let attempts: u64 = conn.query_row(
                "SELECT COUNT(*) FROM engine_event WHERE session_id=?1 AND kind='provider.retry' AND json_extract(data,'$.run_id')=?2",
                params![session, run],
                |row| row.get(0),
            )?;
            let last_failure: Option<String> = conn
                .query_row(
                    "SELECT json_extract(data,'$.reason') FROM engine_event WHERE session_id=?1 AND kind IN ('provider.retry','provider.failed') AND json_extract(data,'$.run_id')=?2 ORDER BY seq DESC LIMIT 1",
                    params![session, run],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            Ok(RunInterruption {
                replied,
                attempts,
                last_failure,
            })
        })
        .await
    }

    /// The state of the Session's most recently opened run, or None when it
    /// never ran. A delegated child whose latest run is still open has an
    /// outcome nobody has read, so a delegation into it is refused.
    pub(crate) async fn latest_run_state(&self, session: &str) -> Result<Option<String>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT state FROM engine_run WHERE session_id=?1 ORDER BY rowid DESC LIMIT 1",
                    [session],
                    |row| row.get(0),
                )
                .optional()?)
        })
        .await
    }

    /// Initialize identity and location without an inbox row. Retries preserve
    /// title edits and timestamps; another location cannot adopt the identity.
    pub async fn initialize(&self, session: &str, title: &str, root: &str) -> Result<Value, Error> {
        if session.is_empty() || title.len() > 1024 {
            return Err(Error::Invalid("invalid Session identity or title".into()));
        }
        let (session, title, root) = (session.to_owned(), title.to_owned(), root.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)",
                [&session], |row| row.get(0),
            )?;
            if exists {
                let existing: Option<String> = tx.query_row(
                    "SELECT root FROM engine_location WHERE session_id=?1",
                    [&session], |row| row.get(0),
                ).optional()?;
                if existing.as_deref() != Some(root.as_str()) {
                    return Err(Error::Conflict);
                }
                return Ok(json!({"session_id":session,"duplicate":true}));
            }
            let now = crate::approval::now_ms() as i64;
            tx.execute(
                "INSERT INTO engine_session(id,next_seq,title,created_at_ms,updated_at_ms) VALUES(?1,0,?2,?3,?3)",
                params![session,title,now],
            )?;
            tx.execute("INSERT INTO engine_location(session_id,root) VALUES(?1,?2)", params![session,root])?;
            append(&tx, &session, "session.initialized", json!({"title":title,"location":root}))?;
            tx.commit()?;
            Ok(json!({"session_id":session,"duplicate":false}))
        }).await
    }

    /// The directory one Session's tools read and write in. This is normally
    /// the engine's Location, but a second Session on the same checkout gets a
    /// worktree root so two Sessions never share a mutable HEAD.
    pub async fn session_root(&self, session: &str) -> Result<Option<String>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT root FROM engine_location WHERE session_id=?1",
                    [&session],
                    |row| row.get::<_, String>(0),
                )
                .optional()?)
        })
        .await
    }

    /// Every recorded Session root, so a restarted runtime can keep resumed
    /// Sessions in the worktree they were placed in. `project` is empty for a
    /// Session placed before project identity existed; the runtime fills it.
    pub async fn session_roots(&self) -> Result<Vec<(String, String, String)>, Error> {
        self.call(move |conn| {
            let mut statement = conn.prepare(
                "SELECT l.session_id, l.root, COALESCE(p.project,'') \
                 FROM engine_location l \
                 LEFT JOIN engine_session_project p ON p.session_id=l.session_id \
                 ORDER BY l.session_id",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
    }

    /// The project one Session belongs to: the checkout every worktree of the
    /// repository shares. `None` until the runtime records it.
    pub async fn session_project(&self, session: &str) -> Result<Option<String>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT project FROM engine_session_project WHERE session_id=?1",
                    [&session],
                    |row| row.get::<_, String>(0),
                )
                .optional()?)
        })
        .await
    }

    /// Record the project identity beside the placement root. Peer mail and
    /// the Session list use it, so every worktree of one checkout takes part
    /// even though each Session keeps a distinct writable root.
    pub async fn set_session_project(&self, session: &str, project: &str) -> Result<(), Error> {
        let (session, project) = (session.to_owned(), project.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            tx.execute(
                "INSERT INTO engine_session_project(session_id,project) VALUES(?1,?2) \
                 ON CONFLICT(session_id) DO UPDATE SET project=excluded.project",
                params![session, project],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// Move one Session's tools to another root without moving its storage.
    pub async fn set_session_root(&self, session: &str, root: &str) -> Result<(), Error> {
        let (session, root) = (session.to_owned(), root.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            tx.execute(
                "UPDATE engine_location SET root=?2 WHERE session_id=?1",
                params![session, root],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// Claim the one writable main-checkout slot for a Session. The first
    /// Session that claims a checkout owns it; every later Session is placed in
    /// a worktree. An archived owner releases the slot, so a later Session can
    /// take the checkout without a process restart.
    pub async fn acquire_checkout_lease(&self, root: &str, session: &str) -> Result<bool, Error> {
        let (root, session) = (root.to_owned(), session.to_owned());
        let pid = std::process::id() as i64;
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let current: Option<(String, Option<String>, Option<i64>)> = tx
                .query_row(
                    "SELECT l.session_id,s.id,s.archived_at_ms FROM engine_checkout_lease l LEFT JOIN engine_session s ON s.id=l.session_id WHERE l.root=?1",
                    [&root],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            let available = match &current {
                None => true,
                Some((owner, _, _)) if owner == &session => true,
                // A deleted identity has no row; an archived one is no longer
                // writing. Both release the checkout without needing a sweep.
                Some((_, owner, archived)) => owner.is_none() || archived.is_some(),
            };
            if !available {
                return Ok(false);
            }
            tx.execute(
                "INSERT INTO engine_checkout_lease(root,session_id,pid,acquired_at_ms) VALUES(?1,?2,?3,?4) ON CONFLICT(root) DO UPDATE SET session_id=excluded.session_id,pid=excluded.pid,acquired_at_ms=excluded.acquired_at_ms",
                params![root, session, pid, crate::approval::now_ms() as i64],
            )?;
            tx.commit()?;
            Ok(true)
        })
        .await
    }

    /// Drop a Session's checkout claim when it archives, is deleted, or moves
    /// into a worktree.
    pub async fn release_checkout_lease(&self, session: &str) -> Result<(), Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            tx.execute(
                "DELETE FROM engine_checkout_lease WHERE session_id=?1",
                [&session],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// Give an existing checkout to the oldest live Session that already works
    /// there. Without this an upgraded runtime starts with no lease, so the
    /// next new Session could claim a checkout that older Sessions are already
    /// using. A Session archived by the operator no longer counts.
    pub async fn seed_checkout_lease(&self, root: &str) -> Result<Option<String>, Error> {
        let root = root.to_owned();
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let leased: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_checkout_lease WHERE root=?1)",
                [&root],
                |row| row.get(0),
            )?;
            if leased {
                return Ok(None);
            }
            let owner: Option<String> = tx
                .query_row(
                    "SELECT s.id FROM engine_session s JOIN engine_location l ON l.session_id=s.id WHERE l.root=?1 AND s.archived_at_ms IS NULL ORDER BY s.created_at_ms,s.id LIMIT 1",
                    [&root],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(owner) = owner else {
                return Ok(None);
            };
            tx.execute(
                "INSERT INTO engine_checkout_lease(root,session_id,pid,acquired_at_ms) VALUES(?1,?2,?3,?4)",
                params![root, owner, std::process::id() as i64, crate::approval::now_ms() as i64],
            )?;
            tx.commit()?;
            Ok(Some(owner))
        })
        .await
    }

    /// The Session's collaboration mode. A Session without a row defaults to
    /// Build, matching the schema default.
    pub async fn mode(&self, session: &str) -> Result<CollaborationMode, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let mode: Option<String> = conn
                .query_row(
                    "SELECT mode FROM engine_session WHERE id=?1",
                    [&session],
                    |r| r.get(0),
                )
                .optional()?;
            match mode.as_deref() {
                None | Some("build") => Ok(CollaborationMode::Build),
                Some("plan") => Ok(CollaborationMode::Plan),
                Some(other) => Err(Error::Invalid(format!("unknown Session mode {other}"))),
            }
        })
        .await
    }

    /// Set the Session's collaboration mode, creating the Session row if it did
    /// not exist, and record the transition durably.
    pub async fn set_mode(&self, session: &str, mode: CollaborationMode) -> Result<Event, Error> {
        let (session, mode) = (session.to_owned(), mode);
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let value = match mode {
                CollaborationMode::Build => "build",
                CollaborationMode::Plan => "plan",
            };
            tx.execute(
                "INSERT OR IGNORE INTO engine_session(id,next_seq,created_at_ms) VALUES(?1,0,?2)",
                params![session, crate::approval::now_ms() as i64],
            )?;
            tx.execute(
                "UPDATE engine_session SET mode=?2 WHERE id=?1",
                params![session, value],
            )?;
            let event = append(&tx, &session, "session.mode", json!({"mode":value}))?;
            tx.commit()?;
            Ok(event)
        })
        .await
    }

    /// Set the Session title. Records a durable event so replay and other
    /// clients observe the same title.
    pub async fn rename(&self, session: &str, title: &str) -> Result<Event, Error> {
        if title.len() > 1024 {
            return Err(Error::Invalid("session title is too long".into()));
        }
        let (session, title) = (session.to_owned(), title.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let now = crate::approval::now_ms() as i64;
            tx.execute(
                "INSERT OR IGNORE INTO engine_session(id,next_seq,created_at_ms) VALUES(?1,0,?2)",
                params![session, now],
            )?;
            tx.execute(
                "UPDATE engine_session SET title=?2, updated_at_ms=?3 WHERE id=?1",
                params![session, title, now],
            )?;
            let event = append(&tx, &session, "session.renamed", json!({"title":title}))?;
            tx.commit()?;
            Ok(event)
        })
        .await
    }

    /// The operator's label for a Session. Empty clears it, so a tag is either
    /// present or absent by the operator's choice, never stale.
    pub async fn tag(&self, session: &str, tag: &str) -> Result<Event, Error> {
        if tag.len() > MAX_TAG_BYTES {
            return Err(Error::Invalid("session tag is too long".into()));
        }
        let (session, tag) = (session.to_owned(), tag.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let now = crate::approval::now_ms() as i64;
            tx.execute(
                "INSERT OR IGNORE INTO engine_session(id,next_seq,created_at_ms) VALUES(?1,0,?2)",
                params![session, now],
            )?;
            tx.execute(
                "UPDATE engine_session SET tag=?2, updated_at_ms=?3 WHERE id=?1",
                params![session, tag, now],
            )?;
            let event = append(&tx, &session, "session.tagged", json!({"tag":tag}))?;
            tx.commit()?;
            Ok(event)
        })
        .await
    }

    pub async fn location(&self, session: &str) -> Result<Option<String>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT root FROM engine_location WHERE session_id=?1",
                    [session],
                    |r| r.get(0),
                )
                .optional()?)
        })
        .await
    }

    /// Every Session id in the engine database, in a stable order.
    pub async fn sessions(&self) -> Result<Vec<String>, Error> {
        self.call(|conn| {
            let mut statement = conn.prepare("SELECT id FROM engine_session ORDER BY id")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            let mut sessions = Vec::new();
            for row in rows {
                sessions.push(row?);
            }
            Ok(sessions)
        })
        .await
    }

    /// Every Session's catalog row, in one transaction.
    ///
    /// The list used to be assembled from one `snapshot` per Session, so a
    /// store with a hundred Sessions paid a hundred request round trips and a
    /// few thousand queries before the first frame could paint. A row keeps the
    /// snapshot's own field names, so one parser reads both.
    pub async fn session_catalog(&self) -> Result<Vec<Value>, Error> {
        // The catalog answers the product's first screen, and the shared work
        // thread also fronts every write transaction: under a concurrently
        // draining Session the list waited behind the writer for minutes. WAL
        // lets a dedicated read-only connection answer without the queue; the
        // shared connection stays the fallback for a store a read-only open
        // cannot reach.
        let path = self.path().to_owned();
        let readonly = tokio::task::spawn_blocking(move || {
            let mut conn = rusqlite::Connection::open_with_flags(
                &path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .map_err(|error| Error::Invalid(error.to_string()))?;
            conn.busy_timeout(std::time::Duration::from_secs(2))
                .map_err(|error| Error::Invalid(error.to_string()))?;
            Self::session_catalog_rows(&mut conn)
        })
        .await
        .map_err(|_| Error::Closed)?;
        if let Ok(rows) = readonly {
            return Ok(rows);
        }
        self.call(Self::session_catalog_rows).await
    }

    /// Peer discovery for `list_sessions`: every Session in this Session's
    /// project (the checkout its worktrees share) with the signals the tool
    /// reports. One read-only pass answers it — the per-Session snapshots this
    /// replaced counted every message of every peer (240 Sessions took a minute
    /// on the embrix ledger) and ran on the shared work thread, so one listing
    /// stalled every other Session.
    pub async fn peer_sessions(&self, session: &str) -> Result<(String, Vec<Value>), Error> {
        let path = self.path().to_owned();
        let asked = session.to_owned();
        let readonly = {
            let asked = asked.clone();
            tokio::task::spawn_blocking(move || {
                let mut conn = rusqlite::Connection::open_with_flags(
                    &path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )
                .map_err(|error| Error::Invalid(error.to_string()))?;
                conn.busy_timeout(std::time::Duration::from_secs(2))
                    .map_err(|error| Error::Invalid(error.to_string()))?;
                Self::peer_session_rows(&mut conn, &asked)
            })
            .await
            .map_err(|_| Error::Closed)?
        };
        if let Ok(rows) = readonly {
            return Ok(rows);
        }
        self.call(move |conn| Self::peer_session_rows(conn, &asked))
            .await
    }

    /// The rows behind [`peer_sessions`], on whichever connection the caller
    /// opened: one catalog pass plus the indexed per-Session state reads.
    fn peer_session_rows(
        conn: &mut rusqlite::Connection,
        session: &str,
    ) -> Result<(String, Vec<Value>), Error> {
        let tx = conn.transaction()?;
        let root: Option<String> = tx
            .query_row(
                "SELECT root FROM engine_location WHERE session_id=?1",
                [session],
                |row| row.get(0),
            )
            .optional()?;
        let Some(root) = root else {
            return Ok((String::new(), Vec::new()));
        };
        // Discovery spans one project: the checkout every worktree of a
        // repository shares. A Session placed before that identity existed
        // falls back to its placement root, the same rule the runtime used
        // when it read the catalog row by row.
        let project: Option<String> = tx
            .query_row(
                "SELECT project FROM engine_session_project WHERE session_id=?1",
                [session],
                |row| row.get(0),
            )
            .optional()?;
        let project = project
            .filter(|project| !project.is_empty())
            .unwrap_or_else(|| root.clone());
        let running: std::collections::HashSet<String> = {
            let mut statement =
                tx.prepare("SELECT session_id FROM engine_run WHERE state='running'")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<_, _>>()?
        };
        let jobs: std::collections::HashMap<String, i64> = {
            let mut statement = tx.prepare(
                "SELECT session_id,count(*) FROM engine_job WHERE state IN ('queued','running') GROUP BY session_id",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            rows.collect::<Result<_, _>>()?
        };
        struct PeerRow {
            id: String,
            title: Option<String>,
            updated_at_ms: Option<i64>,
            archived_at_ms: Option<i64>,
            location: Option<String>,
            parent: Option<String>,
            project: Option<String>,
        }
        let sessions: Vec<PeerRow> = {
            let mut statement = tx.prepare(
                "SELECT s.id,s.title,s.updated_at_ms,s.archived_at_ms,l.root,g.parent_session_id,p.project \
                 FROM engine_session s \
                 LEFT JOIN engine_location l ON l.session_id=s.id \
                 LEFT JOIN engine_lineage g ON g.session_id=s.id \
                 LEFT JOIN engine_session_project p ON p.session_id=s.id",
            )?;
            let rows = statement.query_map([], |row| {
                Ok(PeerRow {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    updated_at_ms: row.get(2)?,
                    archived_at_ms: row.get(3)?,
                    location: row.get(4)?,
                    parent: row.get(5)?,
                    project: row.get(6)?,
                })
            })?;
            rows.collect::<Result<_, _>>()?
        };
        let mut peers = Vec::new();
        for PeerRow {
            id,
            title,
            updated_at_ms,
            archived_at_ms,
            location,
            parent,
            project: row_project,
        } in sessions
        {
            let row_project = row_project
                .filter(|project| !project.is_empty())
                .or_else(|| location.clone());
            if id == session
                || archived_at_ms.is_some()
                || row_project.as_deref() != Some(project.as_str())
            {
                continue;
            }
            let latest_value = |kind: &str| -> Result<Option<Value>, Error> {
                let data: Option<String> = tx
                    .query_row(
                        "SELECT data FROM engine_event WHERE session_id=?1 \
                         AND kind='session.state.updated' AND json_extract(data,'$.kind')=?2 \
                         ORDER BY seq DESC LIMIT 1",
                        rusqlite::params![id, kind],
                        |row| row.get(0),
                    )
                    .optional()?;
                Ok(data
                    .and_then(|data| serde_json::from_str::<Value>(&data).ok())
                    .and_then(|data| data.get("value").cloned()))
            };
            let todos = latest_value("todos")?;
            let goal = latest_value("goal")?;
            peers.push(json!({
                "id": id,
                "title": title.unwrap_or_default(),
                "parentID": parent,
                "lastActivity": updated_at_ms,
                "location": location,
                "busy": running.contains(&id),
                "todos": todos,
                "goal": goal,
                "backgroundJobs": jobs.get(&id).copied().unwrap_or(0),
            }));
        }
        Ok((project, peers))
    }

    /// The whole Session catalog in one read: identity, lineage, location,
    /// listing metadata, preview and selections. Runs on either a dedicated
    /// read-only connection or the shared work thread, so it touches `conn`
    /// only through the transaction it opens.
    fn session_catalog_rows(conn: &mut rusqlite::Connection) -> Result<Vec<Value>, Error> {
        let tx = conn.transaction()?;
        let ids = {
            let mut statement = tx.prepare("SELECT id FROM engine_session ORDER BY id")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut catalog = Vec::with_capacity(ids.len());
        for session in ids {
            let (title, updated_at_ms, archived_at_ms, pinned_at_ms): (
                String,
                Option<i64>,
                Option<i64>,
                Option<i64>,
            ) = tx.query_row(
                "SELECT title,updated_at_ms,archived_at_ms,pinned_at_ms FROM engine_session \
                 WHERE id=?1",
                [&session],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
            let location: Option<String> = tx
                .query_row(
                    "SELECT root FROM engine_location WHERE session_id=?1",
                    [&session],
                    |row| row.get(0),
                )
                .optional()?;
            let project: Option<String> = tx
                .query_row(
                    "SELECT project FROM engine_session_project WHERE session_id=?1",
                    [&session],
                    |row| row.get(0),
                )
                .optional()?;
            let parent: Option<String> = tx
                .query_row(
                    "SELECT parent_session_id FROM engine_lineage WHERE session_id=?1",
                    [&session],
                    |row| row.get(0),
                )
                .optional()?;
            // The live rows the Session dialog reads as a one-screen agent
            // monitor: is a run still going, how much todo work is left, is
            // the goal still armed. All three are cheap reads on the same
            // transaction as the catalog fold.
            let active_run: Option<String> = tx
                .query_row(
                    "SELECT id FROM engine_run WHERE session_id=?1 AND state='running'",
                    [&session],
                    |row| row.get(0),
                )
                .optional()?;
            let todos_value: Option<String> = tx
                .query_row(
                    "SELECT json_extract(data,'$.value') FROM engine_event \
                     WHERE session_id=?1 AND kind='session.state.updated' \
                       AND json_extract(data,'$.kind')='todos' ORDER BY seq DESC LIMIT 1",
                    [&session],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let todos = todos_value
                .as_deref()
                .and_then(|value| serde_json::from_str::<Value>(value).ok());
            let todos_open = todos
                .as_ref()
                .and_then(|value| value.get("todos"))
                .and_then(Value::as_array)
                .map(|todos| {
                    todos
                        .iter()
                        .filter(|todo| {
                            !matches!(
                                todo["status"].as_str(),
                                Some("completed") | Some("cancelled")
                            )
                        })
                        .count()
                })
                .unwrap_or(0) as u64;
            let goal_value: Option<String> = tx
                .query_row(
                    "SELECT json_extract(data,'$.value') FROM engine_event \
                     WHERE session_id=?1 AND kind='session.state.updated' \
                       AND json_extract(data,'$.kind')='goal' ORDER BY seq DESC LIMIT 1",
                    [&session],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let goal = goal_value
                .as_deref()
                .and_then(|value| serde_json::from_str::<Value>(value).ok());
            let goal_armed = goal
                .as_ref()
                .and_then(|value| value.get("status"))
                .and_then(Value::as_str)
                == Some("active");
            let task = crate::state::observation(todos.as_ref(), goal.as_ref());
            catalog.push(json!({
                "session_id": session,
                "parent_session_id": parent,
                "location": location,
                "project": project,
                "title": title,
                "updated_at_ms": updated_at_ms,
                "archived_at_ms": archived_at_ms,
                "pinned_at_ms": pinned_at_ms,
                "preview": stored_preview(&tx, &session)?,
                "model_selection": crate::session_model::selected(&tx, &session)?,
                "account_selection": crate::session_account::selected_at(&tx, &session, i64::MAX as u64)?,
                "active_run": active_run,
                "todos_open": todos_open,
                "goal_armed": goal_armed,
                "task": task,
            }));
        }
        tx.commit()?;
        Ok(catalog)
    }

    /// Create the Session row if it does not exist.
    pub async fn ensure(&self, session: &str) -> Result<(), Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            conn.execute(
                "INSERT OR IGNORE INTO engine_session(id,next_seq,created_at_ms) VALUES(?1,0,?2)",
                params![session, crate::approval::now_ms() as i64],
            )?;
            Ok(())
        })
        .await
    }

    /// Safe-boundary promotion: all steers first, then one queued item only when
    /// idle. Projection and promotion events share the same transaction.
    /// Set or clear a Session's archive timestamp.
    ///
    /// Archiving is a catalog fact, not an execution one: it touches no message,
    /// run, inbox or approval row, so it is legal while a drain is active and
    /// reversible with `archived: false`. Unlike `rename` it never initializes a
    /// Session, because archiving an identity that was never created would
    /// invent product state.
    pub async fn set_archived(&self, session: &str, archived: bool) -> Result<Value, Error> {
        let (session, archived) = (session.to_owned(), archived);
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)",
                [&session],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(Error::Invalid("Session does not exist".into()));
            }
            let now = now_ms() as i64;
            tx.execute(
                "UPDATE engine_session SET archived_at_ms=?2, updated_at_ms=?3 WHERE id=?1",
                params![session, archived.then_some(now), now],
            )?;
            append(
                &tx,
                &session,
                "session.archived",
                json!({"archived": archived}),
            )?;
            tx.commit()?;
            Ok(json!({"accepted": true, "archived": archived}))
        })
        .await
    }

    /// Set or clear a Session's pin timestamp.
    ///
    /// Like archiving, a pin is a catalog fact: it changes no message, run or
    /// inbox row, so it is legal while a drain is active and reversible with
    /// `pinned: false`. Unlike `rename` it never initializes a Session, because
    /// pinning an identity that was never created would invent product state.
    /// It deliberately leaves `updated_at_ms` alone: a pin is a list preference,
    /// not activity, and a pin must not read as the Session having been used.
    pub async fn set_pinned(&self, session: &str, pinned: bool) -> Result<Value, Error> {
        let (session, pinned) = (session.to_owned(), pinned);
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)",
                [&session],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(Error::Invalid("Session does not exist".into()));
            }
            let now = now_ms() as i64;
            tx.execute(
                "UPDATE engine_session SET pinned_at_ms=?2 WHERE id=?1",
                params![session, pinned.then_some(now)],
            )?;
            append(&tx, &session, "session.pinned", json!({"pinned": pinned}))?;
            tx.commit()?;
            Ok(json!({"accepted": true, "pinned": pinned}))
        })
        .await
    }

    /// Delete every row a Session owns, in foreign-key order.
    ///
    /// There is no tombstone: the conversation, inbox, runs, tools, approvals,
    /// jobs, schedules, placement and event log are all gone, and the identity
    /// can be created again from scratch. Children keep their own rows; only
    /// their lineage edges are dropped, so removing a parent leaves a readable
    /// child instead of failing on the lineage foreign key — the product's rule
    /// is that removing a Session does not delete its forks.
    ///
    /// An unknown Session is reported rather than refused, so a half-finished
    /// removal can be retried after the caller's own cleanup.
    pub async fn remove_session(&self, session: &str) -> Result<Value, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)",
                [&session],
                |row| row.get(0),
            )?;
            if !exists {
                return Ok(json!({"accepted": false, "reason": "unknown"}));
            }
            // Approvals and jobs reference tools; tools and approvals reference
            // runs. Those three go before the run rows they point at.
            for statement in [
                "DELETE FROM engine_transfer_message WHERE import_id IN (SELECT id FROM engine_transfer_import WHERE session_id=?1)",
                "DELETE FROM engine_transfer_snapshot WHERE import_id IN (SELECT id FROM engine_transfer_import WHERE session_id=?1)",                "DELETE FROM engine_transfer_preparation WHERE import_id IN (SELECT id FROM engine_transfer_import WHERE session_id=?1)",
                "DELETE FROM engine_transfer_import WHERE session_id=?1",
                "DELETE FROM engine_approval WHERE session_id=?1",
                "DELETE FROM engine_job WHERE session_id=?1",
                "DELETE FROM engine_tool WHERE run_id IN (SELECT id FROM engine_run WHERE session_id=?1)",
                "DELETE FROM engine_run WHERE session_id=?1",
                "DELETE FROM engine_timing WHERE session_id=?1",
                "DELETE FROM engine_cache_prefix WHERE session_id=?1",
                "DELETE FROM engine_message WHERE session_id=?1",
                "DELETE FROM engine_compaction WHERE session_id=?1",
                "DELETE FROM engine_context WHERE session_id=?1",
                "DELETE FROM engine_input WHERE session_id=?1",
                "DELETE FROM engine_session_project WHERE session_id=?1",
                "DELETE FROM engine_location WHERE session_id=?1",
                "DELETE FROM engine_checkout_lease WHERE session_id=?1",
                "DELETE FROM engine_event WHERE session_id=?1",
                "DELETE FROM engine_lease WHERE session_id=?1",
                "DELETE FROM engine_lineage WHERE parent_session_id=?1",
                "DELETE FROM engine_lineage WHERE session_id=?1",
                "DELETE FROM engine_preview WHERE session_id=?1",
                "DELETE FROM engine_turn_checkpoint WHERE session_id=?1",
                "DELETE FROM engine_session WHERE id=?1",
            ] {
                tx.execute(statement, [&session])?;
            }
            tx.commit()?;
            Ok(json!({"accepted": true}))
        })
        .await
    }

    /// Record an operator request to compact at the next settled boundary.
    ///
    /// The request is durable rather than in-memory because the serialized drain
    /// reads it where the automatic trigger's machinery already lives: a settled
    /// assistant boundary. A retried identical request is idempotent, so it
    /// neither queues a second compaction nor loses the intent; a retry that asks
    /// for a different scope is a conflict rather than a silent replacement.
    pub async fn request_compaction(
        &self,
        session: &str,
        scope: crate::protocol::CompactScope,
    ) -> Result<Value, Error> {
        let scope = normalize_scope(scope)?;
        let session = session.to_owned();
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)",
                [&session],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(Error::Invalid("Session does not exist".into()));
            }
            if let Some(pending) = pending_compaction(&tx, &session)? {
                if pending.through == scope.through && pending.focus == scope.focus {
                    return Ok(json!({"accepted": true, "duplicate": true, "pending": true}));
                }
                return Err(Error::Conflict);
            }
            append(
                &tx,
                &session,
                "compaction.requested",
                json!({
                    "requested_at_ms": now_ms(),
                    "through": scope.through,
                    "focus": scope.focus,
                }),
            )?;
            tx.commit()?;
            Ok(json!({"accepted": true, "duplicate": false, "pending": true}))
        })
        .await
    }

    /// The operator request no attempt has answered yet.
    pub async fn pending_compaction_request(
        &self,
        session: &str,
    ) -> Result<Option<PendingCompaction>, Error> {
        let session = session.to_owned();
        self.call(move |conn| pending_compaction(conn, &session))
            .await
    }

    /// Close a compaction request. One attempt answers it either way, so a
    /// summarizer the provider keeps refusing cannot pin the Session forever and
    /// a second request is what asks for another try.
    pub async fn settle_compaction_request(
        &self,
        session: &str,
        request_seq: u64,
        compacted: bool,
    ) -> Result<Option<Event>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            if pending_compaction(&tx, &session)?.map(|pending| pending.seq) != Some(request_seq) {
                return Ok(None);
            }
            let event = append(
                &tx,
                &session,
                "compaction.settled",
                json!({"request_seq": request_seq, "compacted": compacted}),
            )?;
            tx.commit()?;
            Ok(Some(event))
        })
        .await
    }

    pub async fn promote(&self, session: &str, idle: bool) -> Result<Vec<Event>, Error> {
        self.promote_inner(session, idle, None).await
    }

    /// `promote` under a Session claim: only the current owner may turn admitted
    /// input into a visible user message.
    pub async fn promote_fenced(
        &self,
        session: &str,
        idle: bool,
        lease: &SessionLease,
    ) -> Result<Vec<Event>, Error> {
        self.promote_inner(session, idle, Some(lease.clone())).await
    }

    async fn promote_inner(
        &self,
        session: &str,
        idle: bool,
        lease: Option<SessionLease>,
    ) -> Result<Vec<Event>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            if let Some(lease) = &lease {
                require_lease(&tx, &session, lease)?;
            }
            let events = promote_tx(&tx, &session, idle)?;
            tx.commit()?;
            Ok(events)
        })
        .await
    }

    pub async fn create_job(
        &self,
        session: &str,
        run: &str,
        call: &str,
        input: Value,
    ) -> Result<Value, Error> {
        self.create_job_for(session, run, call, input, "start_job")
            .await
    }

    /// Job admission bound to the dispatched intent of an arbitrary tool name
    /// (`start_job` for background tasks, `monitor` for command watches).
    pub async fn create_job_for(
        &self,
        session: &str,
        run: &str,
        call: &str,
        input: Value,
        tool_name: &str,
    ) -> Result<Value, Error> {
        let (session, run, call) = (session.to_owned(), run.to_owned(), call.to_owned());
        let tool_name = tool_name.to_owned();
        self.call(move |conn| {
            let tx=write_tx(conn)?;let request=format!("{run}/{call}");
            let existing:Option<(String,String,String)>=tx.query_row("SELECT id,state,input FROM engine_job WHERE request_key=?1 AND session_id=?2",params![request,session],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
            if let Some((id,state,original))=existing {if serde_json::from_str::<Value>(&original)?!=input{return Err(Error::Conflict);}return Ok(json!({"job_id":id,"state":state,"duplicate":true}));}
            let original:Option<String>=tx.query_row("SELECT t.input FROM engine_tool t JOIN engine_run r ON r.id=t.run_id WHERE t.id=?1 AND t.name=?2 AND t.state='dispatched' AND r.session_id=?3 AND r.state='running'",params![request,tool_name,session],|r|r.get(0)).optional()?;
            let original=original.ok_or_else(||Error::Invalid("job admission requires its dispatched tool intent".into()))?;
            if serde_json::from_str::<Value>(&original)?["input"]!=input{return Err(Error::Conflict);}
            let id=uuid::Uuid::new_v4().to_string();tx.execute("INSERT INTO engine_job(id,session_id,request_key,state,input) VALUES(?1,?2,?3,'queued',?4)",params![id,session,request,serde_json::to_string(&input)?])?;
            append(&tx,&session,"job.admitted",json!({"job_id":id,"request_key":request}))?;tx.commit()?;Ok(json!({"job_id":id,"state":"queued","duplicate":false}))
        }).await
    }

    pub async fn job(&self, session: &str, id: &str) -> Result<Option<Value>, Error> {
        let (session, id) = (session.to_owned(), id.to_owned());
        self.call(move |conn| {
            let row:Option<(String,Option<String>)>=conn.query_row("SELECT state,result FROM engine_job WHERE id=?1 AND session_id=?2",params![id,session],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            row.map(|(state,result)|Ok(json!({"job_id":id,"state":state,"result":result.map(|v|serde_json::from_str::<Value>(&v)).transpose()?}))).transpose()
        }).await
    }

    /// The jobs this Session owns, newest first.
    ///
    /// Each row carries the owner, the command that started it and the tail of
    /// whatever it has produced. `{job_id, state}` alone could not answer the
    /// question the list exists for — *which* of my commands is still running,
    /// and what is it saying — so the operator had to open each one.
    pub async fn jobs(&self, session: &str) -> Result<Vec<Value>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let mut stmt = conn.prepare(
                // A running job's clock starts at the `job.started` event it
                // wrote: the row has no start column, a queued job has no
                // start yet, and a row recovered after a restart keeps the
                // time it really began at. The estimate is only ever what the
                // caller declared when it admitted the job, so it rides the
                // stored input rather than becoming a column of its own.
                "SELECT j.id,j.state,j.input,j.result,(SELECT e.recorded_at_ms FROM engine_event e WHERE e.session_id=j.session_id AND e.kind='job.started' AND json_extract(e.data,'$.job_id')=j.id ORDER BY e.seq LIMIT 1) FROM engine_job j WHERE j.session_id=?1 ORDER BY j.rowid DESC LIMIT 100",
            )?;
            let rows = stmt.query_map([session.as_str()], |r| {
                let id: String = r.get(0)?;
                let state: String = r.get(1)?;
                let input = serde_json::from_str::<Value>(&r.get::<_, String>(2)?)
                    .unwrap_or(Value::Null);
                let result: Option<String> = r.get(3)?;
                let started_at_ms: Option<i64> = r.get(4)?;
                let command = input["argv"]
                    .as_array()
                    .map(|argv| {
                        argv.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .or_else(|| input["command"].as_str().map(str::to_string))
                    .unwrap_or_default();
                // Only the tail: the point is "is it saying something", not the
                // whole log, which is what `job` returns.
                let output = result
                    .as_deref()
                    .and_then(|text| serde_json::from_str::<Value>(text).ok())
                    .and_then(|value| {
                        value["stdout"]
                            .as_str()
                            .or_else(|| value["result"]["stdout"].as_str())
                            .map(|stdout| tail(stdout, 200))
                    })
                    .unwrap_or_default();
                Ok(json!({
                    "job_id": id,
                    "session_id": session,
                    "state": state,
                    "command": command,
                    "output": output,
                    "started_at_ms": started_at_ms.map(|at| at as u64),
                    "eta_ms": input["eta_ms"].as_u64(),
                    // The hard bound, unlike the estimate above: a client can
                    // tell a live job from a row whose task is gone (the
                    // engine kills a job at this deadline).
                    "timeout_ms": input["timeout_ms"].as_u64(),
                }))
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .await
    }

    pub async fn start_job(&self, session: &str, id: &str) -> Result<Event, Error> {
        let (session, id) = (session.to_owned(), id.to_owned());
        self.call(move |conn| {
            let tx=write_tx(conn)?;if tx.execute("UPDATE engine_job SET state='running' WHERE id=?1 AND session_id=?2 AND state='queued'",params![id,session])?!=1{return Err(Error::Invalid("job is not queued".into()));}
            let event=append(&tx,&session,"job.started",json!({"job_id":id}))?;tx.commit()?;Ok(event)
        }).await
    }

    /// Tell a delegating Session that a background child failed.
    ///
    /// A completed child stays silent on purpose: AGT-06 measured that a settled
    /// background task admits no input, and its answer is read on demand through
    /// `task_result`. A **failed** child is the opposite case — nothing will ever
    /// arrive to read, and an orchestration that only polls looks stalled. The
    /// notice mirrors the one a finished background job admits, so one shape
    /// covers both kinds of background work.
    pub async fn admit_subagent_failure(
        &self,
        parent: &str,
        child: &str,
        error: &str,
    ) -> Result<Option<Admission>, Error> {
        let parent = parent.to_owned();
        let child = child.to_owned();
        let mut text = error.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.chars().count() > 512 {
            text = text.chars().take(512).collect::<String>() + "…";
        }
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let admission = admit_input(
                &tx,
                &Input {
                    agent_references: Default::default(),
                    command: None,
                    session_id: parent,
                    input_id: format!("subagent:{child}:failed"),
                    prompt: format!(
                        "Background task {child} failed: {text} Read its stored result with task_result; it does not resume on its own."
                    ),
                    delivery: Delivery::Steer,
                },
                None,
                &[],
            )?;
            tx.commit()?;
            Ok(Some(admission))
        })
        .await
    }

    pub async fn finish_job(
        &self,
        session: &str,
        id: &str,
        state: &str,
        result: Value,
    ) -> Result<Admission, Error> {
        let (session, id, state) = (session.to_owned(), id.to_owned(), state.to_owned());
        if !["completed", "failed", "cancelled", "interrupted", "unknown"].contains(&state.as_str())
        {
            return Err(Error::Invalid("invalid terminal job state".into()));
        }
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let admission = finish_job_tx(
                &tx,
                &session,
                &id,
                &state,
                serde_json::to_string(&result)?,
                true,
            )?
            .expect("admit=true yields an admission");
            tx.commit()?;
            Ok(admission)
        })
        .await
    }

    /// Terminal job settle without waking the Session. Callers that deliver
    /// their own durable notice (monitors) or whose outcome the model already
    /// knows (an explicit cancel_job result) finish quietly.
    pub async fn finish_job_quiet(
        &self,
        session: &str,
        id: &str,
        state: &str,
        result: Value,
    ) -> Result<(), Error> {
        let (session, id, state) = (session.to_owned(), id.to_owned(), state.to_owned());
        if !["completed", "failed", "cancelled", "interrupted", "unknown"].contains(&state.as_str())
        {
            return Err(Error::Invalid("invalid terminal job state".into()));
        }
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            finish_job_tx(
                &tx,
                &session,
                &id,
                &state,
                serde_json::to_string(&result)?,
                false,
            )?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn recover_jobs(&self) -> Result<(), Error> {
        self.recover_jobs_inner(false).await
    }

    /// Startup reconciliation: leave jobs alone while another runtime still
    /// holds a live lease on their Session.
    pub async fn recover_jobs_unowned(&self) -> Result<(), Error> {
        self.recover_jobs_inner(true).await
    }

    async fn recover_jobs_inner(&self, honor_leases: bool) -> Result<(), Error> {
        self.call(move |conn| {
            let tx=write_tx(conn)?;
            let jobs:Vec<(String,String,String)>={
                let mut stmt=tx.prepare("SELECT j.id,j.session_id,j.state,l.last_ms,l.interval_ms,l.owner_pid FROM engine_job j LEFT JOIN engine_lease l ON l.session_id=j.session_id WHERE j.state IN ('queued','running')")?;
                let rows=stmt.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,Option<i64>>(3)?,r.get::<_,Option<i64>>(4)?,r.get::<_,Option<u32>>(5)?)))?;
                rows.collect::<Result<Vec<_>,_>>()?.into_iter()
                    // A lease held by *this* process does not vouch for the
                    // job: a Runtime created now owns no task that an earlier
                    // one in the same process started. Honouring our own pid
                    // left those jobs `running` forever after an in-process
                    // engine restart, which paused the Session with no job to
                    // wait for and no way out. Same rule as Session recovery:
                    // reclaim unless a *different* live process holds it.
                    .filter(|(_,_,_,last,interval,pid)| {
                        !honor_leases
                            || *pid == Some(std::process::id())
                            || !last.is_some_and(|last| lease_live(last, interval.unwrap_or(1), *pid))
                    })
                    .map(|(id,session,state,_,_,_)|(id,session,state))
                    .collect()
            };
            for (id,session,state) in jobs {
                let terminal=if state=="queued"{"interrupted"}else{"unknown"};let result=json!({"error":"runtime ownership lost; no automatic replay"});
                tx.execute("UPDATE engine_job SET state=?2,result=?3 WHERE id=?1",params![id,terminal,serde_json::to_string(&result)?])?;
                append(&tx,&session,"job.finished",json!({"job_id":id,"state":terminal,"recovered":true}))?;
            }
            tx.commit()?;Ok(())
        }).await
    }

    /// Persist exactly what the provider will observe, independent of mutable
    /// files. Identical baseline/sources reuse the current epoch and cache body.
    pub async fn select_context(&self, session: &str, bundle: ContextBundle) -> Result<u64, Error> {
        self.select_context_inner(session, bundle, None).await
    }

    /// `select_context` under a Session claim: a superseded writer cannot move
    /// the Session to a new context epoch.
    pub async fn select_context_fenced(
        &self,
        session: &str,
        bundle: ContextBundle,
        lease: &SessionLease,
    ) -> Result<u64, Error> {
        self.select_context_inner(session, bundle, Some(lease.clone()))
            .await
    }

    async fn select_context_inner(
        &self,
        session: &str,
        bundle: ContextBundle,
        lease: Option<SessionLease>,
    ) -> Result<u64, Error> {
        // The serialized-sources cap is the real guard: it bounds the
        // context.changed event and the engine_context row. A separate entry
        // count would only duplicate that protection and break rich projects
        // (instructions + skills + references) that legitimately exceed 16.
        let sources_bytes = serde_json::to_vec(&bundle.sources)?.len();
        if bundle.system.len() > 65536 || sources_bytes > 65536 {
            return Err(Error::Invalid(format!(
                "invalid context bundle: system {} bytes, serialized sources {} bytes (caps: 65536/65536)",
                bundle.system.len(),
                sources_bytes
            )));
        }
        let digest = context_digest(&bundle.system, &bundle.sources)?;
        if digest != bundle.fingerprint {
            return Err(Error::Invalid(format!(
                "invalid context bundle: fingerprint mismatch (expected {digest}, got {})",
                bundle.fingerprint
            )));
        }
        let session = session.to_owned();
        self.call(move |conn| {
            let tx=write_tx(conn)?;
            if let Some(lease) = &lease { require_lease(&tx, &session, lease)?; }
            let previous:Option<(u64,String)>=tx.query_row("SELECT epoch,fingerprint FROM engine_context WHERE session_id=?1 ORDER BY epoch DESC LIMIT 1",[&session],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            if let Some((epoch,fingerprint))=&previous {if fingerprint==&bundle.fingerprint{return Ok(*epoch);}}
            let epoch=previous.map(|(epoch,_)|epoch+1).unwrap_or(1);
            let event=append(&tx,&session,"context.changed",json!({"epoch":epoch,"fingerprint":bundle.fingerprint,"sources":bundle.sources}))?;
            tx.execute("INSERT INTO engine_context(session_id,epoch,fingerprint,system,sources,selected_seq) VALUES(?1,?2,?3,?4,?5,?6)",params![session,epoch,bundle.fingerprint,bundle.system,serde_json::to_string(&bundle.sources)?,event.seq])?;
            tx.commit()?;Ok(epoch)
        }).await
    }

    pub async fn context(&self, session: &str, epoch: Option<u64>) -> Result<Option<Value>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let row:Option<(u64,String,String,String,u64)>=conn.query_row("SELECT epoch,fingerprint,system,sources,selected_seq FROM engine_context WHERE session_id=?1 AND (?2 IS NULL OR epoch=?2) ORDER BY epoch DESC LIMIT 1",params![session,epoch],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional()?;
            row.map(|(epoch,fingerprint,system,sources,seq)|Ok(json!({"epoch":epoch,"fingerprint":fingerprint,"system":system,"sources":serde_json::from_str::<Value>(&sources)?,"selected_seq":seq}))).transpose()
        }).await
    }

    /// Read discovery follows committed tool results, even if the process died
    /// before selecting the next provider context. The lifecycle cursor advances
    /// independently of context epochs, which are reused when nothing changed.
    pub async fn instruction_reads(
        &self,
        session: &str,
        location: &str,
    ) -> Result<(Vec<Value>, Vec<String>), Error> {
        let (session, location) = (session.to_owned(), location.to_owned());
        self.call(move |conn| {
            let tx = conn.transaction()?;
            let previous: Option<(u64, String)> = tx.query_row(
                "SELECT seq,data FROM engine_event WHERE session_id=?1 AND kind='instructions_loaded' ORDER BY seq DESC LIMIT 1",
                [&session], |row| Ok((row.get(0)?, row.get(1)?)),
            ).optional()?;
            let after = previous.as_ref().map(|row| row.0).unwrap_or(0);
            let sources = match previous {
                Some((_, data)) => serde_json::from_str::<Value>(&data)?
                    .as_object().filter(|data| data.get("location").is_some_and(|value| value == &location))
                    .and_then(|data| data.get("sources")).and_then(Value::as_array).cloned().unwrap_or_default(),
                None => {
                    // Forks inherit the context selected at their checkpoint,
                    // before they have emitted their first lifecycle cursor.
                    let sources: Option<String> = tx.query_row("SELECT sources FROM engine_context WHERE session_id=?1 ORDER BY epoch DESC LIMIT 1", [&session], |row| row.get(0)).optional()?;
                    sources.map(|sources| serde_json::from_str::<Vec<Value>>(&sources)).transpose()?.unwrap_or_default()
                }
            };
            let mut statement = tx.prepare(
                "SELECT json_extract(data,'$.read.path') FROM engine_event WHERE session_id=?1 AND seq>?2 AND kind='tool.completed' AND json_extract(data,'$.is_error')=0 AND json_extract(data,'$.read.location')=?3 ORDER BY seq",
            )?;
            let paths = statement.query_map(params![session, after, location], |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            Ok((sources, paths))
        }).await
    }

    /// One read transaction captures a replay cursor and its projections. This
    /// is a bounded resync view, not an unbounded transcript dump.
    pub async fn snapshot(&self, session: &str) -> Result<Value, Error> {
        self.snapshot_with_metadata(session, false).await
    }

    /// Catalog and peer readers never need to project or serialize transcripts.
    pub async fn snapshot_with_metadata(
        &self,
        session: &str,
        metadata_only: bool,
    ) -> Result<Value, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let tx=conn.transaction()?;
            let cursor:u64=tx.query_row("SELECT next_seq FROM engine_session WHERE id=?1",[&session],|r|r.get(0)).optional()?.ok_or_else(||Error::Invalid("Session does not exist".into()))?;
            let location:Option<String>=tx.query_row("SELECT root FROM engine_location WHERE session_id=?1",[&session],|r|r.get(0)).optional()?;
            let project:Option<String>=tx.query_row("SELECT project FROM engine_session_project WHERE session_id=?1",[&session],|r|r.get(0)).optional()?;
            let messages=if metadata_only { Vec::new() } else { projected(&tx,&session,cursor,true)? };
            // The projection's own size. A client compares it with the messages
            // it received to tell a complete snapshot from one an older engine
            // cut at its SQL limit; without it a long Session has to be guessed
            // at from the journal.
            let message_count:u64=tx.query_row("SELECT count(*) FROM engine_message m WHERE m.session_id=?1 AND m.reverted=0 AND NOT EXISTS(SELECT 1 FROM engine_transfer_message t JOIN engine_transfer_import i ON i.id=t.import_id WHERE i.session_id=m.session_id AND t.seq=m.seq)",[&session],|row|row.get(0))?;
            // Soft-reverted rows stay in the ledger; the count is the only
            // durable signal a client has that `unrevert` would restore
            // something, so a redo affordance never has to guess.
            let reverted_count:u64=tx.query_row("SELECT count(*) FROM engine_message WHERE session_id=?1 AND reverted=1",[&session],|row|row.get(0))?;
            let has_messages=message_count>0;
            // Context readers need the cut and summary from the same transaction
            // as the visible messages. A second selected-history read could race
            // a compaction/revert and produce a mixed-generation transcript.
            let selection:Option<(u64,String,u64,Option<u64>)>=tx.query_row(
                "SELECT c.through_seq,c.summary,c.created_seq,e.recorded_at_ms FROM engine_compaction c JOIN engine_event e ON e.session_id=c.session_id AND e.seq=c.created_seq WHERE c.session_id=?1 ORDER BY c.created_seq DESC LIMIT 1",
                [&session],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
            ).optional()?;
            let selection=selection.map(|(through,summary,seq,time)|json!({"through_seq":through,"summary":summary,"seq":seq,"recorded_at_ms":time}));
            let parent:Option<String>=tx.query_row("SELECT parent_session_id FROM engine_lineage WHERE session_id=?1",[&session],|row|row.get(0)).optional()?;
            let active:Option<String>=tx.query_row("SELECT id FROM engine_run WHERE session_id=?1 AND state='running'",[&session],|r|r.get(0)).optional()?;
            let pending={
                let mut stmt=tx.prepare("SELECT id,delivery,admitted_seq,substr(prompt,1,200),length(prompt)>200 FROM engine_input WHERE session_id=?1 AND state='pending' ORDER BY admitted_seq LIMIT 1001")?;
                let rows=stmt.query_map([&session],|r|Ok(json!({"input_id":r.get::<_,String>(0)?,"delivery":r.get::<_,String>(1)?,"admitted_seq":r.get::<_,u64>(2)?,"preview":r.get::<_,String>(3)?,"truncated":r.get::<_,bool>(4)?})))?;
                rows.collect::<Result<Vec<_>,_>>()?
            };
            if pending.len()>1000{return Err(Error::Invalid("snapshot pending limit; inspect inbox separately".into()));}
            let approvals={
                let mut stmt=tx.prepare("SELECT binding FROM engine_approval WHERE session_id=?1 AND state='pending'")?;
                let rows=stmt.query_map([&session],|r|r.get::<_,String>(0))?;
                rows.map(|r|Ok(serde_json::from_str::<Value>(&r?)?)).collect::<Result<Vec<_>,Error>>()?
            };
            let context:Option<(u64,String,String)>=tx.query_row("SELECT epoch,fingerprint,sources FROM engine_context WHERE session_id=?1 ORDER BY epoch DESC LIMIT 1",[&session],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
            let context=context.map(|(epoch,fingerprint,sources)|Ok::<_,Error>(json!({"epoch":epoch,"fingerprint":fingerprint,"sources":serde_json::from_str::<Value>(&sources)?}))).transpose()?;
            let state=crate::state::projection(&tx,&session,cursor)?;
            let questions=crate::question::pending(&tx,&session)?;
            let wakeups=crate::wakeup::pending(&tx,&session)?;
            let crons=crate::cron::pending(&tx,&session)?;
            let model_selection=crate::session_model::selected(&tx,&session)?;
            let account_selection=crate::session_account::selected_at(&tx,&session,i64::MAX as u64)?;
            let agent=crate::session_agent::selected(&tx,&session)?.map(|(agent,hash)|json!({"name":agent.name,"semantics":agent.semantics,"agent_hash":hash}));
            let mode:String=tx.query_row("SELECT mode FROM engine_session WHERE id=?1",[&session],|r|r.get(0)).optional()?.unwrap_or_else(||"build".into());
            let (title,tag,created_at_ms,updated_at_ms,archived_at_ms,pinned_at_ms):(String,String,Option<i64>,Option<i64>,Option<i64>,Option<i64>)=tx.query_row(
                "SELECT title,tag,created_at_ms,updated_at_ms,archived_at_ms,pinned_at_ms FROM engine_session WHERE id=?1",
                [&session],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)),
            )?;
            let preview=if metadata_only { stored_preview(&tx,&session)? } else { None };
            let staged_revert:Option<(i64,String,String)>=tx.query_row("SELECT boundary_seq,snapshot_id,scope FROM engine_staged_revert WHERE session_id=?1",[&session],|r|Ok((r.get(0)?,crate::snapshot::id_text(r.get(1)?)?,r.get(2)?))).optional()?;
            let staged_revert=staged_revert.map(|(boundary_seq,snapshot_id,scope)|json!({"boundary_seq":boundary_seq,"snapshot_id":snapshot_id,"scope":scope}));
            let event_base:u64=tx.query_row("SELECT CASE WHEN json_extract(bundle,'$.source.engine')='rust' THEN COALESCE(json_extract(bundle,'$.source.sequence'),0) ELSE 0 END FROM engine_transfer_import WHERE session_id=?1",[&session],|row|row.get(0)).optional()?.unwrap_or(0);
            let transfer_import:Option<String>=tx.query_row("SELECT id FROM engine_transfer_import WHERE session_id=?1",[&session],|row|row.get(0)).optional()?;
            let mut snapshot=json!({"event_base":event_base,"transfer_import":transfer_import,"session_id":session,"parent_session_id":parent,"cursor":cursor,"message_count":message_count,"reverted_count":reverted_count,"location":location,"project":project,"mode":mode,"title":title,"tag":tag,"created_at_ms":created_at_ms,"updated_at_ms":updated_at_ms,"archived_at_ms":archived_at_ms,"pinned_at_ms":pinned_at_ms,"preview":preview,"messages":messages,"selection":selection,"pending":pending,"active_run":active,"approvals":approvals,"context":context,"state":state,"questions":questions,"wakeups":wakeups,"crons":crons,"model_selection":model_selection,"account_selection":account_selection,"agent":agent,"staged_revert":staged_revert});
            if metadata_only {
                snapshot.as_object_mut().unwrap().remove("messages");
            }
            snapshot["has_messages"]=json!(has_messages);
            // A snapshot carries the whole Session (messages + selection + state);
            // a 1M-token Session serializes to roughly 4-6 MB, so this bound
            // only stops runaway payloads.
            if serde_json::to_vec(&snapshot)?.len()>64*1024*1024{return Err(Error::Invalid("snapshot exceeds runaway limit".into()));}
            tx.commit()?;Ok(snapshot)
        }).await
    }

    /// Fork only a closed message prefix, never executions, pending inbox,
    /// permissions, side effects or filesystem state. Target ID reconciles an
    /// exact retry even when the parent has advanced after the first commit.
    pub async fn lineage_parent(&self, session: &str) -> Result<Option<String>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT parent_session_id FROM engine_lineage WHERE session_id=?1",
                    [&session],
                    |row| row.get(0),
                )
                .optional()?)
        })
        .await
    }

    /// The boundary a Session was forked at, when it is a fork at all. An exact
    /// retry of a delegation reconciles against it: the parent may have
    /// committed more history since the child was created, and forking again at
    /// a newer boundary would read as a conflicting request for the same child.
    pub async fn lineage_point(&self, session: &str) -> Result<Option<u64>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT message_seq FROM engine_lineage WHERE session_id=?1",
                    [&session],
                    |row| row.get(0),
                )
                .optional()?)
        })
        .await
    }

    /// The newest boundary of a Session's history that is closed on its own:
    /// the last message before which every tool call has its result. An
    /// exploration branch copies that prefix, so its context is the mainline's
    /// without the work that is still in flight, and a Session that committed
    /// nothing closed yet has 0 — the empty branch a plain delegation starts
    /// from.
    pub async fn fork_point(&self, session: &str) -> Result<u64, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let tx = conn.transaction()?;
            let watermark: u64 = tx
                .query_row(
                    "SELECT next_seq FROM engine_session WHERE id=?1",
                    [&session],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| Error::Invalid("Session does not exist".into()))?;
            let mut pending = std::collections::HashSet::new();
            let mut settled = std::collections::HashSet::new();
            let point = projected(&tx, &session, watermark, false)?
                .iter()
                .try_fold(0u64, |point, message| -> Result<u64, Error> {
                    track_tools(&mut pending, &mut settled, &message["content"])?;
                    Ok(match (pending.is_empty(), message["seq"].as_u64()) {
                        (true, Some(seq)) => seq,
                        _ => point,
                    })
                })?;
            Ok(point)
        })
        .await
    }

    /// A fork may propose only a completed parent prefix at its own cursor.
    /// The provider checks exact wire parameters/history before using the hint.
    /// Proofs live in a side table: the replay-pinned journal never carries them.
    pub(crate) async fn cache_affinity(
        &self,
        session: &str,
    ) -> Result<Option<crate::cache_affinity::Proof>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let row: Option<(String, String, String, String, i64)> = conn.query_row(
                "SELECT p.affinity_session,p.route_hash,p.parameters_hash,p.history_hash,p.message_count FROM engine_cache_prefix p JOIN engine_lineage l ON l.parent_session_id=p.session_id WHERE l.session_id=?1 AND p.session_seq<=l.message_seq",
                [&session], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?)),
            ).optional()?;
            Ok(row.map(|(affinity_session,route_hash,parameters_hash,history_hash,message_count)|crate::cache_affinity::Proof{affinity_session,route_hash,parameters_hash,history_hash,message_count:usize::try_from(message_count).unwrap_or(0)}))
        }).await
    }

    /// Wall-clock-free side-table write. Losing it only loses an optimization.
    pub(crate) async fn record_cache_prefix(
        &self,
        session: &str,
        proof: crate::cache_affinity::Proof,
    ) {
        let session = session.to_owned();
        let _ = self.call(move |conn| {
            conn.execute(
                "INSERT INTO engine_cache_prefix(session_id,affinity_session,route_hash,parameters_hash,history_hash,message_count,session_seq) VALUES(?1,?2,?3,?4,?5,?6,(SELECT COALESCE(MAX(seq),0) FROM engine_message WHERE session_id=?1))
                 ON CONFLICT(session_id) DO UPDATE SET affinity_session=excluded.affinity_session,route_hash=excluded.route_hash,parameters_hash=excluded.parameters_hash,history_hash=excluded.history_hash,message_count=excluded.message_count,session_seq=excluded.session_seq",
                params![session,proof.affinity_session,proof.route_hash,proof.parameters_hash,proof.history_hash,proof.message_count as i64],
            )?;
            Ok(())
        }).await;
    }

    /// Record the delegation edge: `child` is a delegated worker of `parent`.
    /// Idempotent on an existing edge; both sessions must already exist. The
    /// parent's current message cursor is stored as the boundary the delegation
    /// started from, matching the fork convention.
    pub async fn record_lineage(&self, parent: &str, child: &str) -> Result<(), Error> {
        let (parent, child) = (parent.to_owned(), child.to_owned());
        self.call(move |conn| {
            let parent_exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)",
                [&parent],
                |row| row.get(0),
            )?;
            if !parent_exists {
                return Err(Error::Invalid("parent Session does not exist".into()));
            }
            let child_exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)",
                [&child],
                |row| row.get(0),
            )?;
            if !child_exists {
                return Err(Error::Invalid("child Session does not exist".into()));
            }
            let existing: Option<String> = conn
                .query_row(
                    "SELECT parent_session_id FROM engine_lineage WHERE session_id=?1",
                    [&child],
                    |row| row.get(0),
                )
                .optional()?;
            if existing.is_some() {
                return Ok(());
            }
            let seq: u64 = conn.query_row(
                "SELECT COALESCE(MAX(seq),0) FROM engine_message WHERE session_id=?1",
                [&parent],
                |row| row.get(0),
            )?;
            conn.execute(
                "INSERT INTO engine_lineage(session_id,parent_session_id,message_seq) VALUES(?1,?2,?3)",
                rusqlite::params![child, parent, seq],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn fork(
        &self,
        parent: &str,
        target: &str,
        message_seq: Option<u64>,
    ) -> Result<Value, Error> {
        if target.is_empty() || target.len() > 256 || parent == target {
            return Err(Error::Invalid("invalid fork target".into()));
        }
        let (parent, target) = (parent.to_owned(), target.to_owned());
        self.call(move |conn| {
            let tx=write_tx(conn)?;
            let existing:Option<(String,u64)>=tx.query_row("SELECT parent_session_id,message_seq FROM engine_lineage WHERE session_id=?1",[&target],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            if let Some((source,seq))=existing {
                if source!=parent||message_seq.is_some_and(|requested|requested!=seq){return Err(Error::Conflict);}
                return Ok(json!({"session_id":target,"parent_session_id":parent,"message_seq":seq,"duplicate":true}));
            }
            if tx.query_row("SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)",[&target],|r|r.get::<_,bool>(0))? {return Err(Error::Conflict);}
            let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)",[&parent],|r|r.get(0))?;
            if !exists{return Err(Error::Invalid("parent Session does not exist".into()));}
            if message_seq.is_none()&&tx.query_row("SELECT EXISTS(SELECT 1 FROM engine_run WHERE session_id=?1 AND state='running')",[&parent],|r|r.get::<_,bool>(0))? {return Err(Error::Invalid("active parent requires an explicit closed message boundary".into()));}
            let seq=match message_seq {Some(seq)=>seq,None=>tx.query_row("SELECT COALESCE(MAX(seq),0) FROM engine_message WHERE session_id=?1",[&parent],|r|r.get(0))?};
            if seq!=0&&!tx.query_row("SELECT EXISTS(SELECT 1 FROM engine_message WHERE session_id=?1 AND seq=?2) OR EXISTS(SELECT 1 FROM engine_event WHERE session_id=?1 AND seq=?2 AND kind IN ('command.completed','command.failed'))",params![parent,seq],|r|r.get::<_,bool>(0))? {return Err(Error::Invalid("fork cursor must be a committed message or settled command boundary".into()));}
            let source_watermark=if message_seq.is_none(){tx.query_row("SELECT next_seq FROM engine_session WHERE id=?1",[&parent],|r|r.get::<_,u64>(0))?}else{seq};
            let messages=projected(&tx,&parent,seq,false)?;
            closed_prefix(&messages)?;
            // A fork must not escape the parent's read-only collaboration mode.
            let mode:String=tx.query_row("SELECT mode FROM engine_session WHERE id=?1",[&parent],|row|row.get(0))?;
            tx.execute(
                "INSERT INTO engine_session(id,created_at_ms,mode) VALUES(?1,?2,?3)",
                params![target, crate::approval::now_ms() as i64, mode],
            )?;
            tx.execute("INSERT INTO engine_lineage(session_id,parent_session_id,message_seq) VALUES(?1,?2,?3)",params![target,parent,seq])?;
            tx.execute("INSERT INTO engine_location SELECT ?1,root FROM engine_location WHERE session_id=?2",params![target,parent])?;
            tx.execute("INSERT INTO engine_session_project SELECT ?1,project FROM engine_session_project WHERE session_id=?2",params![target,parent])?;
            append(&tx,&target,"session.forked",json!({"parent_session_id":parent,"message_seq":seq}))?;
            let mut message_map=std::collections::HashMap::new();
            for message in messages {
                let source_data:Value=serde_json::from_str(&tx.query_row("SELECT data FROM engine_event WHERE session_id=?1 AND seq=?2",params![parent,message["seq"].as_u64()],|row|row.get::<_,String>(0))?)?;
                let mut copied=match crate::session_shell::copy_history(&tx,&parent,&target,&message)? {
                    Some(event)=>event,
                    None=>project_message_at(&tx,&target,message["role"].as_str().ok_or_else(||Error::Invalid("projected role".into()))?,message["content"].clone(),message["checkpoint"].as_str(),None,message["recorded_at_ms"].as_u64())?,
                };
                let synthetic:Option<String>=tx.query_row("SELECT data FROM engine_event WHERE session_id=?1 AND seq=?2 AND kind='message.synthetic'",params![parent,message["seq"].as_u64()],|row|row.get(0)).optional()?;
                if let Some(data)=&synthetic {
                    let mut data:Value=serde_json::from_str(data)?;
                    data["input_id"]=json!(format!("msg_{target}_{}",copied.seq));
                    data["inherited"]=json!(true);
                    tx.execute("UPDATE engine_event SET kind='message.synthetic',data=?3 WHERE session_id=?1 AND seq=?2",params![target,copied.seq,serde_json::to_string(&data)?])?;
                }
                if message["role"] == "user" && synthetic.is_none() && copied.kind!="shell.ended" && !message["content"].as_array().is_some_and(|parts|parts.iter().any(|part|part["type"]=="tool_result")) {
                    let source = message["seq"].as_u64().ok_or_else(||Error::Invalid("projected message seq".into()))?;
                    let original:Option<(String,String,Option<String>)>=tx.query_row(
                        "SELECT prompt,delivery,attachments FROM engine_input WHERE session_id=?1 AND id=COALESCE((SELECT json_extract(data,'$.input_id') FROM engine_event WHERE session_id=?1 AND seq=?2 AND kind='input.promoted'),(SELECT id FROM engine_input WHERE session_id=?1 AND admitted_seq=?2 AND state='promoted'))",
                        params![parent,source],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
                    ).optional()?;
                    let (prompt,delivery,attachments) = original.unwrap_or_else(|| {
                        let text=message["content"].as_array().into_iter().flatten().filter(|part|part["type"]=="text").filter_map(|part|part["text"].as_str()).collect::<Vec<_>>().join("");
                        (text,"steer".to_owned(),None)
                    });
                    let input_id=format!("msg_{target}_{}",copied.seq);
                    // Historical copies are promoted, never executable inbox
                    // inputs. Retrying the public copied ID must reconcile it,
                    // not admit the same visible prompt for a second execution.
                    tx.execute("INSERT INTO engine_input(id,session_id,prompt,delivery,state,admitted_seq,attachments) VALUES(?1,?2,?3,?4,'promoted',?5,?6)",params![input_id,target,prompt,delivery,copied.seq,attachments])?;
                    if source_data["command"].is_object() {
                        copied.data["command"]=source_data["command"].clone();
                        let settled:Option<(String,String)>=if source_data["command_state"].is_string() {None} else {tx.query_row("SELECT kind,data FROM engine_event WHERE session_id=?1 AND seq<=?3 AND kind IN ('command.completed','command.failed') AND json_extract(data,'$.input_id')=?2 ORDER BY seq DESC LIMIT 1",params![parent,source_data["input_id"].as_str(),source_watermark],|row|Ok((row.get(0)?,row.get(1)?))).optional()?};
                        if let Some((kind,data))=settled {
                            let data:Value=serde_json::from_str(&data)?;
                            copied.data["command_state"]=json!(if kind=="command.failed" {"failed"} else {"completed"});
                            copied.data["command_error"]=data["error"].clone();
                        } else if source_data["command_state"].is_string() {
                            copied.data["command_state"]=source_data["command_state"].clone();
                            copied.data["command_error"]=source_data["command_error"].clone();
                        } else {return Err(Error::Invalid("fork command cursor precedes settled command preparation".into()));}
                    }
                    if source_data["agent_references"].is_object() {copied.data["agent_references"]=source_data["agent_references"].clone();}
                    copied.data["input_id"]=json!(input_id);
                    copied.data["delivery"]=json!(delivery);
                    // Finalize the copy payload before this transaction is
                    // committed/published; no existing ledger row is rewritten.
                    tx.execute("UPDATE engine_event SET data=?3 WHERE session_id=?1 AND seq=?2",params![target,copied.seq,serde_json::to_string(&copied.data)?])?;
                }
                if let Some(source)=message["seq"].as_u64(){
                    message_map.insert(source,copied.seq);
                    if let Some((mut profile, time)) = assistant_profile(&tx, &parent, source)? {
                        profile["origin"] = json!({"session_id":parent,"assistant_seq":source});
                        profile["assistant_seq"] = json!(copied.seq);
                        if let Some(profile) = profile.as_object_mut() {
                            profile.remove("anchor_seq");
                        }
                        append_at(&tx,&target,"assistant.identity",profile,time)?;
                    }
                }
            }
            let context:Option<(u64,String,String,String)>=tx.query_row("SELECT epoch,fingerprint,system,sources FROM engine_context WHERE session_id=?1 AND selected_seq<=?2 ORDER BY epoch DESC LIMIT 1",params![parent,seq],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
            if let Some((parent_epoch,fingerprint,system,sources))=context {
                let event=append(&tx,&target,"context.inherited",json!({"epoch":1,"parent_session_id":parent,"parent_epoch":parent_epoch,"fingerprint":fingerprint}))?;
                tx.execute("INSERT INTO engine_context(session_id,epoch,fingerprint,system,sources,selected_seq) VALUES(?1,1,?2,?3,?4,?5)",params![target,fingerprint,system,sources,event.seq])?;
            }

            let named=crate::session_agent::references_at(&tx,&parent,source_watermark)?;
            crate::session_agent::register_references(&tx,&target,&named)?;
            if let Some((agent,hash))=crate::session_agent::selected_at(&tx,&parent,source_watermark)? {
                append(&tx,&target,"session.agent.selected",json!({"agent":agent,"agent_hash":hash,"inherited":true}))?;
            }
            if let Some(binding)=crate::session_model::selected_at(&tx,&parent,source_watermark)? {
                append(&tx,&target,"session.model.selected",json!({"binding":binding,"inherited":true}))?;
            }
            if let Some(account)=crate::session_account::selected_at(&tx,&parent,source_watermark)? {
                append(&tx,&target,"session.account.selected",json!({"account":account,"inherited":true}))?;
            }
            let inherited=crate::state::projection(&tx,&parent,source_watermark)?;
            for kind in ["todos","goal","plan"] {
                if !inherited[kind].is_null(){append(&tx,&target,"session.state.updated",json!({"operation_id":format!("fork:{target}:{kind}"),"kind":kind,"value":inherited[kind]["value"],"expected_revision":null,"parent_revision":inherited[kind]["revision"]}))?;}
            }
            let checkpoint:Option<(u64,String)>=tx.query_row("SELECT through_seq,summary FROM engine_compaction WHERE session_id=?1 AND created_seq<=?2 AND through_seq<=?3 ORDER BY created_seq DESC LIMIT 1",params![parent,source_watermark,seq],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            if let Some((through,summary))=checkpoint {
                let through=*message_map.get(&through).ok_or_else(||Error::Invalid("fork checkpoint missing".into()))?;
                let id=uuid::Uuid::new_v4().to_string();let event=append(&tx,&target,"history.compacted",json!({"compaction_id":id,"through_message_seq":through,"summary":summary,"inherited":true}))?;
                tx.execute("INSERT INTO engine_compaction(id,session_id,through_seq,summary,created_seq) VALUES(?1,?2,?3,?4,?5)",params![id,target,through,summary,event.seq])?;
            }
            tx.commit()?;
            Ok(json!({"session_id":target,"parent_session_id":parent,"message_seq":seq,"duplicate":false}))
        }).await
    }

    /// Rewind the visible projection to before the user message carrying
    /// `checkpoint`. Messages from that boundary onward are marked reverted
    /// (soft, so `unrevert` restores them) and any compaction at or after it is
    /// dropped. The event ledger stays append-only; nothing is silently lost.
    pub async fn revert(&self, session: &str, checkpoint: &str) -> Result<Value, Error> {
        if checkpoint.is_empty() || checkpoint.len() > 256 {
            return Err(Error::Invalid("invalid revert checkpoint".into()));
        }
        let (session, checkpoint) = (session.to_owned(), checkpoint.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            if tx.query_row("SELECT EXISTS(SELECT 1 FROM engine_run WHERE session_id=?1 AND state='running')",[&session],|r|r.get::<_,bool>(0))? {
                return Err(Error::Invalid("revert requires an idle Session".into()));
            }
            let seq: Option<u64> = tx.query_row("SELECT seq FROM engine_message WHERE session_id=?1 AND checkpoint=?2 AND role='user'",params![session,checkpoint],|r|r.get(0)).optional()?;
            let seq = seq.ok_or_else(|| Error::Invalid("revert checkpoint not found".into()))?;
            let reverted = tx.execute("UPDATE engine_message SET reverted=1 WHERE session_id=?1 AND seq>=?2 AND reverted=0",params![session,seq])?;
            tx.execute("DELETE FROM engine_compaction WHERE session_id=?1 AND through_seq>=?2",params![session,seq])?;
            append(&tx,&session,"session.reverted",json!({"checkpoint":checkpoint,"from_seq":seq,"reverted":reverted}))?;
            recompute_preview(&tx,&session)?;
            tx.commit()?;
            Ok(json!({"checkpoint":checkpoint,"from_seq":seq,"reverted":reverted}))
        }).await
    }

    /// Restore every reverted message in the Session. Compaction dropped by a
    /// revert is not regenerated; visible messages are.
    pub async fn unrevert(&self, session: &str) -> Result<Value, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let restored = tx.execute(
                "UPDATE engine_message SET reverted=0 WHERE session_id=?1 AND reverted=1",
                [&session],
            )?;
            append(
                &tx,
                &session,
                "session.unreverted",
                json!({"restored":restored}),
            )?;
            recompute_preview(&tx, &session)?;
            tx.commit()?;
            Ok(json!({"restored":restored}))
        })
        .await
    }

    /// Quarantine the user messages a failed run promoted before its first
    /// provider turn. A provider that rejected the request as invalid would
    /// reject every later prompt too while the offending message stays
    /// selected, so the messages leave provider history while the transcript
    /// keeps them visible next to the failure record. Only run-promoted user
    /// messages are expected here; never call it past the first turn, where
    /// committed assistant and tool work must survive.
    pub async fn quarantine_failed_input(
        &self,
        session: &str,
        after_seq: u64,
        reason: &str,
    ) -> Result<Value, Error> {
        let (session, reason) = (session.to_owned(), reason.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let quarantined = tx.execute(
                "UPDATE engine_message SET quarantined=1 WHERE session_id=?1 AND seq>?2 AND quarantined=0 AND role='user' AND reverted=0",
                params![session, after_seq],
            )?;
            if quarantined > 0 {
                append(
                    &tx,
                    &session,
                    "provider.failure.quarantined",
                    json!({"after_seq":after_seq,"quarantined":quarantined,"reason":reason}),
                )?;
            }
            tx.commit()?;
            Ok(json!({"after_seq":after_seq,"quarantined":quarantined}))
        })
        .await
    }

    pub async fn history(&self, session: &str) -> Result<Vec<Message>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT role,content,checkpoint,recorded_at_ms FROM engine_message WHERE session_id=?1 AND reverted=0 ORDER BY seq",
            )?;
            let rows = stmt.query_map([session], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<u64>>(3)?,
                ))
            })?;
            rows.map(|row| {
                let (role, content, checkpoint, recorded_at_ms) = row?;
                Ok(Message {
                    role,
                    content: serde_json::from_str(&content)?,
                    checkpoint,
                    recorded_at_ms,
                })
            })
            .collect()
        })
        .await
    }

    /// One bounded page of the stored transcript, newest page first.
    ///
    /// `history` and `selected_history` answer with the whole Session because
    /// the model needs all of it; a view that only shows recent activity — a
    /// parent previewing a child, a transcript scrolled to the bottom — must
    /// not serialize twenty thousand messages to show forty. Messages come
    /// back oldest-to-newest inside the page, and `next_before` is the cursor
    /// for the page before it.
    pub async fn history_page(
        &self,
        session: &str,
        before_seq: Option<u64>,
        limit: usize,
    ) -> Result<Value, Error> {
        let limit = limit.clamp(1, 500);
        let session = session.to_owned();
        self.call(move |conn| {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)",
                [&session],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(Error::Invalid("Session does not exist".into()));
            }
            let mut stmt = conn.prepare(
                // A message is projected from an event, so the join always
                // matches today; a left join keeps a future writer that
                // inserts the row alone from silently losing it from every
                // page, and that row simply is not synthetic.
                // kind is materialised on the message itself: the event log may
                // later be truncated below a compaction baseline, and this read
                // must keep returning every message when it is.
                "SELECT m.seq,m.role,m.content,m.checkpoint,m.recorded_at_ms,m.kind
                 FROM engine_message m
                 WHERE m.session_id=?1 AND m.reverted=0 AND m.quarantined=0
                   AND (?2 IS NULL OR m.seq<?2)
                 ORDER BY m.seq DESC LIMIT ?3",
            )?;
            let rows = stmt.query_map(
                params![session, before_seq.map(|seq| seq as i64), limit as i64 + 1],
                |row| {
                    Ok((
                        row.get::<_, u64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<u64>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                    ))
                },
            )?;
            let mut page = rows.collect::<Result<Vec<_>, _>>()?;
            let has_more = page.len() > limit;
            page.truncate(limit);
            page.reverse();
            let messages = page
                .into_iter()
                .map(|(seq, role, content, checkpoint, recorded_at_ms, kind)| {
                    Ok(json!({
                        "seq": seq,
                        "role": role,
                        "content": serde_json::from_str::<Value>(&content)?,
                        "checkpoint": checkpoint,
                        "recorded_at_ms": recorded_at_ms,
                        // Injected context is a message too, but a view may want
                        // to render it apart from what the model said.
                        "synthetic": kind.as_deref() == Some("message.synthetic"),
                    }))
                })
                .collect::<Result<Vec<_>, Error>>()?;
            // Only a page with an older neighbour is a cursor; the last page
            // must not invite another round trip.
            let next_before = if has_more {
                messages.first().and_then(|message| message["seq"].as_u64())
            } else {
                None
            };
            Ok(json!({
                "session_id": session,
                "messages": messages,
                "has_more": has_more,
                "next_before": next_before,
            }))
        })
        .await
    }

    pub async fn events(&self, session: &str, after: u64, limit: u32) -> Result<Vec<Event>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let mut stmt = conn.prepare("SELECT seq,kind,data,recorded_at_ms FROM engine_event WHERE session_id=?1 AND seq>?2 ORDER BY seq LIMIT ?3")?;
            let rows = stmt.query_map(params![session,after,limit.min(1000)], |r| Ok((r.get::<_,u64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,Option<u64>>(3)?)))?;
            let root = conn.path().map(|path| crate::blob::root_for(std::path::Path::new(path)));
            rows.map(|row| { let (seq,kind,data,recorded_at_ms) = row?; let mut data=serde_json::from_str::<Value>(&data)?; if let Some(root)=&root { crate::blob::rehydrate(&mut data, root); } Ok(Event { session_id:session.clone(),seq,kind,data,recorded_at_ms }) }).collect()
        }).await
    }

    /// A bounded journal lookup for observations that survive runner restarts.
    /// Do not page the entire transcript to find the preceding request.
    pub(crate) async fn latest_event(
        &self,
        session: &str,
        kind: &str,
    ) -> Result<Option<Event>, Error> {
        let (session, kind) = (session.to_owned(), kind.to_owned());
        self.call(move |conn| {
            let row = conn.query_row(
                "SELECT seq,data,recorded_at_ms FROM engine_event WHERE session_id=?1 AND kind=?2 ORDER BY seq DESC LIMIT 1",
                params![session, kind],
                |row| Ok((row.get::<_, u64>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<u64>>(2)?)),
            ).optional()?;
            let root = conn.path().map(|path| crate::blob::root_for(std::path::Path::new(path)));
            row.map(|(seq, data, recorded_at_ms)| {
                let mut data = serde_json::from_str::<Value>(&data)?;
                if let Some(root) = &root {
                    crate::blob::rehydrate(&mut data, root);
                }
                Ok(Event {
                    session_id: session, seq, kind, data, recorded_at_ms,
                })
            }).transpose()
        }).await
    }

    /// Seq of the last committed event, used as a cursor before a run starts.
    pub async fn latest_seq(&self, session: &str) -> Result<u64, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT next_seq FROM engine_session WHERE id=?1",
                    [&session],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(0))
        })
        .await
    }

    /// Ask the Session's current owner to stop. Any window may write this; the
    /// owner consumes it and cancels its own run, so an interrupt issued to a
    /// runtime that does not own the Session still takes effect.
    pub async fn request_cancel(
        &self,
        session: &str,
        run: &str,
        reason: &str,
    ) -> Result<Event, Error> {
        let (session, run, reason) = (session.to_owned(), run.to_owned(), reason.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let event = append(
                &tx,
                &session,
                "run.cancel_requested",
                json!({"run_id":run,"reason":reason}),
            )?;
            tx.commit()?;
            Ok(event)
        })
        .await
    }

    /// Whether a cancel request for this run arrived after the owner's cursor.
    pub async fn cancel_requested(
        &self,
        session: &str,
        run: &str,
        after: u64,
    ) -> Result<bool, Error> {
        let (session, run) = (session.to_owned(), run.to_owned());
        self.call(move |conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_event WHERE session_id=?1 AND seq>?2 AND kind='run.cancel_requested' AND json_extract(data,'$.run_id')=?3)",
                params![session, after, run],
                |row| row.get(0),
            )?)
        })
        .await
    }

    pub async fn start_run(&self, session: &str, run: &str) -> Result<Event, Error> {
        self.start_run_inner(session, run, None, None).await
    }

    /// `start_run` under a Session claim: a superseded writer cannot open a run.
    pub async fn start_run_fenced(
        &self,
        session: &str,
        run: &str,
        lease: &SessionLease,
    ) -> Result<Event, Error> {
        self.start_run_inner(session, run, Some(lease.clone()), None)
            .await
    }

    /// Publish the first input promotion and its running execution together.
    /// A concurrent snapshot must never see both an empty inbox and no run
    /// after admission while the coordinator is still starting execution.
    pub async fn start_run_with_inputs_fenced(
        &self,
        session: &str,
        run: &str,
        force: bool,
        lease: &SessionLease,
    ) -> Result<Option<Vec<Event>>, Error> {
        self.start_run_with_shared_authority(session, run, force, lease, None)
            .await
    }

    pub(crate) async fn start_run_with_shared_authority(
        &self,
        session: &str,
        run: &str,
        force: bool,
        lease: &SessionLease,
        authority: Option<crate::permission_source::RunAuthority>,
    ) -> Result<Option<Vec<Event>>, Error> {
        let (session, run, lease) = (session.to_owned(), run.to_owned(), lease.clone());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            require_lease(&tx, &session, &lease)?;
            let promoted = promote_tx(&tx, &session, true)?;
            if promoted.is_empty() && !force {
                return Ok(None);
            }
            let history: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_message WHERE session_id=?1 AND reverted=0)",
                [&session],
                |row| row.get(0),
            )?;
            if !history {
                return Err(Error::Invalid("Session has no admitted history".into()));
            }
            tx.execute(
                "INSERT INTO engine_run(id,session_id,state,lease_epoch,shared_permission) VALUES(?1,?2,'running',?3,?4)",
                params![run, session, lease.epoch, authority.map(|authority|serde_json::to_string(&authority)).transpose()?],
            )?;
            append(&tx, &session, "run.started", json!({"run_id":run}))?;
            tx.commit()?;
            Ok(Some(promoted))
        })
        .await
    }

    /// The content identity of a tool call: the digest of its name and input,
    /// so an identical re-issue in a later run links to the attempt it repeats.
    fn tool_fingerprint(name: &str, input: &Value) -> String {
        let canonical =
            serde_json::to_vec(&json!({"name": name, "input": input})).unwrap_or_default();
        crate::permission::digest(&canonical)
    }

    /// Consume the one-time unknown-outcome guard for `fingerprint`. A tool
    /// interrupted mid-execution stays `unknown`; the first later re-issue of
    /// an identical call consumes it and the caller settles a corrective
    /// result instead of silently repeating the side effect. Further repeats
    /// are the model's informed choice.
    pub async fn tool_unknown_consume(
        &self,
        session: &str,
        fingerprint: &str,
    ) -> Result<Option<String>, Error> {
        let (session, fingerprint) = (session.to_owned(), fingerprint.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let prior: Option<String> = tx
                .query_row(
                    "SELECT t.id FROM engine_tool t JOIN engine_run r ON r.id=t.run_id \
                     WHERE r.session_id=?1 AND t.state='unknown' AND t.fingerprint=?2 \
                     ORDER BY t.id LIMIT 1",
                    params![session, fingerprint],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(id) = &prior {
                let changed = tx.execute(
                    "UPDATE engine_tool SET state='consumed' WHERE id=?1 AND state='unknown'",
                    params![id],
                )?;
                if changed != 1 {
                    return Ok(None);
                }
                tx.commit()?;
            }
            Ok(prior)
        })
        .await
    }

    pub(crate) async fn start_run_inner(
        &self,
        session: &str,
        run: &str,
        lease: Option<SessionLease>,
        authority: Option<crate::permission_source::RunAuthority>,
    ) -> Result<Event, Error> {
        let (session, run) = (session.to_owned(), run.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            if let Some(lease) = &lease {
                require_lease(&tx, &session, lease)?;
            }
            tx.execute(
                "INSERT INTO engine_run(id,session_id,state,lease_epoch,shared_permission) VALUES(?1,?2,'running',?3,?4)",
                params![run, session, lease.as_ref().map(|lease| lease.epoch),authority.map(|authority|serde_json::to_string(&authority)).transpose()?],
            )?;
            let e = append(&tx, &session, "run.started", json!({"run_id":run}))?;
            tx.commit()?;
            Ok(e)
        })
        .await
    }

    pub async fn message(&self, session: &str, role: &str, content: Value) -> Result<Event, Error> {
        let (session, role) = (session.to_owned(), role.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let e = append(
                &tx,
                &session,
                "message.committed",
                json!({"role":role,"content":content}),
            )?;
            tx.execute(
                "INSERT INTO engine_message(session_id,seq,role,content,recorded_at_ms,kind) VALUES(?1,?2,?3,?4,?5,?6)",
                params![session, e.seq, role, serde_json::to_string(&content)?, e.recorded_at_ms, e.kind],
            )?;
            refresh_preview(&tx, &session, &content)?;
            tx.commit()?;
            Ok(e)
        })
        .await
    }

    pub async fn tool_dispatch(
        &self,
        session: &str,
        run: &str,
        id: &str,
        name: &str,
        input: Value,
    ) -> Result<Event, Error> {
        self.tool_dispatch_inner(session, run, id, name, input, None)
            .await
    }

    /// `tool_dispatch` under a Session claim: a superseded writer cannot start a
    /// tool side effect.
    pub async fn tool_dispatch_fenced(
        &self,
        session: &str,
        run: &str,
        id: &str,
        name: &str,
        input: Value,
        lease: &SessionLease,
    ) -> Result<Event, Error> {
        self.tool_dispatch_inner(session, run, id, name, input, Some(lease.clone()))
            .await
    }

    async fn tool_dispatch_inner(
        &self,
        session: &str,
        run: &str,
        id: &str,
        name: &str,
        input: Value,
        lease: Option<SessionLease>,
    ) -> Result<Event, Error> {
        let (session, run, id, name) = (
            session.to_owned(),
            run.to_owned(),
            id.to_owned(),
            name.to_owned(),
        );
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            if let Some(lease) = &lease {
                require_lease(&tx, &session, lease)?;
            }
            tx.execute(
                "INSERT INTO engine_tool(id,run_id,name,input,state,fingerprint) VALUES(?1,?2,?3,?4,'dispatched',?5)",
                params![id, run, name, serde_json::to_string(&input)?, Self::tool_fingerprint(&name, &input)],
            )?;
            let e = append(
                &tx,
                &session,
                "tool.dispatched",
                json!({"run_id":run,"call_id":id,"name":name,"input":input}),
            )?;
            tx.commit()?;
            Ok(e)
        })
        .await
    }

    pub async fn tool_settle(
        &self,
        session: &str,
        id: &str,
        result: Value,
    ) -> Result<Event, Error> {
        self.tool_settle_inner(session, id, result, None).await
    }

    /// `tool_settle` under a Session claim: a superseded writer cannot settle a
    /// tool call it no longer owns.
    pub async fn tool_settle_fenced(
        &self,
        session: &str,
        id: &str,
        result: Value,
        lease: &SessionLease,
    ) -> Result<Event, Error> {
        self.tool_settle_inner(session, id, result, Some(lease.clone()))
            .await
    }

    async fn tool_settle_inner(
        &self,
        session: &str,
        id: &str,
        result: Value,
        lease: Option<SessionLease>,
    ) -> Result<Event, Error> {
        let (session, id) = (session.to_owned(), id.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            if let Some(lease) = &lease { require_lease(&tx, &session, lease)?; }
            let changed = tx.execute("UPDATE engine_tool SET state='completed' WHERE id=?1 AND state='dispatched' AND run_id IN (SELECT id FROM engine_run WHERE session_id=?2 AND state='running')",params![id,session])?;
            if changed != 1 { return Err(Error::Invalid("tool call is not dispatchable".into())); }
            let e = append(&tx,&session,"tool.completed",json!({"call_id":id,"result":result}))?;
            tx.commit()?;
            Ok(e)
        }).await
    }

    /// Sessions holding unresolved (scheduled or adopted) timers, wakeup and
    /// cron combined, budget-capped for the supervisor scan.
    pub async fn timer_sessions(&self) -> Result<Vec<Value>, Error> {
        self.call(|conn| {
            let mut stmt=conn.prepare(
                "SELECT DISTINCT q.session_id FROM engine_event q WHERE q.kind IN ('wakeup.scheduled','cron.scheduled') AND NOT EXISTS(SELECT 1 FROM engine_event r WHERE r.session_id=q.session_id AND r.kind IN ('wakeup.resolved','cron.resolved') AND json_extract(r.data,'$.timer_id')=json_extract(q.data,'$.timer_id') AND json_extract(r.data,'$.cron_id')=json_extract(q.data,'$.cron_id')) LIMIT 65",
            )?;
            let rows=stmt.query_map([],|row|{
                let session:String=row.get(0)?;
                Ok(json!({"session_id":session}))
            })?;
            let mut sessions=Vec::new();
            for row in rows{
                sessions.push(row.map_err(Error::from)?);
            }
            Ok(sessions)
        }).await
    }
    /// Process heartbeat for timer ownership. The epoch advances on every
    /// renewal so a future cross-process supervisor can order leases.
    pub async fn heartbeat_lease(&self, session: &str, interval_ms: i64) -> Result<i64, Error> {
        Ok(self.claim_session(session, interval_ms).await?.epoch as i64)
    }

    /// Renew this writer's claim without changing its epoch. Renewal must not
    /// bump the fence, or a long turn would invalidate its own lease on every
    /// heartbeat; a superseded writer learns it lost ownership here.
    ///
    /// The renewal owns a connection and a blocking thread of its own. It has to
    /// answer within two lease intervals, and the shared worker also serves `git`
    /// probes and whole projections, while the ledger itself can be inside
    /// another window's write transaction for seconds. Queueing behind either —
    /// or treating the first `busy` as a lost claim, which is what this used to
    /// do — ended turns that had nothing wrong with them.
    pub async fn renew_session(
        &self,
        lease: &SessionLease,
        interval_ms: i64,
    ) -> Result<SessionLease, Error> {
        let path = (*self.path).clone();
        let renewal = self.renewal.clone();
        let (lease, interval_ms) = (lease.clone(), interval_ms);
        tokio::task::spawn_blocking(move || {
            let mut cached = renewal.lock().map_err(|_| Error::Busy)?;
            if cached.is_none() {
                let conn = rusqlite::Connection::open_with_flags(
                    &path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
                )?;
                conn.busy_timeout(RENEWAL_BUSY_TIMEOUT)?;
                *cached = Some(conn);
            }
            let conn = cached.as_ref().ok_or(Error::Busy)?;
            let now = crate::approval::now_ms() as i64;
            let changed = conn.execute(
                "UPDATE engine_lease SET last_ms=?3, interval_ms=?4, owner_pid=?5 WHERE session_id=?1 AND epoch=?2",
                params![lease.session, lease.epoch as i64, now, interval_ms, std::process::id()],
            )?;
            if changed != 1 {
                return Err(Error::Fenced);
            }
            Ok(lease)
        })
        .await
        .map_err(|_| Error::Closed)?
    }
    /// Claim Session execution ownership. Every claim advances the durable
    /// epoch, which is the fence that Session-scoped writes must present.
    pub async fn claim_session(
        &self,
        session: &str,
        interval_ms: i64,
    ) -> Result<SessionLease, Error> {
        let (session, interval_ms) = (session.to_owned(), interval_ms);
        self.call(move |conn| {
            let now = crate::approval::now_ms() as i64;
            let epoch: i64 = conn.query_row(
                "INSERT INTO engine_lease(session_id,interval_ms,last_ms,epoch,owner_pid) VALUES(?1,?2,?3,1,?4)\n                 ON CONFLICT(session_id) DO UPDATE SET interval_ms=excluded.interval_ms,last_ms=excluded.last_ms,epoch=engine_lease.epoch+1,owner_pid=excluded.owner_pid RETURNING epoch",
                params![session, interval_ms, now, std::process::id()],
                |row| row.get(0),
            )?;
            Ok(SessionLease { session: session.clone(), epoch: epoch as u64 })
        })
        .await
    }
    /// Runs claimed by this process, excluding other owners and unclaimed
    /// crash residue in the shared database.
    pub async fn has_owned_running_runs(&self) -> Result<bool, Error> {
        self.call(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_run r JOIN engine_lease l ON l.session_id=r.session_id WHERE r.state='running' AND l.owner_pid=?1)",
                [std::process::id()],
                |row| row.get(0),
            )?)
        })
        .await
    }

    pub async fn lease_alive(&self, session: &str) -> Result<bool, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let row: Option<(i64, i64, Option<u32>)> = conn
                .query_row(
                    "SELECT interval_ms,last_ms,owner_pid FROM engine_lease WHERE session_id=?1",
                    [&session],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            Ok(row.is_some_and(|(interval, last, pid)| lease_live(last, interval, pid)))
        })
        .await
    }
    /// Whether a live lease on this Session belongs to another process. The
    /// owner is then mid-drain: taking the claim would kill its in-flight run,
    /// so callers leave the Session — and any input waiting in the durable
    /// inbox — to that owner, which promotes the input at its next
    /// provider-turn boundary.
    pub async fn foreign_lease_live(&self, session: &str) -> Result<bool, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let row: Option<(i64, i64, Option<u32>)> = conn
                .query_row(
                    "SELECT interval_ms,last_ms,owner_pid FROM engine_lease WHERE session_id=?1",
                    [&session],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            Ok(row.is_some_and(|(interval, last, pid)| {
                lease_live(last, interval, pid) && !pid.is_some_and(|pid| pid == std::process::id())
            }))
        })
        .await
    }
    pub async fn record(&self, session: &str, kind: &str, data: Value) -> Result<Event, Error> {
        let (session, kind) = (session.to_owned(), kind.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let event = append(&tx, &session, &kind, data)?;
            tx.commit()?;
            Ok(event)
        })
        .await
    }

    /// Record the turn's context selection unless it repeats the last one.
    ///
    /// `instructions_loaded` is a lifecycle cursor, not a per-turn log: readers
    /// take the newest row to learn which sources are in force at a location.
    /// A turn that selected the same sources at the same location states an old
    /// fact again, and a long Session otherwise writes one of these rows per
    /// provider turn — tens of thousands of them in an observed workspace.
    /// The comparison reads and writes in one transaction, so a concurrent
    /// selection cannot slip between the check and the append.
    pub async fn record_instructions_if_changed(
        &self,
        session: &str,
        data: Value,
    ) -> Result<(), Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let previous: Option<String> = tx
                .query_row(
                    "SELECT data FROM engine_event WHERE session_id=?1 AND kind='instructions_loaded' ORDER BY seq DESC LIMIT 1",
                    [&session],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(previous) = previous {
                let previous = serde_json::from_str::<Value>(&previous)?;
                let unchanged = previous.get("location") == data.get("location")
                    && previous.get("sources") == data.get("sources");
                if unchanged {
                    return Ok(());
                }
            }
            append(&tx, &session, "instructions_loaded", data)?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// Append with an explicit recorded time. The task rollup's wall clock and
    /// intervention waits read this column, so tests pin a timeline instead of
    /// racing the wall clock.
    pub async fn record_at(
        &self,
        session: &str,
        kind: &str,
        data: Value,
        at_ms: u64,
    ) -> Result<Event, Error> {
        let (session, kind) = (session.to_owned(), kind.to_owned());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let event = append_at(&tx, &session, &kind, data, Some(at_ms))?;
            tx.commit()?;
            Ok(event)
        })
        .await
    }

    /// Append one Session-scoped event only while this writer still holds the
    /// claim. The fence check runs inside the same transaction as the append,
    /// so a superseding claim cannot slip in between them.
    pub async fn record_fenced(
        &self,
        session: &str,
        kind: &str,
        data: Value,
        lease: &SessionLease,
    ) -> Result<Event, Error> {
        let (session, kind, lease) = (session.to_owned(), kind.to_owned(), lease.clone());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let event = append_fenced(&tx, &session, &kind, data, &lease)?;
            tx.commit()?;
            Ok(event)
        })
        .await
    }

    /// Assistant projection and every tool dispatch intent commit together.
    /// The opaque engine key is scoped by run; provider IDs remain in history.
    pub async fn assistant_reply(
        &self,
        session: &str,
        run: &str,
        anchor: Option<u64>,
        content: Value,
    ) -> Result<Event, Error> {
        self.assistant_projection(session, run, anchor, content, None, None)
            .await
    }

    /// `assistant_reply` under a Session claim.
    pub async fn assistant_reply_fenced(
        &self,
        session: &str,
        run: &str,
        anchor: Option<u64>,
        content: Value,
        lease: &SessionLease,
    ) -> Result<Event, Error> {
        self.assistant_projection(session, run, anchor, content, None, Some(lease.clone()))
            .await
    }

    #[allow(clippy::too_many_arguments)]
    /// Bind successful reply identity to its assistant projection atomically.
    pub async fn assistant_reply_profiled(
        &self,
        session: &str,
        run: &str,
        step: usize,
        anchor: Option<u64>,
        content: Value,
        identity: Option<crate::provider::Identity>,
        agent: Option<&str>,
    ) -> Result<Event, Error> {
        self.assistant_projection(
            session,
            run,
            anchor,
            content,
            Some(json!({"run_id":run,"step":step,"provider":identity,"agent":agent})),
            None,
        )
        .await
    }

    /// `assistant_reply_profiled` under a Session claim.
    #[allow(clippy::too_many_arguments)]
    pub async fn assistant_reply_profiled_fenced(
        &self,
        session: &str,
        run: &str,
        step: usize,
        anchor: Option<u64>,
        content: Value,
        identity: Option<crate::provider::Identity>,
        agent: Option<&str>,
        lease: &SessionLease,
    ) -> Result<Event, Error> {
        self.assistant_projection(
            session,
            run,
            anchor,
            content,
            Some(json!({"run_id":run,"step":step,"provider":identity,"agent":agent})),
            Some(lease.clone()),
        )
        .await
    }

    async fn assistant_projection(
        &self,
        session: &str,
        run: &str,
        anchor: Option<u64>,
        content: Value,
        profile: Option<Value>,
        lease: Option<SessionLease>,
    ) -> Result<Event, Error> {
        let (session, run) = (session.to_owned(), run.to_owned());
        self.call(move |conn| {
            let tx=write_tx(conn)?;
            if let Some(lease) = &lease { require_lease(&tx, &session, lease)?; }
            let active:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM engine_run WHERE id=?1 AND session_id=?2 AND state='running')",params![run,session],|r|r.get(0))?;
            if !active { return Err(Error::Invalid("run is not active".into())); }
            for block in content.as_array().ok_or_else(||Error::Invalid("assistant content".into()))? {
                if block["type"]!="tool_use" { continue; }
                let id=block["id"].as_str().filter(|s|!s.is_empty()).ok_or_else(||Error::Invalid("tool id".into()))?;
                let name=block["name"].as_str().ok_or_else(||Error::Invalid("tool name".into()))?;
                let key=format!("{run}/{id}");
                let fingerprint=Self::tool_fingerprint(name,&block["input"]);
                tx.execute("INSERT INTO engine_tool(id,run_id,name,input,state,fingerprint) VALUES(?1,?2,?3,?4,'planned',?5)",params![key,run,name,serde_json::to_string(&json!({"provider_id":id,"input":block["input"]}))?,fingerprint])?;
                append(&tx,&session,"tool.planned",json!({"run_id":run,"call_id":key,"provider_id":id,"name":name}))?;
            }
            let event=project_message(&tx,&session,"assistant",content,None,anchor)?;
            if let Some(mut profile) = profile {
                profile["assistant_seq"] = json!(event.seq);
                // The step-start anchor lets a client name the streamed part
                // before the commit and reach the same id afterwards. `assistant_seq`
                // keeps its own meaning (this event's sequence), so replay and the
                // fork identity correlation stay untouched.
                if let Some(anchor) = anchor {
                    profile["anchor_seq"] = json!(anchor);
                }
                append_at(&tx,&session,"assistant.identity",profile,event.recorded_at_ms)?;
            }
            tx.commit()?;
            Ok(event)
        }).await
    }

    pub async fn tool_result(
        &self,
        session: &str,
        run: &str,
        provider_id: &str,
        result: Value,
        is_error: bool,
    ) -> Result<Event, Error> {
        self.tool_result_inner(session, run, provider_id, result, is_error, None)
            .await
    }

    /// Whether a call already has a settled result. A turn that stops between
    /// committing its assistant message and dispatching every call asks this
    /// before synthesising the missing answer.
    pub async fn tool_result_exists(&self, session: &str, call_id: &str) -> Result<bool, Error> {
        let (session, call_id) = (session.to_owned(), call_id.to_owned());
        self.call(move |conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_message m, json_each(m.content) p \
                 WHERE m.session_id=?1 AND json_extract(p.value,'$.type')='tool_result' \
                   AND json_extract(p.value,'$.tool_use_id')=?2)",
                params![session, call_id],
                |row| row.get::<_, bool>(0),
            )?)
        })
        .await
    }

    /// Record a result for a call the turn never dispatched. Unlike
    /// `tool_result_fenced`, there is no `engine_tool` row to complete: the
    /// call stopped before it was planned. The message is still written under
    /// the claim so history pairs every `tool_use`.
    pub async fn tool_result_unexecuted_fenced(
        &self,
        session: &str,
        call_id: &str,
        result: Value,
        lease: &SessionLease,
    ) -> Result<Event, Error> {
        let (session, id, lease) = (session.to_owned(), call_id.to_owned(), lease.clone());
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            require_lease(&tx, &session, &lease)?;
            let content = vec![json!({
                "type":"tool_result",
                "tool_use_id":id,
                "content":serde_json::to_string(&result)?,
                "is_error":true
            })];
            let event = project_message(&tx, &session, "user", json!(content), None, None)?;
            tx.commit()?;
            Ok(event)
        })
        .await
    }

    /// `tool_result` under a Session claim.
    pub async fn tool_result_fenced(
        &self,
        session: &str,
        run: &str,
        provider_id: &str,
        result: Value,
        is_error: bool,
        lease: &SessionLease,
    ) -> Result<Event, Error> {
        self.tool_result_inner(
            session,
            run,
            provider_id,
            result,
            is_error,
            Some(lease.clone()),
        )
        .await
    }

    async fn tool_result_inner(
        &self,
        session: &str,
        run: &str,
        provider_id: &str,
        result: Value,
        is_error: bool,
        lease: Option<SessionLease>,
    ) -> Result<Event, Error> {
        let (session, run, id) = (session.to_owned(), run.to_owned(), provider_id.to_owned());
        self.call(move |conn| {
            let tx=write_tx(conn)?;
            if let Some(lease) = &lease { require_lease(&tx, &session, lease)?; }
            let key=format!("{run}/{id}");
            let changed=tx.execute("UPDATE engine_tool SET state='completed' WHERE id=?1 AND state IN ('planned','dispatched') AND run_id IN (SELECT id FROM engine_run WHERE id=?2 AND session_id=?3 AND state='running')",params![key,run,session])?;
            if changed!=1 { return Err(Error::Invalid("tool is not dispatched".into())); }
            let name: String = tx.query_row("SELECT name FROM engine_tool WHERE id=?1",params![key],|row| row.get(0))?;
            let mut result = result;
            let read = result.as_object_mut().and_then(|result| result.remove("_instruction_read"));
            // A file mutation's display diffs ride beside the model-facing
            // result: the host renders them from the event, and the model never
            // pays for a patch that repeats text it already wrote.
            let display = result
                .as_object_mut()
                .and_then(|result| result.remove("_display"));
            let mut attachments = Vec::new();
            if name == "read_image" && !is_error {
                let image = result.as_object_mut().and_then(|result| result.remove("image"))
                    .ok_or_else(|| Error::Invalid("image tool result is missing its attachment".into()))?;
                let attachment: crate::protocol::Attachment = serde_json::from_value(image)?;
                attachment.validate()?;
                result["image_attached"] = json!(true);
                attachments.push(attachment.part());
            } else if name == "read_file" && !is_error {
                if let Some(images) = result.as_object_mut().and_then(|result| result.remove("images")) {
                    let images: Vec<crate::protocol::Attachment> = serde_json::from_value(images)?;
                    if images.len() > 5 {
                        return Err(Error::Invalid("a tool result may attach at most five images".into()));
                    }
                    for attachment in images {
                        attachment.validate()?;
                        attachments.push(attachment.part());
                    }
                    if !attachments.is_empty() {
                        result["images_attached"] = json!(attachments.len());
                    }
                }
            }
            let mut completed = json!({"call_id":key,"result":result,"result_json":serde_json::to_string(&result)?,"is_error":is_error});
            if name == "read_file" && !is_error {
                let location: Option<String> = tx.query_row("SELECT root FROM engine_location WHERE session_id=?1", [&session], |row| row.get(0)).optional()?;
                if let (Some(location), Some(read)) = (location, read) {
                    if read["location"] == location && read["path"].is_string() {
                        completed["read"] = read;
                    }
                }
            }
            if let Some(display) = display {
                completed["display"] = display;
            }
            crate::product_permission_request::cancel_pending(&tx, &session, &run, Some(&key))?;
            cancel_approvals(&tx, &session, &run, Some(&key))?;
            crate::question::cancel_pending(&tx, &session, &run, Some(&id))?;
            append(&tx,&session,"tool.completed",completed)?;
            let mut content = vec![json!({"type":"tool_result","tool_use_id":id,"content":serde_json::to_string(&result)?,"is_error":is_error})];
            content.extend(attachments);
            let event=project_message(&tx,&session,"user",json!(content),None,None)?;
            tx.commit()?;
            Ok(event)
        }).await
    }

    pub async fn mark_dispatched(
        &self,
        session: &str,
        run: &str,
        provider_id: &str,
    ) -> Result<Event, Error> {
        self.mark_dispatched_inner(session, run, provider_id, None)
            .await
    }

    /// `mark_dispatched` under a Session claim.
    pub async fn mark_dispatched_fenced(
        &self,
        session: &str,
        run: &str,
        provider_id: &str,
        lease: &SessionLease,
    ) -> Result<Event, Error> {
        self.mark_dispatched_inner(session, run, provider_id, Some(lease.clone()))
            .await
    }

    async fn mark_dispatched_inner(
        &self,
        session: &str,
        run: &str,
        provider_id: &str,
        lease: Option<SessionLease>,
    ) -> Result<Event, Error> {
        let (session, run, id) = (session.to_owned(), run.to_owned(), provider_id.to_owned());
        self.call(move |conn| {
            let tx=write_tx(conn)?;
            if let Some(lease) = &lease { require_lease(&tx, &session, lease)?; }
            let key=format!("{run}/{id}");
            let count=tx.execute("UPDATE engine_tool SET state='dispatched' WHERE id=?1 AND state='planned' AND run_id IN (SELECT id FROM engine_run WHERE id=?2 AND session_id=?3 AND state='running')",params![key,run,session])?;
            if count!=1 {return Err(Error::Invalid("tool is not planned".into()));}
            let event=append(&tx,&session,"tool.dispatched",json!({"run_id":run,"call_id":key,"provider_id":id}))?;
            tx.commit()?;Ok(event)
        }).await
    }

    /// Trusted storage primitive. Product approvals use atomic resolution instead.
    pub async fn put_permission_grant(
        &self,
        scope: crate::permission_grant::Scope,
    ) -> Result<(), Error> {
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            crate::permission_grant::insert(&tx, &scope, now_ms())?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn has_permission_grant(
        &self,
        scope: crate::permission_grant::Scope,
    ) -> Result<bool, Error> {
        self.call(move |conn| crate::permission_grant::contains(conn, &scope))
            .await
    }

    /// Project the host's saved permission rules for one workspace (S6 step 2).
    pub async fn project_saved_rules(
        &self,
        workspace: String,
        rules: Vec<crate::permission_rules::Rule>,
    ) -> Result<(), Error> {
        self.call(move |conn| crate::permission_saved::project(conn, &workspace, &rules))
            .await
    }

    pub async fn saved_rules(
        &self,
        workspace: String,
    ) -> Result<Vec<crate::permission_rules::Rule>, Error> {
        self.call(move |conn| crate::permission_saved::rules(conn, &workspace))
            .await
    }

    pub async fn replace_saved_rules(
        &self,
        workspace: String,
        rules: Vec<crate::permission_rules::Rule>,
    ) -> Result<(), Error> {
        self.call(move |conn| crate::permission_saved::snapshot(conn, &workspace, &rules))
            .await
    }

    pub async fn revoke_permission_grant(
        &self,
        scope: crate::permission_grant::Scope,
    ) -> Result<bool, Error> {
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let revoked = crate::permission_grant::revoke(&tx, &scope)?;
            tx.commit()?;
            Ok(revoked)
        })
        .await
    }

    pub async fn request_approval(&self, approval: Approval) -> Result<Event, Error> {
        self.request_approval_inner(approval, None).await
    }

    pub async fn request_approval_with_scope(
        &self,
        approval: Approval,
        scope: crate::permission_grant::Scope,
    ) -> Result<Event, Error> {
        self.request_approval_inner(approval, Some(scope)).await
    }

    async fn request_approval_inner(
        &self,
        approval: Approval,
        scope: Option<crate::permission_grant::Scope>,
    ) -> Result<Event, Error> {
        self.call(move |conn| {
            let tx=write_tx(conn)?;
            let key=format!("{}/{}",approval.run_id,approval.call_id);
            let row:Option<(String,String,String)>=tx.query_row("SELECT t.name,t.input,l.root FROM engine_tool t JOIN engine_run r ON r.id=t.run_id JOIN engine_location l ON l.session_id=r.session_id WHERE t.id=?1 AND t.state='planned' AND r.id=?2 AND r.session_id=?3 AND r.state='running'",params![key,approval.run_id,approval.session_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
            let (name,input,root)=row.ok_or(Error::ApprovalResolved)?;
            let original:Value=serde_json::from_str(&input)?;
            // Compact discovery persists the provider's wrapper, while the
            // approval and exact grant scope authorize the prepared target.
            // Derive both target and arguments from that immutable plan.
            let (name,input)=if name=="tool_call" {
                let invocation=crate::tool_catalog::Invocation::parse(original["input"].clone()).map_err(|_|Error::ApprovalMismatch)?;
                if !invocation.name.starts_with("mcp_")&&!crate::worker::owns(&invocation.name) {return Err(Error::ApprovalMismatch);}
                (invocation.name,invocation.arguments)
            } else { (name,original["input"].clone()) };
            if name!=approval.tool||root!=approval.location||input!=approval.input||input_digest(&root,&name,&approval.resource,&approval.input)?!=approval.input_hash {return Err(Error::ApprovalMismatch);}
            if approval.expires_at_ms<=now_ms(){return Err(Error::ApprovalExpired);}
            tx.execute("INSERT INTO engine_approval(id,session_id,run_id,call_id,binding,expires_at,state) VALUES(?1,?2,?3,?4,?5,?6,'pending')",params![approval.request_id,approval.session_id,approval.run_id,key,serde_json::to_string(&approval)?,approval.expires_at_ms])?;
            if let Some(scope) = &scope { crate::permission_grant::bind_request(&tx,&approval,scope)?; }
            let event=append(&tx,&approval.session_id,"approval.requested",serde_json::to_value(&approval)?)?;
            tx.commit()?;Ok(event)
        }).await
    }

    pub async fn resolve_approval(
        &self,
        session: &str,
        response: Response,
    ) -> Result<Event, Error> {
        self.resolve_approval_inner(session, response, false).await
    }

    pub async fn resolve_approval_persistent(
        &self,
        session: &str,
        response: Response,
    ) -> Result<Event, Error> {
        self.resolve_approval_inner(session, response, true).await
    }

    async fn resolve_approval_inner(
        &self,
        session: &str,
        response: Response,
        persistent: bool,
    ) -> Result<Event, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let tx=write_tx(conn)?;
            let row:Option<(String,String,bool)>=tx.query_row("SELECT a.binding,a.state,r.state='running' AND t.state='planned' FROM engine_approval a JOIN engine_run r ON r.id=a.run_id JOIN engine_tool t ON t.id=a.call_id AND t.run_id=r.id WHERE a.id=?1 AND a.session_id=?2",params![response.request_id,session],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
            let (binding,state,active)=row.ok_or(Error::ApprovalResolved)?;
            if state!="pending"||!active {return Err(Error::ApprovalResolved);}
            let approval:Approval=serde_json::from_str(&binding)?;
            if response.input_hash!=approval.input_hash||response.policy_revision!=approval.policy_revision||response.decision==Decision::Ask||response.matcher.as_ref().is_some_and(|matcher|matcher!=&approval.matcher) {return Err(Error::ApprovalMismatch);}
            let state=if approval.expires_at_ms<=now_ms(){"expired"}else if response.decision==Decision::Allow{"allow"}else{"deny"};
            if persistent {
                if response.decision != Decision::Allow { return Err(Error::ApprovalMismatch); }
                if state == "allow" {
                    let scope = crate::permission_grant::request_scope(&tx,&approval)?;
                    crate::permission_grant::insert(&tx,&scope,now_ms())?;
                }
            }
            tx.execute("UPDATE engine_approval SET state=?2 WHERE id=?1",params![response.request_id,state])?;
            tx.execute("DELETE FROM engine_permission_request_scope WHERE request_id=?1",[&response.request_id])?;
            let mut data=json!({"request_id":response.request_id,"state":state});
            if persistent && state=="allow" { data["persistent"]=json!(true); }
            let event=append(&tx,&session,"approval.resolved",data)?;
            tx.commit()?;
            if state=="expired" {return Err(Error::ApprovalExpired);}
            Ok(event)
        }).await
    }

    pub async fn approval_state(&self, id: &str) -> Result<String, Error> {
        let id = id.to_owned();
        self.call(move |conn| {
            Ok(
                conn.query_row("SELECT state FROM engine_approval WHERE id=?1", [id], |r| {
                    r.get(0)
                })?,
            )
        })
        .await
    }

    pub async fn finish_run(&self, session: &str, run: &str, reason: &str) -> Result<Event, Error> {
        self.finish_run_inner(session, run, reason, None, None)
            .await
    }

    /// `finish_run` under a Session claim: only the current owner closes its run.
    pub async fn finish_run_fenced(
        &self,
        session: &str,
        run: &str,
        reason: &str,
        lease: &SessionLease,
    ) -> Result<Event, Error> {
        self.finish_run_inner(session, run, reason, None, Some(lease.clone()))
            .await
    }

    /// `finish_run_fenced`, carrying why the run ended. The run's own terminal
    /// event is the one durable place a failure is readable, and a delegating
    /// parent that can see only `failed` has to rediscover the cause by polling
    /// the worktree (issue #2862).
    pub async fn finish_run_fenced_with_message(
        &self,
        session: &str,
        run: &str,
        reason: &str,
        message: Option<&str>,
        lease: &SessionLease,
    ) -> Result<Event, Error> {
        self.finish_run_inner(session, run, reason, message, Some(lease.clone()))
            .await
    }

    async fn finish_run_inner(
        &self,
        session: &str,
        run: &str,
        reason: &str,
        message: Option<&str>,
        lease: Option<SessionLease>,
    ) -> Result<Event, Error> {
        let (session, run, reason) = (session.to_owned(), run.to_owned(), reason.to_owned());
        let message = message.map(str::to_owned);
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let e = finish_run_tx(
                &tx,
                &session,
                &run,
                &reason,
                message.as_deref(),
                lease.as_ref(),
            )?;
            tx.commit()?;
            Ok(e)
        })
        .await
    }

    /// Startup reconciliation never resumes provider work or repeats tools.
    /// Startup reconciliation: adopt only runs no live owner holds. A Session
    /// whose lease is still fresh belongs to another process and must not be
    /// interrupted here.
    pub async fn recover(&self) -> Result<Vec<Event>, Error> {
        self.recover_session_inner(None).await
    }

    /// Reconcile one Session this process was driving; its own live lease must
    /// not stop the cleanup, and a lease another process still holds must not
    /// lose its run — that owner is mid-drain.
    pub async fn recover_session(&self, session: Option<&str>) -> Result<Vec<Event>, Error> {
        self.recover_session_inner(session).await
    }

    async fn recover_session_inner(&self, session: Option<&str>) -> Result<Vec<Event>, Error> {
        let session = session.map(str::to_owned);
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let runs: Vec<(String, String)> = {
                let mut stmt = tx.prepare(
                    "SELECT r.id,r.session_id,l.last_ms,l.interval_ms,l.owner_pid FROM engine_run r LEFT JOIN engine_lease l ON l.session_id=r.session_id WHERE r.state='running' AND (?1 IS NULL OR r.session_id=?1)",
                )?;
                let rows = stmt.query_map([&session], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                        r.get::<_, Option<u32>>(4)?,
                    ))
                })?;
                rows.collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .filter(|(_, _, last, interval, pid)| {
                        // A run whose lease is dead has no owner left; a run
                        // this process itself holds is its own stale work. A
                        // live lease on another process means that owner is
                        // mid-drain and keeps its run.
                        !last.is_some_and(|last| lease_live(last, interval.unwrap_or(1), *pid))
                            || pid.is_some_and(|pid| pid == std::process::id())
                    })
                    .map(|(run, session, _, _, _)| (run, session))
                    .collect()
            };
            let mut events = Vec::new();
            for (run, session) in runs {
                reconcile_tools(&tx, &session, &run)?;
                tx.execute(
                    "UPDATE engine_tool SET state='unknown' WHERE run_id=?1 AND state='dispatched'",
                    [&run],
                )?;
                tx.execute(
                    "UPDATE engine_run SET state='interrupted' WHERE id=?1",
                    [&run],
                )?;
                events.push(append(
                    &tx,
                    &session,
                    "run.finished",
                    json!({"run_id":run,"reason":"interrupted","recovered":true}),
                )?);
            }
            // A background subagent whose process died never wrote its
            // `subagent_stop`, so `subagents()` — which rebuilds status purely
            // from those two events — reported it as `running` forever. Jobs
            // reconcile at startup through `recover_jobs_unowned`; this is the
            // same obligation for the subagent rows, expressed as the stop
            // event the reader already understands.
            for (owner, subagent) in stale_subagents(&tx, session.as_deref())? {
                events.push(append(
                    &tx,
                    &owner,
                    "subagent_stop",
                    json!({
                        "subagent_id": subagent,
                        "reason": "interrupted",
                        "text": "",
                        "recovered": true,
                    }),
                )?);
            }
            tx.commit()?;
            Ok(events)
        })
        .await
    }
}

/// Background subagents that started and never stopped, as
/// `(owning session, subagent id)` pairs.
///
/// `subagents()` treats a `subagent_start` without a matching `subagent_stop`
/// as `running`. That is right while the process lives and wrong the moment it
/// dies, so recovery closes them. Scoped to one Session when `session` names
/// one, which is the `recover_session` path; a whole-store recovery walks all
/// of them.
fn stale_subagents(
    tx: &Transaction<'_>,
    session: Option<&str>,
) -> Result<Vec<(String, String)>, Error> {
    // Both kinds have to be read as one sequence: `running_subagents()` keeps a
    // child open until a stop *later* than its newest start closes it, so a stop
    // that predates a re-dispatch says nothing about the second run. Collecting
    // the starts and the stops separately — then dropping every id that appears
    // in either — left the second run of a stopped child open forever, which is
    // exactly what a re-dispatched delegation that died again looks like.
    let mut stmt = tx.prepare(
        "SELECT session_id, kind, data FROM engine_event \
         WHERE kind IN ('subagent_start','subagent_stop') AND (?1 IS NULL OR session_id=?1) \
         ORDER BY session_id, seq",
    )?;
    let rows = stmt.query_map([session], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut open: std::collections::BTreeSet<(String, String)> = std::collections::BTreeSet::new();
    for row in rows {
        let (owner, kind, data) = row?;
        let data: Value = serde_json::from_str(&data)?;
        let Some(id) = data["subagent_id"].as_str() else {
            continue;
        };
        if kind == "subagent_start" && data["background"] != true {
            continue;
        }
        let row = (owner, id.to_string());
        if kind == "subagent_start" {
            open.insert(row);
        } else {
            open.remove(&row);
        }
    }
    Ok(open.into_iter().collect())
}

fn promote_tx(tx: &Transaction<'_>, session: &str, idle: bool) -> Result<Vec<Event>, Error> {
    let mut pending: Vec<(String, String, Option<String>)> = {
        let mut stmt = tx.prepare("SELECT id,prompt,attachments FROM engine_input WHERE session_id=?1 AND state='pending' AND delivery='steer' ORDER BY admitted_seq")?;
        let rows = stmt.query_map([session], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    if pending.is_empty() && idle {
        if let Some(row) = tx.query_row("SELECT id,prompt,attachments FROM engine_input WHERE session_id=?1 AND state='pending' AND delivery='queue' ORDER BY admitted_seq LIMIT 1", [session], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()? { pending.push(row); }
    }
    let mut events = Vec::new();
    for (id, prompt, attachments) in pending {
        let checkpoint = uuid::Uuid::new_v4().to_string();
        let media = attachments
            .as_deref()
            .map(serde_json::from_str::<Vec<Attachment>>)
            .transpose()?
            .unwrap_or_default();
        let mut data = json!({"input_id":id,"prompt":prompt,"checkpoint":checkpoint});
        if !media.is_empty() {
            data["attachments"] = json!(media);
        }
        if let Some(command) = crate::session_command::for_input(tx, session, &id)? {
            data["command"] = serde_json::to_value(command)?;
        }
        let agents = crate::session_agent::input_references(tx, session, &id)?;
        if !agents.is_empty() {
            data["agent_references"] = serde_json::to_value(&agents)?;
            crate::session_agent::register_references(tx, session, &agents.catalog)?;
        }
        let is_command = data["command"].is_object();
        let e = append(tx, session, "input.promoted", data)?;
        tx.execute(
            "UPDATE engine_input SET state='promoted' WHERE id=?1",
            [&id],
        )?;
        // A continuation the runner admitted on its own behalf is guidance
        // the operator never wrote. Stamping it as engine context keeps the
        // transcript honest and the next turn from reading it as their prompt.
        let text = if crate::session_synthetic::continuation_input(&id) {
            crate::session_synthetic::wrap("engine", &prompt)?
        } else {
            prompt
        };
        let mut parts = vec![json!({"type":"text","text":text})];
        parts.extend(media.iter().map(Attachment::part));
        if !is_command {
            parts.extend(agents.mentions.iter().map(|reference|json!({"type":"agent_reference","name":reference.name,"metadata":{"source":reference.source}})));
        }
        let content = Value::Array(parts);
        tx.execute("INSERT INTO engine_message(session_id,seq,role,content,checkpoint,recorded_at_ms,kind) VALUES(?1,?2,'user',?3,?4,?5,?6)", params![session,e.seq,serde_json::to_string(&content)?,checkpoint,e.recorded_at_ms,e.kind])?;
        refresh_preview(tx, session, &content)?;
        events.push(e);
        // Preparation is a settled operator boundary. Do not promote
        // a later steer past this command before its effects settle.
        if is_command {
            break;
        }
    }
    Ok(events)
}

/// A lease is live while its heartbeat is fresh and, on hosts where the owner
/// pid can be probed, that process still runs. A crashed owner therefore stops
/// being live immediately instead of blocking adoption for a full interval.
pub(crate) fn lease_live(last_ms: i64, interval_ms: i64, pid: Option<u32>) -> bool {
    if crate::approval::now_ms() as i64 - last_ms >= 2 * interval_ms.max(1) {
        return false;
    }
    pid.is_none_or(pid_alive)
}

#[cfg(unix)]
pub(crate) fn pid_alive(pid: u32) -> bool {
    // Signal 0 probes existence without delivering anything; EPERM still means
    // the process exists.
    let result = unsafe { libc::kill(pid as i32, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
pub(crate) fn pid_alive(pid: u32) -> bool {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(process: *mut c_void, code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }
    const QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const INVALID_PARAMETER: u32 = 87;
    const STILL_ACTIVE: u32 = 259;
    // Query-only access; access denial/unknown failures conservatively mean live.
    // The returned handle and stack output pointer remain owned by this scope.
    unsafe {
        let process = OpenProcess(QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return GetLastError() != INVALID_PARAMETER;
        }
        let mut code = 0;
        let queried = GetExitCodeProcess(process, &mut code);
        CloseHandle(process);
        queried == 0 || code == STILL_ACTIVE
    }
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn pid_alive(_pid: u32) -> bool {
    true
}

/// Recursively sum numeric leaves so per-step provider usage aggregates across a
/// run regardless of provider field names (`input_tokens` vs `prompt_tokens`, or
/// nested `*_details`). Non-numeric leaves take the latest value.
/// The newest operator compaction request that no settled attempt has answered.
fn pending_compaction(
    conn: &Connection,
    session: &str,
) -> Result<Option<PendingCompaction>, Error> {
    let requested: Option<(u64, String)> = conn
        .query_row(
            "SELECT seq,data FROM engine_event WHERE session_id=?1 AND kind='compaction.requested' ORDER BY seq DESC LIMIT 1",
            [session],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((seq, data)) = requested else {
        return Ok(None);
    };
    let settled: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM engine_event WHERE session_id=?1 AND kind='compaction.settled' AND json_extract(data,'$.request_seq')=?2)",
        params![session, seq],
        |row| row.get(0),
    )?;
    if settled {
        return Ok(None);
    }
    let data: Value = serde_json::from_str(&data)?;
    Ok(Some(PendingCompaction {
        seq,
        through: data["through"].as_u64(),
        focus: data["focus"].as_str().map(str::to_owned),
    }))
}

/// The durable operator request the drain reads at a settled boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCompaction {
    /// The `compaction.requested` event that no attempt has answered yet.
    pub seq: u64,
    pub through: Option<u64>,
    pub focus: Option<String>,
}

/// What a retention target may be: enough text to name what matters, not a
/// second transcript. Refused rather than truncated, so an operator sees a
/// request that was not honoured exactly as asked.
pub const MAX_COMPACTION_FOCUS_CHARS: usize = 2_000;

fn normalize_scope(
    mut scope: crate::protocol::CompactScope,
) -> Result<crate::protocol::CompactScope, Error> {
    scope.focus = match scope.focus {
        Some(focus) => {
            let focus = focus.trim();
            if focus.is_empty() {
                return Err(Error::Invalid("compaction focus is empty".into()));
            }
            if focus.chars().count() > MAX_COMPACTION_FOCUS_CHARS {
                return Err(Error::Invalid(format!(
                    "compaction focus exceeds {MAX_COMPACTION_FOCUS_CHARS} characters"
                )));
            }
            Some(focus.to_owned())
        }
        None => None,
    };
    Ok(scope)
}

fn merge_usage(acc: &mut Value, next: &Value) {
    match next {
        Value::Object(update) => {
            if !acc.is_object() {
                *acc = Value::Object(serde_json::Map::new());
            }
            let current = acc.as_object_mut().expect("object");
            for (key, value) in update {
                // Raw provider payloads are audit-only; counting them would
                // double every normalized number.
                if key == crate::usage::PROVIDER_METADATA {
                    current.insert(key.clone(), value.clone());
                    continue;
                }
                merge_usage(current.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
        Value::Number(update) => {
            let sum = acc.as_number().cloned().and_then(|current| {
                if let (Some(left), Some(right)) = (current.as_i64(), update.as_i64()) {
                    Some(json!(left + right))
                } else {
                    match (current.as_f64(), update.as_f64()) {
                        (Some(left), Some(right)) => Some(json!(left + right)),
                        _ => None,
                    }
                }
            });
            *acc = sum.unwrap_or_else(|| next.clone());
        }
        _ => *acc = next.clone(),
    }
}

/// Shared terminal settle for `finish_job`/`finish_job_quiet`. With `admit`,
/// a durable steer input tells the model the job finished and points at
/// `job_status`; otherwise the caller owns the follow-up notice.
fn finish_job_tx(
    tx: &Transaction<'_>,
    session: &str,
    id: &str,
    state: &str,
    result: String,
    admit: bool,
) -> Result<Option<Admission>, Error> {
    if tx.execute("UPDATE engine_job SET state=?3,result=?4 WHERE id=?1 AND session_id=?2 AND state IN ('queued','running')",params![id,session,state,result])?!=1{return Err(Error::Invalid("job is not active".into()));}
    append(
        tx,
        session,
        "job.finished",
        json!({"job_id":id,"state":state}),
    )?;
    if !admit {
        return Ok(None);
    }
    let admission = admit_input(tx, &Input {
agent_references: Default::default(),
command: None,
        session_id: session.to_owned(),
        input_id: format!("job:{id}:finished"),
        prompt: format!("Background job {id} finished with state {state}. Read its stored result with job_status and continue eligible work."),
        delivery: Delivery::Steer,
    }, None, &[])?;
    Ok(Some(admission))
}

pub(crate) fn admit_input(
    tx: &Transaction<'_>,
    input: &Input,
    root: Option<&str>,
    attachments: &[Attachment],
) -> Result<Admission, Error> {
    if input.session_id.is_empty()
        || input.input_id.is_empty()
        || (input.prompt.is_empty()
            && attachments.is_empty()
            && input.command.is_none()
            && input.agent_references.mentions.is_empty())
        || input.session_id.len() > 256
        || input.input_id.len() > 256
        || input.prompt.len() > 1024 * 1024
    {
        return Err(Error::Invalid(
            "session_id, input_id and prompt must be nonempty".into(),
        ));
    }
    if let Some(command) = &input.command {
        command.validate()?;
    }
    input.agent_references.validate()?;
    let serialized = serde_json::to_string(attachments)?;
    let existing: Option<(String, String, String, u64, String, Option<String>)> = tx
        .query_row(
            "SELECT session_id,prompt,delivery,admitted_seq,state,attachments FROM engine_input WHERE id=?1",
            [&input.input_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .optional()?;
    let delivery = match input.delivery {
        Delivery::Steer => "steer",
        Delivery::Queue => "queue",
    };
    if let Some((session, prompt, mode, _, state, stored)) = &existing {
        // A cancelled admission identity is dead. Re-admitting it would either
        // resurrect a prompt the operator dropped or report a receipt whose
        // prompt never runs, so it conflicts like any other reused identity.
        if state == "cancelled" {
            return Err(Error::AdmissionConflict(format!(
                "{} exists as cancelled",
                input.input_id
            )));
        }
        if serde_json::to_value(crate::session_command::for_input(
            tx,
            session,
            &input.input_id,
        )?)? != serde_json::to_value(&input.command)?
        {
            return Err(Error::AdmissionConflict(format!(
                "{} exists with a different command",
                input.input_id
            )));
        }
        if crate::session_agent::input_references(tx, session, &input.input_id)?
            != input.agent_references
        {
            return Err(Error::AdmissionConflict(format!(
                "{} exists with different agent references",
                input.input_id
            )));
        }
        let stored = stored.clone().unwrap_or_else(|| "[]".into());
        if session != &input.session_id
            || prompt != &input.prompt
            || mode != delivery
            || stored != serialized
        {
            return Err(Error::AdmissionConflict(format!(
                "{} exists with a different {}",
                input.input_id,
                match (
                    session != &input.session_id,
                    prompt != &input.prompt,
                    mode != delivery,
                    stored != serialized
                ) {
                    (true, _, _, _) => "session",
                    (_, true, _, _) => "prompt",
                    (_, _, true, _) => "delivery mode",
                    _ => "attachments",
                }
            )));
        }
    }
    tx.execute(
        "INSERT OR IGNORE INTO engine_session(id) VALUES(?1)",
        [&input.session_id],
    )?;
    if let Some(root) = root {
        let placement: Option<String> = tx
            .query_row(
                "SELECT root FROM engine_location WHERE session_id=?1",
                [&input.session_id],
                |row| row.get(0),
            )
            .optional()?;
        if placement.is_some_and(|placement| placement != root) {
            return Err(Error::Conflict);
        }
        tx.execute(
            "INSERT OR IGNORE INTO engine_location VALUES(?1,?2)",
            params![input.session_id, root],
        )?;
    }
    if let Some((_, _, _, seq, state, _)) = existing {
        return Ok(Admission {
            input_id: input.input_id.clone(),
            admitted_seq: seq,
            duplicate: true,
            pending: state == "pending",
        });
    }
    let mut data = json!({"input_id":input.input_id,"delivery":delivery,"prompt":input.prompt});
    if !attachments.is_empty() {
        data["attachments"] = serde_json::to_value(attachments)?;
    }
    if let Some(command) = &input.command {
        data["command"] = serde_json::to_value(command)?;
    }
    if !input.agent_references.is_empty() {
        data["agent_references"] = serde_json::to_value(&input.agent_references)?;
    }
    let event = append(tx, &input.session_id, "input.admitted", data)?;
    tx.execute(
        "INSERT INTO engine_input(id,session_id,prompt,delivery,state,admitted_seq,attachments) VALUES(?1,?2,?3,?4,'pending',?5,?6)",
        params![
            input.input_id,
            input.session_id,
            input.prompt,
            delivery,
            event.seq,
            serialized
        ],
    )?;
    Ok(Admission {
        input_id: input.input_id.clone(),
        admitted_seq: event.seq,
        duplicate: false,
        pending: true,
    })
}

/// One write transaction at a time across every process on this store. SQLite's
/// own write lock still surfaces `database is locked` under contention
/// (snapshot upgrades, checkpoint interactions, and a busy handler that is not
/// consulted on every path), so writers queue on an OS file lock before touching
/// the database. Readers never take it.
static WRITE_LOCKS: OnceLock<Mutex<HashMap<String, Arc<std::fs::File>>>> = OnceLock::new();

fn write_lock(path: &str) -> Result<Arc<std::fs::File>, Error> {
    let mut locks = WRITE_LOCKS
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| Error::Busy)?;
    if let Some(lock) = locks.get(path) {
        return Ok(lock.clone());
    }
    let lock = Arc::new(
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(format!("{path}.engine-write-lock"))?,
    );
    locks.insert(path.to_owned(), lock.clone());
    Ok(lock)
}

/// Releases the cross-process write lock when the transaction ends. The cached
/// file handle outlives a single transaction, so the lock is released explicitly
/// rather than by closing the descriptor.
struct WriteLock(Arc<std::fs::File>);

impl Drop for WriteLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&*self.0);
    }
}

/// A write transaction holding the cross-process write lock.
pub(crate) struct WriteTx<'a> {
    tx: Transaction<'a>,
    _lock: WriteLock,
    ledger_path: std::path::PathBuf,
    started: std::time::Instant,
}

impl<'a> WriteTx<'a> {
    pub(crate) fn commit(self) -> Result<(), Error> {
        let WriteTx {
            tx,
            _lock,
            ledger_path,
            started,
        } = self;
        tx.commit()?;
        // Every other writer waits on this lock, so a transaction this slow is
        // the reason a turn elsewhere might have stalled; it leaves a trace that
        // names the ledger. The WAL merge is not part of a commit any more: a
        // checkpoint takes SQLite's WAL write lock, which is exactly what every
        // other writer and every lease renewal need, so it runs on its own timer.
        let elapsed = started.elapsed();
        if elapsed >= SLOW_WRITE {
            crate::diagnostics::warn(
                "slow write transaction",
                &[
                    ("ledger", ledger_path.display().to_string()),
                    ("elapsed_ms", elapsed.as_millis().to_string()),
                ],
            );
        }
        Ok(())
    }
}

/// How long a write transaction may hold the cross-process lock before it is
/// worth a diagnostics line.
const SLOW_WRITE: std::time::Duration = std::time::Duration::from_secs(1);

/// WAL bytes worth merging back into the ledger. Below this the frames are cheap
/// for any reader to follow, and a merge would be pure overhead.
const WAL_MERGE_BYTES: u64 = 8 * 1024 * 1024;

/// How long a lease renewal waits for the write lock. Two lease intervals is
/// the point at which the claim lapses, so this window is the longest a renewal
/// can wait without changing the meaning of the claim.
const RENEWAL_BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(55);

impl Store {
    /// Merge committed WAL frames into the ledger when they have grown enough to
    /// matter. A serve process holds its WAL open indefinitely, so without this
    /// the WAL grows unbounded and independent readers (external `session list`,
    /// `sqlite3` on the ledger, the acceptance harness) fall behind it. PASSIVE
    /// merges frames without blocking readers and never truncates; a failed
    /// checkpoint only delays visibility without losing data.
    ///
    /// A checkpoint holds SQLite's WAL write lock while it copies frames. Doing
    /// this after every commit therefore serialized every other writer — and
    /// every lease renewal — behind a pass over the whole ledger, which is what
    /// ended healthy turns. The runtime calls this on a timer instead.
    pub async fn checkpoint_wal(&self) -> Result<(), Error> {
        let path = (*self.path).clone();
        let wal = std::path::PathBuf::from(format!("{}-wal", path.display()));
        if std::fs::metadata(&wal).map(|meta| meta.len()).unwrap_or(0) < WAL_MERGE_BYTES {
            return Ok(());
        }
        tokio::task::spawn_blocking(move || {
            let conn = rusqlite::Connection::open_with_flags(
                &path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
            )?;
            let _ = conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()));
            Ok(())
        })
        .await
        .map_err(|_| Error::Closed)?
    }
}

impl<'a> std::ops::Deref for WriteTx<'a> {
    type Target = Transaction<'a>;
    fn deref(&self) -> &Self::Target {
        &self.tx
    }
}

pub(crate) fn write_tx(conn: &mut Connection) -> Result<WriteTx<'_>, Error> {
    let path = conn.path().ok_or_else(|| {
        Error::Io(std::io::Error::other(
            "store opened without a database path",
        ))
    })?;
    let lock = write_lock(path)?;
    FileExt::lock_exclusive(&*lock)?;
    let ledger_path = std::path::PathBuf::from(path);
    match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(tx) => Ok(WriteTx {
            tx,
            _lock: WriteLock(lock),
            ledger_path,
            started: std::time::Instant::now(),
        }),
        Err(error) => {
            let _ = FileExt::unlock(&*lock);
            Err(error.into())
        }
    }
}

/// The last `limit` characters of `text`, for a one-line preview.
fn tail(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_string();
    }
    text.chars().skip(count - limit).collect()
}

pub(crate) fn append(
    tx: &Transaction<'_>,
    session: &str,
    kind: &str,
    data: Value,
) -> Result<Event, Error> {
    append_at(tx, session, kind, data, Some(now_ms()))
}

/// Reject a write from a writer whose Session lease was superseded. The check
/// belongs inside the caller's transaction: a claim that arrives concurrently
/// then either precedes the fence (and fails here) or follows the commit.
pub(crate) fn require_lease(
    tx: &Transaction<'_>,
    session: &str,
    lease: &SessionLease,
) -> Result<(), Error> {
    if lease.session != session {
        return Err(Error::Fenced);
    }
    let epoch: Option<i64> = tx
        .query_row(
            "SELECT epoch FROM engine_lease WHERE session_id=?1",
            [session],
            |row| row.get(0),
        )
        .optional()?;
    if epoch != Some(lease.epoch as i64) {
        return Err(Error::Fenced);
    }
    Ok(())
}

pub(crate) fn append_fenced(
    tx: &Transaction<'_>,
    session: &str,
    kind: &str,
    data: Value,
    lease: &SessionLease,
) -> Result<Event, Error> {
    require_lease(tx, session, lease)?;
    append(tx, session, kind, data)
}

pub(crate) fn append_at(
    tx: &Transaction<'_>,
    session: &str,
    kind: &str,
    mut data: Value,
    recorded_at_ms: Option<u64>,
) -> Result<Event, Error> {
    // Oversized values move to blob files before the row is written, so the
    // ledger never grows because one turn carried a document (DATA-04). The
    // blob directory is derived from the connection's own ledger path, which
    // keeps every append call site unchanged.
    let mut blob_root = None;
    if let Some(path) = tx.path() {
        let root = crate::blob::root_for(std::path::Path::new(path));
        crate::blob::externalize(&mut data, &root)
            .map_err(|error| Error::Invalid(format!("blob write failed: {error}")))?;
        blob_root = Some(root);
    }
    let seq: u64 = tx.query_row(
        "UPDATE engine_session SET next_seq=next_seq+1 WHERE id=?1 RETURNING next_seq",
        [session],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO engine_event(session_id,seq,kind,data,recorded_at_ms) VALUES(?1,?2,?3,?4,?5)",
        params![
            session,
            seq,
            kind,
            serde_json::to_string(&data)?,
            recorded_at_ms
        ],
    )?;
    // The row keeps the references; the returned Event rehydrates, because it
    // feeds in-process broadcasts and callers that read the payload directly.
    // Only storage sees the reference form.
    if let Some(root) = blob_root {
        crate::blob::rehydrate(&mut data, &root);
    }
    Ok(Event {
        session_id: session.into(),
        seq,
        kind: kind.into(),
        data,
        recorded_at_ms,
    })
}

fn project_message(
    tx: &Transaction<'_>,
    session: &str,
    role: &str,
    content: Value,
    checkpoint: Option<&str>,
    anchor: Option<u64>,
) -> Result<Event, Error> {
    project_message_at(
        tx,
        session,
        role,
        content,
        checkpoint,
        anchor,
        Some(now_ms()),
    )
}

fn project_message_at(
    tx: &Transaction<'_>,
    session: &str,
    role: &str,
    content: Value,
    checkpoint: Option<&str>,
    anchor: Option<u64>,
    recorded_at_ms: Option<u64>,
) -> Result<Event, Error> {
    // The anchor binds a committed assistant message to the step that streamed
    // it, so a client can move its live part onto the committed id. Other
    // roles have no anchor and omit the field.
    let payload = match anchor {
        Some(anchor) => {
            json!({"role":role,"content":content,"checkpoint":checkpoint,"anchor_seq":anchor})
        }
        None => json!({"role":role,"content":content,"checkpoint":checkpoint}),
    };
    let event = append_at(tx, session, "message.committed", payload, recorded_at_ms)?;
    tx.execute(
        "INSERT INTO engine_message(session_id,seq,role,content,checkpoint,recorded_at_ms,kind) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            session,
            event.seq,
            role,
            serde_json::to_string(&content)?,
            checkpoint,
            event.recorded_at_ms,
            event.kind
        ],
    )?;
    refresh_preview(tx, session, &content)?;
    Ok(event)
}

fn reconcile_tools(tx: &Transaction<'_>, session: &str, run: &str) -> Result<(), Error> {
    crate::question::reconcile(tx, session, run)?;
    crate::product_permission_request::cancel_pending(tx, session, run, None)?;
    let inputs: Vec<(String, String)> = {
        let mut stmt=tx.prepare("SELECT input,state FROM engine_tool WHERE run_id=?1 AND state IN ('planned','dispatched')")?;
        let rows = stmt.query_map([run], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    let answered: std::collections::HashSet<String> = {
        // One pass over the Session's messages answers every pending call.
        // Asking per call re-parsed the whole transcript: on a 13,612-message
        // Session that was 1.9 s per call inside the write transaction that
        // holds the cross-process lock.
        let mut stmt = tx.prepare(
            "SELECT json_extract(p.value,'$.tool_use_id') FROM engine_message m, \
             json_each(m.content) p WHERE m.session_id=?1 \
               AND json_extract(p.value,'$.type')='tool_result'",
        )?;
        let rows = stmt.query_map([session], |row| row.get::<_, Option<String>>(0))?;
        let mut ids = std::collections::HashSet::new();
        for row in rows {
            if let Some(id) = row? {
                ids.insert(id);
            }
        }
        ids
    };
    let mut results = Vec::new();
    for (input, state) in inputs {
        let data: Value = serde_json::from_str(&input)?;
        if let Some(id) = data["provider_id"].as_str() {
            if answered.contains(id) {
                continue;
            }
            let reason = if state == "planned" {
                "Execution stopped before dispatch; no tool operation was started."
            } else {
                "Execution interrupted; outcome unknown. Do not automatically repeat side effects."
            };
            results.push(
                json!({"type":"tool_result","tool_use_id":id,"content":reason,"is_error":true}),
            );
        }
    }
    if !results.is_empty() {
        project_message(tx, session, "user", Value::Array(results), None, None)?;
    }
    tx.execute(
        "UPDATE engine_tool SET state='not_executed' WHERE run_id=?1 AND state='planned'",
        [run],
    )?;
    cancel_approvals(tx, session, run, None)
}

// Tool and run settlement share the same approval boundary. A late reply must
// not create authority for a call that already has a durable result.
fn cancel_approvals(
    tx: &Transaction<'_>,
    session: &str,
    run: &str,
    call: Option<&str>,
) -> Result<(), Error> {
    let approvals: Vec<String> = {
        let mut statement = tx.prepare(
            "SELECT id FROM engine_approval WHERE run_id=?1 AND state='pending' AND (?2 IS NULL OR call_id=?2)",
        )?;
        let rows = statement.query_map(params![run, call], |row| row.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    for id in approvals {
        tx.execute(
            "UPDATE engine_approval SET state='cancelled' WHERE id=?1",
            [&id],
        )?;
        tx.execute(
            "DELETE FROM engine_permission_request_scope WHERE request_id=?1",
            [&id],
        )?;
        append(
            tx,
            session,
            "approval.resolved",
            json!({"request_id":id,"state":"cancelled"}),
        )?;
    }
    Ok(())
}

pub(crate) fn projected(
    tx: &Transaction<'_>,
    session: &str,
    cursor: u64,
    skip_transferred: bool,
) -> Result<Vec<Value>, Error> {
    // Read the Session's identity journal once. Looking each message's identity
    // up separately scanned every event of the Session per message, which made a
    // long transcript's snapshot quadratic: 1,124 messages over 7,227 events took
    // 2.8 s, and every TUI re-hydration paid it again.
    let profiles = assistant_profiles(tx, session)?;
    let mut stmt=tx.prepare("SELECT m.seq,m.role,m.content,m.checkpoint,m.recorded_at_ms FROM engine_message m WHERE m.session_id=?1 AND m.seq<=?2 AND m.reverted=0
        AND (?3=0 OR NOT EXISTS(SELECT 1 FROM engine_transfer_message t JOIN engine_transfer_import i ON i.id=t.import_id WHERE i.session_id=m.session_id AND t.seq=m.seq)) ORDER BY m.seq LIMIT 20001")?;
    let mut rows = stmt.query(params![session, cursor, skip_transferred])?;
    let mut messages = Vec::new();
    let mut bytes = 0;
    while let Some(row) = rows.next()? {
        let content: String = row.get(2)?;
        bytes += content.len();
        // The projection must carry a whole Session for a snapshot or fork:
        // a 1M-token Session serializes to roughly 4-6 MB of content, so the
        // bound only exists to stop runaway payloads, not to cap legitimate
        // large Sessions.
        if bytes > 64 * 1024 * 1024 || messages.len() >= 20_000 {
            return Err(Error::Invalid(
                "projection exceeds snapshot/fork limit".into(),
            ));
        }
        let seq = row.get::<_, u64>(0)?;
        let mut message = json!({"seq":seq,"role":row.get::<_,String>(1)?,"content":serde_json::from_str::<Value>(&content)?,"checkpoint":row.get::<_,Option<String>>(3)?,"recorded_at_ms":row.get::<_,Option<u64>>(4)?});
        if let Some(profile) = profiles.get(&seq) {
            message["identity"] = profile.clone();
        }
        messages.push(message);
    }
    Ok(messages)
}

/// The newest readable text in a Session, for catalog previews. The last
/// messages' text parts win; a trailing tool-only turn is skipped so the
/// preview keeps saying what the conversation last said. The bound matches
/// the inbox preview: 200 characters plus a truncation flag.
fn metadata_preview(conn: &Connection, session: &str) -> Result<Option<Value>, Error> {
    let mut stmt = conn.prepare(
        "SELECT m.content FROM engine_message m WHERE m.session_id=?1 AND m.reverted=0 \
         AND NOT EXISTS(SELECT 1 FROM engine_transfer_message t JOIN engine_transfer_import i ON i.id=t.import_id WHERE i.session_id=m.session_id AND t.seq=m.seq) \
         ORDER BY m.seq DESC LIMIT 20",
    )?;
    let rows = stmt.query_map([session], |row| row.get::<_, String>(0))?;
    for row in rows {
        let content = row?;
        let Ok(content) = serde_json::from_str::<Value>(&content) else {
            continue;
        };
        if let Some(preview) = preview_of(&content) {
            return Ok(Some(preview));
        }
    }
    Ok(None)
}

/// The catalog line one message's own parts earn, or `None` when it carries
/// no visible text. Whitespace collapses so the list row stays one line, and
/// the bound matches the inbox preview: 200 characters plus a flag.
fn preview_of(content: &Value) -> Option<Value> {
    let parts = content.as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut text = String::new();
    for part in parts
        .iter()
        .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|part| part.get("text").and_then(Value::as_str))
    {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(part);
    }
    let mut collapsed = String::new();
    for word in text.split_whitespace() {
        if !collapsed.is_empty() {
            collapsed.push(' ');
        }
        collapsed.push_str(word);
    }
    if collapsed.is_empty() {
        return None;
    }
    const LIMIT: usize = 200;
    let truncated = collapsed.chars().count() > LIMIT;
    let text: String = if truncated {
        collapsed.chars().take(LIMIT).collect()
    } else {
        collapsed
    };
    Some(json!({"text":text,"truncated":truncated}))
}

/// Keep one Session's catalog line. The row is what every later catalog read
/// shows, so a store whose cache is cold never scans message content again.
fn store_preview(conn: &Connection, session: &str, preview: Option<&Value>) -> Result<(), Error> {
    let Some(preview) = preview else {
        conn.execute("DELETE FROM engine_preview WHERE session_id=?1", [session])?;
        return Ok(());
    };
    let text = preview
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let truncated = preview
        .get("truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    conn.execute(
        "INSERT INTO engine_preview(session_id,text,truncated) VALUES(?1,?2,?3) \
         ON CONFLICT(session_id) DO UPDATE SET text=excluded.text,truncated=excluded.truncated",
        params![session, text, truncated],
    )?;
    Ok(())
}

/// The line the write path kept for one Session, which is what a list or a
/// snapshot shows. A store written before the preview table existed has no
/// row; the migration fills those once, so `None` means the Session has no
/// readable text.
fn stored_preview(conn: &Connection, session: &str) -> Result<Option<Value>, Error> {
    let preview = conn
        .query_row(
            "SELECT text,truncated FROM engine_preview WHERE session_id=?1",
            [session],
            |row| {
                Ok(json!({
                    "text": row.get::<_, String>(0)?,
                    "truncated": row.get::<_, bool>(1)?,
                }))
            },
        )
        .optional()?;
    Ok(preview)
}

/// The catalog line a message just committed earns. A message without visible
/// text leaves the preview where it was, so a trailing tool-only turn keeps
/// saying what the conversation last said.
pub(crate) fn refresh_preview(
    conn: &Connection,
    session: &str,
    content: &Value,
) -> Result<(), Error> {
    match preview_of(content) {
        Some(preview) => store_preview(conn, session, Some(&preview)),
        None => Ok(()),
    }
}

/// Rewrite a Session's preview from its own history, for the paths that change
/// which messages are visible: a revert, a cleared history, or the first read
/// of a store written before the preview table existed.
pub(crate) fn recompute_preview(conn: &Connection, session: &str) -> Result<(), Error> {
    let preview = metadata_preview(conn, session)?;
    store_preview(conn, session, preview.as_ref())
}

/// Every assistant identity in one pass, keyed by the message it belongs to.
/// A duplicate keeps the earliest event, matching the `ORDER BY seq LIMIT 1`
/// lookup this replaces.
fn assistant_profiles(tx: &Transaction<'_>, session: &str) -> Result<HashMap<u64, Value>, Error> {
    let mut stmt = tx.prepare(
        "SELECT data FROM engine_event WHERE session_id=?1 AND kind='assistant.identity' ORDER BY seq",
    )?;
    let rows = stmt.query_map([session], |row| row.get::<_, String>(0))?;
    let mut profiles = HashMap::new();
    for row in rows {
        let data: Value = serde_json::from_str(&row?)?;
        if let Some(seq) = data["assistant_seq"].as_u64() {
            profiles.entry(seq).or_insert(data);
        }
    }
    Ok(profiles)
}

fn assistant_profile(
    tx: &Transaction<'_>,
    session: &str,
    seq: u64,
) -> Result<Option<(Value, Option<u64>)>, Error> {
    let row: Option<(String, Option<u64>)> = tx.query_row(
        "SELECT data,recorded_at_ms FROM engine_event WHERE session_id=?1 AND kind='assistant.identity' AND json_extract(data,'$.assistant_seq')=?2 ORDER BY seq LIMIT 1",
        params![session,seq], |row| Ok((row.get(0)?,row.get(1)?)),
    ).optional()?;
    row.map(|(data, time)| Ok((serde_json::from_str(&data)?, time)))
        .transpose()
}

pub(crate) fn closed_prefix(messages: &[Value]) -> Result<(), Error> {
    let mut pending = std::collections::HashSet::new();
    let mut settled = std::collections::HashSet::new();
    for message in messages {
        track_tools(&mut pending, &mut settled, &message["content"])?;
    }
    if !pending.is_empty() {
        return Err(Error::Invalid("boundary has unresolved tool calls".into()));
    }
    Ok(())
}

pub(crate) fn track_tools(
    pending: &mut std::collections::HashSet<String>,
    settled: &mut std::collections::HashSet<String>,
    content: &Value,
) -> Result<(), Error> {
    for block in content
        .as_array()
        .ok_or_else(|| Error::Invalid("projected content".into()))?
    {
        match block["type"].as_str() {
            Some("tool_use") => {
                let id = block["id"]
                    .as_str()
                    .ok_or_else(|| Error::Invalid("tool id".into()))?;
                if !pending.insert(id.to_owned()) || pending.len() > 256 {
                    return Err(Error::Invalid(
                        "duplicate or excessive unresolved tool ids".into(),
                    ));
                }
            }
            Some("tool_result") => {
                let id = block["tool_use_id"]
                    .as_str()
                    .ok_or_else(|| Error::Invalid("tool result id".into()))?;
                // An interrupted turn could write the same answer twice: the
                // unexecuted-call path settles it and the run's reconciliation
                // then settles the still-planned call again. The repeat is
                // redundant, not an orphan; treating it as one used to make
                // every later compaction cut fail on that prefix.
                if pending.remove(id) {
                    settled.insert(id.to_owned());
                } else if !settled.contains(id) {
                    return Err(Error::Invalid("unmatched tool result".into()));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

impl Store {
    /// Record one turn's time-to-first-token. Wall-clock values never enter
    /// the event ledger — the blackbox replay pins journal payloads exactly
    /// and cannot reproduce them — so latencies live in this side table and
    /// surface only through `usage_report`.
    ///
    /// The billed turn settles into the same row first, so this has to write
    /// TTFT into an existing row: an `INSERT OR IGNORE` here was silently
    /// dropped and every turn reported a zero TTFT.
    pub async fn record_timing(
        &self,
        session: &str,
        run: &str,
        step: u64,
        ttft_ms: u64,
    ) -> Result<(), Error> {
        let (session, run) = (session.to_owned(), run.to_owned());
        self.call(move |conn| {
            conn.execute(
                "INSERT INTO engine_timing(session_id,run_id,step,ttft_ms) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(session_id,run_id,step) DO UPDATE SET ttft_ms=excluded.ttft_ms",
                params![session, run, step, ttft_ms],
            )?;
            Ok(())
        })
        .await
    }

    /// Wall-clock settle time of one billed turn, recorded when its `usage`
    /// event commits. It lives in the same side table as TTFT so replayed
    /// payloads stay free of wall-clock (ADR-15 recorded-time rule); rows for
    /// turns that predate the column keep a NULL and the projection degrades
    /// instead of fabricating a time.
    pub async fn record_turn_time(
        &self,
        session: &str,
        run: &str,
        step: u64,
        turn_ms: u64,
    ) -> Result<(), Error> {
        let (session, run) = (session.to_owned(), run.to_owned());
        self.call(move |conn| {
            conn.execute(
                "INSERT INTO engine_timing(session_id,run_id,step,ttft_ms,turn_ms) VALUES(?1,?2,?3,0,?4)
                 ON CONFLICT(session_id,run_id,step) DO UPDATE SET turn_ms=excluded.turn_ms",
                params![session, run, step, turn_ms],
            )?;
            Ok(())
        })
        .await
    }

    /// How long the tools this step dispatched took, recorded beside the step's
    /// own duration so a report can split model time from tool time.
    pub async fn record_tool_time(
        &self,
        session: &str,
        run: &str,
        step: u64,
        tool_ms: u64,
    ) -> Result<(), Error> {
        let (session, run) = (session.to_owned(), run.to_owned());
        self.call(move |conn| {
            conn.execute(
                "INSERT INTO engine_timing(session_id,run_id,step,ttft_ms,tool_ms) VALUES(?1,?2,?3,0,?4)
                 ON CONFLICT(session_id,run_id,step) DO UPDATE SET tool_ms=excluded.tool_ms",
                params![session, run, step, tool_ms],
            )?;
            Ok(())
        })
        .await
    }

    /// Critical-path sub-phase durations for one step, recorded in the
    /// `engine_timing` side table alongside TTFT, turn and tool durations so
    /// replayed event payloads stay free of wall-clock stamps.
    pub async fn record_timing_phases(
        &self,
        session: &str,
        run: &str,
        step: u64,
        phases: TimingPhases,
    ) -> Result<(), Error> {
        let cache_key = session.to_owned();
        let (session, run) = (session.to_owned(), run.to_owned());
        self.call(move |conn| {
            conn.execute(
                "INSERT INTO engine_timing(session_id,run_id,step,ttft_ms,assembly_ms,stream_ms,approval_ms,hook_ms,compact_ms)
                 VALUES(?1,?2,?3,0,?4,?5,?6,?7,?8)
                 ON CONFLICT(session_id,run_id,step) DO UPDATE SET
                   assembly_ms=COALESCE(excluded.assembly_ms,engine_timing.assembly_ms),
                   stream_ms=COALESCE(excluded.stream_ms,engine_timing.stream_ms),
                   approval_ms=COALESCE(excluded.approval_ms,engine_timing.approval_ms),
                   hook_ms=COALESCE(excluded.hook_ms,engine_timing.hook_ms),
                   compact_ms=COALESCE(excluded.compact_ms,engine_timing.compact_ms)",
                params![
                    session,
                    run,
                    step,
                    phases.assembly_ms,
                    phases.stream_ms,
                    phases.approval_ms,
                    phases.hook_ms,
                    phases.compact_ms,
                ],
            )?;
            Ok(())
        })
        .await?;
        self.usage_cache
            .lock()
            .expect("usage cache lock")
            .remove(&cache_key);
        Ok(())
    }

    /// Cache lineage and latency evidence for one session: billed token
    /// totals across every recorded turn, time-to-first-token stats, and the
    /// provider/model that served each turn (roadmap A5). Tokens and lineage
    /// come from the durable `usage` and `provider.started` rows; TTFT comes
    /// from the `engine_timing` side table, never from replayed payloads.
    /// Background delegations started by this Session. Synchronous delegations
    /// are omitted: their caller already received the final message.
    pub async fn subagents(&self, session: &str) -> Result<Vec<Value>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT kind,data,recorded_at_ms FROM engine_event WHERE session_id=?1 AND kind IN ('subagent_start','subagent_stop','subagent_backgrounded') ORDER BY seq",
            )?;
            let mut rows = stmt.query(params![session])?;
            let mut tasks: Vec<Value> = Vec::new();
            while let Some(row) = rows.next()? {
                let kind: String = row.get(0)?;
                let data: Value = serde_json::from_str(&row.get::<_, String>(1)?)?;
                let recorded_at_ms: Option<u64> = row.get(2)?;
                let Some(id) = data["subagent_id"].as_str() else {
                    continue;
                };
                if kind == "subagent_start" || kind == "subagent_backgrounded" {
                    if kind == "subagent_start" && data["background"] != true {
                        continue;
                    }
                    // One child is one row. A re-dispatch, or an adopted child
                    // delegated into again, records a second `subagent_start`
                    // for an id that already has a row, and the stop below only
                    // settles the first match: the duplicate stayed `running`
                    // forever and inflated every count that read this list.
                    if tasks
                        .iter()
                        .any(|task| task["id"].as_str() == Some(id))
                    {
                        continue;
                    }
                    // A running row carries its age: a child that is working and
                    // one that has gone silent look identical without it, and an
                    // orchestration waiting on the row cannot tell which it has
                    // (#2862).
                    let age_ms = recorded_at_ms.map(|started| {
                        now_ms().saturating_sub(started)
                    });
                    tasks.push(json!({
                        "id":id,
                        "session_id":id,
                        "description":data["description"].as_str().unwrap_or("subagent"),
                        "status":"running",
                        "text":Value::Null,
                        "started_at_ms":recorded_at_ms,
                        "age_ms":age_ms,
                        "background":true,
                        "auto_background":kind=="subagent_backgrounded",
                    }));
                    continue;
                }
                if let Some(task) = tasks
                    .iter_mut()
                    .find(|task| task["id"].as_str() == Some(id))
                {
                    task["status"] = json!(match data["reason"].as_str() {
                        Some("completed") => "completed",
                        Some("cancelled") => "cancelled",
                        Some("failed") => "failed",
                        _ => "interrupted",
                    });
                    task["text"] = json!(data["text"].as_str().unwrap_or(""));
                    // Why the child failed, when it did: a failed task has no
                    // report to return, so the cause is the whole answer.
                    task["message"] = json!(data["message"].as_str());
                }
            }
            Ok(tasks)
        })
        .await
    }

    /// The delegated Sessions this Session started that are still running, each
    /// named once.
    ///
    /// `subagents()` answers "what did this Session ask for": it rebuilds status
    /// from this Session's own event rows, so an adopted child keeps whatever
    /// lineage it was forked with, and a re-dispatch leaves a second start row.
    /// A waiting decision asks a different question — *is a child of mine still
    /// working* — so it reads the child's own lineage edge and answers each
    /// child once. Reading the other list answered 59 entries, mostly duplicates
    /// and mostly other Sessions' children, and the pause printed every id.
    pub async fn running_subagents(&self, session: &str) -> Result<Vec<String>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT e.data FROM engine_event e \
                 JOIN engine_lineage l ON l.session_id=json_extract(e.data,'$.subagent_id') \
                 WHERE e.session_id=?1 \
                   AND (e.kind='subagent_backgrounded' OR (e.kind='subagent_start' AND json_extract(e.data,'$.background')=1)) \
                   AND l.parent_session_id=?1 \
                   AND NOT EXISTS(SELECT 1 FROM engine_event s WHERE s.session_id=?1 \
                                  AND s.kind='subagent_stop' \
                                  AND json_extract(s.data,'$.subagent_id')=json_extract(e.data,'$.subagent_id') \
                                  AND s.seq>e.seq)",
            )?;
            let rows = stmt.query_map([session.as_str()], |row| row.get::<_, String>(0))?;
            let mut running = std::collections::BTreeSet::new();
            for row in rows {
                let data: Value = serde_json::from_str(&row?)?;
                if let Some(id) = data["subagent_id"].as_str() {
                    running.insert(id.to_owned());
                }
            }
            Ok(running.into_iter().collect())
        })
        .await
    }

    /// Continuation turns this Session was given since the operator last spoke.
    ///
    /// The continuation bound has to survive a run ending: a pause injects an
    /// engine message, that message starts the next drain, and a per-run counter
    /// starts over — which is how a churning loop bounded at 24 kept running to
    /// 48. Counting the durable `loop.continuation` rows after the newest
    /// operator promotion is monotonic across runs, so the bound cannot be
    /// escaped by restarting.
    pub async fn continuations_since_operator(&self, session: &str) -> Result<u64, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let count: u64 = conn.query_row(
                "SELECT COUNT(*) FROM engine_event
                 WHERE session_id=?1 AND kind='loop.continuation' AND seq > COALESCE((
                    SELECT MAX(seq) FROM engine_event
                    WHERE session_id=?1 AND kind='input.promoted'
                      AND json_extract(data,'$.input_id') NOT LIKE 'goal:%'
                      AND json_extract(data,'$.input_id') NOT LIKE 'loop-paused-%'
                      AND json_extract(data,'$.input_id') NOT LIKE 'task:%'
                 ), 0)",
                params![session],
                |row| row.get(0),
            )?;
            Ok(count)
        })
        .await
    }

    /// Whether this Session is parked on a pause only the operator can end.
    ///
    /// A pause used to be a message plus a per-run counter, so the message it
    /// injected started the next drain and the loop resumed with fresh counters:
    /// a churning task bounded at 24 reached 48 by restarting itself. A pause is
    /// therefore a durable fact that outlives the run, and only a promotion the
    /// operator caused clears it.
    pub async fn loop_paused_for_operator(&self, session: &str) -> Result<bool, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let paused: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_event
                 WHERE session_id=?1 AND kind='loop.stopped'
                   AND json_extract(data,'$.reason') IN ('flat','no-progress')
                   AND seq > COALESCE((
                    SELECT MAX(seq) FROM engine_event
                    WHERE session_id=?1 AND kind='input.promoted'
                      AND json_extract(data,'$.input_id') NOT LIKE 'goal:%'
                      AND json_extract(data,'$.input_id') NOT LIKE 'loop-paused-%'
                      AND json_extract(data,'$.input_id') NOT LIKE 'task:%'
                      AND (
                        -- The operator speaking, or any other external input,
                        -- always re-opens the loop.
                        (json_extract(data,'$.input_id') NOT LIKE 'monitor:%'
                         AND json_extract(data,'$.input_id') NOT LIKE 'watch:%'
                         AND json_extract(data,'$.input_id') NOT LIKE 'cron:%'
                         AND json_extract(data,'$.input_id') NOT LIKE 'wakeup:%')
                        -- A background notice re-opens only the first round of
                        -- one unchanged list. Without that bound a Session that
                        -- was really waiting emitted a text-only reply per
                        -- notice for hours: 94 of them and 76 continuations in
                        -- eight hours (#2948).
                        OR COALESCE((SELECT json_extract(blocked.data,'$.round')
                                     FROM engine_event blocked
                                     WHERE blocked.session_id=?1
                                       AND blocked.kind='loop.blocked'
                                     ORDER BY blocked.seq DESC LIMIT 1), 0) < 2
                      )
                 ), 0))",
                params![session],
                |row| row.get(0),
            )?;
            Ok(paused)
        })
        .await
    }

    /// The net-benefit settlements one parent run has recorded (AGT-03). The
    /// delegation gate reads this ledger: a rework settlement — the same task
    /// paid for twice — closes further delegation for the run.
    pub async fn delegation_settlements(
        &self,
        session: &str,
        run_id: &str,
    ) -> Result<Vec<Value>, Error> {
        let (session, run_id) = (session.to_owned(), run_id.to_owned());
        self.call(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT data FROM engine_event WHERE session_id=?1 AND kind='delegation.settled' AND json_extract(data,'$.run_id')=?2 ORDER BY seq",
            )?;
            let rows = stmt.query_map(params![session, run_id], |row| row.get::<_, String>(0))?;
            let mut settlements = Vec::new();
            for data in rows {
                settlements.push(serde_json::from_str(&data?)?);
            }
            Ok(settlements)
        })
        .await
    }

    /// What one accounting window of a Session has spent (COST-02).
    ///
    /// `after_seq` opens the window: `0` is the whole Session, and a Goal's
    /// revision is the work done under that Goal. The counters come from the
    /// ledger's own `usage` events, so a budget survives restarts and new
    /// messages instead of resetting with the process.
    pub(crate) async fn spend(
        &self,
        session: &str,
        after_seq: u64,
    ) -> Result<crate::budget::Spend, Error> {
        let (session, after_seq) = (session.to_owned(), after_seq as i64);
        self.call(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT data,recorded_at_ms FROM engine_event WHERE session_id=?1 AND kind='usage' AND seq>?2 ORDER BY seq",
            )?;
            let mut rows = stmt.query(params![session, after_seq])?;
            let mut spend = crate::budget::Spend::default();
            while let Some(row) = rows.next()? {
                let data: Value = serde_json::from_str(&row.get::<_, String>(0)?)?;
                spend.observe(&data, row.get::<_, Option<u64>>(1)?);
            }
            Ok(spend)
        })
        .await
    }

    /// When one event was recorded, which is when a Goal's budget window
    /// opened: a Goal budget counts the time since the model stated it.
    pub(crate) async fn event_time(&self, session: &str, seq: u64) -> Result<Option<u64>, Error> {
        let (session, seq) = (session.to_owned(), seq as i64);
        self.call(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT recorded_at_ms FROM engine_event WHERE session_id=?1 AND seq=?2",
                    params![session, seq],
                    |row| row.get::<_, Option<u64>>(0),
                )
                .optional()?
                .flatten())
        })
        .await
    }

    pub async fn usage_report(&self, session: &str) -> Result<Value, Error> {
        // A report that would scan the same events returns the same result:
        // skip the scan when the journal has not grown since the last call.
        // The sidebar refreshes on a throttle while a turn runs, and each of
        // those refreshes used to re-parse the whole journal.
        let cached = {
            let cache = self.usage_cache.lock().expect("usage cache lock");
            cache
                .get(session)
                .map(|(seq, report)| (*seq, report.clone()))
        };
        if let Some((last_seq, report)) = cached {
            let probe = session.to_owned();
            let stale = self
                .call(move |conn| {
                    conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM engine_event WHERE session_id=?1 AND seq>?2)",
                        rusqlite::params![probe, last_seq],
                        |row| row.get::<_, i64>(0).map(|v| v != 0),
                    )
                    .map_err(Error::from)
                })
                .await
                .unwrap_or(true);
            if !stale {
                return Ok(report);
            }
        }
        let session = session.to_owned();
        let probe = session.clone();
        let report = self.call(move |conn| {
            let mut turns = 0u64;
            let mut partial_turns = 0u64;
            // The newest usage event that carried the window the turn was
            // planned against and the occupancy it planned for: the "how full
            // is this Session's context" read, at the granularity of the last
            // provider turn. Older events are overwritten, so a compaction or
            // a trim shows up the next time a turn settles.
            let mut context = json!(null);
            // The sequence of the usage event that set `context`. An explicit
            // clear later in the journal supersedes that reading.
            let mut context_seq = 0u64;
            let mut tokens = json!({"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"nonCached":0,"reasoning":0});
            let mut coverage = json!({"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"nonCached":0,"reasoning":0});
            let mut requests = 0u64;
            let mut invalid_cache_rows = 0u64;
            let mut changes = std::collections::BTreeMap::<String,u64>::new();
            // The same observations rolled up by what they mean, plus the most
            // recent one: `observedChanges` stays the precise field-level
            // record, this is the row a person can read.
            let mut invalidation_causes = std::collections::BTreeMap::<String,u64>::new();
            let mut last_invalidation: Option<(u64,String)> = None;
            let mut histories = std::collections::BTreeMap::<String,u64>::new();
            let turn_ms: std::collections::HashMap<(String, String), u64> = {
                let mut stmt = conn.prepare(
                    "SELECT run_id,step,turn_ms FROM engine_timing WHERE session_id=?1 AND turn_ms IS NOT NULL",
                )?;
                let mut rows = stmt.query(params![session])?;
                let mut values = std::collections::HashMap::new();
                while let Some(row) = rows.next()? {
                    values.insert(
                        (row.get::<_, String>(0)?, row.get::<_, u64>(1)?.to_string()),
                        row.get::<_, u64>(2)?,
                    );
                }
                values
            };
            let tool_ms: std::collections::HashMap<(String, String), u64> = {
                let mut stmt = conn.prepare(
                    "SELECT run_id,step,tool_ms FROM engine_timing WHERE session_id=?1 AND tool_ms IS NOT NULL",
                )?;
                let mut rows = stmt.query(params![session])?;
                let mut values = std::collections::HashMap::new();
                while let Some(row) = rows.next()? {
                    values.insert(
                        (row.get::<_, String>(0)?, row.get::<_, u64>(1)?.to_string()),
                        row.get::<_, u64>(2)?,
                    );
                }
                values
            };
            let ttft: Vec<u64> = {
                let mut stmt = conn.prepare(
                    "SELECT ttft_ms FROM engine_timing WHERE session_id=?1 ORDER BY run_id,step",
                )?;
                let mut rows = stmt.query(params![session])?;
                let mut values = Vec::new();
                while let Some(row) = rows.next()? {
                    values.push(row.get::<_, u64>(0)?);
                }
                values
            };
            // Per-turn TTFT keyed like `turn_ms`, so the detail rows can carry
            // the latency next to each model's usage.
            let ttft_by_turn: std::collections::HashMap<(String, String), u64> = {
                let mut stmt = conn.prepare(
                    "SELECT run_id,step,ttft_ms FROM engine_timing WHERE session_id=?1 AND ttft_ms > 0",
                )?;
                let mut rows = stmt.query(params![session])?;
                let mut values = std::collections::HashMap::new();
                while let Some(row) = rows.next()? {
                    values.insert(
                        (row.get::<_, String>(0)?, row.get::<_, u64>(1)?.to_string()),
                        row.get::<_, u64>(2)?,
                    );
                }
                values
            };
            let timing_phases: std::collections::HashMap<(String, String), TimingPhases> = {
                let mut stmt = conn.prepare(
                    "SELECT run_id,step,assembly_ms,stream_ms,approval_ms,hook_ms,compact_ms FROM engine_timing WHERE session_id=?1",
                )?;
                let mut rows = stmt.query(params![session])?;
                let mut values = std::collections::HashMap::new();
                while let Some(row) = rows.next()? {
                    values.insert(
                        (row.get::<_, String>(0)?, row.get::<_, u64>(1)?.to_string()),
                        TimingPhases {
                            assembly_ms: row.get::<_, Option<u64>>(2)?,
                            stream_ms: row.get::<_, Option<u64>>(3)?,
                            approval_ms: row.get::<_, Option<u64>>(4)?,
                            hook_ms: row.get::<_, Option<u64>>(5)?,
                            compact_ms: row.get::<_, Option<u64>>(6)?,
                        },
                    );
                }
                values
            };
            let mut identity: std::collections::HashMap<(String, String), (String, String)> =
                std::collections::HashMap::new();
            let mut per_identity: std::collections::HashMap<(String, String), u64> =
                std::collections::HashMap::new();
            // Hooks are shell processes the Session waited on: their wall time
            // is part of what the task cost, and a hook that failed or timed out
            // is a fact the report has to keep instead of swallowing.
            let mut hook_calls = 0u64;
            let mut hook_failures = 0u64;
            let mut hook_ms = 0u64;
            // Per-call rows, like `retries.details`: an operator troubleshooting
            // a slow or blocking hook needs to know which phase, which tool and
            // which exit it came from, not only that some hook failed.
            let mut hook_detail: Vec<Value> = Vec::new();
            let mut tool_calls = 0u64;
            let mut tool_failures = 0u64;
            let mut turn_detail: Vec<Value> = Vec::new();
            // Attempts and turn replays are billed work too, and a retry that
            // recovered must not disappear into the turn it saved. Both are
            // attributed on their own so a report can answer "how much did
            // retrying cost" without reading the raw event stream.
            // Operator interventions and rework are countable facts, not
            // opinions: each one is an event the engine already records.
            let mut approvals = 0u64;
            let mut allow_alls = 0u64;
            // Reviewer outcomes: how many asks were settled without a person,
            // and why the rest still needed one.
            let mut auto_allowed = 0u64;
            let mut review_reasons = std::collections::BTreeMap::<String, u64>::new();
            let mut answers = 0u64;
            let mut rejections = 0u64;
            let mut cancels = 0u64;
            let mut input_edits = 0u64;
            let mut tool_input_errors = 0u64;
            let mut input_recovery_stopped = 0u64;
            let mut attempts = 0u64;
            let mut failed_attempts = 0u64;
            let mut retry_detail: Vec<Value> = Vec::new();
            let mut retried_turns = std::collections::BTreeSet::<(String, String)>::new();
            let mut provider_usage=crate::usage::Totals::default();
            // Spend keeps one bucket per currency: rates are declared in the
            // provider's own money, so adding CNY to USD would report a total
            // whose unit is a guess. A turn nobody priced is counted, never
            // folded in as free.
            let mut spend = std::collections::BTreeMap::<String, f64>::new();
            let mut priced_turns = 0u64;
            let mut unpriced_turns = 0u64;
            let mut unpriced_routes = std::collections::BTreeMap::<String, u64>::new();
            let mut auxiliary_usage=crate::usage::Totals::default();
            let mut auxiliary_detail=Vec::new();
            let mut provider_detail=Vec::new();
            let mut auxiliary_accepted=0u64;
            let mut auxiliary_failed=0u64;
            let mut auxiliary_rejected=0u64;
            let mut role_starts=std::collections::HashMap::<u64,Option<u64>>::new();
            let mut stmt = conn.prepare(
                "SELECT seq,kind,data,recorded_at_ms FROM engine_event WHERE session_id=?1 AND kind IN ('usage','provider.started','provider.request','provider.attempt','provider.retry','tool.completed','role.provider.started','role.provider.completed','permission.approved','permission.saved_allowed','question.resolved','input.cancelled','input.edited','tool.input_error','tool.input_recovery.stopped','hook.completed') ORDER BY seq",
            )?;
            let mut rows = stmt.query(params![session])?;
            let mut last_usage_ms: Option<u64> = None;
            let mut gaps_cold: Vec<u64> = Vec::new();
            let mut gaps_read: Vec<u64> = Vec::new();
            // Cache outcomes written beside each settled turn. Turns recorded
            // before the ledger existed carry no `cause`, so they stay out of
            // these counts instead of reading as hits.
            let mut cache_causes = std::collections::BTreeMap::<String, u64>::new();
            let mut miss_tokens = 0u64;
            let mut last_miss: Option<(u64, String, u64)> = None;
            let mut rebuilds = 0u64;
            let mut warm_turns = 0u64;
            // Turns a configured fallback served, and what failed first.
            let mut fallbacks = 0u64;
            let mut fallback_causes = std::collections::BTreeMap::<String, u64>::new();
            let mut last_fallback: Option<(u64, String, String)> = None;
            while let Some(row) = rows.next()? {
                let kind: String = row.get(1)?;
                let data: Value = serde_json::from_str(&row.get::<_, String>(2)?)?;
                let key = (
                    data["run_id"].as_str().unwrap_or_default().to_owned(),
                    data["step"].as_u64().unwrap_or_default().to_string(),
                );
                match kind.as_str() {
                    "role.provider.started"=>{role_starts.insert(row.get::<_,u64>(0)?,row.get::<_,Option<u64>>(3)?);}
                    "role.provider.completed"=>{
                        let usage=crate::usage::observed(&data["usage"]);
                        provider_usage.observe(&usage);auxiliary_usage.observe(&usage);
                        auxiliary_accepted+=u64::from(data["accepted"]==true);
                        auxiliary_failed+=u64::from(data["providerSuccess"]!=true);
                        auxiliary_rejected+=u64::from(data["providerSuccess"]==true && data["accepted"]!=true);
                        let duration=data["startedSeq"].as_u64().and_then(|seq|role_starts.get(&seq).copied().flatten()).zip(row.get::<_,Option<u64>>(3)?).and_then(|(start,end)|end.checked_sub(start));
                        let detail=json!({"receiptSeq":row.get::<_,u64>(0)?,"kind":"auxiliary","runID":data["run_id"],"role":data["role"],"path":data["path"],"accepted":data["accepted"],"providerSuccess":data["providerSuccess"],"protocol":data["identity"]["protocol"],"model":data["identity"]["model"],"identitySource":data["identitySource"],"usage":usage,"durationMs":duration,"turnMs":row.get::<_,Option<u64>>(3)?});
                        auxiliary_detail.push(detail.clone());provider_detail.push(detail);
                    }
                    "permission.approved" => approvals += 1,
                    "permission.saved_allowed" => allow_alls += 1,
                    "permission.auto_allowed" => {
                        auto_allowed += 1;
                        if let Some(reason) = data["review"]["reason"].as_str() {
                            *review_reasons.entry(reason.to_owned()).or_default() += 1;
                        }
                    }
                    "product.permission.requested" => {
                        if let Some(reason) = data["review"]["reason"].as_str() {
                            *review_reasons.entry(reason.to_owned()).or_default() += 1;
                        }
                    }
                    "question.resolved" => match data["state"].as_str() {
                        Some("answered") => answers += 1,
                        Some("rejected") => rejections += 1,
                        _ => {}
                    },
                    "input.cancelled" => cancels += 1,
                    "input.edited" => input_edits += 1,
                    "tool.input_error" => tool_input_errors += 1,
                    "tool.input_recovery.stopped" => input_recovery_stopped += 1,
                    "provider.attempt" => {
                        attempts += 1;
                        // A 4xx/5xx or an attempt whose transport died before
                        // any status is a failed attempt, not a slow one.
                        let failed = data["status"]
                            .as_u64()
                            .map(|status| status >= 400)
                            .unwrap_or_else(|| {
                                data["outcome"]
                                    .as_str()
                                    .is_some_and(|outcome| outcome.ends_with("unknown"))
                            });
                        if failed {
                            failed_attempts += 1;
                        }
                    }
                    "provider.retry" => {
                        retried_turns.insert(key.clone());
                        retry_detail.push(json!({
                            "runID": data["run_id"],
                            "step": data["step"],
                            "attempt": data["attempt"],
                            "status": data["status"],
                            "reason": data["reason"],
                            "delayMs": data["delay_ms"],
                        }));
                    }
                    "provider.request" => {
                        requests += 1;
                        let diagnostic = &data["cache_diagnostics"];
                        if let Some(state) = diagnostic["historyState"].as_str() {
                            *histories.entry(state.to_owned()).or_default() += 1;
                        }
                        for reason in diagnostic["changes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                            *changes.entry(reason.to_owned()).or_default() += 1;
                            let cause = crate::usage::invalidation_cause(reason);
                            *invalidation_causes.entry(cause.to_owned()).or_default() += 1;
                            if let Some(at) = row.get::<_, Option<u64>>(3)? {
                                last_invalidation = Some((at, cause.to_owned()));
                            }
                        }
                    }
                    "provider.started" => {
                        if let Some(id) = data["identity"].as_object() {
                            identity.insert(
                                key,
                                (
                                    id.get("protocol").and_then(Value::as_str).unwrap_or_default().to_owned(),
                                    id.get("model").and_then(Value::as_str).unwrap_or_default().to_owned(),
                                ),
                            );
                        }
                    }
                    "hook.completed" => {
                        hook_calls += 1;
                        if data["outcome"].as_str() != Some("ok") {
                            hook_failures += 1;
                        }
                        hook_ms = hook_ms.saturating_add(data["duration_ms"].as_u64().unwrap_or(0));
                        if hook_detail.len() < 64 {
                            hook_detail.push(json!({
                                "phase": data["phase"],
                                "tool": data["tool"],
                                "outcome": data["outcome"],
                                "exitCode": data["exit_code"],
                                "reason": data["reason"],
                                "durationMs": data["duration_ms"],
                            }));
                        }
                    }
                    "tool.completed" => {
                        tool_calls += 1;
                        if data["is_error"].as_bool() == Some(true) {
                            tool_failures += 1;
                        }
                    }
                    _ => {
                        if data["partial"].as_bool() == Some(true) {
                            partial_turns += 1;
                        } else {
                            turns += 1;
                        }
                        let usage = &data["usage"];
                        let at = row.get::<_, Option<u64>>(3)?;
                        if let (Some(at), Some(previous)) = (at, last_usage_ms) {
                            let gap = at.saturating_sub(previous);
                            if usage["cacheReadInputTokens"].as_u64().unwrap_or(0) == 0 {
                                gaps_cold.push(gap);
                            } else {
                                gaps_read.push(gap);
                            }
                        }
                        last_usage_ms = at.or(last_usage_ms);
                        if let Some(cache) = data.get("cache").and_then(Value::as_object) {
                            if let Some(cause) = cache.get("cause").and_then(Value::as_str) {
                                *cache_causes.entry(cause.to_owned()).or_default() += 1;
                                if cause != "none" {
                                    let billed = usage["inputTokens"].as_u64().unwrap_or(0);
                                    miss_tokens = miss_tokens.saturating_add(billed);
                                    if let (Some(at), true) = (at, billed > 0) {
                                        last_miss = Some((at, cause.to_owned(), billed));
                                    }
                                }
                            }
                            if cache.get("warm").and_then(Value::as_bool) == Some(true) {
                                warm_turns += 1;
                            }
                            if cache.get("expectedRebuild").and_then(Value::as_bool) == Some(true) {
                                rebuilds += 1;
                            }
                        }
                        if let Some(fallback) = data.get("fallback").filter(|value| !value.is_null()) {
                            fallbacks += 1;
                            let reason = fallback["fallback_reason"].as_str().unwrap_or_default();
                            let cause = crate::usage::fallback_cause(reason);
                            *fallback_causes.entry(cause.to_owned()).or_default() += 1;
                            if let Some(at) = at {
                                let served = fallback["identity"]["model"]
                                    .as_str()
                                    .unwrap_or_default()
                                    .to_owned();
                                last_fallback = Some((at, cause.to_owned(), served));
                            }
                        }
                        provider_usage.observe(usage);
                        if usage["inputTokens"].as_u64().is_some_and(|input| {
                            usage["cacheReadInputTokens"].as_u64().unwrap_or(0)
                                .saturating_add(usage["cacheWriteInputTokens"].as_u64().unwrap_or(0)) > input
                        }) {
                            invalid_cache_rows += 1;
                        }
                        if let (Some(window), Some(counted)) =
                            (data["context_window"].as_u64(), data["context_tokens"].as_u64())
                        {
                            let mut measured = json!({"window":window,"tokens":counted});
                            if let Some(composition) = data.get("context_parts") {
                                measured["parts"] = composition["parts"].clone();
                                measured["images"] = composition["images"].clone();
                            }
                            context = measured;
                            context_seq = row.get::<_, u64>(0)?;
                        }
                        for (field, key) in [
                            ("inputTokens", "input"),
                            ("outputTokens", "output"),
                            ("cacheReadInputTokens", "cacheRead"),
                            ("cacheWriteInputTokens", "cacheWrite"),
                            ("nonCachedInputTokens", "nonCached"),
                            ("reasoningTokens", "reasoning"),
                        ] {
                            if let Some(value) = usage[field].as_u64() {
                                tokens[key] = json!(tokens[key].as_u64().unwrap_or(0) + value);
                                coverage[key] = json!(coverage[key].as_u64().unwrap_or(0) + 1);
                            }
                        }
                        if let Some((provider, model)) = identity.get(&key) {
                            *per_identity
                                .entry((provider.clone(), model.clone()))
                                .or_insert(0) += 1;
                        }
                        match (
                            data["cost"]["amount"].as_f64(),
                            data["cost"]["currency"].as_str(),
                        ) {
                            (Some(amount), Some(currency)) => {
                                *spend.entry(currency.to_owned()).or_default() += amount;
                                priced_turns += 1;
                            }
                            _ => {
                                unpriced_turns += 1;
                                if let Some(route) = data["route"].as_str() {
                                    *unpriced_routes.entry(route.to_owned()).or_default() += 1;
                                }
                            }
                        }
                        {
                            // Per-turn rows keep each turn's own context size so
                            // the product can price tiered rates per turn instead
                            // of against the summed input.
                            let mut detail = json!({
                                "kind":"primary","partial":data["partial"]==true,
                                "observedUsage":crate::usage::observed(usage),
                                "runID": data["run_id"],
                                "step": data["step"],
                                "usage": {
                                    "inputTokens": usage["inputTokens"].as_u64().unwrap_or(0),
                                    "outputTokens": usage["outputTokens"].as_u64().unwrap_or(0),
                                    "reasoningTokens": usage["reasoningTokens"].as_u64().unwrap_or(0),
                                    "cacheReadInputTokens": usage["cacheReadInputTokens"].as_u64().unwrap_or(0),
                                    "cacheWriteInputTokens": usage["cacheWriteInputTokens"].as_u64().unwrap_or(0),
                                    "nonCachedInputTokens": usage["nonCachedInputTokens"].as_u64().unwrap_or(0),
                                },
                            });
                            if let Some((protocol, model)) = identity.get(&key) {
                                detail["protocol"] = json!(protocol);
                                detail["model"] = json!(model);
                            }
                            if let Some(value) = turn_ms.get(&key) {
                                detail["turnMs"] = json!(value);
                            }
                            if let Some(value) = tool_ms.get(&key) {
                                detail["toolMs"] = json!(value);
                            }
                            if let Some(value) = ttft_by_turn.get(&key) {
                                detail["ttftMs"] = json!(value);
                            }
                            if let Some(phases) = timing_phases.get(&key) {
                                if let Some(value) = phases.assembly_ms {
                                    detail["assemblyMs"] = json!(value);
                                }
                                if let Some(value) = phases.stream_ms {
                                    detail["streamMs"] = json!(value);
                                }
                                if let Some(value) = phases.approval_ms {
                                    detail["approvalMs"] = json!(value);
                                }
                                if let Some(value) = phases.hook_ms {
                                    detail["hookMs"] = json!(value);
                                }
                                if let Some(value) = phases.compact_ms {
                                    detail["compactMs"] = json!(value);
                                }
                            }
                            provider_detail.push(detail.clone());
                            if data["partial"] != true { turn_detail.push(detail); }
                        }
                    }
                }
            }
            // A subagent runs as its own child Session, so its cost is recorded
            // where it was spent. Roll the children up here, or "what did this
            // Session cost" silently omits every delegated turn.
            let children: Vec<String> = {
                let mut stmt = conn.prepare(
                    "WITH RECURSIVE kids(id) AS (\
                        SELECT session_id FROM engine_lineage WHERE parent_session_id=?1 \
                        UNION ALL \
                        SELECT l.session_id FROM engine_lineage l JOIN kids k ON l.parent_session_id=k.id\
                     ) SELECT id FROM kids",
                )?;
                let mut rows = stmt.query(params![session])?;
                let mut ids = Vec::new();
                while let Some(row) = rows.next()? {
                    ids.push(row.get::<_, String>(0)?);
                }
                ids
            };
            let mut subagent_tokens =
                json!({"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"nonCached":0,"reasoning":0});
            let mut subagent_turns = 0u64;
            // A delegated Session pays for its own retries. Counting only its
            // settled turns answers "what did the child cost" with the work that
            // succeeded and hides the attempts that were billed anyway.
            let mut subagent_attempts = 0u64;
            let mut subagent_failed_attempts = 0u64;
            let mut subagent_retried_turns = std::collections::BTreeSet::<(String, String)>::new();
            let mut subagent_spend = std::collections::BTreeMap::<String, f64>::new();
            for child in &children {
                let mut stmt = conn.prepare(
                    "SELECT kind,data FROM engine_event WHERE session_id=?1 \
                     AND kind IN ('usage','provider.attempt','provider.retry') ORDER BY seq",
                )?;
                let mut rows = stmt.query(params![child])?;
                while let Some(row) = rows.next()? {
                    let kind: String = row.get(0)?;
                    let data: Value = serde_json::from_str(&row.get::<_, String>(1)?)?;
                    match kind.as_str() {
                        "provider.attempt" => {
                            subagent_attempts += 1;
                            let failed = data["status"]
                                .as_u64()
                                .map(|status| status >= 400)
                                .unwrap_or_else(|| {
                                    data["outcome"]
                                        .as_str()
                                        .is_some_and(|outcome| outcome.ends_with("unknown"))
                                });
                            if failed {
                                subagent_failed_attempts += 1;
                            }
                        }
                        "provider.retry" => {
                            subagent_retried_turns.insert((
                                data["run_id"].as_str().unwrap_or_default().to_owned(),
                                data["step"].as_u64().unwrap_or_default().to_string(),
                            ));
                        }
                        _ => {
                            if data["partial"] == true {
                                continue;
                            }
                            subagent_turns += 1;
                            for (field, key) in [
                                ("inputTokens", "input"),
                                ("outputTokens", "output"),
                                ("cacheReadInputTokens", "cacheRead"),
                                ("cacheWriteInputTokens", "cacheWrite"),
                                ("nonCachedInputTokens", "nonCached"),
                                ("reasoningTokens", "reasoning"),
                            ] {
                                if let Some(value) = data["usage"][field].as_u64() {
                                    subagent_tokens[key] =
                                        json!(subagent_tokens[key].as_u64().unwrap_or(0) + value);
                                }
                            }
                            if let (Some(amount), Some(currency)) = (
                                data["cost"]["amount"].as_f64(),
                                data["cost"]["currency"].as_str(),
                            ) {
                                *subagent_spend.entry(currency.to_owned()).or_default() += amount;
                            }
                        }
                    }
                }
            }
            let rollup = task_rollup(conn, &session, &children)?;
            let lineage = per_identity
                .into_iter()
                .map(|((protocol, model), served)| json!({"protocol":protocol,"model":model,"turns":served}))
                .collect::<Vec<_>>();
            let ttft_stats = if ttft.is_empty() {
                json!(null)
            } else {
                let sum: u128 = ttft.iter().map(|v| *v as u128).sum();
                json!({
                    "count": ttft.len(),
                    "avg": sum / ttft.len() as u128,
                    "min": ttft.iter().min(),
                    "max": ttft.iter().max(),
                })
            };
            // Amounts keep six decimals, the rounding the price table already
            // applied to each turn, so a sum never shows float dust.
            let money = |amounts: &std::collections::BTreeMap<String, f64>| {
                amounts
                    .iter()
                    .map(|(currency, amount)| {
                        json!({"currency":currency,"amount":(amount*1_000_000.0).round()/1_000_000.0})
                    })
                    .collect::<Vec<_>>()
            };
            // A ratio nobody can act on is not health. Name what is missing and
            // what would fix it, so a reading of "0%" comes with a next step
            // instead of an invitation to guess.
            let measured = turns + partial_turns;
            let reported = coverage["cacheRead"].as_u64().unwrap_or(0);
            // COST-02: the newest budget evaluation the run recorded, so the
            // report that already carries spend also carries what is left
            // against the limits, without replaying the gate.
            let budget: Value = conn
                .query_row(
                    "SELECT data FROM engine_event WHERE session_id=?1 AND kind='budget.state' ORDER BY seq DESC LIMIT 1",
                    params![session],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .and_then(|data| serde_json::from_str::<Value>(&data).ok())
                .unwrap_or(Value::Null);
            let mut cache_recommendations: Vec<Value> = Vec::new();
            if invalid_cache_rows > 0 {
                cache_recommendations.push(json!({
                    "code": "invalidBreakdown",
                    "message": format!("{invalid_cache_rows} usage report(s) counted more cache tokens than input tokens; the hit ratio stays withheld until those turns are read again"),
                }));
            }
            if measured > 0 && reported < measured {
                cache_recommendations.push(json!({
                    "code": "unreportedCacheReads",
                    "message": format!("the provider reported cache reads on {reported} of {measured} turns, so prompt caching cannot be measured on this route"),
                }));
            }
            if invalid_cache_rows == 0
                && measured > 0
                && reported == measured
                && tokens["cacheRead"].as_u64() == Some(0)
                && tokens["input"].as_u64().unwrap_or(0) > 0
            {
                cache_recommendations.push(json!({
                    "code": "noCacheReads",
                    "message": format!("no cache reads across {measured} turns; a route that supports prompt caching needs a stable prompt prefix and a supported cache key (prompt_cache_key)"),
                }));
            }
            if rebuilds > 0 {
                cache_recommendations.push(json!({
                    "code": "expectedRebuilds",
                    "message": format!("compaction rewrote this Session's prefix {rebuilds} time(s); those reads were billed fresh on purpose, and a later compaction lets one prefix survive longer"),
                }));
            }
            let prefix_changes = cache_causes.get("prefix-change").copied().unwrap_or(0);
            if prefix_changes >= 3 {
                cache_recommendations.push(json!({
                    "code": "prefixChanges",
                    "message": format!("{prefix_changes} turns missed inside the warm window with an unchanged model; something in the prefix (system context, tool set, or a mid-session switch) keeps moving"),
                    "action": {"kind":"command","command":"/model"},
                }));
            }
            // An explicit clear checkpoints the history without deleting it, and
            // the newest usage event still describes the conversation that clear
            // removed. Once the clear is newer than that report, the Session's
            // context is empty again: the window is still the model's, but the
            // occupancy a client paints has to be zero until a turn reports.
            if !context.is_null() {
                let cleared: Option<u64> = conn
                    .query_row(
                        "SELECT created_seq FROM engine_compaction WHERE session_id=?1 AND summary='' ORDER BY created_seq DESC LIMIT 1",
                        params![session],
                        |row| row.get(0),
                    )
                    .optional()?;
                if cleared.is_some_and(|cleared| cleared > context_seq) {
                    context["tokens"] = json!(0);
                }
            }
            Ok(json!({
                "providerUsage":provider_usage.report(),
                "providerDetail":provider_detail,
                "auxiliary":{"usage":auxiliary_usage.report(),"accepted":auxiliary_accepted,"semanticRejected":auxiliary_rejected,"providerFailed":auxiliary_failed,"turnsDetail":auxiliary_detail},
                "turns": turns,
                "partialTurns": partial_turns,
                "tokens": tokens,
                "cost": {
                    "byCurrency": money(&spend),
                    "pricedTurns": priced_turns,
                    "unpricedTurns": unpriced_turns,
                    "unpricedRoutes": unpriced_routes.iter().map(|(route, turns)| json!({"route":route,"turns":turns})).collect::<Vec<_>>(),
                },
                "cacheDiagnostics": {
                    "observedRequests":requests, "usageObservations":turns + partial_turns,
                    "coverage":coverage, "observedChanges":changes, "historyStates":histories,
                    "invalidationCauses":invalidation_causes,
                    "lastInvalidation": last_invalidation.map(|(at,cause)| json!({"at_ms":at,"cause":cause})),
                    "invalidBreakdowns":invalid_cache_rows,
                    "serverCacheState":"unknown",
                    "misses": {
                        "turns": cache_causes.iter().filter(|(cause,_)| cause.as_str()!="none").map(|(_,count)| *count).sum::<u64>(),
                        "tokens": miss_tokens,
                        "byCause": cache_causes,
                        "last": last_miss.map(|(at,cause,tokens)| json!({"at_ms":at,"cause":cause,"tokens":tokens})),
                    },
                    "expectedRebuilds": rebuilds,
                    "warmTurns": warm_turns,
                    "recommendations":cache_recommendations,
                    "gaps": {
                        "coldTurns": gaps_cold.len(),
                        "readTurns": gaps_read.len(),
                        "coldMedianMinutes": crate::usage::median_gap_minutes(&mut gaps_cold),
                        "readMedianMinutes": crate::usage::median_gap_minutes(&mut gaps_read),
                    },
                    "hitRatio": if turns + partial_turns > 0 && invalid_cache_rows == 0
                        && coverage["input"].as_u64() == Some(turns + partial_turns)
                        && coverage["cacheRead"].as_u64() == Some(turns + partial_turns) {
                        crate::usage::hit_ratio(
                            tokens["input"].as_u64().unwrap_or(0),
                            tokens["cacheRead"].as_u64().unwrap_or(0),
                        )
                    } else { None },
                },
                "subagents": {
                    "sessions": children.len(),
                    "turns": subagent_turns,
                    "tokens": subagent_tokens,
                    "cost": {"byCurrency": money(&subagent_spend)},
                    "attempts": subagent_attempts,
                    "failedAttempts": subagent_failed_attempts,
                    "replayedTurns": subagent_retried_turns.len(),
                },
                "hooks": {
                    "calls": hook_calls,
                    "failed": hook_failures,
                    "timeMs": hook_ms,
                    "detail": hook_detail,
                    "detailLimit": 64,
                },
                "interventions": {
                    "approvals": approvals,
                    "allowAll": allow_alls,
                    "autoAllowed": auto_allowed,
                    "reviewReasons": review_reasons,
                    "answers": answers,
                    "rejections": rejections,
                    "cancels": cancels,
                    "inputEdits": input_edits,
                },
                "rework": {
                    "toolInputErrors": tool_input_errors,
                    "inputRecoveryStopped": input_recovery_stopped,
                },
                "tasks": rollup["tasks"].clone(),
                "wallClock": rollup["wallClock"].clone(),
                "retries": {
                    "attempts": attempts,
                    "failedAttempts": failed_attempts,
                    "replayedTurns": retried_turns.len(),
                    "details": retry_detail,
                },
                "fallbacks": {
                    "turns": fallbacks,
                    "byCause": fallback_causes,
                    "last": last_fallback.map(|(at,cause,model)| json!({"at_ms":at,"cause":cause,"model":model})),
                },
                "ttftMs": ttft_stats,
                "lineage": lineage,
                "context": context,
                "tools": {"calls": tool_calls, "failures": tool_failures},
                "turnsDetail": turn_detail,
                "timingBreakdown": {
                    "assemblyMs": timing_phases.values().filter_map(|p| p.assembly_ms).sum::<u64>(),
                    "ttftMs": ttft_by_turn.values().sum::<u64>(),
                    "streamMs": timing_phases.values().filter_map(|p| p.stream_ms).sum::<u64>(),
                    "turnMs": turn_ms.values().sum::<u64>(),
                    "toolMs": tool_ms.values().sum::<u64>(),
                    "approvalMs": timing_phases.values().filter_map(|p| p.approval_ms).sum::<u64>(),
                    "hookMs": timing_phases.values().filter_map(|p| p.hook_ms).sum::<u64>(),
                    "compactMs": timing_phases.values().filter_map(|p| p.compact_ms).sum::<u64>(),
                },
                // COST-02: the newest budget evaluation the run recorded, so a
                // client paints the remaining amount from the same report it
                // already reads for spend instead of replaying the gate.
                "budget": budget,
            }))
        }).await?;
        let cache_key = probe.clone();
        let max_seq: u64 = self
            .call(move |conn| {
                conn.query_row(
                    "SELECT COALESCE(MAX(seq), 0) FROM engine_event WHERE session_id=?1",
                    rusqlite::params![probe],
                    |row| row.get::<_, i64>(0).map(|v| v as u64),
                )
                .map_err(Error::from)
            })
            .await
            .unwrap_or(0);
        self.usage_cache
            .lock()
            .expect("usage cache lock")
            .insert(cache_key, (max_seq, report.clone()));
        Ok(report)
    }

    /// Billed usage by whole hour, for a window ending with the current hour.
    ///
    /// Buckets are aligned to absolute UTC hours and the current hour is the
    /// last, partial one, so a reader renders labels in local time without a
    /// DST change moving usage between buckets. Every `usage` row counts,
    /// including `partial` ones: this answers the same question `usage_report`
    /// answers for one Session, so the two cannot disagree.
    ///
    /// Money is summed from `cost.amount` + `cost.currency` in US dollars:
    /// the figure a gateway reported when it billed the turn itself, otherwise
    /// our own rate applied to the reported tokens, and `cost.reported` says
    /// which of the two a row is. `costTurns` counts the turns that carried a
    /// figure at all, so the caller must not present a partial sum as the
    /// day's whole price. `truncated` reports that retention removed events
    /// inside the window, so a short bar is explained rather than silently
    /// wrong.
    pub async fn usage_hourly(&self, hours: u64) -> Result<Value, Error> {
        let hours = hours.clamp(1, 24 * 31);
        self.call(move |conn| {
            const HOUR_MS: i64 = 3_600_000;
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis() as i64)
                .unwrap_or(0);
            let current = now_ms - now_ms.rem_euclid(HOUR_MS);
            let first = current - (hours as i64 - 1) * HOUR_MS;
            let mut buckets: std::collections::BTreeMap<i64, [u64; 6]> =
                std::collections::BTreeMap::new();
            let mut cost_micros: std::collections::BTreeMap<i64, u64> =
                std::collections::BTreeMap::new();
            let mut cost_turns: std::collections::BTreeMap<i64, u64> =
                std::collections::BTreeMap::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT (recorded_at_ms/3600000)*3600000 AS bucket,
                            COALESCE(SUM(json_extract(data,'$.usage.inputTokens')),0),
                            COALESCE(SUM(json_extract(data,'$.usage.outputTokens')),0),
                            COALESCE(SUM(json_extract(data,'$.usage.cacheReadInputTokens')),0),
                            COALESCE(SUM(json_extract(data,'$.usage.cacheWriteInputTokens')),0),
                            COALESCE(SUM(json_extract(data,'$.usage.reasoningTokens')),0),
                            COUNT(*)
                     FROM engine_event
                     WHERE kind='usage' AND recorded_at_ms >= ?1
                     GROUP BY bucket",
                )?;
                let mut rows = stmt.query(params![first])?;
                while let Some(row) = rows.next()? {
                    let bucket: i64 = row.get(0)?;
                    buckets.insert(
                        bucket,
                        [
                            row.get::<_, i64>(1)?.max(0) as u64,
                            row.get::<_, i64>(2)?.max(0) as u64,
                            row.get::<_, i64>(3)?.max(0) as u64,
                            row.get::<_, i64>(4)?.max(0) as u64,
                            row.get::<_, i64>(5)?.max(0) as u64,
                            row.get::<_, i64>(6)?.max(0) as u64,
                        ],
                    );
                }
            }
            {
                // A reported cost is the only money figure this answers: an
                // estimate belongs to the caller, beside the price it used.
                let mut stmt = conn.prepare(
                    "SELECT (recorded_at_ms/3600000)*3600000 AS bucket,
                            COALESCE(SUM(CAST(json_extract(data,'$.cost.amount') AS REAL)),0.0)
                     FROM engine_event
                     WHERE kind='usage' AND recorded_at_ms >= ?1
                       AND lower(COALESCE(json_extract(data,'$.cost.currency'),'usd'))='usd'
                       AND json_extract(data,'$.cost.amount') IS NOT NULL
                     GROUP BY bucket",
                )?;
                let mut rows = stmt.query(params![first])?;
                while let Some(row) = rows.next()? {
                    let bucket: i64 = row.get(0)?;
                    let amount: f64 = row.get(1)?;
                    cost_micros.insert(bucket, (amount.max(0.0) * 1_000_000.0).round() as u64);
                }
            }
            {
                let mut stmt = conn.prepare(
                    "SELECT (recorded_at_ms/3600000)*3600000 AS bucket, COUNT(*)
                     FROM engine_event
                     WHERE kind='usage' AND recorded_at_ms >= ?1
                       AND lower(COALESCE(json_extract(data,'$.cost.currency'),'usd'))='usd'
                       AND json_extract(data,'$.cost.amount') IS NOT NULL
                     GROUP BY bucket",
                )?;
                let mut rows = stmt.query(params![first])?;
                while let Some(row) = rows.next()? {
                    cost_turns.insert(row.get(0)?, row.get::<_, i64>(1)?.max(0) as u64);
                }
            }
            // Per-model rollup over the same window. Each row is one (route,
            // model) pair the usage events named: `route` is the provider a
            // turn priced under, so a day spread across providers reads as
            // provider groups instead of one flat list; rows with no name at
            // all (custom providers without an identity, or events that
            // predate attribution) stay out of the array and are still
            // counted in the totals above.
            let mut model_tokens: std::collections::BTreeMap<(Option<String>, String), [u64; 6]> =
                std::collections::BTreeMap::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT json_extract(data,'$.route'),
                            json_extract(data,'$.model'),
                            COALESCE(SUM(json_extract(data,'$.usage.inputTokens')),0),
                            COALESCE(SUM(json_extract(data,'$.usage.outputTokens')),0),
                            COALESCE(SUM(json_extract(data,'$.usage.cacheReadInputTokens')),0),
                            COALESCE(SUM(json_extract(data,'$.usage.cacheWriteInputTokens')),0),
                            COALESCE(SUM(json_extract(data,'$.usage.reasoningTokens')),0),
                            COUNT(*)
                     FROM engine_event
                     WHERE kind='usage' AND recorded_at_ms >= ?1
                       AND json_extract(data,'$.model') IS NOT NULL
                     GROUP BY 1, 2",
                )?;
                let mut rows = stmt.query(params![first])?;
                while let Some(row) = rows.next()? {
                    let provider: Option<String> = row
                        .get::<_, Option<String>>(0)?
                        .map(|route| route.split('/').next().unwrap_or(&route).to_string());
                    let model: String = row.get(1)?;
                    model_tokens.insert(
                        (provider, model),
                        [
                            row.get::<_, i64>(2)?.max(0) as u64,
                            row.get::<_, i64>(3)?.max(0) as u64,
                            row.get::<_, i64>(4)?.max(0) as u64,
                            row.get::<_, i64>(5)?.max(0) as u64,
                            row.get::<_, i64>(6)?.max(0) as u64,
                            row.get::<_, i64>(7)?.max(0) as u64,
                        ],
                    );
                }
            }
            let mut model_cost: std::collections::BTreeMap<(Option<String>, String), u64> =
                std::collections::BTreeMap::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT json_extract(data,'$.route'),
                            json_extract(data,'$.model'),
                            COALESCE(SUM(CAST(json_extract(data,'$.cost.amount') AS REAL)),0.0)
                     FROM engine_event
                     WHERE kind='usage' AND recorded_at_ms >= ?1
                       AND json_extract(data,'$.model') IS NOT NULL
                       AND lower(COALESCE(json_extract(data,'$.cost.currency'),'usd'))='usd'
                       AND json_extract(data,'$.cost.amount') IS NOT NULL
                     GROUP BY 1, 2",
                )?;
                let mut rows = stmt.query(params![first])?;
                while let Some(row) = rows.next()? {
                    let provider: Option<String> = row
                        .get::<_, Option<String>>(0)?
                        .map(|route| route.split('/').next().unwrap_or(&route).to_string());
                    let model: String = row.get(1)?;
                    let amount: f64 = row.get(2)?;
                    model_cost.insert(
                        (provider, model),
                        (amount.max(0.0) * 1_000_000.0).round() as u64,
                    );
                }
            }
            // What each provider charged over the window, kept in the currency
            // it charges in. The totals above answer in US dollars only, while
            // a DeepSeek account bills in yuan, so a per-provider row must keep
            // its own unit instead of disappearing from the day. `saved` is the
            // cache read's discount: the gap between the input and cache-read
            // rates stored with an estimated charge. A turn the gateway billed
            // carries no rates, so it contributes no saving and no rated turn:
            // an unknown saving must not read as one that was zero.
            let mut provider_spend: std::collections::BTreeMap<(String, String), [u64; 3]> =
                std::collections::BTreeMap::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT json_extract(data,'$.route'),
                            lower(COALESCE(json_extract(data,'$.cost.currency'), '')),
                            COALESCE(SUM(CAST(json_extract(data,'$.cost.amount') AS REAL)), 0.0),
                            COALESCE(SUM(
                              CAST(json_extract(data,'$.usage.cacheReadInputTokens') AS REAL)
                              * (COALESCE(json_extract(data,'$.cost.rates.input'), 0.0)
                                 - COALESCE(json_extract(data,'$.cost.rates.cacheRead'), 0.0))
                              / 1000000.0), 0.0),
                            COALESCE(SUM(CASE
                              WHEN json_extract(data,'$.cost.rates.input') IS NOT NULL
                               AND json_extract(data,'$.cost.rates.cacheRead') IS NOT NULL
                              THEN 1 ELSE 0 END), 0)
                     FROM engine_event
                     WHERE kind='usage' AND recorded_at_ms >= ?1
                       AND json_extract(data,'$.route') IS NOT NULL
                       AND json_extract(data,'$.cost.amount') IS NOT NULL
                     GROUP BY 1, 2",
                )?;
                let mut rows = stmt.query(params![first])?;
                while let Some(row) = rows.next()? {
                    let route: String = row.get(0)?;
                    let provider = route.split('/').next().unwrap_or(&route).to_string();
                    let amount: f64 = row.get(2)?;
                    let saved: f64 = row.get(3)?;
                    provider_spend.insert(
                        (provider, row.get(1)?),
                        [
                            (amount.max(0.0) * 1_000_000.0).round() as u64,
                            (saved.max(0.0) * 1_000_000.0).round() as u64,
                            row.get::<_, i64>(4)?.max(0) as u64,
                        ],
                    );
                }
            }
            let providers = provider_spend
                .into_iter()
                .map(|((provider, currency), totals)| {
                    json!({
                        "provider": provider,
                        "currency": currency,
                        "cost_micros": totals[0],
                        "saved_micros": totals[1],
                        "rated_turns": totals[2],
                    })
                })
                .collect::<Vec<_>>();
            let truncated: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_retention WHERE created_ms>=?1)",
                params![first],
                |row| row.get(0),
            )?;
            let mut out = Vec::with_capacity(hours as usize);
            let mut totals = [0u64; 6];
            let mut total_cost_micros = 0u64;
            let mut total_cost_turns = 0u64;
            let mut peak: Option<(i64, u64)> = None;
            for hour in 0..hours as i64 {
                let start = first + hour * HOUR_MS;
                let counts = buckets.get(&start).copied().unwrap_or([0; 6]);
                let cost = cost_micros.get(&start).copied().unwrap_or(0);
                let cost_tally = cost_turns.get(&start).copied().unwrap_or(0);
                // `input` already counts the cache axes, so the volume this
                // hour carried is prompt plus completion, not the axes again.
                let tokens = counts[0].saturating_add(counts[1]);
                for (total, value) in totals.iter_mut().zip(counts.iter()) {
                    *total = total.saturating_add(*value);
                }
                total_cost_micros = total_cost_micros.saturating_add(cost);
                total_cost_turns = total_cost_turns.saturating_add(cost_tally);
                if tokens > 0 && peak.is_none_or(|(_, best)| tokens > best) {
                    peak = Some((start, tokens));
                }
                out.push(json!({
                    "start_ms": start,
                    "input": counts[0],
                    "output": counts[1],
                    "cache_read": counts[2],
                    "cache_write": counts[3],
                    "reasoning": counts[4],
                    "turns": counts[5],
                    "tokens": tokens,
                    "cost_micros": cost,
                    "cost_turns": cost_tally,
                }));
            }
            let mut models: Vec<(u64, serde_json::Value)> = model_tokens
                .into_iter()
                .map(|((provider, model), counts)| {
                    let cost = model_cost
                        .get(&(provider.clone(), model.clone()))
                        .copied()
                        .unwrap_or(0);
                    (
                        counts[0].saturating_add(counts[1]),
                        json!({
                            "provider": provider,
                            "model": model,
                            "input": counts[0],
                            "output": counts[1],
                            "cache_read": counts[2],
                            "cache_write": counts[3],
                            "reasoning": counts[4],
                            "turns": counts[5],
                            "tokens": counts[0].saturating_add(counts[1]),
                            "cost_micros": cost,
                        }),
                    )
                })
                .collect();
            // The busiest model leads: the strip reads top-down, and a rollup
            // ordered by name hides which model the day's spend belonged to.
            models.sort_by_key(|(tokens, _)| std::cmp::Reverse(*tokens));
            let models = models.into_iter().map(|(_, row)| row).collect::<Vec<_>>();
            Ok(json!({
                "hours": hours,
                "buckets": out,
                "models": models,
                "providers": providers,
                "totals": {
                    "input": totals[0],
                    "output": totals[1],
                    "cache_read": totals[2],
                    "cache_write": totals[3],
                    "reasoning": totals[4],
                    "turns": totals[5],
                    "tokens": totals[0]+totals[1],
                    "cache_hit_ratio": crate::usage::hit_ratio(totals[0], totals[2]),
                    "cost_micros": total_cost_micros,
                    "cost_turns": total_cost_turns,
                },
                "peak": peak.map(|(start, tokens)| json!({"start_ms": start, "tokens": tokens})),
                "truncated": truncated,
            }))
        })
        .await
    }

    /// Whether the Session exists in the durable ledger — the probe ACP
    /// `session/resume` uses, since resuming creates nothing.
    pub async fn exists(&self, session: &str) -> Result<bool, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let found: Option<String> = conn
                .query_row(
                    "SELECT id FROM engine_session WHERE id=?1",
                    params![session],
                    |row| row.get(0),
                )
                .map(Some)
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other),
                })?;
            Ok(found.is_some())
        })
        .await
    }
}

pub(crate) fn finish_run_tx(
    tx: &Transaction<'_>,
    session: &str,
    run: &str,
    reason: &str,
    message: Option<&str>,
    lease: Option<&SessionLease>,
) -> Result<Event, Error> {
    if let Some(lease) = lease {
        require_lease(tx, session, lease)?;
    }
    let changed = tx.execute(
        "UPDATE engine_run SET state=?3 WHERE id=?1 AND session_id=?2 AND state='running'",
        params![run, session, reason],
    )?;
    if changed != 1 {
        return Err(Error::Invalid("run is not active".into()));
    }
    reconcile_tools(tx, session, run)?;
    // An interrupted dispatched tool is unknown, not retryable.
    tx.execute(
        "UPDATE engine_tool SET state='unknown' WHERE run_id=?1 AND state='dispatched'",
        [run],
    )?;
    // Aggregate billed usage for the run: each provider attempt already
    // recorded a `usage` event, so a turn sums them (including failed
    // attempts) instead of reporting one step or a character estimate.
    let usage_events: Vec<String> = {
        let mut stmt =
            tx.prepare("SELECT data FROM engine_event WHERE session_id=?1 AND kind='usage'")?;
        let rows = stmt.query_map([session], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|data| {
                serde_json::from_str::<Value>(data)
                    .ok()
                    .is_some_and(|event| event["run_id"].as_str() == Some(run))
            })
            .collect()
    };
    let mut total = Value::Null;
    let mut steps = 0u64;
    let mut billed = 0u64;
    for data in usage_events {
        if let Ok(event) = serde_json::from_str::<Value>(&data) {
            steps += 1;
            merge_usage(&mut total, &event["usage"]);
            billed = billed
                .saturating_add(event["usage"]["inputTokens"].as_u64().unwrap_or(0))
                .saturating_add(event["usage"]["outputTokens"].as_u64().unwrap_or(0));
        }
    }
    // The run's billed tokens and the agent's soft budget ride the summary, so
    // a per-task report can answer "under budget" without re-reading turns. A
    // run with no recorded turn stays unknown: it may have been interrupted
    // before its first usage row landed.
    let budget = crate::session_agent::selected(tx, session)
        .ok()
        .flatten()
        .and_then(|(manifest, _)| manifest.budget);
    append(
        tx,
        session,
        "run.usage",
        json!({
            "run_id":run,"steps":steps,"usage":total,
            "billedTokens": if steps > 0 { json!(billed) } else { Value::Null },
            "budgetTokens": budget.map(Value::from).unwrap_or(Value::Null),
        }),
    )?;
    let event = append(
        tx,
        session,
        "run.finished",
        json!({"run_id":run,"reason":reason,"message":message}),
    )?;
    Ok(event)
}

/// Per-task accounting (VAL-02): one admitted user input is one task, and the
/// runs that promoted it are its work. The rollup answers what a completed
/// task cost across every model that served it (main turns, delegated child
/// Sessions attributed by time), how long submit took to reach a verified
/// completion, and what waiting on a human cost. Missing figures stay
/// unknown: an unpriced turn never folds in as free, and a task whose run
/// never finished has no wall clock.
fn task_rollup(conn: &Connection, session: &str, children: &[String]) -> Result<Value, Error> {
    #[derive(Default)]
    struct RunFacts {
        finished_at: Option<i64>,
        reason: Option<String>,
        billed: Option<u64>,
        budget: Option<u64>,
    }
    struct Task {
        id: String,
        admitted_at: i64,
        internal: bool,
        runs: Vec<String>,
    }
    struct Span {
        kind: &'static str,
        start: i64,
        end: Option<i64>,
        outcome: Option<String>,
    }
    let mut runs: std::collections::BTreeMap<String, RunFacts> = Default::default();
    let mut promoted: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    let mut tasks: Vec<Task> = Vec::new();
    let mut task_index: std::collections::HashMap<String, usize> = Default::default();
    let mut spans: Vec<Span> = Vec::new();
    let mut open_engine: std::collections::HashMap<(String, String), usize> = Default::default();
    let mut open_product: std::collections::HashMap<String, usize> = Default::default();
    let mut open_question: std::collections::HashMap<String, usize> = Default::default();
    let mut stmt = conn.prepare(
        "SELECT kind,data,recorded_at_ms FROM engine_event WHERE session_id=?1 AND kind IN \
         ('input.admitted','user_prompt_submit','run.started','run.finished','run.usage',\
         'permission_request','permission_denied','permission.approved',\
         'product.permission.requested','product.permission.resolved',\
         'question.requested','question.resolved') ORDER BY seq",
    )?;
    let mut rows = stmt.query(params![session])?;
    while let Some(row) = rows.next()? {
        let kind: String = row.get(0)?;
        let data: Value = serde_json::from_str(&row.get::<_, String>(1)?)?;
        let Some(at) = row.get::<_, Option<u64>>(2)? else {
            continue;
        };
        let at = at as i64;
        let close = |spans: &mut Vec<Span>, index: usize, outcome: &str, at: i64| {
            spans[index].end = Some(at);
            spans[index].outcome = Some(outcome.to_owned());
        };
        let ask = |spans: &mut Vec<Span>, kind: &'static str, at: i64| {
            spans.push(Span {
                kind,
                start: at,
                end: None,
                outcome: None,
            });
            spans.len() - 1
        };
        match kind.as_str() {
            "input.admitted" => {
                let Some(id) = data["input_id"].as_str() else {
                    continue;
                };
                let internal = id.starts_with("goal:")
                    || id.starts_with("overflow:")
                    || id.starts_with("transport:");
                task_index.insert(id.to_owned(), tasks.len());
                tasks.push(Task {
                    id: id.to_owned(),
                    admitted_at: at,
                    internal,
                    runs: Vec::new(),
                });
            }
            "user_prompt_submit" => {
                if let (Some(run), Some(input)) =
                    (data["run_id"].as_str(), data["input_id"].as_str())
                {
                    promoted
                        .entry(run.to_owned())
                        .or_default()
                        .push(input.to_owned());
                }
            }
            "run.started" => {
                if let Some(run) = data["run_id"].as_str() {
                    runs.entry(run.to_owned()).or_default();
                }
            }
            "run.finished" => {
                if let Some(run) = data["run_id"].as_str() {
                    let facts = runs.entry(run.to_owned()).or_default();
                    facts.finished_at = Some(at);
                    facts.reason = data["reason"].as_str().map(str::to_owned);
                }
            }
            "run.usage" => {
                if let Some(run) = data["run_id"].as_str() {
                    let facts = runs.entry(run.to_owned()).or_default();
                    facts.billed = data["billedTokens"].as_u64();
                    facts.budget = data["budgetTokens"].as_u64();
                }
            }
            "permission_request" => {
                if let (Some(run), Some(call)) = (data["run_id"].as_str(), data["call_id"].as_str())
                {
                    let index = ask(&mut spans, "permission", at);
                    open_engine.insert((run.to_owned(), call.to_owned()), index);
                }
            }
            "permission.approved" | "permission_denied" => {
                let outcome = if kind == "permission.approved" {
                    "approved"
                } else {
                    "denied"
                };
                if let (Some(run), Some(call)) = (data["run_id"].as_str(), data["call_id"].as_str())
                {
                    if let Some(index) = open_engine.remove(&(run.to_owned(), call.to_owned())) {
                        close(&mut spans, index, outcome, at);
                    }
                }
            }
            "product.permission.requested" => {
                if let Some(id) = data["id"].as_str() {
                    let index = ask(&mut spans, "permission", at);
                    open_product.insert(id.to_owned(), index);
                }
            }
            "product.permission.resolved" => {
                if let Some(id) = data["id"].as_str() {
                    if let Some(index) = open_product.remove(id) {
                        close(
                            &mut spans,
                            index,
                            data["state"].as_str().unwrap_or("resolved"),
                            at,
                        );
                    }
                }
            }
            "question.requested" => {
                if let Some(id) = data["question_id"].as_str() {
                    let index = ask(&mut spans, "question", at);
                    open_question.insert(id.to_owned(), index);
                }
            }
            "question.resolved" => {
                if let Some(id) = data["question_id"].as_str() {
                    if let Some(index) = open_question.remove(id) {
                        close(
                            &mut spans,
                            index,
                            data["state"].as_str().unwrap_or("resolved"),
                            at,
                        );
                    }
                }
            }
            _ => {}
        }
    }
    // A run belongs to the first user input it promoted; internal continuations
    // never steal attribution, and a later input of a batched promotion shares
    // the run without double counting its spend.
    for (run, inputs) in &promoted {
        if let Some(first) = inputs.iter().find(|id| {
            task_index
                .get(*id)
                .is_some_and(|index| !tasks[*index].internal)
        }) {
            let index = task_index[first];
            tasks[index].runs.push(run.clone());
        }
    }
    type SpendRow = (i64, Option<(f64, String)>);
    type UsageRow = (String, i64, Option<(f64, String)>);
    fn usage_rows(conn: &Connection, target: &str) -> Result<Vec<UsageRow>, Error> {
        let mut rows_out = Vec::new();
        let mut stmt = conn.prepare(
            "SELECT data,recorded_at_ms FROM engine_event WHERE session_id=?1 AND kind='usage' ORDER BY seq",
        )?;
        let mut rows = stmt.query(params![target])?;
        while let Some(row) = rows.next()? {
            let data: Value = serde_json::from_str(&row.get::<_, String>(0)?)?;
            let Some(at) = row.get::<_, Option<u64>>(1)? else {
                continue;
            };
            let at = at as i64;
            let cost = data["cost"]["amount"]
                .as_f64()
                .zip(data["cost"]["currency"].as_str())
                .map(|(amount, currency)| (amount, currency.to_owned()));
            rows_out.push((
                data["run_id"].as_str().unwrap_or_default().to_owned(),
                at,
                cost,
            ));
        }
        Ok(rows_out)
    }
    let mut spend: std::collections::HashMap<String, Vec<SpendRow>> = Default::default();
    for (run, at, cost) in usage_rows(conn, session)? {
        spend.entry(run).or_default().push((at, cost));
    }
    let mut child_rows: Vec<(i64, Option<(f64, String)>)> = Vec::new();
    for child in children {
        child_rows.extend(
            usage_rows(conn, child)?
                .into_iter()
                .map(|(_, at, cost)| (at, cost)),
        );
    }
    let round = |amount: f64| (amount * 1_000_000.0).round() / 1_000_000.0;
    let money = |amounts: &std::collections::BTreeMap<String, f64>| {
        amounts
            .iter()
            .map(|(currency, amount)| json!({"currency":currency,"amount":round(*amount)}))
            .collect::<Vec<_>>()
    };
    struct Totals {
        outcome: &'static str,
        completed_at: Option<i64>,
        wall_clock: Option<i64>,
        billed: Option<u64>,
        budget: Option<u64>,
        cost_known: bool,
        cost: std::collections::BTreeMap<String, f64>,
        child_cost_known: bool,
        child_cost: std::collections::BTreeMap<String, f64>,
        interventions: u64,
        wait_ms: u64,
    }
    let mut totals: Vec<Totals> = Vec::with_capacity(tasks.len());
    for task in &tasks {
        let mut any_failed = false;
        let mut all_completed = !task.runs.is_empty();
        let mut all_finished = !task.runs.is_empty();
        let mut completed_at: Option<i64> = None;
        for run in &task.runs {
            let Some(facts) = runs.get(run) else {
                all_finished = false;
                all_completed = false;
                continue;
            };
            match (facts.finished_at, facts.reason.as_deref()) {
                (Some(at), Some("completed")) => completed_at = completed_at.max(Some(at)),
                (Some(_), Some("interrupted")) | (Some(_), None) => all_completed = false,
                (Some(at), Some(_)) => {
                    any_failed = true;
                    completed_at = completed_at.max(Some(at));
                }
                (None, _) => {
                    all_finished = false;
                    all_completed = false;
                }
            }
        }
        let outcome = if any_failed {
            "failed"
        } else if all_finished && all_completed {
            "passed"
        } else {
            "unverified"
        };
        let wall_clock = completed_at.map(|completed| completed - task.admitted_at);
        let wall_clock = if all_finished { wall_clock } else { None };
        let mut billed = Some(0u64);
        let mut budget: Option<u64> = None;
        for run in &task.runs {
            let facts = runs.get(run);
            billed = billed
                .zip(facts.and_then(|facts| facts.billed))
                .map(|(sum, billed)| sum + billed);
            budget = budget.or(facts.and_then(|facts| facts.budget));
        }
        let mut cost_known = true;
        let mut cost: std::collections::BTreeMap<String, f64> = Default::default();
        for run in &task.runs {
            for (_, row_cost) in spend.get(run).into_iter().flatten() {
                match row_cost {
                    Some((amount, currency)) => {
                        *cost.entry(currency.clone()).or_default() += amount
                    }
                    None => cost_known = false,
                }
            }
        }
        let mut interventions = 0u64;
        let mut wait_ms = 0u64;
        let window_end = completed_at.unwrap_or(i64::MAX);
        for span in &spans {
            if span.start < task.admitted_at || span.start > window_end {
                continue;
            }
            interventions += 1;
            if let Some(end) = span.end {
                wait_ms = wait_ms.saturating_add(end.saturating_sub(span.start).max(0) as u64);
            }
        }
        totals.push(Totals {
            outcome,
            completed_at,
            wall_clock,
            billed,
            budget,
            cost_known,
            cost,
            child_cost_known: true,
            child_cost: Default::default(),
            interventions,
            wait_ms,
        });
    }
    // Child spend is attributed to the one task whose submit..completion window
    // holds the row, so overlapping windows cannot double count. Work outside
    // every window stays at the Session level (the `subagents` block).
    let windows: Vec<(usize, i64, Option<i64>)> = tasks
        .iter()
        .enumerate()
        .filter(|(_, task)| !task.internal)
        .map(|(index, task)| (index, task.admitted_at, totals[index].completed_at))
        .collect();
    for (at, cost) in &child_rows {
        let owner = windows
            .iter()
            .rev()
            .find(|(_, admit, completed)| *admit <= *at && completed.is_none_or(|end| *at <= end))
            .map(|(index, _, _)| *index);
        let Some(index) = owner else {
            continue;
        };
        let total = &mut totals[index];
        match cost {
            Some((amount, currency)) => {
                *total.child_cost.entry(currency.clone()).or_default() += amount;
            }
            None => total.child_cost_known = false,
        }
    }
    let user_indexes: Vec<usize> = tasks
        .iter()
        .enumerate()
        .filter(|(_, task)| !task.internal)
        .map(|(index, _)| index)
        .collect();
    let passed: Vec<usize> = user_indexes
        .iter()
        .copied()
        .filter(|index| totals[*index].outcome == "passed")
        .collect();
    let per_completed_u64 = |values: Vec<Option<u64>>| -> Option<u64> {
        if passed.is_empty() {
            return None;
        }
        values
            .into_iter()
            .try_fold(0u64, |sum, value| value.map(|value| sum + value))
            .map(|sum| sum / passed.len() as u64)
    };
    // The denominator is the passed count; the numerators are every user
    // task's totals, failed and unverified work included — a cheap-but-wrong
    // run is charged to the completions, never hidden beside them.
    let cost_all_known = user_indexes
        .iter()
        .all(|index| totals[*index].cost_known && totals[*index].child_cost_known);
    let cost_per_completed = (!passed.is_empty() && cost_all_known).then(|| {
        let mut sum = std::collections::BTreeMap::new();
        for index in &user_indexes {
            for (currency, amount) in totals[*index]
                .cost
                .iter()
                .chain(totals[*index].child_cost.iter())
            {
                *sum.entry(currency.clone()).or_default() += amount;
            }
        }
        money(&sum)
    });
    let wall_per_completed = (!passed.is_empty()
        && user_indexes
            .iter()
            .all(|index| totals[*index].wall_clock.is_some()))
    .then(|| {
        user_indexes
            .iter()
            .map(|index| totals[*index].wall_clock.unwrap_or(0))
            .sum::<i64>()
            / passed.len() as i64
    });
    let billed_per_completed = per_completed_u64(
        user_indexes
            .iter()
            .map(|index| totals[*index].billed)
            .collect(),
    );
    let mut detail: Vec<Value> = Vec::new();
    for index in user_indexes.iter().copied().rev().take(64) {
        let task = &tasks[index];
        let total = &totals[index];
        let cost_json = if total.cost_known && total.child_cost_known {
            let mut merged = total.cost.clone();
            for (currency, amount) in &total.child_cost {
                *merged.entry(currency.clone()).or_default() += amount;
            }
            json!({"known": true, "byCurrency": money(&merged)})
        } else {
            json!({"known": false, "byCurrency": null})
        };
        let under_budget = match (total.budget, total.billed) {
            (Some(budget), Some(billed)) => json!(billed <= budget),
            _ => json!(null),
        };
        detail.push(json!({
            "inputId": task.id,
            "admittedAtMs": task.admitted_at,
            "completedAtMs": total.completed_at,
            "wallClockMs": total.wall_clock,
            "outcome": total.outcome,
            "runs": task.runs,
            "billedTokens": total.billed,
            "budgetTokens": total.budget,
            "underBudget": under_budget,
            "cost": cost_json,
            "interventions": {"count": total.interventions, "waitMs": total.wait_ms},
        }));
    }
    let first_submit = user_indexes.first().map(|index| tasks[*index].admitted_at);
    let last_finish = user_indexes
        .iter()
        .filter_map(|index| totals[*index].completed_at)
        .max();
    let span_known = !user_indexes.is_empty()
        && user_indexes
            .iter()
            .all(|index| totals[*index].wall_clock.is_some());
    Ok(json!({
        "tasks": {
            "total": user_indexes.len(),
            "passed": passed.len(),
            "failed": user_indexes.iter().filter(|index| totals[**index].outcome == "failed").count(),
            "unverified": user_indexes.iter().filter(|index| totals[**index].outcome == "unverified").count(),
            "successRate": if user_indexes.is_empty() { Value::Null } else { json!(passed.len() as f64 / user_indexes.len() as f64) },
            "perCompletedTask": {
                "costByCurrency": cost_per_completed,
                "wallClockMs": wall_per_completed,
                "billedTokens": billed_per_completed,
            },
            "underBudget": {
                "withBudget": user_indexes.iter().filter(|index| totals[**index].budget.is_some()).count(),
                "within": user_indexes.iter().filter(|index| matches!((totals[**index].budget, totals[**index].billed), (Some(budget), Some(billed)) if billed <= budget)).count(),
            },
            "detail": detail,
        },
        "wallClock": {
            "firstSubmitAtMs": first_submit,
            "lastFinishAtMs": last_finish,
            "spanMs": span_known.then(|| {
                last_finish.unwrap_or(0) - first_submit.unwrap_or(0)
            }),
            "interventionWaitMs": spans.iter().filter_map(|span| span.end.map(|end| end.saturating_sub(span.start).max(0))).sum::<i64>(),
            "openInterventions": spans.iter().filter(|span| span.end.is_none()).count(),
            "interventionSpans": spans.iter().rev().take(32).map(|span| json!({
                "kind": span.kind,
                "startAtMs": span.start,
                "endAtMs": span.end,
                "waitMs": span.end.map(|end| end.saturating_sub(span.start).max(0)),
                "outcome": span.outcome,
            })).collect::<Vec<_>>(),
        },
    }))
}

/// Explicit TS↔native Session migration authority. A row is a versioned
/// transition: `staged` freezes writes on one side, `cutover` moves the single
/// authority, and `completed`/`aborted` are terminal. `bundle_sha256` binds the
/// exported semantic payload; `source_high_seq` is the frozen side's watermark
/// and must still match at cutover, or the transition is stale.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Migration {
    pub id: String,
    pub session_id: String,
    pub direction: String,
    pub state: String,
    pub bundle_sha256: String,
    pub source_high_seq: u64,
    pub created_ms: u64,
    pub updated_ms: u64,
}

impl Store {
    fn valid_transition(from: &str, to: &str) -> bool {
        matches!(
            (from, to),
            ("staged", "cutover") | ("cutover", "completed") | ("staged", "aborted")
        )
    }

    /// Stage a transition for an existing Session. Exact retry adopts the
    /// original row when direction/bundle/watermark match; any other shape is a
    /// Conflict. The row plus its freeze event commit in one transaction.
    pub async fn migration_stage(
        &self,
        id: &str,
        session: &str,
        direction: &str,
        bundle_sha256: &str,
        source_high_seq: u64,
    ) -> Result<Migration, Error> {
        let id = id.to_owned();
        let session = session.to_owned();
        let direction = direction.to_owned();
        let bundle_sha256 = bundle_sha256.to_owned();
        if id.len() > 128
            || session.is_empty()
            || !matches!(direction.as_str(), "ts_to_rust" | "rust_to_ts")
            || bundle_sha256.len() != 64
            || !bundle_sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(Error::Invalid("invalid migration transition".into()));
        }
        let bundle_sha256 = bundle_sha256.to_lowercase();
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let session_exists: bool = tx
                .query_row("SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)", [&session], |r| r.get(0))?;
            if !session_exists {
                return Err(Error::Conflict);
            }
            let now = now_ms();
            if let Some(existing) = Self::migration_row(&tx, &id)? {
                // The request watermark stays immutable across all transitions.
                if existing.session_id == session
                    && existing.direction == direction
                    && existing.bundle_sha256 == bundle_sha256
                    && existing.source_high_seq == source_high_seq
                    && matches!(existing.state.as_str(), "staged" | "cutover")
                {
                    return Ok(existing);
                }
                return Err(Error::Conflict);
            }
            let high: u64 = tx.query_row("SELECT next_seq FROM engine_session WHERE id=?1", [&session], |r| r.get(0))?;
            if high != source_high_seq {
                // A fresh stage asserts the live source watermark; a stale
                // request cannot stage.
                return Err(Error::Conflict);
            }
            let active: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_migration WHERE session_id=?1 AND state IN ('staged','cutover'))",
                [&session],
                |r| r.get(0),
            )?;
            if active {
                return Err(Error::Conflict);
            }
            let busy: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_run WHERE session_id=?1 AND state='running')
                 OR EXISTS(SELECT 1 FROM engine_input WHERE session_id=?1 AND state='pending')
                 OR EXISTS(SELECT 1 FROM engine_approval WHERE session_id=?1 AND state='pending')",
                [&session], |row| row.get(0),
            )?;
            if busy {
                return Err(Error::Conflict);
            }
            tx.execute(
                "INSERT INTO engine_migration(id,session_id,direction,state,bundle_sha256,source_high_seq,created_ms,updated_ms)
                 VALUES(?1,?2,?3,'staged',?4,?5,?6,?6)",
                params![id, session, direction, bundle_sha256, source_high_seq, now],
            )?;
            // The stage is exactly one event after the immutable source watermark.
            append(&tx, &session, "migration.staged", json!({
                "migration_id": id,
                "direction": direction,
                "bundle_sha256": bundle_sha256,
                "source_high_seq": source_high_seq,
            }))?;
            tx.commit()?;
            Ok(Self::migration_owned(&id, &session, &direction, &bundle_sha256, source_high_seq, now, now))
        })
        .await
    }

    /// CAS staged→cutover. The frozen watermark must still match exactly; a
    /// writer that advanced the source between stage and cutover invalidates
    /// the transition instead of silently forking history.
    pub async fn migration_cutover(&self, id: &str) -> Result<Migration, Error> {
        let id = id.to_owned();
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            let mut migration = Self::migration_row(&tx, &id)?
                .ok_or_else(|| Error::Invalid("unknown migration transition".into()))?;
            if migration.state != "staged" {
                return Err(Error::Conflict);
            }
            let high: u64 = tx.query_row(
                "SELECT next_seq FROM engine_session WHERE id=?1",
                [&migration.session_id],
                |r| r.get(0),
            )?;
            if high
                != migration
                    .source_high_seq
                    .checked_add(1)
                    .ok_or(Error::Conflict)?
            {
                return Err(Error::Conflict);
            }
            Self::migration_set_state(&tx, &id, "cutover", &mut migration)?;
            append(
                &tx,
                &migration.session_id,
                "migration.cutover",
                json!({
                    "migration_id": id,
                    "direction": migration.direction,
                }),
            )?;
            tx.commit()?;
            Ok(migration)
        })
        .await
    }

    pub async fn migration_complete(&self, id: &str) -> Result<Migration, Error> {
        Self::transition_terminal(self, id, "completed").await
    }

    pub async fn migration_abort(&self, id: &str) -> Result<Migration, Error> {
        Self::transition_terminal(self, id, "aborted").await
    }

    /// An active transition freezes the Session: no admission may start on
    /// either engine until it reaches a terminal state.
    pub async fn migration_active(&self, session: &str) -> Result<bool, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_migration WHERE session_id=?1 AND
                    (state IN ('staged','cutover') OR (state='completed' AND direction='rust_to_ts')))
                 OR EXISTS(SELECT 1 FROM engine_transfer_import WHERE session_id=?1 AND state!='active')",
                [&session],
                |r| r.get(0),
            )?)
        })
        .await
    }

    pub async fn migration_find(&self, id: &str) -> Result<Option<Migration>, Error> {
        let id = id.to_owned();
        self.call(move |conn| {
            let tx = write_tx(conn)?;
            Self::migration_row(&tx, &id)
        })
        .await
    }

    async fn transition_terminal(store: &Store, id: &str, state: &str) -> Result<Migration, Error> {
        let id = id.to_owned();
        let state = state.to_owned();
        store
            .call(move |conn| {
                let tx = write_tx(conn)?;
                let mut migration = Self::migration_row(&tx, &id)?
                    .ok_or_else(|| Error::Invalid("unknown migration transition".into()))?;
                if !Self::valid_transition(&migration.state, &state) {
                    return Err(Error::Conflict);
                }
                Self::migration_set_state(&tx, &id, &state, &mut migration)?;
                append(
                    &tx,
                    &migration.session_id,
                    format!("migration.{state}").as_str(),
                    json!({
                        "migration_id": id,
                        "direction": migration.direction,
                    }),
                )?;
                tx.commit()?;
                Ok(migration)
            })
            .await
    }

    fn migration_row(tx: &Transaction<'_>, id: &str) -> Result<Option<Migration>, Error> {
        tx.query_row(
            "SELECT id,session_id,direction,state,bundle_sha256,source_high_seq,created_ms,updated_ms
             FROM engine_migration WHERE id=?1",
            [id],
            |row| {
                Ok(Migration {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    direction: row.get(2)?,
                    state: row.get(3)?,
                    bundle_sha256: row.get(4)?,
                    source_high_seq: row.get::<_, i64>(5)? as u64,
                    created_ms: row.get::<_, i64>(6)? as u64,
                    updated_ms: row.get::<_, i64>(7)? as u64,
                })
            },
        )
        .optional()
        .map_err(Error::from)
    }

    fn migration_set_state(
        tx: &Transaction<'_>,
        id: &str,
        state: &str,
        migration: &mut Migration,
    ) -> Result<(), Error> {
        let now = now_ms();
        tx.execute(
            "UPDATE engine_migration SET state=?1,updated_ms=?2 WHERE id=?3",
            params![state, now, id],
        )?;
        migration.state = state.to_owned();
        migration.updated_ms = now;
        Ok(())
    }

    fn migration_owned(
        id: &str,
        session_id: &str,
        direction: &str,
        bundle_sha256: &str,
        source_high_seq: u64,
        created_ms: u64,
        updated_ms: u64,
    ) -> Migration {
        Migration {
            id: id.to_owned(),
            session_id: session_id.to_owned(),
            direction: direction.to_owned(),
            state: "staged".into(),
            bundle_sha256: bundle_sha256.to_owned(),
            source_high_seq,
            created_ms,
            updated_ms,
        }
    }
}

#[cfg(test)]
mod usage_hourly_tests {
    use super::*;

    /// A row written 26 hours ago must not leak into a 24-hour window, and the
    /// current hour must be the last of exactly `hours` buckets: the strip is
    /// drawn one glyph per bucket, so an extra or missing bucket is a wrong
    /// picture rather than a rounding detail.
    #[tokio::test]
    async fn hours_land_in_the_bucket_they_were_recorded_in() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = Store::open(dir.path().join("engine.db"))
            .await
            .expect("store");
        // `record` writes into a Session, so the row has to exist first: the
        // ledger has no anonymous usage.
        rusqlite::Connection::open(dir.path().join("engine.db"))
            .expect("open")
            .execute("INSERT INTO engine_session(id) VALUES('s')", [])
            .expect("session");
        store
            .record(
                "s",
                "usage",
                // `inputTokens` is the whole prompt, so the cache read sits
                // inside the 100 rather than beside it.
                json!({"usage":{"inputTokens":100,"outputTokens":50,"cacheReadInputTokens":40,"cacheWriteInputTokens":25,"reasoningTokens":10,"nonCachedInputTokens":60}}),
            )
            .await
            .expect("usage");
        store
            .record(
                "s",
                "usage",
                json!({"usage":{"inputTokens":10,"outputTokens":5},
                       "cost":{"amount":0.01,"currency":"USD"}}),
            )
            .await
            .expect("usage");
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as i64)
            .unwrap_or(0);
        let connection = rusqlite::Connection::open(dir.path().join("engine.db")).expect("open");
        connection
            .execute(
                "INSERT INTO engine_event(session_id,seq,kind,data,recorded_at_ms)
                 VALUES('s',900,'usage',?1,?2)",
                params![
                    json!({"usage":{"inputTokens":7}}).to_string(),
                    now_ms - 26 * 3_600_000
                ],
            )
            .expect("old row");

        let report = store.usage_hourly(24).await.expect("report");
        assert_eq!(report["hours"], 24);
        let buckets = report["buckets"].as_array().expect("buckets");
        assert_eq!(buckets.len(), 24, "one bucket per hour, current hour last");
        assert_eq!(report["totals"]["turns"], 2, "the 26h row is outside");
        assert_eq!(report["totals"]["input"], 110);
        assert_eq!(report["totals"]["cache_read"], 40);
        // Cache creation is its own axis; reading it as cache-read traffic
        // would hide what the prefix write cost, and dropping reasoning would
        // hide the thinking the output counter already includes.
        assert_eq!(report["totals"]["cache_write"], 25);
        assert_eq!(report["totals"]["reasoning"], 10);
        assert_eq!(
            report["totals"]["cache_hit_ratio"].as_f64().expect("ratio"),
            40.0 / 110.0,
            "the day's hit share divides the cached reads by the prompt they came from"
        );
        assert_eq!(report["totals"]["cost_turns"], 1);
        assert_eq!(buckets.last().expect("last")["turns"], 2);
        assert_eq!(buckets.last().expect("last")["cache_write"], 25);
        assert_eq!(buckets.last().expect("last")["reasoning"], 10);
        // Prompt plus completion: counting the cache read again would bill the
        // same 40 tokens twice and inflate every cached hour.
        assert_eq!(report["totals"]["tokens"], 165);
        assert_eq!(report["peak"]["tokens"], 165);
        assert_eq!(report["truncated"], false);
    }

    /// Non-USD turns (such as CNY gateway billing) report their native spend
    /// under `providers` and must not inflate USD `cost_turns`, otherwise
    /// callers that format `cost_micros` as `$` render `$0.000` beside real
    /// CNY spend.
    #[tokio::test]
    async fn non_usd_turns_do_not_count_as_usd_cost_turns() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = Store::open(dir.path().join("engine.db"))
            .await
            .expect("store");
        rusqlite::Connection::open(dir.path().join("engine.db"))
            .expect("open")
            .execute("INSERT INTO engine_session(id) VALUES('s')", [])
            .expect("session");
        store
            .record(
                "s",
                "usage",
                json!({
                    "route": "miao-cn/deepseek-v4-1-flash-261214",
                    "model": "deepseek-v4-1-flash-261214",
                    "usage": {"inputTokens": 1000, "outputTokens": 200},
                    "cost": {"amount": 0.092, "currency": "CNY"}
                }),
            )
            .await
            .expect("usage");
        let report = store.usage_hourly(24).await.expect("report");
        assert_eq!(report["totals"]["cost_micros"], 0);
        assert_eq!(report["totals"]["cost_turns"], 0);
        assert_eq!(report["totals"]["turns"], 1);
    }

    /// Retention inside the window is a fact about the answer, not a silent
    /// gap: a short bar has to be explained.
    #[tokio::test]
    async fn retention_inside_the_window_marks_the_answer_partial() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = Store::open(dir.path().join("engine.db"))
            .await
            .expect("store");
        // `record` writes into a Session, so the row has to exist first: the
        // ledger has no anonymous usage.
        rusqlite::Connection::open(dir.path().join("engine.db"))
            .expect("open")
            .execute("INSERT INTO engine_session(id) VALUES('s')", [])
            .expect("session");
        store
            .record("s", "usage", json!({"usage":{"inputTokens":5}}))
            .await
            .expect("usage");
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as i64)
            .unwrap_or(0);
        let connection = rusqlite::Connection::open(dir.path().join("engine.db")).expect("open");
        connection
            .execute(
                "INSERT INTO engine_retention(session_id,through_seq,removed,created_ms)
                 VALUES('s',10,3,?1)",
                params![now_ms],
            )
            .expect("retention");
        let report = store.usage_hourly(24).await.expect("report");
        assert_eq!(report["truncated"], true);
    }

    /// The window rollup repeats the totals per served model, busiest first.
    /// Rows with no attributed name still count in the totals but invent no
    /// model row: naming one would fabricate an answer.
    #[tokio::test]
    async fn the_window_rollup_carries_a_per_model_breakdown() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = Store::open(dir.path().join("engine.db"))
            .await
            .expect("store");
        rusqlite::Connection::open(dir.path().join("engine.db"))
            .expect("open")
            .execute("INSERT INTO engine_session(id) VALUES('s')", [])
            .expect("session");
        let record = |route: Option<&str>, model: Option<&str>, input: u64, output: u64| {
            let mut event = json!({"usage":{"inputTokens":input,"outputTokens":output}});
            if let Some(model) = model {
                event["model"] = json!(model);
            }
            if let Some(route) = route {
                event["route"] = json!(route);
            }
            event
        };
        store
            .record(
                "s",
                "usage",
                record(Some("zhipuai-coding-plan/glm-5"), Some("glm-5"), 1_200, 300),
            )
            .await
            .expect("usage");
        store
            .record("s", "usage", record(None, Some("claude-opus"), 500, 100))
            .await
            .expect("usage");
        store
            .record("s", "usage", record(None, None, 40, 10))
            .await
            .expect("unattributed usage");
        store
            .record(
                "s",
                "usage",
                json!({"usage":{"inputTokens":10,"outputTokens":5,"cacheWriteInputTokens":7,"reasoningTokens":3},
                       "route":"zhipuai-coding-plan/glm-5",
                       "model":"glm-5","cost":{"amount":0.01,"currency":"USD"}}),
            )
            .await
            .expect("priced usage");
        let report = store.usage_hourly(24).await.expect("report");
        let models = report["models"].as_array().expect("models");
        assert_eq!(models.len(), 2, "the unattributed row invents no model");
        assert_eq!(models[0]["model"], "glm-5", "the busiest model leads");
        assert_eq!(
            models[0]["provider"], "zhipuai-coding-plan",
            "the route names the provider the turn priced under"
        );
        assert_eq!(
            models[1]["provider"],
            serde_json::Value::Null,
            "a model no route named stays provider-less"
        );
        assert_eq!(models[0]["input"], 1_210);
        assert_eq!(models[0]["output"], 305);
        assert_eq!(models[0]["cache_write"], 7);
        assert_eq!(models[0]["reasoning"], 3);
        assert_eq!(models[0]["tokens"], 1_515);
        assert_eq!(models[0]["cost_micros"], 10_000);
        assert_eq!(models[1]["model"], "claude-opus");
        // The totals still count what no model row can claim.
        assert_eq!(report["totals"]["input"], 1_750);
        assert_eq!(report["totals"]["turns"], 4);
    }

    /// A provider paid per use reports what it charged in its own currency,
    /// and the saving prompt caching won: the cache read billed at the
    /// provider's cache rate instead of its input rate. A gateway that billed
    /// the turn itself carries no rates, so it contributes no saving and no
    /// rated turn rather than a zero that reads as "caching saved nothing".
    #[tokio::test]
    async fn the_window_rollup_prices_each_provider_in_its_own_currency() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = Store::open(dir.path().join("engine.db"))
            .await
            .expect("store");
        rusqlite::Connection::open(dir.path().join("engine.db"))
            .expect("open")
            .execute("INSERT INTO engine_session(id) VALUES('s')", [])
            .expect("session");
        // DeepSeek prices in yuan: 1M cache reads at a 2.0 input and a 0.5
        // cache-read rate save 1.5 yuan, and the turn cost 2 yuan.
        store
            .record(
                "s",
                "usage",
                json!({
                    "usage": {"inputTokens": 1_000_000, "outputTokens": 1_000, "cacheReadInputTokens": 1_000_000},
                    "route": "deepseek/deepseek-chat",
                    "model": "deepseek-chat",
                    "cost": {"amount": 2.0, "currency": "CNY", "reported": false,
                             "rates": {"input": 2.0, "output": 8.0, "cacheRead": 0.5, "cacheWrite": 0.0, "perMillion": true}},
                }),
            )
            .await
            .expect("usage");
        store
            .record(
                "s",
                "usage",
                json!({
                    "usage": {"inputTokens": 10, "cacheReadInputTokens": 10},
                    "route": "opencode-go/glm-5",
                    "model": "glm-5",
                    "cost": {"amount": 0.5, "currency": "USD", "reported": true},
                }),
            )
            .await
            .expect("reported");
        let report = store.usage_hourly(24).await.expect("report");
        let providers = report["providers"].as_array().expect("providers");
        assert_eq!(providers.len(), 2, "one row per provider and currency");
        let deepseek = providers
            .iter()
            .find(|row| row["provider"] == "deepseek")
            .expect("deepseek");
        assert_eq!(deepseek["currency"], "cny");
        assert_eq!(deepseek["cost_micros"], 2_000_000);
        assert_eq!(deepseek["saved_micros"], 1_500_000);
        assert_eq!(deepseek["rated_turns"], 1);
        let gateway = providers
            .iter()
            .find(|row| row["provider"] == "opencode-go")
            .expect("gateway");
        assert_eq!(gateway["cost_micros"], 500_000);
        assert_eq!(gateway["saved_micros"], 0);
        assert_eq!(
            gateway["rated_turns"], 0,
            "a gateway-reported turn has no rates to save against"
        );
        // The US-dollar totals keep their own scope: a yuan charge is a
        // provider row, not a converted part of the day.
        assert_eq!(report["totals"]["cost_micros"], 500_000);
    }
}

#[cfg(test)]
mod message_kind_materialisation_tests {
    use super::*;

    async fn a_store_with_one_message(dir: &std::path::Path) -> Store {
        let store = Store::open(dir.join("engine.db")).await.expect("store");
        store
            .admit(crate::protocol::Input {
                agent_references: Default::default(),
                command: None,
                session_id: "s".into(),
                input_id: "one".into(),
                prompt: "task".into(),
                delivery: crate::protocol::Delivery::Steer,
            })
            .await
            .expect("admit");
        store.promote("s", true).await.expect("promote");
        store
    }

    #[tokio::test]
    async fn new_messages_carry_their_event_kind() {
        let dir = tempfile::tempdir().expect("temp dir");
        a_store_with_one_message(dir.path()).await;
        let connection = rusqlite::Connection::open_with_flags(
            dir.path().join("engine.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open");
        let (count, kinds): (i64, String) = connection
            .query_row(
                "SELECT count(*), COALESCE(group_concat(kind), '<null>') FROM engine_message",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("query");
        assert!(count >= 1, "the promoted input became a message");
        assert!(kinds.contains("input.promoted"), "kinds: {kinds}");
    }

    #[tokio::test]
    async fn history_reads_survive_truncated_events() {
        // The whole point of the materialised kind: a retention run that takes
        // the event log below a baseline must not remove messages from the
        // history the model and the TUI read. Before this column, the read
        // INNER JOINed engine_event and the deletion deleted the messages.
        let dir = tempfile::tempdir().expect("temp dir");
        let store = a_store_with_one_message(dir.path()).await;
        let connection = rusqlite::Connection::open(dir.path().join("engine.db")).expect("open");
        connection
            .execute("DELETE FROM engine_event WHERE kind='input.promoted'", [])
            .expect("simulate truncation");
        drop(connection);

        let history = store.selected_history("s").await.expect("history");
        assert!(!history.is_empty(), "messages survive the event deletion");
        let connection = rusqlite::Connection::open_with_flags(
            dir.path().join("engine.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("reopen");
        let kind: String = connection
            .query_row(
                "SELECT kind FROM engine_message WHERE session_id='s' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("kind");
        assert_eq!(kind, "input.promoted", "the materialised kind survives");
    }

    #[tokio::test]
    async fn the_migration_backfills_kind_from_the_event_log() {
        // An older ledger that predates the column: build a real one, drop the
        // column the upgrade adds, and reopen — the upgrade has to fill every
        // existing message from the event it was written with, so the very
        // first truncation after upgrading cannot strand a message.
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("engine.db");
        a_store_with_one_message(dir.path()).await;
        drop(rusqlite::Connection::open(&path).expect("marker"));

        {
            let connection = rusqlite::Connection::open(&path).expect("reopen");
            connection
                .execute("ALTER TABLE engine_message DROP COLUMN kind", [])
                .expect("degrade to the pre-column shape");
        }
        Store::open(&path).await.expect("upgrade opens");

        let connection = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("reopen");
        let kind: String = connection
            .query_row(
                "SELECT kind FROM engine_message WHERE session_id='s' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("kind");
        assert_eq!(
            kind, "input.promoted",
            "the upgrade backfilled from the event"
        );
    }
}

#[cfg(test)]
mod upgrade_ownership_tests {
    use super::*;

    /// An upgrade must not run while another live process has the store open:
    /// a column added to a table an older binary writes positionally breaks
    /// that binary, so the refusal has to name the window to close.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_upgrade_refuses_while_another_live_process_owns_the_store() {
        let directory = tempfile::tempdir().expect("temp dir");
        let storage = directory.path().join("engine.db");
        Store::open(&storage).await.expect("store");
        // Rewind to the version before `engine_tool.fingerprint` so this open
        // has real migration work to refuse.
        let connection = rusqlite::Connection::open(&storage).expect("open");
        connection
            .execute("DROP INDEX IF EXISTS engine_tool_unknown_lookup", [])
            .expect("drop index");
        connection
            .execute("ALTER TABLE engine_tool DROP COLUMN fingerprint", [])
            .expect("drop column");
        connection
            .pragma_update(None, "user_version", SCHEMA_VERSION - 1)
            .expect("rewind");
        drop(connection);
        let mut owner = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .expect("owner process");
        let record = serde_json::json!({
            "pid": owner.id(),
            "directory": directory.path().display().to_string(),
        });
        std::fs::write(
            storage.with_extension("engine-owner.json"),
            record.to_string(),
        )
        .expect("owner record");
        let error = match Store::open(&storage).await {
            Ok(_) => panic!("a live owner blocks the upgrade"),
            Err(error) => error,
        };
        assert!(
            error.to_string().contains("close these windows first"),
            "{error}"
        );
        assert!(
            error.to_string().contains(&owner.id().to_string()),
            "{error}"
        );
        owner.kill().expect("kill owner");
        owner.wait().expect("reap owner");
        Store::open(&storage)
            .await
            .expect("the upgrade runs once the owner is gone");
    }
}

#[cfg(test)]
mod owner_tests {
    use super::*;

    #[test]
    fn a_recorded_owner_can_be_named_and_a_missing_file_is_not_an_error() {
        let directory = tempfile::tempdir().expect("temp dir");
        let storage = directory.path().join("engine.db");
        assert_eq!(owner_pid(&storage), None, "no owner record yet");
        record_owner(&storage);
        assert_eq!(owner_pid(&storage), Some(std::process::id()));
        // Sidecar naming has to follow the storage file the way the migration
        // lock does, or a waiting engine reads a file nobody wrote.
        assert!(directory.path().join("engine.engine-owner.json").exists());
    }
}

#[cfg(test)]
mod tool_index_tests {
    use super::*;

    /// `finish_run_tx` asks `reconcile_tools` for a run's pending tools on every
    /// run finish. Without an index that query scans the whole tool table — in
    /// the reported 3.5 GB ledger that was 95,829 rows and 64 MB, 3.25 s warm
    /// and the bulk of a 10–16 s closing transaction under load.
    #[tokio::test]
    async fn reconcile_tools_looks_a_run_up_through_the_index() {
        let directory = tempfile::tempdir().expect("temp dir");
        let storage = directory.path().join("engine.db");
        Store::open(&storage).await.expect("store");
        let connection = rusqlite::Connection::open(&storage).expect("open");
        let plan: Vec<String> = connection
            .prepare(
                "EXPLAIN QUERY PLAN SELECT input,state FROM engine_tool \
                 WHERE run_id='run' AND state IN ('planned','dispatched')",
            )
            .expect("prepare")
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan")
            .collect::<Result<_, _>>()
            .expect("rows");
        assert!(
            plan.iter().any(|line| line.contains("engine_tool_run")),
            "a run finish must not scan the whole tool table: {plan:?}"
        );
    }

    /// The batched answered-call read keeps the reconciliation outcome: a call
    /// with a durable result is not answered twice, and an unanswered call gets
    /// its one-time notice.
    #[tokio::test]
    async fn reconcile_tools_answers_only_calls_without_a_result() {
        let directory = tempfile::tempdir().expect("temp dir");
        let storage = directory.path().join("engine.db");
        let store = Store::open(&storage).await.expect("store");
        let connection = rusqlite::Connection::open(&storage).expect("open");
        connection
            .execute("INSERT INTO engine_session(id,next_seq) VALUES('s',1)", [])
            .expect("session");
        connection
            .execute(
                "INSERT INTO engine_run(id,session_id,state) VALUES('r','s','running')",
                [],
            )
            .expect("run");
        for (id, state) in [("run/1", "dispatched"), ("run/2", "planned")] {
            connection
                .execute(
                    "INSERT INTO engine_tool(id,run_id,name,input,state,fingerprint) \
                     VALUES(?1,'r','bash',?2,?3,NULL)",
                    params![id, json!({ "provider_id": id }).to_string(), state],
                )
                .expect("tool");
        }
        connection
            .execute(
                "INSERT INTO engine_message(session_id,seq,role,content) VALUES('s',1,'user',?)",
                [
                    json!([{ "type": "tool_result", "tool_use_id": "run/1", "content": "ok" }])
                        .to_string(),
                ],
            )
            .expect("message");
        connection
            .execute("UPDATE engine_session SET next_seq=2 WHERE id='s'", [])
            .expect("cursor");
        drop(connection);
        store.recover_session(Some("s")).await.expect("recover");
        let connection = rusqlite::Connection::open(&storage).expect("open");
        let state: String = connection
            .query_row(
                "SELECT state FROM engine_tool WHERE id='run/2'",
                [],
                |row| row.get(0),
            )
            .expect("state");
        assert_eq!(state, "not_executed");
        let contents: Vec<String> = connection
            .prepare("SELECT content FROM engine_message WHERE session_id='s' ORDER BY seq")
            .expect("prepare")
            .query_map([], |row| row.get(0))
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("contents");
        assert_eq!(
            contents
                .iter()
                .filter(|content| content.contains("\"tool_use_id\":\"run/1\""))
                .count(),
            1,
            "the answered call is not answered twice"
        );
        assert_eq!(
            contents
                .iter()
                .filter(|content| content.contains("\"tool_use_id\":\"run/2\""))
                .count(),
            1,
            "the unanswered call gets its one-time notice"
        );
    }

    /// A ledger written before this index existed gets it on the next open.
    /// The index belongs to the idempotent schema batch, not to a versioned
    /// migration: adding a version would refuse every upgrade while another
    /// miao window still holds the store, and an index is safe to build under
    /// live readers.
    #[tokio::test]
    async fn an_existing_ledger_gets_the_tool_index_on_open() {
        let directory = tempfile::tempdir().expect("temp dir");
        let storage = directory.path().join("engine.db");
        Store::open(&storage).await.expect("store");
        let index_exists = |connection: &rusqlite::Connection| {
            connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master \
                     WHERE type='index' AND name='engine_tool_run')",
                    [],
                    |row| row.get::<_, bool>(0),
                )
                .expect("index lookup")
        };
        let connection = rusqlite::Connection::open(&storage).expect("open");
        connection
            .execute("DROP INDEX engine_tool_run", [])
            .expect("drop index");
        assert!(!index_exists(&connection), "the old shape has no index");
        drop(connection);
        Store::open(&storage).await.expect("reopen");
        let connection = rusqlite::Connection::open(&storage).expect("open");
        assert!(index_exists(&connection), "opening the ledger builds it");
    }

    /// The one-time unknown-call guard runs before every tool call. Its lookup
    /// has to use `(state, fingerprint)` instead of scanning the tool table
    /// inside the write transaction that holds the cross-process lock.
    #[tokio::test]
    async fn the_unknown_call_guard_looks_up_through_the_index() {
        let directory = tempfile::tempdir().expect("temp dir");
        let storage = directory.path().join("engine.db");
        Store::open(&storage).await.expect("store");
        let connection = rusqlite::Connection::open(&storage).expect("open");
        let plan: Vec<String> = connection
            .prepare(
                "EXPLAIN QUERY PLAN SELECT t.id FROM engine_tool t \
                 JOIN engine_run r ON r.id=t.run_id \
                 WHERE r.session_id='session' AND t.state='unknown' \
                   AND t.fingerprint='fingerprint' ORDER BY t.id LIMIT 1",
            )
            .expect("prepare")
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan")
            .collect::<Result<_, _>>()
            .expect("rows");
        assert!(
            plan.iter()
                .any(|line| line.contains("engine_tool_unknown_lookup")),
            "the unknown-call guard must not scan the whole tool table: {plan:?}"
        );
    }

    /// A ledger written before this index existed gets it on the next open.
    /// Like `engine_tool_run`, the index lives on the idempotent path: no
    /// version bump, so opening while another window still holds the store is
    /// not refused, and an index build is safe under live readers.
    #[tokio::test]
    async fn an_existing_ledger_gets_the_unknown_call_index_on_open() {
        let directory = tempfile::tempdir().expect("temp dir");
        let storage = directory.path().join("engine.db");
        Store::open(&storage).await.expect("store");
        let index_exists = |connection: &rusqlite::Connection| {
            connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master \
                     WHERE type='index' AND name='engine_tool_unknown_lookup')",
                    [],
                    |row| row.get::<_, bool>(0),
                )
                .expect("index lookup")
        };
        let connection = rusqlite::Connection::open(&storage).expect("open");
        connection
            .execute("DROP INDEX engine_tool_unknown_lookup", [])
            .expect("drop index");
        assert!(!index_exists(&connection), "the old shape has no index");
        drop(connection);
        Store::open(&storage).await.expect("reopen");
        let connection = rusqlite::Connection::open(&storage).expect("open");
        assert!(index_exists(&connection), "opening the ledger builds it");
    }
}
