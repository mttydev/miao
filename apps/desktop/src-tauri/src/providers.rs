use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::State;

const OPENAI_ISSUER: &str = "https://auth.openai.com";
const OPENAI_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const GITHUB_COPILOT_ISSUER: &str = "https://github.com";
const GITHUB_COPILOT_CLIENT_ID: &str = "Ov23li8tweQw6odWQebz";
const MIAO_CN_HUB_ORIGIN: &str = "https://hub.miao.biz";
const MIAO_CN_WALLET_ORIGIN: &str = "https://miao.biz";
const MIAO_CN_INTEGRATION: &str = "miao-cn";
const USER_AGENT: &str = concat!("miao-desktop/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Serialize, specta::Type, Debug)]
pub struct MiaoAccountStatus {
    pub connected: bool,
    pub user_name: Option<String>,
    pub hub_url: String,
    pub currency: String,
    pub used: f64,
    pub limit: Option<f64>,
    pub models: Vec<String>,
    pub topup_url: String,
    pub source: String,
    pub newly_synced: bool,
}

#[derive(Clone, Serialize, specta::Type, Debug)]
pub struct StoredCredentialSummary {
    pub id: String,
    pub integration: String,
    pub label: String,
    pub kind: String,
    pub method_id: Option<String>,
    pub account_id: Option<String>,
    pub expired: bool,
    pub active: bool,
}

#[derive(Clone, Serialize, specta::Type, Debug)]
pub struct CustomProviderConfig {
    pub id: String,
    pub api_type: String,
    pub base_url: Option<String>,
    pub models: Vec<String>,
}

#[derive(Clone, Serialize, specta::Type, Debug)]
pub struct OAuthStartResult {
    pub flow_id: String,
    pub provider: String,
    pub verification_url: String,
    pub user_code: String,
    pub interval_ms: u32,
    pub expires_in_secs: u32,
}

#[derive(Clone, Serialize, specta::Type, Debug)]
pub struct OAuthPollResult {
    pub status: String,
    pub integration: Option<String>,
    pub account_id: Option<String>,
    pub interval_ms: Option<u32>,
    pub message: Option<String>,
}

#[derive(Clone, Debug)]
enum OAuthKind {
    OpenAI,
    GitHubCopilot,
}

#[derive(Clone, Debug)]
struct PendingOAuth {
    kind: OAuthKind,
    device_id: String,
    user_code: String,
    deadline: Instant,
    interval: Duration,
}

#[derive(Default)]
pub struct OAuthFlowStore {
    flows: Mutex<HashMap<String, PendingOAuth>>,
}

/// Resolves the shared `miao.db` credential store path using the exact same
/// precedence as `miao-cli` (`MIAO_ENGINE_CREDENTIAL_DB`, `MIAO_DATA_HOME`,
/// `XDG_DATA_HOME/miao`, and `<home>/.local/share/miao`), while falling back to
/// `dirs::home_dir()` so Windows without `HOME` stays aligned.
pub fn credential_db_path() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("MIAO_ENGINE_CREDENTIAL_DB").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    if let Some(dir) = std::env::var_os("MIAO_DATA_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir).join("miao.db"));
    }
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir).join("miao").join("miao.db"));
    }
    let home = dirs::home_dir().ok_or_else(|| "Unable to determine home directory".to_string())?;
    Ok(home.join(".local").join("share").join("miao").join("miao.db"))
}

pub fn config_dir_path() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("MIAO_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    dirs::home_dir()
        .map(|home| home.join(".config").join("miao"))
        .or_else(|| dirs::config_dir().map(|dir| dir.join("miao")))
        .ok_or_else(|| "Unable to determine miao config directory".to_string())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn open_credential_db(path: &Path) -> Result<rusqlite::Connection, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create credential directory: {e}"))?;
    }
    let conn = rusqlite::Connection::open(path)
        .map_err(|e| format!("Failed to open credential database: {e}"))?;
    let _ = conn.busy_timeout(Duration::from_secs(3));
    conn.execute(
        "CREATE TABLE IF NOT EXISTS credential(
            id text primary key,
            integration_id text,
            label text,
            value text,
            active integer,
            time_created integer,
            time_updated integer
        )",
        [],
    )
    .map_err(|e| format!("Failed to initialize credential table: {e}"))?;
    Ok(conn)
}

fn validate_integration_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err("Provider ID must be 1–64 characters".to_string());
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err("Provider ID may only contain letters, numbers, '-', '_', and '.'".to_string());
    }
    Ok(trimmed)
}

fn upsert_credential_in(
    path: &Path,
    integration: &str,
    label: &str,
    value: &Value,
) -> Result<(), String> {
    let conn = open_credential_db(path)?;
    let now = now_ms();
    let encoded = serde_json::to_string(value)
        .map_err(|e| format!("Failed to serialize credential value: {e}"))?;
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM credential WHERE integration_id = ?1 AND COALESCE(label, '') = ?2 LIMIT 1",
            rusqlite::params![integration, label],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("Failed to query existing credential: {e}"))?;
    let id = existing.unwrap_or_else(|| format!("cred_{}", uuid::Uuid::new_v4().simple()));
    conn.execute(
        "INSERT INTO credential(id, integration_id, label, value, active, time_created, time_updated)
         VALUES(?1, ?2, ?3, ?4, 1, ?5, ?5)
         ON CONFLICT(id) DO UPDATE SET
            value = excluded.value,
            active = 1,
            time_updated = excluded.time_updated",
        rusqlite::params![id, integration, label, encoded, now],
    )
    .map_err(|e| format!("Failed to save credential: {e}"))?;
    Ok(())
}

fn list_credentials_in(path: &Path) -> Result<Vec<StoredCredentialSummary>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let conn = rusqlite::Connection::open(path)
        .map_err(|e| format!("Failed to open credential database: {e}"))?;
    let _ = conn.busy_timeout(Duration::from_secs(2));
    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='credential')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(false);
    if !has_table {
        return Ok(Vec::new());
    }
    let mut stmt = conn
        .prepare(
            "SELECT id, integration_id, COALESCE(label, ''), value, COALESCE(active, 1)
             FROM credential
             ORDER BY integration_id ASC, time_updated DESC",
        )
        .map_err(|e| format!("Failed to query credentials: {e}"))?;
    let now = now_ms();
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })
        .map_err(|e| format!("Failed to read credentials: {e}"))?;

    let mut out = Vec::new();
    for item in rows {
        let Ok((id, integration, label, raw_value, active)) = item else {
            continue;
        };
        let parsed: Value = serde_json::from_str(&raw_value).unwrap_or(Value::Null);
        let kind = parsed
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let method_id = parsed
            .get("methodID")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let account_id = parsed
            .get("metadata")
            .and_then(|m| m.get("accountID").or_else(|| m.get("email")))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let expires = parsed.get("expires").and_then(Value::as_i64).unwrap_or(0);
        let expired = kind == "oauth" && expires > 0 && expires < now;
        out.push(StoredCredentialSummary {
            id,
            integration,
            label,
            kind,
            method_id,
            account_id,
            expired,
            active: active != 0,
        });
    }
    Ok(out)
}

fn remove_credential_in(
    path: &Path,
    integration: &str,
    credential_id: Option<&str>,
) -> Result<u32, String> {
    if !path.exists() {
        return Ok(0);
    }
    let conn = open_credential_db(path)?;
    let changed = match credential_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => conn.execute(
            "DELETE FROM credential WHERE id = ?1 AND integration_id = ?2",
            rusqlite::params![id, integration],
        ),
        None => conn.execute(
            "DELETE FROM credential WHERE integration_id = ?1",
            rusqlite::params![integration],
        ),
    }
    .map_err(|e| format!("Failed to delete credential: {e}"))?;
    Ok(changed as u32)
}

fn strip_json_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    while let Some(ch) = chars.next() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            continue;
        }
        if ch == '/' {
            match chars.peek() {
                Some('/') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if next == '\n' {
                            out.push('\n');
                            break;
                        }
                    }
                    continue;
                }
                Some('*') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '*' && chars.peek() == Some(&'/') {
                            chars.next();
                            break;
                        }
                    }
                    continue;
                }
                _ => {}
            }
        }
        out.push(ch);
    }
    out
}

fn read_config_json(config_dir: &Path) -> Result<(PathBuf, Value), String> {
    let json_path = config_dir.join("miao.json");
    let jsonc_path = config_dir.join("miao.jsonc");
    let source = if json_path.is_file() {
        &json_path
    } else if jsonc_path.is_file() {
        &jsonc_path
    } else {
        return Ok((json_path, json!({})));
    };
    let text = std::fs::read_to_string(source)
        .map_err(|e| format!("Failed to read {}: {e}", source.display()))?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok((json_path, json!({})));
    }
    let parsed: Value = serde_json::from_str(&strip_json_comments(trimmed))
        .map_err(|e| format!("Failed to parse {}: {e}", source.display()))?;
    Ok((json_path, parsed))
}

fn merge_custom_provider_in(
    config_dir: &Path,
    integration: &str,
    base_url: Option<&str>,
    api_type: Option<&str>,
    custom_models: Option<&[String]>,
) -> Result<(), String> {
    let clean_url = base_url.map(str::trim).filter(|s| !s.is_empty());
    let clean_models: Vec<String> = custom_models
        .unwrap_or(&[])
        .iter()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .collect();
    if clean_url.is_none() && clean_models.is_empty() {
        return Ok(());
    }

    std::fs::create_dir_all(config_dir)
        .map_err(|e| format!("Failed to create config directory: {e}"))?;
    let (target_path, mut root) = read_config_json(config_dir)?;
    if !root.is_object() {
        root = json!({});
    }
    let root_obj = root
        .as_object_mut()
        .ok_or_else(|| "Invalid miao.json root object".to_string())?;
    let providers = root_obj
        .entry("providers")
        .or_insert_with(|| Value::Object(Map::new()));
    if !providers.is_object() {
        *providers = Value::Object(Map::new());
    }
    let providers_obj = providers
        .as_object_mut()
        .ok_or_else(|| "Invalid providers section in miao.json".to_string())?;
    let entry = providers_obj
        .entry(integration.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    let entry_obj = entry
        .as_object_mut()
        .ok_or_else(|| "Invalid provider entry in miao.json".to_string())?;

    if let Some(url) = clean_url {
        let kind = match api_type.map(str::trim) {
            Some("anthropic") => "anthropic",
            _ => "openai",
        };
        let api = entry_obj
            .entry("api")
            .or_insert_with(|| Value::Object(Map::new()));
        if !api.is_object() {
            *api = Value::Object(Map::new());
        }
        if let Some(api_obj) = api.as_object_mut() {
            api_obj.insert("type".to_string(), Value::String(kind.to_string()));
            api_obj.insert("url".to_string(), Value::String(url.to_string()));
        }
    }

    if !clean_models.is_empty() {
        let models = entry_obj
            .entry("models")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(arr) = models.as_array() {
            let mut converted = Map::new();
            for item in arr {
                if let Some(id) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    converted.insert(id.to_string(), Value::Object(Map::new()));
                }
            }
            *models = Value::Object(converted);
        } else if !models.is_object() {
            *models = Value::Object(Map::new());
        }
        if let Some(models_obj) = models.as_object_mut() {
            for model in clean_models {
                models_obj
                    .entry(model)
                    .or_insert_with(|| Value::Object(Map::new()));
            }
        }
    }

    let formatted = serde_json::to_string_pretty(&root)
        .map_err(|e| format!("Failed to serialize miao.json: {e}"))?;
    std::fs::write(&target_path, format!("{formatted}\n"))
        .map_err(|e| format!("Failed to write {}: {e}", target_path.display()))?;
    Ok(())
}

fn list_custom_providers_in(config_dir: &Path) -> Result<Vec<CustomProviderConfig>, String> {
    let (_, root) = read_config_json(config_dir)?;
    let Some(providers) = root.get("providers").and_then(Value::as_object) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (id, entry) in providers {
        let api_type = entry
            .get("api")
            .and_then(|a| a.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("openai")
            .to_string();
        let base_url = entry
            .get("api")
            .and_then(|a| a.get("url"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut models: Vec<String> = match entry.get("models") {
            Some(Value::Object(map)) => map.keys().cloned().collect(),
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        };
        models.sort();
        out.push(CustomProviderConfig {
            id: id.clone(),
            api_type,
            base_url,
            models,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

fn oauth_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .pool_idle_timeout(Duration::from_secs(20))
        .tcp_keepalive(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {e}"))
}

fn form_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            other => {
                out.push_str(&format!("%{:02X}", other));
            }
        }
    }
    out
}

fn encode_form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", form_encode_component(k), form_encode_component(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn decode_base64url(input: &str) -> Option<Vec<u8>> {
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    for byte in input.bytes() {
        if byte == b'=' {
            break;
        }
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn extract_jwt_account_id(token: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?;
    let bytes = decode_base64url(payload)?;
    let claims: Value = serde_json::from_slice(&bytes).ok()?;
    claims
        .get("chatgpt_account_id")
        .or_else(|| {
            claims
                .get("https://api.openai.com/auth")?
                .get("chatgpt_account_id")
        })
        .or_else(|| claims.get("organizations")?.get(0)?.get("id"))?
        .as_str()
        .map(str::to_owned)
}

#[derive(Deserialize)]
struct OpenAIDeviceCodeResponse {
    device_auth_id: String,
    user_code: String,
    #[serde(default)]
    interval: Value,
}

#[derive(Deserialize)]
struct OpenAIAuthorizedResponse {
    authorization_code: String,
    code_verifier: String,
}

#[derive(Deserialize)]
struct OpenAITokenResponse {
    access_token: String,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

fn parse_interval_secs(val: &Value, default_secs: u64) -> u64 {
    if let Some(n) = val.as_u64() {
        return n.clamp(1, 60);
    }
    if let Some(s) = val.as_str()
        && let Ok(n) = s.parse::<u64>()
    {
        return n.clamp(1, 60);
    }
    default_secs
}

#[tauri::command]
#[specta::specta]
pub fn list_stored_credentials() -> Result<Vec<StoredCredentialSummary>, String> {
    let path = credential_db_path()?;
    list_credentials_in(&path)
}

#[tauri::command]
#[specta::specta]
pub fn list_custom_providers() -> Result<Vec<CustomProviderConfig>, String> {
    let dir = config_dir_path()?;
    list_custom_providers_in(&dir)
}

#[tauri::command]
#[specta::specta]
pub fn save_provider_api_key(
    integration: String,
    api_key: String,
    label: Option<String>,
    base_url: Option<String>,
    api_type: Option<String>,
    custom_models: Option<Vec<String>>,
) -> Result<(), String> {
    let clean_integration = validate_integration_id(&integration)?;
    let clean_key = api_key.trim();
    if clean_key.is_empty() {
        return Err("API key cannot be empty".to_string());
    }
    let clean_label = label.as_deref().map(str::trim).unwrap_or("");
    let db_path = credential_db_path()?;
    upsert_credential_in(
        &db_path,
        &clean_integration,
        clean_label,
        &json!({ "type": "key", "key": clean_key }),
    )?;
    if base_url.as_deref().is_some_and(|s| !s.trim().is_empty())
        || custom_models
            .as_ref()
            .is_some_and(|list| list.iter().any(|m| !m.trim().is_empty()))
    {
        let cfg_dir = config_dir_path()?;
        merge_custom_provider_in(
            &cfg_dir,
            &clean_integration,
            base_url.as_deref(),
            api_type.as_deref(),
            custom_models.as_deref(),
        )?;
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn remove_provider_credential(
    integration: String,
    credential_id: Option<String>,
) -> Result<u32, String> {
    let clean_integration = validate_integration_id(&integration)?;
    let db_path = credential_db_path()?;
    remove_credential_in(&db_path, &clean_integration, credential_id.as_deref())
}

#[tauri::command]
#[specta::specta]
pub async fn start_provider_oauth(
    state: State<'_, OAuthFlowStore>,
    provider: String,
) -> Result<OAuthStartResult, String> {
    let normalized = provider.trim().to_ascii_lowercase();
    let client = oauth_http_client()?;

    let (pending, result) = match normalized.as_str() {
        "openai" => {
            let body = serde_json::to_string(&json!({ "client_id": OPENAI_CLIENT_ID }))
                .map_err(|e| format!("Failed to encode request: {e}"))?;
            let resp = client
                .post(format!("{OPENAI_ISSUER}/api/accounts/deviceauth/usercode"))
                .header("User-Agent", USER_AGENT)
                .header("Content-Type", "application/json")
                .header("Accept", "application/json")
                .body(body)
                .send()
                .await
                .map_err(|e| format!("Failed to reach OpenAI auth server: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!(
                    "OpenAI OAuth start failed (HTTP {})",
                    resp.status().as_u16()
                ));
            }
            let text = resp
                .text()
                .await
                .map_err(|e| format!("Failed to read OpenAI response: {e}"))?;
            let code: OpenAIDeviceCodeResponse = serde_json::from_str(&text)
                .map_err(|e| format!("Invalid OpenAI device code response: {e}"))?;
            if code.device_auth_id.is_empty() || code.user_code.is_empty() {
                return Err("OpenAI returned an incomplete device code".to_string());
            }
            let interval_secs = parse_interval_secs(&code.interval, 5) + 3;
            let flow_id = uuid::Uuid::new_v4().to_string();
            let pending = PendingOAuth {
                kind: OAuthKind::OpenAI,
                device_id: code.device_auth_id,
                user_code: code.user_code.clone(),
                deadline: Instant::now() + Duration::from_secs(900),
                interval: Duration::from_secs(interval_secs),
            };
            let result = OAuthStartResult {
                flow_id,
                provider: "openai".to_string(),
                verification_url: format!("{OPENAI_ISSUER}/codex/device"),
                user_code: code.user_code,
                interval_ms: (interval_secs * 1000) as u32,
                expires_in_secs: 900,
            };
            (pending, result)
        }
        "github-copilot" => {
            let body = serde_json::to_string(&json!({
                "client_id": GITHUB_COPILOT_CLIENT_ID,
                "scope": "read:user"
            }))
            .map_err(|e| format!("Failed to encode request: {e}"))?;
            let resp = client
                .post(format!("{GITHUB_COPILOT_ISSUER}/login/device/code"))
                .header("User-Agent", USER_AGENT)
                .header("Content-Type", "application/json")
                .header("Accept", "application/json")
                .body(body)
                .send()
                .await
                .map_err(|e| format!("Failed to reach GitHub auth server: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!(
                    "GitHub Copilot OAuth start failed (HTTP {})",
                    resp.status().as_u16()
                ));
            }
            let text = resp
                .text()
                .await
                .map_err(|e| format!("Failed to read GitHub response: {e}"))?;
            let code: Value = serde_json::from_str(&text)
                .map_err(|e| format!("Invalid GitHub device code response: {e}"))?;
            let device_id = code
                .get("device_code")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "GitHub returned an incomplete device code".to_string())?
                .to_string();
            let user_code = code
                .get("user_code")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "GitHub returned an incomplete user code".to_string())?
                .to_string();
            let verification_url = code
                .get("verification_uri_complete")
                .or_else(|| code.get("verification_uri"))
                .and_then(Value::as_str)
                .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
                .unwrap_or("https://github.com/login/device")
                .to_string();
            let interval_secs =
                parse_interval_secs(code.get("interval").unwrap_or(&Value::Null), 5) + 3;
            let expires_in = code
                .get("expires_in")
                .and_then(Value::as_u64)
                .unwrap_or(900)
                .clamp(60, 3600);
            let flow_id = uuid::Uuid::new_v4().to_string();
            let pending = PendingOAuth {
                kind: OAuthKind::GitHubCopilot,
                device_id,
                user_code: user_code.clone(),
                deadline: Instant::now() + Duration::from_secs(expires_in),
                interval: Duration::from_secs(interval_secs),
            };
            let result = OAuthStartResult {
                flow_id,
                provider: "github-copilot".to_string(),
                verification_url,
                user_code,
                interval_ms: (interval_secs * 1000) as u32,
                expires_in_secs: expires_in as u32,
            };
            (pending, result)
        }
        other => {
            return Err(format!("Unsupported OAuth provider: {other}"));
        }
    };

    let mut map = state
        .flows
        .lock()
        .map_err(|_| "OAuth state lock poisoned".to_string())?;
    let now = Instant::now();
    map.retain(|_, flow| flow.deadline > now);
    map.insert(result.flow_id.clone(), pending);
    Ok(result)
}

#[tauri::command]
#[specta::specta]
pub async fn poll_provider_oauth(
    state: State<'_, OAuthFlowStore>,
    flow_id: String,
    label: Option<String>,
) -> Result<OAuthPollResult, String> {
    let pending = {
        let mut map = state
            .flows
            .lock()
            .map_err(|_| "OAuth state lock poisoned".to_string())?;
        let Some(flow) = map.get(&flow_id).cloned() else {
            return Ok(OAuthPollResult {
                status: "expired".to_string(),
                integration: None,
                account_id: None,
                interval_ms: None,
                message: Some("Authorization session not found or cancelled".to_string()),
            });
        };
        if Instant::now() >= flow.deadline {
            map.remove(&flow_id);
            return Ok(OAuthPollResult {
                status: "expired".to_string(),
                integration: None,
                account_id: None,
                interval_ms: None,
                message: Some("Authorization code expired. Start again.".to_string()),
            });
        }
        flow
    };

    let client = oauth_http_client()?;
    let clean_label = label.as_deref().map(str::trim).unwrap_or("");

    match pending.kind {
        OAuthKind::OpenAI => {
            let body = serde_json::to_string(&json!({
                "device_auth_id": pending.device_id,
                "user_code": pending.user_code
            }))
            .map_err(|e| format!("Failed to encode poll request: {e}"))?;
            let resp = client
                .post(format!("{OPENAI_ISSUER}/api/accounts/deviceauth/token"))
                .header("User-Agent", USER_AGENT)
                .header("Content-Type", "application/json")
                .header("Accept", "application/json")
                .body(body)
                .send()
                .await
                .map_err(|e| format!("Network error polling OpenAI OAuth: {e}"))?;

            if matches!(resp.status().as_u16(), 403 | 404) {
                return Ok(OAuthPollResult {
                    status: "pending".to_string(),
                    integration: Some("openai".to_string()),
                    account_id: None,
                    interval_ms: Some(pending.interval.as_millis() as u32),
                    message: None,
                });
            }
            if !resp.status().is_success() {
                let status_code = resp.status().as_u16();
                if let Ok(mut map) = state.flows.lock() {
                    map.remove(&flow_id);
                }
                return Ok(OAuthPollResult {
                    status: "error".to_string(),
                    integration: Some("openai".to_string()),
                    account_id: None,
                    interval_ms: None,
                    message: Some(format!("OpenAI rejected authorization (HTTP {status_code})")),
                });
            }

            let text = resp
                .text()
                .await
                .map_err(|e| format!("Failed to read OpenAI poll response: {e}"))?;
            let authorized: OpenAIAuthorizedResponse = serde_json::from_str(&text)
                .map_err(|e| format!("Invalid OpenAI authorization response: {e}"))?;

            let redirect_uri = format!("{OPENAI_ISSUER}/deviceauth/callback");
            let form_body = encode_form(&[
                ("grant_type", "authorization_code"),
                ("code", &authorized.authorization_code),
                ("code_verifier", &authorized.code_verifier),
                ("client_id", OPENAI_CLIENT_ID),
                ("redirect_uri", &redirect_uri),
            ]);
            let token_resp = client
                .post(format!("{OPENAI_ISSUER}/oauth/token"))
                .header("User-Agent", USER_AGENT)
                .header("Content-Type", "application/x-www-form-urlencoded")
                .header("Accept", "application/json")
                .body(form_body)
                .send()
                .await
                .map_err(|e| format!("Failed to exchange OpenAI OAuth token: {e}"))?;
            if !token_resp.status().is_success() {
                if let Ok(mut map) = state.flows.lock() {
                    map.remove(&flow_id);
                }
                return Ok(OAuthPollResult {
                    status: "error".to_string(),
                    integration: Some("openai".to_string()),
                    account_id: None,
                    interval_ms: None,
                    message: Some(format!(
                        "OpenAI token exchange failed (HTTP {})",
                        token_resp.status().as_u16()
                    )),
                });
            }
            let token_text = token_resp
                .text()
                .await
                .map_err(|e| format!("Failed to read OpenAI token response: {e}"))?;
            let tokens: OpenAITokenResponse = serde_json::from_str(&token_text)
                .map_err(|e| format!("Invalid OpenAI token response: {e}"))?;
            if tokens.access_token.is_empty()
                || tokens.refresh_token.as_deref().is_none_or(str::is_empty)
            {
                return Ok(OAuthPollResult {
                    status: "error".to_string(),
                    integration: Some("openai".to_string()),
                    account_id: None,
                    interval_ms: None,
                    message: Some("OpenAI returned incomplete OAuth tokens".to_string()),
                });
            }

            let expires_in = tokens.expires_in.unwrap_or(3600) as i64;
            let expires_ms = now_ms() + expires_in * 1000;
            let account_id = tokens
                .id_token
                .as_deref()
                .and_then(extract_jwt_account_id)
                .or_else(|| extract_jwt_account_id(&tokens.access_token));
            let mut stored = json!({
                "type": "oauth",
                "methodID": "chatgpt-headless",
                "access": tokens.access_token,
                "refresh": tokens.refresh_token.unwrap_or_default(),
                "expires": expires_ms,
            });
            if let Some(acct) = &account_id {
                stored["metadata"] = json!({ "accountID": acct });
            }

            let db_path = credential_db_path()?;
            upsert_credential_in(&db_path, "openai", clean_label, &stored)?;
            if let Ok(mut map) = state.flows.lock() {
                map.remove(&flow_id);
            }
            Ok(OAuthPollResult {
                status: "completed".to_string(),
                integration: Some("openai".to_string()),
                account_id,
                interval_ms: None,
                message: None,
            })
        }
        OAuthKind::GitHubCopilot => {
            let body = serde_json::to_string(&json!({
                "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
                "client_id": GITHUB_COPILOT_CLIENT_ID,
                "device_code": pending.device_id
            }))
            .map_err(|e| format!("Failed to encode GitHub poll request: {e}"))?;
            let resp = client
                .post(format!("{GITHUB_COPILOT_ISSUER}/login/oauth/access_token"))
                .header("User-Agent", USER_AGENT)
                .header("Content-Type", "application/json")
                .header("Accept", "application/json")
                .body(body)
                .send()
                .await
                .map_err(|e| format!("Network error polling GitHub Copilot OAuth: {e}"))?;
            let ok = resp.status().is_success();
            let text = resp
                .text()
                .await
                .map_err(|e| format!("Failed to read GitHub poll response: {e}"))?;
            let payload: Value = serde_json::from_str(&text)
                .map_err(|e| format!("Invalid GitHub OAuth response: {e}"))?;

            if let Some(err) = payload.get("error").and_then(Value::as_str) {
                match err {
                    "authorization_pending" => {
                        return Ok(OAuthPollResult {
                            status: "pending".to_string(),
                            integration: Some("github-copilot".to_string()),
                            account_id: None,
                            interval_ms: Some(pending.interval.as_millis() as u32),
                            message: None,
                        });
                    }
                    "slow_down" => {
                        let next_interval = pending.interval + Duration::from_secs(5);
                        if let Ok(mut map) = state.flows.lock()
                            && let Some(flow) = map.get_mut(&flow_id)
                        {
                            flow.interval = next_interval;
                        }
                        return Ok(OAuthPollResult {
                            status: "pending".to_string(),
                            integration: Some("github-copilot".to_string()),
                            account_id: None,
                            interval_ms: Some(next_interval.as_millis() as u32),
                            message: None,
                        });
                    }
                    "expired_token" => {
                        if let Ok(mut map) = state.flows.lock() {
                            map.remove(&flow_id);
                        }
                        return Ok(OAuthPollResult {
                            status: "expired".to_string(),
                            integration: Some("github-copilot".to_string()),
                            account_id: None,
                            interval_ms: None,
                            message: Some("Authorization code expired. Start again.".to_string()),
                        });
                    }
                    other => {
                        if let Ok(mut map) = state.flows.lock() {
                            map.remove(&flow_id);
                        }
                        let desc = payload
                            .get("error_description")
                            .and_then(Value::as_str)
                            .unwrap_or(other);
                        return Ok(OAuthPollResult {
                            status: "error".to_string(),
                            integration: Some("github-copilot".to_string()),
                            account_id: None,
                            interval_ms: None,
                            message: Some(desc.to_string()),
                        });
                    }
                }
            }

            if !ok {
                if let Ok(mut map) = state.flows.lock() {
                    map.remove(&flow_id);
                }
                return Ok(OAuthPollResult {
                    status: "error".to_string(),
                    integration: Some("github-copilot".to_string()),
                    account_id: None,
                    interval_ms: None,
                    message: Some("GitHub rejected authorization".to_string()),
                });
            }

            let Some(token) = payload
                .get("access_token")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                return Ok(OAuthPollResult {
                    status: "error".to_string(),
                    integration: Some("github-copilot".to_string()),
                    account_id: None,
                    interval_ms: None,
                    message: Some("GitHub returned an empty access token".to_string()),
                });
            };

            let stored = json!({
                "type": "oauth",
                "methodID": "github-copilot-device",
                "access": token,
                "refresh": token,
                "expires": 0
            });
            let db_path = credential_db_path()?;
            upsert_credential_in(&db_path, "github-copilot", clean_label, &stored)?;
            if let Ok(mut map) = state.flows.lock() {
                map.remove(&flow_id);
            }
            Ok(OAuthPollResult {
                status: "completed".to_string(),
                integration: Some("github-copilot".to_string()),
                account_id: None,
                interval_ms: None,
                message: None,
            })
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn cancel_provider_oauth(
    state: State<'_, OAuthFlowStore>,
    flow_id: String,
) -> Result<(), String> {
    if let Ok(mut map) = state.flows.lock() {
        map.remove(&flow_id);
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err("Only http:// and https:// URLs can be opened".to_string());
    }
    tauri_plugin_opener::open_url(trimmed, None::<&str>)
        .map_err(|e| format!("Failed to open URL: {e}"))
}

fn data_dir_path() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("MIAO_DATA_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir).join("miao"));
    }
    let home = dirs::home_dir().ok_or_else(|| "Unable to determine home directory".to_string())?;
    Ok(home.join(".local").join("share").join("miao"))
}

fn miao_account_token_path() -> Result<PathBuf, String> {
    Ok(data_dir_path()?.join("miao-account.json"))
}

fn remote_host_json_path() -> Result<PathBuf, String> {
    Ok(data_dir_path()?.join("remote-host.json"))
}

fn desktop_remote_host_json_path() -> Result<PathBuf, String> {
    Ok(data_dir_path()?.join("desktop-remote-host.json"))
}

fn wallet_origin_for_hub(hub_url: &str) -> Option<&'static str> {
    let parsed = reqwest::Url::parse(hub_url.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host == "miao.biz" || host.ends_with(".miao.biz") {
        return Some(MIAO_CN_WALLET_ORIGIN);
    }
    None
}

fn percent_decode_query(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
                    && let Ok(val) = u8::from_str_radix(hex, 16)
                {
                    out.push(val);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn extract_callback_code(request_line: &str) -> Result<String, String> {
    let target = request_line
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| "Invalid OAuth callback request".to_string())?;
    let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    let mut code: Option<String> = None;
    let mut err: Option<String> = None;
    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        if k == "code" && !v.is_empty() {
            code = Some(percent_decode_query(v));
        } else if k == "error" && !v.is_empty() {
            err = Some(percent_decode_query(v));
        }
    }
    if let Some(reason) = err {
        return Err(format!("Sign-in cancelled or denied ({reason})"));
    }
    code.ok_or_else(|| "Missing OAuth authorization code".to_string())
}

fn wait_for_loopback_code(
    listener: std::net::TcpListener,
    timeout: Duration,
) -> Result<String, String> {
    use std::io::{Read, Write};

    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Failed to configure callback listener: {e}"))?;
    let deadline = Instant::now() + timeout;
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let text = String::from_utf8_lossy(&buf[..n]);
                let first_line = text.lines().next().unwrap_or("");
                let req_path = first_line.split_whitespace().nth(1).unwrap_or("");
                if !req_path.starts_with("/callback") {
                    let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                    continue;
                }
                let result = extract_callback_code(first_line);
                let html = match &result {
                    Ok(_) => {
                        "<!doctype html><meta charset=\"utf-8\"><title>miao.biz</title><body style=\"font-family:system-ui,sans-serif;display:grid;place-items:center;height:100vh;margin:0;color:#111\"><div style=\"text-align:center\"><h2>登录成功</h2><p>已自动同步 miao.biz 充值钱包，现在可以关闭此标签页并返回 Miao。</p></div></body>"
                    }
                    Err(_) => {
                        "<!doctype html><meta charset=\"utf-8\"><title>miao.biz</title><body style=\"font-family:system-ui,sans-serif;display:grid;place-items:center;height:100vh;margin:0;color:#b91c1c\"><div style=\"text-align:center\"><h2>登录未完成</h2><p>请返回 Miao 重试。</p></div></body>"
                    }
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    html.len(),
                    html
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                return result;
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err("Timed out waiting for browser sign-in".to_string());
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            Err(err) => return Err(format!("Callback accept failed: {err}")),
        }
    }
}

fn default_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "desktop".to_string())
}

fn persist_miao_account_token(hub_url: &str, token: &str, user_name: &str) -> Result<(), String> {
    let path = miao_account_token_path()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create miao data directory: {e}"))?;
    }
    let payload = json!({
        "hubURL": hub_url,
        "token": token,
        "userName": user_name,
        "updatedAt": now_ms(),
    });
    let encoded = serde_json::to_string_pretty(&payload)
        .map_err(|e| format!("Failed to serialize account file: {e}"))?;
    std::fs::write(&path, format!("{encoded}\n"))
        .map_err(|e| format!("Failed to write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    if let Ok(marker) = miao_wallet_logout_marker_path() {
        let _ = std::fs::remove_file(marker);
    }
    Ok(())
}

fn miao_wallet_logout_marker_path() -> Result<PathBuf, String> {
    Ok(data_dir_path()?.join(".miao-wallet-logged-out"))
}

enum WalletSyncError {
    Unauthorized(String),
    Transient(String),
}

impl WalletSyncError {
    fn into_message(self) -> String {
        match self {
            Self::Unauthorized(msg) | Self::Transient(msg) => msg,
        }
    }
}

fn load_cached_miao_wallet_status(
    hub_url: &str,
    fallback_user_name: Option<&str>,
    source: &str,
) -> Option<MiaoAccountStatus> {
    let db_path = credential_db_path().ok()?;
    if !db_path.exists() {
        return None;
    }
    let raw = open_credential_db(&db_path)
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT value FROM credential WHERE integration_id = ?1 AND COALESCE(label, '') = '' AND active = 1 LIMIT 1",
                rusqlite::params![MIAO_CN_INTEGRATION],
                |row| row.get::<_, String>(0),
            )
            .ok()
        })?;
    let parsed: Value = serde_json::from_str(&raw).ok()?;
    let meta = parsed.get("metadata").unwrap_or(&Value::Null);
    let user_name = meta
        .get("accountID")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or(fallback_user_name)
        .unwrap_or("miao-user")
        .to_string();
    let currency = meta
        .get("currency")
        .and_then(Value::as_str)
        .unwrap_or("CNY")
        .to_string();
    let used = meta.get("used").and_then(Value::as_f64).unwrap_or(0.0);
    let limit = meta.get("limit").and_then(Value::as_f64);
    let topup_url = meta
        .get("topupURL")
        .and_then(Value::as_str)
        .unwrap_or("https://miao.biz/zh/account/topup/")
        .to_string();
    Some(MiaoAccountStatus {
        connected: true,
        user_name: Some(user_name),
        hub_url: hub_url.to_string(),
        currency,
        used,
        limit,
        models: Vec::new(),
        topup_url,
        source: source.to_string(),
        newly_synced: false,
    })
}

async fn sync_miao_wallet_with_auth(
    auth_header: &str,
    hub_url: &str,
    wallet_origin: &str,
    device_name: Option<&str>,
    source: &str,
    store_bearer: Option<&str>,
) -> Result<MiaoAccountStatus, WalletSyncError> {
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| WalletSyncError::Transient(format!("Failed to initialize HTTP client: {e}")))?;

    let body = serde_json::to_string(&json!({
        "deviceName": device_name.filter(|s| !s.trim().is_empty()).unwrap_or("desktop"),
    }))
    .map_err(|e| WalletSyncError::Transient(format!("Failed to encode request: {e}")))?;

    let resp = client
        .post(format!("{wallet_origin}/portal/api/client-key"))
        .header("Authorization", auth_header)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| WalletSyncError::Transient(format!("Failed to reach {wallet_origin}: {e}")))?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let payload: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() {
        let code = payload
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("wallet_sync_failed");
        let msg = format!("miao.biz wallet sync failed ({status}): {code}");
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(WalletSyncError::Unauthorized(msg));
        }
        return Err(WalletSyncError::Transient(msg));
    }

    let api_key = payload
        .get("apiKey")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            WalletSyncError::Transient("miao.biz returned an empty wallet API key".to_string())
        })?;
    let integration = payload
        .get("providerId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(MIAO_CN_INTEGRATION);
    let base_url = payload
        .get("baseUrl")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("https://miao.biz/v1");
    let api_type = payload
        .get("apiType")
        .and_then(Value::as_str)
        .unwrap_or("openai");
    let models: Vec<String> = payload
        .get("models")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let wallet = payload.get("wallet").unwrap_or(&Value::Null);
    let user_name = wallet
        .get("userName")
        .and_then(Value::as_str)
        .unwrap_or("miao-user")
        .to_string();
    let currency = wallet
        .get("currency")
        .and_then(Value::as_str)
        .unwrap_or("CNY")
        .to_string();
    let used = wallet.get("used").and_then(Value::as_f64).unwrap_or(0.0);
    let limit = wallet.get("limit").and_then(Value::as_f64);
    let topup_url = payload
        .get("topupUrl")
        .and_then(Value::as_str)
        .unwrap_or("https://miao.biz/zh/account/topup/")
        .to_string();

    let db_path = credential_db_path().map_err(WalletSyncError::Transient)?;
    let previous_key: Option<String> = if db_path.exists() {
        open_credential_db(&db_path)
            .ok()
            .and_then(|conn| {
                conn.query_row(
                    "SELECT value FROM credential WHERE integration_id = ?1 AND COALESCE(label, '') = '' AND active = 1 LIMIT 1",
                    rusqlite::params![integration],
                    |row| row.get::<_, String>(0),
                )
                .ok()
            })
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|val| val.get("key").and_then(Value::as_str).map(str::to_string))
    } else {
        None
    };
    let key_changed = previous_key.as_deref() != Some(api_key);

    let stored = json!({
        "type": "key",
        "key": api_key,
        "metadata": {
            "accountID": user_name,
            "managedBy": "miao-account",
            "hubURL": hub_url,
            "currency": currency,
            "used": used,
            "limit": limit,
            "topupURL": topup_url,
        }
    });
    upsert_credential_in(&db_path, integration, "", &stored).map_err(WalletSyncError::Transient)?;

    let config_dir = config_dir_path().map_err(WalletSyncError::Transient)?;
    merge_custom_provider_in(
        &config_dir,
        integration,
        Some(base_url),
        Some(api_type),
        Some(&models),
    )
    .map_err(WalletSyncError::Transient)?;

    if let Some(bearer) = store_bearer {
        let _ = persist_miao_account_token(hub_url, bearer, &user_name);
    }

    Ok(MiaoAccountStatus {
        connected: true,
        user_name: Some(user_name),
        hub_url: hub_url.to_string(),
        currency,
        used,
        limit,
        models,
        topup_url,
        source: source.to_string(),
        newly_synced: key_changed,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn sync_miao_account_wallet() -> Result<MiaoAccountStatus, String> {
    // 1. Prefer explicit Desktop miao.biz account session token.
    if let Ok(path) = miao_account_token_path()
        && path.is_file()
        && let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(parsed) = serde_json::from_str::<Value>(&text)
    {
        let hub_url = parsed
            .get("hubURL")
            .and_then(Value::as_str)
            .unwrap_or(MIAO_CN_HUB_ORIGIN);
        let token = parsed
            .get("token")
            .and_then(Value::as_str)
            .unwrap_or("");
        let cached_user_name = parsed.get("userName").and_then(Value::as_str);
        if !token.is_empty()
            && let Some(wallet_origin) = wallet_origin_for_hub(hub_url)
        {
            let dev = default_device_name();
            match sync_miao_wallet_with_auth(
                &format!("Bearer {token}"),
                hub_url,
                wallet_origin,
                Some(&dev),
                "account-token",
                None,
            )
            .await
            {
                Ok(status) => return Ok(status),
                Err(WalletSyncError::Transient(msg)) => {
                    // Never revert a signed-in Desktop UI back to logged-out on transient
                    // network/server hiccups: keep cached wallet metadata if present, or
                    // surface the transient error so the caller preserves its current state.
                    if let Some(cached) =
                        load_cached_miao_wallet_status(hub_url, cached_user_name, "account-token-cached")
                    {
                        return Ok(cached);
                    }
                    return Err(msg);
                }
                Err(WalletSyncError::Unauthorized(_)) => {
                    // Session token is genuinely revoked/expired; fall through.
                }
            }
        }
    }

    // 2. Auto-detect existing `miao remote login --hub https://hub.miao.biz` host registration,
    // unless the user explicitly logged out of the Desktop wallet.
    let opted_out = miao_wallet_logout_marker_path()
        .map(|p| p.is_file())
        .unwrap_or(false);
    if !opted_out
        && let Ok(path) = remote_host_json_path()
        && path.is_file()
        && let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(parsed) = serde_json::from_str::<Value>(&text)
    {
        let hub_url = parsed
            .get("hubURL")
            .and_then(Value::as_str)
            .unwrap_or("");
        let host_token = parsed
            .get("hostToken")
            .and_then(Value::as_str)
            .unwrap_or("");
        let host_name = parsed.get("name").and_then(Value::as_str);
        if !host_token.is_empty()
            && let Some(wallet_origin) = wallet_origin_for_hub(hub_url)
        {
            match sync_miao_wallet_with_auth(
                &format!("Host {host_token}"),
                hub_url,
                wallet_origin,
                host_name,
                "remote-host",
                None,
            )
            .await
            {
                Ok(status) => return Ok(status),
                Err(WalletSyncError::Transient(msg)) => {
                    if let Some(cached) =
                        load_cached_miao_wallet_status(hub_url, host_name, "remote-host-cached")
                    {
                        return Ok(cached);
                    }
                    return Err(msg);
                }
                Err(WalletSyncError::Unauthorized(_)) => {}
            }
        }
    }

    Ok(MiaoAccountStatus {
        connected: false,
        user_name: None,
        hub_url: MIAO_CN_HUB_ORIGIN.to_string(),
        currency: "CNY".to_string(),
        used: 0.0,
        limit: None,
        models: Vec::new(),
        topup_url: format!("{MIAO_CN_WALLET_ORIGIN}/zh/account/topup/"),
        source: "none".to_string(),
        newly_synced: false,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn login_miao_account_github() -> Result<MiaoAccountStatus, String> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("Failed to bind local OAuth callback port: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Failed to inspect callback address: {e}"))?
        .port();
    let callback_url = format!("http://127.0.0.1:{port}/callback");

    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))?;

    let start_body = serde_json::to_string(&json!({
        "provider": "github",
        "callbackURL": callback_url,
    }))
    .map_err(|e| format!("Failed to encode OAuth start request: {e}"))?;

    let start_resp = client
        .post(format!("{MIAO_CN_HUB_ORIGIN}/api/auth/sign-in/social"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .body(start_body)
        .send()
        .await
        .map_err(|e| format!("Failed to start GitHub login on hub.miao.biz: {e}"))?;

    let start_status = start_resp.status();
    let start_text = start_resp.text().await.unwrap_or_default();
    let start_json: Value = serde_json::from_str(&start_text).unwrap_or(Value::Null);
    let auth_url = start_json
        .get("url")
        .and_then(Value::as_str)
        .filter(|s| s.starts_with("https://"))
        .ok_or_else(|| format!("hub.miao.biz did not return a login URL ({start_status})"))?
        .to_string();

    tauri_plugin_opener::open_url(&auth_url, None::<&str>)
        .map_err(|e| format!("Failed to open browser for sign-in: {e}"))?;

    let code = tokio::task::spawn_blocking(move || {
        wait_for_loopback_code(listener, Duration::from_secs(180))
    })
    .await
    .map_err(|e| format!("Callback task failed: {e}"))??;

    let ex_body = serde_json::to_string(&json!({
        "code": code,
        "client": "desktop",
    }))
    .map_err(|e| format!("Failed to encode exchange request: {e}"))?;

    let ex_resp = client
        .post(format!("{MIAO_CN_HUB_ORIGIN}/api/auth/exchange"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .body(ex_body)
        .send()
        .await
        .map_err(|e| format!("Failed to exchange sign-in code: {e}"))?;

    let ex_status = ex_resp.status();
    let ex_text = ex_resp.text().await.unwrap_or_default();
    let ex_json: Value = serde_json::from_str(&ex_text).unwrap_or(Value::Null);
    let token = ex_json
        .get("token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("hub.miao.biz token exchange failed ({ex_status})"))?;

    let dev = default_device_name();
    sync_miao_wallet_with_auth(
        &format!("Bearer {token}"),
        MIAO_CN_HUB_ORIGIN,
        MIAO_CN_WALLET_ORIGIN,
        Some(&dev),
        "account-token",
        Some(token),
    )
    .await
    .map_err(WalletSyncError::into_message)
}

#[tauri::command]
#[specta::specta]
pub async fn login_miao_account_email(
    email: String,
    password: String,
) -> Result<MiaoAccountStatus, String> {
    let clean_email = email.trim();
    if clean_email.is_empty() || password.is_empty() {
        return Err("请输入邮箱和密码".to_string());
    }

    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))?;

    let body = serde_json::to_string(&json!({
        "email": clean_email,
        "password": password,
        "client": "desktop",
    }))
    .map_err(|e| format!("Failed to encode login request: {e}"))?;

    let resp = client
        .post(format!("{MIAO_CN_HUB_ORIGIN}/api/auth/email/login-password"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("Failed to contact hub.miao.biz: {e}"))?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() {
        let code = parsed
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("login_failed");
        let msg = match code {
            "invalid_credentials" => "邮箱或密码错误",
            "invalid_email" => "邮箱格式不正确",
            other => other,
        };
        return Err(msg.to_string());
    }

    let token = parsed
        .get("token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "hub.miao.biz returned an empty token".to_string())?;

    let dev = default_device_name();
    sync_miao_wallet_with_auth(
        &format!("Bearer {token}"),
        MIAO_CN_HUB_ORIGIN,
        MIAO_CN_WALLET_ORIGIN,
        Some(&dev),
        "account-token",
        Some(token),
    )
    .await
    .map_err(WalletSyncError::into_message)
}

#[tauri::command]
#[specta::specta]
pub async fn login_miao_account_phone(
    phone: String,
    password: String,
) -> Result<MiaoAccountStatus, String> {
    let clean_phone = phone.trim();
    if clean_phone.is_empty() || password.is_empty() {
        return Err("请输入手机号和密码".to_string());
    }

    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))?;

    let body = serde_json::to_string(&json!({
        "phone": clean_phone,
        "password": password,
        "client": "desktop",
    }))
    .map_err(|e| format!("Failed to encode login request: {e}"))?;

    let resp = client
        .post(format!("{MIAO_CN_HUB_ORIGIN}/api/auth/phone/login-password"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("Failed to contact hub.miao.biz: {e}"))?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() {
        let code = parsed
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("login_failed");
        let msg = match code {
            "invalid_credentials" => "手机号或密码错误",
            "invalid_phone" => "手机号格式不正确",
            other => other,
        };
        return Err(msg.to_string());
    }

    let token = parsed
        .get("token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "hub.miao.biz returned an empty token".to_string())?;

    let dev = default_device_name();
    sync_miao_wallet_with_auth(
        &format!("Bearer {token}"),
        MIAO_CN_HUB_ORIGIN,
        MIAO_CN_WALLET_ORIGIN,
        Some(&dev),
        "account-token",
        Some(token),
    )
    .await
    .map_err(WalletSyncError::into_message)
}

#[tauri::command]
#[specta::specta]
pub fn logout_miao_account_wallet(app: tauri::AppHandle) -> Result<(), String> {
    crate::stop_remote_host_process(&app);
    let _ = crate::server::save_remote_control_enabled(&app, false);
    if let Ok(remote_cfg) = desktop_remote_host_json_path()
        && remote_cfg.is_file()
    {
        let _ = std::fs::remove_file(remote_cfg);
    }
    if let Ok(path) = miao_account_token_path()
        && path.is_file()
    {
        let _ = std::fs::remove_file(path);
    }
    if let Ok(marker) = miao_wallet_logout_marker_path() {
        if let Some(parent) = marker.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(marker, b"1\n");
    }
    let db_path = credential_db_path()?;
    let _ = remove_credential_in(&db_path, MIAO_CN_INTEGRATION, None);
    Ok(())
}

#[derive(Clone, Serialize, Deserialize, specta::Type, Debug)]
pub struct RemoteControlStatus {
    pub enabled: bool,
    pub signed_in: bool,
    pub hub_url: String,
    pub host_name: Option<String>,
    pub account_name: Option<String>,
    pub sidecar_available: bool,
}

pub fn resolve_remote_sidecar_path() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "miao-remote.exe"
    } else {
        "miao-remote"
    };
    if let Ok(explicit) = std::env::var("MIAO_REMOTE_HOST_BIN") {
        let path = PathBuf::from(explicit.trim());
        if path.is_file() {
            return Some(path);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let bundled = dir.join(name);
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    if let Some(home) = dirs::home_dir() {
        let installed = home.join(".miao").join("bin").join(name);
        if installed.is_file() {
            return Some(installed);
        }
    }
    None
}

pub fn active_remote_host_config_path() -> Option<PathBuf> {
    let path = desktop_remote_host_json_path().ok()?;
    let text = std::fs::read_to_string(&path).ok()?;
    let parsed: Value = serde_json::from_str(&text).ok()?;
    let has_token = parsed
        .get("hostToken")
        .and_then(Value::as_str)
        .is_some_and(|token| !token.trim().is_empty());
    let has_hub = parsed
        .get("hubURL")
        .and_then(Value::as_str)
        .is_some_and(|url| !url.trim().is_empty());
    if has_token && has_hub {
        Some(path)
    } else {
        None
    }
}

fn read_remote_control_status_for(app: &tauri::AppHandle) -> RemoteControlStatus {
    let enabled = crate::server::get_remote_control_enabled(app);
    let sidecar_available = resolve_remote_sidecar_path().is_some();
    let parsed = desktop_remote_host_json_path()
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null);
    let hub_url = parsed
        .get("hubURL")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(MIAO_CN_HUB_ORIGIN)
        .to_string();
    let signed_in = parsed
        .get("hostToken")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    let host_name = parsed
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| Some(format!("{} (Desktop)", default_device_name())));
    let account_name = parsed
        .get("accountName")
        .and_then(Value::as_str)
        .or_else(|| parsed.get("accountEmail").and_then(Value::as_str))
        .or_else(|| parsed.get("accountID").and_then(Value::as_str))
        .map(str::to_string);
    RemoteControlStatus {
        enabled: enabled && signed_in && sidecar_available,
        signed_in,
        hub_url,
        host_name,
        account_name,
        sidecar_available,
    }
}

#[tauri::command]
#[specta::specta]
pub fn get_remote_control_status(app: tauri::AppHandle) -> Result<RemoteControlStatus, String> {
    Ok(read_remote_control_status_for(&app))
}

#[tauri::command]
#[specta::specta]
pub async fn set_remote_control_enabled(
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<RemoteControlStatus, String> {
    if !enabled {
        crate::server::save_remote_control_enabled(&app, false)?;
        crate::stop_remote_host_process(&app);
        return Ok(read_remote_control_status_for(&app));
    }

    let sidecar = resolve_remote_sidecar_path().ok_or_else(|| {
        "miao-remote sidecar binary was not found; please update MiaoDesktop or install the miao CLI."
            .to_string()
    })?;

    let active_account_hub = miao_account_token_path()
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|parsed| {
            parsed
                .get("hubURL")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.trim_end_matches('/').to_ascii_lowercase())
        });
    let config_hub_mismatch = active_remote_host_config_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|parsed| {
            parsed
                .get("hubURL")
                .and_then(Value::as_str)
                .map(|s| s.trim().trim_end_matches('/').to_ascii_lowercase())
        })
        .zip(active_account_hub)
        .is_some_and(|(cfg_hub, acct_hub)| cfg_hub != acct_hub);

    if active_remote_host_config_path().is_none() || config_hub_mismatch {
        let config_path = desktop_remote_host_json_path()?;
        let (hub_url, bearer_token) = miao_account_token_path()
            .ok()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .map(|parsed| {
                let hub = parsed
                    .get("hubURL")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(MIAO_CN_HUB_ORIGIN)
                    .to_string();
                let tok = parsed
                    .get("token")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                (hub, tok)
            })
            .unwrap_or_else(|| (MIAO_CN_HUB_ORIGIN.to_string(), None));

        let host_name = format!("{} (Desktop)", default_device_name());
        let output = tokio::task::spawn_blocking(move || {
            let mut cmd = std::process::Command::new(&sidecar);
            cmd.arg("register")
                .env("MIAO_REMOTE_CONTROL_CONFIG", &config_path)
                .env("MIAO_REMOTE_GRANT_FILE", "desktop-devices.json")
                .env("MIAO_HUB_URL", &hub_url)
                .env("MIAO_HUB_HOST_NAME", &host_name);
            if let Some(tok) = bearer_token {
                cmd.env("MIAO_HUB_BEARER_TOKEN", tok);
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            cmd.output()
                .map_err(|e| format!("Failed to start miao-remote registration: {e}"))
        })
        .await
        .map_err(|e| format!("Remote Control registration task failed: {e}"))??;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let detail = if !stderr.is_empty() { stderr } else { stdout };
            return Err(if detail.is_empty() {
                "Remote Control registration failed; please sign in to your miao.biz account first."
                    .to_string()
            } else {
                format!("Remote Control registration failed: {detail}")
            });
        }
    }

    crate::server::save_remote_control_enabled(&app, true)?;
    crate::sync_remote_host_process(&app);
    Ok(read_remote_control_status_for(&app))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_form_escapes_reserved_characters() {
        let encoded = encode_form(&[
            ("grant_type", "authorization_code"),
            ("redirect_uri", "https://auth.openai.com/deviceauth/callback"),
            ("note", "a b+c&d=e"),
        ]);
        assert_eq!(
            encoded,
            "grant_type=authorization_code&redirect_uri=https%3A%2F%2Fauth.openai.com%2Fdeviceauth%2Fcallback&note=a+b%2Bc%26d%3De"
        );
    }

    #[test]
    fn extract_jwt_account_id_reads_nested_claim() {
        // {"https://api.openai.com/auth":{"chatgpt_account_id":"acct_123"}}
        let payload = "eyJodHRwczovL2FwaS5vcGVuYWkuY29tL2F1dGgiOnsiY2hhdGdwdF9hY2NvdW50X2lkIjoiYWNjdF8xMjMifX0";
        let jwt = format!("eyJhbGciOiJub25lIn0.{payload}.sig");
        assert_eq!(extract_jwt_account_id(&jwt).as_deref(), Some("acct_123"));
    }

    #[test]
    fn credential_store_roundtrips_and_removes() {
        let root = std::env::temp_dir().join(format!("miao-cred-test-{}", uuid::Uuid::new_v4()));
        let db = root.join("miao.db");
        upsert_credential_in(
            &db,
            "anthropic",
            "",
            &json!({ "type": "key", "key": "sk-ant-test" }),
        )
        .unwrap();
        upsert_credential_in(
            &db,
            "openai",
            "work",
            &json!({
                "type": "oauth",
                "methodID": "chatgpt-headless",
                "access": "tok",
                "refresh": "ref",
                "expires": now_ms() + 60_000,
                "metadata": { "accountID": "acct_work" }
            }),
        )
        .unwrap();

        let listed = list_credentials_in(&db).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].integration, "anthropic");
        assert_eq!(listed[0].kind, "key");
        assert_eq!(listed[1].integration, "openai");
        assert_eq!(listed[1].kind, "oauth");
        assert_eq!(listed[1].account_id.as_deref(), Some("acct_work"));
        assert!(!listed[1].expired);

        let removed = remove_credential_in(&db, "anthropic", None).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(list_credentials_in(&db).unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn custom_provider_merge_preserves_existing_keys() {
        let root = std::env::temp_dir().join(format!("miao-cfg-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("miao.json"), r#"{ "model": "deepseek-chat" }"#).unwrap();

        merge_custom_provider_in(
            &root,
            "my-proxy",
            Some("https://proxy.example.com/v1"),
            Some("openai"),
            Some(&["gpt-5".to_string(), "claude-sonnet-4".to_string()]),
        )
        .unwrap();

        let (_, parsed) = read_config_json(&root).unwrap();
        assert_eq!(parsed["model"], "deepseek-chat");
        assert_eq!(
            parsed["providers"]["my-proxy"]["api"]["url"],
            "https://proxy.example.com/v1"
        );
        let listed = list_custom_providers_in(&root).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "my-proxy");
        assert_eq!(listed[0].models, vec!["claude-sonnet-4", "gpt-5"]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn extracts_oauth_callback_code_and_maps_hub_origin() {
        assert_eq!(
            extract_callback_code("GET /callback?code=abc%2D123&state=xyz HTTP/1.1").unwrap(),
            "abc-123"
        );
        assert!(extract_callback_code("GET /callback?error=access_denied HTTP/1.1").is_err());
        assert_eq!(
            wallet_origin_for_hub("https://hub.miao.biz"),
            Some("https://miao.biz")
        );
        assert_eq!(wallet_origin_for_hub("https://hub.mtty.dev"), None);
    }
}
