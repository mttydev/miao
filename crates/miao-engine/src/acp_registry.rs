//! ACP (Agent Client Protocol) Registry & atomic tool installer.
//!
//! Parses curated and custom ACP agent entries, displays source & trust
//! metadata, streams binary downloads with SHA-256 verification, and installs
//! atomically into `~/.miao/tools/<agent>/<version>` (or `MIAO_TOOLS_DIR`).
//!
//! All installation, verification, and configuration writes stay strictly in
//! the Rust host layer per `specs/adr-external-agent-host.md`.

use crate::acp_client::{AgentConfig, Registry};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Maximum downloaded artifact size (256 MiB).
const MAX_ARTIFACT_BYTES: u64 = 256 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Source trust tier surfaced transparently to CLI and desktop UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustTier {
    Official,
    Community,
    #[default]
    Custom,
}

impl TrustTier {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "official" => Self::Official,
            "community" => Self::Community,
            _ => Self::Custom,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::Community => "community",
            Self::Custom => "custom",
        }
    }
}

/// Curated ACP agent catalog entry (metadata + command template + trust info).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub homepage: String,
    pub trust: TrustTier,
    pub command: Vec<String>,
    pub install_hint: String,
}

/// Manifest written atomically beside an installed tool at
/// `~/.miao/tools/<agent>/<version>/manifest.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledManifest {
    pub name: String,
    pub version: String,
    pub trust: TrustTier,
    pub source_url: String,
    pub sha256: String,
    pub binary_path: String,
    pub command: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub auto_approve: bool,
    pub installed_at_ms: u64,
}

/// Unified summary of one configured/installed external ACP agent returned by
/// `miao acp list` and `Command::AcpList`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedAgentEntry {
    pub name: String,
    pub command: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub trust: TrustTier,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_dir: Option<String>,
    pub auto_approve: bool,
    pub installed: bool,
    pub available_on_path: bool,
}

/// Request payload for `miao acp add` / `Command::AcpAdd`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AddAgentRequest {
    pub name: String,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub binary_name: Option<String>,
    #[serde(default)]
    pub trust: Option<TrustTier>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub auto_approve: bool,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// Built-in curated catalog of well-known external ACP agents.
pub fn builtin_catalog() -> Vec<CatalogEntry> {
    vec![
        CatalogEntry {
            id: "claude-code".into(),
            name: "Claude Code (ACP)".into(),
            description: "Anthropic Claude Code via Agent Client Protocol".into(),
            homepage: "https://github.com/agentclientprotocol/claude-agent-acp".into(),
            trust: TrustTier::Official,
            command: vec!["claude-agent-acp".into()],
            install_hint: "npm install -g @agentclientprotocol/claude-agent-acp".into(),
        },
        CatalogEntry {
            id: "codex".into(),
            name: "Codex (ACP)".into(),
            description: "OpenAI Codex CLI via Agent Client Protocol".into(),
            homepage: "https://github.com/agentclientprotocol/codex-acp".into(),
            trust: TrustTier::Official,
            command: vec!["codex-acp".into()],
            install_hint: "npm install -g @agentclientprotocol/codex-acp".into(),
        },
        CatalogEntry {
            id: "gemini".into(),
            name: "Gemini CLI (ACP)".into(),
            description: "Google Gemini CLI in ACP mode".into(),
            homepage: "https://github.com/google-gemini/gemini-cli".into(),
            trust: TrustTier::Official,
            command: vec!["gemini".into(), "--experimental-acp".into()],
            install_hint: "npm install -g @google/gemini-cli".into(),
        },
        CatalogEntry {
            id: "agy".into(),
            name: "Antigravity (ACP)".into(),
            description: "Google Antigravity CLI over ACP".into(),
            homepage: "https://antigravity.google/docs/install".into(),
            trust: TrustTier::Official,
            command: vec!["agy".into(), "acp".into()],
            install_hint: "https://antigravity.google/docs/install".into(),
        },
    ]
}

/// Resolve the managed tools installation root (`~/.miao/tools`, overridable
/// via `MIAO_TOOLS_DIR` for deterministic isolation and tests).
pub fn default_tools_root() -> PathBuf {
    if let Ok(explicit) = std::env::var("MIAO_TOOLS_DIR") {
        if !explicit.trim().is_empty() {
            return PathBuf::from(explicit);
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".miao").join("tools")
}

/// Resolve the default user config directory (`~/.config/miao` or
/// `MIAO_CONFIG_DIR`).
pub fn default_config_dir() -> PathBuf {
    if let Ok(explicit) = std::env::var("MIAO_CONFIG_DIR") {
        if !explicit.trim().is_empty() {
            return PathBuf::from(explicit);
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".config").join("miao")
}

/// Validate a safe single-segment identifier for `<agent>` or `<version>` paths.
pub fn validate_segment(label: &str, value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(format!("{label} must be 1..64 characters"));
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains("..") {
        return Err(format!("{label} contains invalid path traversal sequence"));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(format!(
            "{label} may only contain ASCII letters, digits, '-', '_', and '.'"
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validate a canonical 64-character lowercase hexadecimal SHA-256 digest.
pub fn validate_sha256(digest: &str) -> Result<String, String> {
    let normalized = digest.trim().to_ascii_lowercase();
    if normalized.len() != 64 || !normalized.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "expected a 64-character hex SHA-256 digest, got '{}'",
            digest.trim()
        ));
    }
    Ok(normalized)
}

/// Stream a binary artifact from `http(s)://` or `file://`, verify its SHA-256
/// digest on the fly, and atomically install into
/// `<tools_root>/<agent>/<version>/`.
pub async fn install_verified_artifact(
    tools_root: &Path,
    req: &AddAgentRequest,
) -> Result<InstalledManifest, String> {
    let name = validate_segment("agent name", &req.name)?;
    let version = validate_segment("version", req.version.as_deref().unwrap_or("latest"))?;
    let url = req
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "artifact url is required for verified install".to_string())?;
    let expected_sha = validate_sha256(
        req.sha256
            .as_deref()
            .ok_or_else(|| "sha256 digest is required when installing from a url".to_string())?,
    )?;
    let binary_name = validate_segment("binary name", req.binary_name.as_deref().unwrap_or(&name))?;

    let agent_root = tools_root.join(&name);
    fs::create_dir_all(&agent_root).map_err(|e| {
        format!(
            "failed to create tools directory {}: {e}",
            agent_root.display()
        )
    })?;

    let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
    let staging_dir = agent_root.join(format!(".staging-{version}-{}-{seq}", std::process::id()));
    fs::create_dir_all(&staging_dir)
        .map_err(|e| format!("failed to create staging directory: {e}"))?;

    let staging_bin = staging_dir.join(&binary_name);
    let download_result = stream_to_file_and_hash(url, &staging_bin).await;
    let actual_sha = match download_result {
        Ok(sha) => sha,
        Err(err) => {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(err);
        }
    };

    if actual_sha != expected_sha {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(format!(
            "sha256 mismatch for '{name}' ({version}): expected {expected_sha}, got {actual_sha}; aborted install"
        ));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&staging_bin, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("failed to mark installed binary executable: {e}"))?;
    }

    let target_dir = agent_root.join(&version);
    let final_bin = target_dir.join(&binary_name);
    let mut command = vec![final_bin.to_string_lossy().into_owned()];
    if req.command.len() > 1 {
        command.extend(req.command[1..].iter().cloned());
    }

    let manifest = InstalledManifest {
        name: name.clone(),
        version: version.clone(),
        trust: req.trust.unwrap_or(TrustTier::Custom),
        source_url: url.to_owned(),
        sha256: actual_sha,
        binary_path: final_bin.to_string_lossy().into_owned(),
        command,
        description: req.description.clone(),
        auto_approve: req.auto_approve,
        installed_at_ms: now_ms(),
    };

    let manifest_bytes =
        serde_json::to_vec_pretty(&manifest).map_err(|e| format!("manifest encode failed: {e}"))?;
    if let Err(err) = fs::write(staging_dir.join("manifest.json"), manifest_bytes) {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(format!("failed to write install manifest: {err}"));
    }

    // Atomic swap into `<tools_root>/<name>/<version>`.
    let backup_dir = if target_dir.exists() {
        let backup = agent_root.join(format!(".backup-{version}-{}-{seq}", std::process::id()));
        fs::rename(&target_dir, &backup)
            .map_err(|e| format!("failed to rotate previous version: {e}"))?;
        Some(backup)
    } else {
        None
    };

    if let Err(err) = fs::rename(&staging_dir, &target_dir) {
        if let Some(backup) = backup_dir {
            let _ = fs::rename(&backup, &target_dir);
        }
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(format!("atomic install rename failed: {err}"));
    }

    if let Some(backup) = backup_dir {
        let _ = fs::remove_dir_all(&backup);
    }

    Ok(manifest)
}

async fn stream_to_file_and_hash(url: &str, dest: &Path) -> Result<String, String> {
    if let Some(local_path) = url.strip_prefix("file://") {
        let src = PathBuf::from(local_path);
        let dest_owned = dest.to_path_buf();
        return tokio::task::spawn_blocking(move || {
            let mut reader = fs::File::open(&src)
                .map_err(|e| format!("failed to open local artifact {}: {e}", src.display()))?;
            let mut writer = fs::File::create(&dest_owned)
                .map_err(|e| format!("failed to create staging file: {e}"))?;
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            let mut total = 0u64;
            loop {
                let n = std::io::Read::read(&mut reader, &mut buf)
                    .map_err(|e| format!("failed to read local artifact: {e}"))?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                if total > MAX_ARTIFACT_BYTES {
                    return Err(format!(
                        "artifact exceeds {MAX_ARTIFACT_BYTES} byte safety cap"
                    ));
                }
                hasher.update(&buf[..n]);
                writer
                    .write_all(&buf[..n])
                    .map_err(|e| format!("failed to write staging file: {e}"))?;
            }
            writer
                .flush()
                .map_err(|e| format!("failed to flush staging file: {e}"))?;
            Ok(hex_lower(&hasher.finalize()))
        })
        .await
        .map_err(|e| format!("blocking copy failed: {e}"))?;
    }

    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(format!(
            "unsupported artifact url scheme (expected https://, http://, or file://): {url}"
        ));
    }

    let client = reqwest::Client::builder()
        .timeout(DOWNLOAD_TIMEOUT)
        .build()
        .map_err(|e| format!("failed to initialize HTTP client: {e}"))?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("failed to download artifact: {e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "artifact download failed with HTTP {}",
            response.status()
        ));
    }

    let mut file =
        fs::File::create(dest).map_err(|e| format!("failed to create staging file: {e}"))?;
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("download stream error: {e}"))?;
        total += bytes.len() as u64;
        if total > MAX_ARTIFACT_BYTES {
            return Err(format!(
                "artifact exceeds {MAX_ARTIFACT_BYTES} byte safety cap"
            ));
        }
        hasher.update(&bytes);
        file.write_all(&bytes)
            .map_err(|e| format!("failed to write downloaded bytes: {e}"))?;
    }
    file.flush()
        .map_err(|e| format!("failed to flush downloaded file: {e}"))?;
    Ok(hex_lower(&hasher.finalize()))
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Add (and optionally download + sha256-verify + atomically install) an
/// external ACP agent, persisting its config entry in `<config_dir>/miao.json`.
pub async fn add_agent(
    tools_root: &Path,
    config_dir: &Path,
    mut req: AddAgentRequest,
) -> Result<ManagedAgentEntry, String> {
    let name = validate_segment("agent name", &req.name)?;
    req.name = name.clone();

    // If neither command nor url was supplied, look up the curated catalog.
    let catalog_match = builtin_catalog().into_iter().find(|c| c.id == name);
    if req.command.is_empty() && req.url.is_none() {
        if let Some(cat) = &catalog_match {
            req.command = cat.command.clone();
            if req.description.is_none() {
                req.description = Some(cat.description.clone());
            }
            if req.trust.is_none() {
                req.trust = Some(cat.trust);
            }
        } else {
            return Err(format!(
                "unknown catalog agent '{name}'; supply --command <bin> or --url <url> --sha256 <hex>"
            ));
        }
    }

    let manifest = if req.url.is_some() {
        Some(install_verified_artifact(tools_root, &req).await?)
    } else {
        None
    };

    let command = match &manifest {
        Some(m) => m.command.clone(),
        None => req.command.clone(),
    };
    if command.is_empty() {
        return Err("acp agent command cannot be empty".into());
    }

    let trust = manifest
        .as_ref()
        .map(|m| m.trust)
        .or(req.trust)
        .or_else(|| catalog_match.as_ref().map(|c| c.trust))
        .unwrap_or(TrustTier::Custom);
    let source_url = manifest
        .as_ref()
        .map(|m| m.source_url.clone())
        .or_else(|| catalog_match.as_ref().map(|c| c.homepage.clone()));
    let version = manifest.as_ref().map(|m| m.version.clone());
    let sha256 = manifest.as_ref().map(|m| m.sha256.clone());
    let install_dir = manifest.as_ref().map(|m| {
        tools_root
            .join(&m.name)
            .join(&m.version)
            .to_string_lossy()
            .into_owned()
    });
    let description = manifest
        .as_ref()
        .and_then(|m| m.description.clone())
        .or(req.description.clone());

    write_config_entry(
        config_dir,
        &name,
        &command,
        description.as_deref(),
        trust,
        source_url.as_deref(),
        version.as_deref(),
        sha256.as_deref(),
        req.auto_approve,
        &req.env,
    )?;

    Ok(ManagedAgentEntry {
        name,
        available_on_path: binary_available(&command),
        command,
        description,
        trust,
        source_url,
        version,
        sha256,
        install_dir,
        auto_approve: req.auto_approve,
        installed: manifest.is_some(),
    })
}

/// Remove an external ACP agent from `<config_dir>/miao.json` and delete its
/// managed tool directory under `<tools_root>/<name>` if present.
pub fn remove_agent(tools_root: &Path, config_dir: &Path, name: &str) -> Result<bool, String> {
    let name = validate_segment("agent name", name)?;
    let removed_config = remove_config_entry(config_dir, &name)?;
    let tool_dir = tools_root.join(&name);
    let removed_dir = if tool_dir.exists() {
        fs::remove_dir_all(&tool_dir)
            .map_err(|e| format!("failed to remove {}: {e}", tool_dir.display()))?;
        true
    } else {
        false
    };
    Ok(removed_config || removed_dir)
}

/// List all configured and installed external ACP agents with trust, source,
/// version, and binary availability metadata.
pub fn list_agents(tools_root: &Path, config_dirs: &[PathBuf]) -> Vec<ManagedAgentEntry> {
    let registry = Registry::load_dirs(config_dirs);
    let manifests = scan_installed_manifests(tools_root);
    let catalog = builtin_catalog();
    let mut entries = BTreeMap::new();

    for agent in registry.list() {
        let installed = manifests.get(&agent.name);
        let cat = catalog
            .iter()
            .find(|c| c.id == agent.name || c.command == agent.command);
        let trust = installed
            .map(|m| m.trust)
            .or_else(|| agent.trust.as_deref().map(TrustTier::parse))
            .or_else(|| cat.map(|c| c.trust))
            .unwrap_or(TrustTier::Custom);
        entries.insert(
            agent.name.clone(),
            ManagedAgentEntry {
                name: agent.name.clone(),
                available_on_path: binary_available(&agent.command),
                command: agent.command.clone(),
                description: agent
                    .description
                    .clone()
                    .or_else(|| installed.and_then(|m| m.description.clone()))
                    .or_else(|| cat.map(|c| c.description.clone())),
                trust,
                source_url: installed
                    .map(|m| m.source_url.clone())
                    .or_else(|| agent.source_url.clone())
                    .or_else(|| cat.map(|c| c.homepage.clone())),
                version: installed
                    .map(|m| m.version.clone())
                    .or_else(|| agent.version.clone()),
                sha256: installed
                    .map(|m| m.sha256.clone())
                    .or_else(|| agent.sha256.clone()),
                install_dir: installed.map(|m| {
                    tools_root
                        .join(&m.name)
                        .join(&m.version)
                        .to_string_lossy()
                        .into_owned()
                }),
                auto_approve: agent.auto_approve,
                installed: installed.is_some(),
            },
        );
    }

    // Include tools installed in `~/.miao/tools` even if not yet listed in miao.json.
    for (name, m) in manifests {
        entries.entry(name).or_insert_with(|| ManagedAgentEntry {
            name: m.name.clone(),
            available_on_path: binary_available(&m.command),
            command: m.command.clone(),
            description: m.description.clone(),
            trust: m.trust,
            source_url: Some(m.source_url.clone()),
            version: Some(m.version.clone()),
            sha256: Some(m.sha256.clone()),
            install_dir: Some(
                tools_root
                    .join(&m.name)
                    .join(&m.version)
                    .to_string_lossy()
                    .into_owned(),
            ),
            auto_approve: m.auto_approve,
            installed: true,
        });
    }

    entries.into_values().collect()
}

/// Built-in curated catalog enriched with live PATH availability.
pub fn builtin_catalog_with_availability() -> Vec<Value> {
    builtin_catalog()
        .into_iter()
        .map(|entry| {
            let available = binary_available(&entry.command);
            json!({
                "id": entry.id,
                "name": entry.name,
                "description": entry.description,
                "homepage": entry.homepage,
                "trust": entry.trust,
                "command": entry.command,
                "install_hint": entry.install_hint,
                "available_on_path": available,
            })
        })
        .collect()
}

/// Resolve an [`AgentConfig`] by name from config directories,
/// `~/.miao/tools/<name>/<version>/manifest.json`, or a PATH-available
/// built-in official catalog entry (such as `gemini` or `agy`).
pub fn resolve_agent_config(
    tools_root: &Path,
    config_dirs: &[PathBuf],
    name: &str,
) -> Option<AgentConfig> {
    let registry = Registry::load_dirs(config_dirs);
    if let Some(cfg) = registry.get(name) {
        return Some(cfg.clone());
    }
    let manifests = scan_installed_manifests(tools_root);
    if let Some(m) = manifests.get(name) {
        return Some(AgentConfig {
            name: m.name.clone(),
            command: m.command.clone(),
            description: m.description.clone(),
            env: BTreeMap::new(),
            auto_approve: m.auto_approve,
            timeout_secs: 600,
            trust: Some(m.trust.as_str().to_owned()),
            source_url: Some(m.source_url.clone()),
            version: Some(m.version.clone()),
            sha256: Some(m.sha256.clone()),
        });
    }
    let cat = builtin_catalog().into_iter().find(|c| c.id == name)?;
    if !binary_available(&cat.command) {
        return None;
    }
    Some(AgentConfig {
        name: cat.id,
        command: cat.command,
        description: Some(cat.description),
        env: BTreeMap::new(),
        auto_approve: false,
        timeout_secs: 600,
        trust: Some(cat.trust.as_str().to_owned()),
        source_url: Some(cat.homepage),
        version: None,
        sha256: None,
    })
}

fn scan_installed_manifests(tools_root: &Path) -> BTreeMap<String, InstalledManifest> {
    let mut out = BTreeMap::new();
    let Ok(agents) = fs::read_dir(tools_root) else {
        return out;
    };
    for agent_entry in agents.flatten() {
        let agent_path = agent_entry.path();
        if !agent_path.is_dir() {
            continue;
        }
        let Ok(versions) = fs::read_dir(&agent_path) else {
            continue;
        };
        let mut newest: Option<InstalledManifest> = None;
        for ver_entry in versions.flatten() {
            let ver_path = ver_entry.path();
            let ver_name = ver_entry.file_name();
            if ver_name.to_string_lossy().starts_with('.') || !ver_path.is_dir() {
                continue;
            }
            let manifest_path = ver_path.join("manifest.json");
            let Ok(bytes) = fs::read(&manifest_path) else {
                continue;
            };
            let Ok(manifest) = serde_json::from_slice::<InstalledManifest>(&bytes) else {
                continue;
            };
            if newest
                .as_ref()
                .is_none_or(|cur| manifest.installed_at_ms >= cur.installed_at_ms)
            {
                newest = Some(manifest);
            }
        }
        if let Some(manifest) = newest {
            out.insert(manifest.name.clone(), manifest);
        }
    }
    out
}

fn binary_available(command: &[String]) -> bool {
    let Some(program) = command.first() else {
        return false;
    };
    let path = Path::new(program);
    if path.is_absolute() || program.contains(['/', '\\']) {
        return path.is_file();
    }
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into())
            .split(';')
            .map(str::to_owned)
            .collect()
    } else {
        Vec::new()
    };
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| {
            dir.join(program).is_file()
                || extensions
                    .iter()
                    .any(|ext| dir.join(format!("{program}{ext}")).is_file())
        })
    })
}

fn config_file_path(config_dir: &Path) -> PathBuf {
    let jsonc = config_dir.join("miao.jsonc");
    let json = config_dir.join("miao.json");
    if json.exists() {
        json
    } else if jsonc.exists() {
        jsonc
    } else {
        json
    }
}

fn read_config_object(path: &Path) -> Result<Map<String, Value>, String> {
    if !path.exists() {
        return Ok(Map::new());
    }
    let text =
        fs::read_to_string(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let stripped = strip_jsonc_comments(&text);
    let value: Value = serde_json::from_str(&stripped)
        .map_err(|e| format!("failed to parse {}: {e}", path.display()))?;
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(format!("{} root must be a JSON object", path.display())),
    }
}

#[allow(clippy::too_many_arguments)]
fn write_config_entry(
    config_dir: &Path,
    name: &str,
    command: &[String],
    description: Option<&str>,
    trust: TrustTier,
    source_url: Option<&str>,
    version: Option<&str>,
    sha256: Option<&str>,
    auto_approve: bool,
    env: &BTreeMap<String, String>,
) -> Result<(), String> {
    fs::create_dir_all(config_dir)
        .map_err(|e| format!("failed to create config dir {}: {e}", config_dir.display()))?;
    let path = config_file_path(config_dir);
    let mut root = read_config_object(&path)?;
    let acp = root
        .entry("acp".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let acp_map = acp
        .as_object_mut()
        .ok_or_else(|| "config \"acp\" field must be an object".to_string())?;

    let mut entry = Map::new();
    entry.insert("command".into(), json!(command));
    entry.insert("trust".into(), json!(trust.as_str()));
    entry.insert("auto_approve".into(), json!(auto_approve));
    if let Some(desc) = description.filter(|s| !s.trim().is_empty()) {
        entry.insert("description".into(), json!(desc));
    }
    if let Some(src) = source_url.filter(|s| !s.trim().is_empty()) {
        entry.insert("source_url".into(), json!(src));
    }
    if let Some(ver) = version.filter(|s| !s.trim().is_empty()) {
        entry.insert("version".into(), json!(ver));
    }
    if let Some(hash) = sha256.filter(|s| !s.trim().is_empty()) {
        entry.insert("sha256".into(), json!(hash));
    }
    if !env.is_empty() {
        entry.insert("env".into(), json!(env));
    }
    acp_map.insert(name.to_owned(), Value::Object(entry));

    write_json_atomic(&path, &Value::Object(root))
}

fn remove_config_entry(config_dir: &Path, name: &str) -> Result<bool, String> {
    let path = config_file_path(config_dir);
    if !path.exists() {
        return Ok(false);
    }
    let mut root = read_config_object(&path)?;
    let removed = root
        .get_mut("acp")
        .and_then(Value::as_object_mut)
        .and_then(|acp| acp.remove(name))
        .is_some();
    if removed {
        write_json_atomic(&path, &Value::Object(root))?;
    }
    Ok(removed)
}

fn write_json_atomic(path: &Path, value: &Value) -> Result<(), String> {
    let bytes =
        serde_json::to_vec_pretty(value).map_err(|e| format!("failed to serialize config: {e}"))?;
    let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
    let staging = path.with_extension(format!("tmp-{}-{seq}", std::process::id()));
    fs::write(&staging, bytes).map_err(|e| format!("failed to write temp config: {e}"))?;
    fs::rename(&staging, path).map_err(|e| format!("failed to replace config file: {e}"))?;
    Ok(())
}

/// Minimal JSONC comment stripper so updating a `miao.jsonc` file with `//` or
/// `/* */` comments works reliably without extra crates.
fn strip_jsonc_comments(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == '/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn atomic_verified_install_succeeds_and_rejects_sha256_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let tools_root = dir.path().join("tools");
        let config_dir = dir.path().join("config");
        let artifact = dir.path().join("fake-agent.sh");
        let body = b"#!/bin/sh\necho ok\n";
        fs::write(&artifact, body).unwrap();
        let valid_sha = crate::permission::digest(body);
        let url = format!("file://{}", artifact.display());

        // 1. Mismatched SHA-256 is rejected and leaves no installed directory.
        let bad_req = AddAgentRequest {
            name: "demo-agent".into(),
            url: Some(url.clone()),
            sha256: Some("0".repeat(64)),
            version: Some("1.0.0".into()),
            trust: Some(TrustTier::Community),
            description: Some("Demo ACP agent".into()),
            ..Default::default()
        };
        let err = add_agent(&tools_root, &config_dir, bad_req)
            .await
            .unwrap_err();
        assert!(err.contains("sha256 mismatch"), "unexpected err: {err}");
        assert!(!tools_root.join("demo-agent").join("1.0.0").exists());

        // 2. Valid SHA-256 installs atomically to `<tools_root>/demo-agent/1.0.0`
        //    and registers in `miao.json`.
        let good_req = AddAgentRequest {
            name: "demo-agent".into(),
            url: Some(url),
            sha256: Some(valid_sha.clone()),
            version: Some("1.0.0".into()),
            trust: Some(TrustTier::Community),
            description: Some("Demo ACP agent".into()),
            ..Default::default()
        };
        let installed = add_agent(&tools_root, &config_dir, good_req).await.unwrap();
        assert!(installed.installed);
        assert_eq!(installed.trust, TrustTier::Community);
        assert_eq!(installed.version.as_deref(), Some("1.0.0"));
        assert_eq!(installed.sha256.as_deref(), Some(valid_sha.as_str()));
        assert!(tools_root
            .join("demo-agent")
            .join("1.0.0")
            .join("manifest.json")
            .exists());

        let listed = list_agents(&tools_root, std::slice::from_ref(&config_dir));
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "demo-agent");

        // 3. Remove cleans up both config entry and installed tool directory.
        assert!(remove_agent(&tools_root, &config_dir, "demo-agent").unwrap());
        assert!(!tools_root.join("demo-agent").exists());
        assert!(list_agents(&tools_root, &[config_dir]).is_empty());
    }

    #[test]
    fn rejects_path_traversal_in_agent_and_version_names() {
        assert!(validate_segment("agent", "../escape").is_err());
        assert!(validate_segment("agent", "foo/bar").is_err());
        assert!(validate_segment("version", "..").is_err());
        assert_eq!(
            validate_segment("agent", "claude-code").unwrap(),
            "claude-code"
        );
    }
}
