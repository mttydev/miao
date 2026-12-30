//! Read-only structured source-control / forge service (Phase 1-B).
//!
//! Resolves GitHub repository metadata from local Git remotes (preferring
//! `upstream` over `origin` for PR targets while retaining fork owner for
//! branch lookups), reuses a pooled `reqwest` client with ETag/short-TTL
//! caching, never leaks tokens into logs or errors, and fetches PR metadata,
//! CI checks, and review feedback in parallel.

use crate::{protocol::Error, store::Store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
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
    /// The risk-ordered walkthrough built from the checks and reviews above.
    #[serde(default)]
    pub guide: Vec<GuideEntry>,
    pub authenticated: bool,
    pub cached: bool,
}

/// One entry of the risk-ordered review guide: the deterministic half of
/// PrReviewGuide. Failures and change requests sort first; pending work and
/// approvals follow. The model-authored prose half lands later — this is the
/// structured spine it walks.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GuideEntry {
    /// What kind of finding: `check` or `review`.
    pub kind: String,
    /// Risk rank: `blocker`, `changes-requested`, `comment`, `pending`, `pass`.
    pub risk: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

fn guide_rank(risk: &str) -> u8 {
    match risk {
        "blocker" => 0,
        "changes-requested" => 1,
        "comment" => 2,
        "pending" => 3,
        _ => 4,
    }
}

fn guide_entry(
    kind: &str,
    risk: &str,
    title: String,
    author: Option<String>,
    url: Option<String>,
) -> GuideEntry {
    GuideEntry {
        kind: kind.to_owned(),
        risk: risk.to_owned(),
        title,
        author,
        url,
    }
}

/// The deterministic half of PrReviewGuide: assemble the structured data into
/// a risk-ordered walkthrough. Review bodies are clipped so a long thread
/// cannot dominate the guide; the full text stays in `review_notes`.
pub fn build_guide(checks: &[PrCheck], review_notes: &[PrReviewNote]) -> Vec<GuideEntry> {
    let mut entries = Vec::new();
    for check in checks {
        let risk = match check.bucket.as_str() {
            "failed" => "blocker",
            "pending" => "pending",
            _ => continue,
        };
        entries.push(guide_entry(
            "check",
            risk,
            format!("{} check: {}", risk, check.name),
            None,
            check.url.clone(),
        ));
    }
    for note in review_notes {
        let risk = match note.state.as_deref() {
            Some("CHANGES_REQUESTED") => "changes-requested",
            Some("APPROVED") => "pass",
            _ => "comment",
        };
        entries.push(guide_entry(
            "review",
            risk,
            format!("{}: {}", note.author, note.body),
            Some(note.author.clone()),
            None,
        ));
    }
    entries.sort_by_key(|entry| guide_rank(&entry.risk));
    entries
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

    /// The forge credentials this engine resolved for the Session's host:
    /// source, login and nothing else. Token material never leaves this
    /// module, so the answer is safe for every client.
    pub async fn repo_accounts(&self, session: &str) -> Result<Value, Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        let host = info.host.as_deref().unwrap_or("github.com");
        let base = github_api_base(host);
        let mut accounts = Vec::new();
        if let Some(token) = forge_env_token(host) {
            let login = forge_login(&base, Some(token)).await;
            accounts.push(json!({ "source": "env", "login": login }));
        }
        if host.eq_ignore_ascii_case("github.com") {
            for row in store_github_accounts(&base).await {
                accounts.push(row);
            }
        }
        if let Some(token) = forge_gh_cli_token(host).await {
            let login = forge_login(&base, Some(token)).await;
            accounts.push(json!({ "source": "gh_cli", "login": login }));
        }
        Ok(json!({
            "host": host,
            "active": accounts.first().and_then(|a| a.get("source")).cloned(),
            "accounts": accounts,
        }))
    }

    /// Open one pull request. Writes never run without a resolved credential:
    /// GitHub rejects them anyway, and an explicit answer beats a doomed
    /// request that reads like a network failure.
    pub async fn pr_create(
        &self,
        session: &str,
        title: &str,
        head: &str,
        base_branch: &str,
        body: Option<&str>,
    ) -> Result<Value, Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        let host = info.host.as_deref().unwrap_or("github.com");
        let owner = info.owner.as_deref().unwrap_or_default();
        let repo = info.repo.as_deref().unwrap_or_default();
        let token = require_write_token(host).await?;
        let base = github_api_base(host);
        let input = NewPr {
            title: title.to_owned(),
            head: head.to_owned(),
            base_branch: base_branch.to_owned(),
            body: body.map(str::to_owned),
        };
        github_create_pull(&base, owner, repo, &input, Some(&token)).await
    }

    /// Comment on one pull request. The caller confirms; this executes.
    pub async fn pr_comment(&self, session: &str, number: u64, body: &str) -> Result<Value, Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        let host = info.host.as_deref().unwrap_or("github.com");
        let owner = info.owner.as_deref().unwrap_or_default();
        let repo = info.repo.as_deref().unwrap_or_default();
        let token = require_write_token(host).await?;
        let base = github_api_base(host);
        github_comment(&base, owner, repo, number, body, Some(&token)).await
    }

    /// Merge one pull request. A refused merge carries the forge's own
    /// reason, so the operator sees "branch protection" instead of "error".
    pub async fn pr_merge(
        &self,
        session: &str,
        number: u64,
        method: Option<&str>,
    ) -> Result<Value, Error> {
        let method = match method.unwrap_or("squash") {
            "merge" => "merge",
            "rebase" => "rebase",
            "squash" => "squash",
            other => {
                return Err(Error::Invalid(format!(
                    "unsupported merge method {other:?}: use merge, squash or rebase"
                )))
            }
        };
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        let host = info.host.as_deref().unwrap_or("github.com");
        let owner = info.owner.as_deref().unwrap_or_default();
        let repo = info.repo.as_deref().unwrap_or_default();
        let token = require_write_token(host).await?;
        let base = github_api_base(host);
        github_merge(&base, owner, repo, number, method, Some(&token)).await
    }

    /// Close one pull request without merging.
    pub async fn pr_close(&self, session: &str, number: u64) -> Result<Value, Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let info = detect_repo(&root).await?;
        let host = info.host.as_deref().unwrap_or("github.com");
        let owner = info.owner.as_deref().unwrap_or_default();
        let repo = info.repo.as_deref().unwrap_or_default();
        let token = require_write_token(host).await?;
        let base = github_api_base(host);
        github_close(&base, owner, repo, number, Some(&token)).await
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

/// Tier 2 of the credential chain (ADR: specs/adr-forge-credentials.md): a
/// key stored in the engine credential store under the `github` integration.
/// Only github.com rows are consulted; GHES tokens have no store naming
/// convention yet and keep flowing through `GH_ENTERPRISE_TOKEN` or `gh`.
/// Answers `(label, token)` so the accounts answer can name the row.
async fn store_github_token_in(db: &Path, host: &str) -> Option<(String, String)> {
    if !host.eq_ignore_ascii_case("github.com") {
        return None;
    }
    let stored = crate::credential::list_database(db).ok()?;
    let row = stored
        .into_iter()
        .find(|m| m.integration == "github" && m.kind == "key" && !m.expired)?;
    let source = crate::credential::Source::Database {
        path: db.to_path_buf(),
        id: row.id.clone(),
        integration: row.integration.clone(),
    };
    let credential = source.load().await.ok()?;
    Some((row.label, credential.secret().to_owned()))
}

/// The store tier alone, for the accounts answer: every live `github` key row
/// with its label and login.
async fn store_github_accounts(base: &str) -> Vec<Value> {
    let Some(db_path) = crate::credential::default_database() else {
        return Vec::new();
    };
    let stored = match crate::credential::list_database(&db_path) {
        Ok(stored) => stored,
        Err(_) => return Vec::new(),
    };
    let mut accounts = Vec::new();
    for row in stored
        .iter()
        .filter(|m| m.integration == "github" && m.kind == "key" && !m.expired)
    {
        let source = crate::credential::Source::Database {
            path: db_path.clone(),
            id: row.id.clone(),
            integration: row.integration.clone(),
        };
        let Ok(credential) = source.load().await else {
            continue;
        };
        let login = forge_login(base, Some(credential.secret().to_owned())).await;
        accounts.push(json!({
            "source": "store",
            "label": row.label,
            "login": login,
        }));
    }
    accounts
}

/// The env tier alone, so `repo_accounts` can name each credential's source.
/// `resolve_github_token` chains the tiers; this answers "what does env hold".
fn forge_env_token(host: &str) -> Option<String> {
    let keys: &[&str] = if host.eq_ignore_ascii_case("github.com") {
        &["GH_TOKEN", "GITHUB_TOKEN"]
    } else {
        &["GH_ENTERPRISE_TOKEN"]
    };
    for key in keys {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// The `gh` CLI tier alone. One bounded probe; a missing or failing `gh` is
/// just an absent tier, not an error.
async fn forge_gh_cli_token(host: &str) -> Option<String> {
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

/// The login a token belongs to, for the accounts answer. The /user lookup
/// rides the shared ETag cache, so repeated account panels cost nothing.
async fn forge_login(base: &str, token: Option<String>) -> Option<String> {
    let url = format!("{base}/user");
    let (value, _) = github_get_json(&url, token.as_deref()).await.ok()?;
    value["login"].as_str().map(str::to_owned)
}

/// Writes need a credential. Reads may serve a public repo anonymously, but a
/// write without a token is refused here with the fix in the message rather
/// than sent to a 401 the UI would read as "GitHub is down".
async fn require_write_token(host: &str) -> Result<String, Error> {
    resolve_github_token(host).await.ok_or_else(|| {
        Error::Invalid(format!(
            "GitHub write requires a credential: set {} or run `gh auth login`",
            if host.eq_ignore_ascii_case("github.com") {
                "GH_TOKEN"
            } else {
                "GH_ENTERPRISE_TOKEN"
            }
        ))
    })
}

/// One non-idempotent forge call: no cache, no retries. Errors follow
/// [`github_get_json`]: the forge's own message, redacted, with a hint that
/// names the fix. A refused merge surfaces "not mergeable", not "HTTP 405".
async fn github_send_json(
    method: &str,
    url: &str,
    token: Option<&str>,
    body: &Value,
) -> Result<Value, Error> {
    let mut req = http_client()
        .request(
            reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|_| Error::Invalid(format!("invalid HTTP method {method:?}")))?,
            url,
        )
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(body);
    if let Some(secret) = token {
        req = req.bearer_auth(secret);
    }
    let resp = req.send().await.map_err(|error| {
        Error::Invalid(redact_secret(
            &format!("GitHub API request failed: {error}"),
            token,
        ))
    })?;
    let status = resp.status();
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
            403 => "GitHub refused the write (permissions, branch protection, or rate limit)",
            404 => "GitHub repository or PR not found",
            405 => "GitHub refused the merge",
            422 => "GitHub rejected the request payload",
            _ => "GitHub API returned an error",
        };
        return Err(Error::Invalid(redact_secret(
            &format!("{hint}: {message}"),
            token,
        )));
    }
    if body_text.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&body_text).map_err(|error| {
        Error::Invalid(redact_secret(
            &format!("GitHub API returned invalid JSON: {error}"),
            token,
        ))
    })
}

/// The writable fields of a new pull request, kept together so the wire call
/// stays under clippy's argument ceiling and callers read like the form.
struct NewPr {
    title: String,
    head: String,
    base_branch: String,
    body: Option<String>,
}

async fn github_create_pull(
    base: &str,
    owner: &str,
    repo: &str,
    input: &NewPr,
    token: Option<&str>,
) -> Result<Value, Error> {
    let url = format!("{base}/repos/{owner}/{repo}/pulls");
    let payload = json!({
        "title": input.title,
        "head": input.head,
        "base": input.base_branch,
        "body": input.body,
    });
    let value = github_send_json("POST", &url, token, &payload).await?;
    Ok(json!({
        "number": value["number"],
        "title": value["title"],
        "state": value["state"],
        "html_url": value["html_url"],
        "head": value["head"]["ref"],
        "base": value["base"]["ref"],
    }))
}

async fn github_comment(
    base: &str,
    owner: &str,
    repo: &str,
    number: u64,
    body: &str,
    token: Option<&str>,
) -> Result<Value, Error> {
    let url = format!("{base}/repos/{owner}/{repo}/issues/{number}/comments");
    let value = github_send_json("POST", &url, token, &json!({ "body": body })).await?;
    Ok(json!({ "id": value["id"], "html_url": value["html_url"] }))
}

async fn github_merge(
    base: &str,
    owner: &str,
    repo: &str,
    number: u64,
    method: &str,
    token: Option<&str>,
) -> Result<Value, Error> {
    let url = format!("{base}/repos/{owner}/{repo}/pulls/{number}/merge");
    let value = github_send_json("PUT", &url, token, &json!({ "merge_method": method })).await?;
    Ok(json!({
        "merged": value["merged"].as_bool().unwrap_or(true),
        "sha": value["sha"],
    }))
}

async fn github_close(
    base: &str,
    owner: &str,
    repo: &str,
    number: u64,
    token: Option<&str>,
) -> Result<Value, Error> {
    let url = format!("{base}/repos/{owner}/{repo}/pulls/{number}");
    let value = github_send_json("PATCH", &url, token, &json!({ "state": "closed" })).await?;
    Ok(json!({
        "number": value["number"],
        "state": value["state"],
        "html_url": value["html_url"],
    }))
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

    let supported = parsed.provider == "github" || parsed.provider == "gitlab";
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

    if host.eq_ignore_ascii_case("github.com") {
        if let Some(db) = crate::credential::default_database() {
            if let Some((_, token)) = store_github_token_in(&db, host).await {
                return Some(token);
            }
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

    let guide = build_guide(&checks, &review_notes);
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
        guide,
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
                let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                let (status, body) = if path.contains("/pulls?state=open&sort=updated") {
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

    /// A mock that answers the four write endpoints and records every
    /// request line, so tests assert on the exact method and path sent.
    async fn spawn_mock_forge_writes() -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen: std::sync::Arc<Mutex<Vec<String>>> = Default::default();
        let seen_for_task = seen.clone();
        tokio::spawn(async move {
            for _ in 0..12 {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("").to_owned();
                let method = first_line
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_owned();
                let path = first_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .to_owned();
                seen_for_task.lock().unwrap().push(first_line);
                let is_merge = path.ends_with("/merge");
                let (status, body) = if path.ends_with("/comments") && method == "POST" {
                    ("201 Created", json!({ "id": 777, "html_url": "https://github.com/mttydev/miao/pull/42#issuecomment-777" }).to_string())
                } else if is_merge {
                    // One scripted refusal, then success; the refusal test
                    // consumes this first. This request is already logged, so
                    // the second merge in the log means the refusal fired.
                    let refused = seen_for_task
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|l| l.starts_with("PUT") && l.contains("/pulls/42/merge"))
                        .count()
                        == 1;
                    if refused {
                        (
                            "405 Method Not Allowed",
                            json!({ "message": "Pull Request is not mergeable" }).to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            json!({ "merged": true, "sha": "deadbeef" }).to_string(),
                        )
                    }
                } else if path.ends_with("/pulls/42") && method == "PATCH" {
                    ("200 OK", json!({ "number": 42, "state": "closed", "html_url": "https://github.com/mttydev/miao/pull/42" }).to_string())
                } else if path.ends_with("/pulls") {
                    (
                        "201 Created",
                        json!({
                            "number": 42, "title": "feat: forge writes", "state": "open",
                            "html_url": "https://github.com/mttydev/miao/pull/42",
                            "head": { "ref": "feat/forge-writes" }, "base": { "ref": "main" }
                        })
                        .to_string(),
                    )
                } else {
                    (
                        "404 Not Found",
                        json!({ "message": "Not Found" }).to_string(),
                    )
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });
        (format!("http://{addr}"), seen)
    }

    #[tokio::test]
    async fn the_store_tier_answers_a_stored_github_key() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("creds.db");
        crate::credential::store_key(&db, "github", "ghs_STOREDTOKEN12", Some("default"))
            .expect("store");
        let found = store_github_token_in(&db, "github.com")
            .await
            .map(|(_, token)| token);
        assert_eq!(found.as_deref(), Some("ghs_STOREDTOKEN12"));
        // GHES hosts have no store naming convention yet: env/gh cover them.
        assert_eq!(store_github_token_in(&db, "ghe.example.com").await, None);
        // Rows of other integrations are not forge credentials.
        crate::credential::store_key(&db, "gitlab", "gl_TOKEN999999", None).expect("store gitlab");
        assert_eq!(
            store_github_token_in(&db, "github.com")
                .await
                .map(|(_, token)| token)
                .as_deref(),
            Some("ghs_STOREDTOKEN12")
        );
    }

    #[test]
    fn the_guide_orders_failures_before_change_requests_before_comments() {
        let checks = vec![
            PrCheck {
                name: "ci".into(),
                status: "c".into(),
                conclusion: "success".into(),
                bucket: "passed".into(),
                url: None,
            },
            PrCheck {
                name: "lint".into(),
                status: "c".into(),
                conclusion: "failure".into(),
                bucket: "failed".into(),
                url: Some("u".into()),
            },
            PrCheck {
                name: "deploy".into(),
                status: "c".into(),
                conclusion: "pending".into(),
                bucket: "pending".into(),
                url: None,
            },
        ];
        let notes = vec![
            PrReviewNote {
                author: "alice".into(),
                state: Some("COMMENTED".into()),
                body: "note".into(),
                submitted_at: None,
            },
            PrReviewNote {
                author: "bob".into(),
                state: Some("CHANGES_REQUESTED".into()),
                body: "please fix".into(),
                submitted_at: None,
            },
        ];
        let guide = build_guide(&checks, &notes);
        let risks: Vec<&str> = guide.iter().map(|e| e.risk.as_str()).collect();
        assert_eq!(
            risks,
            vec!["blocker", "changes-requested", "comment", "pending"],
            "risk order: {guide:?}"
        );
        assert_eq!(guide[0].title, "blocker check: lint");
        assert_eq!(guide[1].author.as_deref(), Some("bob"));
        assert_eq!(guide[3].title, "pending check: deploy");
    }

    #[test]
    fn a_fully_green_pr_builds_an_empty_guide() {
        let checks = vec![PrCheck {
            name: "ci".into(),
            status: "completed".into(),
            conclusion: "success".into(),
            bucket: "passed".into(),
            url: None,
        }];
        let guide = build_guide(&checks, &[]);
        assert!(guide.is_empty());
    }

    #[tokio::test]
    async fn write_paths_hit_the_right_endpoints() {
        let (base, seen) = spawn_mock_forge_writes().await;
        let created = github_create_pull(
            &base,
            "mttydev",
            "miao",
            &NewPr {
                title: "feat: forge writes".to_owned(),
                head: "feat/forge-writes".to_owned(),
                base_branch: "main".to_owned(),
                body: Some("body".to_owned()),
            },
            Some("tok_secret"),
        )
        .await
        .unwrap();
        assert_eq!(created["number"], 42);
        assert_eq!(created["head"], "feat/forge-writes");

        let comment = github_comment(&base, "mttydev", "miao", 42, "hello", Some("tok_secret"))
            .await
            .unwrap();
        assert_eq!(comment["id"], 777);

        // The first merge is scripted as a refusal so the reason surfaces.
        let refused = github_merge(&base, "mttydev", "miao", 42, "squash", Some("tok_secret"))
            .await
            .unwrap_err()
            .to_string();
        assert!(refused.contains("refused the merge"), "{refused}");
        assert!(refused.contains("not mergeable"), "{refused}");
        assert!(!refused.contains("tok_secret"));

        let merged = github_merge(&base, "mttydev", "miao", 42, "squash", Some("tok_secret"))
            .await
            .unwrap();
        assert_eq!(merged["merged"], true);
        assert_eq!(merged["sha"], "deadbeef");

        let closed = github_close(&base, "mttydev", "miao", 42, Some("tok_secret"))
            .await
            .unwrap();
        assert_eq!(closed["state"], "closed");

        let lines = seen.lock().unwrap().clone();
        let expects = [
            ("POST", "/repos/mttydev/miao/pulls"),
            ("POST", "/repos/mttydev/miao/issues/42/comments"),
            ("PUT", "/repos/mttydev/miao/pulls/42/merge"),
            ("PUT", "/repos/mttydev/miao/pulls/42/merge"),
            ("PATCH", "/repos/mttydev/miao/pulls/42"),
        ];
        for (want_method, want_path) in expects {
            assert!(
                lines
                    .iter()
                    .any(|l| l.starts_with(want_method) && l.contains(want_path)),
                "missing {want_method} {want_path} in {lines:?}"
            );
        }
    }
}
