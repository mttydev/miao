use futures::{future, FutureExt, Stream, StreamExt};
use process_wrap::tokio::{CommandWrap, KillOnDrop};
#[cfg(unix)]
use process_wrap::tokio::ProcessGroup;
#[cfg(windows)]
use process_wrap::tokio::{CommandWrapper, JobObject};
use std::collections::HashMap;
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{path::BaseDirectory, AppHandle, Manager};
use tauri_specta::Event;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
};
use tokio_stream::wrappers::ReceiverStream;
use tracing::Instrument;
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

use crate::server::get_wsl_config;

#[cfg(windows)]
#[derive(Clone, Copy, Debug)]
// Keep this as a custom wrapper instead of process_wrap::CreationFlags.
// JobObject pre_spawn rewrites creation flags, so this must run after it.
struct WinCreationFlags;

#[cfg(windows)]
impl CommandWrapper for WinCreationFlags {
    fn pre_spawn(&mut self, command: &mut Command, _core: &CommandWrap) -> std::io::Result<()> {
        command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        Ok(())
    }
}

const CLI_INSTALL_DIR: &str = ".miao/bin";
const CLI_BINARY_NAME: &str = "miao";
const SHELL_ENV_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(serde::Deserialize, Debug)]
pub struct ServerConfig {
    pub hostname: Option<String>,
    pub port: Option<u32>,
}

#[derive(serde::Deserialize, Debug)]
pub struct Config {
    pub server: Option<ServerConfig>,
}

#[derive(Clone, Debug)]
pub enum CommandEvent {
    Stdout(String),
    Stderr(String),
    Error(String),
    Terminated(TerminatedPayload),
}

#[derive(Clone, Copy, Debug)]
pub struct TerminatedPayload {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

#[derive(Clone, Debug)]
pub struct CommandChild {
    kill: mpsc::Sender<()>,
    exited: watch::Receiver<bool>,
    #[cfg(unix)]
    pgid: Option<i32>,
}

impl CommandChild {
    pub fn kill(&self) -> std::io::Result<()> {
        let res = self
            .kill
            .try_send(())
            .map_err(|e| std::io::Error::other(e.to_string()));
        #[cfg(unix)]
        if let Some(pgid) = self.pgid.filter(|&p| p > 0) {
            let _ = std::process::Command::new("kill")
                .args(["-TERM", &format!("-{pgid}")])
                .status();
        }
        res
    }

    pub async fn kill_and_wait(&self, wait_timeout: Duration) {
        let _ = self.kill();
        let mut rx = self.exited.clone();
        if *rx.borrow() {
            return;
        }
        let _ = tokio::time::timeout(wait_timeout, rx.wait_for(|done| *done)).await;
    }
}

pub async fn get_config(app: &AppHandle) -> Option<Config> {
    let (events, _) = spawn_command(app, &["debug".to_string(), "config".to_string()], &[]).ok()?;

    events
        .fold(String::new(), async |mut config_str, event| {
            if let CommandEvent::Stdout(s) = &event {
                config_str += s.as_str()
            }
            if let CommandEvent::Stderr(s) = &event {
                config_str += s.as_str()
            }

            config_str
        })
        .map(|v| serde_json::from_str::<Config>(&v))
        .await
        .ok()
}

/// Quote one argv word for the shell-mediated launches. Paths under
/// Application Support and AppData contain spaces, so an unquoted join would
/// hand the engine half a path.
fn quote_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() || arg.contains([' ', '\t', '"', '\'', '$', '`', '\\']) {
                format!(
                    "\"{}\"",
                    arg.replace('\\', "\\\\")
                        .replace('"', "\\\"")
                        .replace('$', "\\$")
                        .replace('`', "\\`")
                )
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn get_cli_install_path() -> Option<std::path::PathBuf> {
    std::env::var("HOME").ok().map(|home| {
        std::path::PathBuf::from(home)
            .join(CLI_INSTALL_DIR)
            .join(CLI_BINARY_NAME)
    })
}

pub fn get_sidecar_path(app: &tauri::AppHandle) -> std::path::PathBuf {
    let bin_name = if cfg!(windows) {
        "miao-cli.exe"
    } else {
        "miao-cli"
    };
    // Get binary with symlinks support
    tauri::process::current_binary(&app.env())
        .expect("Failed to get current binary")
        .parent()
        .expect("Failed to get parent dir")
        .join(bin_name)
}

fn is_cli_installed() -> bool {
    get_cli_install_path()
        .map(|path| path.exists())
        .unwrap_or(false)
}

const INSTALL_SCRIPT: &str = include_str!("../../../../install");

#[tauri::command]
#[specta::specta]
pub fn install_cli(app: tauri::AppHandle) -> Result<String, String> {
    if cfg!(not(unix)) {
        return Err("CLI installation is only supported on macOS & Linux".to_string());
    }

    let sidecar = get_sidecar_path(&app);
    if !sidecar.exists() {
        return Err("Sidecar binary not found".to_string());
    }

    let temp_script = std::env::temp_dir().join("miao-install.sh");
    std::fs::write(&temp_script, INSTALL_SCRIPT)
        .map_err(|e| format!("Failed to write install script: {}", e))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temp_script, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("Failed to set script permissions: {}", e))?;
    }

    let output = std::process::Command::new(&temp_script)
        .arg("--binary")
        .arg(&sidecar)
        .output()
        .map_err(|e| format!("Failed to run install script: {}", e))?;

    let _ = std::fs::remove_file(&temp_script);

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Install script failed: {}", stderr));
    }

    let install_path =
        get_cli_install_path().ok_or_else(|| "Could not determine install path".to_string())?;

    Ok(install_path.to_string_lossy().to_string())
}

pub fn sync_cli(app: tauri::AppHandle) -> Result<(), String> {
    if cfg!(debug_assertions) {
        tracing::debug!("Skipping CLI sync for debug build");
        return Ok(());
    }

    if !is_cli_installed() {
        tracing::info!("No CLI installation found, skipping sync");
        return Ok(());
    }

    let cli_path =
        get_cli_install_path().ok_or_else(|| "Could not determine CLI install path".to_string())?;

    let output = std::process::Command::new(&cli_path)
        .arg("--version")
        .output()
        .map_err(|e| format!("Failed to get CLI version: {}", e))?;

    if !output.status.success() {
        return Err("Failed to get CLI version".to_string());
    }

    let cli_version_str = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let cli_version = semver::Version::parse(&cli_version_str)
        .map_err(|e| format!("Failed to parse CLI version '{}': {}", cli_version_str, e))?;

    let app_version = app.package_info().version.clone();

    if cli_version >= app_version {
        tracing::info!(
            %cli_version, %app_version,
            "CLI is up to date, skipping sync"
        );
        return Ok(());
    }

    tracing::info!(
        %cli_version, %app_version,
        "CLI is older than app version, syncing"
    );

    install_cli(app)?;

    tracing::info!("Synced installed CLI");

    Ok(())
}

fn get_user_shell() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
}

fn is_wsl_enabled(_app: &tauri::AppHandle) -> bool {
    get_wsl_config(_app.clone()).is_ok_and(|v| v.enabled)
}

fn shell_escape(input: &str) -> String {
    if input.is_empty() {
        return "''".to_string();
    }

    let mut escaped = String::from("'");
    escaped.push_str(&input.replace("'", "'\"'\"'"));
    escaped.push('\'');
    escaped
}

fn parse_shell_env(stdout: &[u8]) -> HashMap<String, String> {
    String::from_utf8_lossy(stdout)
        .split('\0')
        .filter_map(|line| {
            if line.is_empty() {
                return None;
            }

            let (key, value) = line.split_once('=')?;
            if key.is_empty() {
                return None;
            }

            Some((key.to_string(), value.to_string()))
        })
        .collect()
}

fn command_output_with_timeout(
    mut cmd: std::process::Command,
    timeout: Duration,
) -> std::io::Result<Option<std::process::Output>> {
    let mut child = cmd.spawn()?;
    let start = Instant::now();

    loop {
        if child.try_wait()?.is_some() {
            return child.wait_with_output().map(Some);
        }

        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }

        std::thread::sleep(Duration::from_millis(25));
    }
}

enum ShellEnvProbe {
    Loaded(HashMap<String, String>),
    Timeout,
    Unavailable,
}

fn probe_shell_env(shell: &str, mode: &str) -> ShellEnvProbe {
    let mut cmd = std::process::Command::new(shell);
    cmd.args([mode, "-c", "env -0"]);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::null());
    let output = match command_output_with_timeout(cmd, SHELL_ENV_TIMEOUT) {
        Ok(Some(output)) => output,
        Ok(None) => return ShellEnvProbe::Timeout,
        Err(error) => {
            tracing::debug!(shell, mode, ?error, "Shell env probe failed");
            return ShellEnvProbe::Unavailable;
        }
    };
    if !output.status.success() {
        tracing::debug!(shell, mode, "Shell env probe exited with non-zero status");
        return ShellEnvProbe::Unavailable;
    }
    let env = parse_shell_env(&output.stdout);
    if env.is_empty() {
        tracing::debug!(shell, mode, "Shell env probe returned empty env");
        return ShellEnvProbe::Unavailable;
    }

    ShellEnvProbe::Loaded(env)
}

fn is_nushell(shell: &str) -> bool {
    let shell_name = Path::new(shell)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(shell)
        .to_ascii_lowercase();
    shell_name == "nu" || shell_name == "nu.exe" || shell.to_ascii_lowercase().ends_with("\\nu.exe")
}
fn load_shell_env(shell: &str) -> Option<HashMap<String, String>> {
    if is_nushell(shell) {
        tracing::debug!(shell, "Skipping shell env probe for nushell");
        return None;
    }

    match probe_shell_env(shell, "-il") {
        ShellEnvProbe::Loaded(env) => {
            tracing::info!(
                shell,
                env_count = env.len(),
                "Loaded shell environment with -il"
            );
            return Some(env);
        }
        ShellEnvProbe::Timeout => {
            tracing::warn!(shell, "Interactive shell env probe timed out");
            return None;
        }
        ShellEnvProbe::Unavailable => {}
    }

    if let ShellEnvProbe::Loaded(env) = probe_shell_env(shell, "-l") {
        tracing::info!(
            shell,
            env_count = env.len(),
            "Loaded shell environment with -l"
        );
        return Some(env);
    }
    tracing::warn!(shell, "Falling back to app environment");
    None
}

fn merge_shell_env(
    shell_env: Option<HashMap<String, String>>,
    envs: Vec<(String, String)>,
) -> Vec<(String, String)> {
    let mut merged = shell_env.unwrap_or_default();
    for (key, value) in envs {
        merged.insert(key, value);
    }

    merged.into_iter().collect()
}

pub fn spawn_command(
    app: &tauri::AppHandle,
    args: &[String],
    extra_env: &[(&str, String)],
) -> Result<(impl Stream<Item = CommandEvent> + 'static, CommandChild), std::io::Error> {
    let state_dir = app
        .path()
        .resolve("", BaseDirectory::AppLocalData)
        .expect("Failed to resolve app local data dir");

    let mut envs = vec![
        (
            "MIAO_EXPERIMENTAL_ICON_DISCOVERY".to_string(),
            "true".to_string(),
        ),
        (
            "MIAO_EXPERIMENTAL_FILEWATCHER".to_string(),
            "true".to_string(),
        ),
        ("MIAO_CLIENT".to_string(), "desktop".to_string()),
        (
            "XDG_STATE_HOME".to_string(),
            state_dir.to_string_lossy().to_string(),
        ),
    ];
    envs.extend(
        extra_env
            .iter()
            .map(|(key, value)| (key.to_string(), value.clone())),
    );

    let mut cmd = if cfg!(windows) {
        if is_wsl_enabled(app) {
            tracing::info!("WSL is enabled, spawning CLI server in WSL");
            let version = app.package_info().version.to_string();
            let mut script = vec![
                "set -e".to_string(),
                "BIN=\"$HOME/.miao/bin/miao\"".to_string(),
                "if [ ! -x \"$BIN\" ]; then".to_string(),
                format!(
                    "  curl -fsSL https://raw.githubusercontent.com/mttydev/miao/main/install | bash -s -- --version {} --no-modify-path",
                    shell_escape(&version)
                ),
                "fi".to_string(),
            ];

            let mut env_prefix = vec![
                "MIAO_EXPERIMENTAL_ICON_DISCOVERY=true".to_string(),
                "MIAO_EXPERIMENTAL_FILEWATCHER=true".to_string(),
                "MIAO_CLIENT=desktop".to_string(),
                "XDG_STATE_HOME=\"$HOME/.local/state\"".to_string(),
            ];
            env_prefix.extend(
                envs.iter()
                    .filter(|(key, _)| key != "MIAO_EXPERIMENTAL_ICON_DISCOVERY")
                    .filter(|(key, _)| key != "MIAO_EXPERIMENTAL_FILEWATCHER")
                    .filter(|(key, _)| key != "MIAO_CLIENT")
                    .filter(|(key, _)| key != "XDG_STATE_HOME")
                    .map(|(key, value)| format!("{}={}", key, shell_escape(value))),
            );

            script.push(format!(
                "{} exec \"$BIN\" {}",
                env_prefix.join(" "),
                quote_args(args)
            ));

            let mut cmd = Command::new("wsl");
            cmd.args(["-e", "bash", "-lc", &script.join("\n")]);
            cmd
        } else {
            let sidecar = get_sidecar_path(app);
            let mut cmd = Command::new(sidecar);
            cmd.args(args);

            for (key, value) in envs {
                cmd.env(key, value);
            }

            cmd
        }
    } else {
        let sidecar = get_sidecar_path(app);
        let shell = get_user_shell();
        let envs = merge_shell_env(load_shell_env(&shell), envs);

        let line = if shell.ends_with("/nu") {
            format!("^\"{}\" {}", sidecar.display(), quote_args(args))
        } else {
            format!("\"{}\" {}", sidecar.display(), quote_args(args))
        };

        let mut cmd = Command::new(shell);
        cmd.current_dir(app.path().home_dir().unwrap());
        cmd.args(["-l", "-c", &line]);

        for (key, value) in envs {
            cmd.env(key, value);
        }

        cmd
    };

    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    cmd.stdin(Stdio::null());

    let mut wrap = CommandWrap::from(cmd);

    #[cfg(unix)]
    {
        wrap.wrap(ProcessGroup::leader()).wrap(KillOnDrop);
    }

    #[cfg(windows)]
    {
        wrap.wrap(JobObject).wrap(WinCreationFlags).wrap(KillOnDrop);
    }

    let mut child = wrap.spawn()?;
    #[cfg(unix)]
    let pgid = child.id().map(|id| id as i32);
    let guard = Arc::new(tokio::sync::RwLock::new(()));
    let (tx, rx) = mpsc::channel(256);
    let (kill_tx, mut kill_rx) = mpsc::channel(1);
    let (exited_tx, exited_rx) = watch::channel(false);

    let stdout = spawn_pipe_reader(
        tx.clone(),
        guard.clone(),
        BufReader::new(child.stdout().take().unwrap()),
        CommandEvent::Stdout,
    );
    let stderr = spawn_pipe_reader(
        tx.clone(),
        guard.clone(),
        BufReader::new(child.stderr().take().unwrap()),
        CommandEvent::Stderr,
    );

    tokio::task::spawn(async move {
        let mut kill_open = true;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {}
                Err(err) => break Err(err),
            }

            tokio::select! {
                msg = kill_rx.recv(), if kill_open => {
                    if msg.is_some() {
                        let _ = child.start_kill();
                    }
                    kill_open = false;
                }
                _ = tokio::time::sleep(Duration::from_millis(if kill_open { 100 } else { 25 })) => {}
            }
        };

        let _ = exited_tx.send(true);

        match status {
            Ok(status) => {
                let payload = TerminatedPayload {
                    code: status.code(),
                    signal: signal_from_status(status),
                };
                let _ = tx.send(CommandEvent::Terminated(payload)).await;
            }
            Err(err) => {
                let _ = tx.send(CommandEvent::Error(err.to_string())).await;
            }
        }

        stdout.abort();
        stderr.abort();
    });

    let event_stream = ReceiverStream::new(rx);
    let event_stream = sqlite_migration::logs_middleware(app.clone(), event_stream);

    Ok((
        event_stream,
        CommandChild {
            kill: kill_tx,
            exited: exited_rx,
            #[cfg(unix)]
            pgid,
        },
    ))
}

fn signal_from_status(status: std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    return status.signal();

    #[cfg(not(unix))]
    {
        let _ = status;
        None
    }
}

fn normalize_path_for_compare(path: &std::path::Path) -> String {
    let raw = path
        .canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_string();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let trimmed = stripped.trim_end_matches(['\\', '/']);
    let value = if trimmed.is_empty() { stripped } else { trimmed };
    if cfg!(windows) {
        value.to_ascii_lowercase()
    } else {
        value.to_string()
    }
}

pub fn same_workspace_dir(a: &std::path::Path, b: &std::path::Path) -> bool {
    normalize_path_for_compare(a) == normalize_path_for_compare(b)
}

pub fn default_workspace_dir(app: &AppHandle) -> std::path::PathBuf {
    app.path()
        .app_local_data_dir()
        .expect("Failed to resolve app local data dir")
        .join("workspace")
}

pub fn canonical_location(workspace: &std::path::Path) -> String {
    let resolved = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    #[cfg(windows)]
    {
        let text = resolved.as_os_str().to_string_lossy();
        if let Some(stripped) = text.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{stripped}")
        } else if let Some(stripped) = text.strip_prefix(r"\\?\") {
            stripped.to_owned()
        } else {
            text.into_owned()
        }
    }
    #[cfg(not(windows))]
    {
        resolved.display().to_string()
    }
}

fn resolve_workspace_and_db_in(
    data: &std::path::Path,
    workspace_override: Option<&std::path::Path>,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let default_workspace = data.join("workspace");
    let engine_dir = data.join("engine");
    for directory in [&default_workspace, &engine_dir] {
        std::fs::create_dir_all(directory).expect("Failed to create the engine data directory");
    }

    // Keep all conversations in one shared ledger (`engine/miao.db`) so every
    // conversation remains visible in the sidebar while each conversation keeps
    // its own working directory in `engine_location`.
    let db = engine_dir.join("miao.db");
    match workspace_override.filter(|path| path.is_dir()) {
        Some(custom) if !same_workspace_dir(custom, &default_workspace) => {
            (custom.to_path_buf(), db)
        }
        _ => (default_workspace, db),
    }
}

pub fn resolve_workspace_and_db(
    app: &AppHandle,
    workspace_override: Option<&std::path::Path>,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let data = app
        .path()
        .app_local_data_dir()
        .expect("Failed to resolve app local data dir");
    resolve_workspace_and_db_in(&data, workspace_override)
}

/// Rebind a single idle conversation's working directory inside `miao.db`
/// without affecting any other conversation.
pub fn relink_session_location(
    db_path: &std::path::Path,
    session_id: &str,
    workspace: &std::path::Path,
) -> Result<(), String> {
    if session_id.trim().is_empty() || !db_path.exists() {
        return Ok(());
    }
    let conn = rusqlite::Connection::open(db_path)
        .map_err(|e| format!("Failed to open engine database: {e}"))?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| format!("Failed to configure database timeout: {e}"))?;

    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='engine_location')",
            [],
            |row| row.get(0),
        )
        .map_err(|e| format!("Failed to inspect engine database: {e}"))?;
    if !has_table {
        return Ok(());
    }

    let running: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM engine_run WHERE session_id=?1 AND state='running')",
            [session_id],
            |row| row.get(0),
        )
        .unwrap_or(false);
    if running {
        return Err("Cannot change folder while this conversation is running".to_string());
    }

    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM engine_session WHERE id=?1)",
            [session_id],
            |row| row.get(0),
        )
        .unwrap_or(false);
    if !exists {
        return Ok(());
    }

    let root = canonical_location(workspace);
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("Failed to start database transaction: {e}"))?;
    tx.execute(
        "INSERT INTO engine_location(session_id, root) VALUES(?1, ?2)
         ON CONFLICT(session_id) DO UPDATE SET root = excluded.root",
        rusqlite::params![session_id, root],
    )
    .map_err(|e| format!("Failed to update conversation folder: {e}"))?;
    let _ = tx.execute(
        "DELETE FROM engine_session_project WHERE session_id=?1",
        [session_id],
    );
    tx.commit()
        .map_err(|e| format!("Failed to commit conversation folder change: {e}"))?;
    Ok(())
}

/// Backfill `engine_session.updated_at_ms` from `created_at_ms` and recent
/// conversation activity events so forked or previously-chatted sessions never
/// surface as null/stale timestamps in `session_catalog`.
pub fn backfill_session_timestamps(db_path: &std::path::Path) {
    if !db_path.exists() {
        return;
    }
    let Ok(conn) = rusqlite::Connection::open(db_path) else {
        return;
    };
    let _ = conn.busy_timeout(Duration::from_secs(2));
    let has_tables: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='engine_session')
                AND EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='engine_event')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(false);
    if !has_tables {
        return;
    }
    let _ = conn.execute(
        "UPDATE engine_session
         SET updated_at_ms = MAX(
             COALESCE(updated_at_ms, created_at_ms, 0),
             COALESCE((
                 SELECT MAX(recorded_at_ms)
                 FROM engine_event
                 WHERE engine_event.session_id = engine_session.id
                   AND recorded_at_ms IS NOT NULL
                   AND kind IN ('input.admitted', 'message.committed', 'run.finished', 'session.forked', 'session.initialized')
             ), 0)
         )
         WHERE (
             updated_at_ms IS NULL
             OR updated_at_ms < COALESCE((
                 SELECT MAX(recorded_at_ms)
                 FROM engine_event
                 WHERE engine_event.session_id = engine_session.id
                   AND recorded_at_ms IS NOT NULL
                   AND kind IN ('input.admitted', 'message.committed', 'run.finished', 'session.forked', 'session.initialized')
             ), COALESCE(created_at_ms, 0))
         )
         AND COALESCE(
             updated_at_ms,
             created_at_ms,
             (SELECT MAX(recorded_at_ms) FROM engine_event WHERE engine_event.session_id = engine_session.id AND recorded_at_ms IS NOT NULL)
         ) > 0",
        [],
    );
}

pub fn serve(
    app: &AppHandle,
    _hostname: &str,
    port: u32,
    password: &str,
    workspace_override: Option<&std::path::Path>,
) -> (CommandChild, oneshot::Receiver<TerminatedPayload>, std::path::PathBuf) {
    let (exit_tx, exit_rx) = oneshot::channel::<TerminatedPayload>();

    tracing::info!(port, "Spawning sidecar");

    // The engine's loopback control plane authenticates with a bearer token read
    // from MIAO_SERVER_PASSWORD; it has no basic-auth username. For local
    // (non-WSL) launches, also ensure the sidecar sees the exact same
    // credential DB & home config directory as the desktop provider manager
    // (especially on Windows where HOME is often unset).
    let mut envs = vec![("MIAO_SERVER_PASSWORD", password.to_string())];
    if !is_wsl_enabled(app) {
        if let Ok(cred_db) = crate::providers::credential_db_path() {
            envs.push(("MIAO_ENGINE_CREDENTIAL_DB", cred_db.display().to_string()));
        }
        if std::env::var_os("HOME").is_none()
            && let Some(home) = dirs::home_dir()
        {
            envs.push(("HOME", home.display().to_string()));
        }
    }

    // The engine refuses a database that sits inside its workspace. Keep every
    // workspace's database under the app's own data directory so opening any
    // user repository stays cleanly isolated from its working tree.
    let (workspace, database) = resolve_workspace_and_db(app, workspace_override);
    backfill_session_timestamps(&database);

    let mut args = vec![
        "serve".to_string(),
        "--port".to_string(),
        port.to_string(),
        "--workspace".to_string(),
        workspace.display().to_string(),
        "--db".to_string(),
        database.display().to_string(),
    ];

    if !is_wsl_enabled(app)
        && crate::server::get_remote_control_enabled(app)
        && let Some(remote_config) = crate::providers::active_remote_host_config_path()
    {
        if let Some(remote_bin) = crate::providers::resolve_remote_sidecar_path() {
            envs.push(("MIAO_REMOTE_HOST_BIN", remote_bin.display().to_string()));
        }
        args.push("--remote-host".to_string());
        args.push(remote_config.display().to_string());
    }

    let (events, child) = spawn_command(app, &args, &envs).expect("Failed to spawn miao");

    let mut exit_tx = Some(exit_tx);
    tokio::spawn(
        events
            .for_each(move |event| {
                match event {
                    CommandEvent::Stdout(line) => {
                        let safe = if let Some(idx) = line.find("token=") {
                            format!("{}token=[REDACTED]", &line[..idx])
                        } else {
                            line
                        };
                        tracing::info!("{safe}");
                    }
                    CommandEvent::Stderr(line) => {
                        tracing::info!("{line}");
                    }
                    CommandEvent::Error(err) => {
                        tracing::error!("{err}");
                    }
                    CommandEvent::Terminated(payload) => {
                        tracing::info!(
                            code = ?payload.code,
                            signal = ?payload.signal,
                            "Sidecar terminated"
                        );

                        if let Some(tx) = exit_tx.take() {
                            let _ = tx.send(payload);
                        }
                    }
                }

                future::ready(())
            })
            .instrument(tracing::info_span!("sidecar")),
    );

    (child, exit_rx, workspace)
}

pub mod sqlite_migration {
    use super::*;

    #[derive(
        tauri_specta::Event, serde::Serialize, serde::Deserialize, Clone, Copy, Debug, specta::Type,
    )]
    #[serde(tag = "type", content = "value")]
    pub enum SqliteMigrationProgress {
        InProgress(u8),
        Done,
    }

    pub(super) fn logs_middleware(
        app: AppHandle,
        stream: impl Stream<Item = CommandEvent>,
    ) -> impl Stream<Item = CommandEvent> {
        let app = app.clone();
        let mut done = false;

        stream.filter_map(move |event| {
            if done {
                return future::ready(Some(event));
            }

            future::ready(match &event {
                CommandEvent::Stdout(s) | CommandEvent::Stderr(s) => {
                    if let Some(s) = s.strip_prefix("sqlite-migration:").map(|s| s.trim()) {
                        if let Ok(progress) = s.parse::<u8>() {
                            let _ = SqliteMigrationProgress::InProgress(progress).emit(&app);
                        } else if s == "done" {
                            done = true;
                            let _ = SqliteMigrationProgress::Done.emit(&app);
                        }

                        None
                    } else {
                        Some(event)
                    }
                }
                _ => Some(event),
            })
        })
    }
}

fn spawn_pipe_reader<F: Fn(String) -> CommandEvent + Send + Copy + 'static>(
    tx: mpsc::Sender<CommandEvent>,
    guard: Arc<tokio::sync::RwLock<()>>,
    pipe_reader: impl AsyncBufRead + Send + Unpin + 'static,
    wrapper: F,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let _lock = guard.read().await;
        let reader = BufReader::new(pipe_reader);

        read_line(reader, tx, wrapper).await;
    })
}

async fn read_line<F: Fn(String) -> CommandEvent + Send + Copy + 'static>(
    reader: BufReader<impl AsyncBufRead + Unpin>,
    tx: mpsc::Sender<CommandEvent>,
    wrapper: F,
) {
    let mut lines = reader.lines();
    loop {
        let line = lines.next_line().await;

        match line {
            Ok(Some(s)) => {
                let _ = tx.clone().send(wrapper(s)).await;
            }
            Ok(None) => {
                break;
            }
            Err(e) => {
                let tx_ = tx.clone();
                let _ = tx_.send(CommandEvent::Error(e.to_string())).await;
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn parse_shell_env_supports_null_delimited_pairs() {
        let env = parse_shell_env(b"PATH=/usr/bin:/bin\0FOO=bar=baz\0\0");

        assert_eq!(env.get("PATH"), Some(&"/usr/bin:/bin".to_string()));
        assert_eq!(env.get("FOO"), Some(&"bar=baz".to_string()));
    }

    #[test]
    fn parse_shell_env_ignores_invalid_entries() {
        let env = parse_shell_env(b"INVALID\0=empty\0OK=1\0");

        assert_eq!(env.len(), 1);
        assert_eq!(env.get("OK"), Some(&"1".to_string()));
    }

    #[test]
    fn merge_shell_env_keeps_explicit_overrides() {
        let mut shell_env = HashMap::new();
        shell_env.insert("PATH".to_string(), "/shell/path".to_string());
        shell_env.insert("HOME".to_string(), "/tmp/home".to_string());

        let merged = merge_shell_env(
            Some(shell_env),
            vec![
                ("PATH".to_string(), "/desktop/path".to_string()),
                ("MIAO_CLIENT".to_string(), "desktop".to_string()),
            ],
        )
        .into_iter()
        .collect::<HashMap<_, _>>();

        assert_eq!(merged.get("PATH"), Some(&"/desktop/path".to_string()));
        assert_eq!(merged.get("HOME"), Some(&"/tmp/home".to_string()));
        assert_eq!(merged.get("MIAO_CLIENT"), Some(&"desktop".to_string()));
    }

    #[test]
    fn is_nushell_handles_path_and_binary_name() {
        assert!(is_nushell("nu"));
        assert!(is_nushell("/opt/homebrew/bin/nu"));
        assert!(is_nushell("C:\\Program Files\\nu.exe"));
        assert!(!is_nushell("/bin/zsh"));
    }

    #[test]
    fn resolve_workspace_and_db_uses_single_shared_ledger_for_all_workspaces() {
        let root = std::env::temp_dir().join(format!("miao-ws-test-{}", uuid::Uuid::new_v4()));
        let default_ws = root.join("workspace");
        let custom_ws = root.join("custom-project");
        std::fs::create_dir_all(&custom_ws).unwrap();

        let (ws_none, db_none) = resolve_workspace_and_db_in(&root, None);
        let (ws_explicit, db_explicit) = resolve_workspace_and_db_in(&root, Some(&default_ws));
        let (ws_custom, db_custom) = resolve_workspace_and_db_in(&root, Some(&custom_ws));

        assert_eq!(ws_none, default_ws);
        assert_eq!(ws_explicit, default_ws);
        assert_eq!(ws_custom, custom_ws);
        assert_eq!(db_none, root.join("engine").join("miao.db"));
        assert_eq!(db_explicit, db_none);
        assert_eq!(db_custom, db_none);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn relink_session_location_updates_only_target_session() {
        let root = std::env::temp_dir().join(format!("miao-relink-test-{}", uuid::Uuid::new_v4()));
        let dir_a = root.join("dir_a");
        let dir_b = root.join("dir_b");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        let db = root.join("miao.db");

        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE engine_session(id TEXT PRIMARY KEY);
                 CREATE TABLE engine_location(session_id TEXT PRIMARY KEY, root TEXT NOT NULL);
                 CREATE TABLE engine_session_project(session_id TEXT PRIMARY KEY, project TEXT NOT NULL);
                 CREATE TABLE engine_run(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, state TEXT NOT NULL);",
            )
            .unwrap();
            conn.execute("INSERT INTO engine_session VALUES ('ses_1'), ('ses_2')", [])
                .unwrap();
            let root_a = canonical_location(&dir_a);
            conn.execute(
                "INSERT INTO engine_location VALUES ('ses_1', ?1), ('ses_2', ?1)",
                [&root_a],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO engine_session_project VALUES ('ses_1', ?1), ('ses_2', ?1)",
                [&root_a],
            )
            .unwrap();
        }

        relink_session_location(&db, "ses_1", &dir_b).unwrap();

        let conn = rusqlite::Connection::open(&db).unwrap();
        let loc1: String = conn
            .query_row(
                "SELECT root FROM engine_location WHERE session_id='ses_1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let loc2: String = conn
            .query_row(
                "SELECT root FROM engine_location WHERE session_id='ses_2'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(loc1, canonical_location(&dir_b));
        assert_eq!(loc2, canonical_location(&dir_a));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn backfill_session_timestamps_fills_null_and_advances_stale_rows() {
        let root = std::env::temp_dir().join(format!("miao-ts-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let db = root.join("miao.db");
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE engine_session(id TEXT PRIMARY KEY, created_at_ms INTEGER, updated_at_ms INTEGER);
                 CREATE TABLE engine_event(session_id TEXT NOT NULL, seq INTEGER NOT NULL, kind TEXT NOT NULL, recorded_at_ms INTEGER);",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO engine_session VALUES
                    ('ses_forked', 1000, NULL),
                    ('ses_stale', 1000, 1000),
                    ('ses_created_only', 2500, NULL)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO engine_event VALUES
                    ('ses_forked', 1, 'session.forked', 1500),
                    ('ses_stale', 1, 'message.committed', 3000)",
                [],
            )
            .unwrap();
        }

        backfill_session_timestamps(&db);

        let conn = rusqlite::Connection::open(&db).unwrap();
        let read = |id: &str| -> Option<i64> {
            conn.query_row(
                "SELECT updated_at_ms FROM engine_session WHERE id=?1",
                [id],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(read("ses_forked"), Some(1500));
        assert_eq!(read("ses_stale"), Some(3000));
        assert_eq!(read("ses_created_only"), Some(2500));

        let _ = std::fs::remove_dir_all(&root);
    }
}
