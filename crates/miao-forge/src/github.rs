//! GitHub REST v3 client: one pooled `reqwest` client per credential, a
//! bounded ETag + short-TTL cache for read calls, and every error message
//! pushed through redaction with the credentials it was built from.

use crate::{
    credentials::Account,
    error::{redact, ForgeError},
    provider::{
        Check, CheckState, ChecksReport, ForgeProvider, MergeMethod, NewPullRequest, PrReviews,
        PullRequest, PullRequestSummary, RepoInfo, Review, ReviewComment,
    },
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

/// Most entries one cache holds; eviction drops the least recently used.
const CACHE_CAPACITY: usize = 256;
/// Most PRs one list call returns; the protocol may ask for fewer.
const MAX_LIST_LIMIT: usize = 100;
/// Connect and total request ceilings, so a wedged host cannot hold a drain.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
struct CacheEntry {
    body: Value,
    etag: Option<String>,
    expires: Instant,
}

/// A GitHub provider bound to one account. The engine owns one provider per
/// account it resolved; every message this provider produces has already been
/// through redaction with the bound token.
pub struct GitHubProvider {
    http: reqwest::Client,
    base: String,
    account: Account,
    secrets: Vec<String>,
    cache: Mutex<HashMap<String, CacheEntry>>,
    lru: Mutex<HashMap<String, Instant>>,
    ttl: Duration,
}

impl GitHubProvider {
    /// Bind to `account`. `base` overrides the API root for tests.
    pub fn new(account: Account, base: Option<String>) -> Result<Self, ForgeError> {
        let secrets = account.secrets();
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .user_agent("miao-forge/0.1")
            .build()
            .map_err(|e| ForgeError::Network(redact(&e.to_string(), &secrets)))?;
        Ok(Self {
            http,
            base: base.unwrap_or_else(|| format!("https://api.{}", account.host)),
            secrets,
            account,
            cache: Mutex::new(HashMap::new()),
            lru: Mutex::new(HashMap::new()),
            ttl: Duration::from_secs(30),
        })
    }

    /// Override the read-cache TTL. Tests use this to exercise the ETag
    /// revalidation path without waiting out the production 30 seconds.
    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    /// The bound account, wire-shaped: source, host and login, no token.
    pub fn account(&self) -> &Account {
        &self.account
    }

    fn sanitize(&self, text: &str) -> String {
        redact(text, &self.secrets)
    }

    /// One GET with cache. A fresh entry answers without a round trip; a stale
    /// but tagged entry revalidates with If-None-Match, and 304 refreshes the
    /// TTL instead of refetching the body.
    async fn get_json(&self, api: &str, path: &str, cacheable: bool) -> Result<Value, ForgeError> {
        let mut cached: Option<CacheEntry> = self.cache.lock().await.get(path).cloned();
        if let Some(entry) = &cached {
            if entry.expires > Instant::now() {
                self.touch(path).await;
                return Ok(entry.body.clone());
            }
        }
        let mut request = self
            .http
            .get(format!("{}{}", self.base, path))
            .bearer_auth(self.account.token())
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(etag) = cached.as_ref().and_then(|entry| entry.etag.clone()) {
            request = request.header("If-None-Match", etag);
        }
        let response = request
            .send()
            .await
            .map_err(|e| ForgeError::Network(self.sanitize(&e.to_string())))?;
        let status = response.status().as_u16();
        if status == 304 {
            let entry = cached.take().ok_or_else(|| ForgeError::BadResponse {
                api: api.to_owned(),
                reason: "304 revalidation without a cached body".to_owned(),
            })?;
            let refreshed = CacheEntry {
                expires: Instant::now() + self.ttl,
                ..entry
            };
            let body = refreshed.body.clone();
            self.cache.lock().await.insert(path.to_owned(), refreshed);
            self.touch(path).await;
            return Ok(body);
        }
        self.check_rate_limit(&response, api).await?;
        let etag = response
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let payload = self.read_body(response).await?;
        if !(200..300).contains(&status) {
            return Err(self.api_error(api, status, &payload));
        }
        if cacheable {
            self.cache.lock().await.insert(
                path.to_owned(),
                CacheEntry {
                    body: payload.clone(),
                    etag,
                    expires: Instant::now() + self.ttl,
                },
            );
            self.touch(path).await;
            self.evict_if_full().await;
        }
        Ok(payload)
    }

    /// One non-idempotent call: no cache, no retries — the caller decides.
    async fn send_json(
        &self,
        api: &str,
        method: reqwest::Method,
        path: &str,
        body: Value,
    ) -> Result<Value, ForgeError> {
        let response = self
            .http
            .request(method, format!("{}{}", self.base, path))
            .bearer_auth(self.account.token())
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .json(&body)
            .send()
            .await
            .map_err(|e| ForgeError::Network(self.sanitize(&e.to_string())))?;
        let status = response.status().as_u16();
        self.check_rate_limit(&response, api).await?;
        let payload = self.read_body(response).await?;
        if !(200..300).contains(&status) {
            return Err(self.api_error(api, status, &payload));
        }
        Ok(payload)
    }

    async fn read_body(&self, response: reqwest::Response) -> Result<Value, ForgeError> {
        let bytes = response
            .bytes()
            .await
            .map_err(|e| ForgeError::Network(self.sanitize(&e.to_string())))?;
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes)
            .map_err(|e| ForgeError::Network(self.sanitize(&e.to_string())))
    }

    fn api_error(&self, api: &str, status: u16, body: &Value) -> ForgeError {
        let message = body
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("no message")
            .to_owned();
        ForgeError::Api {
            api: api.to_owned(),
            status,
            message: self.sanitize(&message),
        }
    }

    /// Surface an exhausted rate limit as its own verdict carrying the reset
    /// the forge names, instead of a generic 403 the caller would retry into.
    async fn check_rate_limit(
        &self,
        response: &reqwest::Response,
        _api: &str,
    ) -> Result<(), ForgeError> {
        let status = response.status().as_u16();
        if status != 403 && status != 429 {
            return Ok(());
        }
        let remaining_zero = response
            .headers()
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v == "0");
        if !remaining_zero {
            return Ok(());
        }
        let now_epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let retry_after_secs = response
            .headers()
            .get("x-ratelimit-reset")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .map(|reset| reset.saturating_sub(now_epoch).max(1))
            .unwrap_or(60);
        Err(ForgeError::RateLimited {
            host: self.account.host.clone(),
            retry_after_secs,
        })
    }

    async fn touch(&self, path: &str) {
        self.lru
            .lock()
            .await
            .insert(path.to_owned(), Instant::now());
    }

    async fn evict_if_full(&self) {
        let victim = {
            let cache = self.cache.lock().await;
            if cache.len() < CACHE_CAPACITY {
                return;
            }
            self.lru
                .lock()
                .await
                .iter()
                .min_by_key(|(_, used)| **used)
                .map(|(key, _)| key.clone())
        };
        if let Some(victim) = victim {
            self.cache.lock().await.remove(&victim);
            self.lru.lock().await.remove(&victim);
        }
    }

    fn summary_from(value: &Value) -> Result<PullRequestSummary, ForgeError> {
        let number = value
            .get("number")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| ForgeError::BadResponse {
                api: "pulls".to_owned(),
                reason: "missing number".to_owned(),
            })?;
        let string_at = |pointer: &str| -> String {
            value
                .pointer(pointer)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned()
        };
        Ok(PullRequestSummary {
            number,
            title: string_at("/title"),
            state: value
                .get("state")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_owned(),
            draft: value
                .get("draft")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            author: string_at("/user/login"),
            head_ref: string_at("/head/ref"),
            base_ref: string_at("/base/ref"),
            url: string_at("/html_url"),
            updated_at: string_at("/updated_at"),
        })
    }

    fn pull_request_from(value: &Value) -> Result<PullRequest, ForgeError> {
        Ok(PullRequest {
            summary: Self::summary_from(value)?,
            body: value
                .get("body")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            mergeable: value.get("mergeable").and_then(|v| v.as_bool()),
            head_sha: value
                .pointer("/head/sha")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned(),
        })
    }

    fn check_run_state(run: &Value) -> CheckState {
        let status = run.get("status").and_then(|v| v.as_str());
        let conclusion = run.get("conclusion").and_then(|v| v.as_str());
        match (status, conclusion) {
            (Some("completed"), Some("success")) => CheckState::Success,
            (Some("completed"), Some("skipped")) => CheckState::Skipped,
            (Some("completed"), Some("neutral")) => CheckState::Neutral,
            (Some("completed"), Some(_)) => CheckState::Failure,
            _ => CheckState::Pending,
        }
    }

    fn status_state(state: &str) -> CheckState {
        match state {
            "success" => CheckState::Success,
            "failure" | "error" => CheckState::Failure,
            "expected" | "pending" => CheckState::Pending,
            _ => CheckState::Neutral,
        }
    }
}

impl std::fmt::Debug for GitHubProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHubProvider")
            .field("host", &self.account.host)
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl ForgeProvider for GitHubProvider {
    async fn repo_info(&self, owner: &str, repo: &str) -> Result<RepoInfo, ForgeError> {
        let value = self
            .get_json("repos", &format!("/repos/{owner}/{repo}"), true)
            .await?;
        let string_at = |key: &str| -> String {
            value
                .get(key)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned()
        };
        Ok(RepoInfo {
            owner: owner.to_owned(),
            name: repo.to_owned(),
            full_name: string_at("full_name"),
            private: value
                .get("private")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            default_branch: value
                .get("default_branch")
                .and_then(|v| v.as_str())
                .unwrap_or("main")
                .to_owned(),
            html_url: string_at("html_url"),
        })
    }

    async fn pull_requests(
        &self,
        owner: &str,
        repo: &str,
        state: &str,
        limit: usize,
    ) -> Result<Vec<PullRequestSummary>, ForgeError> {
        let limit = limit.clamp(1, MAX_LIST_LIMIT);
        let values = self
            .get_json(
                "pulls",
                &format!(
                    "/repos/{owner}/{repo}/pulls?state={state}&per_page={limit}&sort=updated&direction=desc"
                ),
                true,
            )
            .await?;
        let list = values.as_array().cloned().unwrap_or_default();
        let mut all: Vec<PullRequestSummary> = list
            .iter()
            .map(Self::summary_from)
            .collect::<Result<Vec<_>, _>>()?;
        all.truncate(limit);
        Ok(all)
    }

    async fn pull_request(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
    ) -> Result<PullRequest, ForgeError> {
        let value = self
            .get_json(
                "pulls",
                &format!("/repos/{owner}/{repo}/pulls/{number}"),
                true,
            )
            .await?;
        Self::pull_request_from(&value)
    }

    async fn checks(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
    ) -> Result<ChecksReport, ForgeError> {
        let pr = self.pull_request(owner, repo, number).await?;
        let sha = pr.head_sha.clone();
        let check_runs = self
            .get_json(
                "check-runs",
                &format!("/repos/{owner}/{repo}/commits/{sha}/check-runs?per_page=100"),
                true,
            )
            .await?;
        let statuses = self
            .get_json(
                "statuses",
                &format!("/repos/{owner}/{repo}/commits/{sha}/status"),
                true,
            )
            .await?;
        let mut checks: Vec<Check> = check_runs
            .get("check_runs")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|run| Check {
                name: run
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                state: Self::check_run_state(run),
                details_url: run
                    .get("html_url")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
            })
            .collect();
        if let Some(status_list) = statuses.get("statuses").and_then(|v| v.as_array()) {
            for status in status_list {
                checks.push(Check {
                    name: status
                        .get("context")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_owned(),
                    state: status
                        .get("state")
                        .and_then(|v| v.as_str())
                        .map(Self::status_state)
                        .unwrap_or(CheckState::Neutral),
                    details_url: status
                        .get("target_url")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                });
            }
        }
        let total = checks.len();
        let state = if checks.iter().any(|c| c.state == CheckState::Failure) {
            CheckState::Failure
        } else if checks.iter().any(|c| c.state == CheckState::Pending) {
            CheckState::Pending
        } else {
            CheckState::Success
        };
        Ok(ChecksReport {
            head_sha: sha,
            state,
            total,
            checks,
        })
    }

    async fn reviews(&self, owner: &str, repo: &str, number: u64) -> Result<PrReviews, ForgeError> {
        let reviews = self
            .get_json(
                "reviews",
                &format!("/repos/{owner}/{repo}/pulls/{number}/reviews?per_page=100"),
                true,
            )
            .await?;
        let comments = self
            .get_json(
                "review-comments",
                &format!(
                    "/repos/{owner}/{repo}/pulls/{number}/comments?per_page=100&sort=created&direction=asc"
                ),
                true,
            )
            .await?;
        let author = |value: &Value| -> String {
            value
                .pointer("/user/login")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned()
        };
        Ok(PrReviews {
            reviews: reviews
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|value| Review {
                    author: author(value),
                    state: value
                        .get("state")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_owned(),
                    body: value
                        .get("body")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_owned(),
                    submitted_at: value
                        .get("submitted_at")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_owned(),
                })
                .collect(),
            comments: comments
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|value| ReviewComment {
                    author: author(value),
                    body: value
                        .get("body")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_owned(),
                    path: value
                        .get("path")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_owned(),
                    line: value.get("line").and_then(|v| v.as_u64()),
                    html_url: value
                        .get("html_url")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_owned(),
                })
                .collect(),
        })
    }

    async fn create_pull_request(
        &self,
        owner: &str,
        repo: &str,
        input: NewPullRequest,
    ) -> Result<PullRequest, ForgeError> {
        let value = self
            .send_json(
                "create-pull",
                reqwest::Method::POST,
                &format!("/repos/{owner}/{repo}/pulls"),
                json!({
                    "title": input.title,
                    "head": input.head,
                    "base": input.base,
                    "body": input.body,
                }),
            )
            .await?;
        Self::pull_request_from(&value)
    }

    async fn comment(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
        body: &str,
    ) -> Result<u64, ForgeError> {
        let value = self
            .send_json(
                "comment",
                reqwest::Method::POST,
                &format!("/repos/{owner}/{repo}/issues/{number}/comments"),
                json!({ "body": body }),
            )
            .await?;
        value
            .get("id")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| ForgeError::BadResponse {
                api: "comment".to_owned(),
                reason: "missing comment id".to_owned(),
            })
    }

    async fn merge(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
        method: MergeMethod,
    ) -> Result<(), ForgeError> {
        self.send_json(
            "merge",
            reqwest::Method::PUT,
            &format!("/repos/{owner}/{repo}/pulls/{number}/merge"),
            json!({ "merge_method": method }),
        )
        .await?;
        Ok(())
    }

    async fn close(&self, owner: &str, repo: &str, number: u64) -> Result<PullRequest, ForgeError> {
        let value = self
            .send_json(
                "close",
                reqwest::Method::PATCH,
                &format!("/repos/{owner}/{repo}/pulls/{number}"),
                json!({ "state": "closed" }),
            )
            .await?;
        Self::pull_request_from(&value)
    }

    async fn authenticated_login(&self) -> Result<String, ForgeError> {
        let value = self.get_json("user", "/user", true).await?;
        value
            .get("login")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .ok_or_else(|| ForgeError::BadResponse {
                api: "user".to_owned(),
                reason: "missing login".to_owned(),
            })
    }
}
