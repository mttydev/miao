//! Opt-in external coding-agent sync (Codex, Antigravity/Gemini, Claude Code,
//! DeepSeek Harness `dsh`, Cursor & GitHub Copilot).
//!
//! Privacy & safety contract:
//! - Every source defaults to **disabled** (`enabled: []`). Nothing is imported
//!   until the operator explicitly opts in via Desktop Settings or `miao sync`.
//! - Credential, token, cookie, and auth files (`auth.json`, etc.) are NEVER
//!   opened or read.
//! - Imports are idempotent: each external session maps to a deterministic
//!   `ext_<source>_<hash12>` Session ID and already-synced records are skipped.

use crate::{memory, protocol::Error, store::Store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const ALL_SOURCES: &[&str] = &["codex", "antigravity", "claude", "deepseek", "cursor"];

const MAX_SESSIONS_PER_SOURCE: usize = 250;
const MAX_MESSAGES_PER_SESSION: usize = 400;
const MAX_MESSAGE_CHARS: usize = 16_000;
const MAX_MEMORY_CHARS: usize = 2_000;
const MAX_MEMORIES_PER_SOURCE: usize = 16;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SyncedRecord {
    pub source: String,
    pub messages: usize,
    pub mtime_ms: u64,
    pub synced_at_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExternalSyncConfig {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub enabled: Vec<String>,
    #[serde(default)]
    pub auto_sync_on_startup: bool,
    #[serde(default = "default_true")]
    pub sync_memories: bool,
    #[serde(default)]
    pub synced: BTreeMap<String, SyncedRecord>,
}

fn default_version() -> u32 {
    1
}

fn default_true() -> bool {
    true
}

impl Default for ExternalSyncConfig {
    fn default() -> Self {
        Self {
            version: 1,
            enabled: Vec::new(),
            auto_sync_on_startup: false,
            sync_memories: true,
            synced: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceStatus {
    pub id: String,
    pub label: String,
    pub description: String,
    pub detected: bool,
    pub enabled: bool,
    pub session_count: usize,
    pub synced_count: usize,
    pub rule_count: usize,
    pub base_path: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExternalSyncStatus {
    pub config: ExternalSyncConfigView,
    pub sources: Vec<SourceStatus>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExternalSyncConfigView {
    pub enabled: Vec<String>,
    pub auto_sync_on_startup: bool,
    pub sync_memories: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SourceRunReport {
    pub id: String,
    pub synced_sessions: usize,
    pub skipped_sessions: usize,
    pub synced_memories: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ExternalSyncRunReport {
    pub synced_sessions: usize,
    pub skipped_sessions: usize,
    pub synced_memories: usize,
    pub by_source: Vec<SourceRunReport>,
}

#[derive(Clone, Debug)]
struct DiscoveredSession {
    source: &'static str,
    external_key: String,
    path: PathBuf,
    workspace: Option<String>,
    mtime_ms: u64,
}

#[derive(Clone, Debug)]
struct ParsedTurn {
    role: &'static str,
    text: String,
}

#[derive(Clone, Debug)]
struct ParsedSession {
    title: String,
    workspace: Option<String>,
    turns: Vec<ParsedTurn>,
}

#[derive(Clone, Debug)]
struct DiscoveredMemory {
    source: &'static str,
    key: String,
    content: String,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn file_mtime_ms(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn short_hash(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(12);
    for byte in &digest[..6] {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub fn deterministic_session_id(source: &str, external_key: &str) -> String {
    format!("ext_{source}_{}", short_hash(external_key))
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path_for(home: &Path) -> PathBuf {
    if let Some(dir) = std::env::var_os("MIAO_CONFIG_DIR") {
        let p = PathBuf::from(dir);
        if !p.as_os_str().is_empty() {
            return p.join("external-sync.json");
        }
    }
    home.join(".config").join("miao").join("external-sync.json")
}

pub fn load_config(home: &Path) -> ExternalSyncConfig {
    let path = config_path_for(home);
    let Ok(bytes) = fs::read(&path) else {
        return ExternalSyncConfig::default();
    };
    let mut cfg = serde_json::from_slice::<ExternalSyncConfig>(&bytes).unwrap_or_default();
    cfg.enabled = sanitize_enabled(&cfg.enabled);
    cfg
}

pub fn save_config(home: &Path, config: &ExternalSyncConfig) -> Result<(), Error> {
    let path = config_path_for(home);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(config)?;
    fs::write(&path, bytes)?;
    Ok(())
}

pub fn sanitize_enabled(ids: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for raw in ids {
        let lower = raw.trim().to_ascii_lowercase();
        let canonical = match lower.as_str() {
            "codex" => "codex",
            "antigravity" | "agy" | "gemini" => "antigravity",
            "claude" | "claude-code" => "claude",
            "deepseek" | "dsh" | "deepseek-harness" => "deepseek",
            "cursor" | "copilot" => "cursor",
            _ => continue,
        };
        if seen.insert(canonical) {
            out.push(canonical.to_owned());
        }
    }
    out
}

fn source_meta(id: &str) -> (&'static str, &'static str, &'static str) {
    match id {
        "codex" => (
            "Codex",
            "OpenAI Codex CLI / Desktop",
            "Sessions (~/.codex/sessions), AGENTS.md & memories",
        ),
        "antigravity" => (
            "AGY",
            "Antigravity (agy) & Gemini CLI",
            "Transcripts (~/.gemini/antigravity-cli/brain) & GEMINI.md",
        ),
        "claude" => (
            "Claude",
            "Claude Code",
            "Sessions (~/.claude/projects), MEMORY.md & CLAUDE.md",
        ),
        "deepseek" => (
            "DSH",
            "DeepSeek Harness (dsh)",
            "Append-only JSONL sessions (~/.dsh / ~/.deepseek-harness)",
        ),
        _ => (
            "Cursor",
            "Cursor & GitHub Copilot",
            "Cursor CLI chats, .cursor/rules/*.mdc & copilot-instructions.md",
        ),
    }
}

fn collect_files_recursive(root: &Path, max_depth: usize, out: &mut Vec<PathBuf>) {
    if max_depth == 0 || !root.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        // Skip hidden cache/tmp/credential folders and node_modules
        if matches!(
            name_str.as_ref(),
            "node_modules" | ".git" | "builtin" | "cache" | "tmp" | ".tmp" | "media_cas"
        ) {
            continue;
        }
        if path.is_dir() {
            collect_files_recursive(&path, max_depth - 1, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

fn is_sensitive_filename(path: &Path) -> bool {
    let lower = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    lower.contains("auth")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("credential")
        || lower.contains("cookie")
        || lower.ends_with(".key")
        || lower.ends_with(".pem")
}

fn codex_root(home: &Path) -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"))
}

fn dsh_roots(home: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(env_home) = std::env::var_os("DSH_HOME").filter(|v| !v.is_empty()) {
        roots.push(PathBuf::from(env_home));
    }
    roots.push(home.join(".dsh"));
    roots.push(home.join(".deepseek-harness"));
    roots
}

fn discover_sessions(source: &str, home: &Path) -> (PathBuf, Vec<DiscoveredSession>) {
    let mut list = Vec::new();
    match source {
        "codex" => {
            let root = codex_root(home);
            let sessions_dir = root.join("sessions");
            let mut files = Vec::new();
            collect_files_recursive(&sessions_dir, 5, &mut files);
            for path in files {
                if is_sensitive_filename(&path) {
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                    continue;
                }
                let key = path.to_string_lossy().into_owned();
                list.push(DiscoveredSession {
                    source: "codex",
                    external_key: key,
                    mtime_ms: file_mtime_ms(&path),
                    path,
                    workspace: None,
                });
            }
            list.sort_by_key(|a| std::cmp::Reverse(a.mtime_ms));
            list.truncate(MAX_SESSIONS_PER_SOURCE);
            (root, list)
        }
        "antigravity" => {
            let gemini_dir = home.join(".gemini");
            let brain_dir = gemini_dir.join("antigravity-cli").join("brain");
            if let Ok(entries) = fs::read_dir(&brain_dir) {
                for entry in entries.flatten() {
                    let conv_dir = entry.path();
                    if !conv_dir.is_dir() {
                        continue;
                    }
                    let transcript = conv_dir
                        .join(".system_generated")
                        .join("logs")
                        .join("transcript.jsonl");
                    if transcript.is_file() {
                        let conv_id = entry.file_name().to_string_lossy().into_owned();
                        list.push(DiscoveredSession {
                            source: "antigravity",
                            external_key: format!("agy:{conv_id}"),
                            mtime_ms: file_mtime_ms(&transcript),
                            path: transcript,
                            workspace: None,
                        });
                    }
                }
            }
            // Also discover Gemini CLI sessions under ~/.gemini/tmp/*/chats/
            let tmp_dir = gemini_dir.join("tmp");
            let mut files = Vec::new();
            collect_files_recursive(&tmp_dir, 4, &mut files);
            for path in files {
                if is_sensitive_filename(&path) {
                    continue;
                }
                let in_chats = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    == Some("chats");
                let ext = path.extension().and_then(|e| e.to_str());
                if in_chats && matches!(ext, Some("jsonl" | "json")) {
                    let key = format!("gemini:{}", path.to_string_lossy());
                    list.push(DiscoveredSession {
                        source: "antigravity",
                        external_key: key,
                        mtime_ms: file_mtime_ms(&path),
                        path,
                        workspace: None,
                    });
                }
            }
            list.sort_by_key(|a| std::cmp::Reverse(a.mtime_ms));
            list.truncate(MAX_SESSIONS_PER_SOURCE);
            (gemini_dir.join("antigravity-cli"), list)
        }
        "claude" => {
            let base = home.join(".claude").join("projects");
            for entry in crate::claude_import::scan(&base) {
                if entry.messages == 0 {
                    continue;
                }
                let ws = PathBuf::from(&entry.workspace);
                list.push(DiscoveredSession {
                    source: "claude",
                    external_key: format!("claude:{}", entry.session_id),
                    mtime_ms: file_mtime_ms(&entry.path),
                    path: entry.path,
                    workspace: ws.is_dir().then_some(entry.workspace),
                });
            }
            list.sort_by_key(|a| std::cmp::Reverse(a.mtime_ms));
            list.truncate(MAX_SESSIONS_PER_SOURCE);
            (home.join(".claude"), list)
        }
        "deepseek" => {
            let roots = dsh_roots(home);
            let display_root = roots
                .iter()
                .find(|r| r.is_dir())
                .cloned()
                .unwrap_or_else(|| home.join(".dsh"));
            for root in roots {
                let sessions_dir = root.join("sessions");
                let mut files = Vec::new();
                collect_files_recursive(&sessions_dir, 4, &mut files);
                for path in files {
                    if is_sensitive_filename(&path) {
                        continue;
                    }
                    if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                        continue;
                    }
                    let key = format!("dsh:{}", path.to_string_lossy());
                    list.push(DiscoveredSession {
                        source: "deepseek",
                        external_key: key,
                        mtime_ms: file_mtime_ms(&path),
                        path,
                        workspace: None,
                    });
                }
            }
            list.sort_by_key(|a| std::cmp::Reverse(a.mtime_ms));
            list.truncate(MAX_SESSIONS_PER_SOURCE);
            (display_root, list)
        }
        _ => {
            let root = home.join(".cursor");
            let chats_dir = root.join("chats");
            let mut files = Vec::new();
            collect_files_recursive(&chats_dir, 4, &mut files);
            for path in files {
                if is_sensitive_filename(&path) {
                    continue;
                }
                let ext = path.extension().and_then(|e| e.to_str());
                if !matches!(ext, Some("jsonl" | "json")) {
                    continue;
                }
                let key = format!("cursor:{}", path.to_string_lossy());
                list.push(DiscoveredSession {
                    source: "cursor",
                    external_key: key,
                    mtime_ms: file_mtime_ms(&path),
                    path,
                    workspace: None,
                });
            }
            list.sort_by_key(|a| std::cmp::Reverse(a.mtime_ms));
            list.truncate(MAX_SESSIONS_PER_SOURCE);
            (root, list)
        }
    }
}

fn read_text_capped(path: &Path, max_chars: usize) -> Option<String> {
    if is_sensitive_filename(path) || !path.is_file() {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let truncated: String = trimmed.chars().take(max_chars).collect();
    Some(truncated)
}

fn discover_memories_and_rules(
    source: &str,
    home: &Path,
    workspace: Option<&Path>,
) -> Vec<DiscoveredMemory> {
    let mut out = Vec::new();
    match source {
        "codex" => {
            let root = codex_root(home);
            if let Some(text) = read_text_capped(&root.join("AGENTS.md"), MAX_MEMORY_CHARS) {
                out.push(DiscoveredMemory {
                    source: "codex",
                    key: "codex:global-agents".to_owned(),
                    content: format!("[Codex Global Rules]\n{text}"),
                });
            }
            let mem_dir = root.join("memories");
            let mut files = Vec::new();
            collect_files_recursive(&mem_dir, 2, &mut files);
            for path in files.into_iter().take(MAX_MEMORIES_PER_SOURCE) {
                if path.extension().and_then(|e| e.to_str()) != Some("md") {
                    continue;
                }
                if let Some(text) = read_text_capped(&path, MAX_MEMORY_CHARS) {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("memory");
                    out.push(DiscoveredMemory {
                        source: "codex",
                        key: format!("codex:mem:{name}"),
                        content: format!("[Codex Memory: {name}]\n{text}"),
                    });
                }
            }
        }
        "antigravity" => {
            let gemini_dir = home.join(".gemini");
            if let Some(text) = read_text_capped(&gemini_dir.join("GEMINI.md"), MAX_MEMORY_CHARS) {
                out.push(DiscoveredMemory {
                    source: "antigravity",
                    key: "agy:global-gemini-md".to_owned(),
                    content: format!("[Gemini/AGY Global Rules]\n{text}"),
                });
            }
            if let Some(ws) = workspace {
                if let Some(text) = read_text_capped(&ws.join("GEMINI.md"), MAX_MEMORY_CHARS) {
                    out.push(DiscoveredMemory {
                        source: "antigravity",
                        key: format!("agy:ws-gemini-md:{}", ws.display()),
                        content: format!("[Gemini/AGY Project Rules]\n{text}"),
                    });
                }
            }
            let rules_dir = gemini_dir.join("antigravity-cli").join("rules");
            let mut files = Vec::new();
            collect_files_recursive(&rules_dir, 2, &mut files);
            for path in files.into_iter().take(MAX_MEMORIES_PER_SOURCE) {
                if path.extension().and_then(|e| e.to_str()) != Some("md") {
                    continue;
                }
                if let Some(text) = read_text_capped(&path, MAX_MEMORY_CHARS) {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("rule");
                    out.push(DiscoveredMemory {
                        source: "antigravity",
                        key: format!("agy:rule:{name}"),
                        content: format!("[AGY Rule: {name}]\n{text}"),
                    });
                }
            }
        }
        "claude" => {
            let root = home.join(".claude");
            if let Some(text) = read_text_capped(&root.join("CLAUDE.md"), MAX_MEMORY_CHARS) {
                out.push(DiscoveredMemory {
                    source: "claude",
                    key: "claude:global-md".to_owned(),
                    content: format!("[Claude Global Rules]\n{text}"),
                });
            }
            let projects = root.join("projects");
            let mut files = Vec::new();
            collect_files_recursive(&projects, 3, &mut files);
            for path in files {
                if out.len() >= MAX_MEMORIES_PER_SOURCE {
                    break;
                }
                if path.file_name().and_then(|n| n.to_str()) != Some("MEMORY.md") {
                    continue;
                }
                if let Some(text) = read_text_capped(&path, MAX_MEMORY_CHARS) {
                    out.push(DiscoveredMemory {
                        source: "claude",
                        key: format!("claude:memory:{}", path.to_string_lossy()),
                        content: format!("[Claude Memory]\n{text}"),
                    });
                }
            }
        }
        "deepseek" => {
            for root in dsh_roots(home) {
                if let Some(text) = read_text_capped(&root.join("AGENTS.md"), MAX_MEMORY_CHARS) {
                    out.push(DiscoveredMemory {
                        source: "deepseek",
                        key: format!("dsh:agents:{}", root.display()),
                        content: format!("[DeepSeek Harness Rules]\n{text}"),
                    });
                }
            }
        }
        _ => {
            if let Some(text) = read_text_capped(&home.join(".cursorrules"), MAX_MEMORY_CHARS) {
                out.push(DiscoveredMemory {
                    source: "cursor",
                    key: "cursor:global-rules".to_owned(),
                    content: format!("[Cursor Global Rules]\n{text}"),
                });
            }
            if let Some(ws) = workspace {
                if let Some(text) = read_text_capped(&ws.join(".cursorrules"), MAX_MEMORY_CHARS) {
                    out.push(DiscoveredMemory {
                        source: "cursor",
                        key: format!("cursor:ws-rules:{}", ws.display()),
                        content: format!("[Cursor Project Rules]\n{text}"),
                    });
                }
                let mut rule_files = Vec::new();
                collect_files_recursive(&ws.join(".cursor").join("rules"), 2, &mut rule_files);
                for path in rule_files.into_iter().take(MAX_MEMORIES_PER_SOURCE) {
                    let ext = path.extension().and_then(|e| e.to_str());
                    if !matches!(ext, Some("mdc" | "md")) {
                        continue;
                    }
                    if let Some(text) = read_text_capped(&path, MAX_MEMORY_CHARS) {
                        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("rule");
                        out.push(DiscoveredMemory {
                            source: "cursor",
                            key: format!("cursor:mdc:{name}"),
                            content: format!("[Cursor Rule: {name}]\n{text}"),
                        });
                    }
                }
                if let Some(text) = read_text_capped(
                    &ws.join(".github").join("copilot-instructions.md"),
                    MAX_MEMORY_CHARS,
                ) {
                    out.push(DiscoveredMemory {
                        source: "cursor",
                        key: format!("copilot:instructions:{}", ws.display()),
                        content: format!("[GitHub Copilot Instructions]\n{text}"),
                    });
                }
            }
        }
    }
    out.truncate(MAX_MEMORIES_PER_SOURCE);
    out
}

fn extract_tag_inner<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)?;
    let inner = text[start..start + end].trim();
    (!inner.is_empty()).then_some(inner)
}

fn extract_text_from_value(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Value::Array(items) => {
            let parts: Vec<&str> = items
                .iter()
                .filter_map(|item| {
                    let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
                    if matches!(kind, "thinking" | "tool_use" | "tool_result" | "reasoning") {
                        return None;
                    }
                    item.get("text")
                        .and_then(Value::as_str)
                        .or_else(|| item.get("output_text").and_then(Value::as_str))
                        .or_else(|| item.get("input_text").and_then(Value::as_str))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .collect();
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        _ => None,
    }
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let mut s: String = text.chars().take(max).collect();
        s.push_str("\n…[truncated]");
        s
    }
}

fn build_title(prefix: &str, turns: &[ParsedTurn], fallback: &str) -> String {
    let first_user = turns
        .iter()
        .find(|t| t.role == "user")
        .map(|t| t.text.lines().next().unwrap_or("").trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback);
    let clean: String = first_user.chars().take(68).collect();
    format!("[{prefix}] {clean}")
}

fn parse_codex_session(path: &Path) -> Option<ParsedSession> {
    let file = fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut workspace: Option<String> = None;
    let mut turns = Vec::new();

    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let Ok(record) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        let rec_type = record.get("type").and_then(Value::as_str).unwrap_or("");
        if rec_type == "session_meta" {
            if workspace.is_none() {
                workspace = record
                    .pointer("/payload/cwd")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
            }
            continue;
        }
        if rec_type != "response_item" {
            continue;
        }
        let Some(payload) = record.get("payload") else {
            continue;
        };
        if payload.get("type").and_then(Value::as_str) != Some("message") {
            continue;
        }
        let role = match payload.get("role").and_then(Value::as_str) {
            Some("user") => "user",
            Some("assistant") => "assistant",
            _ => continue,
        };
        let Some(text) = payload.get("content").and_then(extract_text_from_value) else {
            continue;
        };
        // Skip internal Codex environment / AGENTS boilerplate injections
        if role == "user"
            && (text.starts_with("<environment_context>")
                || text.starts_with("# AGENTS.md instructions")
                || text.starts_with("<INSTRUCTIONS>"))
        {
            continue;
        }
        turns.push(ParsedTurn {
            role,
            text: truncate_chars(&text, MAX_MESSAGE_CHARS),
        });
        if turns.len() >= MAX_MESSAGES_PER_SESSION {
            break;
        }
    }

    if turns.is_empty() {
        return None;
    }
    let title = build_title("Codex", &turns, "Codex Session");
    Some(ParsedSession {
        title,
        workspace,
        turns,
    })
}

fn parse_antigravity_session(path: &Path) -> Option<ParsedSession> {
    let file = fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut workspace: Option<String> = None;
    let mut turns = Vec::new();

    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let Ok(record) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        let rec_type = record.get("type").and_then(Value::as_str).unwrap_or("");
        if rec_type == "USER_INPUT" {
            let source = record.get("source").and_then(Value::as_str).unwrap_or("");
            if !source.is_empty() && source != "USER_EXPLICIT" {
                continue;
            }
            let Some(raw) = record.get("content").and_then(Value::as_str) else {
                continue;
            };
            if workspace.is_none() {
                if let Some(pos) = raw.find("Command Working Directory:") {
                    let rest = &raw[pos + "Command Working Directory:".len()..];
                    if let Some(dir) = rest.lines().next().map(str::trim).filter(|s| !s.is_empty())
                    {
                        workspace = Some(dir.to_owned());
                    }
                }
            }
            let text = extract_tag_inner(raw, "USER_REQUEST")
                .unwrap_or_else(|| raw.trim())
                .to_owned();
            if !text.is_empty() {
                turns.push(ParsedTurn {
                    role: "user",
                    text: truncate_chars(&text, MAX_MESSAGE_CHARS),
                });
            }
        } else if rec_type == "PLANNER_RESPONSE" {
            let text = record
                .get("response")
                .or_else(|| record.get("content"))
                .or_else(|| record.get("text"))
                .and_then(extract_text_from_value);
            if let Some(text) = text {
                turns.push(ParsedTurn {
                    role: "assistant",
                    text: truncate_chars(&text, MAX_MESSAGE_CHARS),
                });
            }
        } else if let Some(role_str) = record.get("role").and_then(Value::as_str) {
            // Gemini CLI JSONL fallback
            let role = match role_str {
                "user" => "user",
                "assistant" | "model" => "assistant",
                _ => continue,
            };
            let text = record
                .get("content")
                .or_else(|| record.get("parts"))
                .or_else(|| record.get("text"))
                .and_then(extract_text_from_value);
            if let Some(text) = text {
                turns.push(ParsedTurn {
                    role,
                    text: truncate_chars(&text, MAX_MESSAGE_CHARS),
                });
            }
        }
        if turns.len() >= MAX_MESSAGES_PER_SESSION {
            break;
        }
    }

    if turns.is_empty() {
        return None;
    }
    let title = build_title("AGY", &turns, "Antigravity Session");
    Some(ParsedSession {
        title,
        workspace,
        turns,
    })
}

fn parse_claude_session(path: &Path, fallback_ws: Option<String>) -> Option<ParsedSession> {
    let file = fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut turns = Vec::new();

    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let Ok(record) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if record
            .get("isSidechain")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        let role = match record.get("type").and_then(Value::as_str) {
            Some("user") => "user",
            Some("assistant") => "assistant",
            _ => continue,
        };
        let Some(text) = record
            .pointer("/message/content")
            .and_then(extract_text_from_value)
        else {
            continue;
        };
        turns.push(ParsedTurn {
            role,
            text: truncate_chars(&text, MAX_MESSAGE_CHARS),
        });
        if turns.len() >= MAX_MESSAGES_PER_SESSION {
            break;
        }
    }

    if turns.is_empty() {
        return None;
    }
    let title = build_title("Claude", &turns, "Claude Session");
    Some(ParsedSession {
        title,
        workspace: fallback_ws,
        turns,
    })
}

fn parse_generic_jsonl_session(
    path: &Path,
    badge: &str,
    fallback_title: &str,
) -> Option<ParsedSession> {
    let file = fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut workspace: Option<String> = None;
    let mut turns = Vec::new();

    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let Ok(record) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if workspace.is_none() {
            workspace = record
                .get("cwd")
                .or_else(|| record.get("workspace"))
                .or_else(|| record.pointer("/meta/cwd"))
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        let role_raw = record
            .get("role")
            .or_else(|| record.pointer("/message/role"))
            .or_else(|| record.pointer("/data/role"))
            .or_else(|| record.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let role = match role_raw {
            "user" | "human" => "user",
            "assistant" | "model" => "assistant",
            _ => continue,
        };
        let text = record
            .get("content")
            .or_else(|| record.get("text"))
            .or_else(|| record.pointer("/message/content"))
            .or_else(|| record.pointer("/data/content"))
            .and_then(extract_text_from_value);
        if let Some(text) = text {
            turns.push(ParsedTurn {
                role,
                text: truncate_chars(&text, MAX_MESSAGE_CHARS),
            });
        }
        if turns.len() >= MAX_MESSAGES_PER_SESSION {
            break;
        }
    }

    if turns.is_empty() {
        return None;
    }
    let title = build_title(badge, &turns, fallback_title);
    Some(ParsedSession {
        title,
        workspace,
        turns,
    })
}

fn parse_session(entry: &DiscoveredSession) -> Option<ParsedSession> {
    match entry.source {
        "codex" => parse_codex_session(&entry.path),
        "antigravity" => parse_antigravity_session(&entry.path),
        "claude" => parse_claude_session(&entry.path, entry.workspace.clone()),
        "deepseek" => parse_generic_jsonl_session(&entry.path, "DSH", "DeepSeek Harness Session"),
        _ => parse_generic_jsonl_session(&entry.path, "Cursor", "Cursor Session"),
    }
}

pub fn status_with_home(home: &Path, workspace: Option<&Path>) -> ExternalSyncStatus {
    let cfg = load_config(home);
    let enabled_set: BTreeSet<&str> = cfg.enabled.iter().map(String::as_str).collect();
    let mut sources = Vec::with_capacity(ALL_SOURCES.len());
    for &id in ALL_SOURCES {
        let (_badge, label, desc) = source_meta(id);
        let (base_path, sessions) = discover_sessions(id, home);
        let rules = discover_memories_and_rules(id, home, workspace);
        let synced_count = cfg.synced.values().filter(|rec| rec.source == id).count();
        let detected = base_path.is_dir() || !sessions.is_empty() || !rules.is_empty();
        sources.push(SourceStatus {
            id: id.to_owned(),
            label: label.to_owned(),
            description: desc.to_owned(),
            detected,
            enabled: enabled_set.contains(id),
            session_count: sessions.len(),
            synced_count,
            rule_count: rules.len(),
            base_path: base_path.display().to_string(),
        });
    }
    ExternalSyncStatus {
        config: ExternalSyncConfigView {
            enabled: cfg.enabled,
            auto_sync_on_startup: cfg.auto_sync_on_startup,
            sync_memories: cfg.sync_memories,
        },
        sources,
    }
}

pub fn status(workspace: Option<&Path>) -> ExternalSyncStatus {
    status_with_home(&home_dir(), workspace)
}

pub fn configure_with_home(
    home: &Path,
    enabled: Vec<String>,
    auto_sync_on_startup: Option<bool>,
    sync_memories: Option<bool>,
    workspace: Option<&Path>,
) -> Result<ExternalSyncStatus, Error> {
    let mut cfg = load_config(home);
    cfg.enabled = sanitize_enabled(&enabled);
    if let Some(auto) = auto_sync_on_startup {
        cfg.auto_sync_on_startup = auto;
    }
    if let Some(mem) = sync_memories {
        cfg.sync_memories = mem;
    }
    save_config(home, &cfg)?;
    Ok(status_with_home(home, workspace))
}

pub fn configure(
    enabled: Vec<String>,
    auto_sync_on_startup: Option<bool>,
    sync_memories: Option<bool>,
    workspace: Option<&Path>,
) -> Result<ExternalSyncStatus, Error> {
    configure_with_home(
        &home_dir(),
        enabled,
        auto_sync_on_startup,
        sync_memories,
        workspace,
    )
}

fn upsert_memories(workspace: &Path, items: &[DiscoveredMemory]) -> usize {
    if items.is_empty() {
        return 0;
    }
    let mut doc = memory::load(workspace);
    let existing_ids: BTreeSet<String> = doc.entries.iter().map(|e| e.id.clone()).collect();
    let mut added = 0usize;
    let stamp = now_ms();
    for item in items {
        let id = format!("extsync_{}_{}", item.source, short_hash(&item.key));
        if existing_ids.contains(&id) {
            continue;
        }
        doc.entries.push(memory::Entry {
            id,
            content: item.content.clone(),
            origin_session: format!("external-sync:{}", item.source),
            created_at_ms: stamp,
            reviewed: false,
            disabled: false,
            auto: true,
        });
        added += 1;
    }
    if added > 0 && memory::save(workspace, &doc).is_ok() {
        return added;
    }
    0
}

/// Runs idempotent sync for `explicit_sources` (or every opted-in source in config
/// when `explicit_sources` is None). Never imports anything when no sources are enabled.
pub async fn run_sync_with_home(
    store: &Store,
    home: &Path,
    default_workspace: &Path,
    explicit_sources: Option<Vec<String>>,
) -> Result<ExternalSyncRunReport, Error> {
    let mut cfg = load_config(home);
    let targets = match explicit_sources {
        Some(list) => sanitize_enabled(&list),
        None => cfg.enabled.clone(),
    };

    let mut report = ExternalSyncRunReport::default();
    if targets.is_empty() {
        return Ok(report);
    }

    let default_ws_str = default_workspace.to_string_lossy().into_owned();
    let mut config_dirty = false;

    for source_id in targets {
        let mut src_report = SourceRunReport {
            id: source_id.clone(),
            ..Default::default()
        };
        let (_base, discovered) = discover_sessions(&source_id, home);
        for entry in discovered {
            let session_id = deterministic_session_id(entry.source, &entry.external_key);
            if cfg.synced.contains_key(&session_id)
                || store.location(&session_id).await.ok().flatten().is_some()
            {
                src_report.skipped_sessions += 1;
                continue;
            }
            let Some(parsed) = parse_session(&entry) else {
                continue;
            };
            let target_ws = parsed
                .workspace
                .as_deref()
                .filter(|dir| Path::new(dir).is_dir())
                .unwrap_or(&default_ws_str);

            if let Err(err) = store
                .initialize(&session_id, &parsed.title, target_ws)
                .await
            {
                src_report.error = Some(err.to_string());
                continue;
            }
            let mut imported_msgs = 0usize;
            for turn in &parsed.turns {
                if store
                    .message(
                        &session_id,
                        turn.role,
                        json!([{"type": "text", "text": turn.text}]),
                    )
                    .await
                    .is_ok()
                {
                    imported_msgs += 1;
                }
            }
            cfg.synced.insert(
                session_id,
                SyncedRecord {
                    source: source_id.clone(),
                    messages: imported_msgs,
                    mtime_ms: entry.mtime_ms,
                    synced_at_ms: now_ms(),
                },
            );
            config_dirty = true;
            src_report.synced_sessions += 1;
        }

        if cfg.sync_memories {
            let mems = discover_memories_and_rules(&source_id, home, Some(default_workspace));
            src_report.synced_memories = upsert_memories(default_workspace, &mems);
        }

        report.synced_sessions += src_report.synced_sessions;
        report.skipped_sessions += src_report.skipped_sessions;
        report.synced_memories += src_report.synced_memories;
        report.by_source.push(src_report);
    }

    if config_dirty {
        save_config(home, &cfg)?;
    }

    Ok(report)
}

pub async fn run_sync(
    store: &Store,
    default_workspace: &Path,
    explicit_sources: Option<Vec<String>>,
) -> Result<ExternalSyncRunReport, Error> {
    run_sync_with_home(store, &home_dir(), default_workspace, explicit_sources).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_codex_fixture(home: &Path, ws: &Path) {
        let dir = home
            .join(".codex")
            .join("sessions")
            .join("2026")
            .join("12")
            .join("22");
        fs::create_dir_all(&dir).unwrap();
        let ws_json = serde_json::to_string(&ws.display().to_string()).unwrap();
        let lines = [
            format!(r#"{{"type":"session_meta","payload":{{"id":"codex-1","cwd":{ws_json}}}}}"#),
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>skip</environment_context>"}]}}"#.to_owned(),
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Fix the payment webhook retry logic"}]}}"#.to_owned(),
            r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"I updated the webhook handler to be idempotent."}]}}"#.to_owned(),
        ];
        fs::write(dir.join("rollout-2026-12-22.jsonl"), lines.join("\n")).unwrap();
        fs::write(
            home.join(".codex").join("AGENTS.md"),
            "Always run cargo test before push.",
        )
        .unwrap();
        // Ensure sensitive auth file is ignored
        fs::write(
            home.join(".codex").join("auth.json"),
            r#"{"token":"secret"}"#,
        )
        .unwrap();
    }

    fn write_agy_fixture(home: &Path) {
        let logs = home
            .join(".gemini")
            .join("antigravity-cli")
            .join("brain")
            .join("conv-001")
            .join(".system_generated")
            .join("logs");
        fs::create_dir_all(&logs).unwrap();
        let lines = [
            r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"<USER_REQUEST>\nBuild Alipay checkout\n</USER_REQUEST>"}"#,
            r#"{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","response":"Wired RSA2 signing and notify webhook."}"#,
        ];
        fs::write(logs.join("transcript.jsonl"), lines.join("\n")).unwrap();
        fs::write(
            home.join(".gemini").join("GEMINI.md"),
            "Reply in Simplified Chinese.",
        )
        .unwrap();
    }

    fn write_dsh_fixture(home: &Path) {
        let dir = home.join(".dsh").join("sessions");
        fs::create_dir_all(&dir).unwrap();
        let lines = [
            r#"{"role":"user","content":"Optimize DeepSeek prefix cache"}"#,
            r#"{"role":"assistant","content":"Pinned static system context prefix."}"#,
        ];
        fs::write(dir.join("session-01.jsonl"), lines.join("\n")).unwrap();
    }

    #[tokio::test]
    async fn defaults_to_opt_in_and_imports_selected_sources_idempotently() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let ws = tmp.path().join("workspace");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&ws).unwrap();

        write_codex_fixture(&home, &ws);
        write_agy_fixture(&home);
        write_dsh_fixture(&home);

        let store = Store::open(tmp.path().join("engine.db")).await.unwrap();

        // 1. Default: nothing enabled and startup auto-sync off -> zero synced
        assert!(!ExternalSyncConfig::default().auto_sync_on_startup);
        let initial = run_sync_with_home(&store, &home, &ws, None).await.unwrap();
        assert_eq!(initial.synced_sessions, 0);
        assert_eq!(initial.synced_memories, 0);

        // 2. Opt in to codex + antigravity + deepseek
        configure_with_home(
            &home,
            vec!["codex".into(), "antigravity".into(), "deepseek".into()],
            Some(true),
            Some(true),
            Some(&ws),
        )
        .unwrap();

        let first = run_sync_with_home(&store, &home, &ws, None).await.unwrap();
        assert_eq!(first.synced_sessions, 3);
        assert_eq!(first.skipped_sessions, 0);
        assert_eq!(first.synced_memories, 2);

        // 3. Re-running sync is strictly idempotent (0 new sessions, 3 skipped, 0 duplicate memories)
        let second = run_sync_with_home(&store, &home, &ws, None).await.unwrap();
        assert_eq!(second.synced_sessions, 0);
        assert_eq!(second.skipped_sessions, 3);
        assert_eq!(second.synced_memories, 0);

        // Verify memory store received Codex + AGY rules but never auth.json secrets
        let mem = memory::load(&ws);
        assert_eq!(mem.entries.len(), 2);
        assert!(mem.entries.iter().all(|e| !e.content.contains("secret")));
    }
}
