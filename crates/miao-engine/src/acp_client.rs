//! ACP (Agent Client Protocol) client over newline-delimited JSON-RPC 2.0.
//!
//! Connects `miao` to external ACP-speaking agent binaries configured under the
//! `"acp"` section of `miao.json` / `miao.jsonc` (or installed under
//! `~/.miao/tools/<agent>/<version>`), delegating a self-contained prompt turn
//! over stdio while enforcing `specs/adr-external-agent-host.md`:
//!
//! - **Process boundary**: external agent runs in its own process group and is
//!   terminated cleanly (including descendant processes) on exit/cancel/timeout.
//! - **Permission ceiling**: effective permission is monotonically narrowed to
//!   `min(parent_ceiling, declared_capabilities, user_policy)`. A read-only
//!   agent attempting a write/mutating tool call is intercepted and rejected.
//! - **Capability honesty**: only capabilities genuinely advertised during the
//!   `initialize` handshake are enabled in UI; undeclared capabilities carry
//!   explicit disabled reasons.
//! - **Zero credential leak**: host secret env vars are never inherited unless
//!   explicitly declared in `config.env`, and all output channels (text,
//!   tool-call titles, stderr) are scrubbed of credential literals.

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    process::Command,
};
use tokio_util::sync::CancellationToken;

const JSONRPC: &str = "2.0";
const METHOD_NOT_FOUND: i64 = -32601;
const DEFAULT_TIMEOUT_SECS: u64 = 600;
const MIN_TIMEOUT_SECS: u64 = 10;
const MAX_TIMEOUT_SECS: u64 = 3600;
const STDERR_TAIL_LIMIT: usize = 4096;
const PROBE_TIMEOUT_SECS: u64 = 15;

/// Safe baseline environment variables forwarded to external ACP subprocesses.
/// Host credentials (`*_API_KEY`, `*_TOKEN`, `*_SECRET`, etc.) are intentionally
/// omitted unless explicitly declared in `AgentConfig.env`.
const SAFE_BASE_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "COLORTERM",
    "TMPDIR",
    "TEMP",
    "TMP",
    "SHELL",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
    "SYSTEMROOT",
    "SystemRoot",
    "COMSPEC",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PATHEXT",
    "NO_COLOR",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "NODE_EXTRA_CA_CERTS",
    "SSL_CERT_FILE",
];

/// Monotonic permission ceiling for external ACP agents.
/// Ordering is strict: `ReadOnly < Prompted < AutoApprove`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionCeiling {
    ReadOnly,
    #[default]
    Prompted,
    AutoApprove,
}

impl PermissionCeiling {
    /// Parse a wire permission ceiling string from CLI/UI (`read_only`,
    /// `prompted`, `auto_approve`, plus MiaoDesktop guardrail aliases).
    pub fn parse(raw: &str) -> Option<PermissionCeiling> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "read_only" | "readonly" | "plan" => Some(PermissionCeiling::ReadOnly),
            "prompted" | "ask" | "assist" => Some(PermissionCeiling::Prompted),
            "auto_approve" | "auto" | "full" => Some(PermissionCeiling::AutoApprove),
            _ => None,
        }
    }

    /// Compute the effective permission ceiling per ADR:
    /// `min(parent_ceiling, declared_capability_ceiling, user_policy_ceiling)`.
    pub fn effective(
        parent: PermissionCeiling,
        declared_readonly: bool,
        user_auto_approve: bool,
    ) -> PermissionCeiling {
        let declared = if declared_readonly {
            PermissionCeiling::ReadOnly
        } else {
            PermissionCeiling::AutoApprove
        };
        let user = if user_auto_approve {
            PermissionCeiling::AutoApprove
        } else {
            PermissionCeiling::Prompted
        };
        parent.min(declared).min(user)
    }
}

/// Capabilities declared by the external agent during `initialize`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCapabilities {
    pub load_session: bool,
    pub permission_modes: bool,
    pub rollback: bool,
    pub approvals: bool,
    pub readonly_declared: bool,
}

impl AgentCapabilities {
    /// Parse `agentCapabilities` honestly from an ACP `initialize` result.
    /// Absent fields default to `false` (never assumed supported).
    pub fn from_initialize(result: &Value) -> Self {
        let caps = result.get("agentCapabilities").unwrap_or(&Value::Null);
        let load_session = caps
            .get("loadSession")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let permission_modes = caps
            .get("permissionModes")
            .and_then(Value::as_bool)
            .or_else(|| {
                caps.get("modes")
                    .and_then(Value::as_array)
                    .map(|arr| !arr.is_empty())
            })
            .unwrap_or(false);
        let rollback = caps
            .get("rollback")
            .or_else(|| caps.get("sessionRollback"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let approvals = caps
            .get("approvals")
            .or_else(|| caps.get("requestPermission"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let readonly_declared = caps
            .get("readOnly")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || caps.get("mode").and_then(Value::as_str).is_some_and(|m| {
                m.eq_ignore_ascii_case("readonly") || m.eq_ignore_ascii_case("read_only")
            });

        Self {
            load_session,
            permission_modes,
            rollback,
            approvals,
            readonly_declared,
        }
    }

    /// Build the honest capability affordance matrix rendered by CLI & UI.
    /// Each of the four ADR capabilities is explicitly disabled with an honest
    /// explanation when undeclared.
    pub fn honesty_matrix(&self) -> Vec<CapabilityAffordance> {
        vec![
            CapabilityAffordance {
                key: "load_session".into(),
                label: "History restore (session/load)".into(),
                supported: self.load_session,
                disabled_reason: (!self.load_session).then(|| {
                    "External agent did not declare session/load; history restore is unavailable and miao will not fabricate external history.".into()
                }),
            },
            CapabilityAffordance {
                key: "permission_modes".into(),
                label: "Permission modes".into(),
                supported: self.permission_modes,
                disabled_reason: (!self.permission_modes).then(|| {
                    "External agent did not declare permission modes; tool calls fall back to host approval flow without custom mode shortcuts.".into()
                }),
            },
            CapabilityAffordance {
                key: "rollback".into(),
                label: "Session rollback".into(),
                supported: self.rollback,
                disabled_reason: (!self.rollback).then(|| {
                    "External agent did not declare rollback; rewind affects miao workspace files only and cannot roll back the external agent's internal state.".into()
                }),
            },
            CapabilityAffordance {
                key: "approvals".into(),
                label: "Interactive approvals".into(),
                supported: self.approvals,
                disabled_reason: (!self.approvals).then(|| {
                    "External agent did not declare interactive approvals; host enforces its permission ceiling directly.".into()
                }),
            },
        ]
    }
}

/// One row in the capability honesty matrix.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityAffordance {
    pub key: String,
    pub label: String,
    pub supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
}

/// Recorded when an external agent attempts an action exceeding its declared
/// capability or host permission ceiling (for example writing when read-only).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityViolation {
    pub action: String,
    pub reason: String,
}

/// One selectable model advertised by an external ACP agent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpModelOption {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// One choice inside an ACP session config option (e.g. model or thinking level).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpConfigChoice {
    pub value: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// One selectable ACP `configOptions` entry returned by `session/new` or
/// `session/set_config_option` (e.g. `model`, `thought_level`, `mode`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpConfigOption {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_value: Option<String>,
    #[serde(default)]
    pub options: Vec<AcpConfigChoice>,
}

/// Token usage reported by an external ACP agent for one prompt turn.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpTurnUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default)]
    pub cached_read_tokens: u64,
    #[serde(default)]
    pub cached_write_tokens: u64,
    #[serde(default)]
    pub thought_tokens: u64,
    pub total_tokens: u64,
}

/// Context window utilization reported via ACP `usage_update` notifications.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpContextUsage {
    pub used: u64,
    pub size: u64,
}

/// One plan step emitted via ACP `sessionUpdate: "plan"`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpPlanEntry {
    pub content: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
}

/// One inline attachment (e.g. clipboard image or extracted text) sent inside
/// an ACP `session/prompt` turn.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpPromptAttachment {
    pub data: String,
    pub mime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Optional per-turn settings passed when starting an external ACP run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AcpRunOptions<'a> {
    pub external_session_id: Option<&'a str>,
    pub model: Option<&'a str>,
    pub thought_level: Option<&'a str>,
    pub attachments: &'a [AcpPromptAttachment],
}

/// One quota window bucket reported by an external CLI's official `usage`
/// subcommand (for example `agy usage --json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AcpQuotaBucket {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    /// Remaining quota fraction in `[0.0, 1.0]`.
    pub remaining_fraction: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// One model-family quota group (e.g. `Gemini Models`, `Claude and GPT models`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AcpQuotaGroup {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub buckets: Vec<AcpQuotaBucket>,
}

/// Subscription quota snapshot returned by an external CLI's official `usage`
/// command (mirroring `/usage` without reading or sharing OAuth tokens).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AcpPlanQuota {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub groups: Vec<AcpQuotaGroup>,
}

/// Result of probing an external ACP agent via `initialize` (and a lightweight
/// `session/new` -> `session/close` handshake for model/config discovery).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub agent: String,
    pub reachable: bool,
    pub capabilities: AgentCapabilities,
    pub honesty_matrix: Vec<CapabilityAffordance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_info: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<AcpModelOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_model: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub config_options: Vec<AcpConfigOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_quota: Option<AcpPlanQuota>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One configured external ACP agent entry from `"acp"` in `miao.jsonc`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentConfig {
    pub name: String,
    pub command: Vec<String>,
    pub description: Option<String>,
    pub env: BTreeMap<String, String>,
    pub auto_approve: bool,
    pub timeout_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// Summary of a tool call reported by the external ACP agent during a turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallSummary {
    pub id: String,
    pub title: String,
    pub status: String,
}

/// Live streaming progress snapshot updated while an ACP turn is running.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpProgressSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub text: String,
    pub tool_calls: Vec<ToolCallSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<AgentCapabilities>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_permission: Option<PermissionCeiling>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_level: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<AcpModelOption>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub config_options: Vec<AcpConfigOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<AcpTurnUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<AcpContextUsage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<AcpPlanEntry>,
}

/// Result of one delegated ACP prompt turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunResult {
    pub agent: String,
    pub session_id: String,
    pub stop_reason: String,
    pub text: String,
    pub tool_calls: Vec<ToolCallSummary>,
    pub capabilities: AgentCapabilities,
    pub effective_permission: PermissionCeiling,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_level: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<AcpModelOption>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub config_options: Vec<AcpConfigOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<AcpTurnUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<AcpContextUsage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<AcpPlanEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<CapabilityViolation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr_tail: Option<String>,
}

/// Registry of enabled external ACP agents loaded from config.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    agents: BTreeMap<String, AgentConfig>,
}

impl Registry {
    /// Parse the top-level `"acp"` map from a merged config document.
    pub fn from_value(root: &Value) -> Self {
        let mut agents = BTreeMap::new();
        let Some(map) = root.get("acp").and_then(Value::as_object) else {
            return Self { agents };
        };
        for (name, entry) in map {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            if obj.get("enabled").and_then(Value::as_bool) == Some(false) {
                continue;
            }
            let command = parse_command(obj);
            if command.is_empty() {
                continue;
            }
            let opt_str = |key: &str| {
                obj.get(key)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            let description = opt_str("description");
            let env = obj
                .get("env")
                .and_then(Value::as_object)
                .map(|map| {
                    map.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            let auto_approve = obj
                .get("auto_approve")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let timeout_secs = obj
                .get("timeout_secs")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_TIMEOUT_SECS)
                .clamp(MIN_TIMEOUT_SECS, MAX_TIMEOUT_SECS);
            agents.insert(
                name.clone(),
                AgentConfig {
                    name: name.clone(),
                    command,
                    description,
                    env,
                    auto_approve,
                    timeout_secs,
                    trust: opt_str("trust"),
                    source_url: opt_str("source_url"),
                    version: opt_str("version"),
                    sha256: opt_str("sha256"),
                },
            );
        }
        Self { agents }
    }

    /// Load enabled external ACP agents from a list of config directories
    /// (ordered lowest to highest precedence).
    pub fn load_dirs(dirs: &[PathBuf]) -> Self {
        let Ok(docs) = crate::config_scope::documents(dirs) else {
            return Self::default();
        };
        if docs.is_empty() {
            return Self::default();
        }
        let merged = crate::config_scope::merge(&docs);
        Self::from_value(&merged)
    }

    pub fn is_empty(&self) -> bool {
        self.agents.is_empty()
    }

    pub fn get(&self, name: &str) -> Option<&AgentConfig> {
        self.agents.get(name)
    }

    pub fn list(&self) -> Vec<&AgentConfig> {
        self.agents.values().collect()
    }

    pub fn names(&self) -> Vec<String> {
        self.agents.keys().cloned().collect()
    }
}

fn parse_command(obj: &serde_json::Map<String, Value>) -> Vec<String> {
    match obj.get("command") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::String(bin)) => {
            let bin = bin.trim();
            if bin.is_empty() {
                return Vec::new();
            }
            let mut parts = vec![bin.to_string()];
            if let Some(args) = obj.get("args").and_then(Value::as_array) {
                parts.extend(args.iter().filter_map(Value::as_str).map(str::to_string));
            }
            parts
        }
        _ => Vec::new(),
    }
}

/// Redact credential literals from any external agent output channel (stdout,
/// stderr, tool titles, error messages) so secrets never reach logs, event
/// frames, frontend caches, or model context.
pub fn scrub_credentials(input: &str) -> String {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| {
        [
            r"sk-(?:ant-|proj-)?[A-Za-z0-9_\-]{12,}",
            r"gh[pousr]_[A-Za-z0-9_]{16,}",
            r"github_pat_[A-Za-z0-9_]{20,}",
            r"AKIA[0-9A-Z]{16}",
            r"xox[baprs]-[A-Za-z0-9\-]{12,}",
            r"(?i)Bearer\s+[A-Za-z0-9\.\-_~+/=]{12,}",
            r"(?i)(?:api[_-]?key|access[_-]?token|auth[_-]?token|secret[_-]?key)\s*[:=]\s*[^\s,;'\x22]{8,}",
        ]
        .iter()
        .filter_map(|p| Regex::new(p).ok())
        .collect()
    });
    let mut scrubbed = input.to_owned();
    for re in patterns {
        scrubbed = re.replace_all(&scrubbed, "[REDACTED]").into_owned();
    }
    scrubbed
}

#[cfg(windows)]
fn resolve_windows_program(program: &str) -> (String, bool) {
    let lower = program.to_ascii_lowercase();
    if lower.ends_with(".cmd") || lower.ends_with(".bat") {
        return (program.to_owned(), true);
    }
    let path = Path::new(program);
    if path.is_absolute() || program.contains(['/', '\\']) {
        return (program.to_owned(), false);
    }
    let extensions: Vec<String> = std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into())
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            for ext in &extensions {
                let candidate = dir.join(format!("{program}{ext}"));
                if candidate.is_file() {
                    let ext_lower = ext.to_ascii_lowercase();
                    let is_batch = ext_lower == ".cmd" || ext_lower == ".bat";
                    return (candidate.to_string_lossy().into_owned(), is_batch);
                }
            }
            let exact = dir.join(program);
            if exact.is_file() {
                return (exact.to_string_lossy().into_owned(), false);
            }
        }
    }
    (program.to_owned(), false)
}

/// Build an isolated child command that strips host secret environment
/// variables and forwards only `SAFE_BASE_ENV` plus explicitly declared
/// `config.env`.
fn build_isolated_command(config: &AgentConfig, cwd: &Path) -> Result<Command, String> {
    let Some((program, args)) = config.command.split_first() else {
        return Err(format!("acp agent '{}' has an empty command", config.name));
    };
    #[cfg(windows)]
    let mut cmd = {
        let (resolved, is_batch) = resolve_windows_program(program);
        let mut c = if is_batch {
            let mut shell = Command::new("cmd.exe");
            shell.arg("/D").arg("/C").arg(&resolved).args(args);
            shell
        } else {
            let mut direct = Command::new(&resolved);
            direct.args(args);
            direct
        };
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut direct = Command::new(program);
        direct.args(args);
        direct
    };
    cmd.current_dir(cwd)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for key in SAFE_BASE_ENV {
        if let Ok(val) = std::env::var(key) {
            cmd.env(key, val);
        }
    }
    cmd.envs(&config.env);
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }
    Ok(cmd)
}

/// Terminate an external ACP agent process and its entire descendant tree.
async fn terminate_process_tree(child: &mut tokio::process::Child) {
    if let Some(pid) = child.id() {
        #[cfg(unix)]
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = std::process::Command::new("taskkill")
                .creation_flags(CREATE_NO_WINDOW)
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
    let _ = child.kill().await;
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
}

/// Spawn the configured ACP agent binary in `cwd`, execute one prompt turn,
/// and return the accumulated text and tool-call summary.
pub async fn run_once(config: &AgentConfig, cwd: &Path, prompt: &str) -> Result<RunResult, String> {
    run_with_ceiling(
        config,
        cwd,
        prompt,
        PermissionCeiling::AutoApprove,
        CancellationToken::new(),
    )
    .await
}

/// Spawn the configured ACP agent binary in `cwd`, execute one prompt turn,
/// and return the accumulated text and tool-call summary.
pub async fn run(
    config: &AgentConfig,
    cwd: &Path,
    prompt: &str,
    cancel: CancellationToken,
) -> Result<RunResult, String> {
    run_with_ceiling(config, cwd, prompt, PermissionCeiling::AutoApprove, cancel).await
}

/// Spawn the configured ACP agent binary with an explicit parent permission
/// ceiling (`min(parent, declared, user_policy)`).
pub async fn run_with_ceiling(
    config: &AgentConfig,
    cwd: &Path,
    prompt: &str,
    parent_ceiling: PermissionCeiling,
    cancel: CancellationToken,
) -> Result<RunResult, String> {
    run_with_ceiling_and_progress(config, cwd, prompt, parent_ceiling, None, cancel, None).await
}

/// Spawn the configured ACP agent binary with an explicit parent permission
/// ceiling, optional external session continuation (`session/load` when
/// declared), and optional live streaming progress sink.
pub async fn run_with_ceiling_and_progress(
    config: &AgentConfig,
    cwd: &Path,
    prompt: &str,
    parent_ceiling: PermissionCeiling,
    external_session_id: Option<&str>,
    cancel: CancellationToken,
    progress: Option<std::sync::Arc<std::sync::Mutex<AcpProgressSnapshot>>>,
) -> Result<RunResult, String> {
    run_with_options(
        config,
        cwd,
        prompt,
        parent_ceiling,
        AcpRunOptions {
            external_session_id,
            model: None,
            thought_level: None,
            attachments: &[],
        },
        cancel,
        progress,
    )
    .await
}

/// Spawn the configured ACP agent binary with explicit per-turn options
/// (session continuation, model, thought level) and optional live streaming
/// progress sink.
pub async fn run_with_options(
    config: &AgentConfig,
    cwd: &Path,
    prompt: &str,
    parent_ceiling: PermissionCeiling,
    options: AcpRunOptions<'_>,
    cancel: CancellationToken,
    progress: Option<std::sync::Arc<std::sync::Mutex<AcpProgressSnapshot>>>,
) -> Result<RunResult, String> {
    let program = config
        .command
        .first()
        .cloned()
        .unwrap_or_else(|| "<empty>".into());
    let mut cmd = build_isolated_command(config, cwd)?;
    let mut child = cmd.spawn().map_err(|error| {
        format!(
            "failed to start acp agent '{}' ({program}): {error}",
            config.name
        )
    })?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| format!("acp agent '{}' missing stdin pipe", config.name))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("acp agent '{}' missing stdout pipe", config.name))?;
    let stderr = child.stderr.take();

    let stderr_task = tokio::spawn(async move {
        let Some(mut err) = stderr else {
            return String::new();
        };
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        while let Ok(n) = err.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.len() > STDERR_TAIL_LIMIT * 2 {
                let keep = buf.len() - STDERR_TAIL_LIMIT;
                buf.drain(..keep);
            }
        }
        if buf.len() > STDERR_TAIL_LIMIT {
            let keep = buf.len() - STDERR_TAIL_LIMIT;
            buf.drain(..keep);
        }
        scrub_credentials(String::from_utf8_lossy(&buf).trim())
    });

    let cwd_str = cwd.to_string_lossy().to_string();
    let result = tokio::time::timeout(
        Duration::from_secs(config.timeout_secs),
        run_io_with_options(
            config,
            BufReader::new(stdout),
            stdin,
            &cwd_str,
            prompt,
            parent_ceiling,
            options,
            cancel,
            progress,
        ),
    )
    .await;

    terminate_process_tree(&mut child).await;
    let stderr_tail = stderr_task.await.ok().filter(|text| !text.is_empty());

    match result {
        Ok(Ok(mut out)) => {
            out.stderr_tail = stderr_tail;
            Ok(out)
        }
        Ok(Err(error)) => {
            let scrubbed_err = scrub_credentials(&error);
            match stderr_tail {
                Some(tail) => Err(format!("{scrubbed_err} (stderr: {tail})")),
                None => Err(scrubbed_err),
            }
        }
        Err(_) => Err(format!(
            "acp agent '{}' timed out after {}s",
            config.name, config.timeout_secs
        )),
    }
}

#[derive(Default)]
struct ParsedSessionMeta {
    models: Vec<AcpModelOption>,
    current_model: Option<String>,
    config_options: Vec<AcpConfigOption>,
    tier: Option<String>,
}

fn parse_config_options(raw: &Value) -> Vec<AcpConfigOption> {
    let Some(items) = raw.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id)
            .to_string();
        let category = obj
            .get("category")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let current_value = obj
            .get("currentValue")
            .or_else(|| obj.get("current_value"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let mut options = Vec::new();
        if let Some(opts) = obj.get("options").and_then(Value::as_array) {
            for opt in opts {
                // Support both flat choices and grouped `{ group, options: [...] }` shapes.
                if let Some(group_opts) = opt.get("options").and_then(Value::as_array) {
                    for nested in group_opts {
                        if let Some(choice) = parse_config_choice(nested) {
                            options.push(choice);
                        }
                    }
                } else if let Some(choice) = parse_config_choice(opt) {
                    options.push(choice);
                }
            }
        }
        out.push(AcpConfigOption {
            id: id.to_string(),
            name,
            category,
            current_value,
            options,
        });
    }
    out
}

fn parse_config_choice(raw: &Value) -> Option<AcpConfigChoice> {
    let obj = raw.as_object()?;
    let value = obj
        .get("value")
        .or_else(|| obj.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&value)
        .to_string();
    let description = obj
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(scrub_credentials);
    Some(AcpConfigChoice {
        value,
        name,
        description,
    })
}

fn parse_session_meta(val: &Value) -> ParsedSessionMeta {
    let mut meta = ParsedSessionMeta::default();
    if let Some(models_obj) = val.get("models").and_then(Value::as_object) {
        if let Some(list) = models_obj
            .get("availableModels")
            .or_else(|| models_obj.get("available_models"))
            .and_then(Value::as_array)
        {
            for item in list {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let Some(id) = obj
                    .get("modelId")
                    .or_else(|| obj.get("model_id"))
                    .or_else(|| obj.get("id"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(id)
                    .to_string();
                let description = obj
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(scrub_credentials);
                meta.models.push(AcpModelOption {
                    id: id.to_string(),
                    name,
                    description,
                });
            }
        }
        meta.current_model = models_obj
            .get("currentModelId")
            .or_else(|| models_obj.get("current_model_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    if let Some(raw_opts) = val
        .get("configOptions")
        .or_else(|| val.get("config_options"))
    {
        meta.config_options = parse_config_options(raw_opts);
    }
    if let Some(meta_obj) = val.get("_meta").and_then(Value::as_object) {
        for entry in meta_obj.values() {
            let tier_name = entry
                .get("tier")
                .and_then(|t| t.get("name").or(Some(t)))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(name) = tier_name {
                meta.tier = Some(scrub_credentials(name));
                break;
            }
        }
    }
    meta
}

fn find_config_option<'a>(
    options: &'a [AcpConfigOption],
    category_or_id: &str,
) -> Option<&'a AcpConfigOption> {
    options.iter().find(|opt| {
        opt.category
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(category_or_id))
            || opt.id.eq_ignore_ascii_case(category_or_id)
    })
}

fn parse_turn_usage(raw: &Value) -> Option<AcpTurnUsage> {
    let obj = raw.get("usage")?.as_object()?;
    let pick = |a: &str, b: &str| {
        obj.get(a)
            .or_else(|| obj.get(b))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    let input_tokens = pick("inputTokens", "input_tokens");
    let output_tokens = pick("outputTokens", "output_tokens");
    let cached_read_tokens = pick("cachedReadTokens", "cached_read_tokens");
    let cached_write_tokens = pick("cachedWriteTokens", "cached_write_tokens");
    let thought_tokens = pick("thoughtTokens", "thought_tokens");
    let total_tokens = pick("totalTokens", "total_tokens");
    let computed_total = if total_tokens > 0 {
        total_tokens
    } else {
        input_tokens
            .saturating_add(output_tokens)
            .saturating_add(thought_tokens)
    };
    if computed_total == 0 && input_tokens == 0 && output_tokens == 0 {
        return None;
    }
    Some(AcpTurnUsage {
        input_tokens,
        output_tokens,
        cached_read_tokens,
        cached_write_tokens,
        thought_tokens,
        total_tokens: computed_total,
    })
}

fn failed_probe(agent: &str, error: String) -> ProbeResult {
    let caps = AgentCapabilities::default();
    ProbeResult {
        agent: agent.to_string(),
        reachable: false,
        honesty_matrix: caps.honesty_matrix(),
        capabilities: caps,
        agent_info: None,
        models: Vec::new(),
        current_model: None,
        config_options: Vec::new(),
        tier: None,
        plan_quota: None,
        error: Some(scrub_credentials(&error)),
    }
}

fn supports_official_usage_json(config: &AgentConfig) -> bool {
    if config.name.eq_ignore_ascii_case("agy") {
        return true;
    }
    config
        .command
        .first()
        .and_then(|prog| Path::new(prog).file_stem())
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.eq_ignore_ascii_case("agy"))
}

/// Parse official CLI `usage --json` output (e.g. `agy usage --json`) into a
/// normalized subscription quota snapshot.
pub fn parse_cli_usage_quota(raw: &str) -> Option<AcpPlanQuota> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed: Value = serde_json::from_str(trimmed).ok().or_else(|| {
        trimmed
            .lines()
            .rev()
            .find_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
    })?;
    let data = parsed
        .pointer("/command/data")
        .or_else(|| parsed.get("data"))
        .unwrap_or(&parsed);
    let groups_raw = data.get("groups")?.as_array()?;
    let mut groups = Vec::new();
    for group in groups_raw {
        let Some(obj) = group.as_object() else {
            continue;
        };
        let Some(name) = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let description = obj
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(scrub_credentials);
        let mut buckets = Vec::new();
        if let Some(bucket_list) = obj.get("buckets").and_then(Value::as_array) {
            for item in bucket_list {
                let Some(b) = item.as_object() else {
                    continue;
                };
                let Some(remaining) = b
                    .get("remaining_fraction")
                    .or_else(|| b.get("remainingFraction"))
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite())
                else {
                    continue;
                };
                let id = b
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("bucket")
                    .to_string();
                let b_name = b
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&id)
                    .to_string();
                let window = b
                    .get("window")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let reset_time = b
                    .get("reset_time")
                    .or_else(|| b.get("resetTime"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let b_desc = b
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(scrub_credentials);
                buckets.push(AcpQuotaBucket {
                    id,
                    name: b_name,
                    window,
                    remaining_fraction: remaining.clamp(0.0, 1.0),
                    reset_time,
                    description: b_desc,
                });
            }
        }
        if !buckets.is_empty() {
            groups.push(AcpQuotaGroup {
                name: scrub_credentials(name),
                description,
                buckets,
            });
        }
    }
    if groups.is_empty() {
        return None;
    }
    let description = data
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(scrub_credentials);
    Some(AcpPlanQuota {
        description,
        groups,
    })
}

/// Fetch subscription quota via an external CLI's official `usage --json`
/// subcommand (never reading or touching OAuth tokens directly).
pub async fn fetch_agent_quota(config: &AgentConfig, cwd: &Path) -> Option<AcpPlanQuota> {
    if !supports_official_usage_json(config) {
        return None;
    }
    let program = config.command.first()?.clone();
    let mut quota_cfg = config.clone();
    quota_cfg.command = vec![program, "usage".into(), "--json".into()];
    let mut cmd = build_isolated_command(&quota_cfg, cwd).ok()?;
    let mut child = cmd.spawn().ok()?;
    drop(child.stdin.take());
    let mut stdout = child.stdout.take()?;

    let read_fut = async {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        const MAX_BYTES: usize = 256 * 1024;
        while let Ok(n) = stdout.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            let take = n.min(MAX_BYTES.saturating_sub(buf.len()));
            buf.extend_from_slice(&chunk[..take]);
            if buf.len() >= MAX_BYTES {
                break;
            }
        }
        let _ = child.wait().await;
        String::from_utf8_lossy(&buf).into_owned()
    };

    let output = match tokio::time::timeout(Duration::from_secs(12), read_fut).await {
        Ok(text) => text,
        Err(_) => {
            terminate_process_tree(&mut child).await;
            return None;
        }
    };
    parse_cli_usage_quota(&output)
}

/// Probe an external ACP agent via `initialize` (plus a lightweight
/// `session/new` -> `session/close` handshake when supported) and return its
/// honest capabilities, models, config options, and subscription tier without
/// sending a prompt.
pub async fn probe_capabilities(config: &AgentConfig, cwd: &Path) -> ProbeResult {
    let mut cmd = match build_isolated_command(config, cwd) {
        Ok(cmd) => cmd,
        Err(err) => return failed_probe(&config.name, err),
    };
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            return failed_probe(
                &config.name,
                format!("failed to launch '{}': {err}", config.name),
            );
        }
    };

    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        terminate_process_tree(&mut child).await;
        return failed_probe(&config.name, "missing stdio pipes".into());
    };

    let mut reader = BufReader::new(stdout);
    let cancel = CancellationToken::new();
    let mut violations = Vec::new();
    let cwd_str = cwd.to_string_lossy().to_string();
    let probe_fut = async {
        send_frame(
            &mut stdin,
            &json!({
                "jsonrpc": JSONRPC,
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": 1,
                    "clientCapabilities": {},
                    "clientInfo": {
                        "name": "miao-engine",
                        "version": env!("MIAO_ENGINE_VERSION"),
                    },
                },
            }),
        )
        .await?;
        let init_res = await_response(
            &mut reader,
            &mut stdin,
            1,
            PermissionCeiling::ReadOnly,
            &cancel,
            &mut violations,
            None,
        )
        .await?;

        // Best-effort lightweight session/new -> session/close to discover
        // available models, configOptions (e.g. thought_level), and plan tier.
        let mut session_meta = ParsedSessionMeta::default();
        if send_frame(
            &mut stdin,
            &json!({
                "jsonrpc": JSONRPC,
                "id": 2,
                "method": "session/new",
                "params": {
                    "cwd": cwd_str,
                    "mcpServers": [],
                },
            }),
        )
        .await
        .is_ok()
        {
            if let Ok(Ok(new_res)) = tokio::time::timeout(
                Duration::from_secs(8),
                await_response(
                    &mut reader,
                    &mut stdin,
                    2,
                    PermissionCeiling::ReadOnly,
                    &cancel,
                    &mut violations,
                    None,
                ),
            )
            .await
            {
                session_meta = parse_session_meta(&new_res);
                if let Some(sid) = new_res.get("sessionId").and_then(Value::as_str) {
                    if send_frame(
                        &mut stdin,
                        &json!({
                            "jsonrpc": JSONRPC,
                            "id": 3,
                            "method": "session/close",
                            "params": { "sessionId": sid },
                        }),
                    )
                    .await
                    .is_ok()
                    {
                        let _ = tokio::time::timeout(
                            Duration::from_secs(2),
                            await_response(
                                &mut reader,
                                &mut stdin,
                                3,
                                PermissionCeiling::ReadOnly,
                                &cancel,
                                &mut violations,
                                None,
                            ),
                        )
                        .await;
                    }
                }
            }
        }

        Ok::<(Value, ParsedSessionMeta), String>((init_res, session_meta))
    };

    let (outcome, plan_quota) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(PROBE_TIMEOUT_SECS), probe_fut),
        fetch_agent_quota(config, cwd),
    );
    terminate_process_tree(&mut child).await;

    match outcome {
        Ok(Ok((init_res, session_meta))) => {
            let caps = AgentCapabilities::from_initialize(&init_res);
            let current_model = find_config_option(&session_meta.config_options, "model")
                .and_then(|opt| opt.current_value.clone())
                .or(session_meta.current_model);
            ProbeResult {
                agent: config.name.clone(),
                reachable: true,
                honesty_matrix: caps.honesty_matrix(),
                capabilities: caps,
                agent_info: init_res.get("agentInfo").cloned(),
                models: session_meta.models,
                current_model,
                config_options: session_meta.config_options,
                tier: session_meta.tier,
                plan_quota,
                error: None,
            }
        }
        Ok(Err(err)) => failed_probe(&config.name, err),
        Err(_) => failed_probe(
            &config.name,
            format!("initialize handshake timed out after {PROBE_TIMEOUT_SECS}s"),
        ),
    }
}

/// Speak one complete ACP turn (`initialize` -> `session/new` -> `session/prompt`)
/// over arbitrary async reader/writer streams.
pub async fn run_io<R, W>(
    config: &AgentConfig,
    reader: R,
    writer: W,
    cwd: &str,
    prompt: &str,
    cancel: CancellationToken,
) -> Result<RunResult, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    run_io_with_ceiling(
        config,
        reader,
        writer,
        cwd,
        prompt,
        PermissionCeiling::AutoApprove,
        cancel,
    )
    .await
}

/// Speak one complete ACP turn with an explicit parent permission ceiling.
pub async fn run_io_with_ceiling<R, W>(
    config: &AgentConfig,
    reader: R,
    writer: W,
    cwd: &str,
    prompt: &str,
    parent_ceiling: PermissionCeiling,
    cancel: CancellationToken,
) -> Result<RunResult, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    run_io_with_ceiling_and_progress(
        config,
        reader,
        writer,
        cwd,
        prompt,
        parent_ceiling,
        None,
        cancel,
        None,
    )
    .await
}

/// Speak one complete ACP turn with an explicit parent permission ceiling,
/// optional `session/load` continuation, and optional live progress sink.
#[allow(clippy::too_many_arguments)]
pub async fn run_io_with_ceiling_and_progress<R, W>(
    config: &AgentConfig,
    reader: R,
    writer: W,
    cwd: &str,
    prompt: &str,
    parent_ceiling: PermissionCeiling,
    external_session_id: Option<&str>,
    cancel: CancellationToken,
    progress: Option<std::sync::Arc<std::sync::Mutex<AcpProgressSnapshot>>>,
) -> Result<RunResult, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    run_io_with_options(
        config,
        reader,
        writer,
        cwd,
        prompt,
        parent_ceiling,
        AcpRunOptions {
            external_session_id,
            model: None,
            thought_level: None,
            attachments: &[],
        },
        cancel,
        progress,
    )
    .await
}

/// Speak one complete ACP turn with explicit per-turn options (session
/// continuation, model selection, thinking level) and optional live progress.
#[allow(clippy::too_many_arguments)]
pub async fn run_io_with_options<R, W>(
    config: &AgentConfig,
    mut reader: R,
    mut writer: W,
    cwd: &str,
    prompt: &str,
    parent_ceiling: PermissionCeiling,
    options: AcpRunOptions<'_>,
    cancel: CancellationToken,
    progress: Option<std::sync::Arc<std::sync::Mutex<AcpProgressSnapshot>>>,
) -> Result<RunResult, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut next_id: i64 = 1;
    let mut alloc_id = || {
        let id = next_id;
        next_id += 1;
        id
    };
    let mut violations = Vec::new();

    // 1. initialize
    let init_id = alloc_id();
    send_frame(
        &mut writer,
        &json!({
            "jsonrpc": JSONRPC,
            "id": init_id,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {},
                "clientInfo": {
                    "name": "miao-engine",
                    "version": env!("MIAO_ENGINE_VERSION"),
                },
            },
        }),
    )
    .await?;
    let init_res = await_response(
        &mut reader,
        &mut writer,
        init_id,
        PermissionCeiling::ReadOnly,
        &cancel,
        &mut violations,
        None,
    )
    .await?;

    let capabilities = AgentCapabilities::from_initialize(&init_res);
    let effective_permission = PermissionCeiling::effective(
        parent_ceiling,
        capabilities.readonly_declared,
        config.auto_approve,
    );
    if let Some(sink) = progress.as_ref() {
        if let Ok(mut guard) = sink.lock() {
            guard.capabilities = Some(capabilities.clone());
            guard.effective_permission = Some(effective_permission);
        }
    }

    // 2. session/load (only when genuinely declared & requested) or session/new
    let mut loaded_session: Option<String> = None;
    let mut session_meta = ParsedSessionMeta::default();
    if capabilities.load_session {
        if let Some(existing_sid) = options
            .external_session_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let load_id = alloc_id();
            send_frame(
                &mut writer,
                &json!({
                    "jsonrpc": JSONRPC,
                    "id": load_id,
                    "method": "session/load",
                    "params": {
                        "sessionId": existing_sid,
                        "cwd": cwd,
                        "mcpServers": [],
                    },
                }),
            )
            .await?;
            if let Ok(load_res) = await_response(
                &mut reader,
                &mut writer,
                load_id,
                effective_permission,
                &cancel,
                &mut violations,
                None,
            )
            .await
            {
                session_meta = parse_session_meta(&load_res);
                loaded_session = Some(existing_sid.to_owned());
            }
        }
    }

    let session_id = match loaded_session {
        Some(sid) => sid,
        None => {
            let new_id = alloc_id();
            send_frame(
                &mut writer,
                &json!({
                    "jsonrpc": JSONRPC,
                    "id": new_id,
                    "method": "session/new",
                    "params": {
                        "cwd": cwd,
                        "mcpServers": [],
                    },
                }),
            )
            .await?;
            let new_res = await_response(
                &mut reader,
                &mut writer,
                new_id,
                effective_permission,
                &cancel,
                &mut violations,
                None,
            )
            .await?;
            session_meta = parse_session_meta(&new_res);
            new_res
                .get("sessionId")
                .and_then(Value::as_str)
                .ok_or_else(|| "acp session/new reply missing sessionId".to_string())?
                .to_string()
        }
    };

    let mut config_options = session_meta.config_options;
    let mut active_model = find_config_option(&config_options, "model")
        .and_then(|opt| opt.current_value.clone())
        .or(session_meta.current_model);
    let mut active_thought_level = find_config_option(&config_options, "thought_level")
        .and_then(|opt| opt.current_value.clone());

    // 2b. Apply requested model via `session/set_config_option` (preferred when
    // advertised in `configOptions`) or standard `session/set_model`.
    if let Some(requested_model) = options.model.map(str::trim).filter(|s| !s.is_empty()) {
        let model_cfg = find_config_option(&config_options, "model").cloned();
        let matches_cfg_choice = model_cfg
            .as_ref()
            .is_some_and(|opt| opt.options.iter().any(|c| c.value == requested_model));
        let mut applied = false;
        if let Some(cfg) = model_cfg.as_ref().filter(|_| matches_cfg_choice) {
            let set_id = alloc_id();
            send_frame(
                &mut writer,
                &json!({
                    "jsonrpc": JSONRPC,
                    "id": set_id,
                    "method": "session/set_config_option",
                    "params": {
                        "sessionId": session_id,
                        "configId": cfg.id,
                        "value": requested_model,
                    },
                }),
            )
            .await?;
            if let Ok(set_res) = await_response(
                &mut reader,
                &mut writer,
                set_id,
                effective_permission,
                &cancel,
                &mut violations,
                None,
            )
            .await
            {
                let updated = set_res
                    .get("configOptions")
                    .or_else(|| set_res.get("config_options"))
                    .map(parse_config_options)
                    .unwrap_or_default();
                if !updated.is_empty() {
                    config_options = updated;
                    active_model = find_config_option(&config_options, "model")
                        .and_then(|opt| opt.current_value.clone())
                        .or_else(|| Some(requested_model.to_string()));
                    active_thought_level = find_config_option(&config_options, "thought_level")
                        .and_then(|opt| opt.current_value.clone())
                        .or(active_thought_level);
                } else {
                    if let Some(opt) = config_options.iter_mut().find(|o| {
                        o.category
                            .as_deref()
                            .is_some_and(|c| c.eq_ignore_ascii_case("model"))
                            || o.id.eq_ignore_ascii_case("model")
                    }) {
                        opt.current_value = Some(requested_model.to_string());
                    }
                    active_model = Some(requested_model.to_string());
                }
                applied = true;
            }
        }
        if !applied {
            let set_id = alloc_id();
            send_frame(
                &mut writer,
                &json!({
                    "jsonrpc": JSONRPC,
                    "id": set_id,
                    "method": "session/set_model",
                    "params": {
                        "sessionId": session_id,
                        "modelId": requested_model,
                    },
                }),
            )
            .await?;
            if await_response(
                &mut reader,
                &mut writer,
                set_id,
                effective_permission,
                &cancel,
                &mut violations,
                None,
            )
            .await
            .is_ok()
            {
                active_model = Some(requested_model.to_string());
                applied = true;
            }
        }
        // Fallback when `session/load` omitted configOptions but agent accepts
        // `session/set_config_option` with `configId: "model"`.
        if !applied {
            let set_id = alloc_id();
            send_frame(
                &mut writer,
                &json!({
                    "jsonrpc": JSONRPC,
                    "id": set_id,
                    "method": "session/set_config_option",
                    "params": {
                        "sessionId": session_id,
                        "configId": "model",
                        "value": requested_model,
                    },
                }),
            )
            .await?;
            if let Ok(set_res) = await_response(
                &mut reader,
                &mut writer,
                set_id,
                effective_permission,
                &cancel,
                &mut violations,
                None,
            )
            .await
            {
                if let Some(raw_opts) = set_res
                    .get("configOptions")
                    .or_else(|| set_res.get("config_options"))
                {
                    let updated = parse_config_options(raw_opts);
                    if !updated.is_empty() {
                        config_options = updated;
                    }
                }
                active_model = Some(requested_model.to_string());
            }
        }
    }

    // 2c. Apply requested thinking level via `session/set_config_option`.
    if let Some(requested_thought) = options
        .thought_level
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let thought_cfg = find_config_option(&config_options, "thought_level").cloned();
        let can_set = thought_cfg.as_ref().is_none_or(|opt| {
            opt.options.is_empty() || opt.options.iter().any(|c| c.value == requested_thought)
        });
        if can_set {
            let config_id = thought_cfg
                .as_ref()
                .map(|opt| opt.id.as_str())
                .unwrap_or("thought_level");
            let set_id = alloc_id();
            send_frame(
                &mut writer,
                &json!({
                    "jsonrpc": JSONRPC,
                    "id": set_id,
                    "method": "session/set_config_option",
                    "params": {
                        "sessionId": session_id,
                        "configId": config_id,
                        "value": requested_thought,
                    },
                }),
            )
            .await?;
            if let Ok(set_res) = await_response(
                &mut reader,
                &mut writer,
                set_id,
                effective_permission,
                &cancel,
                &mut violations,
                None,
            )
            .await
            {
                let updated = set_res
                    .get("configOptions")
                    .or_else(|| set_res.get("config_options"))
                    .map(parse_config_options)
                    .unwrap_or_default();
                if !updated.is_empty() {
                    config_options = updated;
                    active_thought_level = find_config_option(&config_options, "thought_level")
                        .and_then(|opt| opt.current_value.clone())
                        .or_else(|| Some(requested_thought.to_string()));
                } else {
                    if let Some(opt) = config_options.iter_mut().find(|o| {
                        o.category
                            .as_deref()
                            .is_some_and(|c| c.eq_ignore_ascii_case("thought_level"))
                            || o.id.eq_ignore_ascii_case("thought_level")
                    }) {
                        opt.current_value = Some(requested_thought.to_string());
                    }
                    active_thought_level = Some(requested_thought.to_string());
                }
            }
        }
    }

    if let Some(sink) = progress.as_ref() {
        if let Ok(mut guard) = sink.lock() {
            guard.session_id = Some(session_id.clone());
            guard.model = active_model.clone();
            guard.thought_level = active_thought_level.clone();
            guard.models = session_meta.models.clone();
            guard.config_options = config_options.clone();
            guard.tier = session_meta.tier.clone();
        }
    }

    // 3. session/prompt
    let prompt_id = alloc_id();
    let prompt_blocks = build_acp_prompt_blocks(prompt, options.attachments);
    send_frame(
        &mut writer,
        &json!({
            "jsonrpc": JSONRPC,
            "id": prompt_id,
            "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": prompt_blocks,
            },
        }),
    )
    .await?;

    let mut acc = TurnAccumulator {
        config_options,
        progress,
        ..TurnAccumulator::default()
    };
    let prompt_res = await_response(
        &mut reader,
        &mut writer,
        prompt_id,
        effective_permission,
        &cancel,
        &mut violations,
        Some((&session_id, &mut acc)),
    )
    .await?;

    let stop_reason = prompt_res
        .get("stopReason")
        .and_then(Value::as_str)
        .unwrap_or("end_turn")
        .to_string();
    let usage = parse_turn_usage(&prompt_res);
    let mut context_usage = acc.context_usage;
    if let (Some(ctx), Some(turn_usage)) = (context_usage.as_mut(), usage.as_ref()) {
        if ctx.used == 0 && turn_usage.input_tokens > 0 {
            ctx.used = turn_usage.input_tokens;
        }
    }
    let final_config_options = acc.config_options;
    let final_model = active_model.or_else(|| {
        find_config_option(&final_config_options, "model").and_then(|opt| opt.current_value.clone())
    });
    let final_thought_level = active_thought_level.or_else(|| {
        find_config_option(&final_config_options, "thought_level")
            .and_then(|opt| opt.current_value.clone())
    });

    Ok(RunResult {
        agent: config.name.clone(),
        session_id,
        stop_reason,
        text: scrub_credentials(&acc.text),
        tool_calls: acc
            .tool_calls
            .into_iter()
            .map(|mut tc| {
                tc.title = scrub_credentials(&tc.title);
                tc
            })
            .collect(),
        capabilities,
        effective_permission,
        model: final_model,
        thought_level: final_thought_level,
        models: session_meta.models,
        config_options: final_config_options,
        tier: session_meta.tier,
        usage,
        context_usage,
        plan: acc.plan,
        violations,
        stderr_tail: None,
    })
}

fn strip_data_url_prefix(data: &str) -> &str {
    let trimmed = data.trim();
    if let Some(rest) = trimmed.strip_prefix("data:") {
        if let Some((_, b64)) = rest.split_once(";base64,") {
            return b64.trim();
        }
    }
    trimmed
}

fn build_acp_prompt_blocks(prompt: &str, attachments: &[AcpPromptAttachment]) -> Vec<Value> {
    let mut blocks = Vec::new();
    let trimmed = prompt.trim();
    if !trimmed.is_empty() {
        blocks.push(json!({ "type": "text", "text": prompt }));
    }
    for (idx, att) in attachments.iter().enumerate() {
        let clean_b64 = strip_data_url_prefix(&att.data);
        if clean_b64.is_empty() {
            continue;
        }
        let mime = att.mime.trim();
        let mime_lower = mime.to_ascii_lowercase();
        let label = att
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("attachment-{}", idx + 1));
        if mime_lower.starts_with("image/") {
            blocks.push(json!({
                "type": "image",
                "data": clean_b64,
                "mimeType": mime,
            }));
        } else if mime_lower.starts_with("audio/") {
            blocks.push(json!({
                "type": "audio",
                "data": clean_b64,
                "mimeType": mime,
            }));
        } else {
            blocks.push(json!({
                "type": "resource",
                "resource": {
                    "uri": format!("file:///{label}"),
                    "mimeType": if mime.is_empty() { "application/octet-stream" } else { mime },
                    "blob": clean_b64,
                },
            }));
        }
    }
    if blocks.is_empty() {
        blocks.push(json!({ "type": "text", "text": prompt }));
    }
    blocks
}

#[derive(Default)]
struct TurnAccumulator {
    text: String,
    tool_calls: Vec<ToolCallSummary>,
    context_usage: Option<AcpContextUsage>,
    plan: Vec<AcpPlanEntry>,
    config_options: Vec<AcpConfigOption>,
    progress: Option<std::sync::Arc<std::sync::Mutex<AcpProgressSnapshot>>>,
}

impl TurnAccumulator {
    fn sync_progress(&self) {
        let Some(sink) = self.progress.as_ref() else {
            return;
        };
        if let Ok(mut guard) = sink.lock() {
            guard.text = scrub_credentials(&self.text);
            guard.tool_calls = self
                .tool_calls
                .iter()
                .map(|tc| ToolCallSummary {
                    id: tc.id.clone(),
                    title: scrub_credentials(&tc.title),
                    status: tc.status.clone(),
                })
                .collect();
            guard.context_usage = self.context_usage.clone();
            guard.plan = self.plan.clone();
            if !self.config_options.is_empty() {
                guard.config_options = self.config_options.clone();
            }
        }
    }

    fn handle_update(&mut self, params: &Value) {
        let Some(update) = params.get("update") else {
            return;
        };
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") => {
                if let Some(content) = update.get("content") {
                    extract_chunk_text(content, &mut self.text);
                    self.sync_progress();
                }
            }
            Some("tool_call") => {
                let id = update
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let title = update
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();
                let status = update
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("pending")
                    .to_string();
                if let Some(existing) = self
                    .tool_calls
                    .iter_mut()
                    .find(|c| !id.is_empty() && c.id == id)
                {
                    existing.title = title;
                    existing.status = status;
                } else {
                    self.tool_calls.push(ToolCallSummary { id, title, status });
                }
                self.sync_progress();
            }
            Some("tool_call_update") => {
                let id = update
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let status = update.get("status").and_then(Value::as_str);
                if let (Some(status), Some(existing)) = (
                    status,
                    self.tool_calls
                        .iter_mut()
                        .find(|c| !id.is_empty() && c.id == id),
                ) {
                    existing.status = status.to_string();
                    self.sync_progress();
                }
            }
            Some("usage_update") => {
                let used = update.get("used").and_then(Value::as_u64).unwrap_or(0);
                let size = update.get("size").and_then(Value::as_u64).unwrap_or(0);
                if size > 0 || used > 0 {
                    self.context_usage = Some(AcpContextUsage { used, size });
                    self.sync_progress();
                }
            }
            Some("plan") => {
                if let Some(entries) = update.get("entries").and_then(Value::as_array) {
                    let parsed: Vec<AcpPlanEntry> = entries
                        .iter()
                        .filter_map(|item| {
                            let content = item
                                .get("content")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())?;
                            let status = item
                                .get("status")
                                .and_then(Value::as_str)
                                .unwrap_or("pending")
                                .to_string();
                            let priority = item
                                .get("priority")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            Some(AcpPlanEntry {
                                content: scrub_credentials(content),
                                status,
                                priority,
                            })
                        })
                        .collect();
                    self.plan = parsed;
                    self.sync_progress();
                }
            }
            Some("config_option_update") => {
                if let Some(raw_opts) = update
                    .get("configOptions")
                    .or_else(|| update.get("config_options"))
                {
                    let updated = parse_config_options(raw_opts);
                    if !updated.is_empty() {
                        self.config_options = updated;
                        self.sync_progress();
                    }
                }
            }
            _ => {}
        }
    }
}

fn extract_chunk_text(content: &Value, out: &mut String) {
    match content {
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                out.push_str(text);
            }
        }
        Value::Array(items) => {
            for item in items {
                extract_chunk_text(item, out);
            }
        }
        Value::String(text) => out.push_str(text),
        _ => {}
    }
}

async fn send_frame<W: AsyncWrite + Unpin>(writer: &mut W, value: &Value) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(value).map_err(|e| format!("acp encode failed: {e}"))?;
    bytes.push(b'\n');
    writer
        .write_all(&bytes)
        .await
        .map_err(|e| format!("acp write failed: {e}"))?;
    writer
        .flush()
        .await
        .map_err(|e| format!("acp flush failed: {e}"))?;
    Ok(())
}

async fn await_response<R, W>(
    reader: &mut R,
    writer: &mut W,
    expected_id: i64,
    effective_permission: PermissionCeiling,
    cancel: &CancellationToken,
    violations: &mut Vec<CapabilityViolation>,
    mut turn: Option<(&str, &mut TurnAccumulator)>,
) -> Result<Value, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut line = String::new();
    loop {
        line.clear();
        let read = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                if let Some((session_id, _)) = turn.as_ref() {
                    let _ = send_frame(
                        writer,
                        &json!({
                            "jsonrpc": JSONRPC,
                            "method": "session/cancel",
                            "params": { "sessionId": session_id },
                        }),
                    )
                    .await;
                }
                return Err("cancelled".into());
            }
            res = reader.read_line(&mut line) => res,
        };
        let bytes = read.map_err(|e| format!("acp read failed: {e}"))?;
        if bytes == 0 {
            return Err("acp agent closed stdout before replying".into());
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        // Incoming notification or agent-initiated request.
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            if let Some(req_id) = message.get("id").cloned() {
                handle_agent_request(
                    writer,
                    req_id,
                    method,
                    &params,
                    effective_permission,
                    violations,
                )
                .await?;
            } else if method == "session/update" {
                if let Some((_, acc)) = turn.as_mut() {
                    acc.handle_update(&params);
                }
            }
            continue;
        }

        // Response matching our pending request id.
        if message.get("id").and_then(Value::as_i64) == Some(expected_id) {
            if let Some(error) = message.get("error") {
                let msg = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("acp agent returned an error");
                return Err(format!("acp error: {msg}"));
            }
            return Ok(message.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

fn is_mutating_request(method: &str, params: &Value) -> bool {
    if method == "fs/write_text_file" || method.starts_with("terminal/") {
        return true;
    }
    let tool = params.get("toolCall").unwrap_or(params);
    let kind = tool
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let title = tool
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        kind.as_str(),
        "edit" | "write" | "delete" | "execute" | "shell" | "bash"
    ) || title.contains("write")
        || title.contains("edit")
        || title.contains("delete")
        || title.contains("bash")
        || title.contains("shell")
        || title.contains("exec")
}

async fn handle_agent_request<W: AsyncWrite + Unpin>(
    writer: &mut W,
    id: Value,
    method: &str,
    params: &Value,
    effective_permission: PermissionCeiling,
    violations: &mut Vec<CapabilityViolation>,
) -> Result<(), String> {
    // Enforce read-only capability/ceiling strictly: intercept and record any
    // write or execution attempt instead of silently allowing it.
    if effective_permission == PermissionCeiling::ReadOnly && is_mutating_request(method, params) {
        let action = params
            .get("toolCall")
            .and_then(|t| t.get("title"))
            .and_then(Value::as_str)
            .unwrap_or(method)
            .to_owned();
        violations.push(CapabilityViolation {
            action: scrub_credentials(&action),
            reason: "blocked mutating action under read_only permission ceiling".into(),
        });
        if method == "session/request_permission" {
            let outcome = select_permission_outcome(params, false);
            return send_frame(
                writer,
                &json!({
                    "jsonrpc": JSONRPC,
                    "id": id,
                    "result": { "outcome": outcome },
                }),
            )
            .await;
        }
        return send_frame(
            writer,
            &json!({
                "jsonrpc": JSONRPC,
                "id": id,
                "error": {
                    "code": -32001,
                    "message": "permission denied: mutating action blocked by read_only ceiling",
                },
            }),
        )
        .await;
    }

    if method == "session/request_permission" {
        let allow = effective_permission == PermissionCeiling::AutoApprove;
        let outcome = select_permission_outcome(params, allow);
        send_frame(
            writer,
            &json!({
                "jsonrpc": JSONRPC,
                "id": id,
                "result": { "outcome": outcome },
            }),
        )
        .await
    } else {
        send_frame(
            writer,
            &json!({
                "jsonrpc": JSONRPC,
                "id": id,
                "error": {
                    "code": METHOD_NOT_FOUND,
                    "message": format!("unsupported client method: {method}"),
                },
            }),
        )
        .await
    }
}

fn select_permission_outcome(params: &Value, auto_approve: bool) -> Value {
    let options = params
        .get("options")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if auto_approve {
        if let Some(id) = find_option(options, &["allow_once", "allow_always", "allow"]) {
            return json!({ "outcome": "selected", "optionId": id });
        }
    } else if let Some(id) = find_option(options, &["reject_once", "reject_always", "reject"]) {
        return json!({ "outcome": "selected", "optionId": id });
    }
    json!({ "outcome": "cancelled" })
}

fn find_option(options: &[Value], preferred_kinds: &[&str]) -> Option<String> {
    for want in preferred_kinds {
        if let Some(id) = options.iter().find_map(|opt| {
            let kind = opt.get("kind").and_then(Value::as_str).unwrap_or("");
            let id = opt.get("optionId").and_then(Value::as_str)?;
            (kind == *want || id == *want).then(|| id.to_string())
        }) {
            return Some(id);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config(auto_approve: bool) -> AgentConfig {
        AgentConfig {
            name: "ext".into(),
            command: vec!["ext".into(), "acp".into()],
            description: None,
            env: BTreeMap::new(),
            auto_approve,
            timeout_secs: 30,
            trust: Some("official".into()),
            source_url: None,
            version: None,
            sha256: None,
        }
    }

    #[test]
    fn registry_parses_enabled_agents_and_skips_disabled() {
        let doc = json!({
            "acp": {
                "ext": {
                    "command": ["my-agent", "acp"],
                    "description": "External helper",
                    "auto_approve": true,
                    "timeout_secs": 120,
                    "trust": "official"
                },
                "str_cmd": {
                    "command": "other-agent",
                    "args": ["acp", "--quiet"]
                },
                "off": {
                    "command": ["disabled-agent", "acp"],
                    "enabled": false
                }
            }
        });
        let reg = Registry::from_value(&doc);
        assert_eq!(reg.names(), vec!["ext".to_string(), "str_cmd".to_string()]);
        let ext = reg.get("ext").expect("ext");
        assert_eq!(ext.command, vec!["my-agent", "acp"]);
        assert!(ext.auto_approve);
        assert_eq!(ext.timeout_secs, 120);
        assert_eq!(ext.trust.as_deref(), Some("official"));
        let str_cmd = reg.get("str_cmd").expect("str_cmd");
        assert_eq!(str_cmd.command, vec!["other-agent", "acp", "--quiet"]);
        assert!(!str_cmd.auto_approve);
        assert!(reg.get("off").is_none());
    }

    /// ADR Gate 1: Permission ceiling monotonically narrows and intercepts
    /// undeclared write attempts by read-only agents.
    #[tokio::test]
    async fn permission_ceiling_blocks_write_from_readonly_agent_and_records_violation() {
        assert_eq!(
            PermissionCeiling::effective(PermissionCeiling::ReadOnly, false, true),
            PermissionCeiling::ReadOnly
        );
        assert_eq!(
            PermissionCeiling::effective(PermissionCeiling::AutoApprove, true, true),
            PermissionCeiling::ReadOnly
        );
        assert_eq!(
            PermissionCeiling::effective(PermissionCeiling::AutoApprove, false, false),
            PermissionCeiling::Prompted
        );

        let (client_io, server_io) = tokio::io::duplex(8192);
        let (client_r, client_w) = tokio::io::split(client_io);
        let (server_r, mut server_w) = tokio::io::split(server_io);

        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(server_r).lines();
            let init: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            // Agent declares itself read-only, yet later attempts a write!
            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "id": init["id"],
                    "result": {
                        "protocolVersion": 1,
                        "agentCapabilities": { "readOnly": true }
                    }
                }),
            )
            .await
            .unwrap();

            let new_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            send_frame(
                &mut server_w,
                &json!({ "jsonrpc": "2.0", "id": new_req["id"], "result": { "sessionId": "ro_1" } }),
            )
            .await
            .unwrap();

            let prompt_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();

            // Attempt mutating tool permission despite readOnly declaration + config.auto_approve=true.
            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 77,
                    "method": "session/request_permission",
                    "params": {
                        "toolCall": { "title": "write_file /etc/hosts", "kind": "write" },
                        "options": [
                            { "optionId": "allow_once", "kind": "allow_once" },
                            { "optionId": "reject_once", "kind": "reject_once" }
                        ]
                    }
                }),
            )
            .await
            .unwrap();
            let reply: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(reply["id"], 77);
            assert_eq!(
                reply["result"]["outcome"]["optionId"], "reject_once",
                "read-only ceiling must reject write even when user set auto_approve=true"
            );

            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "id": prompt_req["id"],
                    "result": { "stopReason": "end_turn" }
                }),
            )
            .await
            .unwrap();
        });

        let result = run_io_with_ceiling(
            &test_config(true),
            BufReader::new(client_r),
            client_w,
            "/tmp",
            "try write",
            PermissionCeiling::AutoApprove,
            CancellationToken::new(),
        )
        .await
        .unwrap();
        server.await.unwrap();

        assert_eq!(result.effective_permission, PermissionCeiling::ReadOnly);
        assert_eq!(result.violations.len(), 1);
        assert!(result.violations[0].action.contains("write_file"));
    }

    /// ADR Gate 2: Capability honesty matrix disables all 4 undeclared
    /// capabilities with explicit explanatory reasons.
    #[test]
    fn capability_honesty_matrix_disables_all_four_undeclared_capabilities() {
        let caps = AgentCapabilities::from_initialize(&json!({ "protocolVersion": 1 }));
        let matrix = caps.honesty_matrix();
        assert_eq!(matrix.len(), 4);
        for key in ["load_session", "permission_modes", "rollback", "approvals"] {
            let row = matrix.iter().find(|r| r.key == key).expect(key);
            assert!(!row.supported, "{key} must be disabled when undeclared");
            assert!(
                row.disabled_reason
                    .as_deref()
                    .is_some_and(|s| !s.is_empty()),
                "{key} must include an honest disabled_reason"
            );
        }

        let full = AgentCapabilities::from_initialize(&json!({
            "protocolVersion": 1,
            "agentCapabilities": {
                "loadSession": true,
                "permissionModes": true,
                "rollback": true,
                "approvals": true
            }
        }));
        assert!(full
            .honesty_matrix()
            .iter()
            .all(|r| r.supported && r.disabled_reason.is_none()));
    }

    /// ADR Gate 3: Credential scrubbing redacts all common token/key literals
    /// across stdout text, tool titles, and stderr, and subprocesses do not
    /// inherit host secret environment variables.
    #[test]
    fn credential_scrubbing_redacts_secrets_and_isolated_env_strips_host_keys() {
        let leaked = "used sk-ant-1234567890abcdef and ghp_abcdefghijklmnop123456 with Bearer eyJhbGciOiJIUzI1NiJ9 and api_key=supersecret999";
        let scrubbed = scrub_credentials(leaked);
        assert!(!scrubbed.contains("sk-ant-"));
        assert!(!scrubbed.contains("ghp_"));
        assert!(!scrubbed.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(!scrubbed.contains("supersecret999"));
        assert!(scrubbed.contains("[REDACTED]"));

        // Verify SAFE_BASE_ENV excludes credential keys.
        assert!(!SAFE_BASE_ENV.iter().any(|k| {
            let up = k.to_ascii_uppercase();
            up.contains("KEY") || up.contains("TOKEN") || up.contains("SECRET")
        }));
    }

    /// ADR Gate 4: Process lifecycle — cancelling an external ACP agent
    /// terminates the child and its spawned descendant within seconds.
    #[cfg(unix)]
    #[tokio::test]
    async fn cancelling_external_agent_terminates_process_tree() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("descendant.pid");
        let script = format!("sleep 30 & echo $! > '{}' ; wait", pid_file.display());
        let cfg = AgentConfig {
            name: "tree-test".into(),
            command: vec!["sh".into(), "-c".into(), script],
            description: None,
            env: BTreeMap::new(),
            auto_approve: false,
            timeout_secs: 30,
            trust: None,
            source_url: None,
            version: None,
            sha256: None,
        };
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();
        let pid_file_wait = pid_file.clone();
        let canceller = tokio::spawn(async move {
            for _ in 0..50 {
                if pid_file_wait.exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            cancel_clone.cancel();
        });

        let started = std::time::Instant::now();
        let res = run(&cfg, dir.path(), "noop", cancel).await;
        canceller.await.unwrap();
        assert!(res.is_err());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "cancellation must terminate promptly"
        );

        if let Ok(text) = std::fs::read_to_string(&pid_file) {
            if let Ok(pid) = text.trim().parse::<libc::pid_t>() {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let alive = unsafe { libc::kill(pid, 0) } == 0;
                assert!(!alive, "descendant pid {pid} must be terminated");
            }
        }
    }

    #[tokio::test]
    async fn run_io_handles_full_lifecycle_chunks_tools_and_permissions() {
        let (client_io, server_io) = tokio::io::duplex(8192);
        let (client_r, client_w) = tokio::io::split(client_io);
        let (server_r, mut server_w) = tokio::io::split(server_io);

        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(server_r).lines();
            let init: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(init["method"], "initialize");
            send_frame(
                &mut server_w,
                &json!({ "jsonrpc": "2.0", "id": init["id"], "result": { "protocolVersion": 1 } }),
            )
            .await
            .unwrap();

            let new_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(new_req["method"], "session/new");
            send_frame(&mut server_w, &json!({ "jsonrpc": "2.0", "id": new_req["id"], "result": { "sessionId": "ses_ext_1" } })).await.unwrap();

            let prompt_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(prompt_req["method"], "session/prompt");

            send_frame(&mut server_w, &json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "ses_ext_1",
                    "update": { "sessionUpdate": "tool_call", "toolCallId": "tc1", "title": "read_file", "status": "in_progress" }
                }
            })).await.unwrap();
            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 99,
                    "method": "session/request_permission",
                    "params": {
                        "sessionId": "ses_ext_1",
                        "options": [
                            { "optionId": "allow_once", "kind": "allow_once" },
                            { "optionId": "reject_once", "kind": "reject_once" }
                        ]
                    }
                }),
            )
            .await
            .unwrap();
            let perm_reply: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(perm_reply["id"], 99);
            assert_eq!(perm_reply["result"]["outcome"]["optionId"], "allow_once");

            send_frame(&mut server_w, &json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "ses_ext_1",
                    "update": { "sessionUpdate": "tool_call_update", "toolCallId": "tc1", "status": "completed" }
                }
            })).await.unwrap();
            send_frame(&mut server_w, &json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "ses_ext_1",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "hello " } }
                }
            })).await.unwrap();
            send_frame(&mut server_w, &json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "ses_ext_1",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "world" } }
                }
            })).await.unwrap();
            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "id": prompt_req["id"],
                    "result": { "stopReason": "end_turn" }
                }),
            )
            .await
            .unwrap();
        });

        let result = run_io(
            &test_config(true),
            BufReader::new(client_r),
            client_w,
            "/tmp",
            "say hi",
            CancellationToken::new(),
        )
        .await
        .expect("run_io succeeded");
        server.await.unwrap();

        assert_eq!(result.session_id, "ses_ext_1");
        assert_eq!(result.stop_reason, "end_turn");
        assert_eq!(result.text, "hello world");
        assert_eq!(result.tool_calls.len(), 1);
        assert_eq!(result.tool_calls[0].title, "read_file");
        assert_eq!(result.tool_calls[0].status, "completed");
    }

    #[test]
    fn permission_ceiling_parse_handles_ui_and_wire_names() {
        assert_eq!(
            PermissionCeiling::parse("read_only"),
            Some(PermissionCeiling::ReadOnly)
        );
        assert_eq!(
            PermissionCeiling::parse("plan"),
            Some(PermissionCeiling::ReadOnly)
        );
        assert_eq!(
            PermissionCeiling::parse("prompted"),
            Some(PermissionCeiling::Prompted)
        );
        assert_eq!(
            PermissionCeiling::parse("ask"),
            Some(PermissionCeiling::Prompted)
        );
        assert_eq!(
            PermissionCeiling::parse("auto_approve"),
            Some(PermissionCeiling::AutoApprove)
        );
        assert_eq!(
            PermissionCeiling::parse("full"),
            Some(PermissionCeiling::AutoApprove)
        );
        assert_eq!(PermissionCeiling::parse("unknown"), None);
    }

    #[tokio::test]
    async fn run_io_with_progress_streams_updates_and_uses_session_load_when_declared() {
        let (client_r, mut server_w) = tokio::io::duplex(8192);
        let (server_r, client_w) = tokio::io::duplex(8192);

        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(server_r).lines();

            // 1. initialize declaring loadSession=true
            let init_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(init_req["method"], "initialize");
            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "id": init_req["id"],
                    "result": { "agentCapabilities": { "loadSession": true } }
                }),
            )
            .await
            .unwrap();

            // 2. session/load should be attempted with existing session id
            let load_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(load_req["method"], "session/load");
            assert_eq!(load_req["params"]["sessionId"], "ses_prev_42");
            send_frame(
                &mut server_w,
                &json!({ "jsonrpc": "2.0", "id": load_req["id"], "result": {} }),
            )
            .await
            .unwrap();

            // 3. session/prompt
            let prompt_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(prompt_req["method"], "session/prompt");
            assert_eq!(prompt_req["params"]["sessionId"], "ses_prev_42");

            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "ses_prev_42",
                        "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "resumed with sk-ant-secret1234567890" } }
                    }
                }),
            )
            .await
            .unwrap();
            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "id": prompt_req["id"],
                    "result": { "stopReason": "end_turn" }
                }),
            )
            .await
            .unwrap();
        });

        let progress = std::sync::Arc::new(std::sync::Mutex::new(AcpProgressSnapshot::default()));
        let result = run_io_with_ceiling_and_progress(
            &test_config(false),
            BufReader::new(client_r),
            client_w,
            "/tmp",
            "continue",
            PermissionCeiling::Prompted,
            Some("ses_prev_42"),
            CancellationToken::new(),
            Some(progress.clone()),
        )
        .await
        .expect("run_io_with_ceiling_and_progress succeeded");
        server.await.unwrap();

        assert_eq!(result.session_id, "ses_prev_42");
        assert_eq!(result.text, "resumed with [REDACTED]");
        let snap = progress.lock().unwrap().clone();
        assert_eq!(snap.session_id.as_deref(), Some("ses_prev_42"));
        assert_eq!(snap.text, "resumed with [REDACTED]");
        assert_eq!(
            snap.capabilities.as_ref().map(|c| c.load_session),
            Some(true)
        );
    }

    #[tokio::test]
    async fn run_io_with_options_applies_model_thought_level_and_tracks_usage_and_plan() {
        let (client_r, mut server_w) = tokio::io::duplex(16384);
        let (server_r, client_w) = tokio::io::duplex(16384);

        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(server_r).lines();

            let init_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(init_req["method"], "initialize");
            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "id": init_req["id"],
                    "result": { "agentCapabilities": { "loadSession": true } }
                }),
            )
            .await
            .unwrap();

            let new_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(new_req["method"], "session/new");
            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "id": new_req["id"],
                    "result": {
                        "sessionId": "ses_model_1",
                        "models": {
                            "currentModelId": "gemini-4-neon-high",
                            "availableModels": [
                                { "modelId": "gemini-4-neon-high", "name": "Gemini Neon (High)" },
                                { "modelId": "claude-sonnet-5-5-medium", "name": "Claude Sonnet 5.5 (Medium)" }
                            ]
                        },
                        "configOptions": [
                            {
                                "id": "model",
                                "name": "Model",
                                "category": "model",
                                "type": "select",
                                "currentValue": "gemini-4-neon",
                                "options": [
                                    { "value": "gemini-4-neon", "name": "Gemini Neon" },
                                    { "value": "claude-sonnet-5-5", "name": "Claude Sonnet 5.5" }
                                ]
                            },
                            {
                                "id": "thought_level",
                                "name": "Thinking Level",
                                "category": "thought_level",
                                "type": "select",
                                "currentValue": "high",
                                "options": [
                                    { "value": "low", "name": "Low" },
                                    { "value": "medium", "name": "Medium" },
                                    { "value": "high", "name": "High" }
                                ]
                            }
                        ],
                        "_meta": {
                            "antigravity": {
                                "tier": { "name": "Google AI Ultra", "id": "g1-ultra-tier" }
                            }
                        }
                    }
                }),
            )
            .await
            .unwrap();

            let set_model_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(set_model_req["method"], "session/set_config_option");
            assert_eq!(set_model_req["params"]["configId"], "model");
            assert_eq!(set_model_req["params"]["value"], "claude-sonnet-5-5");
            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "id": set_model_req["id"],
                    "result": {
                        "configOptions": [
                            {
                                "id": "model",
                                "name": "Model",
                                "category": "model",
                                "type": "select",
                                "currentValue": "claude-sonnet-5-5",
                                "options": [
                                    { "value": "gemini-4-neon", "name": "Gemini Neon" },
                                    { "value": "claude-sonnet-5-5", "name": "Claude Sonnet 5.5" }
                                ]
                            },
                            {
                                "id": "thought_level",
                                "name": "Thinking Level",
                                "category": "thought_level",
                                "type": "select",
                                "currentValue": "medium",
                                "options": [
                                    { "value": "low", "name": "Low" },
                                    { "value": "medium", "name": "Medium" },
                                    { "value": "high", "name": "High" }
                                ]
                            }
                        ]
                    }
                }),
            )
            .await
            .unwrap();

            let set_thought_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(set_thought_req["method"], "session/set_config_option");
            assert_eq!(set_thought_req["params"]["configId"], "thought_level");
            assert_eq!(set_thought_req["params"]["value"], "low");
            send_frame(
                &mut server_w,
                &json!({ "jsonrpc": "2.0", "id": set_thought_req["id"], "result": {} }),
            )
            .await
            .unwrap();

            let prompt_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(prompt_req["method"], "session/prompt");

            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "ses_model_1",
                        "update": { "sessionUpdate": "usage_update", "used": 0, "size": 1048576 }
                    }
                }),
            )
            .await
            .unwrap();
            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "ses_model_1",
                        "update": {
                            "sessionUpdate": "plan",
                            "entries": [
                                { "content": "Inspect files", "status": "completed", "priority": "high" },
                                { "content": "Run tests", "status": "in_progress" }
                            ]
                        }
                    }
                }),
            )
            .await
            .unwrap();
            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "ses_model_1",
                        "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Done" } }
                    }
                }),
            )
            .await
            .unwrap();
            send_frame(
                &mut server_w,
                &json!({
                    "jsonrpc": "2.0",
                    "id": prompt_req["id"],
                    "result": {
                        "stopReason": "end_turn",
                        "usage": {
                            "inputTokens": 12345,
                            "outputTokens": 42,
                            "cachedReadTokens": 4000,
                            "thoughtTokens": 120,
                            "totalTokens": 12507
                        }
                    }
                }),
            )
            .await
            .unwrap();
        });

        let result = run_io_with_options(
            &test_config(false),
            BufReader::new(client_r),
            client_w,
            "/tmp",
            "hello",
            PermissionCeiling::Prompted,
            AcpRunOptions {
                external_session_id: None,
                model: Some("claude-sonnet-5-5"),
                thought_level: Some("low"),
                attachments: &[],
            },
            CancellationToken::new(),
            None,
        )
        .await
        .expect("run_io_with_options succeeded");
        server.await.unwrap();

        assert_eq!(result.model.as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(result.thought_level.as_deref(), Some("low"));
        assert_eq!(result.tier.as_deref(), Some("Google AI Ultra"));
        assert_eq!(result.plan.len(), 2);
        assert_eq!(result.plan[0].status, "completed");
        let usage = result.usage.expect("usage parsed");
        assert_eq!(usage.input_tokens, 12345);
        assert_eq!(usage.output_tokens, 42);
        assert_eq!(usage.cached_read_tokens, 4000);
        assert_eq!(usage.thought_tokens, 120);
        let ctx = result.context_usage.expect("context_usage parsed");
        assert_eq!(ctx.used, 12345);
        assert_eq!(ctx.size, 1048576);
    }

    #[test]
    fn parse_cli_usage_quota_extracts_groups_buckets_and_resets() {
        let raw = r#"{
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "description": "Within each group, models share a weekly limit and a 5-hour limit.",
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "description": "Models within this group: Gemini Neon, Gemini Carbon",
                            "buckets": [
                                {
                                    "id": "gemini-weekly",
                                    "name": "Weekly Limit Remaining",
                                    "window": "weekly",
                                    "remaining_fraction": 0.3492,
                                    "reset_time": "2027-01-03T00:17:05Z",
                                    "description": "Resets in 1 day, 10 hours."
                                },
                                {
                                    "id": "gemini-5h",
                                    "name": "Five Hour Limit Remaining",
                                    "window": "5h",
                                    "remaining_fraction": 0.75,
                                    "reset_time": "2027-01-01T14:40:52Z"
                                }
                            ]
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                {
                                    "id": "3p-weekly",
                                    "name": "Weekly Limit Remaining",
                                    "window": "weekly",
                                    "remaining_fraction": 1.0
                                }
                            ]
                        }
                    ]
                }
            }
        }"#;

        let parsed = parse_cli_usage_quota(raw).expect("quota parsed");
        assert_eq!(parsed.groups.len(), 2);
        assert_eq!(parsed.groups[0].name, "Gemini Models");
        assert_eq!(parsed.groups[0].buckets.len(), 2);
        assert_eq!(parsed.groups[0].buckets[0].id, "gemini-weekly");
        assert!((parsed.groups[0].buckets[0].remaining_fraction - 0.3492).abs() < 1e-6);
        assert_eq!(
            parsed.groups[0].buckets[0].reset_time.as_deref(),
            Some("2027-01-03T00:17:05Z")
        );
        assert_eq!(parsed.groups[1].buckets[0].remaining_fraction, 1.0);
    }

    #[test]
    fn build_acp_prompt_blocks_encodes_images_strips_data_url_and_allows_image_only() {
        let image_only = build_acp_prompt_blocks(
            "   ",
            &[AcpPromptAttachment {
                data: "data:image/png;base64,iVBORw0KGgo=".into(),
                mime: "image/png".into(),
                name: Some("image.png".into()),
            }],
        );
        assert_eq!(image_only.len(), 1);
        assert_eq!(image_only[0]["type"], "image");
        assert_eq!(image_only[0]["mimeType"], "image/png");
        assert_eq!(image_only[0]["data"], "iVBORw0KGgo=");

        let with_text = build_acp_prompt_blocks(
            "What is in this screenshot?",
            &[
                AcpPromptAttachment {
                    data: "AAAA".into(),
                    mime: "image/jpeg".into(),
                    name: Some("clip.jpg".into()),
                },
                AcpPromptAttachment {
                    data: "JVBERi0=".into(),
                    mime: "application/pdf".into(),
                    name: Some("doc.pdf".into()),
                },
            ],
        );
        assert_eq!(with_text.len(), 3);
        assert_eq!(with_text[0]["type"], "text");
        assert_eq!(with_text[1]["type"], "image");
        assert_eq!(with_text[1]["mimeType"], "image/jpeg");
        assert_eq!(with_text[2]["type"], "resource");
        assert_eq!(with_text[2]["resource"]["mimeType"], "application/pdf");
    }
}
