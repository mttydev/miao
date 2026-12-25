use tauri_plugin_window_state::StateFlags;

pub const SETTINGS_STORE: &str = "miao.settings.dat";
pub const DEFAULT_SERVER_URL_KEY: &str = "defaultServerUrl";
pub const WSL_ENABLED_KEY: &str = "wslEnabled";
pub const WORKSPACE_DIR_KEY: &str = "workspaceDir";
pub const REMOTE_CONTROL_ENABLED_KEY: &str = "remoteControlEnabled";
pub const UPDATER_ENABLED: bool = option_env!("TAURI_SIGNING_PRIVATE_KEY").is_some();

pub fn window_state_flags() -> StateFlags {
    StateFlags::all() - StateFlags::DECORATIONS - StateFlags::VISIBLE
}
