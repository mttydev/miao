//! Forge commands for a Session's workspace (Sprint 1: GitHub first).
//!
//! One bridge, one credential chain (ADR: `specs/adr-forge-credentials.md`):
//! every command resolves the Session's workspace, asks `git` for the origin
//! remote, parses it into `(host, owner, repo)` and calls the shared
//! [`miao_forge::GitHubProvider`]. The provider is process-global so its
//! connection pool and cache survive across calls; its token never leaves
//! this module's memory, and every failure text has already been redacted.

use crate::protocol::Error;
use miao_forge::{Credentials, ForgeError, ForgeProvider, GitHubProvider, MergeMethod, NewPullRequest};
use serde_json::{json, Value};
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::process::Command;
use tokio::sync::OnceCell;

/// `git remote get-url` is local and cheap; a wedged filesystem or hook must
/// not hold the drain forever.
const GIT_TIMEOUT: Duration = Duration::from_secs(10);

static FORGE: OnceCell<Arc<GitHubProvider>> = OnceCell::const_new();

async fn shared_provider() -> Result<&'static Arc<GitHubProvider>, Error> {
    FORGE
        .get_or_try_init(|| async {
            let credentials = Credentials::from_environment().await;
            let host = "github.com";
            let account = credentials
                .primary(host)
                .cloned()
                .ok_or_else(|| miao_forge::credentials::unauthenticated(host))?;
            GitHubProvider::new(account, None).map(Arc::new)
        })
        .await
        .map_err(forge_error)
}

impl crate::store::Store {
    /// The forge repository behind the Session's origin remote.
    pub async fn forge_repo_info(&self, session: &str) -> Result<Value, Error> {
        let (host, owner, repo) = self.forge_origin(session).await?;
        let _ = host;
        let provider = shared_provider().await?;
        let info = provider.repo_info(&owner, &repo).await.map_err(forge_error)?;
        serde_json::to_value(info).map_err(|e| Error::Invalid(e.to_string()))
    }

    /// Every credential the chain resolved, wire-shaped, no token material.
    pub async fn forge_accounts(&self, session: &str) -> Result<Value, Error> {
        let (host, _owner, _repo) = self.forge_origin(session).await?;
        let credentials = Credentials::from_environment().await;
        let accounts: Vec<&miao_forge::Account> = credentials.accounts(&host);
        let active = credentials.primary(&host).map(|account| account.source);
        Ok(json!({
            "host": host,
            "active": active,
            "accounts": accounts,
        }))
    }

    pub async fn forge_pr_list(&self, session: &str, state: &str, limit: usize) -> Result<Value, Error> {
        let (_host, owner, repo) = self.forge_origin(session).await?;
        let provider = shared_provider().await?;
        let list = provider
            .pull_requests(&owner, &repo, state, limit)
            .await
            .map_err(forge_error)?;
        serde_json::to_value(list).map_err(|e| Error::Invalid(e.to_string()))
    }

    pub async fn forge_pr_detail(&self, session: &str, number: u64) -> Result<Value, Error> {
        let (_host, owner, repo) = self.forge_origin(session).await?;
        let provider = shared_provider().await?;
        let pr = provider.pull_request(&owner, &repo, number).await.map_err(forge_error)?;
        serde_json::to_value(pr).map_err(|e| Error::Invalid(e.to_string()))
    }

    pub async fn forge_pr_checks(&self, session: &str, number: u64) -> Result<Value, Error> {
        let (_host, owner, repo) = self.forge_origin(session).await?;
        let provider = shared_provider().await?;
        let report = provider.checks(&owner, &repo, number).await.map_err(forge_error)?;
        serde_json::to_value(report).map_err(|e| Error::Invalid(e.to_string()))
    }

    pub async fn forge_pr_reviews(&self, session: &str, number: u64) -> Result<Value, Error> {
        let (_host, owner, repo) = self.forge_origin(session).await?;
        let provider = shared_provider().await?;
        let reviews = provider.reviews(&owner, &repo, number).await.map_err(forge_error)?;
        serde_json::to_value(reviews).map_err(|e| Error::Invalid(e.to_string()))
    }

    pub async fn forge_pr_create(
        &self,
        session: &str,
        title: &str,
        head: &str,
        base: &str,
        body: Option<&str>,
    ) -> Result<Value, Error> {
        let (_host, owner, repo) = self.forge_origin(session).await?;
        let provider = shared_provider().await?;
        let pr = provider
            .create_pull_request(
                &owner,
                &repo,
                NewPullRequest {
                    title: title.to_owned(),
                    head: head.to_owned(),
                    base: base.to_owned(),
                    body: body.map(str::to_owned),
                },
            )
            .await
            .map_err(forge_error)?;
        serde_json::to_value(pr).map_err(|e| Error::Invalid(e.to_string()))
    }

    pub async fn forge_pr_comment(&self, session: &str, number: u64, body: &str) -> Result<Value, Error> {
        let (_host, owner, repo) = self.forge_origin(session).await?;
        let provider = shared_provider().await?;
        let id = provider
            .comment(&owner, &repo, number, body)
            .await
            .map_err(forge_error)?;
        Ok(json!({ "id": id }))
    }

    pub async fn forge_pr_merge(&self, session: &str, number: u64, method: &str) -> Result<Value, Error> {
        let method = MergeMethod::parse(method).map_err(forge_error)?;
        let (_host, owner, repo) = self.forge_origin(session).await?;
        let provider = shared_provider().await?;
        provider.merge(&owner, &repo, number, method).await.map_err(forge_error)?;
        Ok(json!({ "merged": true }))
    }

    pub async fn forge_pr_close(&self, session: &str, number: u64) -> Result<Value, Error> {
        let (_host, owner, repo) = self.forge_origin(session).await?;
        let provider = shared_provider().await?;
        let pr = provider.close(&owner, &repo, number).await.map_err(forge_error)?;
        serde_json::to_value(pr).map_err(|e| Error::Invalid(e.to_string()))
    }
}

impl crate::store::Store {
    /// The Session's workspace root, then the origin remote parsed into a
    /// forge slug. A workspace without an origin remote is a caller-visible
    /// answer ("not a forge checkout"), never a guessed repository.
    async fn forge_origin(&self, session: &str) -> Result<(String, String, String), Error> {
        let Some(root) = self.location(session).await? else {
            return Err(Error::Invalid("Session does not exist".into()));
        };
        let remote = origin_remote(&root).await?;
        miao_forge::repo_slug_from_remote(&remote).ok_or_else(|| {
            Error::Invalid(format!(
                "origin remote is not a forge checkout: {remote}"
            ))
        })
    }
}

async fn origin_remote(root: &str) -> Result<String, Error> {
    let output = tokio::time::timeout(
        GIT_TIMEOUT,
        Command::new("git")
            .args(["-C", root, "remote", "get-url", "origin"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output(),
    )
    .await
    .map_err(|_| Error::Provider("git remote get-url timed out".into()))?
    .map_err(|e| Error::Provider(format!("git remote get-url failed: {e}")))?;
    if !output.status.success() {
        return Err(Error::Invalid(
            "the workspace has no origin remote; forge commands need one".into(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// One mapping: the caller's invalid input stays invalid, everything from the
/// forge side of the wire is provider availability, already redacted by
/// [`miao_forge`].
fn forge_error(error: ForgeError) -> Error {
    match error {
        ForgeError::Invalid(message) => Error::Invalid(message),
        other => Error::Provider(other.to_string()),
    }
}
