use crate::{
    credential::Source,
    gemini::Gemini,
    openai_chat::OpenAIChat,
    openai_responses::{OpenAIResponses, Profile},
    protocol::ModelRequest,
    provider::{scoped_shared, Anthropic, Budget, Identity, Provider, ProviderError, Reply},
};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub fn build(
    name: &str,
    endpoint: Option<&str>,
    source: Source,
    model: String,
    prompt_cache: bool,
) -> Result<Arc<dyn Provider>, ProviderError> {
    build_with_cache(name, endpoint, source, model, prompt_cache, None)
}

pub fn build_with_cache(
    name: &str,
    endpoint: Option<&str>,
    source: Source,
    model: String,
    prompt_cache: bool,
    cache: Option<crate::responses_cache::Contract>,
) -> Result<Arc<dyn Provider>, ProviderError> {
    build_with_responses(name, endpoint, source, model, prompt_cache, cache, None)
}

/// Route construction with a declarative auth block from a trusted host
/// manifest: wire auth style plus trusted headers and literal query
/// parameters. Unknown providers keep the plain error path.
pub fn build_with_auth(
    name: &str,
    endpoint: Option<&str>,
    source: Source,
    model: String,
    prompt_cache: bool,
    auth: Option<&crate::model_routes::Auth>,
) -> Result<Arc<dyn Provider>, ProviderError> {
    let provider = build_with_responses(name, endpoint, source, model, prompt_cache, None, None)?;
    match auth {
        Some(auth) => provider.with_route_auth(auth),
        None => Ok(provider),
    }
}

pub fn build_with_responses(
    name: &str,
    endpoint: Option<&str>,
    source: Source,
    model: String,
    prompt_cache: bool,
    cache: Option<crate::responses_cache::Contract>,
    websocket: Option<crate::responses_websocket::Contract>,
) -> Result<Arc<dyn Provider>, ProviderError> {
    if matches!(&source, Source::Aws { .. }) && name != "amazon-bedrock" {
        return Err(ProviderError::AuthProfile);
    }
    if (cache.is_some() || websocket.is_some())
        && !matches!(name, "openai-responses" | "subscription-responses")
    {
        return Err(ProviderError::Stream(
            "Responses capability contracts are unsupported by this provider route".into(),
        ));
    }
    match name {
        "amazon-bedrock" => build_bedrock(endpoint, source, model, None, prompt_cache),
        "anthropic" => Ok(Arc::new(
            Anthropic::with_source(
                endpoint
                    .unwrap_or("https://api.anthropic.com/v1/messages")
                    .into(),
                source,
                model,
            )?
            .with_prompt_cache(prompt_cache),
        )),
        "openai-chat" => Ok(Arc::new(OpenAIChat::with_source(
            endpoint
                .unwrap_or("https://api.openai.com/v1/chat/completions")
                .into(),
            source,
            model,
        )?)),
        "openai-responses" | "subscription-responses" => {
            let subscription = name == "subscription-responses";
            let default = if subscription {
                "https://chatgpt.com/backend-api/codex/responses"
            } else {
                "https://api.openai.com/v1/responses"
            };
            let provider = OpenAIResponses::with_source(
                endpoint.unwrap_or(default).into(),
                source,
                model,
                if subscription {
                    Profile::Subscription
                } else {
                    Profile::Api
                },
            )?;
            let provider = match cache {
                Some(contract) => provider
                    .with_cache_contract(contract)
                    .map_err(ProviderError::Stream)?,
                None => provider,
            };
            let provider = match websocket {
                Some(contract) => provider
                    .with_websocket_contract(contract)
                    .map_err(ProviderError::Stream)?,
                None => provider,
            };
            Ok(Arc::new(provider))
        }
        "azure" => {
            let endpoint = endpoint
                .ok_or_else(|| ProviderError::Stream("azure route requires an endpoint".into()))?;
            let api_version =
                std::env::var("AZURE_OPENAI_API_VERSION").unwrap_or_else(|_| "2024-10-21".into());
            Ok(Arc::new(OpenAIChat::with_azure(
                endpoint.into(),
                source,
                model,
                &api_version,
            )?))
        }
        "vertex-anthropic" => {
            let endpoint = endpoint.ok_or_else(|| {
                ProviderError::Stream(
                    "vertex-anthropic route requires a rawPredict endpoint".into(),
                )
            })?;
            Ok(Arc::new(Anthropic::with_vertex_source(
                endpoint.into(),
                source,
                model,
            )?))
        }
        "vertex-gemini" => {
            let endpoint = endpoint.ok_or_else(|| {
                ProviderError::Stream("vertex-gemini route requires a publisher endpoint".into())
            })?;
            Ok(Arc::new(Gemini::with_bearer_source(
                endpoint.into(),
                source,
                model,
            )?))
        }
        "gemini" => {
            let default = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{}:streamGenerateContent",
                model.strip_prefix("models/").unwrap_or(&model)
            );
            Ok(Arc::new(Gemini::with_source(
                endpoint.unwrap_or(&default).into(),
                source,
                model,
            )?))
        }
        _ => Err(ProviderError::Stream("unknown provider".into())),
    }
}
pub fn build_bedrock(
    endpoint: Option<&str>,
    source: Source,
    model: String,
    region: Option<&str>,
    prompt_cache: bool,
) -> Result<Arc<dyn Provider>, ProviderError> {
    let provider = match source {
        Source::Aws {
            region: selected,
            profile,
        } => crate::bedrock::Bedrock::with_chain(
            endpoint.map(str::to_owned),
            model,
            region.unwrap_or(&selected).into(),
            profile,
        )?,
        source => {
            let selected = region
                .map(str::to_owned)
                .or_else(|| {
                    endpoint
                        .and_then(|endpoint| reqwest::Url::parse(endpoint).ok())
                        .and_then(|url| {
                            url.host_str()
                                .and_then(|host| host.strip_prefix("bedrock-runtime."))
                                .and_then(|suffix| suffix.split('.').next())
                                .map(str::to_owned)
                        })
                })
                .or_else(|| std::env::var("AWS_REGION").ok())
                .unwrap_or_else(|| "us-east-1".into());
            crate::bedrock::Bedrock::with_bearer_source(
                endpoint.map(str::to_owned),
                model,
                selected,
                source,
            )?
        }
    };
    Ok(Arc::new(provider.with_prompt_cache(prompt_cache)))
}

/// Consecutive fallback-eligible failures that open a route, and how long a
/// skipped route stays out before it is probed again.
const ROUTE_FAILURE_THRESHOLD: u32 = 3;
const ROUTE_COOLDOWN: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
struct RouteState {
    failures: u32,
    open_until: Option<Instant>,
}

/// Per-engine route health. A provider outage is not per-turn: once a route
/// has failed enough consecutive retryable attempts, later turns should go
/// straight to the fallback instead of paying the same restart cost.
#[derive(Debug)]
pub(crate) struct RouteHealth {
    routes: Mutex<HashMap<String, RouteState>>,
    threshold: u32,
    cooldown: Duration,
}

impl Default for RouteHealth {
    fn default() -> Self {
        Self::with_policy(ROUTE_FAILURE_THRESHOLD, ROUTE_COOLDOWN)
    }
}

impl RouteHealth {
    pub(crate) fn with_policy(threshold: u32, cooldown: Duration) -> Self {
        Self {
            routes: Mutex::new(HashMap::new()),
            threshold: threshold.max(1),
            cooldown,
        }
    }

    fn key(identity: &Identity) -> String {
        format!("{}|{}", identity.protocol, identity.model)
    }

    /// Whether the route is inside its cooldown. An expired window is cleared
    /// here, so the next attempt probes the route instead of skipping forever.
    fn is_open(&self, identity: &Identity) -> bool {
        let now = Instant::now();
        let mut routes = self
            .routes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = routes.get_mut(&Self::key(identity)) else {
            return false;
        };
        match state.open_until {
            Some(until) if until > now => true,
            Some(_) => {
                state.failures = 0;
                state.open_until = None;
                false
            }
            None => false,
        }
    }

    fn success(&self, identity: &Identity) {
        self.routes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&Self::key(identity));
    }

    /// Record one fallback-eligible failure; returns whether it opened the
    /// route. A route that is already open is not extended by another failure.
    fn failure(&self, identity: &Identity) -> bool {
        let now = Instant::now();
        let mut routes = self
            .routes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = routes.entry(Self::key(identity)).or_default();
        state.failures = state.failures.saturating_add(1);
        if state.failures >= self.threshold && state.open_until.is_none() {
            state.open_until = Some(now + self.cooldown);
            true
        } else {
            false
        }
    }
}

pub struct Fallback {
    primary: Arc<dyn Provider>,
    secondary: Arc<dyn Provider>,
    first: Identity,
    second: Identity,
    health: Arc<RouteHealth>,
}
impl Fallback {
    pub fn new(
        primary: Arc<dyn Provider>,
        secondary: Arc<dyn Provider>,
    ) -> Result<Self, ProviderError> {
        Self::with_health(primary, secondary, Arc::new(RouteHealth::default()))
    }

    pub(crate) fn with_health(
        primary: Arc<dyn Provider>,
        secondary: Arc<dyn Provider>,
        health: Arc<RouteHealth>,
    ) -> Result<Self, ProviderError> {
        let first = primary
            .identity()
            .ok_or_else(|| ProviderError::Stream("fallback requires provider identity".into()))?;
        let second = secondary
            .identity()
            .ok_or_else(|| ProviderError::Stream("fallback requires provider identity".into()))?;
        if [&first, &second].iter().any(|identity| {
            identity.model.is_empty()
                || identity.model.len() > 256
                || identity.protocol.is_empty()
                || identity.protocol.len() > 64
        }) {
            return Err(ProviderError::Stream("invalid fallback identity".into()));
        }
        Ok(Self {
            primary,
            secondary,
            first,
            second,
            health,
        })
    }
}
#[async_trait]
impl Provider for Fallback {
    fn with_route_auth(
        &self,
        auth: &crate::model_routes::Auth,
    ) -> Result<Arc<dyn Provider>, ProviderError> {
        Ok(Arc::new(Self::with_health(
            self.primary.with_route_auth(auth)?,
            Arc::clone(&self.secondary),
            Arc::clone(&self.health),
        )?))
    }
    fn with_request_options(
        &self,
        options: crate::request_options::Options,
    ) -> Result<Arc<dyn Provider>, ProviderError> {
        // The host declared these options for the primary model. A secondary
        // model retains its own route/credential and generation defaults.
        Ok(Arc::new(Self::with_health(
            self.primary.with_request_options(options)?,
            Arc::clone(&self.secondary),
            Arc::clone(&self.health),
        )?))
    }
    fn with_input_modalities(
        &self,
        input: Vec<String>,
    ) -> Result<Arc<dyn Provider>, ProviderError> {
        Ok(Arc::new(Self::with_health(
            self.primary.with_input_modalities(input)?,
            Arc::clone(&self.secondary),
            Arc::clone(&self.health),
        )?))
    }
    fn for_model(&self, model: &str) -> Option<Arc<dyn Provider>> {
        let primary = self.primary.for_model(model)?;
        if primary.identity() == self.secondary.identity() {
            return Some(primary);
        }
        Self::with_health(
            primary,
            Arc::clone(&self.secondary),
            Arc::clone(&self.health),
        )
        .ok()
        .map(|provider| Arc::new(provider) as Arc<dyn Provider>)
    }
    fn identity(&self) -> Option<Identity> {
        Some(self.first.clone())
    }
    fn reply_identity(&self, reply: &Reply) -> Option<Identity> {
        // Only this adapter's wrapper is authoritative; provider-reported
        // usage stays nested under `reported` and cannot select a route.
        serde_json::from_value(reply.usage["routing"]["identity"].clone()).ok()
    }
    fn protected_resources(&self) -> Vec<std::path::PathBuf> {
        self.primary
            .protected_resources()
            .into_iter()
            .chain(self.secondary.protected_resources())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
    async fn stream(
        &self,
        request: ModelRequest,
        progress: mpsc::Sender<Value>,
        cancel: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        let mut required = BTreeSet::new();
        for message in &request.messages {
            for block in message
                .content
                .as_array()
                .ok_or_else(|| ProviderError::Stream("invalid routing history".into()))?
            {
                if block["type"] != "provider_opaque" {
                    continue;
                }
                let protocol = block["protocol"]
                    .as_str()
                    .or_else(|| block["provider"].as_str())
                    .ok_or_else(|| {
                        ProviderError::Stream("opaque history lacks protocol binding".into())
                    })?;
                if block["protocol"]
                    .as_str()
                    .zip(block["provider"].as_str())
                    .is_some_and(|(a, b)| a != b)
                {
                    return Err(ProviderError::Stream(
                        "conflicting opaque protocol binding".into(),
                    ));
                }
                let model = block["model"].as_str().ok_or_else(|| {
                    ProviderError::Stream("opaque history lacks model binding".into())
                })?;
                required.insert((protocol.to_owned(), model.to_owned()));
            }
        }
        if required.len() > 1 {
            return Err(ProviderError::Stream(
                "mixed opaque history cannot be routed losslessly".into(),
            ));
        }
        let required = required
            .into_iter()
            .next()
            .map(|(protocol, model)| Identity { protocol, model });
        let pinned = required.is_some();
        let secondary = match required.as_ref() {
            None => false,
            Some(required) if required == &self.first => false,
            Some(required) if required == &self.second => true,
            _ => {
                return Err(ProviderError::Stream(
                    "no configured provider matches opaque history".into(),
                ))
            }
        };
        let budget = Budget::new();
        if secondary {
            let result = scoped_shared(
                budget.clone(),
                3,
                self.secondary.stream(request, progress, cancel),
            )
            .await;
            match &result {
                Ok(_) => self.health.success(&self.second),
                Err(error) if error.can_fallback() => {
                    self.health.failure(&self.second);
                }
                _ => {}
            }
            return finish(
                result,
                &self.second,
                true,
                pinned,
                None,
                budget.used(),
                self.secondary.as_ref(),
                None,
            );
        }
        let can_switch = !pinned || self.first == self.second;
        let primary_open = can_switch && self.health.is_open(&self.first);
        let secondary_open = self.health.is_open(&self.second);
        if primary_open && !secondary_open {
            let result = scoped_shared(
                budget.clone(),
                2,
                self.secondary.stream(request, progress, cancel),
            )
            .await;
            match &result {
                Ok(_) => self.health.success(&self.second),
                Err(error) if error.can_fallback() => {
                    self.health.failure(&self.second);
                }
                _ => {}
            }
            return finish(
                result,
                &self.second,
                true,
                pinned,
                Some("primary route circuit open".into()),
                budget.used(),
                self.secondary.as_ref(),
                Some("skipped_open".into()),
            );
        }
        let result = scoped_shared(
            budget.clone(),
            if can_switch { 1 } else { 3 },
            self.primary
                .stream(request.clone(), progress.clone(), cancel.clone()),
        )
        .await;
        match result {
            Ok(reply) => {
                self.health.success(&self.first);
                finish(
                    Ok(reply),
                    &self.first,
                    false,
                    pinned,
                    None,
                    budget.used(),
                    self.primary.as_ref(),
                    None,
                )
            }
            Err(error) if can_switch && error.can_fallback() && !cancel.is_cancelled() => {
                let opened = self.health.failure(&self.first);
                let reason = error.to_string();
                let result = scoped_shared(
                    budget.clone(),
                    2,
                    self.secondary.stream(request, progress, cancel),
                )
                .await;
                match &result {
                    Ok(_) => self.health.success(&self.second),
                    Err(error) if error.can_fallback() => {
                        self.health.failure(&self.second);
                    }
                    _ => {}
                }
                finish(
                    result,
                    &self.second,
                    true,
                    pinned,
                    Some(reason),
                    budget.used(),
                    self.secondary.as_ref(),
                    opened.then(|| "opened".to_owned()),
                )
            }
            result => finish(
                result,
                &self.first,
                false,
                pinned,
                None,
                budget.used(),
                self.primary.as_ref(),
                None,
            ),
        }
    }
}
#[allow(clippy::too_many_arguments)]
fn finish(
    result: Result<Reply, ProviderError>,
    identity: &Identity,
    secondary: bool,
    pinned: bool,
    reason: Option<String>,
    attempts: usize,
    provider: &dyn Provider,
    health: Option<String>,
) -> Result<Reply, ProviderError> {
    let mut selection = json!({"identity":identity,"route":if secondary{"fallback"}else{"primary"},"opaque_pinned":pinned,"fallback_reason":reason,"http_attempts":attempts,"health":health});
    match result {
        Ok(mut reply) => {
            selection["identity"] = json!(provider.reply_identity(&reply));
            // Merge, do not replace: the billed axes have to stay at the top
            // level, or every priced turn behind a configured fallback reads
            // as zero usage and zero cost.
            let routing = selection.clone();
            reply.usage = match reply.usage {
                serde_json::Value::Object(mut usage) => {
                    usage.insert("routing".into(), routing);
                    serde_json::Value::Object(usage)
                }
                // A provider that answered something other than an object is
                // kept whole rather than dropped; the wrapper is the only
                // honest shape left.
                other => json!({"reported":other,"routing":routing}),
            };
            Ok(reply)
        }
        Err(ProviderError::Interrupted) => Err(ProviderError::Interrupted),
        Err(source) => Err(ProviderError::Routed {
            selection,
            source: Box::new(source),
        }),
    }
}

#[cfg(test)]
mod fallback_route_tests {
    use super::*;
    use crate::protocol::ModelRequest;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicUsize, Ordering};

    enum Failure {
        Silent,
        Partial,
    }

    struct Stub {
        identity: Identity,
        failure: Option<Failure>,
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl Provider for Stub {
        fn identity(&self) -> Option<Identity> {
            Some(self.identity.clone())
        }

        async fn stream(
            &self,
            _request: ModelRequest,
            _progress: mpsc::Sender<Value>,
            _cancel: CancellationToken,
        ) -> Result<Reply, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match &self.failure {
                None => Ok(Reply {
                    content: json!([{ "type": "text", "text": "ok" }]),
                    usage: json!({ "inputTokens": 1, "outputTokens": 1 }),
                    needs_tools: false,
                }),
                Some(Failure::Silent) => Err(ProviderError::ResponseTransport),
                Some(Failure::Partial) => Err(ProviderError::ContinuableTransport {
                    partial: Reply {
                        content: json!([{ "type": "text", "text": "half" }]),
                        usage: Value::Null,
                        needs_tools: false,
                    },
                    unexecuted_calls: 0,
                }),
            }
        }
    }

    fn stub(role: &str, failure: Option<Failure>, calls: Arc<AtomicUsize>) -> Arc<dyn Provider> {
        Arc::new(Stub {
            identity: Identity {
                protocol: "fixture".into(),
                model: role.into(),
            },
            failure,
            calls,
        })
    }

    fn request() -> ModelRequest {
        ModelRequest {
            system: String::new(),
            messages: vec![],
            tools: vec![],
        }
    }

    async fn run(
        primary: Arc<dyn Provider>,
        secondary: Arc<dyn Provider>,
    ) -> Result<Reply, ProviderError> {
        let provider = Fallback::new(primary, secondary).unwrap();
        let (progress, _receiver) = mpsc::channel(8);
        provider
            .stream(request(), progress, CancellationToken::new())
            .await
    }

    /// Cloudflare and gateways cut a stream after the headers but before any
    /// frame. The wrapper must spend its fallback on that, not retry a route
    /// that has already declared it cannot answer.
    #[tokio::test]
    async fn a_silent_response_transport_failure_switches_to_the_fallback() {
        let primary_calls = Arc::new(AtomicUsize::new(0));
        let secondary_calls = Arc::new(AtomicUsize::new(0));
        let reply = run(
            stub("primary", Some(Failure::Silent), primary_calls.clone()),
            stub("secondary", None, secondary_calls.clone()),
        )
        .await
        .unwrap();
        assert_eq!(primary_calls.load(Ordering::SeqCst), 1);
        assert_eq!(secondary_calls.load(Ordering::SeqCst), 1);
        assert_eq!(reply.usage["routing"]["route"], json!("fallback"));
        assert!(reply.usage["routing"]["fallback_reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("response transport failed")));
    }

    #[tokio::test]
    async fn a_primary_success_never_calls_the_fallback() {
        let primary_calls = Arc::new(AtomicUsize::new(0));
        let secondary_calls = Arc::new(AtomicUsize::new(0));
        let reply = run(
            stub("primary", None, primary_calls.clone()),
            stub("secondary", None, secondary_calls.clone()),
        )
        .await
        .unwrap();
        assert_eq!(primary_calls.load(Ordering::SeqCst), 1);
        assert_eq!(secondary_calls.load(Ordering::SeqCst), 0);
        assert_eq!(reply.usage["routing"]["route"], json!("primary"));
    }

    /// Partial output is not a failed attempt; switching models would leave
    /// text the operator already saw attached to a different branch.
    #[tokio::test]
    async fn a_partial_stream_stays_on_its_own_route() {
        let primary_calls = Arc::new(AtomicUsize::new(0));
        let secondary_calls = Arc::new(AtomicUsize::new(0));
        let error = run(
            stub("primary", Some(Failure::Partial), primary_calls.clone()),
            stub("secondary", None, secondary_calls.clone()),
        )
        .await
        .unwrap_err();
        assert_eq!(primary_calls.load(Ordering::SeqCst), 1);
        assert_eq!(secondary_calls.load(Ordering::SeqCst), 0);
        assert!(matches!(
            error,
            ProviderError::Routed { source, .. }
                if matches!(source.as_ref(), ProviderError::ContinuableTransport { .. })
        ));
    }

    fn channel() -> mpsc::Sender<Value> {
        mpsc::channel(8).0
    }

    /// A provider outage is not per-turn: once the primary has failed enough
    /// retryable attempts, later turns go straight to the fallback. The route
    /// is probed again when its cooldown expires instead of staying out.
    #[tokio::test]
    async fn an_open_route_is_skipped_until_its_cooldown_ends() {
        let health = Arc::new(RouteHealth::with_policy(2, Duration::from_millis(60)));
        let primary_calls = Arc::new(AtomicUsize::new(0));
        let secondary_calls = Arc::new(AtomicUsize::new(0));
        let provider = Fallback::with_health(
            stub("primary", Some(Failure::Silent), primary_calls.clone()),
            stub("secondary", None, secondary_calls.clone()),
            Arc::clone(&health),
        )
        .unwrap();
        for _ in 0..2 {
            let reply = provider
                .stream(request(), channel(), CancellationToken::new())
                .await
                .unwrap();
            assert_eq!(reply.usage["routing"]["route"], json!("fallback"));
        }
        assert_eq!(primary_calls.load(Ordering::SeqCst), 2);
        let reply = provider
            .stream(request(), channel(), CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(
            primary_calls.load(Ordering::SeqCst),
            2,
            "open primary is skipped"
        );
        assert_eq!(reply.usage["routing"]["health"], json!("skipped_open"));
        assert_eq!(secondary_calls.load(Ordering::SeqCst), 3);
        tokio::time::sleep(Duration::from_millis(80)).await;
        let reply = provider
            .stream(request(), channel(), CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(
            primary_calls.load(Ordering::SeqCst),
            3,
            "cooldown probes again"
        );
        assert_eq!(reply.usage["routing"]["route"], json!("fallback"));
    }
}
