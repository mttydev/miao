//! The Remote Control host sidecar.
//!
//! `miao serve --remote-host` and the TUI both start the same `miao-remote`
//! executable beside the product binary, handing it a loopback engine endpoint,
//! a one-shot runtime identity, the account registration copied by
//! `miao-remote register`, and the engine database path whose published
//! Sessions it may serve. Keeping the lookup here means a packaged install
//! resolves the sidecar the same way from either entry point.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// Locate the `miao-remote` sidecar binary (or dev script via
/// `MIAO_REMOTE_HOST_SCRIPT`).
///
/// The official installer places `miao` inside `~/.miao/bin/.versions/<id>/miao`
/// and symlinks `~/.miao/bin/miao` while placing `miao-remote` directly in
/// `~/.miao/bin/miao-remote`. Checking both the resolved executable directory,
/// the `argv[0]` symlink directory, the `.versions/<id>` ancestor, and
/// `~/.miao/bin` ensures packaged macOS/Linux installs always find the sidecar.
pub fn resolve_sidecar() -> Result<(PathBuf, Vec<String>), String> {
    let name = if cfg!(windows) {
        "miao-remote.exe"
    } else {
        "miao-remote"
    };
    let explicit = std::env::var_os("MIAO_REMOTE_HOST_BIN")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let script = std::env::var_os("MIAO_REMOTE_HOST_SCRIPT")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);

    if let Some(binary) = &explicit {
        if binary.is_file() {
            return Ok((binary.clone(), Vec::new()));
        }
        return Err(format!(
            "Remote Control needs {} (from MIAO_REMOTE_HOST_BIN)",
            binary.display()
        ));
    }

    let candidates = sidecar_candidates(name);
    if let Some(found) = candidates.iter().find(|path| path.is_file()) {
        return Ok((found.clone(), Vec::new()));
    }

    if let Some(script) = script {
        if script.is_file() {
            return Ok((
                PathBuf::from("bun"),
                vec!["run".to_string(), script.display().to_string()],
            ));
        }
        return Err(format!(
            "MIAO_REMOTE_HOST_SCRIPT {} is not a file",
            script.display()
        ));
    }

    if let Some(first) = candidates.first() {
        return Err(format!(
            "Remote Control needs {} beside miao (or set MIAO_REMOTE_HOST_BIN)",
            first.display()
        ));
    }

    Err(
        "cannot locate miao-remote beside miao; build it with `bun script/build-remote.ts` \
             or set MIAO_REMOTE_HOST_BIN"
            .into(),
    )
}

fn sidecar_candidates(name: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut push = |candidate: PathBuf| {
        if !out.contains(&candidate) {
            out.push(candidate);
        }
    };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            push(dir.join(name));
            // Handle `~/.miao/bin/.versions/<build_id>/miao` where `miao-remote`
            // lives two directories up in `~/.miao/bin/`.
            if let Some(versions_dir) = dir.parent() {
                if versions_dir.file_name().and_then(|n| n.to_str()) == Some(".versions") {
                    if let Some(bin_dir) = versions_dir.parent() {
                        push(bin_dir.join(name));
                    }
                }
            }
        }
    }
    if let Some(arg0) = std::env::args_os().next().map(PathBuf::from) {
        if let Some(dir) = arg0.parent() {
            if !dir.as_os_str().is_empty() {
                push(dir.join(name));
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|value| !value.is_empty())
    {
        push(PathBuf::from(home).join(".miao").join("bin").join(name));
    }
    out
}

/// Start the sidecar for one Runtime.
///
/// The engine token travels in the environment, never argv: the process table
/// is readable by other local users on most systems. `log` names the file that
/// receives the sidecar's own output when the caller owns a TUI screen and
/// cannot inherit a console.
pub fn spawn(
    config: &Path,
    storage: &Path,
    engine_url: &str,
    engine_token: &str,
    runtime_id: &str,
    log: Option<&Path>,
) -> Result<Child, String> {
    if !config.is_file() {
        return Err(format!("--remote-host {} is not a file", config.display()));
    }
    let (program, args) = resolve_sidecar()?;
    let mut command = Command::new(program);
    command
        .args(args)
        .env("MIAO_ENGINE_HTTP_URL", engine_url)
        .env("MIAO_ENGINE_HTTP_TOKEN", engine_token)
        .env("MIAO_RUNTIME_ID", runtime_id)
        .env("MIAO_REMOTE_CONTROL_CONFIG", config)
        .env("MIAO_REMOTE_STORAGE", storage)
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    if let Some(path) = log {
        let file = log_file(path)?;
        let errors = file.try_clone().map_err(|error| error.to_string())?;
        command
            .stdout(Stdio::from(file))
            .stderr(Stdio::from(errors));
    }
    command
        .spawn()
        .map_err(|error| format!("start remote host: {error}"))
}

fn log_file(path: &Path) -> Result<std::fs::File, String> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .map_err(|error| format!("open {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_registration_file_is_refused_before_looking_for_the_sidecar() {
        let directory =
            std::env::temp_dir().join(format!("miao-remote-host-{}", std::process::id()));
        let error = spawn(
            &directory.join("missing.json"),
            &directory.join("miao.db"),
            "http://127.0.0.1:1",
            "token",
            "runtime",
            None,
        )
        .expect_err("a missing registration must fail");
        assert!(error.contains("is not a file"), "{error}");
    }
}
