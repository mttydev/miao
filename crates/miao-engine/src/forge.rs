//! Structured source-control / forge service (Phase 1-B).
//!
//! Resolves GitHub repository metadata from local Git remotes (preferring
//! `upstream` over `origin` for PR targets while retaining fork owner for
//! branch lookups), reuses a pooled `reqwest` client with ETag/short-TTL
//! caching, never leaks tokens into logs or errors, and supports both parallel
//! read queries (PR list, detail, checks, reviews, structured review guide) and
//! explicit write actions (create, comment, merge, close) with cache invalidation.

use crate::{protocol::Error, store::Store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    process::Stdio,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::process::Command;

const GIT_TIMEOUT: Duration = Duration::from_secs(5);
const GH_TOKEN_TIMEOUT: Duration = Duration::from_secs(5);
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const CACHE_TTL: Duration = Duration::from_secs(15);
const MAX_CACHE_ENTRIES: usize = 128;
const MAX_COMMENT_CHARS: usize = 600;
const MAX_PATCH_EXCERPT_CHARS: usize = 1200;
const MAX_REVIEW_GUIDE_STEPS: usize = 40;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoInfo {
    pub repository: bool,
    pub supported: bool,
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fork_owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrSummary {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub draft: bool,
    pub url: String,
    pub head_branch: String,
    pub base_branch: String,
    pub author: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrCheck {
    pub name: String,
    pub status: String,
    pub conclusion: String,
    pub bucket: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrReviewNote {
    pub author: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submitted_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrDetail {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub draft: bool,
    pub url: String,
    pub branch: String,
    pub base_branch: String,
    pub author: String,
    pub head_sha: String,
    pub passed_checks: usize,
    pub pending_checks: usize,
    pub failed_checks: Vec<PrCheck>,
    pub checks: Vec<PrCheck>,
    pub review_notes: Vec<PrReviewNote>,
    pub authenticated: bool,
    pub cached: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrCreateResult {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub draft: bool,
    pub url: String,
    pub head_branch: String,
    pub base_branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrCommentResult {
    pub number: u64,
    pub comment_id: u64,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrMergeResult {
    pub number: u64,
    pub merged: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
    pub message: String,
    pub branch_deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrCloseResult {
    pub number: u64,
    pub state: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrReviewStep {
    pub order: usize,
    pub path: String,
    pub category: String,
    pub risk: String,
    pub status: String,
    pub additions: usize,
    pub deletions: usize,
    pub hint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch_excerpt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrReviewGuide {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub branch: String,
    pub base_branch: String,
    pub total_files: usize,
    pub total_additions: usize,
    pub total_deletions: usize,
    pub risk_flags: Vec<String>,
    pub summary: String,
    pub steps: Vec<PrReviewStep>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRemote {
    pub provider: String,
    pub host: String,
    pub owner: String,
    pub repo: String,
}

struct CacheEntry {
    etag: Option<String>,
    body: Value,
    fetched_at: Instant,
}

static HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static RESPONSE_CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();

fn http_client() -> &'static reqwest::Client {
    HTTP_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(HTTP_TIMEOUT)
            .user_agent("miao-engine/forge")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

fn cache_store() -> &'static Mutex<HashMap<String, CacheEntry>> {
    RESPONSE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

impl Store {
    pub async fn repo_info(&self, session: &str) -> Result<Value, Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        serde_json::to_value(info).map_err(Error::from)
    }

    pub async fn pr_list(
        &self,
        session: &str,
        state: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Value, Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        if !info.repository || !info.supported {
            return Ok(json!({
                "repo": info,
                "authenticated": false,
                "pulls": [],
            }));
        }
        let host = info.host.as_deref().unwrap_or("github.com");
        let owner = info.owner.as_deref().unwrap_or_default();
        let repo = info.repo.as_deref().unwrap_or_default();
        let token = resolve_github_token(host).await;
        let base = github_api_base(host);
        let state = match state.unwrap_or("open") {
            "closed" => "closed",
            "all" => "all",
            _ => "open",
        };
        let per_page = limit.unwrap_or(20).clamp(1, 50);
        let pulls = fetch_pr_list(&base, owner, repo, state, per_page, token.as_deref()).await?;
        Ok(json!({
            "repo": info,
            "authenticated": token.is_some(),
            "pulls": pulls,
        }))
    }

    pub async fn pr_detail(&self, session: &str, number: Option<u64>) -> Result<Value, Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        if !info.repository || !info.supported {
            return Ok(json!({
                "repo": info,
                "pr": Value::Null,
            }));
        }
        let host = info.host.as_deref().unwrap_or("github.com");
        let owner = info.owner.as_deref().unwrap_or_default();
        let repo = info.repo.as_deref().unwrap_or_default();
        let token = resolve_github_token(host).await;
        let base = github_api_base(host);
        let resolved_number = match number {
            Some(n) => Some(n),
            None => {
                let branch = info.branch.as_deref().unwrap_or_default();
                if branch.is_empty() || branch == "HEAD" {
                    None
                } else {
                    let head_owner = info.fork_owner.as_deref().unwrap_or(owner);
                    find_branch_pr_number(&base, owner, repo, head_owner, branch, token.as_deref())
                        .await?
                }
            }
        };
        let Some(pr_number) = resolved_number else {
            return Ok(json!({
                "repo": info,
                "pr": Value::Null,
            }));
        };
        let detail = fetch_pr_detail(&base, owner, repo, pr_number, token.as_deref()).await?;
        Ok(json!({
            "repo": info,
            "pr": detail,
        }))
    }

    pub async fn pr_create(
        &self,
        session: &str,
        title: Option<&str>,
        body: Option<&str>,
        base_branch: Option<&str>,
        head_branch: Option<&str>,
        draft: bool,
    ) -> Result<Value, Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        let (host, owner, repo) = require_github_repo(&info)?;
        let token = require_github_token(&host).await?;
        let api_base = github_api_base(&host);

        let local_branch = head_branch
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| info.branch.clone())
            .filter(|b| !b.is_empty() && b != "HEAD")
            .ok_or_else(|| Error::Invalid("cannot create PR from detached HEAD".into()))?;
        let head = match info.fork_owner.as_deref() {
            Some(fork_owner) if !fork_owner.eq_ignore_ascii_case(&owner) => {
                format!("{fork_owner}:{local_branch}")
            }
            _ => local_branch.clone(),
        };

        let resolved_base = match base_branch.map(str::trim).filter(|s| !s.is_empty()) {
            Some(b) => b.to_string(),
            None => fetch_default_branch(&api_base, &owner, &repo, Some(&token)).await?,
        };

        let resolved_title = match title.map(str::trim).filter(|s| !s.is_empty()) {
            Some(t) => t.to_string(),
            None => run_git(&root, &["log", "-1", "--pretty=%s"])
                .await?
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| local_branch.clone()),
        };

        let created = create_pr(
            &api_base,
            &owner,
            &repo,
            &resolved_title,
            body.unwrap_or(""),
            &head,
            &resolved_base,
            draft,
            &token,
        )
        .await?;
        Ok(json!({
            "repo": info,
            "pr": created,
        }))
    }

    pub async fn pr_comment(&self, session: &str, number: u64, body: &str) -> Result<Value, Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        let (host, owner, repo) = require_github_repo(&info)?;
        let token = require_github_token(&host).await?;
        let api_base = github_api_base(&host);
        let result = comment_pr(&api_base, &owner, &repo, number, body, &token).await?;
        serde_json::to_value(result).map_err(Error::from)
    }

    pub async fn pr_merge(
        &self,
        session: &str,
        number: u64,
        method: Option<&str>,
        commit_title: Option<&str>,
        delete_branch: bool,
    ) -> Result<Value, Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        let (host, owner, repo) = require_github_repo(&info)?;
        let token = require_github_token(&host).await?;
        let api_base = github_api_base(&host);
        let result = merge_pr(
            &api_base,
            &owner,
            &repo,
            number,
            method,
            commit_title,
            delete_branch,
            &token,
        )
        .await?;
        serde_json::to_value(result).map_err(Error::from)
    }

    pub async fn pr_close(&self, session: &str, number: u64) -> Result<Value, Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        let (host, owner, repo) = require_github_repo(&info)?;
        let token = require_github_token(&host).await?;
        let api_base = github_api_base(&host);
        let result = close_pr(&api_base, &owner, &repo, number, &token).await?;
        serde_json::to_value(result).map_err(Error::from)
    }

    pub async fn pr_review_guide(
        &self,
        session: &str,
        number: Option<u64>,
    ) -> Result<Value, Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        if !info.repository || !info.supported {
            return Ok(json!({
                "repo": info,
                "guide": Value::Null,
            }));
        }
        let host = info.host.as_deref().unwrap_or("github.com");
        let owner = info.owner.as_deref().unwrap_or_default();
        let repo = info.repo.as_deref().unwrap_or_default();
        let token = resolve_github_token(host).await;
        let base = github_api_base(host);
        let resolved_number = match number {
            Some(n) => Some(n),
            None => {
                let branch = info.branch.as_deref().unwrap_or_default();
                if branch.is_empty() || branch == "HEAD" {
                    None
                } else {
                    let head_owner = info.fork_owner.as_deref().unwrap_or(owner);
                    find_branch_pr_number(&base, owner, repo, head_owner, branch, token.as_deref())
                        .await?
                }
            }
        };
        let Some(pr_number) = resolved_number else {
            return Ok(json!({
                "repo": info,
                "guide": Value::Null,
            }));
        };
        let guide = fetch_pr_review_guide(&base, owner, repo, pr_number, token.as_deref()).await?;
        Ok(json!({
            "repo": info,
            "guide": guide,
        }))
    }
}

pub fn parse_remote_url(raw: &str) -> Option<ParsedRemote> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (host, path) = if let Some(rest) = trimmed.strip_prefix("git@") {
        let (h, p) = rest.split_once(':')?;
        (h.to_ascii_lowercase(), p)
    } else {
        let rest = trimmed
            .strip_prefix("https://")
            .or_else(|| trimmed.strip_prefix("http://"))
            .or_else(|| trimmed.strip_prefix("ssh://"))?;
        let without_user = rest
            .rsplit_once('@')
            .map(|(_, after)| after)
            .unwrap_or(rest);
        let (host_port, p) = without_user.split_once('/')?;
        let host = host_port
            .split_once(':')
            .map(|(h, _)| h)
            .unwrap_or(host_port);
        (host.to_ascii_lowercase(), p)
    };

    let clean_path = path.trim_matches('/').trim_end_matches(".git");
    let mut parts = clean_path.split('/');
    let owner = parts.next()?.trim();
    let repo = parts.next()?.trim();
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    let provider = if host == "github.com" || host.contains("github") {
        "github"
    } else if host == "gitlab.com" || host.contains("gitlab") {
        "gitlab"
    } else if host == "gitee.com" {
        "gitee"
    } else if host == "bitbucket.org" {
        "bitbucket"
    } else {
        "unknown"
    };
    Some(ParsedRemote {
        provider: provider.to_string(),
        host,
        owner: owner.to_string(),
        repo: repo.to_string(),
    })
}

pub fn select_preferred_remote(
    remotes: &[(String, String)],
) -> Option<(String, ParsedRemote, Option<String>)> {
    let mut parsed: Vec<(String, ParsedRemote)> = Vec::new();
    for (name, url) in remotes {
        if let Some(info) = parse_remote_url(url) {
            if !parsed.iter().any(|(existing, _)| existing == name) {
                parsed.push((name.clone(), info));
            }
        }
    }
    let origin_owner = parsed
        .iter()
        .find(|(name, _)| name == "origin")
        .map(|(_, info)| info.owner.clone());
    if let Some((name, info)) = parsed.iter().find(|(name, _)| name == "upstream") {
        return Some((name.clone(), info.clone(), origin_owner));
    }
    if let Some((name, info)) = parsed.iter().find(|(name, _)| name == "origin") {
        return Some((name.clone(), info.clone(), None));
    }
    parsed
        .into_iter()
        .next()
        .map(|(name, info)| (name, info, origin_owner))
}

pub fn redact_secret(input: &str, token: Option<&str>) -> String {
    let Some(secret) = token.filter(|t| t.len() >= 4) else {
        return input.to_string();
    };
    input.replace(secret, "[redacted]")
}

fn github_api_base(host: &str) -> String {
    if host.eq_ignore_ascii_case("github.com") {
        "https://api.github.com".to_string()
    } else {
        format!("https://{host}/api/v3")
    }
}

async fn run_git(root: &str, args: &[&str]) -> Result<Option<String>, Error> {
    let output = tokio::time::timeout(
        GIT_TIMEOUT,
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .stdin(Stdio::null())
            .output(),
    )
    .await
    .map_err(|_| Error::Invalid("git command timed out".into()))?
    .map_err(|error| Error::Invalid(format!("git could not run: {error}")))?;
    if !output.status.success() {
        return Ok(None);
    }
    Ok(Some(
        String::from_utf8_lossy(&output.stdout).trim().to_string(),
    ))
}

pub async fn detect_repo(root: &str) -> Result<RepoInfo, Error> {
    let Some(remotes_raw) = run_git(root, &["remote", "-v"]).await? else {
        return Ok(RepoInfo {
            repository: false,
            supported: false,
            provider: "none".into(),
            host: None,
            owner: None,
            repo: None,
            branch: None,
            remote: None,
            fork_owner: None,
            reason: Some("not a git repository".into()),
        });
    };
    let branch = run_git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await?
        .filter(|b| !b.is_empty());

    let remotes: Vec<(String, String)> = remotes_raw
        .lines()
        .filter_map(|line| {
            let mut cols = line.split_whitespace();
            let name = cols.next()?;
            let url = cols.next()?;
            let kind = cols.next().unwrap_or("");
            if !kind.is_empty() && kind != "(fetch)" {
                return None;
            }
            Some((name.to_string(), url.to_string()))
        })
        .collect();

    let Some((remote_name, parsed, fork_owner)) = select_preferred_remote(&remotes) else {
        return Ok(RepoInfo {
            repository: true,
            supported: false,
            provider: "none".into(),
            host: None,
            owner: None,
            repo: None,
            branch,
            remote: None,
            fork_owner: None,
            reason: Some("no supported git remote configured".into()),
        });
    };

    let supported = parsed.provider == "github";
    let reason = if supported {
        None
    } else {
        Some(format!(
            "provider '{}' is not yet supported by structured PR service",
            parsed.provider
        ))
    };

    Ok(RepoInfo {
        repository: true,
        supported,
        provider: parsed.provider,
        host: Some(parsed.host),
        owner: Some(parsed.owner),
        repo: Some(parsed.repo),
        branch,
        remote: Some(remote_name),
        fork_owner,
        reason,
    })
}

async fn resolve_github_token(host: &str) -> Option<String> {
    if host.eq_ignore_ascii_case("github.com") {
        for key in ["GH_TOKEN", "GITHUB_TOKEN"] {
            if let Ok(val) = std::env::var(key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    } else if let Ok(val) = std::env::var("GH_ENTERPRISE_TOKEN") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }

    let output = tokio::time::timeout(
        GH_TOKEN_TIMEOUT,
        Command::new("gh")
            .args(["auth", "token", "--hostname", host])
            .stdin(Stdio::null())
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let token = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

async fn github_get_json(url: &str, token: Option<&str>) -> Result<(Value, bool), Error> {
    let auth_tag = if token.is_some() { "auth" } else { "anon" };
    let cache_key = format!("{auth_tag}:{url}");
    let mut cached_etag: Option<String> = None;

    if let Ok(guard) = cache_store().lock() {
        if let Some(entry) = guard.get(&cache_key) {
            if entry.fetched_at.elapsed() < CACHE_TTL {
                return Ok((entry.body.clone(), true));
            }
            cached_etag = entry.etag.clone();
        }
    }

    let mut req = http_client()
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(secret) = token {
        req = req.bearer_auth(secret);
    }
    if let Some(etag) = cached_etag.as_deref() {
        req = req.header("If-None-Match", etag);
    }

    let resp = req.send().await.map_err(|error| {
        Error::Invalid(redact_secret(
            &format!("GitHub API request failed: {error}"),
            token,
        ))
    })?;

    if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
        if let Ok(mut guard) = cache_store().lock() {
            if let Some(entry) = guard.get_mut(&cache_key) {
                entry.fetched_at = Instant::now();
                return Ok((entry.body.clone(), true));
            }
        }
    }

    let status = resp.status();
    let etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let body_text = resp.text().await.map_err(|error| {
        Error::Invalid(redact_secret(
            &format!("GitHub API body read failed: {error}"),
            token,
        ))
    })?;

    if !status.is_success() {
        let message = serde_json::from_str::<Value>(&body_text)
            .ok()
            .and_then(|v| v["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        let hint = match status.as_u16() {
            401 => "GitHub authentication failed; refresh GH_TOKEN or `gh auth login`",
            403 | 429 => "GitHub API rate limit or permission denied",
            404 => "GitHub repository or PR not found",
            _ => "GitHub API returned an error",
        };
        return Err(Error::Invalid(redact_secret(
            &format!("{hint}: {message}"),
            token,
        )));
    }

    let value: Value = serde_json::from_str(&body_text).map_err(|error| {
        Error::Invalid(redact_secret(
            &format!("GitHub API returned invalid JSON: {error}"),
            token,
        ))
    })?;

    if let Ok(mut guard) = cache_store().lock() {
        if guard.len() >= MAX_CACHE_ENTRIES {
            let oldest_key = guard
                .iter()
                .min_by_key(|(_, entry)| entry.fetched_at)
                .map(|(k, _)| k.clone());
            if let Some(key) = oldest_key {
                guard.remove(&key);
            }
        }
        guard.insert(
            cache_key,
            CacheEntry {
                etag,
                body: value.clone(),
                fetched_at: Instant::now(),
            },
        );
    }

    Ok((value, false))
}

fn invalidate_repo_cache(owner: &str, repo: &str) {
    let needle = format!("/repos/{owner}/{repo}/");
    if let Ok(mut guard) = cache_store().lock() {
        guard.retain(|key, _| !key.contains(&needle));
    }
}

fn require_github_repo(info: &RepoInfo) -> Result<(String, String, String), Error> {
    if !info.repository {
        return Err(Error::Invalid("workspace is not a git repository".into()));
    }
    if !info.supported {
        return Err(Error::Invalid(
            info.reason
                .clone()
                .unwrap_or_else(|| "repository forge is not supported".into()),
        ));
    }
    let host = info.host.clone().unwrap_or_else(|| "github.com".into());
    let owner = info
        .owner
        .clone()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Invalid("repository owner could not be resolved".into()))?;
    let repo = info
        .repo
        .clone()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Invalid("repository name could not be resolved".into()))?;
    Ok((host, owner, repo))
}

async fn require_github_token(host: &str) -> Result<String, Error> {
    resolve_github_token(host).await.ok_or_else(|| {
        Error::Invalid(
            "GitHub authentication required; set GH_TOKEN or run `gh auth login`".into(),
        )
    })
}

async fn github_write_json(
    method: reqwest::Method,
    url: &str,
    token: &str,
    payload: Option<Value>,
) -> Result<Value, Error> {
    let mut req = http_client()
        .request(method, url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .bearer_auth(token);
    if let Some(body) = payload {
        req = req.json(&body);
    }

    let resp = req.send().await.map_err(|error| {
        Error::Invalid(redact_secret(
            &format!("GitHub API request failed: {error}"),
            Some(token),
        ))
    })?;

    let status = resp.status();
    let body_text = resp.text().await.map_err(|error| {
        Error::Invalid(redact_secret(
            &format!("GitHub API body read failed: {error}"),
            Some(token),
        ))
    })?;

    if !status.is_success() {
        let parsed = serde_json::from_str::<Value>(&body_text).ok();
        let detail = parsed
            .as_ref()
            .and_then(|v| v["errors"].as_array())
            .and_then(|arr| arr.first())
            .and_then(|e| e["message"].as_str())
            .map(str::to_owned);
        let message = parsed
            .as_ref()
            .and_then(|v| v["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        let combined = match detail {
            Some(extra) if !extra.is_empty() && extra != message => format!("{message} ({extra})"),
            _ => message,
        };
        let hint = match status.as_u16() {
            401 => "GitHub authentication failed; refresh GH_TOKEN or `gh auth login`",
            403 | 429 => "GitHub API permission denied or rate limit reached",
            404 => "GitHub repository or PR not found",
            405 | 409 => "GitHub pull request cannot be merged in its current state",
            422 => "GitHub rejected pull request parameters",
            _ => "GitHub API write failed",
        };
        return Err(Error::Invalid(redact_secret(
            &format!("{hint}: {combined}"),
            Some(token),
        )));
    }

    if body_text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&body_text).map_err(|error| {
        Error::Invalid(redact_secret(
            &format!("GitHub API returned invalid JSON: {error}"),
            Some(token),
        ))
    })
}

async fn fetch_default_branch(
    api_base: &str,
    owner: &str,
    repo: &str,
    token: Option<&str>,
) -> Result<String, Error> {
    let url = format!("{api_base}/repos/{owner}/{repo}");
    let (json, _) = github_get_json(&url, token).await?;
    Ok(json["default_branch"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("main")
        .to_string())
}

#[allow(clippy::too_many_arguments)]
pub async fn create_pr(
    api_base: &str,
    owner: &str,
    repo: &str,
    title: &str,
    body: &str,
    head: &str,
    base: &str,
    draft: bool,
    token: &str,
) -> Result<PrCreateResult, Error> {
    let trimmed_title = title.trim();
    if trimmed_title.is_empty() {
        return Err(Error::Invalid("PR title cannot be empty".into()));
    }
    let url = format!("{api_base}/repos/{owner}/{repo}/pulls");
    let created = github_write_json(
        reqwest::Method::POST,
        &url,
        token,
        Some(json!({
            "title": trimmed_title,
            "body": body.trim(),
            "head": head,
            "base": base,
            "draft": draft,
        })),
    )
    .await?;
    invalidate_repo_cache(owner, repo);
    Ok(PrCreateResult {
        number: created["number"].as_u64().unwrap_or(0),
        title: created["title"]
            .as_str()
            .unwrap_or(trimmed_title)
            .to_string(),
        state: created["state"].as_str().unwrap_or("open").to_string(),
        draft: created["draft"].as_bool().unwrap_or(draft),
        url: created["html_url"].as_str().unwrap_or("").to_string(),
        head_branch: created["head"]["ref"].as_str().unwrap_or(head).to_string(),
        base_branch: created["base"]["ref"].as_str().unwrap_or(base).to_string(),
    })
}

pub async fn comment_pr(
    api_base: &str,
    owner: &str,
    repo: &str,
    number: u64,
    body: &str,
    token: &str,
) -> Result<PrCommentResult, Error> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(Error::Invalid("PR comment cannot be empty".into()));
    }
    let url = format!("{api_base}/repos/{owner}/{repo}/issues/{number}/comments");
    let created = github_write_json(
        reqwest::Method::POST,
        &url,
        token,
        Some(json!({ "body": trimmed })),
    )
    .await?;
    invalidate_repo_cache(owner, repo);
    Ok(PrCommentResult {
        number,
        comment_id: created["id"].as_u64().unwrap_or(0),
        url: created["html_url"].as_str().unwrap_or("").to_string(),
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn merge_pr(
    api_base: &str,
    owner: &str,
    repo: &str,
    number: u64,
    method: Option<&str>,
    commit_title: Option<&str>,
    delete_branch: bool,
    token: &str,
) -> Result<PrMergeResult, Error> {
    let merge_method = match method.unwrap_or("squash").trim() {
        "merge" => "merge",
        "rebase" => "rebase",
        "squash" | "" => "squash",
        other => {
            return Err(Error::Invalid(format!(
                "unsupported merge method '{other}'; expected squash, merge, or rebase"
            )));
        }
    };

    let head_branch_to_delete = if delete_branch {
        let pr_url = format!("{api_base}/repos/{owner}/{repo}/pulls/{number}");
        github_get_json(&pr_url, Some(token))
            .await
            .ok()
            .and_then(|(val, _)| {
                let head_repo = val["head"]["repo"]["full_name"].as_str()?;
                let base_repo = val["base"]["repo"]["full_name"].as_str()?;
                let head_ref = val["head"]["ref"].as_str()?;
                if head_repo.eq_ignore_ascii_case(base_repo) && !head_ref.is_empty() {
                    Some(head_ref.to_string())
                } else {
                    None
                }
            })
    } else {
        None
    };

    let mut body = json!({ "merge_method": merge_method });
    if let Some(title) = commit_title.map(str::trim).filter(|s| !s.is_empty()) {
        body["commit_title"] = Value::String(title.to_string());
    }

    let url = format!("{api_base}/repos/{owner}/{repo}/pulls/{number}/merge");
    let merged = github_write_json(reqwest::Method::PUT, &url, token, Some(body)).await?;
    invalidate_repo_cache(owner, repo);

    let mut branch_deleted = false;
    if merged["merged"].as_bool().unwrap_or(false) {
        if let Some(branch_ref) = head_branch_to_delete {
            let delete_url = format!("{api_base}/repos/{owner}/{repo}/git/refs/heads/{branch_ref}");
            if github_write_json(reqwest::Method::DELETE, &delete_url, token, None)
                .await
                .is_ok()
            {
                branch_deleted = true;
            }
        }
    }

    Ok(PrMergeResult {
        number,
        merged: merged["merged"].as_bool().unwrap_or(false),
        sha: merged["sha"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        message: merged["message"]
            .as_str()
            .unwrap_or("Pull request merged")
            .to_string(),
        branch_deleted,
    })
}

pub async fn close_pr(
    api_base: &str,
    owner: &str,
    repo: &str,
    number: u64,
    token: &str,
) -> Result<PrCloseResult, Error> {
    let url = format!("{api_base}/repos/{owner}/{repo}/pulls/{number}");
    let closed = github_write_json(
        reqwest::Method::PATCH,
        &url,
        token,
        Some(json!({ "state": "closed" })),
    )
    .await?;
    invalidate_repo_cache(owner, repo);
    Ok(PrCloseResult {
        number,
        state: closed["state"].as_str().unwrap_or("closed").to_string(),
        url: closed["html_url"].as_str().unwrap_or("").to_string(),
    })
}

fn classify_review_file(
    path: &str,
    additions: usize,
    deletions: usize,
) -> (&'static str, &'static str, u8, &'static str) {
    let lower = path.to_ascii_lowercase();
    let is_test = lower.contains("/test")
        || lower.contains(".test.")
        || lower.contains(".spec.")
        || lower.ends_with("_test.rs")
        || lower.starts_with("tests/");
    if is_test {
        return (
            "tests",
            "low",
            4,
            "Confirm test assertions cover failure modes and regressions.",
        );
    }
    let is_doc = lower.ends_with(".md")
        || lower.ends_with(".txt")
        || lower.starts_with("docs/")
        || lower.ends_with(".json")
        || lower.ends_with(".toml")
        || lower.ends_with(".yml")
        || lower.ends_with(".yaml");
    if lower.contains("auth")
        || lower.contains("security")
        || lower.contains("permission")
        || lower.contains("sandbox")
        || lower.contains("credential")
        || lower.contains("secret")
        || lower.contains("crypto")
        || lower.contains(".github/workflows/")
    {
        return (
            "security_auth",
            "high",
            0,
            "Audit boundary checks, secret handling, and privilege isolation carefully.",
        );
    }
    if lower.contains("protocol")
        || lower.contains("schema")
        || lower.contains("migration")
        || lower.contains("sql")
        || lower.contains("api")
        || lower.contains("store")
    {
        return (
            "api_schema",
            "high",
            1,
            "Verify backwards compatibility, wire types, and durable state invariants.",
        );
    }
    if is_doc {
        return (
            "docs_config",
            "low",
            5,
            "Check manifest/config defaults and documentation accuracy.",
        );
    }
    if lower.ends_with(".tsx")
        || lower.ends_with(".jsx")
        || lower.ends_with(".css")
        || lower.contains("ui/")
        || lower.contains("desktop/src/")
    {
        let risk = if additions + deletions >= 150 {
            "medium"
        } else {
            "low"
        };
        return (
            "ui",
            risk,
            3,
            "Check state reactivity, accessibility, and empty/error visual states.",
        );
    }
    let risk = if additions + deletions >= 120 {
        "high"
    } else {
        "medium"
    };
    (
        "core_logic",
        risk,
        2,
        "Trace control flow, error handling, and edge-case behavior.",
    )
}

fn truncate_patch_excerpt(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= MAX_PATCH_EXCERPT_CHARS {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(MAX_PATCH_EXCERPT_CHARS).collect();
    out.push_str("\n…(truncated)");
    out
}

pub async fn fetch_pr_review_guide(
    api_base: &str,
    owner: &str,
    repo: &str,
    number: u64,
    token: Option<&str>,
) -> Result<PrReviewGuide, Error> {
    let pr_url = format!("{api_base}/repos/{owner}/{repo}/pulls/{number}");
    let files_url = format!("{api_base}/repos/{owner}/{repo}/pulls/{number}/files?per_page=100");
    let (pr_res, files_res) = tokio::join!(
        github_get_json(&pr_url, token),
        github_get_json(&files_url, token),
    );
    let (pr_json, _) = pr_res?;
    let (files_json, _) = files_res?;

    let mut ranked: Vec<(u8, usize, PrReviewStep)> = Vec::new();
    let mut total_additions = 0usize;
    let mut total_deletions = 0usize;
    let mut has_security = false;
    let mut has_schema = false;
    let mut has_tests = false;

    if let Some(items) = files_json.as_array() {
        for item in items {
            let path = item["filename"].as_str().unwrap_or("").trim();
            if path.is_empty() {
                continue;
            }
            let status = item["status"].as_str().unwrap_or("modified").to_string();
            let additions = item["additions"].as_u64().unwrap_or(0) as usize;
            let deletions = item["deletions"].as_u64().unwrap_or(0) as usize;
            total_additions += additions;
            total_deletions += deletions;

            let (category, risk, rank, hint) = classify_review_file(path, additions, deletions);
            if category == "security_auth" {
                has_security = true;
            } else if category == "api_schema" {
                has_schema = true;
            } else if category == "tests" {
                has_tests = true;
            }

            let patch_excerpt = item["patch"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(truncate_patch_excerpt);
            ranked.push((
                rank,
                additions + deletions,
                PrReviewStep {
                    order: 0,
                    path: path.to_string(),
                    category: category.to_string(),
                    risk: risk.to_string(),
                    status,
                    additions,
                    deletions,
                    hint: hint.to_string(),
                    patch_excerpt,
                },
            ));
        }
    }

    let total_files = ranked.len();
    ranked.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.path.cmp(&b.2.path))
    });
    ranked.truncate(MAX_REVIEW_GUIDE_STEPS);

    let steps: Vec<PrReviewStep> = ranked
        .into_iter()
        .enumerate()
        .map(|(idx, (_, _, mut step))| {
            step.order = idx + 1;
            step
        })
        .collect();

    let mut risk_flags = Vec::new();
    if has_security {
        risk_flags.push("touches_security_or_ci".to_string());
    }
    if has_schema {
        risk_flags.push("touches_protocol_or_schema".to_string());
    }
    if total_files > 0 && !has_tests {
        risk_flags.push("no_test_files_changed".to_string());
    }
    if total_additions + total_deletions >= 600 {
        risk_flags.push("large_diff".to_string());
    }

    let high_count = steps.iter().filter(|s| s.risk == "high").count();
    let summary = format!(
        "{total_files} file(s), +{total_additions}/-{total_deletions} lines; {high_count} high-priority file(s) ordered first."
    );

    Ok(PrReviewGuide {
        number,
        title: pr_json["title"]
            .as_str()
            .unwrap_or(&format!("PR #{number}"))
            .trim()
            .to_string(),
        url: pr_json["html_url"].as_str().unwrap_or("").to_string(),
        branch: pr_json["head"]["ref"].as_str().unwrap_or("").to_string(),
        base_branch: pr_json["base"]["ref"].as_str().unwrap_or("").to_string(),
        total_files,
        total_additions,
        total_deletions,
        risk_flags,
        summary,
        steps,
    })
}

pub async fn fetch_pr_list(
    api_base: &str,
    owner: &str,
    repo: &str,
    state: &str,
    per_page: usize,
    token: Option<&str>,
) -> Result<Vec<PrSummary>, Error> {
    let url = format!(
        "{api_base}/repos/{owner}/{repo}/pulls?state={state}&sort=updated&direction=desc&per_page={per_page}"
    );
    let (json, _) = github_get_json(&url, token).await?;
    let rows = json
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let number = item["number"].as_u64()?;
                    Some(PrSummary {
                        number,
                        title: item["title"].as_str().unwrap_or("").trim().to_string(),
                        state: item["state"].as_str().unwrap_or("open").to_string(),
                        draft: item["draft"].as_bool().unwrap_or(false),
                        url: item["html_url"].as_str().unwrap_or("").to_string(),
                        head_branch: item["head"]["ref"].as_str().unwrap_or("").to_string(),
                        base_branch: item["base"]["ref"].as_str().unwrap_or("").to_string(),
                        author: item["user"]["login"]
                            .as_str()
                            .unwrap_or("unknown")
                            .to_string(),
                        updated_at: item["updated_at"].as_str().unwrap_or("").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(rows)
}

pub async fn find_branch_pr_number(
    api_base: &str,
    owner: &str,
    repo: &str,
    head_owner: &str,
    branch: &str,
    token: Option<&str>,
) -> Result<Option<u64>, Error> {
    let url = format!(
        "{api_base}/repos/{owner}/{repo}/pulls?state=open&head={head_owner}:{branch}&per_page=1"
    );
    let (json, _) = github_get_json(&url, token).await?;
    Ok(json
        .as_array()
        .and_then(|items| items.first())
        .and_then(|item| item["number"].as_u64()))
}

fn classify_check(status: &str, conclusion: &str) -> &'static str {
    let conc = conclusion.to_ascii_uppercase();
    let st = status.to_ascii_uppercase();
    if matches!(
        conc.as_str(),
        "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE" | "ERROR"
    ) || matches!(st.as_str(), "FAILURE" | "ERROR")
    {
        return "failed";
    }
    if matches!(conc.as_str(), "SUCCESS" | "NEUTRAL" | "SKIPPED") || st == "SUCCESS" {
        return "passed";
    }
    "pending"
}

fn truncate_body(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= MAX_COMMENT_CHARS {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(MAX_COMMENT_CHARS).collect();
    out.push('…');
    out
}

fn is_bot_login(login: &str) -> bool {
    login.to_ascii_lowercase().ends_with("[bot]")
}

pub async fn fetch_pr_detail(
    api_base: &str,
    owner: &str,
    repo: &str,
    number: u64,
    token: Option<&str>,
) -> Result<PrDetail, Error> {
    let pr_url = format!("{api_base}/repos/{owner}/{repo}/pulls/{number}");
    let (pr_json, pr_cached) = github_get_json(&pr_url, token).await?;

    let head_sha = pr_json["head"]["sha"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let checks_url =
        format!("{api_base}/repos/{owner}/{repo}/commits/{head_sha}/check-runs?per_page=100");
    let status_url = format!("{api_base}/repos/{owner}/{repo}/commits/{head_sha}/status");
    let reviews_url = format!("{api_base}/repos/{owner}/{repo}/pulls/{number}/reviews?per_page=50");
    let comments_url =
        format!("{api_base}/repos/{owner}/{repo}/issues/{number}/comments?per_page=30");

    let (checks_res, status_res, reviews_res, comments_res) = tokio::join!(
        async {
            if head_sha.is_empty() {
                Ok((json!({"check_runs": []}), true))
            } else {
                github_get_json(&checks_url, token).await
            }
        },
        async {
            if head_sha.is_empty() {
                Ok((json!({"statuses": []}), true))
            } else {
                github_get_json(&status_url, token).await
            }
        },
        github_get_json(&reviews_url, token),
        github_get_json(&comments_url, token),
    );

    let mut checks: Vec<PrCheck> = Vec::new();
    let mut cached = pr_cached;

    if let Ok((val, c)) = checks_res {
        cached = cached && c;
        if let Some(runs) = val["check_runs"].as_array() {
            for run in runs {
                let name = run["name"].as_str().unwrap_or("").trim();
                if name.is_empty() {
                    continue;
                }
                let status = run["status"].as_str().unwrap_or("").to_string();
                let conclusion = run["conclusion"].as_str().unwrap_or("").to_string();
                let bucket = classify_check(&status, &conclusion).to_string();
                let url = run["details_url"]
                    .as_str()
                    .or_else(|| run["html_url"].as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                checks.push(PrCheck {
                    name: name.to_string(),
                    status,
                    conclusion,
                    bucket,
                    url,
                });
            }
        }
    }

    if let Ok((val, c)) = status_res {
        cached = cached && c;
        if let Some(statuses) = val["statuses"].as_array() {
            for st in statuses {
                let name = st["context"].as_str().unwrap_or("").trim();
                if name.is_empty() || checks.iter().any(|existing| existing.name == name) {
                    continue;
                }
                let state = st["state"].as_str().unwrap_or("").to_string();
                let bucket = classify_check(&state, &state).to_string();
                let url = st["target_url"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                checks.push(PrCheck {
                    name: name.to_string(),
                    status: state.clone(),
                    conclusion: state,
                    bucket,
                    url,
                });
            }
        }
    }

    let mut passed_checks = 0usize;
    let mut pending_checks = 0usize;
    let mut failed_checks = Vec::new();
    for check in &checks {
        match check.bucket.as_str() {
            "failed" => failed_checks.push(check.clone()),
            "passed" => passed_checks += 1,
            _ => pending_checks += 1,
        }
    }

    let mut review_notes: Vec<PrReviewNote> = Vec::new();
    if let Ok((val, c)) = reviews_res {
        cached = cached && c;
        if let Some(items) = val.as_array() {
            for item in items {
                let body = item["body"].as_str().unwrap_or("").trim();
                if body.is_empty() {
                    continue;
                }
                let author = item["user"]["login"].as_str().unwrap_or("reviewer");
                if is_bot_login(author) {
                    continue;
                }
                review_notes.push(PrReviewNote {
                    author: author.to_string(),
                    state: item["state"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    body: truncate_body(body),
                    submitted_at: item["submitted_at"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                });
            }
        }
    }

    if let Ok((val, c)) = comments_res {
        cached = cached && c;
        if let Some(items) = val.as_array() {
            let start = items.len().saturating_sub(6);
            for item in &items[start..] {
                let body = item["body"].as_str().unwrap_or("").trim();
                if body.is_empty() {
                    continue;
                }
                let author = item["user"]["login"].as_str().unwrap_or("reviewer");
                if is_bot_login(author) {
                    continue;
                }
                review_notes.push(PrReviewNote {
                    author: author.to_string(),
                    state: None,
                    body: truncate_body(body),
                    submitted_at: item["created_at"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                });
            }
        }
    }

    if review_notes.len() > 8 {
        let keep_from = review_notes.len() - 8;
        review_notes = review_notes.split_off(keep_from);
    }

    Ok(PrDetail {
        number,
        title: pr_json["title"]
            .as_str()
            .unwrap_or(&format!("PR #{number}"))
            .trim()
            .to_string(),
        state: pr_json["state"].as_str().unwrap_or("open").to_string(),
        draft: pr_json["draft"].as_bool().unwrap_or(false),
        url: pr_json["html_url"].as_str().unwrap_or("").to_string(),
        branch: pr_json["head"]["ref"].as_str().unwrap_or("").to_string(),
        base_branch: pr_json["base"]["ref"].as_str().unwrap_or("").to_string(),
        author: pr_json["user"]["login"]
            .as_str()
            .unwrap_or("unknown")
            .to_string(),
        head_sha,
        passed_checks,
        pending_checks,
        failed_checks,
        checks,
        review_notes,
        authenticated: token.is_some(),
        cached,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    #[test]
    fn parses_ssh_https_and_prefers_upstream_remote() {
        let ssh = parse_remote_url("git@github.com:mttydev/miao.git").unwrap();
        assert_eq!(ssh.provider, "github");
        assert_eq!(ssh.host, "github.com");
        assert_eq!(ssh.owner, "mttydev");
        assert_eq!(ssh.repo, "miao");

        let https = parse_remote_url("https://github.com/mttydev/miao.git").unwrap();
        assert_eq!(https, ssh);

        let gitlab = parse_remote_url("git@gitlab.com:team/service.git").unwrap();
        assert_eq!(gitlab.provider, "gitlab");

        let remotes = vec![
            (
                "origin".to_string(),
                "git@github.com:alice/miao.git".to_string(),
            ),
            (
                "upstream".to_string(),
                "https://github.com/mttydev/miao.git".to_string(),
            ),
        ];
        let (name, selected, fork_owner) = select_preferred_remote(&remotes).unwrap();
        assert_eq!(name, "upstream");
        assert_eq!(selected.owner, "mttydev");
        assert_eq!(fork_owner.as_deref(), Some("alice"));
    }

    #[test]
    fn redacts_tokens_from_errors() {
        let token = "ghp_super_secret_token_12345";
        let sanitized = redact_secret(
            "request failed with ghp_super_secret_token_12345 in header",
            Some(token),
        );
        assert!(!sanitized.contains(token));
        assert!(sanitized.contains("[redacted]"));
    }

    async fn spawn_mock_github() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..20 {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let method = first_line.split_whitespace().next().unwrap_or("GET");
                let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                let (status, body) = if method == "POST" && path == "/repos/mttydev/miao/pulls" {
                    (
                        "201 Created",
                        json!({
                            "number": 77,
                            "title": "feat: add pr writes",
                            "state": "open",
                            "draft": false,
                            "html_url": "https://github.com/mttydev/miao/pull/77",
                            "head": {"ref": "feat/pr-writes"},
                            "base": {"ref": "main"}
                        })
                        .to_string(),
                    )
                } else if method == "POST" && path == "/repos/mttydev/miao/issues/77/comments" {
                    (
                        "201 Created",
                        json!({
                            "id": 9001,
                            "html_url": "https://github.com/mttydev/miao/pull/77#issuecomment-9001"
                        })
                        .to_string(),
                    )
                } else if method == "PUT" && path == "/repos/mttydev/miao/pulls/77/merge" {
                    (
                        "200 OK",
                        json!({
                            "merged": true,
                            "sha": "deadbeef77",
                            "message": "Pull Request successfully merged"
                        })
                        .to_string(),
                    )
                } else if method == "PATCH" && path == "/repos/mttydev/miao/pulls/77" {
                    (
                        "200 OK",
                        json!({
                            "number": 77,
                            "state": "closed",
                            "html_url": "https://github.com/mttydev/miao/pull/77"
                        })
                        .to_string(),
                    )
                } else if path.contains("/pulls/42/files") {
                    (
                        "200 OK",
                        json!([
                            {
                                "filename": "README.md",
                                "status": "modified",
                                "additions": 5,
                                "deletions": 1,
                                "patch": "@@ -1 +1 @@\n-old\n+new"
                            },
                            {
                                "filename": "crates/miao-engine/src/permission_rules.rs",
                                "status": "modified",
                                "additions": 40,
                                "deletions": 10,
                                "patch": "@@ -10,3 +10,5 @@\n+check_boundary();"
                            },
                            {
                                "filename": "crates/miao-engine/src/forge.rs",
                                "status": "modified",
                                "additions": 150,
                                "deletions": 20,
                                "patch": "@@ -1,2 +1,4 @@\n+pub async fn merge_pr() {}"
                            }
                        ])
                        .to_string(),
                    )
                } else if path.contains("/pulls?state=open&sort=updated") {
                    (
                        "200 OK",
                        json!([{
                            "number": 42,
                            "title": "feat: structured forge",
                            "state": "open",
                            "draft": false,
                            "html_url": "https://github.com/mttydev/miao/pull/42",
                            "head": {"ref": "feat/forge", "sha": "abc123"},
                            "base": {"ref": "main"},
                            "user": {"login": "alice"},
                            "updated_at": "2026-12-27T10:00:00Z"
                        }])
                        .to_string(),
                    )
                } else if path.contains("/pulls/42/reviews") {
                    (
                        "200 OK",
                        json!([
                            {"user": {"login": "bob"}, "state": "CHANGES_REQUESTED", "body": "Please add ETag caching", "submitted_at": "2026-12-27T10:01:00Z"},
                            {"user": {"login": "github-actions[bot]"}, "state": "COMMENTED", "body": "bot noise"}
                        ])
                        .to_string(),
                    )
                } else if path.contains("/issues/42/comments") {
                    (
                        "200 OK",
                        json!([
                            {"user": {"login": "carol"}, "body": "Also check rate limits", "created_at": "2026-12-27T10:02:00Z"}
                        ])
                        .to_string(),
                    )
                } else if path.contains("/pulls/42") {
                    (
                        "200 OK",
                        json!({
                            "number": 42,
                            "title": "feat: structured forge",
                            "state": "open",
                            "draft": false,
                            "html_url": "https://github.com/mttydev/miao/pull/42",
                            "head": {"ref": "feat/forge", "sha": "abc123"},
                            "base": {"ref": "main"},
                            "user": {"login": "alice"}
                        })
                        .to_string(),
                    )
                } else if path.contains("/commits/abc123/check-runs") {
                    (
                        "200 OK",
                        json!({
                            "check_runs": [
                                {"name": "ci-gate", "status": "completed", "conclusion": "failure", "details_url": "https://github.com/mttydev/miao/runs/1"},
                                {"name": "typecheck", "status": "completed", "conclusion": "success"},
                                {"name": "macos", "status": "in_progress", "conclusion": null}
                            ]
                        })
                        .to_string(),
                    )
                } else if path.contains("/commits/abc123/status") {
                    ("200 OK", json!({"statuses": []}).to_string())
                } else if path.contains("/pulls/999") {
                    (
                        "401 Unauthorized",
                        json!({"message": "Bad credentials"}).to_string(),
                    )
                } else {
                    ("404 Not Found", json!({"message": "Not Found"}).to_string())
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn fetches_pr_list_detail_checks_reviews_and_handles_auth_errors() {
        let base = spawn_mock_github().await;
        let list = fetch_pr_list(&base, "mttydev", "miao", "open", 10, Some("tok_secret"))
            .await
            .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].number, 42);

        let detail = fetch_pr_detail(&base, "mttydev", "miao", 42, Some("tok_secret"))
            .await
            .unwrap();
        assert_eq!(detail.number, 42);
        assert_eq!(detail.passed_checks, 1);
        assert_eq!(detail.pending_checks, 1);
        assert_eq!(detail.failed_checks.len(), 1);
        assert_eq!(detail.failed_checks[0].name, "ci-gate");
        assert_eq!(detail.review_notes.len(), 2);
        assert!(!detail.cached);

        // Second call within TTL hits in-memory cache immediately.
        let second = fetch_pr_detail(&base, "mttydev", "miao", 42, Some("tok_secret"))
            .await
            .unwrap();
        assert!(second.cached);

        // 401 surfaces clear auth message and never leaks token.
        let err = fetch_pr_detail(&base, "mttydev", "miao", 999, Some("tok_secret"))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("authentication failed"));
        assert!(!err.contains("tok_secret"));
    }

    #[tokio::test]
    async fn supports_pr_writes_and_orders_review_guide_by_risk() {
        let base = spawn_mock_github().await;

        let created = create_pr(
            &base,
            "mttydev",
            "miao",
            "feat: add pr writes",
            "Structured write body",
            "feat/pr-writes",
            "main",
            false,
            "tok_write_secret",
        )
        .await
        .unwrap();
        assert_eq!(created.number, 77);
        assert_eq!(created.head_branch, "feat/pr-writes");

        let commented = comment_pr(
            &base,
            "mttydev",
            "miao",
            77,
            "Looks great!",
            "tok_write_secret",
        )
        .await
        .unwrap();
        assert_eq!(commented.comment_id, 9001);

        let merged = merge_pr(
            &base,
            "mttydev",
            "miao",
            77,
            Some("squash"),
            Some("feat: add pr writes (#77)"),
            false,
            "tok_write_secret",
        )
        .await
        .unwrap();
        assert!(merged.merged);
        assert_eq!(merged.sha.as_deref(), Some("deadbeef77"));

        let closed = close_pr(&base, "mttydev", "miao", 77, "tok_write_secret")
            .await
            .unwrap();
        assert_eq!(closed.state, "closed");

        let bad_method = merge_pr(
            &base,
            "mttydev",
            "miao",
            77,
            Some("fast-forward"),
            None,
            false,
            "tok_write_secret",
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(bad_method.contains("unsupported merge method"));

        let guide = fetch_pr_review_guide(&base, "mttydev", "miao", 42, Some("tok_write_secret"))
            .await
            .unwrap();
        assert_eq!(guide.total_files, 3);
        assert_eq!(guide.steps.len(), 3);
        assert_eq!(
            guide.steps[0].path,
            "crates/miao-engine/src/permission_rules.rs"
        );
        assert_eq!(guide.steps[0].category, "security_auth");
        assert_eq!(guide.steps[0].risk, "high");
        assert_eq!(guide.steps[1].path, "crates/miao-engine/src/forge.rs");
        assert_eq!(guide.steps[2].path, "README.md");
        assert!(guide
            .risk_flags
            .iter()
            .any(|flag| flag == "touches_security_or_ci"));
        assert!(guide
            .risk_flags
            .iter()
            .any(|flag| flag == "no_test_files_changed"));
    }
}
