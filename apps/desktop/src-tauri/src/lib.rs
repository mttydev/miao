mod cli;
mod constants;
#[cfg(target_os = "linux")]
pub mod linux_display;
#[cfg(target_os = "linux")]
pub mod linux_windowing;
mod logging;
mod markdown;
mod os;
mod providers;
mod server;
mod window_customizer;
mod windows;

use crate::cli::CommandChild;
use futures::{FutureExt, TryFutureExt};
use std::{
    collections::HashSet,
    net::TcpListener,
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Manager, RunEvent, State, ipc::Channel};
#[cfg(any(target_os = "linux", all(debug_assertions, windows)))]
use tauri_plugin_deep_link::DeepLinkExt;
use tokio::{
    sync::{oneshot, watch},
    time::timeout,
};

use crate::cli::{sqlite_migration::SqliteMigrationProgress, sync_cli};
use crate::constants::*;
use crate::windows::{LoadingWindow, MainWindow};

#[derive(Clone, serde::Serialize, specta::Type, Debug)]
struct ServerReadyData {
    url: String,
    username: Option<String>,
    password: Option<String>,
    workspace: Option<String>,
}

#[derive(Clone, serde::Serialize, specta::Type, Debug)]
struct DesktopAppInfo {
    version: String,
    platform: String,
    arch: String,
    config_dir: String,
}

#[derive(Clone, serde::Serialize, specta::Type, Debug)]
struct DesktopUpdateCheck {
    current_version: String,
    latest_version: String,
    has_update: bool,
    release_url: String,
    download_url: Option<String>,
    download_size: Option<u32>,
    notes: Option<String>,
    published_at: Option<String>,
}

#[derive(Clone, Copy, serde::Serialize, specta::Type, Debug)]
#[serde(tag = "phase", rename_all = "snake_case")]
enum InitStep {
    ServerWaiting,
    SqliteWaiting,
    Done,
}

#[derive(serde::Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
enum WslPathMode {
    Windows,
    Linux,
}

struct InitState {
    current: watch::Receiver<InitStep>,
}

struct ServerState {
    child: Arc<Mutex<Option<CommandChild>>>,
}

#[derive(Clone)]
struct RemoteHostRuntime {
    url: String,
    token: String,
    db_path: PathBuf,
}

#[derive(Default)]
struct RemoteHostState {
    runtime: Mutex<Option<RemoteHostRuntime>>,
    child: Mutex<Option<std::process::Child>>,
    registration_file: Mutex<Option<PathBuf>>,
}

#[derive(Default)]
struct PickedFilesState {
    paths: Mutex<HashSet<PathBuf>>,
}

pub(crate) fn set_remote_host_runtime(app: &AppHandle, url: String, token: String, db_path: PathBuf) {
    if let Some(state) = app.try_state::<RemoteHostState>() {
        *state.runtime.lock().expect("Failed to acquire remote runtime lock") =
            Some(RemoteHostRuntime { url, token, db_path });
    }
}

pub(crate) fn stop_remote_host_process(app: &AppHandle) {
    let (child, reg_file) = app
        .try_state::<RemoteHostState>()
        .map(|state| {
            let c = state
                .child
                .lock()
                .expect("Failed to acquire remote child lock")
                .take();
            let f = state
                .registration_file
                .lock()
                .expect("Failed to acquire remote registration lock")
                .take();
            (c, f)
        })
        .unwrap_or((None, None));
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
        tracing::info!("Stopped remote host sidecar");
    }
    if let Some(path) = reg_file {
        let _ = std::fs::remove_file(path);
    }
}

pub(crate) fn sync_remote_host_process(app: &AppHandle) {
    stop_remote_host_process(app);
    if !server::get_remote_control_enabled(app) {
        return;
    }
    let Some(sidecar) = providers::resolve_remote_sidecar_path() else {
        tracing::warn!("Remote Control enabled but miao-remote sidecar binary was not found");
        return;
    };
    let Some(config) = providers::active_remote_host_config_path() else {
        tracing::warn!("Remote Control enabled but remote-host.json is not configured");
        return;
    };
    let runtime = app.try_state::<RemoteHostState>().and_then(|state| {
        state
            .runtime
            .lock()
            .expect("Failed to acquire remote runtime lock")
            .clone()
    });
    let Some(runtime) = runtime else {
        return;
    };

    let runtime_id = uuid::Uuid::new_v4().to_string();
    // host-runner appends `.remote-host-${runtimeID}.json` to MIAO_REMOTE_STORAGE itself.
    let reg_file = PathBuf::from(format!(
        "{}.remote-host-{}.json",
        runtime.db_path.display(),
        runtime_id
    ));
    let mut cmd = std::process::Command::new(&sidecar);
    cmd.env("MIAO_ENGINE_HTTP_URL", &runtime.url)
        .env("MIAO_ENGINE_HTTP_TOKEN", &runtime.token)
        .env("MIAO_RUNTIME_ID", &runtime_id)
        .env("MIAO_REMOTE_CONTROL_CONFIG", &config)
        .env("MIAO_REMOTE_STORAGE", &runtime.db_path)
        .env("MIAO_REMOTE_DISABLE_MTTY", "1")
        .env("MIAO_REMOTE_HOST_MODE", "desktop")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    match cmd.spawn() {
        Ok(child) => {
            tracing::info!(
                runtime_id = %runtime_id,
                sidecar = %sidecar.display(),
                "Spawned remote host sidecar live"
            );
            if let Some(state) = app.try_state::<RemoteHostState>() {
                *state.child.lock().expect("Failed to acquire remote child lock") = Some(child);
                *state
                    .registration_file
                    .lock()
                    .expect("Failed to acquire remote registration lock") = Some(reg_file);
            }
        }
        Err(err) => {
            tracing::error!(error = %err, "Failed to spawn remote host sidecar");
        }
    }
}

/// Resolves with sidecar credentials as soon as the sidecar is spawned (before health check).
struct SidecarReady(futures::future::Shared<oneshot::Receiver<ServerReadyData>>);

#[tauri::command]
#[specta::specta]
fn kill_sidecar(app: AppHandle) {
    stop_remote_host_process(&app);
    let Some(server_state) = app.try_state::<ServerState>() else {
        tracing::info!("Server not running");
        return;
    };

    let Some(server_state) = server_state
        .child
        .lock()
        .expect("Failed to acquire mutex lock")
        .take()
    else {
        tracing::info!("Server state missing");
        return;
    };

    let _ = server_state.kill();

    tracing::info!("Killed server");
}

async fn stop_sidecar(app: &AppHandle) {
    stop_remote_host_process(app);
    let child = app.try_state::<ServerState>().and_then(|server_state| {
        server_state
            .child
            .lock()
            .expect("Failed to acquire mutex lock")
            .take()
    });

    let Some(child) = child else {
        tracing::info!("Server not running");
        return;
    };

    child.kill_and_wait(Duration::from_secs(3)).await;
    tracing::info!("Stopped server");
}

#[tauri::command]
#[specta::specta]
async fn switch_workspace(
    app: AppHandle,
    path: Option<String>,
    session_id: Option<String>,
    relink: Option<bool>,
) -> Result<ServerReadyData, String> {
    let default_workspace = cli::default_workspace_dir(&app);
    let should_relink = relink.unwrap_or(false);
    let target = match path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(dir) => {
            let candidate = PathBuf::from(dir);
            if !candidate.is_dir() {
                if should_relink {
                    return Err(format!("Workspace directory does not exist: {dir}"));
                }
                // Opening an older conversation whose directory was deleted falls
                // back to the default workspace so its history stays readable.
                None
            } else if cli::same_workspace_dir(&candidate, &default_workspace) {
                None
            } else {
                Some(candidate)
            }
        }
        None => None,
    };

    let (resolved_workspace, db_path) = cli::resolve_workspace_and_db(&app, target.as_deref());
    let canonical_ws = PathBuf::from(cli::canonical_location(&resolved_workspace));
    let canonical_db = PathBuf::from(cli::canonical_location(&db_path));
    if canonical_db.starts_with(&canonical_ws) {
        return Err(
            "Selected folder contains Miao's own data directory; please choose a more specific folder."
                .to_string(),
        );
    }

    stop_sidecar(&app).await;

    if should_relink {
        if let Some(sid) = session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            // Never abort a workspace switch after stopping the sidecar if the
            // previous conversation still has a running row in SQLite: skip
            // relinking that conversation and let the new workspace start clean.
            if let Err(err) = cli::relink_session_location(&db_path, sid, &resolved_workspace) {
                tracing::warn!(session_id = sid, error = %err, "Skipping session relink during workspace switch");
            }
        }
    }

    let saved = target.as_deref().map(|p| p.display().to_string());
    server::save_workspace_dir(&app, saved.as_deref())?;

    let port = get_sidecar_port();
    let hostname = "127.0.0.1";
    let url = format!("http://{hostname}:{port}");
    let password = uuid::Uuid::new_v4().to_string();

    let (child, health_check, workspace) = server::spawn_local_server(
        app.clone(),
        hostname.to_string(),
        port,
        password.clone(),
        target.as_deref(),
    );

    if let Some(server_state) = app.try_state::<ServerState>() {
        *server_state
            .child
            .lock()
            .expect("Failed to acquire mutex lock") = Some(child);
    } else {
        app.manage(ServerState {
            child: Arc::new(Mutex::new(Some(child))),
        });
    }

    match timeout(Duration::from_secs(20), health_check.0).await {
        Ok(Ok(Ok(()))) => {
            set_remote_host_runtime(&app, url.clone(), password.clone(), db_path);
            sync_remote_host_process(&app);
            Ok(ServerReadyData {
                url,
                username: Some("miao".to_string()),
                password: Some(password),
                workspace: Some(workspace.display().to_string()),
            })
        }
        Ok(Ok(Err(e))) => Err(e),
        Ok(Err(e)) => Err(format!("Sidecar health check failed: {e}")),
        Err(_) => Err("Timed out waiting for sidecar to start in workspace".to_string()),
    }
}

#[tauri::command]
#[specta::specta]
async fn await_initialization(
    state: State<'_, SidecarReady>,
    init_state: State<'_, InitState>,
    events: Channel<InitStep>,
) -> Result<ServerReadyData, String> {
    let mut rx = init_state.current.clone();

    let stream = async {
        let e = *rx.borrow();
        let _ = events.send(e);

        while rx.changed().await.is_ok() {
            let step = *rx.borrow_and_update();
            let _ = events.send(step);

            if matches!(step, InitStep::Done) {
                break;
            }
        }
    };

    // Wait for sidecar credentials (available immediately after spawn, before health check)
    let data = async {
        state
            .inner()
            .0
            .clone()
            .await
            .map_err(|_| "Failed to get sidecar data".to_string())
    };

    let (result, _) = futures::future::join(data, stream).await;
    result
}

#[tauri::command]
#[specta::specta]
fn check_app_exists(app_name: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        os::windows::check_windows_app(app_name)
    }

    #[cfg(target_os = "macos")]
    {
        check_macos_app(app_name)
    }

    #[cfg(target_os = "linux")]
    {
        check_linux_app(app_name)
    }
}

#[tauri::command]
#[specta::specta]
fn resolve_app_path(app_name: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        os::windows::resolve_windows_app_path(app_name)
    }

    #[cfg(not(target_os = "windows"))]
    {
        // On macOS/Linux, just return the app_name as-is since
        // the opener plugin handles them correctly
        Some(app_name.to_string())
    }
}

#[tauri::command]
#[specta::specta]
fn mark_frontend_ready(app: AppHandle) {
    windows::mark_frontend_ready(&app);
}

#[tauri::command]
#[specta::specta]
fn get_app_info(app: AppHandle) -> DesktopAppInfo {
    let config_dir = dirs::home_dir()
        .map(|home| home.join(".config").join("miao"))
        .or_else(|| dirs::config_dir().map(|dir| dir.join("miao")))
        .unwrap_or_else(|| PathBuf::from(".config/miao"));
    DesktopAppInfo {
        version: app.package_info().version.to_string(),
        platform: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        config_dir: config_dir.display().to_string(),
    }
}

#[tauri::command]
#[specta::specta]
fn open_config_dir() -> Result<(), String> {
    let dir = dirs::home_dir()
        .map(|home| home.join(".config").join("miao"))
        .or_else(|| dirs::config_dir().map(|dir| dir.join("miao")))
        .ok_or_else(|| "Unable to determine miao config directory".to_string())?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create config directory: {e}"))?;
    tauri_plugin_opener::open_path(dir.display().to_string(), None::<&str>)
        .map_err(|e| format!("Failed to open config directory: {e}"))
}

fn is_newer_version(latest: &str, current: &str) -> bool {
    let parse = |raw: &str| {
        raw.trim_start_matches(['v', 'V'])
            .split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let lhs = parse(latest);
    let rhs = parse(current);
    let len = lhs.len().max(rhs.len());
    for idx in 0..len {
        let a = lhs.get(idx).copied().unwrap_or(0);
        let b = rhs.get(idx).copied().unwrap_or(0);
        if a != b {
            return a > b;
        }
    }
    false
}

#[tauri::command]
#[specta::specta]
async fn check_desktop_update(app: AppHandle) -> Result<DesktopUpdateCheck, String> {
    let current_version = app.package_info().version.to_string();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("MiaoDesktop/{current_version}"))
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

    let endpoints = [
        "https://miao.biz/downloads/miao/latest.json",
        "https://api.github.com/repos/mttydev/miao/releases/latest",
    ];
    let mut last_error = String::new();
    let mut body = None;
    for url in endpoints {
        match client
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => match resp.text().await {
                Ok(text) if !text.trim().is_empty() => {
                    body = Some(text);
                    break;
                }
                Ok(_) => last_error = format!("Empty response from {url}"),
                Err(e) => last_error = format!("Failed to read release metadata from {url}: {e}"),
            },
            Ok(resp) => last_error = format!("{url} returned HTTP {}", resp.status()),
            Err(e) => last_error = format!("Failed to check updates ({url}): {e}"),
        }
    }
    let body = body.ok_or_else(|| {
        if last_error.is_empty() {
            "Failed to check updates".to_string()
        } else {
            last_error
        }
    })?;
    let json: serde_json::Value = serde_json::from_str(&body)
        .map_err(|e| format!("Failed to parse release metadata: {e}"))?;

    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let latest_version = tag.trim_start_matches(['v', 'V']).to_string();
    let release_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("https://github.com/mttydev/miao/releases/latest")
        .to_string();
    let notes = json
        .get("body")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let published_at = json
        .get("published_at")
        .and_then(|v| v.as_str())
        .map(String::from);

    let asset = json
        .get("assets")
        .and_then(|v| v.as_array())
        .and_then(|assets| {
            assets.iter().find(|entry| {
                entry
                    .get("name")
                    .and_then(|n| n.as_str())
                    .is_some_and(|name| {
                        if cfg!(target_os = "macos") {
                            if cfg!(target_arch = "aarch64") {
                                name == "miao-desktop-macos-arm64.dmg"
                                    || name.ends_with("-macos-arm64.dmg")
                            } else {
                                name == "miao-desktop-macos-x64.dmg"
                                    || name.ends_with("-macos-x64.dmg")
                            }
                        } else if cfg!(target_os = "windows") {
                            name == "miao-desktop-windows-x64-setup.exe"
                                || name.ends_with("-windows-x64-setup.exe")
                        } else {
                            name.ends_with(".AppImage") || name.ends_with(".deb")
                        }
                    })
            })
        });

    let download_url = asset
        .and_then(|a| a.get("browser_download_url"))
        .and_then(|v| v.as_str())
        .map(String::from);
    let download_size = asset
        .and_then(|a| a.get("size"))
        .and_then(|v| v.as_u64())
        .and_then(|n| u32::try_from(n).ok());

    let has_update = !latest_version.is_empty() && is_newer_version(&latest_version, &current_version);

    Ok(DesktopUpdateCheck {
        current_version,
        latest_version,
        has_update,
        release_url,
        download_url,
        download_size,
        notes,
        published_at,
    })
}

#[tauri::command]
#[specta::specta]
async fn install_desktop_update(app: AppHandle, download_url: String) -> Result<(), String> {
    let trusted = download_url.starts_with("https://github.com/mttydev/miao/")
        || download_url.starts_with("https://objects.githubusercontent.com/")
        || download_url.starts_with("https://release-assets.githubusercontent.com/")
        || download_url.starts_with("https://miao.biz/downloads/");
    if !trusted {
        return Err("Untrusted update download URL".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(300))
            .user_agent("MiaoDesktop")
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

        let response = client
            .get(&download_url)
            .send()
            .await
            .map_err(|e| format!("Failed to download update: {e}"))?;

        if !response.status().is_success() {
            return Err(format!("Download failed with HTTP {}", response.status()));
        }

        let bytes = response
            .bytes()
            .await
            .map_err(|e| format!("Failed to read update payload: {e}"))?;

        let installer = std::env::temp_dir().join("MiaoDesktop-update-setup.exe");
        std::fs::write(&installer, &bytes)
            .map_err(|e| format!("Failed to write update installer: {e}"))?;

        stop_sidecar(&app).await;
        // Run Tauri's NSIS installer in single-step passive update mode and
        // relaunch MiaoDesktop automatically instead of forcing a manual
        // two-step uninstall + reinstall wizard.
        Command::new(&installer)
            .args(["/P", "/R", "/UPDATE"])
            .spawn()
            .map_err(|e| format!("Failed to launch update installer: {e}"))?;
        app.exit(0);
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        tauri_plugin_opener::open_url(download_url, None::<&str>)
            .map_err(|e| format!("Failed to open download link: {e}"))
    }
}

#[tauri::command]
#[specta::specta]
fn open_path(_app: AppHandle, path: String, app_name: Option<String>) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let app_name = app_name.map(|v| os::windows::resolve_windows_app_path(&v).unwrap_or(v));
        let is_powershell = app_name.as_ref().is_some_and(|v| {
            std::path::Path::new(v)
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.eq_ignore_ascii_case("powershell")
                        || name.eq_ignore_ascii_case("powershell.exe")
                })
        });

        if is_powershell {
            return os::windows::open_in_powershell(path);
        }

        return tauri_plugin_opener::open_path(path, app_name.as_deref())
            .map_err(|e| format!("Failed to open path: {e}"));
    }

    #[cfg(not(target_os = "windows"))]
    tauri_plugin_opener::open_path(path, app_name.as_deref())
        .map_err(|e| format!("Failed to open path: {e}"))
}

fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for byte in input.bytes() {
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return Err("Invalid base64 character in attachment".to_string()),
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

fn sanitize_upload_filename(name: &str) -> String {
    let base = std::path::Path::new(name)
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("attachment");
    let cleaned: String = base
        .chars()
        .map(|ch| {
            if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control()
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "attachment".to_string()
    } else {
        trimmed.chars().take(180).collect()
    }
}

#[derive(Clone, serde::Serialize, specta::Type)]
pub struct LocalFileInspection {
    pub name: String,
    pub mime: String,
    pub local_path: String,
    pub size: u64,
    pub data_base64: Option<String>,
}

fn infer_local_file_mime(path: &std::path::Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "ppt" => "application/vnd.ms-powerpoint",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xls" => "application/vnd.ms-excel",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "doc" => "application/msword",
        "txt" | "md" | "markdown" | "json" | "yaml" | "yml" | "toml" | "xml" | "log" | "csv" => {
            "text/plain"
        }
        _ => "application/octet-stream",
    }
}

const MAX_INLINE_IMAGE_INPUT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_INLINE_PDF_BYTES: u64 = 8 * 1024 * 1024;
const MAX_INLINE_TEXT_BYTES: u64 = 512 * 1024;
const MAX_OFFICE_EXTRACT_BYTES: u64 = 32 * 1024 * 1024;

#[tauri::command]
#[specta::specta]
async fn inspect_local_file(app: AppHandle, path: String) -> Result<LocalFileInspection, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("File path is empty".to_string());
    }
    let file_path = PathBuf::from(trimmed);
    let metadata =
        std::fs::metadata(&file_path).map_err(|e| format!("Failed to read file metadata: {e}"))?;
    if !metadata.is_file() {
        return Err(format!("Path is not a file: {trimmed}"));
    }
    if let Ok(canonical) = file_path.canonicalize()
        && let Some(picked) = app.try_state::<PickedFilesState>()
        && let Ok(mut guard) = picked.paths.lock()
    {
        guard.insert(canonical);
    }
    let name = file_path
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or(trimmed)
        .to_string();
    let mime = infer_local_file_mime(&file_path);
    let size = metadata.len();
    let inline_media = matches!(mime, "image/png" | "image/jpeg" | "image/gif" | "image/webp")
        && size <= MAX_INLINE_IMAGE_INPUT_BYTES;
    let inline_document = mime == "application/pdf" && size <= MAX_INLINE_PDF_BYTES;
    let inline_text = mime.starts_with("text/") && size <= MAX_INLINE_TEXT_BYTES;
    let office_document = matches!(
        mime,
        "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    ) && size <= MAX_OFFICE_EXTRACT_BYTES;
    // Read only the bytes the renderer can inline or extract; large files stay path references.
    let data_base64 = if inline_media || inline_document || inline_text || office_document {
        std::fs::read(&file_path).ok().map(|bytes| encode_base64(&bytes))
    } else {
        None
    };
    Ok(LocalFileInspection {
        name,
        mime: mime.to_string(),
        local_path: file_path.display().to_string(),
        size,
        data_base64,
    })
}

#[tauri::command]
#[specta::specta]
async fn save_desktop_attachment(
    app: AppHandle,
    name: String,
    data_base64: String,
) -> Result<String, String> {
    const MAX_UPLOAD_BYTES: usize = 100 * 1024 * 1024;
    let bytes = decode_base64(&data_base64)?;
    if bytes.len() > MAX_UPLOAD_BYTES {
        return Err(format!(
            "Attachment exceeds 100 MB limit ({} bytes)",
            bytes.len()
        ));
    }
    let saved_ws = server::get_workspace_dir(app.clone())
        .ok()
        .flatten()
        .map(PathBuf::from);
    let (workspace, _) = cli::resolve_workspace_and_db(&app, saved_ws.as_deref());
    let id = uuid::Uuid::new_v4().simple().to_string();
    let dir = workspace
        .join(".miao")
        .join("uploads")
        .join(format!("desktop_{}", &id[..16]));
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create upload directory {}: {e}", dir.display()))?;
    let file_path = dir.join(sanitize_upload_filename(&name));
    std::fs::write(&file_path, &bytes)
        .map_err(|e| format!("Failed to save attachment {}: {e}", file_path.display()))?;
    Ok(file_path.to_string_lossy().to_string())
}

#[tauri::command]
#[specta::specta]
async fn read_workspace_file_base64(app: AppHandle, path: String) -> Result<String, String> {
    const MAX_PREVIEW_BYTES: u64 = 15 * 1024 * 1024;
    let file_path = PathBuf::from(path.trim());
    let canonical = file_path
        .canonicalize()
        .map_err(|e| format!("Failed to resolve {}: {e}", file_path.display()))?;
    let mut allowed_roots: Vec<PathBuf> = Vec::new();
    let default_ws = cli::default_workspace_dir(&app);
    if let Ok(c) = default_ws.canonicalize() {
        allowed_roots.push(c);
    }
    if let Ok(Some(saved_ws)) = server::get_workspace_dir(app.clone()) {
        if let Ok(c) = PathBuf::from(saved_ws).canonicalize() {
            allowed_roots.push(c);
        }
    }
    if let Some(home) = dirs::home_dir() {
        let uploads = home.join(".local").join("share").join("miao").join("uploads");
        if let Ok(c) = uploads.canonicalize() {
            allowed_roots.push(c);
        }
    }
    let is_picked = app
        .try_state::<PickedFilesState>()
        .and_then(|picked| picked.paths.lock().ok().map(|guard| guard.contains(&canonical)))
        .unwrap_or(false);
    if !is_picked && !allowed_roots.iter().any(|root| canonical.starts_with(root)) {
        return Err("Access denied: file is outside the active workspace".to_string());
    }
    let meta = std::fs::metadata(&canonical)
        .map_err(|e| format!("Failed to inspect {}: {e}", canonical.display()))?;
    if !meta.is_file() {
        return Err(format!("Not a regular file: {}", canonical.display()));
    }
    if meta.len() > MAX_PREVIEW_BYTES {
        return Err(format!(
            "File exceeds 15 MB preview limit ({} bytes)",
            meta.len()
        ));
    }
    let bytes = std::fs::read(&canonical)
        .map_err(|e| format!("Failed to read {}: {e}", canonical.display()))?;
    Ok(encode_base64(&bytes))
}

#[tauri::command]
#[specta::specta]
async fn list_workspace_widgets(workspace: String) -> Result<Vec<String>, String> {
    const MAX_WIDGET_FILES: usize = 24;
    const MAX_WIDGET_BYTES: u64 = 512 * 1024;
    let dir = PathBuf::from(workspace.trim()).join(".miao").join("widgets");
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| format!("Failed to read {}: {e}", dir.display()))?
        .filter_map(|res| res.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        })
        .collect();
    entries.sort();
    let mut manifests = Vec::new();
    for path in entries.into_iter().take(MAX_WIDGET_FILES) {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() > MAX_WIDGET_BYTES {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&path) {
            manifests.push(raw);
        }
    }
    Ok(manifests)
}

#[derive(serde::Serialize, specta::Type)]
struct WorkspaceDocResponse {
    exists: bool,
    path: String,
    content: String,
}

fn resolve_workspace_doc_path(workspace: &str, kind: &str) -> Result<PathBuf, String> {
    let base = workspace.trim();
    if base.is_empty() {
        return Err("Workspace path is empty".to_string());
    }
    let root = PathBuf::from(base);
    match kind {
        "memory" => Ok(root.join(".miao").join("MEMORY.md")),
        "agents" => Ok(root.join("AGENTS.md")),
        _ => Err(format!("Unsupported workspace document kind: {kind}")),
    }
}

#[tauri::command]
#[specta::specta]
async fn read_workspace_doc(workspace: String, kind: String) -> Result<WorkspaceDocResponse, String> {
    const MAX_DOC_BYTES: u64 = 256 * 1024;
    let target = resolve_workspace_doc_path(&workspace, &kind)?;
    let path_str = target.to_string_lossy().into_owned();
    if !target.is_file() {
        return Ok(WorkspaceDocResponse {
            exists: false,
            path: path_str,
            content: String::new(),
        });
    }
    let meta = std::fs::metadata(&target)
        .map_err(|e| format!("Failed to inspect {}: {e}", target.display()))?;
    if meta.len() > MAX_DOC_BYTES {
        return Err(format!(
            "{} exceeds the 256 KB editor limit ({} bytes)",
            target.display(),
            meta.len()
        ));
    }
    let content = std::fs::read_to_string(&target)
        .map_err(|e| format!("Failed to read {}: {e}", target.display()))?;
    Ok(WorkspaceDocResponse {
        exists: true,
        path: path_str,
        content,
    })
}

#[tauri::command]
#[specta::specta]
async fn write_workspace_doc(
    workspace: String,
    kind: String,
    content: String,
) -> Result<WorkspaceDocResponse, String> {
    const MAX_DOC_BYTES: usize = 256 * 1024;
    if content.len() > MAX_DOC_BYTES {
        return Err("Document content exceeds the 256 KB limit".to_string());
    }
    let target = resolve_workspace_doc_path(&workspace, &kind)?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
    }
    std::fs::write(&target, content.as_bytes())
        .map_err(|e| format!("Failed to write {}: {e}", target.display()))?;
    Ok(WorkspaceDocResponse {
        exists: true,
        path: target.to_string_lossy().into_owned(),
        content,
    })
}

#[cfg(target_os = "macos")]
fn check_macos_app(app_name: &str) -> bool {
    // Check common installation locations
    let mut app_locations = vec![
        format!("/Applications/{}.app", app_name),
        format!("/System/Applications/{}.app", app_name),
    ];

    if let Ok(home) = std::env::var("HOME") {
        app_locations.push(format!("{}/Applications/{}.app", home, app_name));
    }

    for location in app_locations {
        if std::path::Path::new(&location).exists() {
            return true;
        }
    }

    // Also check if command exists in PATH
    Command::new("which")
        .arg(app_name)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

#[derive(serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum LinuxDisplayBackend {
    Wayland,
    Auto,
}

#[tauri::command]
#[specta::specta]
fn get_display_backend() -> Option<LinuxDisplayBackend> {
    #[cfg(target_os = "linux")]
    {
        let prefer = linux_display::read_wayland().unwrap_or(false);
        return Some(if prefer {
            LinuxDisplayBackend::Wayland
        } else {
            LinuxDisplayBackend::Auto
        });
    }

    #[cfg(not(target_os = "linux"))]
    None
}

#[tauri::command]
#[specta::specta]
fn set_display_backend(_app: AppHandle, _backend: LinuxDisplayBackend) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let prefer = matches!(_backend, LinuxDisplayBackend::Wayland);
        return linux_display::write_wayland(&_app, prefer);
    }

    #[cfg(not(target_os = "linux"))]
    Ok(())
}

#[cfg(target_os = "linux")]
fn check_linux_app(app_name: &str) -> bool {
    return true;
}

#[tauri::command]
#[specta::specta]
fn wsl_path(path: String, mode: Option<WslPathMode>) -> Result<String, String> {
    if !cfg!(windows) {
        return Ok(path);
    }

    let flag = match mode.unwrap_or(WslPathMode::Linux) {
        WslPathMode::Windows => "-w",
        WslPathMode::Linux => "-u",
    };

    let output = if path.starts_with('~') {
        let suffix = path.strip_prefix('~').unwrap_or("");
        Command::new("wsl")
            .args(["-e", "sh", "-lc", "wslpath \"$1\" \"$HOME$2\"", "_", flag, suffix])
            .output()
            .map_err(|e| format!("Failed to run wslpath: {e}"))?
    } else {
        Command::new("wsl")
            .args(["-e", "wslpath", flag, &path])
            .output()
            .map_err(|e| format!("Failed to run wslpath: {e}"))?
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.is_empty() {
            return Err("wslpath failed".to_string());
        }
        return Err(stderr);
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = make_specta_builder();

    #[cfg(debug_assertions)] // <- Only export on non-release builds
    export_types(&builder);

    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // Focus existing window when another instance is launched
            restore_main_window(app);
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_os::init())
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(window_state_flags())
                .with_denylist(&[LoadingWindow::LABEL])
                .build(),
        )
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_http::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(crate::window_customizer::PinchZoomDisablePlugin)
        .plugin(tauri_plugin_decorum::init())
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            let handle = app.handle().clone();

            let log_dir = app
                .path()
                .app_log_dir()
                .expect("failed to resolve app log dir");
            // Hold the guard in managed state so it lives for the app's lifetime,
            // ensuring all buffered logs are flushed on shutdown.
            handle.manage(logging::init(&log_dir));
            handle.manage(providers::OAuthFlowStore::default());
            handle.manage(RemoteHostState::default());
            handle.manage(PickedFilesState::default());

            builder.mount_events(&handle);
            #[cfg(target_os = "windows")]
            if let Err(err) = setup_windows_tray(app) {
                tracing::warn!(error = %err, "Failed to initialize Windows system tray");
            }
            tauri::async_runtime::spawn(initialize(handle));

            Ok(())
        });

    if UPDATER_ENABLED {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }

    builder
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let RunEvent::Reopen {
                has_visible_windows,
                ..
            } = event
            {
                if !has_visible_windows {
                    restore_main_window(app);
                }
            }
            if let RunEvent::ExitRequested { ref api, code, .. } = event {
                if code.is_none() && windows::is_recovering_main_window() {
                    tracing::info!("Preventing exit while recovering main window");
                    api.prevent_exit();
                }
            }
            if let RunEvent::Exit = event {
                tracing::info!("Received Exit");

                kill_sidecar(app.clone());
            }
        });
}

fn restore_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MainWindow::LABEL) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        windows::sync_main_window_bounds(app);
    }
}

#[cfg(target_os = "windows")]
fn setup_windows_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let show_item = MenuItem::with_id(app, "tray-show", "显示 MiaoDesktop", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "tray-quit", "退出 MiaoDesktop", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id("miao-tray")
        .tooltip("MiaoDesktop")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "tray-show" => restore_main_window(app),
            "tray-quit" => {
                kill_sidecar(app.clone());
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => {
                restore_main_window(tray.app_handle());
            }
            _ => {}
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    let _ = builder.build(app)?;
    Ok(())
}

fn make_specta_builder() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::<tauri::Wry>::new()
        // Then register them (separated by a comma)
        .commands(tauri_specta::collect_commands![
            kill_sidecar,
            cli::install_cli,
            await_initialization,
            server::get_default_server_url,
            server::set_default_server_url,
            server::get_workspace_dir,
            switch_workspace,
            server::get_wsl_config,
            server::set_wsl_config,
            get_display_backend,
            set_display_backend,
            markdown::parse_markdown_command,
            check_app_exists,
            wsl_path,
            resolve_app_path,
            mark_frontend_ready,
            get_app_info,
            open_config_dir,
            check_desktop_update,
            install_desktop_update,
            open_path,
            inspect_local_file,
            save_desktop_attachment,
            read_workspace_file_base64,
            list_workspace_widgets,
            read_workspace_doc,
            write_workspace_doc,
            providers::list_stored_credentials,
            providers::list_custom_providers,
            providers::save_provider_api_key,
            providers::remove_provider_credential,
            providers::start_provider_oauth,
            providers::poll_provider_oauth,
            providers::cancel_provider_oauth,
            providers::open_external_url,
            providers::sync_miao_account_wallet,
            providers::login_miao_account_github,
            providers::login_miao_account_email,
            providers::login_miao_account_phone,
            providers::logout_miao_account_wallet,
            providers::get_remote_control_status,
            providers::set_remote_control_enabled
        ])
        .events(tauri_specta::collect_events![
            LoadingWindowComplete,
            SqliteMigrationProgress
        ])
        .error_handling(tauri_specta::ErrorHandlingMode::Throw)
}

fn export_types(builder: &tauri_specta::Builder<tauri::Wry>) {
    builder
        .export(
            specta_typescript::Typescript::default(),
            "../src/bindings.ts",
        )
        .expect("Failed to export typescript bindings");
}

#[cfg(test)]
#[test]
fn test_export_types() {
    let builder = make_specta_builder();
    export_types(&builder);
}

#[derive(tauri_specta::Event, serde::Deserialize, specta::Type)]
struct LoadingWindowComplete;

async fn initialize(app: AppHandle) {
    tracing::info!("Initializing app");

    let (init_tx, init_rx) = watch::channel(InitStep::ServerWaiting);

    setup_app(&app, init_rx);
    spawn_cli_sync_task(app.clone());

    // Spawn sidecar immediately - credentials are known before health check
    let port = get_sidecar_port();
    let hostname = "127.0.0.1";
    let url = format!("http://{hostname}:{port}");
    let password = uuid::Uuid::new_v4().to_string();
    let saved_workspace = server::get_workspace_dir(app.clone())
        .ok()
        .flatten()
        .map(PathBuf::from)
        .filter(|path| path.is_dir());

    tracing::info!("Spawning sidecar on {url}");
    let (_, initial_db_path) = cli::resolve_workspace_and_db(&app, saved_workspace.as_deref());
    let (child, health_check, workspace) = server::spawn_local_server(
        app.clone(),
        hostname.to_string(),
        port,
        password.clone(),
        saved_workspace.as_deref(),
    );

    set_remote_host_runtime(&app, url.clone(), password.clone(), initial_db_path);

    // Make sidecar credentials available immediately (before health check completes)
    let (ready_tx, ready_rx) = oneshot::channel();
    let _ = ready_tx.send(ServerReadyData {
        url: url.clone(),
        username: Some("miao".to_string()),
        password: Some(password),
        workspace: Some(workspace.display().to_string()),
    });
    app.manage(SidecarReady(ready_rx.shared()));
    app.manage(ServerState {
        child: Arc::new(Mutex::new(Some(child))),
    });

    // The Rust engine initializes its own SQLite database directly under app_local_data_dir()/engine/miao.db
    // and does not emit legacy `sqlite-migration:done` markers. Waiting on the old migration channel
    // caused fresh installs to hang indefinitely on the loading window.
    let loading_task = tokio::spawn({
        let app = app.clone();
        async move {
            // Wait for sidecar to become healthy
            let res = timeout(Duration::from_secs(30), health_check.0).await;
            match res {
                Ok(Ok(Ok(()))) => {
                    tracing::info!("Sidecar health check OK");
                    sync_remote_host_process(&app);
                }
                Ok(Ok(Err(e))) => tracing::error!("Sidecar health check failed: {e}"),
                Ok(Err(e)) => tracing::error!("Sidecar health check task failed: {e}"),
                Err(_) => tracing::error!("Sidecar health check timed out"),
            }

            tracing::info!("Loading task finished");
        }
    })
    .map_err(|_| ())
    .shared();

    // Create main window immediately - the web app handles its own loading/health gate
    MainWindow::create(&app).expect("Failed to create main window");

    let _ = loading_task.await;

    tracing::info!("Loading done, completing initialisation");
    let _ = init_tx.send(InitStep::Done);
}

fn setup_app(app: &tauri::AppHandle, init_rx: watch::Receiver<InitStep>) {
    #[cfg(any(target_os = "linux", all(debug_assertions, windows)))]
    app.deep_link().register_all().ok();

    app.manage(InitState { current: init_rx });
}

fn spawn_cli_sync_task(app: AppHandle) {
    tokio::spawn(async move {
        if let Err(e) = sync_cli(app) {
            tracing::error!("Failed to sync CLI: {e}");
        }
    });
}


fn get_sidecar_port() -> u32 {
    option_env!("MIAO_PORT")
        .map(|s| s.to_string())
        .or_else(|| std::env::var("MIAO_PORT").ok())
        .and_then(|port_str| port_str.parse().ok())
        .unwrap_or_else(|| {
            TcpListener::bind("127.0.0.1:0")
                .expect("Failed to bind to find free port")
                .local_addr()
                .expect("Failed to get local address")
                .port()
        }) as u32
}
