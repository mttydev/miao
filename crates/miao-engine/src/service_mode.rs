//! Explicit opt-in foreground service mode (`miao serve --service`) and
//! single-home exclusive lock arbitration (`specs/adr-serve-service.md`).
//!
//! Design invariants:
//! - Default window mode never claims the service lock and never leaves
//!   unattended background processes after windows close.
//! - `--service` is strictly a foreground process (held by user shell, tmux,
//!   or desktop tray) and NEVER registers launchd, systemd, or OS scheduled
//!   tasks.
//! - One storage home allows at most one active `--service` owner, arbitrated
//!   by an OS-kernel exclusive file lock (`fs2::FileExt::try_lock_exclusive`)
//!   plus an in-process path set for single-process platforms.

use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fmt,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn in_process_locks() -> &'static Mutex<HashSet<PathBuf>> {
    static LOCKS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn canonical_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn lock_path_for(db_path: &Path) -> PathBuf {
    db_path.with_extension("service-lock")
}

pub fn owner_path_for(db_path: &Path) -> PathBuf {
    db_path.with_extension("service-owner.json")
}

/// Execution ownership mode for a miao storage home.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceMode {
    #[default]
    Window,
    Service,
}

/// Diagnostic metadata written alongside the kernel lock file. The kernel lock
/// is the sole authority; a stale owner file from a crashed process never
/// blocks acquisition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceOwner {
    pub pid: u32,
    pub mode: ServiceMode,
    pub started_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    pub db_path: String,
}

/// Result of probing whether an opt-in `--service` currently owns a storage home.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceProbe {
    pub active: bool,
    pub mode: ServiceMode,
    /// `"read_only"` when a service owns this home and a window attaches;
    /// `"read_write"` when no service holds the exclusive service lock.
    pub window_write_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<ServiceOwner>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    /// Always `false` for miao-managed `--service` mode (no launchd/systemd
    /// auto-registration).
    pub system_service_registered: bool,
}

/// Audit result confirming zero launchd/systemd units were installed by miao.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemServiceAudit {
    pub registered: bool,
    pub checked_paths: Vec<String>,
    pub found_units: Vec<String>,
}

/// Error returned when acquiring the exclusive single-home service lock fails.
#[derive(Debug)]
pub enum ServiceLockError {
    AlreadyOwned(Option<ServiceOwner>),
    Io(std::io::Error),
}

impl fmt::Display for ServiceLockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyOwned(Some(owner)) => write!(
                f,
                "miao serve --service is already running for this home (pid={}, address={}); stop it before starting another service",
                owner.pid,
                owner.address.as_deref().unwrap_or("unassigned")
            ),
            Self::AlreadyOwned(None) => write!(
                f,
                "miao serve --service is already running for this home; stop it before starting another service"
            ),
            Self::Io(err) => write!(f, "failed to acquire service lock: {err}"),
        }
    }
}

impl std::error::Error for ServiceLockError {}

impl From<std::io::Error> for ServiceLockError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

/// RAII exclusive lock for `miao serve --service`. Dropping releases both the
/// OS kernel lock and the in-process guard and removes the owner file.
pub struct ServiceLock {
    file: File,
    lock_key: PathBuf,
    owner_path: PathBuf,
    owner: ServiceOwner,
}

impl ServiceLock {
    /// Acquire the exclusive single-home service lock for `db_path`.
    /// Never kills existing windows or competing services.
    pub fn acquire(
        db_path: &Path,
        address: Option<String>,
        workspace: Option<&Path>,
    ) -> Result<Self, ServiceLockError> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let lock_path = lock_path_for(db_path);
        let owner_path = owner_path_for(db_path);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)?;
        let lock_key = canonical_key(&lock_path);

        // 1. In-process guard (platforms where flock is process-wide rather than fd-wide).
        {
            let mut guard = in_process_locks()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !guard.insert(lock_key.clone()) {
                return Err(ServiceLockError::AlreadyOwned(read_owner(&owner_path)));
            }
        }

        // 2. OS-kernel exclusive lock across processes.
        if let Err(err) = file.try_lock_exclusive() {
            if let Ok(mut guard) = in_process_locks().lock() {
                guard.remove(&lock_key);
            }
            if err.kind() == std::io::ErrorKind::WouldBlock {
                return Err(ServiceLockError::AlreadyOwned(read_owner(&owner_path)));
            }
            return Err(ServiceLockError::Io(err));
        }

        let owner = ServiceOwner {
            pid: std::process::id(),
            mode: ServiceMode::Service,
            started_at_ms: now_ms(),
            address,
            workspace: workspace.map(|p| p.to_string_lossy().into_owned()),
            db_path: db_path.to_string_lossy().into_owned(),
        };
        let _ = write_owner(&owner_path, &owner);

        Ok(Self {
            file,
            lock_key,
            owner_path,
            owner,
        })
    }

    pub fn owner(&self) -> &ServiceOwner {
        &self.owner
    }

    /// Record the bound loopback address once the server listener is ready.
    pub fn update_address(&mut self, address: impl Into<String>) {
        self.owner.address = Some(address.into());
        let _ = write_owner(&self.owner_path, &self.owner);
    }
}

impl Drop for ServiceLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.owner_path);
        let _ = FileExt::unlock(&self.file);
        if let Ok(mut guard) = in_process_locks().lock() {
            guard.remove(&self.lock_key);
        }
    }
}

/// Probe whether `miao serve --service` currently owns `db_path`.
/// Windows call this on startup/write to degrade cleanly to read-only mode
/// with an explicit owner notice rather than competing with the service.
pub fn probe_service(db_path: &Path) -> ServiceProbe {
    let lock_path = lock_path_for(db_path);
    let owner_path = owner_path_for(db_path);

    if !lock_path.exists() {
        return ServiceProbe {
            active: false,
            mode: ServiceMode::Window,
            window_write_mode: "read_write".into(),
            owner: None,
            notice: None,
            system_service_registered: false,
        };
    }

    let lock_key = canonical_key(&lock_path);
    let held_in_process = in_process_locks()
        .lock()
        .map(|g| g.contains(&lock_key))
        .unwrap_or(false);

    if held_in_process {
        let owner = read_owner(&owner_path);
        return active_probe(owner);
    }

    match OpenOptions::new().read(true).write(true).open(&lock_path) {
        Ok(file) => match file.try_lock_exclusive() {
            Ok(()) => {
                // No live service holds the lock; release immediately.
                let _ = FileExt::unlock(&file);
                ServiceProbe {
                    active: false,
                    mode: ServiceMode::Window,
                    window_write_mode: "read_write".into(),
                    owner: None,
                    notice: None,
                    system_service_registered: false,
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                active_probe(read_owner(&owner_path))
            }
            Err(_) => ServiceProbe {
                active: false,
                mode: ServiceMode::Window,
                window_write_mode: "read_write".into(),
                owner: None,
                notice: None,
                system_service_registered: false,
            },
        },
        Err(_) => ServiceProbe {
            active: false,
            mode: ServiceMode::Window,
            window_write_mode: "read_write".into(),
            owner: None,
            notice: None,
            system_service_registered: false,
        },
    }
}

fn active_probe(owner: Option<ServiceOwner>) -> ServiceProbe {
    let pid_hint = owner
        .as_ref()
        .map(|o| format!(" (pid {})", o.pid))
        .unwrap_or_default();
    ServiceProbe {
        active: true,
        mode: ServiceMode::Service,
        window_write_mode: "read_only".into(),
        owner,
        notice: Some(format!(
            "Execution is owned by miao serve --service{pid_hint}; window mode stays read-only until the service stops."
        )),
        system_service_registered: false,
    }
}

/// Inspect user-level launchd and systemd directories under `home` to verify
/// miao has zero auto-registered OS background services.
pub fn audit_system_service_registration(home: &Path) -> SystemServiceAudit {
    let candidate_dirs = [
        home.join("Library").join("LaunchAgents"),
        home.join(".config").join("systemd").join("user"),
    ];
    let mut checked_paths = Vec::new();
    let mut found_units = Vec::new();

    for dir in candidate_dirs {
        checked_paths.push(dir.to_string_lossy().into_owned());
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.contains("miao")
                && (name.ends_with(".plist")
                    || name.ends_with(".service")
                    || name.ends_with(".timer"))
            {
                found_units.push(entry.path().to_string_lossy().into_owned());
            }
        }
    }

    SystemServiceAudit {
        registered: !found_units.is_empty(),
        checked_paths,
        found_units,
    }
}

fn read_owner(path: &Path) -> Option<ServiceOwner> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_owner(path: &Path, owner: &ServiceOwner) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(owner)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let staging = path.with_extension(format!("owner-tmp-{}", std::process::id()));
    fs::write(&staging, bytes)?;
    fs::rename(&staging, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ADR Gate 1: Default window mode never claims the service lock and
    /// leaves no resident service behind.
    #[test]
    fn window_mode_leaves_home_unlocked_and_writable() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("miao.db");
        let probe = probe_service(&db);
        assert!(!probe.active);
        assert_eq!(probe.mode, ServiceMode::Window);
        assert_eq!(probe.window_write_mode, "read_write");
        assert!(!probe.system_service_registered);
    }

    /// ADR Gate 2: Full single-home lock mutex matrix:
    /// - window first -> service acquires cleanly without killing window
    /// - service first -> window sees active service & degrades to read_only
    /// - second service refused with AlreadyOwned
    /// - service drop / simulated crash (leaving stale owner json) frees lock
    #[test]
    fn service_lock_mutex_matrix_and_crash_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("miao.db");

        // 1. Window starts first: home is unlocked.
        assert!(!probe_service(&db).active);

        // 2. Service starts explicitly: acquires exclusive lock.
        let mut lock1 =
            ServiceLock::acquire(&db, Some("127.0.0.1:43123".into()), Some(dir.path())).unwrap();
        lock1.update_address("127.0.0.1:43124");

        // 3. Window probes while service is active -> sees read_only + notice.
        let while_active = probe_service(&db);
        assert!(while_active.active);
        assert_eq!(while_active.mode, ServiceMode::Service);
        assert_eq!(while_active.window_write_mode, "read_only");
        assert_eq!(
            while_active
                .owner
                .as_ref()
                .and_then(|o| o.address.as_deref()),
            Some("127.0.0.1:43124")
        );
        assert!(while_active
            .notice
            .as_deref()
            .unwrap()
            .contains("read-only"));

        // 4. Second service attempt fails cleanly with AlreadyOwned.
        let dup = ServiceLock::acquire(&db, None, None);
        assert!(matches!(dup, Err(ServiceLockError::AlreadyOwned(Some(_)))));

        // 5. Service stops -> lock released cleanly.
        drop(lock1);
        assert!(!probe_service(&db).active);

        // 6. Simulate crash leaving a stale owner file with no live kernel lock.
        let stale = ServiceOwner {
            pid: 999_999,
            mode: ServiceMode::Service,
            started_at_ms: 1,
            address: Some("127.0.0.1:1".into()),
            workspace: None,
            db_path: db.to_string_lossy().into_owned(),
        };
        write_owner(&owner_path_for(&db), &stale).unwrap();

        let recovered = probe_service(&db);
        assert!(!recovered.active, "stale owner file must not block probe");
        let lock2 = ServiceLock::acquire(&db, Some("127.0.0.1:44444".into()), None).unwrap();
        assert_eq!(lock2.owner().pid, std::process::id());
        drop(lock2);
    }

    /// ADR Gate 4: Zero launchd / systemd registration assertion.
    #[test]
    fn service_mode_creates_zero_launchd_or_systemd_units() {
        let fake_home = tempfile::tempdir().unwrap();
        fs::create_dir_all(fake_home.path().join("Library/LaunchAgents")).unwrap();
        fs::create_dir_all(fake_home.path().join(".config/systemd/user")).unwrap();

        let db = fake_home.path().join(".local/share/miao/miao.db");
        let lock = ServiceLock::acquire(&db, Some("127.0.0.1:4096".into()), None).unwrap();
        drop(lock);

        let audit = audit_system_service_registration(fake_home.path());
        assert!(!audit.registered);
        assert!(audit.found_units.is_empty());
    }
}
