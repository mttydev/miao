use crate::{
    credential::{Credential, Kind, Source},
    protocol::{Message, ModelRequest},
    provider::{
        read_stream, request_with_retry, Frame, Parser, Provider, ProviderError, Reply, REFUSAL,
    },
};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::{collections::HashMap, time::Duration};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthStyle {
    #[default]
    Bearer,
    /// Microsoft Azure Front Door style: the secret travels in an `api-key`
    /// header, never an Authorization bearer.
    ApiKey,
    Copilot,
}

#[derive(Clone)]
pub struct OpenAIChat {
    client: reqwest::Client,
    endpoint: String,
    source: Source,
    model: String,
    request_options: crate::request_options::Options,
    input_modalities: Vec<String>,
    auth_style: AuthStyle,
    query: Option<String>,
    extra_headers: std::collections::BTreeMap<String, String>,
}

impl OpenAIChat {
    pub fn new(endpoint: String, key: String, model: String) -> Result<Self, reqwest::Error> {
        Self::with_source(endpoint, Source::Static(Credential::key(key)), model)
    }
    pub fn with_source(
        endpoint: String,
        source: Source,
        model: String,
    ) -> Result<Self, reqwest::Error> {
        Self::with_auth(
            endpoint,
            source,
            model,
            AuthStyle::default(),
            Default::default(),
            None,
        )
    }

    /// Azure OpenAI authenticates with an `api-key` header against a
    /// deployment-scoped endpoint and pins the service version by query.
    pub fn with_azure(
        endpoint: String,
        source: Source,
        model: String,
        api_version: &str,
    ) -> Result<Self, reqwest::Error> {
        Self::with_auth(
            endpoint,
            source,
            model,
            AuthStyle::ApiKey,
            Default::default(),
            Some(format!("api-version={}", api_version)),
        )
    }

    /// Declarative constructor for gateway/provider manifests: auth style,
    /// extra trusted headers, and literal query parameters.
    pub fn with_auth(
        endpoint: String,
        source: Source,
        model: String,
        auth_style: AuthStyle,
        extra_headers: std::collections::BTreeMap<String, String>,
        query: Option<String>,
    ) -> Result<Self, reqwest::Error> {
        Ok(Self {
            client: crate::provider::http_client_builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(30))
                .build()?,
            endpoint,
            source,
            model,
            request_options: Default::default(),
            input_modalities: vec![],
            auth_style,
            query,
            extra_headers,
        })
    }
}

#[async_trait]
impl Provider for OpenAIChat {
    fn with_route_auth(
        &self,
        auth: &crate::model_routes::Auth,
    ) -> Result<std::sync::Arc<dyn Provider>, ProviderError> {
        auth.validate()?;
        let mut selected = self.clone();
        selected.auth_style = match auth.style.as_deref() {
            None => selected.auth_style,
            Some("bearer") => AuthStyle::Bearer,
            Some("api-key") => AuthStyle::ApiKey,
            Some("copilot") => AuthStyle::Copilot,
            _ => {
                return Err(ProviderError::Stream(
                    "unsupported Chat route auth style".into(),
                ))
            }
        };
        if let Some(query) = auth.query_string()? {
            selected.query = Some(query);
        }
        auth.apply_headers(&mut selected.extra_headers);
        Ok(std::sync::Arc::new(selected))
    }
    fn with_input_modalities(
        &self,
        input: Vec<String>,
    ) -> Result<std::sync::Arc<dyn Provider>, ProviderError> {
        crate::media::validate_modalities(&input)?;
        let mut selected = self.clone();
        selected.input_modalities = input;
        Ok(std::sync::Arc::new(selected))
    }
    fn with_request_options(
        &self,
        mut options: crate::request_options::Options,
    ) -> Result<std::sync::Arc<dyn Provider>, ProviderError> {
        options.validate()?;
        let mut selected = self.clone();
        for (name, value) in std::mem::take(&mut options.headers) {
            selected
                .extra_headers
                .retain(|key, _| !key.eq_ignore_ascii_case(&name));
            selected.extra_headers.insert(name, value);
        }
        selected.request_options = self.request_options.merged(&options)?;
        Ok(std::sync::Arc::new(selected))
    }
    fn for_model(&self, model: &str) -> Option<std::sync::Arc<dyn Provider>> {
        if !crate::provider::valid_model(model) {
            return None;
        }
        let mut selected = self.clone();
        selected.model = model.to_owned();
        Some(std::sync::Arc::new(selected))
    }
    fn identity(&self) -> Option<crate::provider::Identity> {
        Some(crate::provider::Identity {
            protocol: "openai-chat".into(),
            model: self.model.clone(),
        })
    }
    fn protected_resources(&self) -> Vec<std::path::PathBuf> {
        self.source
            .path()
            .map(|path| vec![path.to_owned()])
            .unwrap_or_default()
    }
    async fn stream(
        &self,
        request: ModelRequest,
        progress: mpsc::Sender<Value>,
        cancel: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        self.stream_mode(request, progress, cancel, false).await
    }
    fn supports_tool_free_stream(&self) -> bool {
        true
    }
    async fn stream_without_tools(
        &self,
        request: ModelRequest,
        progress: mpsc::Sender<Value>,
        cancel: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        self.stream_mode(request, progress, cancel, true).await
    }
}
impl OpenAIChat {
    async fn stream_mode(
        &self,
        request: ModelRequest,
        progress: mpsc::Sender<Value>,
        cancel: CancellationToken,
        without_tools: bool,
    ) -> Result<Reply, ProviderError> {
        let request = crate::media::normalize(request, "openai-chat", &self.input_modalities)?;
        let copilot =
            matches!(self.auth_style, AuthStyle::Copilot).then(|| crate::copilot::turn(&request));
        let credential = self.source.load().await?;
        // Chat-compatible OAuth bridges use the same bearer header as API
        // keys. Only api-key authentication requires a key credential.
        if credential.kind() != Kind::Key && matches!(self.auth_style, AuthStyle::ApiKey) {
            return Err(ProviderError::AuthProfile);
        }
        let mut messages = messages(&request.messages, requires_reasoning_passback(&self.model))?;
        if !request.system.is_empty() {
            messages.insert(0, json!({"role":"system","content":request.system}));
        }
        let tools:Vec<Value>=request.tools.iter().map(|tool|json!({"type":"function","function":{"name":tool.name,"description":tool.description,"parameters":tool.input_schema}})).collect();
        let mut body = json!({"model":self.model,"messages":messages,"tools":tools,"stream":true,"stream_options":{"include_usage":true},"n":1});
        self.request_options.apply(&mut body);
        if without_tools {
            body["tool_choice"] = json!("none");
        }
        // Dev diagnostic (opt-in): dump the exact outgoing request so
        // prefix-cache divergence can be located byte-for-byte. Appends one
        // JSON line per provider call; off unless the env var is set.
        if let Ok(path) = std::env::var("MIAO_ENGINE_REQUEST_DUMP") {
            use std::io::Write as _;
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                let _ = writeln!(file, "{}", body);
            }
        }
        let mut url = reqwest::Url::parse(&self.endpoint).map_err(|error| {
            ProviderError::Transport(format!("the endpoint is not a URL: {error}"))
        })?;
        if let Some(query) = self.query.as_deref() {
            url.set_query(Some(query));
        }
        let mut request = self.client.post(url).json(&body);
        request = match self.auth_style {
            AuthStyle::Bearer | AuthStyle::Copilot => request.bearer_auth(credential.secret()),
            AuthStyle::ApiKey => request.header("api-key", credential.secret()),
        };
        let mut request = crate::provider::route_headers(
            self.request_options.headers(request)?,
            &self.extra_headers,
        )?
        .build()?;
        if let Some(headers) = copilot {
            crate::copilot::apply(&mut request, &headers, false)?;
        }
        let request_template = &request;
        let progress = &progress;
        let cancel = &cancel;
        crate::provider::stream_with_midstream_retry(
            || {
                Box::pin(async move {
                    let request = request_template.try_clone().ok_or_else(|| {
                        ProviderError::Stream("request cannot be replayed".into())
                    })?;
                    let response =
                        request_with_retry("openai-chat", &self.client, request, progress, cancel)
                            .await?;
                    read_stream(
                        response,
                        progress.clone(),
                        cancel.clone(),
                        ChatState::default(),
                    )
                    .await
                })
            },
            progress,
            cancel,
        )
        .await
    }
}

/// A user turn is a plain string when text-only, and a typed part array when it
/// carries image attachments.
fn user_content(text: &[String], images: &[Value]) -> Value {
    if images.is_empty() {
        return Value::String(text.join("\n"));
    }
    let mut parts = Vec::new();
    if !text.is_empty() {
        parts.push(json!({"type":"text","text":text.join("\n")}));
    }
    parts.extend(images.iter().cloned());
    Value::Array(parts)
}

/// Whether this route's model expects the reasoning field replayed on every
/// assistant turn. DeepSeek's thinking mode does, and its identifier names the
/// family on every route miao can reach (`deepseek/deepseek-flash`,
/// `opencode-go/deepseek-v4.1-flash`), the same signal the TypeScript runner
/// keys on in `packages/engine-ts/core/src/session/runner/to-llm-message.ts`. Other
/// OpenAI-compatible gateways do not read the field, so it stays omitted
/// rather than becoming an unknown key in their request bodies.
fn requires_reasoning_passback(model: &str) -> bool {
    model.to_ascii_lowercase().contains("deepseek")
}

/// Preserve text/tool-result chronology, and reject opaque blocks rather than
/// dropping them during a model/protocol switch. No implicit fallback here.
fn messages(
    history: &[Message],
    replay_empty_reasoning: bool,
) -> Result<Vec<Value>, ProviderError> {
    let invalid = || ProviderError::Stream("history cannot be lowered to Chat Completions".into());
    let mut output = Vec::new();
    // A tool answer belongs directly after the assistant message carrying its
    // `tool_calls`, and one turn's answers may arrive as several stored
    // messages — the engine commits each result as it lands. Any text or image
    // riding along is held back until the answers are done: emitting it right
    // away puts a `user` message between `tool_calls` and a later `tool`
    // answer, which the endpoint rejects with "An assistant message with
    // 'tool_calls' must be followed by tool messages responding to each
    // 'tool_call_id'".
    let mut held_text: Vec<String> = Vec::new();
    let mut held_images: Vec<Value> = Vec::new();
    for message in history {
        let blocks = message.content.as_array().ok_or_else(invalid)?;
        let mut text = Vec::new();
        let mut images = Vec::new();
        let mut calls = Vec::new();
        let mut reasoning = Vec::new();
        let mut tools = Vec::new();
        for block in blocks {
            match (message.role.as_str(), block["type"].as_str()) {
                ("user" | "assistant", Some("text")) => {
                    text.push(block["text"].as_str().ok_or_else(invalid)?.to_owned())
                }
                // Reasoning text must return to the provider verbatim and in
                // order; GLM interleaved/preserved thinking and DeepSeek both
                // require it across tool calls.
                ("assistant", Some("reasoning")) => {
                    reasoning.push(block["text"].as_str().ok_or_else(invalid)?.to_owned())
                }
                ("user", Some("image")) => {
                    let mime = block["mime"].as_str().ok_or_else(invalid)?;
                    let data = block["data"].as_str().ok_or_else(invalid)?;
                    images.push(json!({"type":"image_url","image_url":{"url":format!("data:{mime};base64,{data}")}}));
                }
                ("assistant", Some("tool_use")) => {
                    if !block["input"].is_object() {
                        return Err(invalid());
                    }
                    calls.push(json!({"id":block["id"].as_str().ok_or_else(invalid)?,"type":"function","function":{"name":block["name"].as_str().ok_or_else(invalid)?,"arguments":serde_json::to_string(&block["input"]).map_err(|_|invalid())?}}));
                }
                ("user", Some("tool_result")) => {
                    let content = block["content"].as_str().ok_or_else(invalid)?;
                    let content = if block["is_error"] == true {
                        format!("Tool error: {content}")
                    } else {
                        content.into()
                    };
                    tools.push(json!({"role":"tool","tool_call_id":block["tool_use_id"].as_str().ok_or_else(invalid)?,"content":content}));
                }
                _ => return Err(invalid()),
            }
        }
        if message.role == "assistant" {
            flush_held(&mut output, &mut held_text, &mut held_images);
            let mut message = json!({"role":"assistant","content":if text.is_empty(){None}else{Some(text.join("\n"))}});
            if !reasoning.is_empty() {
                message["reasoning_content"] = Value::String(reasoning.join(""));
            } else if replay_empty_reasoning {
                // DeepSeek's thinking mode requires the field on every assistant
                // turn it is asked to continue, including one that reasoned
                // nothing — a step produced by a non-thinking model, or a turn
                // whose reasoning was never persisted. Dropping it makes
                // DeepSeek reject the request with HTTP 400 "The
                // reasoning_content in the thinking mode must be passed back",
                // and no later turn of that Session can recover.
                message["reasoning_content"] = Value::String(String::new());
            }
            if !calls.is_empty() {
                message["tool_calls"] = Value::Array(calls);
            }
            output.push(message);
        } else if !tools.is_empty() {
            output.append(&mut tools);
            held_text.extend(text);
            held_images.extend(images);
        } else {
            flush_held(&mut output, &mut held_text, &mut held_images);
            if !text.is_empty() || !images.is_empty() {
                output.push(json!({"role":"user","content":user_content(&text,&images)}));
            }
        }
    }
    flush_held(&mut output, &mut held_text, &mut held_images);
    Ok(output)
}

/// Emit the text and images held back across a run of tool-answer messages, as
/// one `user` message after the answers.
fn flush_held(output: &mut Vec<Value>, text: &mut Vec<String>, images: &mut Vec<Value>) {
    if !text.is_empty() || !images.is_empty() {
        output.push(json!({"role":"user","content":user_content(text,images)}));
    }
    text.clear();
    images.clear();
}

#[derive(Default)]
struct Call {
    id: String,
    name: String,
    arguments: String,
}

/// The argument object of a call the model wrote as its native
/// `<tool_call><function=NAME><parameter=KEY>VALUE</parameter>…` text. Only the
/// block naming this call is read, and only when the streamed frame carried no
/// usable arguments of its own.
fn inline_arguments(text: &str, name: &str) -> Option<Value> {
    let mut rest = text;
    while let Some(start) = rest.find("<tool_call>") {
        let body = &rest[start + "<tool_call>".len()..];
        let end = body.find("</tool_call>")?;
        let block = &body[..end];
        rest = &body[end + "</tool_call>".len()..];
        let Some(opened) = block
            .find("<function=")
            .map(|at| &block[at + "<function=".len()..])
        else {
            continue;
        };
        let Some(header) = opened.find('>') else {
            continue;
        };
        if opened[..header].trim() != name {
            continue;
        }
        let mut parameters = serde_json::Map::new();
        let mut inner = &opened[header + 1..];
        while let Some(at) = inner.find("<parameter=") {
            let parameter = &inner[at + "<parameter=".len()..];
            let Some(header) = parameter.find('>') else {
                break;
            };
            let value = &parameter[header + 1..];
            let Some(end) = value.find("</parameter>") else {
                break;
            };
            parameters.insert(
                parameter[..header].trim().to_string(),
                inline_value(&value[..end]),
            );
            inner = &value[end + "</parameter>".len()..];
        }
        if parameters.is_empty() {
            continue;
        }
        return Some(Value::Object(parameters));
    }
    None
}

/// A parameter arrives as text, with no type of its own. Only the JSON
/// literals a caller would never mean as text are decoded; everything else
/// stays a string, so a code body or a numeric-looking path is untouched.
fn inline_value(raw: &str) -> Value {
    match raw {
        "null" => Value::Null,
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => match serde_json::from_str::<Value>(raw) {
            Ok(value) if value.is_object() || value.is_array() => value,
            _ => Value::String(raw.into()),
        },
    }
}

/// The offending frame, bounded so a malformed response stays diagnosable
/// after the fact without writing a whole reply into the durable event log.
fn frame_excerpt(event: &Value) -> String {
    const LIMIT: usize = 400;
    let rendered = event.to_string();
    let excerpt: String = rendered.chars().take(LIMIT).collect();
    match excerpt.len() < rendered.len() {
        true => format!("{excerpt}… ({} bytes)", rendered.len()),
        false => excerpt,
    }
}

#[derive(Default)]
struct ChatState {
    text: String,
    reasoning: String,
    /// Calls in arrival order. Not keyed by the provider's `index`: a gateway
    /// that restarts its numbering for a second call would otherwise merge
    /// two distinct calls into one garbled identity.
    calls: Vec<Call>,
    /// The call each provider `index` is currently streaming into.
    route: HashMap<u64, usize>,
    finish: Option<String>,
    usage: Value,
    done: bool,
}

impl Parser for ChatState {
    fn frame(&mut self, frame: &Frame) -> Result<(), ProviderError> {
        let event = match frame {
            Frame::Done => {
                self.done = true;
                return Ok(());
            }
            Frame::Json(value) => value,
        };
        // The durable event keeps this message but not the response bytes, so a
        // bare "invalid frame" left every occurrence of this failure
        // undiagnosable after the fact. Carry a bounded copy of the frame.
        let invalid = || {
            ProviderError::Stream(format!(
                "invalid Chat Completions frame: {}",
                frame_excerpt(event)
            ))
        };
        if let Some(error) = event.get("error") {
            if !error.is_object() {
                return Err(invalid());
            }
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .filter(|message| !message.is_empty())
                .unwrap_or("provider emitted an error")
                .chars()
                .take(2048)
                .collect::<String>();
            // A valid provider rejection is not malformed stream syntax.
            // Preserve status from the product gateway without replaying a
            // possibly partially executed request or switching accounts.
            let message = match error.get("status").and_then(Value::as_u64) {
                Some(status @ 400..=599) => format!("HTTP {status}: {message}"),
                _ => message,
            };
            return Err(ProviderError::Rejected(message));
        }
        if let Some(usage) = event.get("usage").filter(|v| v.is_object()) {
            self.usage = usage.clone();
        }
        // A stream may close with a usage-only frame that carries no choices
        // at all rather than an empty array. It adds nothing to the reply, and
        // failing a turn that already streamed every token would lose an
        // answer the user can already see.
        let choices = match &event["choices"] {
            Value::Null => return Ok(()),
            value => value.as_array().ok_or_else(invalid)?,
        };
        // `n` is 1, so the first choice is the answer; anything after it is a
        // gateway duplicate. The TypeScript protocol reads `choices[0]` the
        // same way and models no `index` at all, so a gateway that omits or
        // renumbers it is not a malformed reply.
        let Some(choice) = choices.first() else {
            return Ok(());
        };
        let delta = &choice["delta"];
        if delta.get("refusal").is_some_and(|v| !v.is_null()) {
            return Err(ProviderError::Stream(REFUSAL.into()));
        }
        if delta.get("function_call").is_some()
            || delta.get("audio").is_some()
            || delta.get("reasoning_opaque").is_some_and(|v| !v.is_null())
        {
            return Err(ProviderError::Stream(
                "unsupported Chat Completions content field".into(),
            ));
        }
        for field in ["reasoning_content", "reasoning_text"] {
            if let Some(text) = delta[field].as_str() {
                self.reasoning.push_str(text);
            }
        }
        if let Some(text) = delta["content"].as_str() {
            self.text.push_str(text);
        }
        // OpenAI-compatible gateways (e.g. the opencode-go inference gateway
        // serving mimo) emit every absent delta field as an explicit null on
        // every frame; presence with a null value is not a tool call.
        if let Some(calls) = delta.get("tool_calls").filter(|value| !value.is_null()) {
            for tool in calls.as_array().ok_or_else(invalid)? {
                // The same gateways open a streamed call with a fully
                // null-filled placeholder frame, including `"type":null`.
                // Reading that as a non-function type rejected a reply the
                // provider had already begun, and tracking the placeholder as a
                // call left an identity-less call that failed the whole turn at
                // `finish`.
                if tool
                    .get("type")
                    .is_some_and(|v| !v.is_null() && v != "function")
                {
                    return Err(invalid());
                }
                let id = tool["id"].as_str().filter(|id| !id.is_empty());
                let name = tool["function"]["name"]
                    .as_str()
                    .filter(|name| !name.is_empty());
                let arguments = tool["function"]["arguments"]
                    .as_str()
                    .filter(|args| !args.is_empty());
                if id.is_none() && name.is_none() && arguments.is_none() {
                    continue;
                }
                // Some gateways (opencode-go) nest the call index inside
                // `function` instead of the call level; accept both shapes.
                let index = tool["index"]
                    .as_u64()
                    .or_else(|| tool["function"]["index"].as_u64())
                    .filter(|i| *i < 64)
                    .ok_or_else(invalid)?;
                // A first frame starts a call; so does a frame that names a
                // different call than the one this index is streaming. Some
                // gateways restart `index` at zero for every call, and
                // appending those frames together produced one call whose id
                // was two ids and whose name was the name twice — a call the
                // engine could not execute or even report on.
                let slot = match (self.route.get(&index).copied(), id) {
                    (Some(slot), Some(id))
                        if !self.calls[slot].id.is_empty() && self.calls[slot].id != id =>
                    {
                        self.calls.push(Call::default());
                        self.calls.len() - 1
                    }
                    (Some(slot), _) => slot,
                    (None, _) => {
                        self.calls.push(Call::default());
                        self.calls.len() - 1
                    }
                };
                self.route.insert(index, slot);
                let call = &mut self.calls[slot];
                if let Some(id) = id {
                    if call.id.is_empty() {
                        call.id.push_str(id);
                    }
                }
                if let Some(name) = name {
                    // A frame that carries the call id restates its name;
                    // id-less frames only extend a name that streamed in pieces.
                    if id.is_some() {
                        call.name.clear();
                    }
                    call.name.push_str(name);
                }
                if let Some(args) = arguments {
                    call.arguments.push_str(args);
                }
            }
        }
        // A gateway that repeats the terminal reason on a later frame names the
        // same stop again; the TypeScript protocol lets the newest one win
        // rather than failing a reply that already streamed.
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.finish = Some(reason.into());
        }
        Ok(())
    }
    fn terminal(&self) -> bool {
        self.done
    }
    fn interrupted(self) -> ProviderError {
        if self.text.is_empty() && self.calls.is_empty() {
            return ProviderError::ResponseTransport;
        }
        ProviderError::ContinuableTransport {
            partial: Reply {
                content: if self.text.is_empty() {
                    json!([])
                } else {
                    json!([{"type":"text","text":self.text}])
                },
                usage: if self.usage.is_null() {
                    Value::Null
                } else {
                    self.usage
                },
                needs_tools: false,
            },
            unexecuted_calls: self.calls.len(),
        }
    }
    fn finish(self) -> Result<Reply, ProviderError> {
        // Two frames can end a Chat reply: the `[DONE]` sentinel and the
        // choice's `finish_reason`. Some gateways emit only one of them, and
        // either is the provider declaring the reply over, so neither may be
        // required alone. A stream that ends with neither was cut mid-reply:
        // that is the same loss a transport interruption causes, so keep the
        // text the user already watched stream and let the runtime continue
        // from durable history. Unfinished calls never execute.
        if !self.done && self.finish.is_none() {
            return Err(self.interrupted());
        }
        let needs_tools = !self.calls.is_empty();
        // A `length` stop means the provider truncated the reply. Partial tool
        // arguments must never execute, so the committed partial carries only
        // reasoning and text while the runtime re-issues a bounded
        // continuation from durable history.
        if self.finish.as_deref() == Some("length") {
            let unexecuted_calls = self.calls.len();
            let mut content = Vec::new();
            if !self.reasoning.is_empty() {
                content.push(json!({"type":"reasoning","text":self.reasoning}));
            }
            if !self.text.is_empty() {
                content.push(json!({"type":"text","text":self.text}));
            }
            if content.is_empty() && unexecuted_calls == 0 {
                return Err(ProviderError::ResponseTransport);
            }
            return Err(ProviderError::ContinuableTransport {
                partial: Reply {
                    content: Value::Array(content),
                    usage: self.usage,
                    needs_tools: false,
                },
                unexecuted_calls,
            });
        }
        // Zhipu's coding-plan gateway ends a reply with `repeat` when its own
        // repetition guard stops the model. The TypeScript provider maps an
        // unknown reason to a terminal stop; rejecting it here failed the whole
        // turn. Treat it as a completed stop unless a call is still pending: a
        // tool call carried by `repeat` is unfinished and must not execute, so
        // the runtime's repetition path keeps the text and stops the turn.
        if self.finish.as_deref() == Some("repeat") && !self.calls.is_empty() {
            let mut content = Vec::new();
            if !self.reasoning.is_empty() {
                content.push(json!({"type":"reasoning","text":self.reasoning}));
            }
            if !self.text.is_empty() {
                content.push(json!({"type":"text","text":self.text}));
            }
            let channel = if self.text.is_empty() && !self.reasoning.is_empty() {
                "reasoning"
            } else {
                "text"
            };
            return Err(ProviderError::Repetitive {
                channel,
                partial: Reply {
                    content: Value::Array(content),
                    usage: self.usage,
                    needs_tools: false,
                },
            });
        }
        // Some gateways close the stream with `[DONE]` and never send a finish
        // reason. The stream declared itself complete, so the missing reason
        // ends it naturally; truncated tool arguments still surface as their
        // own invalid-arguments result instead of losing the turn.
        let reason =
            self.finish
                .as_deref()
                .unwrap_or(if needs_tools { "tool_calls" } else { "stop" });
        // With nothing pending, `repeat` is the same terminal stop of the text
        // it already streamed.
        let reason = if reason == "repeat" { "stop" } else { reason };
        if reason != "tool_calls" && reason != "stop" {
            return Err(ProviderError::Stream(format!(
                "unsupported Chat finish reason: {reason}"
            )));
        }
        if needs_tools != (reason == "tool_calls") {
            return Err(ProviderError::Stream(format!(
                "Chat finish reason {reason} does not match the content it ended"
            )));
        }
        if self.text.is_empty() && self.calls.is_empty() {
            return Err(ProviderError::Stream("empty completed Chat message".into()));
        }
        let mut content = Vec::new();
        if !self.reasoning.is_empty() {
            content.push(json!({"type":"reasoning","text":self.reasoning}));
        }
        if !self.text.is_empty() {
            content.push(json!({"type":"text","text":self.text.clone()}));
        }
        let mut ids = std::collections::HashSet::new();
        for call in self.calls {
            if call.id.is_empty() || call.name.is_empty() {
                return Err(ProviderError::Stream("invalid tool identity".into()));
            }
            // A gateway that replays a frame repeats the same call id. Keeping
            // the first call matches the TypeScript stream, which accumulates
            // by index and never fails the reply over a repeated identity;
            // ending the run here would discard an answer the provider already
            // finished.
            if !ids.insert(call.id.clone()) {
                continue;
            }
            // The gateway serving MiMo lifts small calls out of the model's
            // own `<tool_call>` text but leaves a large argument object in the
            // text and emits the call with no arguments at all — three times
            // in one run, which used to end the Session. The arguments are in
            // the reply either way, so read them back instead of correcting a
            // call the model did make.
            let arguments = match serde_json::from_str::<Value>(&call.arguments) {
                Ok(input) if input.is_object() => call.arguments.clone(),
                _ => match inline_arguments(&self.text, &call.name) {
                    Some(recovered) => recovered.to_string(),
                    None => call.arguments.clone(),
                },
            };
            content.push(crate::provider::decode_tool_call(
                &call.id, &call.name, &arguments,
            )?);
        }
        Ok(Reply {
            content: Value::Array(content),
            usage: crate::usage::chat(&self.usage),
            needs_tools,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(role: &str, blocks: Value) -> Vec<Message> {
        vec![Message {
            role: role.into(),
            content: blocks,
            checkpoint: None,
            recorded_at_ms: None,
        }]
    }

    #[test]
    fn a_tool_result_precedes_the_images_that_arrived_with_it() {
        // Chat Completions requires the tool answers immediately after the
        // assistant message carrying `tool_calls`. A message that arrived with
        // both a result and an image used to put the image first, which the
        // endpoint refuses with "An assistant message with 'tool_calls' must be
        // followed by tool messages responding to each 'tool_call_id'".
        let wire = messages(
            &one(
                "user",
                json!([
                    {"type":"tool_result","tool_use_id":"call_1","content":"ok"},
                    {"type":"image","mime":"image/png","data":"AAAA"},
                ]),
            ),
            false,
        )
        .expect("lowers to chat completions");
        assert_eq!(wire[0]["role"], "tool");
        assert_eq!(wire[0]["tool_call_id"], "call_1");
        assert_eq!(wire[1]["role"], "user");
    }

    #[test]
    fn tool_answers_stay_adjacent_when_they_arrive_as_separate_messages() {
        // The engine commits each tool result as it lands, so one turn's
        // answers reach the lowering as several stored messages, each also
        // carrying an image of its own. Emitting each message's image right
        // away used to put a `user` message between the `tool_calls` and the
        // remaining `tool` answers, which the endpoint refuses with "An
        // assistant message with 'tool_calls' must be followed by tool
        // messages responding to each 'tool_call_id'" — and every later retry
        // replayed the same refused history.
        let history = vec![
            Message {
                role: "assistant".into(),
                content: json!([
                    {"type":"tool_use","id":"call_1","name":"read_image","input":{"path":"a.jpg"}},
                    {"type":"tool_use","id":"call_2","name":"read_image","input":{"path":"b.jpg"}},
                ]),
                checkpoint: None,
                recorded_at_ms: None,
            },
            Message {
                role: "user".into(),
                content: json!([
                    {"type":"tool_result","tool_use_id":"call_1","content":"ok"},
                    {"type":"image","mime":"image/png","data":"AAAA"},
                ]),
                checkpoint: None,
                recorded_at_ms: None,
            },
            Message {
                role: "user".into(),
                content: json!([
                    {"type":"tool_result","tool_use_id":"call_2","content":"ok"},
                    {"type":"image","mime":"image/png","data":"BBBB"},
                ]),
                checkpoint: None,
                recorded_at_ms: None,
            },
            Message {
                role: "user".into(),
                content: json!([{"type":"text","text":"what do these show?"}]),
                checkpoint: None,
                recorded_at_ms: None,
            },
        ];
        let wire = messages(&history, false).expect("lowers to chat completions");
        let roles: Vec<&str> = wire
            .iter()
            .map(|message| message["role"].as_str().expect("every frame has a role"))
            .collect();
        assert_eq!(
            roles,
            vec!["assistant", "tool", "tool", "user", "user"],
            "both answers must sit directly after their tool_calls, with the images held back: {wire:?}"
        );
        assert_eq!(wire[1]["tool_call_id"], "call_1");
        assert_eq!(wire[2]["tool_call_id"], "call_2");
        // The held-back images land in one user message after the answers.
        let images = wire[3]["content"].as_array().expect("image parts");
        assert_eq!(images.len(), 2, "both deferred images land together");
    }
}
