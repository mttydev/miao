//! Credential resolution for forge API calls (ADR: specs/adr-forge-credentials.md).
//!
//! The priority chain is fixed: `GH_TOKEN`/`GITHUB_TOKEN`, then credential-store
//! accounts supplied by the host, then a read-only `gh auth token` probe whose
//! answer stays in memory. When nothing resolves, callers get an explicit
//! [`ForgeError::Unauthenticated`] and a login nudge — never an anonymous
//! request that can only fail in a misleading way.

use crate::error::ForgeError;
use serde::Serialize;
use std::fmt;
use std::time::Duration;
use tokio::process::Command;

/// Where one resolved credential came from. The wire answers name it so the UI
/// can show which authority a call used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialSource {
    /// `GH_TOKEN` / `GITHUB_TOKEN` in the engine's environment.
    Env,
    /// An account row from the host's credential store.
    Store,
    /// A read-only `gh auth token` probe; the token never touches disk here.
    GhCli,
}

/// One usable credential for one forge host. The token is deliberately not
/// `pub`: every accessor either uses it for a request or redacts it.
#[derive(Clone)]
pub struct Account {
    pub source: CredentialSource,
    pub host: String,
    pub login: Option<String>,
    token: String,
}

impl Account {
    pub fn new(source: CredentialSource, host: impl Into<String>, token: String) -> Self {
        Self {
            source,
            host: host.into(),
            login: None,
            token,
        }
    }

    pub fn with_login(mut self, login: impl Into<String>) -> Self {
        self.login = Some(login.into());
        self
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn secrets(&self) -> Vec<String> {
        vec![self.token.clone()]
    }
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Account")
            .field("source", &self.source)
            .field("host", &self.host)
            .field("login", &self.login)
            .field("token", &"[redacted]")
            .finish()
    }
}

impl Serialize for Account {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            source: CredentialSource,
            host: &'a str,
            login: &'a Option<String>,
        }
        Wire {
            source: self.source,
            host: &self.host,
            login: &self.login,
        }
        .serialize(serializer)
    }
}

/// Every credential the chain resolved, best first. Resolution order is the
/// ADR's: repo > owner > host > active narrowing happens at call time; the
/// chain here is the authority order within one host.
#[derive(Debug, Default)]
pub struct Credentials {
    accounts: Vec<Account>,
}

impl Credentials {
    /// Build from the tiers the host already resolved. The first non-empty
    /// tier wins; later tiers are kept so `repo_accounts` can list them.
    pub fn resolve(
        env_token: Option<String>,
        mut store_accounts: Vec<Account>,
        gh_cli_token: Option<String>,
        host: &str,
    ) -> Self {
        let mut accounts = Vec::new();
        if let Some(token) = env_token {
            accounts.push(Account::new(CredentialSource::Env, host, token));
        }
        accounts.append(&mut store_accounts);
        if let Some(token) = gh_cli_token {
            accounts.push(Account::new(CredentialSource::GhCli, host, token));
        }
        Self { accounts }
    }

    /// Read the environment tiers: `GH_TOKEN`, then `GITHUB_TOKEN`, then the
    /// `gh` CLI probe. `GH_HOST` names the host when set; otherwise GitHub.
    pub async fn from_environment() -> Self {
        let host = std::env::var("GH_HOST").unwrap_or_else(|_| "github.com".to_owned());
        let env_token = std::env::var("GH_TOKEN")
            .or_else(|_| std::env::var("GITHUB_TOKEN"))
            .ok()
            .filter(|t| !t.trim().is_empty());
        // The probe costs a process spawn and up to 3s; skip it when the env
        // tier already resolved.
        let gh_cli_token = if env_token.is_some() {
            None
        } else {
            probe_gh_cli().await
        };
        Self::resolve(env_token, Vec::new(), gh_cli_token, &host)
    }

    /// Attach a credential-store account (tier 2). The host calls this after
    /// its own store lookup; accounts stay ordered behind the env tier.
    pub fn with_store_account(mut self, account: Account) -> Self {
        let insert_at = self
            .accounts
            .iter()
            .position(|a| a.source != CredentialSource::Env)
            .unwrap_or(self.accounts.len());
        self.accounts.insert(insert_at, account);
        self
    }

    /// The credential calls use by default: first resolved for the host.
    pub fn primary(&self, host: &str) -> Option<&Account> {
        self.accounts
            .iter()
            .find(|a| a.host == host)
            .or_else(|| self.accounts.first())
    }

    /// The wire-facing list: sources and logins, no token material.
    pub fn accounts(&self, host: &str) -> Vec<&Account> {
        self.accounts.iter().filter(|a| a.host == host).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.accounts.is_empty()
    }
}

/// One read-only `gh auth token` probe. A missing or failing `gh` is not an
/// error: the chain just reports the tier as absent. Stderr is dropped and the
/// captured stdout never persists anywhere.
async fn probe_gh_cli() -> Option<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(3),
        Command::new("gh").arg("auth").arg("token").output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let token = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

/// The error a call carries when no tier resolved.
pub fn unauthenticated(host: &str) -> ForgeError {
    ForgeError::Unauthenticated {
        host: host.to_owned(),
        reason: "no GH_TOKEN/GITHUB_TOKEN, credential-store account, or gh CLI login".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_tier_outranks_store_and_gh_cli() {
        let creds = Credentials::resolve(
            Some("env-token-AAAABBBB".to_owned()),
            vec![Account::new(
                CredentialSource::Store,
                "github.com",
                "store-token-AAAABBBB".to_owned(),
            )],
            Some("cli-token-AAAABBBB".to_owned()),
            "github.com",
        );
        assert_eq!(
            creds.primary("github.com").unwrap().source,
            CredentialSource::Env
        );
        let sources: Vec<_> = creds
            .accounts("github.com")
            .iter()
            .map(|a| a.source)
            .collect();
        assert_eq!(
            sources,
            vec![
                CredentialSource::Env,
                CredentialSource::Store,
                CredentialSource::GhCli
            ]
        );
    }

    #[test]
    fn store_tier_slots_behind_env() {
        let creds = Credentials::resolve(
            Some("env-token-AAAABBBB".to_owned()),
            Vec::new(),
            None,
            "github.com",
        )
        .with_store_account(Account::new(
            CredentialSource::Store,
            "github.com",
            "store-token-AAAABBBB".to_owned(),
        ));
        let sources: Vec<_> = creds
            .accounts("github.com")
            .iter()
            .map(|a| a.source)
            .collect();
        assert_eq!(
            sources,
            vec![CredentialSource::Env, CredentialSource::Store]
        );
    }

    #[test]
    fn empty_chain_is_explicit() {
        let creds = Credentials::resolve(None, Vec::new(), None, "github.com");
        assert!(creds.is_empty());
        assert!(creds.primary("github.com").is_none());
    }

    #[test]
    fn debug_never_carries_the_token() {
        let account = Account::new(
            CredentialSource::Env,
            "github.com",
            "ghp_AAAABBBBCCCCDDDD".to_owned(),
        );
        let rendered = format!("{account:?}");
        assert!(!rendered.contains("ghp_AAAABBBBCCCCDDDD"));
    }
}
