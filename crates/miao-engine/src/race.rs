//! Speculative Multi-Branch Fork & Shared KV-Cache Race.
//!
//! Launches 2–3 competing branches forked from a single Session's closed
//! conversation prefix (preserving `cache_affinity` so every candidate hits
//! the shared KV-cache prefix on turn 1), each isolated inside its own Git
//! worktree under `.miao-worktrees/`. Compares live diff statistics, token
//! spend, cache hit rate, and optional test/build verification exit codes,
//! then cleanly applies the winning branch's patch onto the parent checkout
//! while garbage-collecting losing worktrees.

use crate::protocol::Error;
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::process::Command;

pub const MIN_CANDIDATES: usize = 2;
pub const MAX_CANDIDATES: usize = 3;
const GIT_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_VERIFY_TIMEOUT_MS: u64 = 60_000;
const MAX_VERIFY_TIMEOUT_MS: u64 = 120_000;
const MAX_VERIFY_OUTPUT_BYTES: usize = 16 * 1024;
const MAX_DIFF_PREVIEW_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaceCandidateSpec {
    pub label: String,
    #[serde(default)]
    pub strategy_hint: Option<String>,
    #[serde(default)]
    pub model: Option<crate::session_model::Binding>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RaceCandidate {
    pub session_id: String,
    pub label: String,
    pub worktree_name: String,
    pub worktree_path: String,
    pub branch: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strategy_hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RaceInfo {
    pub race_id: String,
    pub parent_session_id: String,
    pub base_commit: String,
    pub shared_prefix_messages: usize,
    pub dirty_patch_propagated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verify_command: Option<String>,
    pub candidates: Vec<RaceCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaceCandidateRef {
    pub session_id: String,
    pub worktree_path: String,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaceCandidateStatus {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub worktree_path: String,
    pub state: String,
    pub turns: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_hit_ratio: Option<f64>,
    pub cost_amount: f64,
    pub currency: String,
    pub changed_files: Vec<String>,
    pub additions: usize,
    pub deletions: usize,
    pub diff_preview: String,
    pub last_message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RaceVerifyResult {
    pub worktree_path: String,
    pub command: String,
    pub ok: bool,
    pub exit_code: i32,
    pub duration_ms: u64,
    pub output: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RaceAdoptResult {
    pub parent_session_id: String,
    pub winner_session_id: String,
    pub applied_files: Vec<String>,
    pub cleaned_worktrees: Vec<String>,
    pub archived_sessions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RaceDiscardResult {
    pub cleaned_worktrees: Vec<String>,
    pub archived_sessions: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeDiffSummary {
    pub changed_files: Vec<String>,
    pub additions: usize,
    pub deletions: usize,
    pub diff_preview: String,
}

pub fn build_candidate_prompt(base_prompt: &str, strategy_hint: Option<&str>) -> String {
    let base = base_prompt.trim();
    let Some(hint) = strategy_hint.map(str::trim).filter(|s| !s.is_empty()) else {
        return base.to_string();
    };
    format!("<race-strategy>\n{hint}\n</race-strategy>\n\n{base}")
}

pub fn sanitize_race_slug(raw: &str, fallback: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            slug.push(lower);
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 18 {
            break;
        }
    }
    let cleaned = slug.trim_matches('-').to_string();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

async fn run_git_bytes(
    dir: &Path,
    args: &[&str],
    stdin_data: Option<&[u8]>,
) -> Result<Vec<u8>, Error> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd
        .spawn()
        .map_err(|err| Error::Invalid(format!("git could not run: {err}")))?;
    if let Some(bytes) = stdin_data {
        if let Some(mut stdin) = child.stdin.take() {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.write_all(bytes).await;
        }
    }
    let output = tokio::time::timeout(GIT_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| Error::Invalid("git command timed out".into()))?
        .map_err(|err| Error::Invalid(format!("git failed: {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(Error::Invalid(if stderr.is_empty() {
            format!("git {} failed", args.first().copied().unwrap_or("command"))
        } else {
            stderr
        }));
    }
    Ok(output.stdout)
}

pub async fn git_head_sha(root: &Path) -> Result<String, Error> {
    let out = run_git_bytes(root, &["rev-parse", "--short=12", "HEAD"], None).await?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// Capture tracked working-tree changes relative to HEAD as a binary-safe patch.
pub async fn git_capture_dirty_patch(root: &Path) -> Result<Vec<u8>, Error> {
    run_git_bytes(root, &["diff", "--binary", "HEAD"], None).await
}

/// Capture the complete delta (tracked + untracked files) of a race worktree
/// relative to `HEAD` using `git add -N` on untracked files first so `git diff`
/// produces one clean patch that applies atomically to the parent checkout.
pub async fn git_capture_worktree_patch(worktree: &Path) -> Result<(Vec<u8>, Vec<String>), Error> {
    let status = run_git_bytes(worktree, &["status", "--porcelain", "-uall"], None).await?;
    let status_text = String::from_utf8_lossy(&status);
    let mut files = Vec::new();
    let mut untracked = Vec::new();
    for line in status_text.lines() {
        if line.len() < 4 {
            continue;
        }
        let code = &line[..2];
        let path = line[3..].trim().trim_matches('"').to_string();
        if path.is_empty() {
            continue;
        }
        if code == "??" {
            untracked.push(path.clone());
        }
        files.push(path);
    }
    for path in &untracked {
        let _ = run_git_bytes(worktree, &["add", "-N", "--", path], None).await;
    }
    let patch = run_git_bytes(worktree, &["diff", "--binary", "HEAD"], None).await?;
    Ok((patch, files))
}

pub async fn git_apply_patch(target: &Path, patch: &[u8]) -> Result<(), Error> {
    if patch.is_empty() {
        return Ok(());
    }
    run_git_bytes(target, &["apply", "--check", "--3way"], Some(patch))
        .await
        .map_err(|_| {
            Error::Invalid("winning branch patch conflicts with current working tree".into())
        })?;
    run_git_bytes(target, &["apply", "--3way"], Some(patch)).await?;
    Ok(())
}

pub async fn git_apply_patch_direct(target: &Path, patch: &[u8]) -> Result<(), Error> {
    if patch.is_empty() {
        return Ok(());
    }
    run_git_bytes(target, &["apply", "--check"], Some(patch)).await?;
    run_git_bytes(target, &["apply"], Some(patch)).await?;
    Ok(())
}

pub async fn git_worktree_diff_summary(worktree: &Path) -> WorktreeDiffSummary {
    let mut summary = WorktreeDiffSummary::default();
    let Ok(status) = run_git_bytes(worktree, &["status", "--porcelain", "-uall"], None).await
    else {
        return summary;
    };
    let status_text = String::from_utf8_lossy(&status);
    let mut untracked = Vec::new();
    for line in status_text.lines() {
        if line.len() < 4 {
            continue;
        }
        let code = &line[..2];
        let path = line[3..].trim().trim_matches('"').to_string();
        if path.is_empty() {
            continue;
        }
        if code == "??" {
            untracked.push(path.clone());
        }
        summary.changed_files.push(path);
    }

    if let Ok(numstat) = run_git_bytes(worktree, &["diff", "--numstat", "HEAD"], None).await {
        for line in String::from_utf8_lossy(&numstat).lines() {
            let mut cols = line.split('\t');
            let added = cols
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let removed = cols
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            summary.additions += added;
            summary.deletions += removed;
        }
    }

    for rel in &untracked {
        if let Ok(content) = tokio::fs::read_to_string(worktree.join(rel)).await {
            summary.additions += content.lines().count();
        }
    }

    if let Ok(diff_bytes) = run_git_bytes(worktree, &["diff", "--stat", "HEAD"], None).await {
        let mut preview = String::from_utf8_lossy(&diff_bytes).to_string();
        if !untracked.is_empty() {
            if !preview.is_empty() && !preview.ends_with('\n') {
                preview.push('\n');
            }
            for rel in untracked.iter().take(12) {
                preview.push_str(&format!(" {rel} (new file)\n"));
            }
        }
        if preview.len() > MAX_DIFF_PREVIEW_BYTES {
            preview.truncate(MAX_DIFF_PREVIEW_BYTES);
            preview.push_str("\n…(truncated)");
        }
        summary.diff_preview = preview.trim().to_string();
    }

    summary
}

pub async fn run_verify_in_worktree(
    worktree: &Path,
    command: &str,
    timeout_ms: Option<u64>,
) -> Result<RaceVerifyResult, Error> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Err(Error::Invalid(
            "verification command cannot be empty".into(),
        ));
    }
    if !worktree.is_dir() {
        return Err(Error::Invalid("worktree path does not exist".into()));
    }
    let timeout = Duration::from_millis(
        timeout_ms
            .unwrap_or(DEFAULT_VERIFY_TIMEOUT_MS)
            .clamp(1_000, MAX_VERIFY_TIMEOUT_MS),
    );
    let started = Instant::now();
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", trimmed]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", trimmed]);
        c
    };
    cmd.current_dir(worktree)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let output = tokio::time::timeout(timeout, cmd.output())
        .await
        .map_err(|_| Error::Invalid("verification command timed out".into()))?
        .map_err(|err| Error::Invalid(format!("verification command failed to start: {err}")))?;
    let duration_ms = started.elapsed().as_millis() as u64;
    let exit_code = output.status.code().unwrap_or(1);

    let mut combined = Vec::new();
    combined.extend_from_slice(&output.stdout);
    if !output.stderr.is_empty() {
        if !combined.is_empty() && !combined.ends_with(b"\n") {
            combined.push(b'\n');
        }
        combined.extend_from_slice(&output.stderr);
    }
    let mut text = String::from_utf8_lossy(&combined).to_string();
    if text.len() > MAX_VERIFY_OUTPUT_BYTES {
        let tail_start = text.len() - MAX_VERIFY_OUTPUT_BYTES;
        let boundary = text
            .char_indices()
            .find(|(idx, _)| *idx >= tail_start)
            .map(|(idx, _)| idx)
            .unwrap_or(text.len());
        text = format!("…(truncated)\n{}", &text[boundary..]);
    }

    Ok(RaceVerifyResult {
        worktree_path: worktree.display().to_string(),
        command: trimmed.to_string(),
        ok: output.status.success(),
        exit_code,
        duration_ms,
        output: text.trim().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command as StdCommand;

    fn init_temp_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            let status = StdCommand::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        };
        run(&["init"]);
        run(&["config", "user.email", "race@miao.dev"]);
        run(&["config", "user.name", "Miao Race"]);
        run(&["config", "core.autocrlf", "false"]);
        std::fs::write(dir.path().join("app.txt"), "v1\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-m", "init"]);
        dir
    }

    #[test]
    fn builds_strategy_prompt_and_safe_slugs() {
        assert_eq!(build_candidate_prompt("fix bug", None), "fix bug");
        let hinted = build_candidate_prompt("fix bug", Some("Minimal surgical diff"));
        assert!(hinted.contains("<race-strategy>"));
        assert!(hinted.contains("Minimal surgical diff"));
        assert!(hinted.ends_with("fix bug"));

        assert_eq!(sanitize_race_slug("Branch A: Fast!", "a"), "branch-a-fast");
        assert_eq!(sanitize_race_slug("   !!!  ", "fallback"), "fallback");
    }

    #[tokio::test]
    async fn worktree_diff_verify_and_adopt_round_trip() {
        let repo = init_temp_repo();
        let head = git_head_sha(repo.path()).await.unwrap();
        assert!(!head.is_empty());

        // Create two competing worktrees and verify dirty edits stay isolated.
        let wt_a =
            crate::worktree::create_branch(repo.path(), "race-test-a", "race/test-a").unwrap();
        let wt_b =
            crate::worktree::create_branch(repo.path(), "race-test-b", "race/test-b").unwrap();

        let path_a = Path::new(&wt_a.path);
        let path_b = Path::new(&wt_b.path);
        std::fs::write(path_a.join("app.txt"), "v1\nwinner-change\n").unwrap();
        std::fs::write(path_a.join("added.txt"), "brand new file\n").unwrap();
        std::fs::write(path_b.join("app.txt"), "v1\nloser-change\n").unwrap();

        let diff_a = git_worktree_diff_summary(path_a).await;
        assert_eq!(diff_a.changed_files.len(), 2);
        assert!(diff_a.additions >= 2);
        assert!(diff_a.changed_files.iter().any(|f| f == "added.txt"));

        let res = run_verify_in_worktree(path_a, "echo pass", Some(10_000))
            .await
            .unwrap();
        assert!(res.ok);
        assert_eq!(res.exit_code, 0);
        assert!(res.output.contains("pass"));

        // Adopt winner patch cleanly into parent checkout.
        let (patch, files) = git_capture_worktree_patch(path_a).await.unwrap();
        assert_eq!(files.len(), 2);
        git_apply_patch_direct(repo.path(), &patch).await.unwrap();

        let adopted = std::fs::read_to_string(repo.path().join("app.txt")).unwrap();
        assert!(adopted.contains("winner-change"));
        assert!(!adopted.contains("loser-change"));
        assert_eq!(
            std::fs::read_to_string(repo.path().join("added.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "brand new file\n"
        );

        crate::worktree::remove(repo.path(), "race-test-a").unwrap();
        crate::worktree::remove(repo.path(), "race-test-b").unwrap();
    }
}
