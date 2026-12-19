//! Serve/acp setup, lifted out of the binary so an in-process caller can
//! build the same Runtime the `serve` subcommand builds.
//!
//! Everything here used to live inside `main.rs`; the paths are unchanged
//! (`miao_engine::…` resolves through the crate self-alias in `lib.rs`).

use miao_engine::{
    credential::{Credential, Source},
    permission::{Mode, Policy},
    provider::Provider,
    runtime::Runtime,
    store::Store,
    tools::Tools,
};
use std::{collections::HashMap, error::Error, sync::Arc};

/// A Runtime configured exactly as the `serve` subcommand configures it.
pub struct Configured {
    pub runtime: crate::runtime::Runtime,
    pub options: HashMap<String, String>,
    pub acp: bool,
}

/// The product's data root: the same directory every channel and install
/// writes, so anything the engine records lands where the rest looks.
pub fn data_home() -> Option<std::path::PathBuf> {
    std::env::var_os("MIAO_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_DATA_HOME").map(|dir| std::path::PathBuf::from(dir).join("miao"))
        })
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|home| std::path::PathBuf::from(home).join(".local/share/miao"))
        })
}

/// The first of miao's own state roots the workspace would swallow, if any.
/// The data home and the storage root live under the user home by default, so
/// a drive-root or home workspace contains them all. The host's global config
/// directory joins them: a workspace that contains it already fails the host
/// files check downstream, and naming it here says why. Project-level config
/// sources are deliberately not counted — a `miao.json` inside the workspace
/// is the operator's own, model-writable by design.
fn workspace_swallows_state(
    workspace: &str,
    options: &HashMap<String, String>,
) -> Option<std::path::PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = data_home() {
        roots.push(home);
    }
    if let Some(root) = miao_engine::placement::storage_root() {
        roots.push(root);
    }
    if let Some(directory) = options.get("--config-dir") {
        roots.push(std::path::PathBuf::from(directory));
    }
    let workspace = miao_engine::placement::plain(std::path::Path::new(workspace));
    roots.into_iter().find(|root| swallows(&workspace, root))
}

/// Whether `root` sits inside the model-writable workspace, compared in the
/// safe direction: Windows spells paths case-insensitively, so the probe folds
/// case there and refuses a workspace that swallows state under any spelling.
fn swallows(workspace: &std::path::Path, root: &std::path::Path) -> bool {
    let root = miao_engine::placement::plain(root);
    if cfg!(windows) {
        root.to_string_lossy()
            .to_lowercase()
            .starts_with(&workspace.to_string_lossy().to_lowercase())
    } else {
        root.starts_with(workspace)
    }
}

/// Where the product keeps credentials when the operator names no source. The
/// single-binary start has no host to pass `--credential-db`, so the engine
/// looks where the product installs write.
fn stored_default() -> Option<std::path::PathBuf> {
    let path = data_home()?.join("miao.db");
    path.is_file().then_some(path)
}

/// The one unexpired credential stored for `integration`. A credential that is
/// expired is skipped rather than used: its owning broker has to refresh it
/// first, and that refusal is the existing, named error.
fn stored_credential(
    path: &std::path::Path,
    integration: &str,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let mut candidates: Vec<crate::credential::Metadata> = crate::credential::list_database(path)?
        .into_iter()
        .filter(|credential| credential.integration == integration && !credential.expired)
        .collect();
    // Several keys for one provider is the operator's own arrangement — the
    // second account is what a per-Session pin selects. Naming no id has to
    // keep working, so the account the store calls `default` answers; only an
    // integration whose accounts are all named is genuinely ambiguous.
    candidates.sort_by(|left, right| {
        let rank =
            |credential: &crate::credential::Metadata| u8::from(credential.label != "default");
        rank(left)
            .cmp(&rank(right))
            .then_with(|| left.id.cmp(&right.id))
    });
    match candidates.len() {
        0 => Err(format!(
            "no unexpired credential is stored for {integration}; pass --credential-id or set an API key"
        )
        .into()),
        _ if candidates[0].label == "default" => Ok(candidates[0].id.clone()),
        1 => Ok(candidates.remove(0).id),
        _ => Err(format!(
            "several unexpired credentials are stored for {integration} and none is the default; pass --credential-id to choose one"
        )
        .into()),
    }
}

/// The configuration sources this start reads, when it names any.
fn config_sources(
    options: &HashMap<String, String>,
) -> Result<Option<Vec<miao_engine::config_derive::Source>>, Box<dyn std::error::Error + Send + Sync>>
{
    let sources = match options.get("--config-sources") {
        Some(plan) => miao_engine::config_derive::plan(plan)?,
        None => match options.get("--config-dir") {
            Some(directory) => vec![miao_engine::config_derive::Source::Dir(
                std::path::PathBuf::from(directory),
            )],
            None => return Ok(None),
        },
    };
    Ok(Some(sources))
}

/// The model the configuration asks for, used when this start names none: a
/// single binary is started from the operator's configuration, not from a host
/// that hands it a model name.
fn configured_model(
    options: &HashMap<String, String>,
) -> Result<Option<String>, Box<dyn std::error::Error + Send + Sync>> {
    let Some(sources) = config_sources(options)? else {
        return Ok(None);
    };
    let documents = miao_engine::config_derive::load(&sources)?;
    Ok(documents.iter().rev().find_map(|document| {
        document
            .value
            .get("model")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    }))
}

/// The transport and endpoint a provider declares in configuration, used when a
/// start names only its model. `--provider` and `--endpoint` still win over it,
/// and an unknown package stays unresolved rather than guessing a protocol.
async fn configured_route(
    options: &HashMap<String, String>,
    provider: Option<&str>,
    model: &str,
) -> Result<Option<(String, Option<String>)>, Box<dyn std::error::Error + Send + Sync>> {
    let Some(provider) = provider else {
        return Ok(None);
    };
    if options.contains_key("--provider") && options.contains_key("--endpoint") {
        return Ok(None);
    }
    let Some(sources) = config_sources(options)? else {
        return Ok(None);
    };
    let documents = miao_engine::config_derive::load(&sources)?;
    let api = documents.iter().rev().find_map(|document| {
        document
            .value
            .get("providers")?
            .get(provider)?
            .get("models")?
            .get(model)?
            .get("api")
            .cloned()
    });
    let Some(api) = api else {
        return Ok(None);
    };
    let Some(transport) = api
        .get("package")
        .and_then(serde_json::Value::as_str)
        .and_then(crate::provider::transport_for_package)
    else {
        return Ok(None);
    };
    let endpoint = api
        .get("url")
        .and_then(serde_json::Value::as_str)
        .map(|url| endpoint_for(url, transport));
    Ok(Some((transport.to_string(), endpoint)))
}

/// The request URL for a transport over the configured base URL.
fn endpoint_for(url: &str, transport: &str) -> String {
    let base = url.trim_end_matches('/');
    match transport {
        "openai-chat" => format!("{base}/chat/completions"),
        "anthropic" => format!("{base}/messages"),
        _ => base.to_string(),
    }
}

/// `fallback_model` from the same configuration chain the route plan reads.
/// The CLI flag wins when both are present; a configuration that names none
/// leaves the provider unwrapped.
fn configured_fallback(
    options: &std::collections::HashMap<String, String>,
) -> Result<Option<String>, Box<dyn std::error::Error + Send + Sync>> {
    if options.contains_key("--fallback-model") {
        return Ok(None);
    }
    let Some(sources) = config_sources(options)? else {
        return Ok(None);
    };
    let documents = miao_engine::config_derive::load(&sources)?;
    Ok(documents.iter().rev().find_map(|document| {
        document
            .value
            .get("fallback_model")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(str::to_owned)
    }))
}

/// The full model list the configuration names, as a generated routes
/// manifest. A standalone start answers the model picker the way the product
/// host answers: every provider entry that carries a transport and an
/// unexpired stored credential contributes its models, and the configured
/// default model's route is the primary. A provider or model without a
/// usable transport or credential steps aside instead of failing the start.
///
/// The manifest lives in one temporary file so a `config_reload` re-reads
/// exactly what startup served; the caller protects the path alongside the
/// credential stores.
pub async fn config_routes_manifest(
    options: &HashMap<String, String>,
    database: Option<&std::path::Path>,
) -> Result<Option<std::path::PathBuf>, Box<dyn Error + Send + Sync>> {
    let Some(database) = database else {
        return Ok(None);
    };
    let Some(sources) = config_sources(options)? else {
        return Ok(None);
    };
    // The default model ref names the primary route the same way the
    // operator's `--model` does.
    let default_model = options
        .get("--model")
        .cloned()
        .or_else(|| configured_model(options).ok().flatten());
    let mut credentials: std::collections::BTreeMap<String, Vec<crate::credential::Metadata>> =
        std::collections::BTreeMap::new();
    for entry in crate::credential::list_database(database)? {
        // A generic chat route carries a key. OAuth grants (ChatGPT, Gemini,
        // Copilot) speak their own transports and wait for their own routes.
        if !entry.expired && entry.kind == "key" {
            credentials
                .entry(entry.integration.clone())
                .or_default()
                .push(entry);
        }
    }
    let normalized = miao_engine::config_derive::normalized_from_sources(&sources)?;
    let providers = match normalized
        .get("providers")
        .and_then(serde_json::Value::as_object)
    {
        Some(map) if !map.is_empty() => map,
        _ => return Ok(None),
    };
    let mut entries = Vec::new();
    for (provider_id, provider) in providers {
        if provider
            .get("disabled")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
        {
            continue;
        }
        let Some(stored) = credentials
            .get(provider_id.as_str())
            .filter(|list| !list.is_empty())
        else {
            continue;
        };
        let models = match provider
            .get("models")
            .and_then(serde_json::Value::as_object)
        {
            Some(map) => map,
            None => continue,
        };
        let provider_api = provider.get("api").filter(|api| !api.is_null());
        for (model_id, model) in models {
            // Mirror the product's picker: a model without tool calling never
            // reaches a coding Session.
            let capabilities = model.get("capabilities");
            if !capabilities
                .and_then(|caps| caps.get("tools"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
            {
                continue;
            }
            let api = model
                .get("api")
                .filter(|api| !api.is_null())
                .or(provider_api);
            let Some(transport) = api
                .and_then(|api| api.get("package"))
                .and_then(serde_json::Value::as_str)
                .and_then(crate::provider::transport_for_package)
            else {
                continue;
            };
            let url = api
                .and_then(|api| api.get("url"))
                .and_then(serde_json::Value::as_str);
            // A base URL is what makes an openai-compatible entry routable;
            // the default-endpoint transports can stand without one.
            if url.is_none() && transport != "anthropic" {
                continue;
            }
            let endpoint = url.map(|url| endpoint_for(url, transport));
            let model_ref = format!("{provider_id}/{model_id}");
            let input = capabilities
                .and_then(|caps| caps.get("input"))
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for (index, credential) in stored.iter().enumerate() {
                let primary = index == 0
                    && default_model
                        .as_deref()
                        .is_some_and(|default| default == model_ref.as_str());
                let id = if index == 0 {
                    model_ref.clone()
                } else {
                    use sha2::Digest;
                    let digest = sha2::Sha256::digest(serde_json::to_vec(&serde_json::json!([
                        provider_id,
                        model_id,
                        credential.id,
                    ]))?);
                    let mut hex = String::with_capacity(digest.len() * 2);
                    for byte in digest {
                        hex.push_str(&format!("{byte:02x}"));
                    }
                    format!("account/{hex}")
                };
                let mut entry = serde_json::json!({
                    "id": id,
                    "provider": transport,
                    "model": model_id,
                    "credential": {
                        "type": "database",
                        "path": database.display().to_string(),
                        "id": credential.id.clone(),
                        "integration": provider_id,
                    },
                    "account": {
                        "id": credential.id.clone(),
                        "model_key": model_ref,
                        "default": index == 0,
                    },
                });
                if let Some(endpoint) = &endpoint {
                    entry["endpoint"] = serde_json::Value::String(endpoint.clone());
                }
                if primary {
                    entry["primary"] = serde_json::Value::Bool(true);
                }
                let limit = model.get("limit");
                let context = limit
                    .and_then(|limit| limit.get("context"))
                    .and_then(serde_json::Value::as_u64);
                let output = limit
                    .and_then(|limit| limit.get("output"))
                    .and_then(serde_json::Value::as_u64);
                if context.is_some() || output.is_some() {
                    entry["limit"] = serde_json::json!({ "context": context, "output": output });
                }
                if !input.is_empty() {
                    entry["input_modalities"] = serde_json::json!(input);
                }
                let variants = route_variants(transport, model_id, model);
                if !variants.is_empty() {
                    entry["variants"] = serde_json::Value::Array(variants);
                }
                entries.push(entry);
            }
        }
    }
    // The credential integrations the configuration does not name still
    // answer the picker the way the product host answers: the catalog
    // snapshot names their transport, endpoint and models, and a stored key
    // credential routes them. Configuration wins where both name a provider.
    if let Some(snapshot) = models_snapshot() {
        let snapshot_providers = match snapshot.as_object() {
            Some(map) => map,
            None => return finish_manifest(entries).await,
        };
        for (provider_id, provider) in snapshot_providers {
            if providers.contains_key(provider_id) {
                continue;
            }
            let Some(stored) = credentials
                .get(provider_id.as_str())
                .filter(|list| !list.is_empty())
            else {
                continue;
            };
            let Some(transport) = provider
                .get("npm")
                .and_then(serde_json::Value::as_str)
                .and_then(crate::provider::transport_for_package)
            else {
                continue;
            };
            let Some(api) = provider.get("api").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let models = match provider
                .get("models")
                .and_then(serde_json::Value::as_object)
            {
                Some(map) => map,
                None => continue,
            };
            for (model_id, model) in models {
                // The snapshot describes modalities instead of capabilities;
                // a model that cannot answer in text never reaches a coding
                // Session.
                let produces_text = model
                    .get("modalities")
                    .and_then(|modalities| modalities.get("output"))
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|outputs| outputs.iter().any(|item| item == "text"));
                if !produces_text {
                    continue;
                }
                let model_ref = format!("{provider_id}/{model_id}");
                let input = model
                    .get("modalities")
                    .and_then(|modalities| modalities.get("input"))
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                for (index, credential) in stored.iter().enumerate() {
                    let primary = index == 0
                        && default_model
                            .as_deref()
                            .is_some_and(|default| default == model_ref);
                    let id = if index == 0 {
                        model_ref.clone()
                    } else {
                        use sha2::Digest;
                        let digest =
                            sha2::Sha256::digest(serde_json::to_vec(&serde_json::json!([
                                provider_id,
                                model_id,
                                credential.id,
                            ]))?);
                        let mut hex = String::with_capacity(digest.len() * 2);
                        for byte in digest {
                            hex.push_str(&format!("{byte:02x}"));
                        }
                        format!("account/{hex}")
                    };
                    let mut entry = serde_json::json!({
                        "id": id,
                        "provider": transport,
                        "model": model_id,
                        "credential": {
                            "type": "database",
                            "path": database.display().to_string(),
                            "id": credential.id.clone(),
                            "integration": provider_id,
                        },
                        "account": {
                            "id": credential.id.clone(),
                            "model_key": model_ref,
                            "default": index == 0,
                        },
                        "endpoint": endpoint_for(api, transport),
                    });
                    if primary {
                        entry["primary"] = serde_json::Value::Bool(true);
                    }
                    let limit = model.get("limit");
                    let context = limit
                        .and_then(|limit| limit.get("context"))
                        .and_then(serde_json::Value::as_u64);
                    let output = limit
                        .and_then(|limit| limit.get("output"))
                        .and_then(serde_json::Value::as_u64);
                    if context.is_some() || output.is_some() {
                        entry["limit"] =
                            serde_json::json!({ "context": context, "output": output });
                    }
                    if !input.is_empty() {
                        entry["input_modalities"] = serde_json::json!(input);
                    }
                    let variants = route_variants(transport, model_id, model);
                    if !variants.is_empty() {
                        entry["variants"] = serde_json::Value::Array(variants);
                    }
                    entries.push(entry);
                }
            }
        }
    }
    finish_manifest(entries).await
}

/// Publish the manifest when the derivation found anything routable.
async fn finish_manifest(
    entries: Vec<serde_json::Value>,
) -> Result<Option<std::path::PathBuf>, Box<dyn Error + Send + Sync>> {
    if entries.is_empty() {
        return Ok(None);
    }
    let path = std::env::temp_dir().join(format!("miao-routes-{}.json", std::process::id()));
    tokio::fs::write(&path, serde_json::to_vec(&entries)?).await?;
    Ok(Some(path))
}

fn model_supports_reasoning(model_id: &str, model: &serde_json::Value) -> bool {
    if model
        .get("capabilities")
        .and_then(|caps| caps.get("reasoning"))
        .and_then(serde_json::Value::as_bool)
        == Some(true)
    {
        return true;
    }
    if model
        .get("reasoning")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
    {
        return true;
    }
    let lower = model_id.to_ascii_lowercase();
    let tail = lower.rsplit('/').next().unwrap_or(lower.as_str());
    tail.starts_with("gpt-5")
        || tail.starts_with("o1")
        || tail.starts_with("o3")
        || tail.starts_with("o4")
        || tail.contains("reasoner")
        || tail.contains("thinking")
        || tail.contains("deepseek-r1")
        || tail.contains("deepseek-v3.2")
        || tail.contains("deepseek-v4")
        || tail.contains("claude-sonnet-4")
        || tail.contains("claude-opus-4")
        || tail.contains("claude-3-7")
        || tail.contains("claude-3.7")
        || tail.contains("gemini-2.5")
        || tail.contains("gemini-3")
        || tail.contains("qwen3")
        || tail.contains("qwq")
        || tail.contains("glm-4.5")
        || tail.contains("glm-4.6")
        || tail.contains("glm-5")
        || tail.contains("minimax-m2")
        || tail.contains("minimax-m3")
        || tail.contains("doubao-seed")
        || tail.contains("kimi-k2")
        || tail.contains("grok-3")
        || tail.contains("grok-4")
}

/// Derive reasoning-effort variants for a route from explicit model config or
/// transport defaults when the model supports reasoning.
fn route_variants(
    transport: &str,
    model_id: &str,
    model: &serde_json::Value,
) -> Vec<serde_json::Value> {
    if let Some(configured) = model
        .get("variants")
        .and_then(serde_json::Value::as_array)
        .filter(|list| !list.is_empty())
    {
        let mut out = Vec::new();
        for item in configured {
            let Some(id) = item
                .get("id")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
            else {
                continue;
            };
            let mut variant = serde_json::json!({ "id": id });
            if let Some(body) = item.get("body").and_then(serde_json::Value::as_object) {
                variant["body"] = serde_json::Value::Object(body.clone());
            }
            if let Some(headers) = item.get("headers").and_then(serde_json::Value::as_object) {
                variant["headers"] = serde_json::Value::Object(headers.clone());
            }
            out.push(variant);
        }
        if !out.is_empty() {
            return out;
        }
    }

    if !model_supports_reasoning(model_id, model) {
        return Vec::new();
    }

    match transport {
        "openai-responses" | "subscription-responses" => vec![
            serde_json::json!({ "id": "low", "body": { "reasoning": { "effort": "low" } } }),
            serde_json::json!({ "id": "medium", "body": { "reasoning": { "effort": "medium" } } }),
            serde_json::json!({ "id": "high", "body": { "reasoning": { "effort": "high" } } }),
            serde_json::json!({ "id": "xhigh", "body": { "reasoning": { "effort": "xhigh" } } }),
        ],
        "anthropic" => vec![
            serde_json::json!({ "id": "low", "body": { "thinking": { "type": "enabled", "budget_tokens": 4096 } } }),
            serde_json::json!({ "id": "medium", "body": { "thinking": { "type": "enabled", "budget_tokens": 10000 } } }),
            serde_json::json!({ "id": "high", "body": { "thinking": { "type": "enabled", "budget_tokens": 24000 } } }),
            serde_json::json!({ "id": "max", "body": { "thinking": { "type": "enabled", "budget_tokens": 48000 } } }),
        ],
        "gemini" => vec![
            serde_json::json!({ "id": "low", "body": { "generationConfig": { "thinkingConfig": { "thinkingBudget": 2048 } } } }),
            serde_json::json!({ "id": "medium", "body": { "generationConfig": { "thinkingConfig": { "thinkingBudget": 8192 } } } }),
            serde_json::json!({ "id": "high", "body": { "generationConfig": { "thinkingConfig": { "thinkingBudget": 24576 } } } }),
        ],
        "openai-chat" => vec![
            serde_json::json!({ "id": "low", "body": { "reasoning_effort": "low" } }),
            serde_json::json!({ "id": "medium", "body": { "reasoning_effort": "medium" } }),
            serde_json::json!({ "id": "high", "body": { "reasoning_effort": "high" } }),
        ],
        _ => Vec::new(),
    }
}

/// The provider catalog snapshot the product ships and caches, in the order
/// the TS catalog service reads them: an explicit path, a snapshot beside the
/// engine binary, the installer's shipped copy, then the user cache.
fn models_snapshot() -> Option<Arc<serde_json::Value>> {
    // One source for the manifest derivation and the picker's provider
    // directory, so they cannot disagree about what exists.
    crate::model_catalog::models_snapshot()
}

/// Test and diagnostic access to the generated manifest derivation.
pub mod test_support {
    pub use super::config_routes_manifest;
}

/// The operator's context limits: the flag a product spawner fills in when it
/// translated the knob, otherwise the environment variable the knob is
/// documented under.
///
/// Reading the variable in the engine keeps `serve`, `acp` and a host that runs
/// a prompt headlessly honest about it, instead of only the one spawner that
/// happened to translate it into a flag.
fn context_limits_from(
    flag: Option<&str>,
    environment: Option<&str>,
) -> Result<
    Option<miao_engine::context_trigger::ContextLimits>,
    Box<dyn std::error::Error + Send + Sync>,
> {
    let Some(json) = flag.or(environment) else {
        return Ok(None);
    };
    miao_engine::context_trigger::ContextLimits::from_wire(json)
        .map(Some)
        .map_err(|error| error.into())
}

/// The operator's `engine.context_limits` from the merged configuration, used
/// when neither `--context-limits` nor `MIAO_CONTEXT_LIMITS` named one. The
/// engine reads the same sources it already uses for routes and agents, so a
/// configuration-only start honors the compaction trigger instead of silently
/// ignoring it.
fn configured_context_limits(
    options: &HashMap<String, String>,
) -> Result<
    Option<miao_engine::context_trigger::ContextLimits>,
    Box<dyn std::error::Error + Send + Sync>,
> {
    let Some(sources) = config_sources(options)? else {
        return Ok(None);
    };
    let normalized = miao_engine::config_derive::normalized_from_sources(&sources)?;
    let Some(value) = normalized
        .get("engine")
        .and_then(|engine| engine.get("context_limits"))
    else {
        return Ok(None);
    };
    let json = serde_json::to_string(value)?;
    miao_engine::context_trigger::ContextLimits::from_wire(&json)
        .map(Some)
        .map_err(|error| format!("engine.context_limits: {error}").into())
}

/// VAL-04: the mechanisms this start keeps. Absent configuration is the
/// baseline — every mechanism enabled — so only an ablation arm names anything.
fn optimizations_from(
    flag: Option<&str>,
    environment: Option<&str>,
) -> Result<miao_engine::optimization::Optimizations, Box<dyn std::error::Error + Send + Sync>> {
    let Some(json) = flag.or(environment) else {
        return Ok(miao_engine::optimization::Optimizations::defaults());
    };
    miao_engine::optimization::Optimizations::from_wire(json).map_err(|error| error.into())
}

pub async fn configure(args: &[String]) -> Result<Configured, Box<dyn Error + Send + Sync>> {
    let mode = args.first().map(String::as_str);
    if !matches!(mode, Some("serve" | "acp")) {
        eprintln!(
            "Usage: miao-engine serve --db PATH --workspace PATH [--model MODEL] [--provider anthropic|openai-chat|openai-responses|subscription-responses|gemini|amazon-bedrock] [--endpoint URL] [--policy PATH] [--agent-config PATH | --agent-name NAME] [--config-dir PATH] [--mode read-only|workspace] [--permission-root-db PATH --permission-project ID] [--verify-command COMMAND] [--prompt-cache on|off] [--responses-cache-contract JSON] [--responses-websocket-contract JSON] [--tool-disclosure full|compact] [--mcp-disclosure off|threshold|always [--mcp-disclosure-allowlist ALIAS,...]] [--lsp-diagnostics on|off] [--codegraph on|off] [--context-limits JSON] [--optimizations JSON] [--http ADDR [--http-token TOKEN]]\n       miao-engine acp --db PATH --workspace PATH [--model MODEL] [--provider ...] [--endpoint URL] [--policy PATH] [--agent-config PATH] [--config-dir PATH] [--mode read-only|workspace] [--permission-root-db PATH --permission-project ID] [--verify-command COMMAND] [--prompt-cache on|off] [--responses-cache-contract JSON] [--responses-websocket-contract JSON] [--tool-disclosure full|compact] [--mcp-disclosure off|threshold|always [--mcp-disclosure-allowlist ALIAS,...]] [--lsp-diagnostics on|off]\n       miao-engine export --db PATH --session ID [--after CURSOR]\n       miao-engine config explain --config-dir PATH | --config-sources JSON|-\n       miao-engine doctor [--db PATH]\n       miao-engine retention --db PATH [--session ID] [--apply]\n       miao-engine permissions --db PATH --project ID [--directory PATH [--workspace-id ID]]\n       miao-engine permission-source --db PATH --project ID --directory PATH\nUse ANTHROPIC_API_KEY, OPENAI_API_KEY or GEMINI_API_KEY for the selected provider. Bedrock uses AWS_BEARER_TOKEN_BEDROCK or the AWS SDK credential chain (--aws-region/--aws-profile). An explicit engine database is required."

        );
        std::process::exit(2);
    }
    let acp = mode == Some("acp");
    let mut options = parse_options(&args[1..])?;
    // The native single-binary start has no host to materialize a route
    // manifest, so the engine derives one from the operator's config and the
    // product credential store — the same plan the product's shim used to
    // build. An explicit `--model` or `--provider` keeps the operator's own
    // single-route selection, and a manifest the host passed wins outright.
    let mut generated_routes = None;
    if !options.contains_key("--model-routes-config")
        && !options.contains_key("--model")
        && !options.contains_key("--provider")
    {
        if let Some(sources) = config_sources(&options)? {
            match miao_engine::native_routes::materialize(&sources, stored_default().as_deref()) {
                Ok(Some(path)) => {
                    options.insert("--model-routes-config".into(), path.display().to_string());
                    generated_routes = Some(sources);
                }
                Ok(None) => {}
                Err(error) => eprintln!("miao-engine native routes: {error}"),
            }
        }
    }
    if options.contains_key("--permission-root-db") != options.contains_key("--permission-project")
    {
        return Err(
            "--permission-root-db and --permission-project must be selected together".into(),
        );
    }
    let db = options.get("--db").ok_or("--db is required")?;
    let workspace = options
        .get("--workspace")
        .ok_or("--workspace is required")?;
    // One directory, one Location: the workspace string reaches
    // engine_location.root, the tools' working directory, and every permission
    // boundary, so it is normalised once here instead of spelled differently
    // at each consumer. CFG-06.
    let workspace = miao_engine::placement::identity(std::path::Path::new(workspace))
        .display()
        .to_string();
    // A workspace that swallows miao's own state (a drive root, the user's
    // home) makes every downstream "host config must be outside model-writable
    // workspace" check fail in turn, and they fail for a real reason: a model
    // serving from here could read the credential store and rewrite the
    // routes, hooks, permission grants and session history this start depends
    // on. Refuse once, at the gate, with the collision and the fix named.
    if let Some(state) = workspace_swallows_state(&workspace, &options) {
        let state = state.display();
        return Err(format!(
            "workspace {workspace} contains miao's own state ({state}); a model serving from it could read the credential store and rewrite miao's configuration and session history. Start in a project directory instead: cd there, or pass --workspace with a project path."
        )
        .into());
    }
    let unmodeled = !options.contains_key("--model") && configured_model(&options)?.is_none();
    // A first start with nothing configured anywhere is onboarding, not an
    // error: the engine still serves its catalogs and the key storage the
    // picker drives, and the sentinel provider answers every prompt with the
    // same words the startup failure used to carry. Once a model is
    // configured, this start resolves exactly as it always has.
    let (provider, provider_name, source, endpoint) = if unmodeled {
        (
            Arc::new(UnmodeledProvider) as Arc<dyn Provider>,
            String::new(),
            Source::Static(Credential::key(String::new())),
            None,
        )
    } else {
        let model = match options.get("--model") {
            Some(model) => model.clone(),
            None => configured_model(&options)?
                .expect("a configured model exists when this start is modeled"),
        };
        resolve_provider(&options, model).await?
    };
    // An explicit flag wins over both the entry default and the policy file,
    // so an operator can keep a shared policy and pick the mode per launch.
    let mode = match options.get("--mode").map(String::as_str) {
        None => None,
        Some("read-only" | "read_only") => Some(Mode::ReadOnly),
        Some("workspace") => Some(Mode::Workspace),
        Some(other) => {
            return Err(
                format!("unknown --mode `{other}`, expected read-only or workspace").into(),
            );
        }
    };
    // A launch-wide permission relaxation: asks the default or ordered policy
    // raises settle through the classifier instead of a host approval. The
    // value is a spelling choice (`--auto-approve`, no value), not a level.
    let auto_approve = match options.get("--auto-approve").map(String::as_str) {
        None => false,
        Some("") | Some("true") | Some("on") => true,
        Some("false") | Some("off") => false,
        Some(other) => {
            return Err(
                format!("unknown --auto-approve value `{other}`, expected true or false").into(),
            );
        }
    };
    // Where the base policy comes from. Kept for the process lifetime so
    // `config_reload` derives it from exactly the sources startup used.
    let policy_origin = if let Some(path) = options.get("--policy") {
        miao_engine::config_derive::PolicyOrigin::File(path.into())
    } else if let Some(json) = options.get("--config-sources") {
        // The host forwards the ordered config source plan it resolved for
        // this Location, so the project chain overrides the global directory
        // exactly the way the product applies them. The plan supersedes the
        // single-directory fallback, which only sees the global files.
        miao_engine::config_derive::PolicyOrigin::Sources(miao_engine::config_derive::plan(json)?)
    } else if let Some(directory) = options.get("--config-dir") {
        // No explicit operator policy: derive the product policy from the
        // config directory and the environment the host forwarded, the way
        // the product used to before materializing a temporary file.
        miao_engine::config_derive::PolicyOrigin::Directory(directory.into())
    } else {
        miao_engine::config_derive::PolicyOrigin::Entry { acp }
    };
    let policy = Policy::new(policy_origin.derive(mode, auto_approve)?)?;
    // VAL-04: which optimization mechanisms this start keeps. Absent
    // configuration is the baseline — every mechanism enabled — so an
    // unconfigured start behaves exactly as before and only an ablation arm
    // states what it removes.
    let optimizations = optimizations_from(
        options.get("--optimizations").map(String::as_str),
        std::env::var(miao_engine::optimization::Optimizations::ENVIRONMENT)
            .ok()
            .as_deref(),
    )?;
    let mut tools = Tools::new(workspace)
        .await?
        .with_minimal_reads(
            optimizations.enabled(miao_engine::optimization::Mechanism::MinimalReads),
        )
        .with_workspace_instructions(
            match options.get("--workspace-instructions").map(String::as_str) {
                None | Some("true") => true,
                Some("false") => false,
                Some(_) => return Err("--workspace-instructions must be true or false".into()),
            },
        )
        .with_process_runner(std::env::current_exe()?)
        .with_edit_recovery(match options.get("--edit-recovery").map(String::as_str) {
            None | Some("on") => true,
            Some("off") => false,
            Some(_) => return Err("--edit-recovery must be on or off".into()),
        })
        .with_short_anchors(match options.get("--short-anchors").map(String::as_str) {
            None | Some("on") => true,
            Some("off") => false,
            Some(_) => return Err("--short-anchors must be on or off".into()),
        })
        .with_batch_edit(match options.get("--batch-edit").map(String::as_str) {
            None | Some("on") => true,
            Some("off") => false,
            Some(_) => return Err("--batch-edit must be on or off".into()),
        })
        .with_lsp_diagnostics(match options.get("--lsp-diagnostics").map(String::as_str) {
            None | Some("on") => true,
            Some("off") => false,
            Some(_) => return Err("--lsp-diagnostics must be on or off".into()),
        })
        .with_codegraph(match options.get("--codegraph").map(String::as_str) {
            None | Some("on") => true,
            Some("off") => false,
            Some(_) => return Err("--codegraph must be on or off".into()),
        });
    let mut route_limits = miao_engine::model_routes::RouteLimits::default();
    let mut model_origin = None;
    // An operator who names a route, a transport, a model, or a credential
    // source has said exactly what this start serves; the generated manifest
    // is for the standalone start that only names configuration.
    let operator_named_route = [
        "--model-routes-config",
        "--model",
        "--provider",
        "--endpoint",
        "--credential-db",
        "--auth-file",
        "--credential-id",
        "--credential-integration",
        "--credential-socket",
    ]
    .iter()
    .any(|flag| options.contains_key(*flag));
    // The store a key stored while this engine runs lands in, named whether or
    // not the file exists yet: onboarding stores the first key after startup,
    // and the reload that follows has to find it.
    let credential_db = options
        .get("--credential-db")
        .map(std::path::PathBuf::from)
        .or_else(|| data_home().map(|home| home.join("miao.db")));
    let provider = if let Some(path) = options.get("--model-routes-config") {
        let path = tokio::fs::canonicalize(path).await?;
        let workspace = std::path::PathBuf::from(tools.location());
        // Keep the unrouted provider: a reload layers the new manifest over
        // exactly this base instead of re-deriving the operator's flags.
        let base = provider;
        let (provider, route_limits_new) =
            miao_engine::model_routes::load(&path, &workspace, base.clone())
                .await
                .map_err(|error| -> Box<dyn std::error::Error + Send + Sync> {
                    error.to_string().into()
                })?;
        tools = tools.with_protected_resource(&path);
        route_limits = route_limits_new;
        model_origin = Some(match generated_routes {
            // A manifest this start derived itself is re-derived on reload, so
            // a key stored afterwards is served without restarting the engine.
            Some(sources) => miao_engine::model_routes::Origin::Derived {
                base,
                sources,
                credential_db: credential_db.clone(),
                workspace,
            },
            // A manifest the host wrote is the host's to rewrite.
            None => miao_engine::model_routes::Origin::File {
                base,
                path,
                workspace,
            },
        });
        provider
    } else if !operator_named_route {
        let workspace = std::path::PathBuf::from(tools.location());
        // Even when nothing is routable yet the origin is recorded: the first
        // key, stored while this engine runs, becomes a route on reload.
        let derived = miao_engine::model_routes::Origin::Derived {
            base: provider.clone(),
            sources: config_sources(&options)?.unwrap_or_default(),
            credential_db: credential_db.clone(),
            workspace: workspace.clone(),
        };
        // The picker should answer with every configured model, the way the
        // product host answers. A manifest that cannot be derived or loaded
        // keeps the single configured provider: a degraded list beats a
        // start that refuses.
        match config_routes_manifest(&options, stored_default().as_deref()).await {
            Ok(Some(path)) => {
                let base = provider.clone();
                match miao_engine::model_routes::load(&path, &workspace, base.clone()).await {
                    Ok((routed, limits)) => {
                        tools = tools.with_protected_resource(&path);
                        route_limits = limits;
                        model_origin = Some(miao_engine::model_routes::Origin::File {
                            base,
                            path,
                            workspace,
                        });
                        routed
                    }
                    Err(error) => {
                        eprintln!(
                            "miao-engine generated model routes unavailable: {error}; serving only the configured model"
                        );
                        model_origin = Some(derived);
                        provider
                    }
                }
            }
            Ok(None) => {
                model_origin = Some(derived);
                provider
            }
            Err(error) => {
                eprintln!(
                    "miao-engine generated model routes unavailable: {error}; serving only the configured model"
                );
                model_origin = Some(derived);
                provider
            }
        }
    } else {
        provider
    };
    if provider_name == "amazon-bedrock" {
        miao_engine::bedrock::validate_credential_paths(
            provider.protected_resources(),
            std::path::Path::new(tools.location()),
        )
        .await?;
    }
    if let Some(path) = source.path() {
        if policy.process_enabled() && path.starts_with(std::path::Path::new(tools.location())) {
            return Err("process-enabled credential sources must be outside workspace".into());
        }
        tools = tools.with_protected_resource(path);
    }
    // The five host files that carry context sources, skills, references,
    // hooks and formatters. One origin records their canonical paths, so a
    // reload reads exactly what startup read; one derive validates all of them
    // before any is applied.
    let context_origin = miao_engine::config_derive::ContextOrigin {
        sources: canonical_option(&options, "--context-config").await?,
        skills: canonical_option(&options, "--skills-config").await?,
        references: canonical_option(&options, "--references-config").await?,
        hooks: canonical_option(&options, "--hooks-config").await?,
        formatter: canonical_option(&options, "--formatter-config").await?,
    };
    for path in context_origin.files() {
        tools = tools.with_protected_resource(&path);
    }
    context_origin
        .derive(std::path::Path::new(tools.location()))?
        .apply(&tools);
    tools =
        tools.with_compact_disclosure(match options.get("--tool-disclosure").map(String::as_str) {
            None | Some("full") => false,
            Some("compact") => true,
            Some(_) => return Err("--tool-disclosure must be full or compact".into()),
        });
    let mcp_disclosure = match options.get("--mcp-disclosure").map(String::as_str) {
        None => crate::mcp::Disclosure::default(),
        Some("off") => crate::mcp::Disclosure::Off,
        Some("threshold") => crate::mcp::Disclosure::default(),
        Some("always") => crate::mcp::Disclosure::Always,
        Some(_) => return Err("--mcp-disclosure must be off, threshold or always".into()),
    };
    let mcp_disclosure_allowlist: Vec<String> = options
        .get("--mcp-disclosure-allowlist")
        .map(|list| {
            list.split(',')
                .map(str::trim)
                .filter(|alias| !alias.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if mcp_disclosure != crate::mcp::Disclosure::Off && !mcp_disclosure_allowlist.is_empty() {
        for alias in &mcp_disclosure_allowlist {
            if alias.contains(char::is_whitespace) {
                return Err("--mcp-disclosure-allowlist entries must be bare aliases".into());
            }
        }
    }
    tools = tools.with_mcp_disclosure(mcp_disclosure, mcp_disclosure_allowlist);
    // Worker, MCP and LSP startup are independent: each validates its own
    // manifest and connects or spawns its own children, sharing only the
    // workspace path. Sequential awaits meant a slow MCP handshake delayed the
    // LSP registry and vice versa. Results are still applied in the original
    // order below, so the first reported failure and the tool attachments are
    // the same as before.
    let location = std::path::PathBuf::from(tools.location());
    let (worker, mcp, lsp) = tokio::join!(
        connect_worker(options.get("--worker-config").cloned(), location.clone()),
        connect_mcp(
            options.get("--mcp-config").cloned(),
            std::env::var_os("MIAO_ENGINE_MCP_SERVERS")
                .map(|raw| raw.to_string_lossy().into_owned()),
            policy.mcp_enabled(),
            location.clone(),
        ),
        connect_lsp(
            options.get("--lsp-config").cloned(),
            options.get("--config-sources").cloned(),
            options.get("--config-dir").cloned(),
            location,
        ),
    );
    if let Some((path, registry)) = worker? {
        tools = tools.with_protected_resource(&path).with_worker(registry);
    }
    let (mcp_registry, mcp_origin, mcp_manifest) = mcp?;
    if let Some(path) = mcp_manifest {
        tools = tools.with_protected_resource(&path);
    }
    if let Some(registry) = mcp_registry {
        registry.start_watchers();
        tools = tools.with_mcp(registry);
    }
    let (lsp_registry, lsp_manifest, lsp_origin) = lsp?;
    if let Some(path) = lsp_manifest {
        tools = tools.with_protected_resource(&path);
    }
    if let Some(registry) = lsp_registry {
        tools = tools.with_lsp(registry);
    }
    let mut acp_dirs: Vec<std::path::PathBuf> = miao_engine::config_scope::managed_dir()
        .into_iter()
        .collect();
    if let Some(dir) = options.get("--config-dir") {
        acp_dirs.push(std::path::PathBuf::from(dir));
    }
    let acp_registry = miao_engine::acp_client::Registry::load_dirs(&acp_dirs);
    if !acp_registry.is_empty() {
        tools = tools.with_acp(Arc::new(acp_registry));
    }
    let replay = options
        .get("--tool-replay")
        .map(|file| {
            if std::path::Path::new(db).exists() {
                return Err(miao_engine::protocol::Error::Invalid(
                    "native tool replay requires a fresh diagnostic database".into(),
                ));
            }
            miao_engine::tool_replay::ToolReplay::load(std::path::Path::new(file))
        })
        .transpose()?;
    let context_limits = match context_limits_from(
        options.get("--context-limits").map(String::as_str),
        std::env::var("MIAO_CONTEXT_LIMITS").ok().as_deref(),
    )? {
        Some(limits) => Some(limits),
        None => configured_context_limits(&options)?,
    };
    let default_agent = options
        .get("--agent-config")
        .map(|file| {
            if std::fs::metadata(file)?.len() > 4 * 1024 * 1024 {
                return Err(miao_engine::protocol::Error::Invalid(
                    "agent manifest exceeds 4 MiB".into(),
                ));
            }
            let agent: miao_engine::session_agent::AgentManifest =
                serde_json::from_slice(&std::fs::read(file)?)?;
            agent.validate()?;
            Ok::<_, miao_engine::protocol::Error>(agent)
        })
        .transpose()?;
    let default_agent = match (default_agent, options.get("--agent-name")) {
        (Some(_), Some(_)) => {
            return Err("--agent-config and --agent-name select the default agent twice".into());
        }
        (Some(agent), None) => Some(agent),
        (None, Some(name)) => {
            let Some(sources) = config_sources(&options)? else {
                return Err(
                    "--agent-name needs the configuration (--config-dir or --config-sources)"
                        .into(),
                );
            };
            let normalized = miao_engine::config_derive::normalized_from_sources(&sources)?;
            let providers = normalized
                .get("providers")
                .and_then(serde_json::Value::as_object)
                .cloned()
                .unwrap_or_default();
            let entry = normalized
                .get("agents")
                .and_then(|agents| agents.get(name))
                .ok_or_else(|| format!("no agent named {name} in the merged configuration"))?;
            let model = miao_engine::config_v1::agent_model_binding(entry, &providers)?;
            Some(miao_engine::config_v1::agent_manifest(name, entry, model)?)
        }
        (None, None) => None,
    };
    let runtime = match (
        options.get("--permission-root-db"),
        options.get("--permission-project"),
    ) {
        (Some(root), Some(project)) => {
            if replay.is_some() {
                return Err(
                    "shared permissions cannot use a fresh diagnostic replay database".into(),
                );
            }
            if !tokio::fs::metadata(root).await?.is_file() {
                return Err(
                    "shared permission selection requires an existing Root database".into(),
                );
            }
            let authority = miao_engine::permission_project::Authority::open(root).await?;
            let context = authority
                .project(project.clone())?
                .context(tools.location(), None)
                .await?;
            let source = Store::open(db).await?;
            let binding = context.bind_handoff(&source).await?;
            Runtime::with_shared_permissions_and_agent(
                binding,
                provider,
                tools,
                policy,
                default_agent,
            )
            .await?
        }
        (None, None) => {
            Runtime::with_policy_agent_and_tool_replay(
                Store::open(db).await?,
                provider,
                tools,
                policy,
                replay,
                default_agent,
            )
            .await?
        }
        _ => {
            return Err(
                "--permission-root-db and --permission-project must be selected together".into(),
            );
        }
    };
    // The same store this start read its routes from, so a host can ask which
    // providers hold an account without holding a route.
    runtime.set_credential_db(
        options
            .get("--credential-db")
            .map(std::path::PathBuf::from)
            .or_else(stored_default),
    );
    if let Some(limits) = context_limits {
        runtime.set_context_limits(Some(limits)).await;
    }
    // The mechanisms this start keeps. Set here, before the first drain, so
    // every run in this Location reads the same arm.
    runtime.set_optimizations(optimizations);
    // Turn-boundary memory auto-extraction. Missing or malformed flags fall
    // back to the defaults: an optional enrichment never refuses a start.
    runtime.set_memory_auto_extract(miao_engine::memory::AutoExtract::from_flags(
        options.get("--memory-auto-extract").map(String::as_str),
        options
            .get("--memory-auto-extract-every-turns")
            .map(String::as_str),
    ));
    if let Some(origin) = &lsp_origin {
        runtime.set_lsp_origin(origin.clone()).await;
    }
    if let Some(origin) = &mcp_origin {
        runtime.set_mcp_origin(origin.clone()).await;
    }
    // The origin is recorded even when it names no file: the context section
    // is then supported and simply has nothing to derive.
    runtime.set_context_origin(context_origin.clone()).await;
    // The rates are derived once here, from the same configuration the agent
    // and MCP sections come from, so a turn only prices its own tokens.
    if let Some(sources) = config_sources(&options)? {
        let normalized = miao_engine::config_derive::normalized_from_sources(&sources)?;
        runtime
            .set_prices(miao_engine::pricing::Table::from_config(&normalized))
            .await;
    }
    if let Some(origin) = &model_origin {
        runtime.set_model_origin(origin.clone()).await?;
    }
    runtime
        .set_policy_origin(policy_origin.clone(), mode, auto_approve)
        .await;
    // No host watches these files in the standalone entry, so the engine polls
    // them itself; a hosted engine gets an explicit `config_reload`. Both
    // origins contribute: one reload re-derives every section from its source.
    let watched = {
        let mut files = policy_origin.files();
        if let Some(origin) = &lsp_origin {
            files.extend(origin.files());
        }
        if let Some(origin) = &mcp_origin {
            files.extend(origin.files());
        }
        if let Some(path) = model_origin.as_ref().and_then(|origin| origin.path()) {
            files.push(path.to_path_buf());
        }
        files.extend(context_origin.files());
        files.sort();
        files.dedup();
        files
    };
    if !watched.is_empty() {
        watch_config(runtime.clone(), watched);
    }
    runtime.set_route_limits(route_limits).await;
    let roles = miao_engine::roles::Bindings {
        summarize: options.get("--role-summarize").cloned(),
        retrieve: options.get("--role-retrieve").cloned(),
        verify: options.get("--role-verify").cloned(),
    };
    if roles.summarize.is_some() || roles.retrieve.is_some() || roles.verify.is_some() {
        runtime.set_role_bindings(roles).await;
    }
    runtime
        .verify_with(options.get("--verify-command").cloned())
        .await;
    // Warm the configured provider endpoints while the host finishes starting.
    // The warmup is detached on purpose: no start path awaits it, a failed
    // handshake is dropped, and loopback endpoints are skipped because they are
    // already local and a local fixture must not see traffic it did not ask for.
    let mut endpoints = endpoint.iter().cloned().collect::<Vec<_>>();
    endpoints.extend(options.get("--fallback-endpoint").cloned());
    if let Some(origin) = &model_origin {
        endpoints.extend(origin.endpoints().await);
    }
    let warm = miao_engine::prewarm::targets(endpoints)
        .into_iter()
        .filter(|url| !miao_engine::prewarm::is_loopback(url))
        .collect::<Vec<_>>();
    if !warm.is_empty() {
        let _prewarm = miao_engine::prewarm::spawn(warm);
    }
    Ok(Configured {
        runtime,
        options,
        acp,
    })
}

/// Resolve the model's provider, credential source and endpoint: the whole
/// chain a modeled start runs before its transport is built. Kept apart from
/// `configure` so an unmodeled start (`UnmodeledProvider`) skips it
/// wholesale instead of threading an absent model through it.
async fn resolve_provider(
    options: &HashMap<String, String>,
    model: String,
) -> Result<(Arc<dyn Provider>, String, Source, Option<String>), Box<dyn Error + Send + Sync>> {
    // A `provider/model` value also names the host-side provider, which is what a
    // credential is stored under: `volcengine/deepseek-v4-1` bills the volcengine
    // credential even though the transport underneath is OpenAI-compatible.
    let model_provider = model
        .split_once('/')
        .map(|(prefix, _)| prefix.to_owned())
        .filter(|prefix| !prefix.is_empty());
    let bare_model = match model.split_once('/') {
        Some((_, bare)) => bare.to_owned(),
        None => model.to_owned(),
    };
    // Naming only the model is enough: the transport and endpoint then come from
    // the provider's entry in configuration, exactly where the product's route
    // plan read them.
    let configured = configured_route(options, model_provider.as_deref(), &bare_model).await?;
    let provider_name = options
        .get("--provider")
        .map(String::as_str)
        .map(str::to_owned)
        .or_else(|| configured.as_ref().map(|(transport, _)| transport.clone()))
        .unwrap_or_else(|| "anthropic".to_string());
    let provider_name = provider_name.as_str();
    // A prefix that resolved to a configured provider is the host-side provider,
    // so the model is the bare id. A prefix that resolves to nothing is part of
    // the model name and stays whole (`fixture/fixture`).
    let named_provider = configured.is_some();
    let endpoint: Option<String> = options
        .get("--endpoint")
        .cloned()
        .or_else(|| configured.and_then(|(_, endpoint)| endpoint));
    // A `provider/model` --model value names the provider for host-side
    // routing; when the provider is given explicitly (the acp mode always
    // does), the transport wants the bare model id, mirroring serve-mode
    // route resolution.
    let model: String = match model.split_once('/') {
        Some((prefix, bare)) if prefix == provider_name => bare.to_owned(),
        Some(_) if named_provider => bare_model,
        _ => model,
    };
    if ![
        "anthropic",
        "openai-chat",
        "openai-responses",
        "subscription-responses",
        "gemini",
        "amazon-bedrock",
    ]
    .contains(&provider_name)
    {
        return Err("unknown provider".into());
    }
    if provider_name != "amazon-bedrock"
        && (options.contains_key("--aws-region") || options.contains_key("--aws-profile"))
    {
        return Err("AWS selection is only supported by amazon-bedrock".into());
    }
    let integration = options
        .get("--credential-integration")
        .cloned()
        .or_else(|| {
            model_provider
                .clone()
                .filter(|prefix| prefix != provider_name)
        })
        .unwrap_or_else(|| match provider_name {
            "anthropic" => "anthropic".into(),
            "amazon-bedrock" => "amazon-bedrock".into(),
            "gemini" => "google".into(),
            "openai-chat" | "openai-responses" | "subscription-responses" => "openai".into(),
            // The product names a third-party provider's integration after the
            // provider itself (`provider.integrationID ?? provider.id`), which is
            // where a route like volcengine stores its credential.
            other => other.to_string(),
        });
    if options.contains_key("--credential-db") && options.contains_key("--auth-file") {
        return Err("select only one credential source".into());
    }
    if options.contains_key("--credential-socket")
        && (options.contains_key("--credential-db") || options.contains_key("--auth-file"))
    {
        return Err("select only one credential source".into());
    }
    let source = if let Some(socket) = options.get("--credential-socket") {
        Source::Daemon {
            #[cfg(unix)]
            socket: tokio::fs::canonicalize(socket).await?,
            #[cfg(windows)]
            socket: std::path::PathBuf::from(socket),
            id: options
                .get("--credential-id")
                .ok_or("--credential-id is required")?
                .clone(),
            integration,
        }
    } else if let Some(path) = options.get("--credential-db") {
        let path = tokio::fs::canonicalize(path).await?;
        // Naming the database is enough: a host that does not choose between the
        // credentials stored for this integration leaves it to the engine, which
        // refuses to guess when two of them are live.
        let id = match options.get("--credential-id") {
            Some(id) => id.clone(),
            None => stored_credential(&path, &integration)?,
        };
        Source::Database {
            path,
            id,
            integration,
        }
    } else if let Some(path) = options.get("--auth-file") {
        if options.contains_key("--credential-id") {
            return Err("credential-id requires a database or socket source".into());
        }
        Source::Legacy {
            path: tokio::fs::canonicalize(path).await?,
            integration,
        }
    } else {
        // A selection without a source resolves against the store the product
        // installation writes, which is what a single-binary start has.
        if (options.contains_key("--credential-id")
            || options.contains_key("--credential-integration"))
            && stored_default().is_none()
        {
            return Err("credential selection requires a file, database, or socket source".into());
        }
        if provider_name == "amazon-bedrock" {
            match std::env::var("AWS_BEARER_TOKEN_BEDROCK") {
                Ok(token) => Source::Static(Credential::key(token)),
                Err(_) => Source::Aws {
                    region: options
                        .get("--aws-region")
                        .cloned()
                        .or_else(|| std::env::var("AWS_REGION").ok())
                        .unwrap_or_else(|| "us-east-1".into()),
                    profile: options
                        .get("--aws-profile")
                        .cloned()
                        .or_else(|| std::env::var("AWS_PROFILE").ok()),
                },
            }
        } else if provider_name == "subscription-responses" {
            Source::Static(Credential::token(
                std::env::var("OPENAI_ACCESS_TOKEN")
                    .map_err(|_| "OPENAI_ACCESS_TOKEN is required")?,
                std::env::var("OPENAI_ACCOUNT_ID").ok(),
            ))
        } else {
            let name = if provider_name == "anthropic" {
                "ANTHROPIC_API_KEY"
            } else if provider_name == "gemini" {
                "GEMINI_API_KEY"
            } else {
                "OPENAI_API_KEY"
            };
            // An exported key is the operator's own override, so it wins. Without
            // one, a single-binary start reads the product store the installation
            // writes, because it has no host to pass `--credential-db`.
            match std::env::var(name) {
                Ok(key) => Source::Static(Credential::key(key)),
                Err(_) => {
                    let stored = match stored_default() {
                        Some(path) => {
                            let path = tokio::fs::canonicalize(&path).await?;
                            let id = match options.get("--credential-id") {
                                Some(id) => Some(id.clone()),
                                None => stored_credential(&path, &integration).ok(),
                            };
                            id.map(|id| (path, id))
                        }
                        None => None,
                    };
                    match stored {
                        Some((path, id)) => Source::Database {
                            path,
                            id,
                            integration,
                        },
                        None => {
                            return Err("API key or explicit credential source is required".into());
                        }
                    }
                }
            }
        }
    };
    source.validate().await?;
    if options.contains_key("--fallback-endpoint") && !options.contains_key("--fallback-model") {
        return Err("fallback-endpoint requires fallback-model".into());
    }
    if provider_name == "gemini"
        && options.contains_key("--fallback-model")
        && options.contains_key("--endpoint")
        && !options.contains_key("--fallback-endpoint")
    {
        return Err("custom Gemini endpoint requires an explicit fallback-endpoint".into());
    }
    // Prompt caching is a pure win for the transports that consume the flag
    // (Anthropic and Bedrock charge 0.1x for cache reads), so it defaults on;
    // `--prompt-cache off` opts out explicitly.
    let prompt_cache = match options.get("--prompt-cache").map(String::as_str) {
        None | Some("on") => true,
        Some("off") => false,
        Some(_) => return Err("--prompt-cache must be on or off".into()),
    };
    let cache_contract = options
        .get("--responses-cache-contract")
        .map(|value| miao_engine::responses_cache::Contract::from_wire(value))
        .transpose()?;
    let websocket_contract = options
        .get("--responses-websocket-contract")
        .map(|value| miao_engine::responses_websocket::Contract::from_wire(value))
        .transpose()
        .map_err(std::io::Error::other)?;
    let provider = if provider_name == "amazon-bedrock" {
        if cache_contract.is_some() || websocket_contract.is_some() {
            return Err("Responses continuation contracts are unsupported by Bedrock".into());
        }
        miao_engine::routing::build_bedrock(
            endpoint.as_deref(),
            source.clone(),
            model.clone(),
            options.get("--aws-region").map(String::as_str),
            prompt_cache,
        )?
    } else {
        miao_engine::routing::build_with_responses(
            provider_name,
            endpoint.as_deref(),
            source.clone(),
            model.clone(),
            prompt_cache,
            cache_contract,
            websocket_contract,
        )?
    };
    // The flag wins; a configuration file may name the same model so the
    // fallback survives a launcher that only forwards files.
    let fallback_model = options
        .get("--fallback-model")
        .cloned()
        .or(configured_fallback(options)?);
    let provider: Arc<dyn Provider> = if let Some(model) = fallback_model {
        let endpoint = options.get("--fallback-endpoint").or_else(|| {
            if provider_name == "gemini" {
                None
            } else {
                endpoint.as_ref()
            }
        });
        let fallback = if provider_name == "amazon-bedrock" {
            miao_engine::routing::build_bedrock(
                endpoint.map(String::as_str),
                source.clone(),
                model.clone(),
                options.get("--aws-region").map(String::as_str),
                prompt_cache,
            )?
        } else {
            miao_engine::routing::build(
                provider_name,
                endpoint.map(String::as_str),
                source.clone(),
                model.clone(),
                prompt_cache,
            )?
        };
        Arc::new(miao_engine::routing::Fallback::new(provider, fallback)?)
    } else {
        provider
    };
    Ok((provider, provider_name.to_string(), source, endpoint))
}

/// The provider a first-run start serves when nothing is configured yet: the
/// catalogs and the key storage work, and a prompt meets the same diagnosis
/// the startup failure used to carry.
pub struct UnmodeledProvider;

#[async_trait::async_trait]
impl Provider for UnmodeledProvider {
    async fn stream(
        &self,
        _request: miao_engine::protocol::ModelRequest,
        _progress: tokio::sync::mpsc::Sender<serde_json::Value>,
        _cancel: tokio_util::sync::CancellationToken,
    ) -> Result<miao_engine::provider::Reply, miao_engine::provider::ProviderError> {
        Err(miao_engine::provider::ProviderError::Stream(
            "no model is configured: store a key with `miao auth login <provider> <key>`, then pick a model".into(),
        ))
    }

    /// The picker fills from the models the install ships, narrowed to the
    /// providers this start holds keys for: storing a key is what turns a
    /// "needs auth" row into a pickable model.
    fn model_catalog(&self) -> Vec<miao_engine::model_catalog::Info> {
        let Some(path) = stored_default() else {
            return Vec::new();
        };
        let keyed: std::collections::BTreeSet<String> =
            miao_engine::credential::list_database(&path)
                .unwrap_or_default()
                .into_iter()
                .filter(|credential| !credential.expired)
                .map(|credential| credential.integration)
                .collect();
        catalog_for(models_snapshot().as_deref(), &keyed)
    }
}

/// The catalog a fresh start offers: every snapshot model of a provider whose
/// credential the store holds. Split from the provider so a test can pin the
/// pairing without the machine's own install.
fn catalog_for(
    document: Option<&serde_json::Value>,
    keyed: &std::collections::BTreeSet<String>,
) -> Vec<miao_engine::model_catalog::Info> {
    let Some(entries) = document.and_then(|document| document.as_object()) else {
        return Vec::new();
    };
    let mut catalog = Vec::new();
    for integration in keyed {
        let Some(entry) = entries.get(integration) else {
            continue;
        };
        let protocol = unmodeled_protocol(integration);
        let Some(models) = entry.get("models").and_then(|models| models.as_object()) else {
            continue;
        };
        for id in models.keys() {
            catalog.push(miao_engine::model_catalog::Info {
                route_id: None,
                protocol: protocol.to_string(),
                model: id.clone(),
                variants: vec![],
                model_key: Some(format!("{integration}/{id}")),
                credential_id: None,
                account: None,
            });
        }
    }
    catalog
}

/// The transport an unconfigured start names for a provider. The snapshot's
/// own `api` field is an endpoint URL, not a protocol, so the known families
/// map explicitly and everything else is OpenAI-compatible, the same default
/// the product applies to third-party providers.
fn unmodeled_protocol(provider: &str) -> &'static str {
    match provider {
        "anthropic" => "anthropic",
        "gemini" => "gemini",
        "amazon-bedrock" => "amazon-bedrock",
        "subscription-responses" => "subscription-responses",
        _ => "openai-chat",
    }
}

type StartupError = Box<dyn Error + Send + Sync>;

/// Validate and connect the extension worker. Independent of the MCP and LSP
/// units, so it runs beside them; a worker that cannot start is only a warning
/// and leaves the built-in tools in place.
async fn connect_worker(
    config: Option<String>,
    location: std::path::PathBuf,
) -> Result<Option<(std::path::PathBuf, Arc<miao_engine::worker::Registry>)>, StartupError> {
    let Some(path) = config else {
        return Ok(None);
    };
    let path = tokio::fs::canonicalize(path).await?;
    if crate::placement::plain(&path).starts_with(crate::placement::plain(&location).as_ref()) {
        return Err("Worker host config must be outside model-writable workspace".into());
    }
    let bytes = tokio::fs::read(&path).await?;
    if bytes.len() > 65536 {
        return Err("Worker config exceeds 64 KiB".into());
    }
    let config = serde_json::from_slice::<miao_engine::worker::Config>(&bytes)
        .map_err(|_| "invalid Worker host config")?;
    Ok(
        match miao_engine::worker::Registry::connect(config, &location).await {
            Ok(registry) => Some((path, Arc::new(registry))),
            Err(error) => {
                eprintln!(
                    "miao-engine extension worker unavailable: {error}; built-in tools remain available"
                );
                None
            }
        },
    )
}

type McpStartup = (
    Option<Arc<miao_engine::mcp::Registry>>,
    Option<miao_engine::config_derive::McpOrigin>,
    Option<std::path::PathBuf>,
);

/// Connect the MCP registry from whichever source the host selected. An inline
/// server list handed over by a host still loses to an explicit
/// `--mcp-config`, so an operator's on-disk manifest is never silently
/// replaced by a product default.
async fn connect_mcp(
    manifest: Option<String>,
    inline: Option<String>,
    authorized: bool,
    location: std::path::PathBuf,
) -> Result<McpStartup, StartupError> {
    if let Some(raw) = inline.filter(|_| manifest.is_none()) {
        if !authorized {
            return Err("MCP config requires explicit workspace allow_mcp authority".into());
        }
        let value: serde_json::Value =
            serde_json::from_str(&raw).map_err(|_| "invalid inline MCP host config")?;
        let origin = miao_engine::config_derive::McpOrigin::Inline(value);
        let registry = miao_engine::mcp::Registry::connect(origin.derive()?, &location).await?;
        return Ok((Some(Arc::new(registry)), Some(origin), None));
    }
    let Some(path) = manifest else {
        return Ok((None, None, None));
    };
    if !authorized {
        return Err("MCP config requires explicit workspace allow_mcp authority".into());
    }
    let path = tokio::fs::canonicalize(path).await?;
    if path.starts_with(&location) {
        return Err("MCP host config must be outside model-writable workspace".into());
    }
    let origin = miao_engine::config_derive::McpOrigin::Manifest(path.clone());
    let registry = miao_engine::mcp::Registry::connect(origin.derive()?, &location).await?;
    Ok((Some(Arc::new(registry)), Some(origin), Some(path)))
}

/// Connect the LSP registry from the explicit manifest, the host's ordered
/// config plan, or the config directory, in that precedence.
async fn connect_lsp(
    manifest: Option<String>,
    sources: Option<String>,
    directory: Option<String>,
    location: std::path::PathBuf,
) -> Result<
    (
        Option<Arc<miao_engine::lsp::Registry>>,
        Option<std::path::PathBuf>,
        Option<miao_engine::config_derive::LspOrigin>,
    ),
    StartupError,
> {
    let protected = match &manifest {
        Some(path) => Some(tokio::fs::canonicalize(path).await?),
        None => None,
    };
    if let Some(path) = &protected {
        if path.starts_with(&location) {
            return Err("LSP host config must be outside model-writable workspace".into());
        }
    }
    let origin = match (&protected, sources, directory) {
        (Some(path), _, _) => miao_engine::config_derive::LspOrigin::Manifest(path.clone()),
        (None, Some(json), _) => {
            miao_engine::config_derive::LspOrigin::Sources(miao_engine::config_derive::plan(&json)?)
        }
        (None, None, Some(directory)) => {
            miao_engine::config_derive::LspOrigin::Directory(directory.into())
        }
        (None, None, None) => return Ok((None, None, None)),
    };
    let configs = origin.derive()?;
    // An explicit manifest connects even when it names no server; a derived
    // plan only connects when it found one, matching the previous branches.
    if protected.is_none() && configs.is_empty() {
        return Ok((None, None, Some(origin)));
    }
    let registry = miao_engine::lsp::Registry::connect(configs, &location).await?;
    Ok((Some(Arc::new(registry)), protected, Some(origin)))
}

/// The serve/acp flags, scanned per token instead of in flag/value pairs so a
/// valueless flag never consumes the next flag's own token (#2982: a start
/// with `--auto-approve --model-routes-config ROUTES` failed with `missing
/// option value` because the pair loop read the flag as the relaxation's
/// value and orphaned the path).
fn parse_options(
    tokens: &[String],
) -> Result<HashMap<String, String>, Box<dyn Error + Send + Sync>> {
    const KNOWN: &[&str] = &[
        "--db",
        "--workspace",
        "--model",
        "--endpoint",
        "--fallback-model",
        "--fallback-endpoint",
        "--provider",
        "--policy",
        "--agent-config",
        "--agent-name",
        "--config-dir",
        "--config-sources",
        "--mode",
        "--auto-approve",
        "--edit-recovery",
        "--short-anchors",
        "--batch-edit",
        "--verify-command",
        "--prompt-cache",
        "--responses-cache-contract",
        "--responses-websocket-contract",
        "--tool-disclosure",
        "--tool-replay",
        "--mcp-config",
        "--lsp-config",
        "--formatter-config",
        "--lsp-diagnostics",
        "--codegraph",
        "--context-limits",
        "--optimizations",
        "--memory-auto-extract",
        "--memory-auto-extract-every-turns",
        "--hooks-config",
        "--context-config",
        "--workspace-instructions",
        "--skills-config",
        "--references-config",
        "--model-routes-config",
        "--product-tools",
        "--worker-config",
        "--credential-db",
        "--credential-id",
        "--credential-integration",
        "--aws-region",
        "--aws-profile",
        "--credential-socket",
        "--auth-file",
        "--http",
        "--http-token",
        "--http-idle-ms",
        "--permission-root-db",
        "--permission-project",
    ];
    // `--auto-approve` is a spelling choice, not a level: bare, or with an
    // explicit true/false written beside it.
    const WITHOUT_VALUE: &[&str] = &["--auto-approve"];
    let mut options = HashMap::new();
    let mut index = 0;
    while index < tokens.len() {
        let flag = tokens[index].as_str();
        if !KNOWN.contains(&flag) {
            return Err("unknown or duplicate option".into());
        }
        index += 1;
        let standalone = WITHOUT_VALUE.contains(&flag);
        let value = match tokens.get(index) {
            Some(next) if standalone && next.starts_with("--") => String::new(),
            Some(next) => {
                index += 1;
                next.clone()
            }
            None if standalone => String::new(),
            None => return Err("missing option value".into()),
        };
        if options.insert(flag.to_owned(), value).is_some() {
            return Err("unknown or duplicate option".into());
        }
    }
    Ok(options)
}

async fn canonical_option(
    options: &HashMap<String, String>,
    name: &str,
) -> Result<Option<std::path::PathBuf>, Box<dyn std::error::Error + Send + Sync>> {
    match options.get(name) {
        Some(path) => Ok(Some(tokio::fs::canonicalize(path).await?)),
        None => Ok(None),
    }
}

/// Standalone config reload. A hosted engine learns about a configuration
/// change from `config_reload`; the standalone entry has no host to tell it,
/// so it stats the same sources a reload reads.
///
/// Polling rather than an OS watcher is deliberate: network filesystems,
/// container mounts and editors' atomic renames do not deliver consistent
/// events across platforms, while mtime plus size does. A tick that lands
/// while a Session is draining is skipped, so a turn never observes half a
/// change. A failed derivation is reported once and retried only when a file
/// changes again, not on every tick.
fn watch_config(runtime: Runtime, files: Vec<std::path::PathBuf>) {
    tokio::spawn(async move {
        let mut stamp = config_stamp(&files);
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let next = config_stamp(&files);
            if next == stamp {
                continue;
            }
            if runtime.is_draining() {
                continue;
            }
            stamp = next;
            match runtime.reload_config().await {
                Ok(report)
                    if report["changed"]
                        .as_array()
                        .is_some_and(|changed| !changed.is_empty()) =>
                {
                    eprintln!("miao-engine configuration reloaded: {}", report["changed"]);
                }
                Ok(_) => {}
                Err(error) => {
                    eprintln!("miao-engine configuration reload failed: {error}");
                    runtime.announce_config_failure(&error.to_string());
                }
            }
        }
    });
}

/// Per-source `(mtime, size)`, `None` for a missing file. Nanosecond mtimes
/// keep two edits in the same second distinguishable.
fn config_stamp(files: &[std::path::PathBuf]) -> Vec<Option<(u128, u64)>> {
    files
        .iter()
        .map(|path| {
            std::fs::metadata(path).ok().map(|meta| {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|elapsed| elapsed.as_nanos())
                    .unwrap_or(0);
                (mtime, meta.len())
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A workspace that contains miao's own state is refused, whatever the
    /// state root that makes it true: the drive root and the user's home both
    /// swallow the default data home and storage root, a workspace may be the
    /// state directory itself, and a project directory beside the state
    /// swallows nothing.
    #[test]
    fn a_workspace_that_swallows_state_roots_is_named() {
        let home = std::env::temp_dir().join("miao-swallows-home");
        let state = home.join(".local/share/miao");
        let storage = home.join(".local/share/miao-engine/storage");
        let swallow = |workspace: &str, roots: &[&std::path::Path]| {
            roots.iter().find_map(|root| {
                swallows(std::path::Path::new(workspace), root).then_some((*root).to_path_buf())
            })
        };
        assert_eq!(
            swallow(&home.display().to_string(), &[&state, &storage]),
            Some(state.clone()),
            "the home workspace swallows both roots; the data home is named first"
        );
        let project = home.join("project");
        assert_eq!(swallow(&project.display().to_string(), &[&state]), None);
        assert_eq!(
            swallow(&state.display().to_string(), &[&state]),
            Some(state.clone())
        );
    }

    /// Windows spells paths case-insensitively, so the containment probe folds
    /// case there: a workspace that swallows state under a different casing is
    /// still refused. Elsewhere the bytes compare as they are.
    #[test]
    fn the_containment_probe_reads_the_platform_spelling() {
        let home = std::env::temp_dir().join("miao-swallows-case");
        let state = home.join("Local/Share/miao");
        let prefix = home.join("Local/Share");
        assert!(swallows(&prefix, &state), "the exact spelling contains");
        let recased = prefix.display().to_string().to_uppercase();
        assert_eq!(
            swallows(std::path::Path::new(&recased), &state),
            cfg!(windows),
            "{recased} against {}",
            state.display()
        );
    }

    /// A start with no worker, no MCP and no LSP configuration returns from
    /// each startup unit immediately: none may open a socket, spawn a child, or
    /// demand authority before the first admission. The three run concurrently
    /// in `configure`, so their no-config paths are what keep a plain start
    /// free of network waits.
    #[tokio::test]
    async fn startup_units_do_nothing_without_extension_config() {
        let location = std::env::temp_dir();
        assert!(connect_worker(None, location.clone())
            .await
            .expect("no worker config is not an error")
            .is_none());
        let (mcp, mcp_origin, mcp_manifest) = connect_mcp(None, None, false, location.clone())
            .await
            .expect("no MCP config is not an error");
        assert!(mcp.is_none() && mcp_origin.is_none() && mcp_manifest.is_none());
        let (lsp, lsp_manifest, lsp_origin) = connect_lsp(None, None, None, location.clone())
            .await
            .expect("no LSP config is not an error");
        assert!(lsp.is_none() && lsp_manifest.is_none() && lsp_origin.is_none());
        // An inline server list still requires the workspace's MCP authority,
        // and is refused before any registry is connected.
        assert!(connect_mcp(None, Some("{}".into()), false, location)
            .await
            .is_err());
    }

    /// `config_stamp` moved here with the CLI; the test that covers it moved
    /// with it so the binary's test build does not reference a function this
    /// module keeps private.
    #[test]
    fn config_stamp_tracks_rewrites_and_absent_files() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("miao.json");
        let origin = crate::config_derive::LspOrigin::Manifest(path.clone());
        let files = origin.files();
        assert_eq!(config_stamp(&files), vec![None]);
        std::fs::write(&path, "{}").unwrap();
        let first = config_stamp(&files);
        assert!(first[0].is_some());
        std::fs::write(&path, "{ }").unwrap();
        assert_ne!(config_stamp(&files), first);
    }

    // The knob a product host forwards as a flag and the variable an operator
    // sets by hand have to mean the same thing, or a headless run silently
    // ignores the window the operator asked for.
    #[test]
    fn context_limits_come_from_the_flag_then_the_environment() {
        let limits = context_limits_from(None, None).unwrap();
        assert!(limits.is_none());
        let environment = r#"{"window":8000,"ratio":0.5,"headroom":800,"perPass":2}"#;
        let limits = context_limits_from(None, Some(environment))
            .unwrap()
            .unwrap();
        assert_eq!(limits.window, 8_000);
        assert_eq!(limits.ratio, 0.5);
        assert_eq!(limits.headroom, 800);
        assert_eq!(limits.per_pass, 2);
        // The flag wins: it is what a spawner derived from the same variable.
        let flag = r#"{"window":4000,"ratio":0.6,"headroom":100,"perPass":1}"#;
        let limits = context_limits_from(Some(flag), Some(environment))
            .unwrap()
            .unwrap();
        assert_eq!(limits.window, 4_000);
        let error = context_limits_from(Some("{"), None).unwrap_err();
        assert!(error.to_string().contains("invalid --context-limits"));
    }

    // The one path that used to be missing: a configuration-only start has to
    // honor `engine.context_limits`, or the product's documented knob is a
    // no-op for every Rust entry point.
    #[test]
    fn configured_context_limits_come_from_the_merged_config() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("miao.jsonc"),
            r#"{"engine":{"context_limits":{"window":1000,"ratio":0.5,"headroom":10,"perPass":0,"autoCompactTokens":400}}}"#,
        )
        .unwrap();
        let options =
            HashMap::from([("--config-dir".to_string(), dir.path().display().to_string())]);
        let limits = configured_context_limits(&options).unwrap().unwrap();
        assert_eq!(limits.budget().threshold(), 400);

        std::fs::write(
            dir.path().join("miao.jsonc"),
            r#"{"engine":{"context_limits":{"window":1000,"ratio":0.5,"headroom":10,"perPass":0,"auto":false}}}"#,
        )
        .unwrap();
        let limits = configured_context_limits(&options).unwrap().unwrap();
        assert_eq!(limits.budget().threshold(), 0);
    }

    // A valueless flag followed by a valued one must not pair the next flag
    // into the no-value slot and orphan its real value (#2982): every token
    // here is valid, so the scan has to accept it.
    #[test]
    fn valueless_flag_never_consumes_the_next_flag() {
        let args = [
            "--auto-approve",
            "--model-routes-config",
            "/tmp/routes.json",
            "--db",
            "DB",
        ]
        .iter()
        .map(|flag| flag.to_string())
        .collect::<Vec<_>>();
        let options = parse_options(&args).unwrap();
        assert_eq!(options.get("--auto-approve").map(String::as_str), Some(""));
        assert_eq!(
            options.get("--model-routes-config").map(String::as_str),
            Some("/tmp/routes.json")
        );
        assert_eq!(options.get("--db").map(String::as_str), Some("DB"));
        // The spelled-out form keeps its value, including `off`.
        let options = parse_options(&["--auto-approve".to_string(), "off".to_string()]).unwrap();
        assert_eq!(
            options.get("--auto-approve").map(String::as_str),
            Some("off")
        );
        // A valued flag still requires its value.
        assert!(parse_options(&["--db".to_string()]).is_err());
    }

    /// A fresh install's picker offers only the providers the store holds a
    /// key for, and each model names the transport its provider family uses:
    /// the snapshot's `api` field is an endpoint, not a protocol, so a wrong
    /// guess here would build a route that cannot speak to the provider.
    #[test]
    fn an_unmodeled_catalog_lists_keyed_providers_only() {
        let document = serde_json::json!({
            "anthropic": {
                "api": "https://api.anthropic.com",
                "models": { "claude-sonnet": {}, "claude-haiku": {} }
            },
            "zhipuai-coding-plan": {
                "api": "https://open.bigmodel.cn/api/paas/v4",
                "models": { "glm-5.3-flash": {} }
            }
        });
        let keyed = ["zhipuai-coding-plan".to_string()]
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>();
        let catalog = catalog_for(Some(&document), &keyed);
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog[0].model, "glm-5.3-flash");
        assert_eq!(catalog[0].protocol, "openai-chat");
        assert_eq!(
            catalog[0].model_key.as_deref(),
            Some("zhipuai-coding-plan/glm-5.3-flash")
        );
        // No route is registered yet: the pick becomes one after the restart
        // that derives routes from the stored key.
        assert!(catalog[0].route_id.is_none());
        // No key, no models: a provider row exists but nothing is pickable.
        assert!(catalog_for(Some(&document), &Default::default()).is_empty());
        // A key for a provider the snapshot does not describe contributes
        // nothing instead of a model no transport could serve.
        let unmatched = ["not-in-the-snapshot".to_string()]
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>();
        assert!(catalog_for(Some(&document), &unmatched).is_empty());
        assert_eq!(unmodeled_protocol("anthropic"), "anthropic");
        assert_eq!(unmodeled_protocol("gemini"), "gemini");
        assert_eq!(unmodeled_protocol("amazon-bedrock"), "amazon-bedrock");
        assert_eq!(
            unmodeled_protocol("subscription-responses"),
            "subscription-responses"
        );
    }

    /// The only turn an unmodeled start can answer is the one that names what
    /// configures it, and it answers before any transport is touched.
    #[tokio::test]
    async fn an_unmodeled_prompt_names_the_setup_step() {
        let (progress, _receiver) = tokio::sync::mpsc::channel(1);
        let error = UnmodeledProvider
            .stream(
                miao_engine::protocol::ModelRequest {
                    system: String::new(),
                    messages: Vec::new(),
                    tools: Vec::new(),
                },
                progress,
                tokio_util::sync::CancellationToken::new(),
            )
            .await
            .expect_err("an unmodeled start refuses every prompt");
        let message = error.to_string();
        assert!(message.contains("no model is configured"), "{message}");
        assert!(message.contains("miao auth login"), "{message}");
    }

    #[test]
    fn route_variants_synthesizes_reasoning_efforts_per_transport() {
        let reasoning_model = serde_json::json!({ "reasoning": true });
        let plain_model = serde_json::json!({ "reasoning": false });

        let responses = route_variants("openai-responses", "gpt-5.3-codex", &plain_model);
        let ids: Vec<&str> = responses
            .iter()
            .filter_map(|v| v.get("id").and_then(serde_json::Value::as_str))
            .collect();
        assert_eq!(ids, vec!["low", "medium", "high", "xhigh"]);
        assert_eq!(responses[2]["body"]["reasoning"]["effort"], "high");

        let anthropic = route_variants("anthropic", "claude-sonnet-4-5", &reasoning_model);
        let ids: Vec<&str> = anthropic
            .iter()
            .filter_map(|v| v.get("id").and_then(serde_json::Value::as_str))
            .collect();
        assert_eq!(ids, vec!["low", "medium", "high", "max"]);
        assert_eq!(anthropic[1]["body"]["thinking"]["type"], "enabled");

        let gemini = route_variants("gemini", "gemini-2.5-pro", &reasoning_model);
        assert_eq!(gemini.len(), 3);
        assert_eq!(
            gemini[2]["body"]["generationConfig"]["thinkingConfig"]["thinkingBudget"],
            24576
        );

        let chat = route_variants(
            "openai-chat",
            "deepseek-v4-1-flash-261017",
            &plain_model,
        );
        assert_eq!(chat.len(), 3);
        assert_eq!(chat[1]["body"]["reasoning_effort"], "medium");

        assert!(route_variants("openai-responses", "gpt-4o-mini", &plain_model).is_empty());
    }
}
