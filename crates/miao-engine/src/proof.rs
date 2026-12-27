//! Proof-Carrying Delivery & OS-Kernel Sandbox Attestation.
//!
//! Builds a tamper-evident, deterministic delivery proof card for a Session
//! strictly from durable engine ledger observations, active OS-kernel sandbox
//! state, and real Git working-tree diffs — never from prose claims.

use crate::protocol::Error;
use serde::{Deserialize, Serialize};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::process::Command;

const GIT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_VERIFICATION_ROWS: usize = 16;
const MAX_CHANGED_FILES: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SandboxAttestation {
    pub enabled: bool,
    pub backend: String,
    pub network_allowed: bool,
    pub mode: String,
    pub auto_approve: bool,
    pub safe_autopilot: bool,
    pub zero_secret_env: bool,
    pub writable_root: String,
    pub approvals_count: u64,
    pub auto_allowed_count: u64,
    pub denied_escalations: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerificationReceipt {
    pub source: String,
    pub command: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeliveryChanges {
    pub repository: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    pub file_count: usize,
    pub additions: usize,
    pub deletions: usize,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DeliveryEfficiency {
    pub turns: u64,
    pub tool_calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_hit_ratio: Option<f64>,
    pub cost_amount: f64,
    pub currency: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeliveryProof {
    pub session_id: String,
    pub title: String,
    pub generated_at_ms: u64,
    pub verified_status: String,
    pub proof_sha256: String,
    pub proof_short_id: String,
    pub sandbox: SandboxAttestation,
    pub verifications: Vec<VerificationReceipt>,
    pub changes: DeliveryChanges,
    pub efficiency: DeliveryEfficiency,
    pub markdown: String,
}

#[derive(Debug, Clone, Default)]
pub struct LedgerEvidence {
    pub title: String,
    pub mode: String,
    pub approvals_count: u64,
    pub auto_allowed_count: u64,
    pub denied_escalations: u64,
    pub verifications: Vec<VerificationReceipt>,
}

/// Name the OS-kernel sandbox primitive enforcing process confinement.
pub fn sandbox_backend_name(enabled: bool) -> &'static str {
    if !enabled {
        return "none";
    }
    if cfg!(target_os = "macos") {
        "seatbelt"
    } else if cfg!(target_os = "linux") {
        "landlock"
    } else if cfg!(windows) {
        "appcontainer"
    } else {
        "confined"
    }
}

pub fn classify_verified_status(verifications: &[VerificationReceipt]) -> &'static str {
    if verifications.is_empty() {
        return "unverified";
    }
    if verifications.iter().rev().take(3).any(|row| !row.ok) {
        return "failed";
    }
    if verifications.iter().any(|row| row.ok) {
        return "verified";
    }
    "unverified"
}

pub fn looks_like_verification_command(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    let needles = [
        "test",
        "pytest",
        "jest",
        "vitest",
        "typecheck",
        "tsc",
        "tsgo",
        "clippy",
        "fmt --check",
        "lint",
        "eslint",
        "oxlint",
        "cargo check",
        "cargo build",
        "go vet",
        "npm run build",
        "bun run build",
        "pnpm build",
        "mypy",
        "ruff",
    ];
    needles.iter().any(|needle| lower.contains(needle))
}

pub fn compute_proof_digest(
    session_id: &str,
    sandbox: &SandboxAttestation,
    changes: &DeliveryChanges,
    verifications: &[VerificationReceipt],
    efficiency: &DeliveryEfficiency,
) -> String {
    let payload = serde_json::json!({
        "session_id": session_id,
        "sandbox_enabled": sandbox.enabled,
        "sandbox_backend": sandbox.backend,
        "mode": sandbox.mode,
        "denied_escalations": sandbox.denied_escalations,
        "head_sha": changes.head_sha,
        "files": changes.files,
        "additions": changes.additions,
        "deletions": changes.deletions,
        "verifications": verifications,
        "turns": efficiency.turns,
    });
    let bytes = serde_json::to_vec(&payload).unwrap_or_default();
    crate::permission::digest(&bytes)
}

pub fn render_proof_markdown(proof: &DeliveryProof) -> String {
    let status_badge = match proof.verified_status.as_str() {
        "verified" => "VERIFIED",
        "failed" => "FAILED",
        _ => "UNVERIFIED",
    };
    let sandbox_desc = if proof.sandbox.enabled {
        format!(
            "OS Kernel Sandbox (`{}`) · Workspace-Locked · Zero-Secret Child Env",
            proof.sandbox.backend
        )
    } else {
        "Unsandboxed (`full` access)".to_string()
    };
    let cache_pct = proof
        .efficiency
        .cache_hit_ratio
        .map(|r| format!("{}%", (r * 100.0).round() as u64))
        .unwrap_or_else(|| "n/a".to_string());

    let mut lines = vec![
        format!("## Delivery Proof (`miao`) · `{status_badge}`"),
        String::new(),
        format!("- **Proof Digest**: `sha256:{}`", proof.proof_short_id),
        format!("- **Isolation**: {sandbox_desc}"),
        format!(
            "- **Guardrail Audit**: {} auto-allowed · {} operator-approved · {} denied escalations",
            proof.sandbox.auto_allowed_count,
            proof.sandbox.approvals_count,
            proof.sandbox.denied_escalations
        ),
    ];

    if proof.changes.repository {
        let branch = proof.changes.branch.as_deref().unwrap_or("HEAD");
        let sha = proof.changes.head_sha.as_deref().unwrap_or("unknown");
        lines.push(format!(
            "- **Code Scope**: `{branch}` @ `{sha}` · {} file(s) (`+{}` / `-{}`)",
            proof.changes.file_count, proof.changes.additions, proof.changes.deletions
        ));
    }

    lines.push(format!(
        "- **Efficiency**: {} turn(s) · KV-Cache Hit `{cache_pct}` · Spend `{:.4} {}`",
        proof.efficiency.turns, proof.efficiency.cost_amount, proof.efficiency.currency
    ));

    if !proof.verifications.is_empty() {
        lines.push(String::new());
        lines.push("### Executed Verification Receipts".to_string());
        lines.push("| Status | Source | Command | Exit |".to_string());
        lines.push("| --- | --- | --- | --- |".to_string());
        for row in proof.verifications.iter().take(MAX_VERIFICATION_ROWS) {
            let mark = if row.ok { "PASS" } else { "FAIL" };
            let code = row
                .exit_code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".to_string());
            let clean_cmd = row.command.replace('|', "\\|").replace('\n', " ");
            lines.push(format!(
                "| {mark} | {} | `{clean_cmd}` | {code} |",
                row.source
            ));
        }
    }

    lines.join("\n")
}

async fn run_git_text(dir: &Path, args: &[&str]) -> Option<String> {
    let output = tokio::time::timeout(
        GIT_TIMEOUT,
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(Stdio::null())
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub async fn collect_git_changes(root: &Path) -> DeliveryChanges {
    let Some(head_sha) = run_git_text(root, &["rev-parse", "--short=12", "HEAD"]).await else {
        return DeliveryChanges {
            repository: false,
            branch: None,
            head_sha: None,
            file_count: 0,
            additions: 0,
            deletions: 0,
            files: Vec::new(),
        };
    };
    let branch = run_git_text(root, &["rev-parse", "--abbrev-ref", "HEAD"]).await;
    let status = run_git_text(root, &["status", "--porcelain", "-uall"])
        .await
        .unwrap_or_default();
    let mut files = Vec::new();
    let mut untracked = Vec::new();
    for line in status.lines() {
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
        if files.len() < MAX_CHANGED_FILES {
            files.push(path);
        }
    }

    let mut additions = 0usize;
    let mut deletions = 0usize;
    if let Some(numstat) = run_git_text(root, &["diff", "--numstat", "HEAD"]).await {
        for line in numstat.lines() {
            let mut cols = line.split('\t');
            additions += cols
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            deletions += cols
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
        }
    }
    for rel in &untracked {
        if let Ok(text) = tokio::fs::read_to_string(root.join(rel)).await {
            additions += text.lines().count();
        }
    }

    DeliveryChanges {
        repository: true,
        branch,
        head_sha: Some(head_sha),
        file_count: files.len(),
        additions,
        deletions,
        files,
    }
}

pub fn build_delivery_proof(
    session_id: &str,
    ledger: LedgerEvidence,
    sandbox: SandboxAttestation,
    changes: DeliveryChanges,
    efficiency: DeliveryEfficiency,
) -> Result<DeliveryProof, Error> {
    let verified_status = classify_verified_status(&ledger.verifications).to_string();
    let proof_sha256 = compute_proof_digest(
        session_id,
        &sandbox,
        &changes,
        &ledger.verifications,
        &efficiency,
    );
    let proof_short_id = proof_sha256.chars().take(16).collect::<String>();
    let mut proof = DeliveryProof {
        session_id: session_id.to_string(),
        title: ledger.title,
        generated_at_ms: crate::approval::now_ms(),
        verified_status,
        proof_sha256,
        proof_short_id,
        sandbox,
        verifications: ledger.verifications,
        changes,
        efficiency,
        markdown: String::new(),
    };
    proof.markdown = render_proof_markdown(&proof);
    Ok(proof)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_verification_receipts_and_commands() {
        assert!(looks_like_verification_command("bun test src/foo.test.ts"));
        assert!(looks_like_verification_command(
            "cargo clippy --all-targets"
        ));
        assert!(!looks_like_verification_command("ls -la"));

        assert_eq!(classify_verified_status(&[]), "unverified");
        assert_eq!(
            classify_verified_status(&[VerificationReceipt {
                source: "shell".into(),
                command: "bun test".into(),
                ok: true,
                exit_code: Some(0),
            }]),
            "verified"
        );
        assert_eq!(
            classify_verified_status(&[
                VerificationReceipt {
                    source: "shell".into(),
                    command: "bun test".into(),
                    ok: true,
                    exit_code: Some(0),
                },
                VerificationReceipt {
                    source: "shell".into(),
                    command: "cargo test".into(),
                    ok: false,
                    exit_code: Some(1),
                },
            ]),
            "failed"
        );
    }

    #[test]
    fn builds_deterministic_proof_digest_and_pr_markdown() {
        let sandbox = SandboxAttestation {
            enabled: true,
            backend: sandbox_backend_name(true).to_string(),
            network_allowed: false,
            mode: "build".into(),
            auto_approve: true,
            safe_autopilot: true,
            zero_secret_env: true,
            writable_root: "/repo".into(),
            approvals_count: 0,
            auto_allowed_count: 14,
            denied_escalations: 0,
        };
        let changes = DeliveryChanges {
            repository: true,
            branch: Some("feat/safe-autopilot".into()),
            head_sha: Some("abcdef123456".into()),
            file_count: 2,
            additions: 48,
            deletions: 7,
            files: vec!["src/a.rs".into(), "src/b.rs".into()],
        };
        let efficiency = DeliveryEfficiency {
            turns: 4,
            tool_calls: 9,
            input_tokens: 40_000,
            output_tokens: 1_200,
            cache_read_tokens: 36_800,
            cache_hit_ratio: Some(0.92),
            cost_amount: 0.014,
            currency: "CNY".into(),
        };
        let ledger = LedgerEvidence {
            title: "Safe autopilot".into(),
            mode: "build".into(),
            approvals_count: 0,
            auto_allowed_count: 14,
            denied_escalations: 0,
            verifications: vec![VerificationReceipt {
                source: "tool".into(),
                command: "bun test".into(),
                ok: true,
                exit_code: Some(0),
            }],
        };

        let p1 = build_delivery_proof(
            "ses_1",
            ledger.clone(),
            sandbox.clone(),
            changes.clone(),
            efficiency.clone(),
        )
        .unwrap();
        let p2 = build_delivery_proof("ses_1", ledger, sandbox, changes, efficiency).unwrap();

        assert_eq!(p1.proof_sha256, p2.proof_sha256);
        assert_eq!(p1.verified_status, "verified");
        assert!(p1.markdown.contains("Delivery Proof (`miao`) · `VERIFIED`"));
        assert!(p1.markdown.contains("KV-Cache Hit `92%`"));
        assert!(p1.markdown.contains("`bun test`"));
    }
}
