use crate::{
    constants::{UPDATER_ENABLED, window_state_flags},
    server::get_wsl_config,
};
use std::{
    ops::Deref,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::Duration,
};
#[cfg(windows)]
use std::sync::atomic::AtomicU32;
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_window_state::AppHandleExt;
use tokio::sync::mpsc;

#[cfg(target_os = "linux")]
use std::sync::OnceLock;

#[cfg(target_os = "linux")]
fn use_decorations() -> bool {
    static DECORATIONS: OnceLock<bool> = OnceLock::new();
    *DECORATIONS.get_or_init(|| {
        crate::linux_windowing::use_decorations(&crate::linux_windowing::SessionEnv::capture())
    })
}

#[cfg(not(target_os = "linux"))]
fn use_decorations() -> bool {
    true
}

static WINDOW_GENERATION: AtomicU64 = AtomicU64::new(0);
static FRONTEND_READY: AtomicBool = AtomicBool::new(false);
static RECOVERY_IN_PROGRESS: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
static RECOVERY_ATTEMPTS: AtomicU32 = AtomicU32::new(0);
#[cfg(windows)]
static ACTIVE_LAUNCH_MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
#[cfg(windows)]
const MAX_WEBVIEW2_RECOVERY_ATTEMPTS: u32 = 2;
#[cfg(windows)]
const STARTUP_READY_TIMEOUT: Duration = Duration::from_secs(8);
#[cfg(windows)]
const GPU_SANDBOX_FALLBACK_MARKER: &str = "webview2-disable-gpu-sandbox.flag";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WebviewLaunchMode {
    Default,
    #[cfg(windows)]
    GpuSandboxDisabled,
    #[cfg(windows)]
    InProcessSoftwareGpu,
}

#[cfg(windows)]
impl WebviewLaunchMode {
    fn as_u8(self) -> u8 {
        match self {
            Self::Default => 0,
            Self::GpuSandboxDisabled => 1,
            Self::InProcessSoftwareGpu => 2,
        }
    }
}

pub fn is_recovering_main_window() -> bool {
    RECOVERY_IN_PROGRESS.load(Ordering::SeqCst)
}

pub fn mark_frontend_ready(app: &AppHandle) {
    FRONTEND_READY.store(true, Ordering::SeqCst);
    #[cfg(windows)]
    if ACTIVE_LAUNCH_MODE.load(Ordering::SeqCst) != WebviewLaunchMode::Default.as_u8() {
        persist_gpu_sandbox_fallback(app);
    }
    sync_main_window_bounds(app);
}

pub fn sync_main_window_bounds(app: &AppHandle) {
    #[cfg(windows)]
    if let Some(window) = app.get_webview_window(MainWindow::LABEL) {
        sync_webview2_bounds(&window);
    }
    #[cfg(not(windows))]
    let _ = app;
}

fn has_saved_window_state(app: &AppHandle) -> bool {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join(".window-state.json").is_file())
        .unwrap_or(false)
}

pub struct MainWindow(WebviewWindow);

impl Deref for MainWindow {
    type Target = WebviewWindow;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl MainWindow {
    pub const LABEL: &str = "main";

    pub fn create(app: &AppHandle) -> Result<Self, tauri::Error> {
        #[cfg(windows)]
        let initial_mode = if has_gpu_sandbox_fallback_marker(app) {
            tracing::info!("Launching Windows WebView2 with --disable-gpu-sandbox from saved fallback");
            WebviewLaunchMode::GpuSandboxDisabled
        } else {
            WebviewLaunchMode::Default
        };
        #[cfg(not(windows))]
        let initial_mode = WebviewLaunchMode::Default;
        Self::create_with_mode(app, initial_mode)
    }

    fn create_with_mode(app: &AppHandle, mode: WebviewLaunchMode) -> Result<Self, tauri::Error> {
        if let Some(window) = app.get_webview_window(Self::LABEL) {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
            #[cfg(windows)]
            sync_webview2_bounds(&window);
            return Ok(Self(window));
        }

        let generation = WINDOW_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        #[cfg(not(windows))]
        let _ = generation;
        #[cfg(windows)]
        ACTIVE_LAUNCH_MODE.store(mode.as_u8(), Ordering::SeqCst);
        FRONTEND_READY.store(false, Ordering::SeqCst);

        let wsl_enabled = get_wsl_config(app.clone())
            .ok()
            .map(|v| v.enabled)
            .unwrap_or(false);
        let decorations = use_decorations();
        let has_saved_state = has_saved_window_state(app);

        let mut window_builder = base_window_config(
            WebviewWindowBuilder::new(app, Self::LABEL, WebviewUrl::App("/".into())),
            app,
            decorations,
            mode,
        )
        .title("MiaoDesktop")
        .inner_size(1280.0, 860.0)
        .min_inner_size(800.0, 560.0)
        .background_color(tauri::window::Color(0xFA, 0xFA, 0xFA, 0xFF))
        .disable_drag_drop_handler()
        .zoom_hotkeys_enabled(false)
        // Build hidden so tauri-plugin-window-state and Windows overlay titlebar
        // subclassing finish before the first frame paints.
        .visible(false)
        .initialization_script(format!(
            r#"
            window.__MIAO__ ??= {{}};
            window.__MIAO__.updaterEnabled = {UPDATER_ENABLED};
            window.__MIAO__.wsl = {wsl_enabled};
          "#
        ));

        // Only maximize on first launch; otherwise let tauri-plugin-window-state
        // restore saved geometry without a maximize->restore flash.
        if !has_saved_state {
            window_builder = window_builder.maximized(true);
        }

        let window = window_builder.build()?;

        if let Some(icon) = app.default_window_icon().cloned() {
            let _ = window.set_icon(icon);
        }

        setup_window_state_listener(app, &window);

        #[cfg(windows)]
        {
            use tauri_plugin_decorum::WebviewWindowExt;
            let _ = window.create_overlay_titlebar();
            attach_webview2_recovery(app, &window, generation);
            sync_webview2_bounds(&window);
        }

        // The builder background is a light fallback; align the native window
        // background with the current appearance while still hidden so the
        // first visible frame matches dark mode before the webview paints.
        #[cfg(target_os = "macos")]
        if let Ok(theme) = window.theme() {
            let background = if matches!(theme, tauri::Theme::Dark) {
                tauri::window::Color(0x08, 0x08, 0x08, 0xFF)
            } else {
                tauri::window::Color(0xFA, 0xFA, 0xFA, 0xFF)
            };
            let _ = window.set_background_color(Some(background));
        }

        let _ = window.show();
        // Ensure window is focused after creation (e.g., after update/relaunch)
        let _ = window.set_focus();

        #[cfg(windows)]
        {
            sync_webview2_bounds(&window);
            let app_for_bounds = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(150)).await;
                if WINDOW_GENERATION.load(Ordering::SeqCst) == generation {
                    sync_main_window_bounds(&app_for_bounds);
                }
            });
            spawn_startup_watchdog(app.clone(), generation);
        }

        Ok(Self(window))
    }
}

fn setup_window_state_listener(app: &AppHandle, window: &WebviewWindow) {
    let (tx, mut rx) = mpsc::channel::<()>(1);

    window.on_window_event(move |event| {
        use tauri::WindowEvent;
        if !matches!(event, WindowEvent::Moved(_) | WindowEvent::Resized(_)) {
            return;
        }
        let _ = tx.try_send(());
    });

    tokio::spawn({
        let app = app.clone();

        async move {
            let save = || {
                let handle = app.clone();
                let app = app.clone();
                let _ = handle.run_on_main_thread(move || {
                    let _ = app.save_window_state(window_state_flags());
                });
            };

            while rx.recv().await.is_some() {
                tokio::time::sleep(Duration::from_millis(200)).await;

                save();
            }
        }
    });
}

#[cfg(windows)]
fn gpu_sandbox_fallback_marker_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path()
        .app_local_data_dir()
        .ok()
        .map(|dir| dir.join(GPU_SANDBOX_FALLBACK_MARKER))
}

#[cfg(windows)]
fn has_gpu_sandbox_fallback_marker(app: &AppHandle) -> bool {
    gpu_sandbox_fallback_marker_path(app)
        .map(|path| path.is_file())
        .unwrap_or(false)
}

#[cfg(windows)]
fn persist_gpu_sandbox_fallback(app: &AppHandle) {
    let Some(path) = gpu_sandbox_fallback_marker_path(app) else {
        return;
    };
    if path.is_file() {
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(err) = std::fs::write(&path, "1\n") {
        tracing::warn!(path = %path.display(), error = %err, "Failed to persist WebView2 GPU sandbox fallback marker");
    }
}

#[cfg(windows)]
fn webview2_data_dir(app: &AppHandle, mode: WebviewLaunchMode) -> std::path::PathBuf {
    let base = app
        .path()
        .config_dir()
        .expect("Failed to get config dir")
        .join(app.config().product_name.clone().unwrap());
    match mode {
        WebviewLaunchMode::InProcessSoftwareGpu => base.join("safe-mode"),
        WebviewLaunchMode::Default | WebviewLaunchMode::GpuSandboxDisabled => base,
    }
}

#[cfg(windows)]
fn clear_webview2_gpu_caches(data_dir: &std::path::Path) {
    let eb_dir = data_dir.join("EBWebView");
    for cache_dir in ["GrShaderCache", "ShaderCache", "GPUPersistentCache"] {
        let path = eb_dir.join(cache_dir);
        if path.exists() {
            if let Err(err) = std::fs::remove_dir_all(&path) {
                tracing::warn!(path = %path.display(), error = %err, "Failed to clear WebView2 GPU cache");
            }
        }
    }
}

#[cfg(windows)]
fn sync_webview2_bounds(window: &WebviewWindow) {
    let Ok(size) = window.inner_size() else {
        return;
    };
    if size.width == 0 || size.height == 0 {
        return;
    }
    let width = size.width as i32;
    let height = size.height as i32;
    let _ = window.with_webview(move |webview| unsafe {
        let controller = webview.controller();
        let mut rect = Default::default();
        if controller.Bounds(&mut rect).is_ok() {
            if rect.left != 0 || rect.top != 0 || rect.right != width || rect.bottom != height {
                rect.left = 0;
                rect.top = 0;
                rect.right = width;
                rect.bottom = height;
                let _ = controller.SetBounds(rect);
            }
        }
        let _ = controller.NotifyParentWindowPositionChanged();
    });
}

#[cfg(windows)]
fn attach_webview2_recovery(app: &AppHandle, window: &WebviewWindow, generation: u64) {
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_PROCESS_FAILED_KIND,
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
        },
        ProcessFailedEventHandler,
    };

    let app_handle = app.clone();
    let _ = window.with_webview(move |webview| unsafe {
        let Ok(core) = webview.controller().CoreWebView2() else {
            return;
        };

        let handler = ProcessFailedEventHandler::create(Box::new(move |sender, args| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(args) = args {
                let _ = args.ProcessFailedKind(&mut kind);
            }

            tracing::error!(
                generation,
                kind = kind.0,
                frontend_ready = FRONTEND_READY.load(Ordering::SeqCst),
                "WebView2 ProcessFailed event received"
            );

            match kind {
                COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
                    trigger_webview2_recovery(app_handle.clone(), generation, "browser_process_exited");
                }
                COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                | COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE => {
                    if FRONTEND_READY.load(Ordering::SeqCst) {
                        if let Some(webview) = sender {
                            let _ = webview.Reload();
                        }
                    } else {
                        trigger_webview2_recovery(
                            app_handle.clone(),
                            generation,
                            "render_process_failed",
                        );
                    }
                }
                COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED => {
                    tracing::warn!(generation, "WebView2 GPU process exited");
                }
                _ => {}
            }

            Ok(())
        }));

        let mut token = Default::default();
        if let Err(err) = core.add_ProcessFailed(&handler, &mut token) {
            tracing::warn!(error = %err, "Failed to register WebView2 ProcessFailed handler");
        }
    });
}

#[cfg(windows)]
fn spawn_startup_watchdog(app: AppHandle, generation: u64) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(STARTUP_READY_TIMEOUT).await;
        if WINDOW_GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }
        if FRONTEND_READY.load(Ordering::SeqCst) {
            return;
        }
        if app.get_webview_window(MainWindow::LABEL).is_none() {
            return;
        }
        tracing::warn!(
            generation,
            timeout_secs = STARTUP_READY_TIMEOUT.as_secs(),
            "Main window frontend did not signal readiness; triggering WebView2 recovery"
        );
        trigger_webview2_recovery(app, generation, "startup_timeout");
    });
}

#[cfg(windows)]
fn trigger_webview2_recovery(app: AppHandle, generation: u64, reason: &'static str) {
    if WINDOW_GENERATION.load(Ordering::SeqCst) != generation {
        return;
    }
    if RECOVERY_IN_PROGRESS.swap(true, Ordering::SeqCst) {
        return;
    }

    let attempt = RECOVERY_ATTEMPTS.fetch_add(1, Ordering::SeqCst) + 1;
    if attempt > MAX_WEBVIEW2_RECOVERY_ATTEMPTS {
        RECOVERY_IN_PROGRESS.store(false, Ordering::SeqCst);
        tracing::error!(
            reason,
            attempt,
            "WebView2 recovery attempt limit reached; leaving current window intact"
        );
        return;
    }

    let current_mode = ACTIVE_LAUNCH_MODE.load(Ordering::SeqCst);
    let next_mode = if attempt == 1 && current_mode == WebviewLaunchMode::Default.as_u8() {
        WebviewLaunchMode::GpuSandboxDisabled
    } else {
        WebviewLaunchMode::InProcessSoftwareGpu
    };

    tracing::warn!(
        generation,
        reason,
        attempt,
        mode = ?next_mode,
        "Recovering Windows main window after WebView2 failure"
    );

    tauri::async_runtime::spawn(async move {
        if let Some(window) = app.get_webview_window(MainWindow::LABEL) {
            let _ = window.destroy();
        }

        // Wait briefly for the old HWND and WebView2 environment to release file locks.
        tokio::time::sleep(Duration::from_millis(450)).await;

        let primary_dir = webview2_data_dir(&app, WebviewLaunchMode::Default);
        clear_webview2_gpu_caches(&primary_dir);

        let result = MainWindow::create_with_mode(&app, next_mode);
        if let Err(err) = result {
            tracing::error!(
                error = %err,
                mode = ?next_mode,
                "Failed to recreate main window in fallback mode"
            );
            if next_mode != WebviewLaunchMode::InProcessSoftwareGpu {
                if let Err(fallback_err) =
                    MainWindow::create_with_mode(&app, WebviewLaunchMode::InProcessSoftwareGpu)
                {
                    tracing::error!(
                        error = %fallback_err,
                        "Failed to recreate main window in isolated in-process software mode"
                    );
                }
            }
        }

        RECOVERY_IN_PROGRESS.store(false, Ordering::SeqCst);
    });
}

pub struct LoadingWindow(WebviewWindow);

impl Deref for LoadingWindow {
    type Target = WebviewWindow;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl LoadingWindow {
    pub const LABEL: &str = "loading";

    pub fn create(app: &AppHandle) -> Result<Self, tauri::Error> {
        let decorations = use_decorations();

        let window_builder = base_window_config(
            WebviewWindowBuilder::new(app, Self::LABEL, tauri::WebviewUrl::App("/loading".into())),
            app,
            decorations,
            WebviewLaunchMode::Default,
        )
        .center()
        .resizable(false)
        .inner_size(640.0, 480.0)
        .visible(true);

        let window = window_builder.build()?;
        if let Some(icon) = app.default_window_icon().cloned() {
            let _ = window.set_icon(icon);
        }
        Ok(Self(window))
    }
}

fn base_window_config<'a, R: Runtime, M: Manager<R>>(
    window_builder: WebviewWindowBuilder<'a, R, M>,
    _app: &AppHandle,
    decorations: bool,
    _mode: WebviewLaunchMode,
) -> WebviewWindowBuilder<'a, R, M> {
    let window_builder = window_builder.decorations(decorations);

    #[cfg(windows)]
    let window_builder = {
        // Some VPNs set a global/system proxy that WebView2 applies even for loopback
        // connections, which breaks the app's localhost sidecar server.
        // Note: when setting additional args, we must re-apply wry's default
        // `--disable-features=...` flags.
        let browser_args = match _mode {
            WebviewLaunchMode::Default => {
                "--proxy-bypass-list=<-loopback> --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection"
            }
            WebviewLaunchMode::GpuSandboxDisabled => {
                "--proxy-bypass-list=<-loopback> --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-gpu-sandbox"
            }
            WebviewLaunchMode::InProcessSoftwareGpu => {
                "--proxy-bypass-list=<-loopback> --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-gpu-sandbox --in-process-gpu --disable-gpu --disable-gpu-compositing"
            }
        };

        window_builder
            .additional_browser_args(browser_args)
            .data_directory(webview2_data_dir(_app, _mode))
            .decorations(false)
    };

    #[cfg(target_os = "macos")]
    let window_builder = window_builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(tauri::LogicalPosition::new(12.0, 18.0));

    window_builder
}
