//! Host-owned, exact provider routes. Selecting an id never constructs a new
//! endpoint, credential binding, or model from controller/model-supplied data.
use crate::{
    protocol::ModelRequest,
    provider::{CountTokens, Identity, Provider, ProviderError, Reply},
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub const MAX_ROUTES: usize = 1024;

/// One candidate snapshot, identified by the metadata that decides whether a
/// cached parse is still current.
struct Source {
    path: PathBuf,
    modified: Option<SystemTime>,
    len: u64,
}

type SourceKey = (PathBuf, Option<SystemTime>, u64);

fn key_of(source: &Source) -> SourceKey {
    (source.path.clone(), source.modified, source.len)
}

/// The parsed directory, kept for the life of the process. Startup derives
/// routes, the picker names providers, and the compaction trigger reads a
/// context window; all of them used to re-read and re-parse the same
/// eight-megabyte file, and the installer, the data home and the cache can
/// each hold a copy of it. The key is every candidate's identity plus the
/// overlay switch, so a new install, a cache refresh, or a rewrite invalidates
/// the parse while an unchanged set costs only a few stats.
type SnapshotKey = (Vec<SourceKey>, bool, Option<SourceKey>);
type Cached = Option<(SnapshotKey, Arc<Value>)>;
static CACHED: OnceLock<Mutex<Cached>> = OnceLock::new();

/// The full provider directory the install ships (`models.json`, the same
/// file the TS catalog service reads), with the self-maintained model patches
/// applied. An explicit path wins; otherwise the newest readable snapshot
/// beside the engine binary, in the install directory, or in the user cache
/// is used. The parsed document is cached by the candidate set, because
/// startup derives routes, the picker names providers, and the compaction
/// trigger reads a window from the same file.
pub(crate) fn models_snapshot() -> Option<Arc<Value>> {
    // MIAO_MODELS_PATH selects an exact catalog (tests, air-gapped users), so
    // the self-maintained overlay does not apply there — the same rule the TS
    // catalog service applies.
    let overlay = std::env::var_os("MIAO_MODELS_PATH").is_none();
    let sources = snapshot_sources();
    if sources.is_empty() {
        return None;
    }
    // Discovery is a second input: a background refresh can add account
    // models while the catalog file itself is unchanged.
    let discovery = overlay
        .then(crate::model_discovery::cache_file)
        .flatten()
        .and_then(source_at)
        .map(|source| key_of(&source));
    let key: SnapshotKey = (sources.iter().map(key_of).collect(), overlay, discovery);
    let cache = CACHED.get_or_init(|| Mutex::new(None));
    {
        let cached = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((known, document)) = cached.as_ref() {
            if *known == key {
                return Some(document.clone());
            }
        }
    }
    let (_, mut document) = first_readable(sources)?;
    if overlay {
        // Account discovery first: it only adds ids the catalog misses, and the
        // overlay after it is the maintained entry that outranks a guess.
        crate::model_discovery::merge(&mut document);
        apply_overlay(&mut document);
    }
    let document = Arc::new(document);
    *cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((key, document.clone()));
    Some(document)
}

fn snapshot_sources() -> Vec<Source> {
    // An explicit path selects an exact catalog, even when it is older than
    // the cache; the operator or a test asked for that file.
    if let Some(path) = std::env::var_os("MIAO_MODELS_PATH") {
        return source_at(PathBuf::from(path)).into_iter().collect();
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(executable) = std::env::current_exe() {
        if let Some(directory) = executable.parent() {
            candidates.push(directory.join("models.json"));
        }
    }
    if let Some(home) = home_dir() {
        candidates.push(home.join(".miao/bin/models.json"));
        candidates.push(home.join(".local/share/miao/bin/models.json"));
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".cache"));
        // The copy the TS catalog service keeps and serves after its first
        // fetch. It is usually newer than the installer's shipped snapshot,
        // and it is the only place a freshly released model appears until the
        // next install.
        candidates.push(cache.join("miao/models.json"));
    }
    newest_snapshot(candidates)
}

/// One candidate's identity, read without parsing the document.
fn source_at(path: PathBuf) -> Option<Source> {
    let metadata = std::fs::metadata(&path).ok()?;
    Some(Source {
        path,
        modified: metadata.modified().ok(),
        len: metadata.len(),
    })
}

/// The first candidate that actually parses. A newer file that is unreadable
/// must not hide the readable copy behind it.
fn first_readable(sources: Vec<Source>) -> Option<(Source, Value)> {
    sources
        .into_iter()
        .find_map(|source| read_snapshot(&source.path).map(|document| (source, document)))
}

/// Pick the newest candidates without reading any of them. The installer's
/// copy, the data home and the TS cache often hold the same eight-megabyte
/// file; parsing every candidate to choose one made each catalog read several
/// times slower than it needed to be.
fn newest_snapshot(candidates: Vec<PathBuf>) -> Vec<Source> {
    let mut sources: Vec<Source> = candidates.into_iter().filter_map(source_at).collect();
    sources.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| b.path.cmp(&a.path))
    });
    sources
}

/// The home directory the product and the TS catalog service share.
///
/// A native Windows binary often has `USERPROFILE` but no `HOME`; a Git Bash
/// `HOME` such as `/c/Users/name` is not a valid native path. Prefer the
/// native variable on Windows and keep `HOME` for Unix.
fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(home) = std::env::var_os("USERPROFILE") {
            return Some(PathBuf::from(home));
        }
        if let (Some(drive), Some(path)) =
            (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH"))
        {
            return Some(PathBuf::from(drive).join(path));
        }
    }
    std::env::var_os("HOME").map(PathBuf::from)
}

fn read_snapshot(path: &Path) -> Option<serde_json::Value> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

/// The catalog miao fetches: models.dev with the providers miao maintains
/// merged in, rebuilt by the `mtty.dev` deploy (a daily schedule). The site
/// serves it at `/models/api.json`; `/models` itself is the docs page.
pub const DEFAULT_CATALOG_URL: &str = "https://mtty.dev/models/api.json";

/// How long a fetched catalog is trusted before it is revalidated. The site
/// rebuilds once a day, so a day bounds the staleness a user sees while one
/// revalidation per machine per day bounds the traffic.
pub const CATALOG_TTL: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// The largest body a refresh accepts. The catalog is ~10 MiB today; anything
/// past this is not a catalog and must not replace the one on disk.
const MAX_CATALOG_BYTES: usize = 64 * 1024 * 1024;

/// What one refresh did, so `miao models --refresh` can say it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refreshed {
    /// A newer catalog replaced the cache.
    Updated { providers: usize, models: usize },
    /// The cache is current: inside its TTL, or the source answered 304.
    Current,
    /// Nothing was fetched. The snapshot already on disk stays authoritative.
    Unavailable(String),
}

impl std::fmt::Display for Refreshed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Updated { providers, models } => {
                write!(
                    formatter,
                    "catalog updated: {providers} providers, {models} models"
                )
            }
            Self::Current => write!(formatter, "catalog is current"),
            Self::Unavailable(reason) => write!(formatter, "catalog not refreshed: {reason}"),
        }
    }
}

/// The catalog URL this machine reads. `MIAO_MODELS_URL` pins another source.
pub fn catalog_url() -> String {
    std::env::var("MIAO_MODELS_URL").unwrap_or_else(|_| DEFAULT_CATALOG_URL.to_string())
}

/// Where a fetched catalog is cached — the file [`models_snapshot`] already
/// reads, shared with the TS catalog service: `$XDG_CACHE_HOME/miao/models.json`
/// (or `~/.cache/miao/models.json`).
pub fn cache_file() -> Option<PathBuf> {
    Some(cache_dir()?.join("models.json"))
}

/// The cache directory the fetched catalog and the discovery share.
pub(crate) fn cache_dir() -> Option<PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".cache")))?;
    Some(cache.join("miao"))
}

/// What the cache's sidecar records about the last successful validation.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct CatalogMeta {
    url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
    fetched_at_ms: u64,
}

fn meta_path(cache: &Path) -> PathBuf {
    let mut name = cache.as_os_str().to_owned();
    name.push(".meta.json");
    PathBuf::from(name)
}

fn read_meta(cache: &Path) -> Option<CatalogMeta> {
    let bytes = std::fs::read(meta_path(cache)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_meta(cache: &Path, meta: &CatalogMeta) {
    // A sidecar that cannot be written only costs a revalidation next time.
    if let Ok(bytes) = serde_json::to_vec(meta) {
        let _ = write_atomic(&meta_path(cache), &bytes);
    }
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp-{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes)?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&tmp);
            Err(error)
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

/// Providers and models a catalog body carries. `None` means the body is not a
/// catalog: writing it would replace a working snapshot with nothing.
fn catalog_counts(snapshot: &Value) -> Option<(usize, usize)> {
    let providers = snapshot.as_object()?;
    let mut counted = 0;
    let mut models = 0;
    for provider in providers.values() {
        let Some(entries) = provider.get("models").and_then(Value::as_object) else {
            continue;
        };
        if entries.is_empty() {
            continue;
        }
        counted += 1;
        models += entries.len();
    }
    (counted > 0).then_some((counted, models))
}

/// Refresh the cached catalog when it is older than [`CATALOG_TTL`], or always
/// with `force`. Failures are values, not errors: a machine offline or behind a
/// proxy keeps the snapshot it already has.
pub async fn refresh(force: bool) -> Refreshed {
    // An exact catalog was requested; fetching another one would silently
    // override it.
    if std::env::var_os("MIAO_MODELS_PATH").is_some() {
        return Refreshed::Unavailable("MIAO_MODELS_PATH pins an exact catalog".into());
    }
    let Some(cache) = cache_file() else {
        return Refreshed::Unavailable("no home directory for the catalog cache".into());
    };
    refresh_from(&catalog_url(), &cache, force, CATALOG_TTL).await
}

/// [`refresh`] with the source and cache named, so a test can drive it against
/// a local server and a temporary directory.
pub async fn refresh_from(
    url: &str,
    cache: &Path,
    force: bool,
    ttl: std::time::Duration,
) -> Refreshed {
    let meta = read_meta(cache).filter(|meta| meta.url == url);
    if !force {
        if let Some(meta) = &meta {
            if now_ms().saturating_sub(meta.fetched_at_ms) < ttl.as_millis() as u64 {
                return Refreshed::Current;
            }
        }
    }
    let agent = format!(
        "miao/{}",
        option_env!("MIAO_CLI_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
    );
    let client = match reqwest::Client::builder()
        .user_agent(agent)
        .timeout(std::time::Duration::from_secs(60))
        .build()
    {
        Ok(client) => client,
        Err(error) => return Refreshed::Unavailable(error.to_string()),
    };
    let mut request = client.get(url);
    if let Some(etag) = meta.as_ref().and_then(|meta| meta.etag.clone()) {
        request = request.header(reqwest::header::IF_NONE_MATCH, etag);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => return Refreshed::Unavailable(error.to_string()),
    };
    if response.status() == reqwest::StatusCode::NOT_MODIFIED {
        write_meta(
            cache,
            &CatalogMeta {
                url: url.to_string(),
                etag: meta.and_then(|meta| meta.etag),
                fetched_at_ms: now_ms(),
            },
        );
        return Refreshed::Current;
    }
    if !response.status().is_success() {
        return Refreshed::Unavailable(format!("HTTP {}", response.status()));
    }
    let etag = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let bytes = match response.bytes().await {
        Ok(bytes) => bytes,
        Err(error) => return Refreshed::Unavailable(error.to_string()),
    };
    if bytes.len() > MAX_CATALOG_BYTES {
        return Refreshed::Unavailable(format!("{} bytes exceeds the catalog bound", bytes.len()));
    }
    let snapshot: Value = match serde_json::from_slice(&bytes) {
        Ok(snapshot) => snapshot,
        Err(error) => return Refreshed::Unavailable(format!("invalid JSON: {error}")),
    };
    let Some((providers, models)) = catalog_counts(&snapshot) else {
        return Refreshed::Unavailable("body carries no provider models".into());
    };
    if let Err(error) = write_atomic(cache, &bytes) {
        return Refreshed::Unavailable(error.to_string());
    }
    write_meta(
        cache,
        &CatalogMeta {
            url: url.to_string(),
            etag,
            fetched_at_ms: now_ms(),
        },
    );
    Refreshed::Updated { providers, models }
}

/// The model patches miao maintains itself, mirrored from
/// `packages/engine-ts/core/src/models-overlay.ts`. The TS catalog service
/// merges that full table (provider identity, pricing) in memory, but the
/// cache file it writes — the file this engine reads — stays the raw fetch,
/// so an engine decision made from the snapshot alone only ever saw upstream
/// data. That gap is how volcengine/deepseek-v4-1-flash-261017 lost pasted
/// images on every route built from the snapshot: upstream marks the dated id
/// text-only while Ark accepts an `image_url` part for it (checked against
/// the live endpoint). A provider the snapshot does not name yet is inserted
/// whole from [`overlay_providers`]; once the catalog names it, the catalog's
/// own identity and model list win and only the field patches below apply.
fn apply_overlay(snapshot: &mut serde_json::Value) {
    let Some(entries) = snapshot.as_object_mut() else {
        return;
    };
    let providers = overlay_providers();
    if let Some(providers) = providers.as_object() {
        for (provider_id, provider) in providers {
            entries
                .entry(provider_id.clone())
                .or_insert_with(|| provider.clone());
        }
    }
    let patches = overlay_patches();
    let Some(patches) = patches.as_object() else {
        return;
    };
    for (provider_id, models) in patches {
        let Some(existing_models) = entries
            .get_mut(provider_id.as_str())
            .and_then(|provider| provider.get_mut("models"))
            .and_then(serde_json::Value::as_object_mut)
        else {
            continue;
        };
        let Some(models) = models.as_object() else {
            continue;
        };
        for (model_id, patch) in models {
            match existing_models.get_mut(model_id.as_str()) {
                Some(model) => {
                    if let (Some(model), Some(patch)) = (model.as_object_mut(), patch.as_object()) {
                        for (field, value) in patch {
                            model.insert(field.clone(), value.clone());
                        }
                    }
                }
                None => {
                    existing_models.insert(model_id.clone(), patch.clone());
                }
            }
        }
    }
}

/// Providers the served catalog does not carry yet, in the shape the catalog
/// uses. Mirrored from `packages/engine-ts/core/src/models-overlay.ts`:
/// TokenGP is an OpenAI-compatible reseller whose ids and capabilities follow
/// the catalog's canonical entries for the same models. Prices are TokenGP's
/// CNY list (tokengp.com/models) converted at 6.7 CNY/USD, the rate the
/// catalog's Chinese-provider costs already imply, because every cost field is
/// USD per million tokens.
#[doc(hidden)]
pub fn overlay_providers() -> serde_json::Value {
    serde_json::json!({
        "tokengp": {
            "id": "tokengp",
            "name": "TokenGP",
            "env": ["TOKENGP_API_KEY"],
            "api": "https://api.tokengp.com/v1",
            "npm": "@ai-sdk/openai-compatible",
            "models": {
                "deepseek-v4.1-flash": {
                    "name": "DeepSeek V4.1 Flash 1017",
                    "family": "deepseek-flash",
                    "release_date": "2026-10-17",
                    "attachment": true,
                    "reasoning": true,
                    "reasoning_options": [
                        { "type": "toggle" },
                        { "type": "effort", "values": ["low", "high", "max"] },
                    ],
                    "tool_call": true,
                    "interleaved": { "field": "reasoning_content" },
                    "temperature": true,
                    "modalities": { "input": ["text", "image"], "output": ["text"] },
                    "limit": { "context": 1000000, "output": 384000 },
                    "cost": { "input": 0.10746, "output": 0.42985, "cache_read": 0.00215 },
                },
                "qwen3.8-max": {
                    "name": "Qwen3.8 Max",
                    "family": "qwen-max",
                    "release_date": "2026-08-03",
                    "attachment": true,
                    "reasoning": true,
                    "reasoning_options": [
                        { "type": "toggle" },
                        { "type": "effort", "values": ["low", "medium", "xhigh"] },
                        { "type": "budget_tokens", "min": 0, "max": 262144 },
                    ],
                    "tool_call": true,
                    "interleaved": { "field": "reasoning_content" },
                    "temperature": true,
                    "modalities": { "input": ["text", "image", "video", "pdf"], "output": ["text"] },
                    "limit": { "context": 1000000, "output": 131072 },
                    "cost": { "input": 1.00299, "output": 3.00896 },
                },
                "kimi-k3": {
                    "name": "Kimi K3",
                    "family": "kimi",
                    "release_date": "2026-07-16",
                    "attachment": true,
                    "reasoning": true,
                    "reasoning_options": [
                        { "type": "effort", "values": ["low", "high", "max"] },
                    ],
                    "tool_call": true,
                    "interleaved": { "field": "reasoning_content" },
                    "temperature": false,
                    "modalities": { "input": ["text", "image", "video"], "output": ["text"] },
                    "limit": { "context": 1048576, "output": 1048576 },
                    "cost": { "input": 1.67164, "output": 8.35821 },
                },
                "glm-5.3-flash": {
                    "name": "GLM-5.3-Flash",
                    "family": "glm-flash",
                    "release_date": "2026-08-26",
                    "attachment": true,
                    "reasoning": true,
                    "reasoning_options": [
                        { "type": "effort", "values": ["low", "high", "max"] },
                    ],
                    "tool_call": true,
                    "interleaved": { "field": "reasoning_content" },
                    "temperature": true,
                    "modalities": { "input": ["text", "image", "video", "pdf"], "output": ["text"] },
                    "limit": { "context": 1000000, "output": 131072 },
                    "cost": { "input": 0.06687, "output": 0.23403 },
                },
                "glm-5.3": {
                    "name": "GLM-5.3",
                    "family": "glm",
                    "release_date": "2026-08-14",
                    "attachment": false,
                    "reasoning": true,
                    "reasoning_options": [
                        { "type": "effort", "values": ["low", "high", "max"] },
                    ],
                    "tool_call": true,
                    "interleaved": { "field": "reasoning_content" },
                    "temperature": true,
                    "modalities": { "input": ["text"], "output": ["text"] },
                    "limit": { "context": 1000000, "output": 131072 },
                    "cost": { "input": 0.48955, "output": 1.71343 },
                },
            },
        },
    })
}

/// The patch table [`apply_overlay`] merges. Exposed for the scheduled drift
/// check, which compares every entry with the catalog the site serves today: a
/// model upstream now carries is an entry to delete, not to keep.
#[doc(hidden)]
pub fn overlay_patches() -> serde_json::Value {
    serde_json::json!({
        "zhipuai-coding-plan": {
            "glm-5.3": {
                "cost": { "input": 1.19516, "output": 4.18306, "cache_read": 0.29879, "cache_write": 0 },
            },
            "glm-5.3-flash": {
                "cost": { "input": 0.11952, "output": 0.41831, "cache_read": 0.03436, "cache_write": 0 },
            },
        },
        "volcengine": {
            "deepseek-v4-1-flash-261017": {
                "modalities": { "input": ["text", "image"], "output": ["text"] },
            },
            "deepseek-v4-1-flash-261214": {
                "modalities": { "input": ["text", "image"], "output": ["text"] },
                "limit": { "context": 1000000, "output": 384000 },
            },
            "deepseek-v4-pro": {
                "modalities": { "input": ["text", "image"], "output": ["text"] },
                "limit": { "context": 1000000, "output": 128000 },
            },
        },
    })
}

/// The smallest context window each model id declares, across every provider in
/// the shipped snapshot. The same id is often served by many providers with
/// different declared windows; the smallest is the one every caller must assume.
///
/// Built in one pass: the compaction trigger consults the result every turn, so
/// a per-id rescan of the whole document would be quadratic in an eight-thousand
/// model file.
fn index_windows(document: &Value) -> BTreeMap<String, u64> {
    let mut index = BTreeMap::new();
    for provider in document
        .as_object()
        .into_iter()
        .flat_map(|entries| entries.values())
    {
        let Some(models) = provider.get("models").and_then(Value::as_object) else {
            continue;
        };
        for (model_id, info) in models {
            let Some(window) = info
                .get("limit")
                .and_then(|limit| limit.get("context"))
                .and_then(Value::as_u64)
            else {
                continue;
            };
            index
                .entry(model_id.clone())
                .and_modify(|known: &mut u64| {
                    if window < *known {
                        *known = window;
                    }
                })
                .or_insert(window);
        }
    }
    index
}

fn window_index() -> &'static BTreeMap<String, u64> {
    static INDEX: std::sync::OnceLock<BTreeMap<String, u64>> = std::sync::OnceLock::new();
    INDEX.get_or_init(|| {
        models_snapshot()
            .as_deref()
            .map(index_windows)
            .unwrap_or_default()
    })
}

/// A model id with a trailing date pin (`…-261017`) shares its family's window:
/// the snapshot indexes the unsuffixed id, and a route that pins a dated build
/// must not lose the trigger because of the suffix.
fn family_id(model: &str) -> Option<&str> {
    let (base, tail) = model.rsplit_once('-')?;
    (!tail.is_empty() && tail.bytes().all(|byte| byte.is_ascii_digit())).then_some(base)
}

/// Normalize dot/dash version separators (e.g. `deepseek-v4-1-flash` <-> `deepseek-v4.1-flash`)
/// so dated or hyphenated provider route ids still resolve their context window.
fn dot_normalized_id(model: &str) -> Option<String> {
    let bytes = model.as_bytes();
    let mut out = String::with_capacity(model.len());
    let mut changed = false;
    for i in 0..bytes.len() {
        if bytes[i] == b'-'
            && i > 0
            && i + 1 < bytes.len()
            && bytes[i - 1].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
        {
            out.push('.');
            changed = true;
        } else {
            out.push(bytes[i] as char);
        }
    }
    changed.then_some(out)
}

/// The window one id resolves to in an already-built index: the exact id first,
/// then its undated family id, then dot-normalized variants (e.g. v4-1 -> v4.1).
fn window_in_index(index: &BTreeMap<String, u64>, model: &str) -> Option<u64> {
    if let Some(w) = index.get(model).copied() {
        return Some(w);
    }
    if let Some(base) = family_id(model) {
        if let Some(w) = index.get(base).copied() {
            return Some(w);
        }
        if let Some(norm) = dot_normalized_id(base) {
            if let Some(w) = index.get(&norm).copied() {
                return Some(w);
            }
        }
    }
    if let Some(norm) = dot_normalized_id(model) {
        if let Some(w) = index.get(&norm).copied() {
            return Some(w);
        }
    }
    // Explicit fallbacks for flagship miao.biz models when not in static snapshot
    match model {
        "deepseek-v4-1-flash-261214" | "deepseek-v4-1-flash-261017" | "deepseek-v4-pro" => {
            Some(1_000_000)
        }
        _ => None,
    }
}

/// The context window the shipped snapshot declares for one model id, falling
/// back to the undated family id. This is the window the compaction trigger
/// seeds from before any endpoint has refused a request.
pub(crate) fn context_window_for(model: &str) -> Option<u64> {
    window_in_index(window_index(), model)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Info {
    pub route_id: Option<String>,
    pub protocol: String,
    pub model: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_id: Option<String>,
    /// The operator's name for the account this route spends. Providers can
    /// hold several credentials; the label is what tells them apart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

/// Trusted route metadata. Only logical model and opaque credential identities
/// appear in model_catalog replies; endpoints and secrets remain private. `model_key`
/// is a host-declared logical model family, not inferred from route id syntax.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub id: Option<String>,
    pub model_key: String,
    #[serde(default, rename = "default")]
    pub is_default: bool,
    #[serde(default)]
    pub label: Option<String>,
}

pub struct Catalog {
    primary: Arc<dyn Provider>,
    routes: BTreeMap<String, Arc<dyn Provider>>,
    variants: BTreeMap<(String, String), Arc<dyn Provider>>,
    primary_variants: BTreeMap<String, Arc<dyn Provider>>,
    accounts: BTreeMap<String, Account>,
    primary_route: Option<String>,
}
impl Catalog {
    pub fn new(
        primary: Arc<dyn Provider>,
        entries: Vec<(String, Arc<dyn Provider>)>,
    ) -> Result<Self, ProviderError> {
        if entries.len() > MAX_ROUTES {
            return Err(ProviderError::Stream(
                "model route catalog exceeds 1024 entries".into(),
            ));
        }
        let mut routes = BTreeMap::new();
        for (id, provider) in entries {
            if !valid_id(&id) || provider.identity().is_none() {
                return Err(ProviderError::Stream(
                    "invalid model route catalog entry".into(),
                ));
            }
            if routes.insert(id, provider).is_some() {
                return Err(ProviderError::Stream("duplicate model route id".into()));
            }
        }
        Ok(Self {
            primary,
            routes,
            variants: BTreeMap::new(),
            primary_variants: BTreeMap::new(),
            accounts: BTreeMap::new(),
            primary_route: None,
        })
    }

    pub fn with_accounts(
        mut self,
        entries: Vec<(String, Account)>,
        primary_route: Option<String>,
    ) -> Result<Self, ProviderError> {
        let mut defaults = BTreeSet::new();
        let mut identities = BTreeSet::new();
        for (route, account) in entries {
            if !self.routes.contains_key(&route)
                || account.model_key.is_empty()
                || account.model_key.len() > 512
                || account.model_key.chars().any(char::is_control)
                || account.id.as_ref().is_some_and(|id| {
                    id.is_empty() || id.len() > 256 || id.chars().any(char::is_control)
                })
                || (account.is_default && !defaults.insert(account.model_key.clone()))
                || (account.id.is_some()
                    && !identities.insert((account.model_key.clone(), account.id.clone())))
                || self.accounts.insert(route, account).is_some()
            {
                return Err(ProviderError::Stream(
                    "invalid or ambiguous account route metadata".into(),
                ));
            }
        }
        if primary_route.as_ref().is_some_and(|route| {
            !self.accounts.contains_key(route)
                || self
                    .routes
                    .get(route)
                    .is_none_or(|provider| provider.identity() != self.primary.identity())
        }) {
            return Err(ProviderError::Stream(
                "default model account route is not registered".into(),
            ));
        }
        self.primary_route = primary_route;
        Ok(self)
    }

    pub fn with_variants(
        mut self,
        entries: Vec<(String, String, Arc<dyn Provider>)>,
        primary: Vec<(String, Arc<dyn Provider>)>,
    ) -> Result<Self, ProviderError> {
        if entries.len() + primary.len() > 8192 {
            return Err(ProviderError::Stream("model variant catalog limit".into()));
        }
        for (route, variant, provider) in entries {
            if !valid_variant(&variant)
                || self
                    .routes
                    .get(&route)
                    .is_none_or(|base| base.identity() != provider.identity())
                || self.variants.insert((route, variant), provider).is_some()
            {
                return Err(ProviderError::Stream(
                    "invalid or duplicate model variant".into(),
                ));
            }
        }
        for (variant, provider) in primary {
            if !valid_variant(&variant)
                || self.primary.identity() != provider.identity()
                || self.primary_variants.insert(variant, provider).is_some()
            {
                return Err(ProviderError::Stream(
                    "invalid or duplicate default model variant".into(),
                ));
            }
        }
        Ok(self)
    }
}

pub(crate) fn valid_variant(variant: &str) -> bool {
    !variant.is_empty() && variant.len() <= 128 && !variant.chars().any(char::is_control)
}

pub(crate) fn valid_id(id: &str) -> bool {
    // `@` is the account slot a per-key route carries
    // (`provider/model@account`, from `native_routes::account_slot`, whose own
    // alphabet is alphanumerics, `-` and `_`). Leaving `@` out rejected every
    // derived per-account route, which failed the whole catalog reload the
    // moment a second key was stored for one provider (#2928's /accounts flow).
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._:/-".contains(c))
}

#[cfg(test)]
mod valid_id_tests {
    use super::valid_id;

    #[test]
    fn a_per_account_route_id_is_valid() {
        assert!(valid_id("mtty/glm-5.3-flash@dingzhigang"));
        assert!(valid_id("volcengine/deepseek-v4.1-flash-free"));
    }

    #[test]
    fn junk_ids_stay_invalid() {
        assert!(!valid_id(""));
        assert!(!valid_id("has space"));
        assert!(!valid_id("newline\n"));
    }
}

#[async_trait]
impl Provider for Catalog {
    fn identity(&self) -> Option<Identity> {
        self.primary.identity()
    }
    fn reply_identity(&self, reply: &Reply) -> Option<Identity> {
        self.primary.reply_identity(reply)
    }
    fn for_model(&self, model: &str) -> Option<Arc<dyn Provider>> {
        self.primary.for_model(model)
    }
    fn for_route(&self, id: &str) -> Option<Arc<dyn Provider>> {
        self.routes.get(id).cloned()
    }
    fn for_route_variant(&self, id: Option<&str>, variant: &str) -> Option<Arc<dyn Provider>> {
        match id {
            Some(id) => self
                .variants
                .get(&(id.to_owned(), variant.to_owned()))
                .cloned(),
            None => self.primary_variants.get(variant).cloned(),
        }
    }
    fn route_account(&self, route: &str) -> Option<Account> {
        self.accounts.get(route).cloned()
    }

    fn account_route(
        &self,
        credential: Option<&str>,
        current: Option<&crate::session_model::Binding>,
        identity: &Identity,
    ) -> Result<Option<Info>, ProviderError> {
        if self.accounts.is_empty() {
            return Ok(None);
        }
        let current_route = current
            .and_then(|binding| binding.route_id.as_ref())
            .or_else(|| {
                (self.primary.identity().as_ref() == Some(identity))
                    .then_some(self.primary_route.as_ref())
                    .flatten()
            });
        let family = current_route
            .and_then(|route| self.accounts.get(route))
            .map(|account| account.model_key.as_str());
        // First pass: the route that keeps the model the session is on, under
        // the account that was asked for. "Switch account" is not "switch
        // model", so this pass wins whenever the account serves the family.
        // Two routes of one credential serving the same family are not an
        // operator's ambiguity to resolve: the catalog order is the answer.
        let mut same_family: Option<Info> = None;
        // Second pass: the account's own first route. Reaching it means the
        // account does not serve the model the session is on, so the switch
        // moves the model too — refusing left the operator stuck on a key they
        // had just asked to leave.
        let mut first_served: Option<Info> = None;
        for info in self.model_catalog() {
            let Some(account) = info
                .route_id
                .as_ref()
                .and_then(|route| self.accounts.get(route))
            else {
                continue;
            };
            let served = match credential {
                Some(id) => account.id.as_deref() == Some(id),
                None => account.is_default,
            };
            if !served {
                continue;
            }
            if first_served.is_none() {
                first_served = Some(info.clone());
            }
            let same_model = family.map_or(
                info.protocol == identity.protocol && info.model == identity.model,
                |family| family == account.model_key,
            );
            if same_model && same_family.is_none() {
                // The pinned variant belongs to this model: a route that cannot
                // host it is refused, the way it always was.
                if let Some(variant) = current.and_then(|binding| binding.variant.as_ref()) {
                    if !info.variants.contains(variant) {
                        return Err(ProviderError::Stream(
                            "account route does not support the selected variant".into(),
                        ));
                    }
                }
                same_family = Some(info);
            }
        }
        Ok(same_family.or(first_served))
    }

    fn model_catalog(&self) -> Vec<Info> {
        self.primary
            .identity()
            .into_iter()
            .map(|identity| Info {
                route_id: None,
                protocol: identity.protocol,
                model: identity.model,
                variants: self.primary_variants.keys().cloned().collect(),
                model_key: self
                    .primary_route
                    .as_ref()
                    .and_then(|route| self.accounts.get(route))
                    .map(|account| account.model_key.clone()),
                credential_id: self
                    .primary_route
                    .as_ref()
                    .and_then(|route| self.accounts.get(route))
                    .and_then(|account| account.id.clone()),
                account: self
                    .primary_route
                    .as_ref()
                    .and_then(|route| self.accounts.get(route))
                    .and_then(|account| account.label.clone()),
            })
            .chain(self.routes.iter().filter_map(|(id, provider)| {
                provider.identity().map(|identity| Info {
                    model_key: self
                        .accounts
                        .get(id)
                        .map(|account| account.model_key.clone()),
                    credential_id: self.accounts.get(id).and_then(|account| account.id.clone()),
                    account: self
                        .accounts
                        .get(id)
                        .and_then(|account| account.label.clone()),
                    route_id: Some(id.clone()),
                    protocol: identity.protocol,
                    model: identity.model,
                    variants: self
                        .variants
                        .range((id.clone(), String::new())..)
                        .take_while(|((route, _), _)| route == id)
                        .map(|((_, variant), _)| variant.clone())
                        .collect(),
                })
            }))
            .collect()
    }
    fn protected_resources(&self) -> Vec<PathBuf> {
        self.primary
            .protected_resources()
            .into_iter()
            .chain(
                self.routes
                    .values()
                    .flat_map(|provider| provider.protected_resources()),
            )
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
    async fn count_tokens(&self, request: &ModelRequest) -> CountTokens {
        self.primary.count_tokens(request).await
    }
    fn supports_tool_free_stream(&self) -> bool {
        self.primary.supports_tool_free_stream()
    }
    async fn stream_without_tools(
        &self,
        request: ModelRequest,
        progress: mpsc::Sender<Value>,
        cancel: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        self.primary
            .stream_without_tools(request, progress, cancel)
            .await
    }
    async fn stream(
        &self,
        request: ModelRequest,
        progress: mpsc::Sender<Value>,
        cancel: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        self.primary.stream(request, progress, cancel).await
    }
}

#[cfg(test)]
mod window_tests {
    use super::{apply_overlay, first_readable, index_windows, newest_snapshot, window_in_index};

    fn document() -> serde_json::Value {
        serde_json::json!({
            "alpha": {"models": {
                "m-big": {"limit": {"context": 200000}},
                "m-small": {"limit": {"context": 64000}},
                "m-none": {}
            }},
            "beta": {"models": {
                "m-big": {"limit": {"context": 100000}},
                "m-big-261017": {"limit": {"context": 50000}}
            }},
            "gamma": {"models": {
                "m-big": {"limit": {}}
            }}
        })
    }

    #[test]
    fn the_index_keeps_the_smallest_window_each_id_declares() {
        let index = index_windows(&document());
        assert_eq!(index.get("m-big"), Some(&100000));
        assert_eq!(index.get("m-small"), Some(&64000));
        assert!(
            !index.contains_key("m-none"),
            "an entry that declares no window is not a window"
        );
    }

    #[test]
    fn a_dated_pin_falls_back_to_its_family_window() {
        let index = index_windows(&document());
        // An exact dated id wins over the family.
        assert_eq!(window_in_index(&index, "m-big-261017"), Some(50000));
        // A dated id the snapshot never indexed still arms the trigger with the
        // family window instead of leaving it off until an endpoint refuses.
        assert_eq!(window_in_index(&index, "m-small-261017"), Some(64000));
        assert_eq!(window_in_index(&index, "m-unknown-261017"), None);
        assert_eq!(window_in_index(&index, "m-small"), Some(64000));
    }

    #[test]
    fn the_overlay_restores_image_input_for_the_dated_volcengine_id() {
        let mut snapshot = serde_json::json!({
            "volcengine": {
                "npm": "@ai-sdk/openai-compatible",
                "models": {
                    "deepseek-v4-1-flash-261017": {
                        "modalities": { "input": ["text"], "output": ["text"] },
                    },
                },
            },
        });
        apply_overlay(&mut snapshot);
        assert_eq!(
            snapshot["volcengine"]["models"]["deepseek-v4-1-flash-261017"]["modalities"]["input"],
            serde_json::json!(["text", "image"]),
        );
    }

    #[test]
    fn the_overlay_merges_field_wise_without_erasing_the_catalog_entry() {
        let mut snapshot = serde_json::json!({
            "volcengine": {
                "models": {
                    "deepseek-v4-1-flash-261017": {
                        "name": "DeepSeek V4.1 Flash 1017",
                        "limit": { "context": 1048576 },
                        "modalities": { "input": ["text"], "output": ["text"] },
                    },
                },
            },
        });
        apply_overlay(&mut snapshot);
        let model = &snapshot["volcengine"]["models"]["deepseek-v4-1-flash-261017"];
        assert_eq!(model["name"], serde_json::json!("DeepSeek V4.1 Flash 1017"));
        assert_eq!(model["limit"]["context"], serde_json::json!(1048576));
        assert_eq!(
            model["modalities"]["input"],
            serde_json::json!(["text", "image"])
        );
        assert_eq!(model["modalities"]["output"], serde_json::json!(["text"]));
    }

    #[test]
    fn the_overlay_adds_a_model_the_catalog_misses() {
        let mut snapshot = serde_json::json!({ "volcengine": { "models": {} } });
        apply_overlay(&mut snapshot);
        assert_eq!(
            snapshot["volcengine"]["models"]["deepseek-v4-1-flash-261017"]["modalities"]["input"],
            serde_json::json!(["text", "image"]),
        );
    }

    /// The catalog carried GLM-5.4 a day after the entry was written; the
    /// overlay must not keep rewriting what the catalog now says.
    #[test]
    fn the_overlay_leaves_glm_5_4_to_the_catalog() {
        let mut snapshot = serde_json::json!({
            "zhipuai-coding-plan": {
                "models": {
                    "glm-5.4": {
                        "name": "GLM-5.4",
                        "limit": { "context": 1000000, "output": 131072 },
                        "modalities": { "input": ["text", "image", "video", "pdf"], "output": ["text"] },
                    },
                },
            },
        });
        let before = snapshot["zhipuai-coding-plan"]["models"]["glm-5.4"].clone();
        apply_overlay(&mut snapshot);
        assert_eq!(
            snapshot["zhipuai-coding-plan"]["models"]["glm-5.4"], before,
            "an entry the catalog carries is left exactly as it was"
        );
    }

    #[test]
    fn the_overlay_inserts_a_provider_the_catalog_does_not_name() {
        let mut snapshot = serde_json::json!({ "zhipuai": { "models": {} } });
        apply_overlay(&mut snapshot);
        assert!(snapshot.get("volcengine").is_none());
        let provider = &snapshot["tokengp"];
        assert_eq!(
            provider["api"],
            serde_json::json!("https://api.tokengp.com/v1")
        );
        assert_eq!(
            provider["npm"],
            serde_json::json!("@ai-sdk/openai-compatible")
        );
        assert_eq!(
            provider["models"].as_object().map(|models| models.len()),
            Some(5)
        );
        assert_eq!(
            provider["models"]["kimi-k3"]["limit"]["context"],
            serde_json::json!(1048576)
        );
    }

    #[test]
    fn the_overlay_keeps_the_identity_of_a_provider_the_catalog_now_names() {
        let mut snapshot = serde_json::json!({
            "tokengp": {
                "name": "TokenGP (catalog)",
                "api": "https://catalog.example/v1",
                "models": { "glm-5.3": { "name": "Catalog GLM" } },
            },
        });
        apply_overlay(&mut snapshot);
        assert_eq!(
            snapshot["tokengp"]["name"],
            serde_json::json!("TokenGP (catalog)")
        );
        assert_eq!(
            snapshot["tokengp"]["api"],
            serde_json::json!("https://catalog.example/v1")
        );
        assert_eq!(
            snapshot["tokengp"]["models"]
                .as_object()
                .map(|models| models.len()),
            Some(1),
            "the catalog's model list is authoritative once it names the provider"
        );
    }

    #[test]
    fn the_newest_snapshot_wins_over_the_shipped_copy() {
        let directory = tempfile::tempdir().unwrap();
        let old = directory.path().join("old.json");
        let new = directory.path().join("new.json");
        std::fs::write(&old, r#"{"old":{}}"#).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
            .unwrap();
        std::fs::write(&new, r#"{"new":{}}"#).unwrap();
        let expected = new.clone();
        let picked = newest_snapshot(vec![old, new]);
        assert_eq!(
            picked.first().map(|source| source.path.as_path()),
            Some(expected.as_path()),
            "the newest candidate leads the list"
        );
    }

    /// A newer file that cannot be parsed must not hide the readable copy
    /// behind it: the walk continues in age order until one parses.
    #[test]
    fn an_unreadable_newest_snapshot_falls_back_to_the_next() {
        let directory = tempfile::tempdir().unwrap();
        let readable = directory.path().join("readable.json");
        let broken = directory.path().join("broken.json");
        std::fs::write(&readable, r#"{"readable":{}}"#).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&readable)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
            .unwrap();
        std::fs::write(&broken, b"not json").unwrap();
        let sources = newest_snapshot(vec![readable, broken]);
        let (_, document) = first_readable(sources).expect("readable fallback");
        assert!(document.get("readable").is_some(), "{document:?}");
    }
}
