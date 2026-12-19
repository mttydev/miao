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
const USER_AGENT: &str = concat!("miao-desktop/", env!("CARGO_PKG_VERSION"));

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
        if !models.is_object() {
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
        let mut models: Vec<String> = entry
            .get("models")
            .and_then(Value::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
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
        .timeout(Duration::from_secs(30))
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
}
