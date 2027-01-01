//! GitLab forge adapter: normalises GitLab merge request API responses into
//! the shared PrSummary/PrDetail shapes. Auth uses PRIVATE-TOKEN (or
//! GITLAB_TOKEN env), and the project is addressed by URL-encoded path.

use crate::forge::{PrCheck, PrDetail, PrReviewNote, PrSummary};
use crate::protocol::Error;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const GITLAB_TIMEOUT: Duration = Duration::from_secs(15);
const CACHE_TTL: Duration = Duration::from_secs(15);
const MAX_CACHE_ENTRIES: usize = 128;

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
            .timeout(GITLAB_TIMEOUT)
            .user_agent("miao-engine/forge-gitlab")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

fn cache_store() -> &'static Mutex<HashMap<String, CacheEntry>> {
    RESPONSE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn api_base(host: &str) -> String {
    if host.eq_ignore_ascii_case("gitlab.com") {
        "https://gitlab.com/api/v4".to_string()
    } else {
        format!("https://{host}/api/v4")
    }
}

pub fn project_path(owner: &str, repo: &str) -> String {
    format!("{}%2F{}", owner, repo)
}

fn headers(token: &str) -> [(&'static str, String); 2] {
    [
        ("PRIVATE-TOKEN", token.to_owned()),
        ("Accept", "application/json".into()),
    ]
}

fn redact(input: &str, token: Option<&str>) -> String {
    let Some(secret) = token.filter(|t| t.len() >= 4) else {
        return input.to_string();
    };
    input.replace(secret, "[redacted]")
}

pub async fn get_json(
    url: &str,
    token: Option<&str>,
) -> Result<(Value, bool), crate::protocol::Error> {
    let cache_key = format!("gitlab:{url}");
    let mut cached_etag: Option<String> = None;
    if let Ok(guard) = cache_store().lock() {
        if let Some(entry) = guard.get(&cache_key) {
            if entry.fetched_at.elapsed() < CACHE_TTL {
                return Ok((entry.body.clone(), true));
            }
            cached_etag = entry.etag.clone();
        }
    }
    let mut req = http_client().get(url);
    if let Some(secret) = token {
        for (name, value) in headers(secret) {
            req = req.header(name, value);
        }
    }
    if let Some(etag) = cached_etag.as_deref() {
        req = req.header("If-None-Match", etag);
    }
    let resp = req.send().await.map_err(|error| {
        Error::Invalid(redact(
            &format!("GitLab API request failed: {error}"),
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
        Error::Invalid(redact(
            &format!("GitLab API body read failed: {error}"),
            token,
        ))
    })?;
    if !status.is_success() {
        let message = serde_json::from_str::<Value>(&body_text)
            .ok()
            .and_then(|v| v["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        let hint = match status.as_u16() {
            401 => "GitLab authentication failed; refresh GITLAB_TOKEN",
            403 => "GitLab API permission denied",
            404 => "GitLab project or merge request not found",
            _ => "GitLab API returned an error",
        };
        return Err(Error::Invalid(redact(&format!("{hint}: {message}"), token)));
    }
    let value: Value = serde_json::from_str(&body_text).map_err(|error| {
        Error::Invalid(redact(
            &format!("GitLab API returned invalid JSON: {error}"),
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

pub async fn resolve_token() -> Option<String> {
    if let Ok(val) = std::env::var("GITLAB_TOKEN") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn mr_summary(item: &Value) -> Option<PrSummary> {
    let iid = item["iid"].as_u64()?;
    let state = match item["state"].as_str() {
        Some("opened") => "open",
        Some("merged") => "merged",
        Some(s) => s,
        None => "unknown",
    };
    Some(PrSummary {
        number: iid,
        title: item["title"].as_str().unwrap_or("").trim().to_string(),
        state: state.to_string(),
        draft: item["draft"].as_bool().unwrap_or(false),
        url: item["web_url"].as_str().unwrap_or("").to_string(),
        head_branch: item["source_branch"].as_str().unwrap_or("").to_string(),
        base_branch: item["target_branch"].as_str().unwrap_or("").to_string(),
        author: item["author"]["username"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        updated_at: item["updated_at"].as_str().unwrap_or("").to_string(),
    })
}

pub async fn fetch_mr_list(
    api_base: &str,
    project: &str,
    state: &str,
    per_page: usize,
    token: Option<&str>,
) -> Result<Vec<PrSummary>, crate::protocol::Error> {
    let gl_state = match state {
        "closed" => "closed",
        _ => "opened",
    };
    let url = format!(
        "{api_base}/projects/{project}/merge_requests?state={gl_state}&sort=updated&direction=desc&per_page={per_page}"
    );
    let (json, _) = get_json(&url, token).await?;
    Ok(json
        .as_array()
        .map(|items| items.iter().filter_map(mr_summary).collect())
        .unwrap_or_default())
}

pub async fn fetch_mr_detail(
    api_base: &str,
    project: &str,
    iid: u64,
    token: Option<&str>,
) -> Result<PrDetail, crate::protocol::Error> {
    let mr_url = format!("{api_base}/projects/{project}/merge_requests/{iid}");
    let (mr, cached) = get_json(&mr_url, token).await?;
    let mr_state = match mr["state"].as_str() {
        Some("opened") => "open",
        Some("merged") => "merged",
        Some(s) => s,
        None => "unknown",
    };
    let mut checks = Vec::new();
    let mut passed = 0usize;
    let mut pending = 0usize;
    let mut failed = Vec::new();
    if let Some(stages) = mr["head_pipeline"]["stages"].as_array() {
        for stage in stages {
            if let Some(jobs) = stage["jobs"].as_array() {
                for job in jobs {
                    let name = job["name"].as_str().unwrap_or("").to_string();
                    let st = job["status"].as_str().unwrap_or("");
                    let (bucket, conclusion) = match st {
                        "success" => ("passed", "success"),
                        "failed" => ("failed", "failure"),
                        _ => ("pending", "pending"),
                    };
                    let check = PrCheck {
                        name: name.clone(),
                        status: st.to_string(),
                        conclusion: conclusion.to_string(),
                        bucket: bucket.to_string(),
                        url: None,
                    };
                    match bucket {
                        "passed" => passed += 1,
                        "failed" => failed.push(check.clone()),
                        _ => pending += 1,
                    }
                    checks.push(check);
                }
            }
        }
    }
    let mut review_notes = Vec::new();
    let notes_url =
        format!("{api_base}/projects/{project}/merge_requests/{iid}/notes?sort=asc&per_page=20");
    if let Ok((notes, _)) = get_json(&notes_url, token).await {
        if let Some(items) = notes.as_array() {
            for item in items {
                if item["system"].as_bool().unwrap_or(false) {
                    continue;
                }
                let body = item["body"].as_str().unwrap_or("").trim();
                if body.is_empty() {
                    continue;
                }
                review_notes.push(PrReviewNote {
                    author: item["author"]["username"]
                        .as_str()
                        .unwrap_or("reviewer")
                        .to_string(),
                    state: None,
                    body: body.chars().take(600).collect(),
                    submitted_at: item["created_at"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                });
            }
        }
    }
    Ok(PrDetail {
        number: mr["iid"].as_u64().unwrap_or(iid),
        title: mr["title"].as_str().unwrap_or("").trim().to_string(),
        state: mr_state.to_string(),
        draft: mr["draft"].as_bool().unwrap_or(false),
        url: mr["web_url"].as_str().unwrap_or("").to_string(),
        branch: mr["source_branch"].as_str().unwrap_or("").to_string(),
        base_branch: mr["target_branch"].as_str().unwrap_or("").to_string(),
        author: mr["author"]["username"].as_str().unwrap_or("").to_string(),
        head_sha: mr["sha"].as_str().unwrap_or("").to_string(),
        passed_checks: passed,
        pending_checks: pending,
        failed_checks: failed,
        checks,
        review_notes,
        guide: Vec::new(),
        authenticated: token.is_some(),
        cached,
    })
}
