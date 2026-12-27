//! The forge provider surface: typed answers for the data plane the desktop,
//! TUI and CLI all share. One trait, so a second forge (GitLab, Gitea) grows
//! beside GitHub instead of a second protocol.

use crate::error::ForgeError;
use async_trait::async_trait;
use serde::Serialize;

/// Aggregated verdict for one commit's checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Success,
    Failure,
    Pending,
    Skipped,
    Neutral,
}

/// One repo as the forge sees it.
#[derive(Clone, Debug, Serialize)]
pub struct RepoInfo {
    pub owner: String,
    pub name: String,
    pub full_name: String,
    pub private: bool,
    pub default_branch: String,
    pub html_url: String,
}

/// One pull request, list-shaped: enough for a panel row, no body.
#[derive(Clone, Debug, Serialize)]
pub struct PullRequestSummary {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub draft: bool,
    pub author: String,
    pub head_ref: String,
    pub base_ref: String,
    pub url: String,
    pub updated_at: String,
}

/// One pull request, detail-shaped: the summary plus body, mergeability and
/// the head sha checks and reviews hang off.
#[derive(Clone, Debug, Serialize)]
pub struct PullRequest {
    #[serde(flatten)]
    pub summary: PullRequestSummary,
    pub body: Option<String>,
    pub mergeable: Option<bool>,
    pub head_sha: String,
}

/// One check run or status on a PR's head commit.
#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    pub details_url: Option<String>,
}

/// Everything the checks panel needs for one PR, aggregated.
#[derive(Clone, Debug, Serialize)]
pub struct ChecksReport {
    pub head_sha: String,
    pub state: CheckState,
    pub total: usize,
    pub checks: Vec<Check>,
}

/// One top-level review.
#[derive(Clone, Debug, Serialize)]
pub struct Review {
    pub author: String,
    pub state: String,
    pub body: String,
    pub submitted_at: String,
}

/// One review comment pinned to a file line.
#[derive(Clone, Debug, Serialize)]
pub struct ReviewComment {
    pub author: String,
    pub body: String,
    pub path: String,
    pub line: Option<u64>,
    pub html_url: String,
}

/// A new PR's writable fields.
#[derive(Clone, Debug)]
pub struct NewPullRequest {
    pub title: String,
    pub head: String,
    pub base: String,
    pub body: Option<String>,
}

/// How a merge folds the head branch in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    pub fn parse(raw: &str) -> Result<Self, ForgeError> {
        match raw {
            "merge" => Ok(Self::Merge),
            "squash" => Ok(Self::Squash),
            "rebase" => Ok(Self::Rebase),
            other => Err(ForgeError::Invalid(format!(
                "unsupported merge method {other:?}: use merge, squash or rebase"
            ))),
        }
    }
}

/// Reviews for one PR: the top-level reviews plus the line-pinned comments,
/// both read-only and ordered oldest first so a guide can walk them in order.
#[derive(Clone, Debug, Serialize)]
pub struct PrReviews {
    pub reviews: Vec<Review>,
    pub comments: Vec<ReviewComment>,
}

/// One forge host's data-plane surface. All methods take the owner/repo pair
/// explicitly; resolving a Session's origin remote is the caller's job.
#[async_trait]
pub trait ForgeProvider: Send + Sync {
    async fn repo_info(&self, owner: &str, repo: &str) -> Result<RepoInfo, ForgeError>;
    async fn pull_requests(
        &self,
        owner: &str,
        repo: &str,
        state: &str,
        limit: usize,
    ) -> Result<Vec<PullRequestSummary>, ForgeError>;
    async fn pull_request(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
    ) -> Result<PullRequest, ForgeError>;
    async fn checks(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
    ) -> Result<ChecksReport, ForgeError>;
    async fn reviews(&self, owner: &str, repo: &str, number: u64) -> Result<PrReviews, ForgeError>;
    async fn create_pull_request(
        &self,
        owner: &str,
        repo: &str,
        input: NewPullRequest,
    ) -> Result<PullRequest, ForgeError>;
    /// Comment on a PR (the issue-comment endpoint: PR conversations are
    /// issue conversations on GitHub). Returns the created comment id.
    async fn comment(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
        body: &str,
    ) -> Result<u64, ForgeError>;
    /// Merge a PR; a refused merge (dirty, blocked by branch protection) is an
    /// [`ForgeError::Api`] carrying the forge's own reason, not a silent false.
    async fn merge(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
        method: MergeMethod,
    ) -> Result<(), ForgeError>;
    async fn close(&self, owner: &str, repo: &str, number: u64) -> Result<PullRequest, ForgeError>;
    /// The login the current credential belongs to, for account panels.
    async fn authenticated_login(&self) -> Result<String, ForgeError>;
}
