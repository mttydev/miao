//! `miao-forge`: forge integration for the miao engine (GitHub first).
//!
//! One [`ForgeProvider`] trait and one credential chain (ADR:
//! `specs/adr-forge-credentials.md`) serve every client — desktop, TUI, CLI,
//! mobile — through the engine's host command table. The crate holds tokens
//! only in memory, redacts them from every error, and never answers an
//! unauthenticated call anonymously: no credential resolves to an explicit
//! [`ForgeError::Unauthenticated`].

pub mod credentials;
pub mod error;
pub mod github;
pub mod provider;

pub use credentials::{Account, CredentialSource, Credentials};
pub use error::ForgeError;
pub use github::GitHubProvider;
pub use provider::{
    Check, CheckState, ChecksReport, ForgeProvider, MergeMethod, NewPullRequest, PrReviews,
    PullRequest, PullRequestSummary, RepoInfo, Review, ReviewComment,
};

/// Parse a Git remote URL into `(host, owner, repo)` for the forges this
/// crate serves. Accepts the three shapes a checkout actually carries:
/// `https://host/owner/repo(.git)`, `git@host:owner/repo(.git)` and
/// `ssh://git@host/owner/repo(.git)`. Everything else — local paths, other
/// VCS URLs — answers `None` and the caller reports "not a forge checkout".
pub fn repo_slug_from_remote(url: &str) -> Option<(String, String, String)> {
    let trimmed = url.trim();
    let (host, path) = split_remote(trimmed)?;
    if host.is_empty() {
        return None;
    }
    let mut segments = path.split('/').filter(|s| !s.is_empty());
    let owner = segments.next()?;
    let repo = segments.next()?;
    if owner.is_empty() || repo.is_empty() || segments.next().is_some() {
        return None;
    }
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    if repo.is_empty() {
        return None;
    }
    Some((host, owner.to_owned(), repo.to_owned()))
}

/// Split the transport prefix off a remote URL, leaving host and path.
fn split_remote(trimmed: &str) -> Option<(String, &str)> {
    if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
    {
        let (host, path) = rest.split_once('/')?;
        Some((host.to_owned(), path))
    } else if let Some(rest) = trimmed.strip_prefix("ssh://") {
        let rest = rest.split_once('@').map(|(_, r)| r).unwrap_or(rest);
        let (host, path) = rest.split_once('/')?;
        Some((host.to_owned(), path))
    } else if let Some(rest) = trimmed.strip_prefix("git@") {
        let (host, path) = rest.split_once(':')?;
        Some((host.to_owned(), path.trim_start_matches('/')))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_https_ssh_and_scp_remotes() {
        for url in [
            "https://github.com/mttydev/miao.git",
            "https://github.com/mttydev/miao",
            "git@github.com:mttydev/miao.git",
            "ssh://git@github.com/mttydev/miao.git",
        ] {
            let (host, owner, repo) =
                repo_slug_from_remote(url).unwrap_or_else(|| panic!("failed: {url}"));
            assert_eq!(host, "github.com");
            assert_eq!(owner, "mttydev");
            assert_eq!(repo, "miao");
        }
    }

    #[test]
    fn parses_ghe_hosts() {
        let (host, owner, repo) =
            repo_slug_from_remote("https://ghe.example.com/acme/widgets.git").unwrap();
        assert_eq!(
            (host.as_str(), owner.as_str(), repo.as_str()),
            ("ghe.example.com", "acme", "widgets")
        );
    }

    #[test]
    fn rejects_non_forge_remotes() {
        for url in [
            "/Users/ding/work",
            "file:///tmp/x",
            "git@github.com:only-host",
            "https://github.com/single",
        ] {
            assert!(repo_slug_from_remote(url).is_none(), "should reject: {url}");
        }
    }
}
