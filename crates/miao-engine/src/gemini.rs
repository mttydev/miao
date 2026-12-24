use crate::{
    credential::{Credential, Kind, Source},
    protocol::{Message, ModelRequest},
    provider::{
        read_stream, request_with_retry, CountTokens, Frame, Parser, Provider, ProviderError, Reply,
    },
};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const PROTOCOL: &str = "gemini-generate-content";
#[derive(Clone)]
pub struct Gemini {
    client: reqwest::Client,
    endpoint: reqwest::Url,
    source: Source,
    model: String,
    request_options: crate::request_options::Options,
    input_modalities: Vec<String>,
    extra_headers: std::collections::BTreeMap<String, String>,
    /// Vertex AI accepts a Google Cloud OAuth token as a bearer and names the
    /// project and location in the path; the direct route takes an API key.
    bearer: bool,
}
impl Gemini {
    pub fn new(endpoint: String, key: String, model: String) -> Result<Self, ProviderError> {
        Self::with_source(endpoint, Source::Static(Credential::key(key)), model)
    }
    pub fn with_source(
        endpoint: String,
        source: Source,
        model: String,
    ) -> Result<Self, ProviderError> {
        let model = model.strip_prefix("models/").unwrap_or(&model).to_owned();
        if model.is_empty()
            || model.len() > 256
            || !model
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        {
            return Err(invalid("unsupported Gemini model identity"));
        }
        let mut endpoint =
            reqwest::Url::parse(&endpoint).map_err(|_| invalid("invalid Gemini endpoint"))?;
        if !matches!(endpoint.scheme(), "http" | "https")
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.fragment().is_some()
        {
            return Err(invalid("invalid Gemini endpoint"));
        }
        if endpoint
            .query_pairs()
            .any(|(key, value)| key == "alt" && value != "sse")
        {
            return Err(invalid("Gemini endpoint must use SSE"));
        }
        if !endpoint.query_pairs().any(|(key, _)| key == "alt") {
            endpoint.query_pairs_mut().append_pair("alt", "sse");
        }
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
            extra_headers: Default::default(),
            bearer: false,
        })
    }
    /// Vertex AI serves the same codec under `/projects/.../publishers/google`
    /// with a Google Cloud OAuth bearer instead of an API key.
    pub fn with_bearer_source(
        endpoint: String,
        source: Source,
        model: String,
    ) -> Result<Self, ProviderError> {
        let mut provider = Self::with_source(endpoint, source, model)?;
        provider.bearer = true;
        Ok(provider)
    }
}
#[async_trait]
impl Provider for Gemini {
    fn with_route_auth(
        &self,
        auth: &crate::model_routes::Auth,
    ) -> Result<std::sync::Arc<dyn Provider>, ProviderError> {
        auth.validate()?;
        if !auth.query.is_empty() || !matches!(auth.style.as_deref(), None | Some("api-key")) {
            return Err(ProviderError::Stream(
                "unsupported Gemini host authentication".into(),
            ));
        }
        let mut selected = self.clone();
        for name in auth.headers.keys() {
            selected
                .request_options
                .headers
                .retain(|key, _| !key.eq_ignore_ascii_case(name));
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
        options: crate::request_options::Options,
    ) -> Result<std::sync::Arc<dyn Provider>, ProviderError> {
        options.validate()?;
        let mut selected = self.clone();
        for name in options.headers.keys() {
            selected
                .extra_headers
                .retain(|key, _| !key.eq_ignore_ascii_case(name));
        }
        selected.request_options = self.request_options.merged(&options)?;
        Ok(std::sync::Arc::new(selected))
    }
    fn for_model(&self, model: &str) -> Option<std::sync::Arc<dyn Provider>> {
        let model = model.strip_prefix("models/").unwrap_or(model);
        let suffix = format!("/models/{}:streamGenerateContent", self.model);
        let prefix = self.endpoint.path().strip_suffix(&suffix)?;
        let mut endpoint = self.endpoint.clone();
        endpoint.set_path(&format!("{prefix}/models/{model}:streamGenerateContent"));
        Self::with_source(endpoint.into(), self.source.clone(), model.into())
            .ok()
            .map(|mut provider| {
                provider.request_options = self.request_options.clone();
                std::sync::Arc::new(provider) as std::sync::Arc<dyn Provider>
            })
    }
    fn identity(&self) -> Option<crate::provider::Identity> {
        Some(crate::provider::Identity {
            protocol: "gemini-generate-content".into(),
            model: self.model.clone(),
        })
    }
    fn protected_resources(&self) -> Vec<std::path::PathBuf> {
        self.source
            .path()
            .map(|path| vec![path.to_owned()])
            .unwrap_or_default()
    }
    /// Advisory pre-send count against Gemini's own endpoint. No retry and a
    /// short timeout: any refusal degrades to the estimate.
    async fn count_tokens(&self, request: &ModelRequest) -> CountTokens {
        let request =
            match crate::media::normalize(request.clone(), "gemini", &self.input_modalities) {
                Ok(request) => request,
                Err(_) => return CountTokens::Failed("unsupported Gemini media".into()),
            };
        // Advisory only: counting is an API-key endpoint, so a Vertex bearer
        // falls back to the local estimate.
        let credential = match self.source.load().await {
            Ok(credential) if credential.kind() == Kind::Key => credential,
            _ => return CountTokens::Failed("credential unavailable".into()),
        };
        let header = match credential.header() {
            Ok(header) => header,
            Err(_) => return CountTokens::Failed("credential header unavailable".into()),
        };
        let contents = match lower(&request.messages, &self.model) {
            Ok(contents) => contents,
            Err(_) => return CountTokens::Failed("unsupported Gemini history".into()),
        };
        let mut url = self.endpoint.clone();
        url.set_path(&url.path().replace(":streamGenerateContent", ":countTokens"));
        url.set_query(None);
        let body = json!({
            "contents": contents,
            "systemInstruction": {"parts": [{"text": request.system}]},
        });
        let builder = self
            .client
            .post(url)
            .header("x-goog-api-key", header)
            .json(&body);
        let builder = match crate::provider::route_headers(builder, &self.extra_headers) {
            Ok(builder) => builder,
            Err(_) => return CountTokens::Failed("invalid route headers".into()),
        };
        let built = builder.build();
        let request = match built {
            Ok(request) => request,
            Err(_) => return CountTokens::Failed("count request build failed".into()),
        };
        match tokio::time::timeout(
            std::time::Duration::from_secs(15),
            self.client.execute(request),
        )
        .await
        {
            Ok(Ok(response)) if response.status().is_success() => {
                let counted = response
                    .json::<Value>()
                    .await
                    .ok()
                    .and_then(|body| body["totalTokens"].as_u64());
                counted
                    .map(CountTokens::Counted)
                    .unwrap_or_else(|| CountTokens::Failed("count response unreadable".into()))
            }
            Ok(Ok(response)) => {
                CountTokens::Failed(format!("count refused: {}", response.status()))
            }
            Ok(Err(_)) | Err(_) => CountTokens::Failed("count transport failed".into()),
        }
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
impl Gemini {
    async fn stream_mode(
        &self,
        request: ModelRequest,
        progress: mpsc::Sender<Value>,
        cancel: CancellationToken,
        without_tools: bool,
    ) -> Result<Reply, ProviderError> {
        let request = crate::media::normalize(request, "gemini", &self.input_modalities)?;
        let credential = self.source.load().await?;
        if !self.accepts(&credential) {
            return Err(ProviderError::AuthProfile);
        }
        let contents = lower(&request.messages, &self.model)?;
        let declarations=request.tools.iter().map(|tool|json!({"name":tool.name,"description":tool.description,"parametersJsonSchema":tool.input_schema})).collect::<Vec<_>>();
        let mut body = json!({"contents":contents,"generationConfig":{"candidateCount":1,"maxOutputTokens":8192},"systemInstruction":{"parts":[{"text":request.system}]}});
        self.request_options.apply(&mut body);
        if !declarations.is_empty() {
            body["tools"] = json!([{"functionDeclarations":declarations}]);
            body["toolConfig"] = json!({"functionCallingConfig":{"mode":if without_tools { "NONE" } else { "AUTO" }}});
        }
        let builder = if self.bearer {
            self.client
                .post(self.endpoint.clone())
                .header("Authorization", format!("Bearer {}", credential.secret()))
        } else {
            self.client
                .post(self.endpoint.clone())
                .header("x-goog-api-key", credential.header()?)
        }
        .json(&body);
        let builder = crate::provider::route_headers(builder, &self.extra_headers)?;
        let request = self.request_options.headers(builder)?.build()?;
        let response =
            request_with_retry("gemini", &self.client, request, &progress, &cancel).await?;
        read_stream(
            response,
            progress,
            cancel,
            State {
                model: self.model.clone(),
                parts: vec![],
                usage: Value::Null,
                finished: false,
                done: false,
                bytes: 0,
            },
        )
        .await
    }
}
impl Gemini {
    /// A direct route sends an API key; a Vertex route sends the account's
    /// Google Cloud token, which arrives as an OAuth credential.
    fn accepts(&self, credential: &Credential) -> bool {
        match self.bearer {
            true => matches!(credential.kind(), Kind::Key | Kind::OAuth),
            false => credential.kind() == Kind::Key,
        }
    }
}

fn invalid(message: &str) -> ProviderError {
    ProviderError::Stream(message.into())
}
fn validate_part(part: &Value) -> Result<(), ProviderError> {
    let object = part
        .as_object()
        .ok_or_else(|| invalid("invalid Gemini part"))?;
    if object.keys().any(|key| {
        !matches!(
            key.as_str(),
            "text" | "functionCall" | "thoughtSignature" | "thought"
        )
    }) || usize::from(part.get("text").is_some())
        + usize::from(part.get("functionCall").is_some())
        != 1
    {
        return Err(invalid("unsupported Gemini part"));
    }
    if part
        .get("thoughtSignature")
        .is_some_and(|signature| !signature.is_string())
        || part
            .get("thought")
            .is_some_and(|thought| !thought.is_boolean())
    {
        return Err(invalid("invalid Gemini thought metadata"));
    }
    if let Some(text) = part.get("text") {
        if !text.is_string() {
            return Err(invalid("invalid Gemini text"));
        }
        return Ok(());
    }
    let call = part["functionCall"]
        .as_object()
        .ok_or_else(|| invalid("invalid Gemini function call"))?;
    if call
        .keys()
        .any(|key| !matches!(key.as_str(), "name" | "args" | "id"))
        || part["thought"] == true
    {
        return Err(invalid("unsupported Gemini function call"));
    }
    let name = part["functionCall"]["name"]
        .as_str()
        .ok_or_else(|| invalid("Gemini function name missing"))?;
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
        || !name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        || call.get("args").is_some_and(|args| !args.is_object())
        || call
            .get("id")
            .is_some_and(|id| !id.is_string() || id.as_str().is_some_and(|id| id.len() > 256))
    {
        return Err(invalid("invalid Gemini function call"));
    }
    Ok(())
}
fn args(part: &Value) -> Value {
    part["functionCall"]
        .get("args")
        .cloned()
        .unwrap_or_else(|| json!({}))
}
fn wire_id(part: &Value) -> Option<&str> {
    part["functionCall"]["id"]
        .as_str()
        .filter(|id| !id.is_empty())
}
fn visible(parts: &[Value]) -> String {
    parts
        .iter()
        .filter(|part| part["thought"] != true)
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("")
}

fn portable_text(block: &Value) -> Result<&str, ProviderError> {
    if block["type"] != "text"
        || block.get("annotations").is_some_and(|annotations| {
            annotations
                .as_array()
                .is_none_or(|annotations| !annotations.is_empty())
        })
    {
        return Err(invalid("annotated or incompatible Gemini text history"));
    }
    block["text"]
        .as_str()
        .ok_or_else(|| invalid("invalid Gemini text history"))
}

/// Native parts are echoed as returned. Neutral tool IDs are process-independent
/// transcript keys; provider call IDs stay in the protocol-bound capsule.
fn lower(history: &[Message], model: &str) -> Result<Vec<Value>, ProviderError> {
    let mut contents: Vec<Value> = vec![];
    let mut pending = BTreeMap::<String, Value>::new();
    let mut used = BTreeSet::new();
    for message in history {
        let blocks = message
            .content
            .as_array()
            .ok_or_else(|| invalid("unsupported Gemini history"))?;
        let mut parts = vec![];
        if message.role == "assistant" {
            let opaque = blocks
                .iter()
                .filter(|block| block["type"] == "provider_opaque")
                .collect::<Vec<_>>();
            if opaque.len() > 1 {
                return Err(invalid("multiple Gemini native capsules"));
            }
            if let Some(opaque) = opaque.first() {
                if opaque["protocol"] != PROTOCOL || opaque["model"] != model {
                    return Err(invalid(
                        "opaque history does not match Gemini protocol/model",
                    ));
                }
                let native = opaque["payload"]["parts"]
                    .as_array()
                    .ok_or_else(|| invalid("invalid Gemini native history"))?;
                for part in native {
                    validate_part(part)?;
                }
                let calls = opaque["payload"]["calls"]
                    .as_array()
                    .ok_or_else(|| invalid("invalid Gemini call mapping"))?;
                let mut wire_ids = BTreeSet::new();
                let wire = native
                    .iter()
                    .filter(|part| part.get("functionCall").is_some())
                    .collect::<Vec<_>>();
                let neutral = blocks
                    .iter()
                    .filter(|block| block["type"] == "tool_use")
                    .collect::<Vec<_>>();
                if calls.len() != wire.len() || calls.len() != neutral.len() {
                    return Err(invalid("Gemini native/neutral call mismatch"));
                }
                for ((call, part), neutral) in calls.iter().zip(wire).zip(neutral) {
                    let id = call["id"]
                        .as_str()
                        .filter(|id| !id.is_empty() && id.len() <= 256)
                        .ok_or_else(|| invalid("invalid Gemini tool id"))?;
                    if wire_id(part).is_some_and(|wire_id| !wire_ids.insert(wire_id.to_owned()))
                        || !used.insert(id.to_owned())
                        || neutral["id"] != id
                        || neutral["name"] != part["functionCall"]["name"]
                        || neutral["input"] != args(part)
                        || call["name"] != neutral["name"]
                        || call["input"] != neutral["input"]
                        || call["wire_id"] != json!(wire_id(part))
                    {
                        return Err(invalid("Gemini native/neutral call mismatch"));
                    }
                    pending.insert(id.to_owned(), call.clone());
                }
                let text = blocks
                    .iter()
                    .filter(|block| block["type"] == "text")
                    .map(portable_text)
                    .collect::<Result<Vec<_>, _>>()?
                    .join("");
                if text != visible(native)
                    || blocks.iter().any(|block| {
                        !matches!(
                            block["type"].as_str(),
                            Some("text" | "provider_opaque" | "tool_use")
                        )
                    })
                {
                    return Err(invalid("Gemini native/neutral text mismatch"));
                }
                parts.extend(native.clone());
            } else {
                for block in blocks {
                    parts.push(json!({"text":portable_text(block)?}));
                }
            }
        } else if message.role == "user" {
            for block in blocks {
                match block["type"].as_str() {
                    Some("text") => parts.push(json!({"text":portable_text(block)?})),
                    Some("image" | "file") => {
                        let mime = block["mime"]
                            .as_str()
                            .ok_or_else(|| invalid("invalid Gemini image attachment"))?;
                        let data = block["data"]
                            .as_str()
                            .ok_or_else(|| invalid("invalid Gemini image attachment"))?;
                        parts.push(json!({"inline_data":{"mime_type":mime,"data":data}}));
                    }
                    Some("tool_result") => {
                        let id = block["tool_use_id"]
                            .as_str()
                            .ok_or_else(|| invalid("invalid Gemini tool result"))?;
                        let call = pending
                            .remove(id)
                            .ok_or_else(|| invalid("Gemini result has no native call"))?;
                        let text = block["content"]
                            .as_str()
                            .ok_or_else(|| invalid("invalid Gemini tool result"))?;
                        let output =
                            serde_json::from_str::<Value>(text).unwrap_or_else(|_| json!(text));
                        let mut response = json!({"name":call["name"],"response":{"result":output,"is_error":block["is_error"]==true}});
                        if let Some(id) = call["wire_id"].as_str() {
                            response["id"] = json!(id);
                        }
                        parts.push(json!({"functionResponse":response}));
                    }
                    _ => return Err(invalid("unsupported Gemini user history")),
                }
            }
        } else {
            return Err(invalid("unsupported Gemini role"));
        }
        let role = if message.role == "assistant" {
            "model"
        } else {
            "user"
        };
        if parts.is_empty() {
            return Err(invalid("empty Gemini content"));
        }
        if role == "user"
            && contents
                .last()
                .is_some_and(|content| content["role"] == "user")
        {
            contents
                .last_mut()
                .and_then(|content| content["parts"].as_array_mut())
                .ok_or_else(|| invalid("invalid Gemini contents"))?
                .extend(parts);
        } else {
            contents.push(json!({"role":role,"parts":parts}));
        }
    }
    if !pending.is_empty() {
        return Err(invalid("Gemini history has unresolved native calls"));
    }
    Ok(contents)
}
struct State {
    model: String,
    parts: Vec<Value>,
    usage: Value,
    finished: bool,
    done: bool,
    bytes: usize,
}
impl Parser for State {
    fn frame(&mut self, frame: &Frame) -> Result<(), ProviderError> {
        let Frame::Json(event) = frame else {
            if !self.finished {
                return Err(invalid("Gemini ended before finishReason"));
            }
            self.done = true;
            return Ok(());
        };
        if event.get("error").is_some()
            || event["promptFeedback"]
                .get("blockReason")
                .is_some_and(|reason| reason != "BLOCK_REASON_UNSPECIFIED")
        {
            return Err(invalid("Gemini request blocked or failed"));
        }
        if let Some(usage) = event.get("usageMetadata") {
            if !usage.is_object() {
                return Err(invalid("invalid Gemini usage"));
            }
            self.usage = usage.clone();
        }
        let Some(candidates) = event.get("candidates") else {
            if event.get("usageMetadata").is_some() {
                return Ok(());
            }
            return Err(invalid("Gemini candidates missing"));
        };
        let candidates = candidates
            .as_array()
            .ok_or_else(|| invalid("invalid Gemini candidates"))?;
        if candidates.is_empty() && event.get("usageMetadata").is_some() {
            return Ok(());
        }
        if candidates.len() != 1 || candidates[0].get("index").is_some_and(|index| index != 0) {
            return Err(invalid("Gemini requires exactly one candidate"));
        }
        let candidate = &candidates[0];
        if candidate["safetyRatings"]
            .as_array()
            .is_some_and(|ratings| ratings.iter().any(|rating| rating["blocked"] == true))
        {
            return Err(invalid("Gemini candidate blocked"));
        }
        if let Some(content) = candidate.get("content") {
            if self.finished || content.get("role").is_some_and(|role| role != "model") {
                return Err(invalid("Gemini content after finish or incompatible role"));
            }
            if let Some(parts) = content.get("parts") {
                let parts = parts
                    .as_array()
                    .ok_or_else(|| invalid("invalid Gemini parts"))?;
                for part in parts {
                    validate_part(part)?;
                    self.bytes += serde_json::to_vec(part)
                        .map_err(|_| invalid("invalid Gemini part"))?
                        .len();
                    if self.bytes > 512 * 1024 {
                        return Err(invalid("Gemini reply exceeds budget"));
                    }
                    self.parts.push(part.clone());
                }
            }
        }
        if let Some(reason) = candidate.get("finishReason") {
            if self.finished || reason != "STOP" {
                return Err(invalid("Gemini has unsupported or duplicate finishReason"));
            }
            self.finished = true;
        }
        Ok(())
    }
    fn terminal(&self) -> bool {
        self.done
    }
    fn interrupted(self) -> ProviderError {
        let unexecuted_calls = self
            .parts
            .iter()
            .filter(|part| part.get("functionCall").is_some())
            .count();
        if self.parts.iter().any(|part| {
            part.get("thoughtSignature").is_some()
                && part["thoughtSignature"]
                    .as_str()
                    .is_none_or(|signature| signature.is_empty())
        }) {
            return ProviderError::ResponseTransport;
        }
        if self.parts.iter().any(|part| {
            (part["thought"] == true
                || part.get("functionCall").is_some() && part.get("thoughtSignature").is_some())
                && (part.get("functionCall").is_some()
                    || part["thoughtSignature"]
                        .as_str()
                        .is_none_or(|signature| signature.is_empty()))
        }) {
            return ProviderError::ResponseTransport;
        }
        let parts = self
            .parts
            .into_iter()
            .filter(|part| part.get("functionCall").is_none())
            .collect::<Vec<_>>();
        let text = visible(&parts);
        let mut content = Vec::new();
        if parts
            .iter()
            .any(|part| part.get("thoughtSignature").is_some() || part["thought"] == true)
        {
            content.push(json!({"type":"provider_opaque","protocol":PROTOCOL,"model":self.model,"payload":{"parts":parts,"calls":[]}}));
        }
        if !text.is_empty() {
            content.push(json!({"type":"text","text":text}));
        }
        if content.is_empty() && unexecuted_calls == 0 {
            return ProviderError::ResponseTransport;
        }
        ProviderError::ContinuableTransport {
            partial: Reply {
                content: Value::Array(content),
                usage: crate::usage::gemini(&self.usage),
                needs_tools: false,
            },
            unexecuted_calls,
        }
    }
    fn finish(self) -> Result<Reply, ProviderError> {
        if !self.finished {
            return Err(invalid("Gemini stream ended without finishReason"));
        }
        let text = visible(&self.parts);
        let mut content = vec![];
        let mut calls = vec![];
        let mut ids = BTreeSet::new();
        for part in &self.parts {
            if part.get("functionCall").is_none() {
                continue;
            }
            if calls.len() >= 128 || wire_id(part).is_some_and(|id| !ids.insert(id.to_owned())) {
                return Err(invalid("duplicate or excessive Gemini function calls"));
            }
            let id = format!("gemini_{}", uuid::Uuid::new_v4());
            let name = &part["functionCall"]["name"];
            let input = args(part);
            calls.push(json!({"id":id,"name":name,"input":input,"wire_id":wire_id(part)}));
            content.push(json!({"type":"tool_use","id":id,"name":name,"input":input}));
        }
        if !text.is_empty() {
            content.insert(0, json!({"type":"text","text":text}));
        }
        if content.is_empty() {
            return Err(invalid("empty Gemini reply"));
        }
        if !calls.is_empty()
            || self
                .parts
                .iter()
                .any(|part| part.get("thoughtSignature").is_some() || part["thought"] == true)
        {
            content.insert(0,json!({"type":"provider_opaque","protocol":PROTOCOL,"model":self.model,"payload":{"parts":self.parts,"calls":calls}}));
        }
        if serde_json::to_vec(&content)
            .map_err(|_| invalid("invalid Gemini reply"))?
            .len()
            > 512 * 1024
        {
            return Err(invalid("Gemini projected reply exceeds budget"));
        }
        Ok(Reply {
            needs_tools: !calls.is_empty(),
            content: Value::Array(content),
            usage: crate::usage::gemini(&self.usage),
        })
    }
}
