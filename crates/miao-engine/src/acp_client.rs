//! ACP (Agent Client Protocol) client over newline-delimited JSON-RPC 2.0.
//!
//! Connects `miao` to external ACP-speaking agent binaries configured under the
//! `"acp"` section of `miao.json` / `miao.jsonc`, delegating a self-contained
//! prompt turn over stdio while keeping `miao`'s own Session core untouched.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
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

/// One configured external ACP agent entry from `"acp"` in `miao.jsonc`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentConfig {
    pub name: String,
    pub command: Vec<String>,
    pub description: Option<String>,
    pub env: BTreeMap<String, String>,
    pub auto_approve: bool,
    pub timeout_secs: u64,
}

/// Summary of a tool call reported by the external ACP agent during a turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallSummary {
    pub id: String,
    pub title: String,
    pub status: String,
}

/// Result of one delegated ACP prompt turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunResult {
    pub agent: String,
    pub session_id: String,
    pub stop_reason: String,
    pub text: String,
    pub tool_calls: Vec<ToolCallSummary>,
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
            let description = obj
                .get("description")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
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

/// Spawn the configured ACP agent binary in `cwd`, execute one prompt turn,
/// and return the accumulated text and tool-call summary.
pub async fn run_once(config: &AgentConfig, cwd: &Path, prompt: &str) -> Result<RunResult, String> {
    run(config, cwd, prompt, CancellationToken::new()).await
}

/// Spawn the configured ACP agent binary in `cwd`, execute one prompt turn,
/// and return the accumulated text and tool-call summary.
pub async fn run(
    config: &AgentConfig,
    cwd: &Path,
    prompt: &str,
    cancel: CancellationToken,
) -> Result<RunResult, String> {
    let Some((program, args)) = config.command.split_first() else {
        return Err(format!("acp agent '{}' has an empty command", config.name));
    };
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .envs(&config.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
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
        String::from_utf8_lossy(&buf).trim().to_string()
    });

    let cwd_str = cwd.to_string_lossy().to_string();
    let result = tokio::time::timeout(
        Duration::from_secs(config.timeout_secs),
        run_io(
            config,
            BufReader::new(stdout),
            stdin,
            &cwd_str,
            prompt,
            cancel,
        ),
    )
    .await;

    let _ = child.kill().await;
    let _ = child.wait().await;
    let stderr_tail = stderr_task.await.ok().filter(|text| !text.is_empty());

    match result {
        Ok(Ok(mut out)) => {
            out.stderr_tail = stderr_tail;
            Ok(out)
        }
        Ok(Err(error)) => match stderr_tail {
            Some(tail) => Err(format!("{error} (stderr: {tail})")),
            None => Err(error),
        },
        Err(_) => Err(format!(
            "acp agent '{}' timed out after {}s",
            config.name, config.timeout_secs
        )),
    }
}

/// Speak one complete ACP turn (`initialize` -> `session/new` -> `session/prompt`)
/// over arbitrary async reader/writer streams.
pub async fn run_io<R, W>(
    config: &AgentConfig,
    mut reader: R,
    mut writer: W,
    cwd: &str,
    prompt: &str,
    cancel: CancellationToken,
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
    let _init_res =
        await_response(&mut reader, &mut writer, init_id, config, &cancel, None).await?;

    // 2. session/new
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
    let new_res = await_response(&mut reader, &mut writer, new_id, config, &cancel, None).await?;
    let session_id = new_res
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| "acp session/new reply missing sessionId".to_string())?
        .to_string();

    // 3. session/prompt
    let prompt_id = alloc_id();
    send_frame(
        &mut writer,
        &json!({
            "jsonrpc": JSONRPC,
            "id": prompt_id,
            "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{ "type": "text", "text": prompt }],
            },
        }),
    )
    .await?;

    let mut acc = TurnAccumulator::default();
    let prompt_res = await_response(
        &mut reader,
        &mut writer,
        prompt_id,
        config,
        &cancel,
        Some((&session_id, &mut acc)),
    )
    .await?;

    let stop_reason = prompt_res
        .get("stopReason")
        .and_then(Value::as_str)
        .unwrap_or("end_turn")
        .to_string();

    Ok(RunResult {
        agent: config.name.clone(),
        session_id,
        stop_reason,
        text: acc.text,
        tool_calls: acc.tool_calls,
        stderr_tail: None,
    })
}

#[derive(Default)]
struct TurnAccumulator {
    text: String,
    tool_calls: Vec<ToolCallSummary>,
}

impl TurnAccumulator {
    fn handle_update(&mut self, params: &Value) {
        let Some(update) = params.get("update") else {
            return;
        };
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") => {
                if let Some(content) = update.get("content") {
                    extract_chunk_text(content, &mut self.text);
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
    config: &AgentConfig,
    cancel: &CancellationToken,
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
                handle_agent_request(writer, req_id, method, &params, config).await?;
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

async fn handle_agent_request<W: AsyncWrite + Unpin>(
    writer: &mut W,
    id: Value,
    method: &str,
    params: &Value,
    config: &AgentConfig,
) -> Result<(), String> {
    if method == "session/request_permission" {
        let outcome = select_permission_outcome(params, config.auto_approve);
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

    #[test]
    fn registry_parses_enabled_agents_and_skips_disabled() {
        let doc = json!({
            "acp": {
                "ext": {
                    "command": ["my-agent", "acp"],
                    "description": "External helper",
                    "auto_approve": true,
                    "timeout_secs": 120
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
        let str_cmd = reg.get("str_cmd").expect("str_cmd");
        assert_eq!(str_cmd.command, vec!["other-agent", "acp", "--quiet"]);
        assert!(!str_cmd.auto_approve);
        assert!(reg.get("off").is_none());
    }

    #[tokio::test]
    async fn run_io_handles_full_lifecycle_chunks_tools_and_permissions() {
        let (client_io, server_io) = tokio::io::duplex(8192);
        let (client_r, client_w) = tokio::io::split(client_io);
        let (server_r, mut server_w) = tokio::io::split(server_io);

        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(server_r).lines();
            // 1. initialize
            let init: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(init["method"], "initialize");
            send_frame(
                &mut server_w,
                &json!({ "jsonrpc": "2.0", "id": init["id"], "result": { "protocolVersion": 1 } }),
            )
            .await
            .unwrap();

            // 2. session/new
            let new_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(new_req["method"], "session/new");
            send_frame(&mut server_w, &json!({ "jsonrpc": "2.0", "id": new_req["id"], "result": { "sessionId": "ses_ext_1" } })).await.unwrap();

            // 3. session/prompt
            let prompt_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(prompt_req["method"], "session/prompt");

            // Emit tool_call + request_permission + tool_call_update + agent_message_chunk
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

        let config = AgentConfig {
            name: "ext".into(),
            command: vec!["ext".into(), "acp".into()],
            description: None,
            env: BTreeMap::new(),
            auto_approve: true,
            timeout_secs: 30,
        };
        let result = run_io(
            &config,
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
}
