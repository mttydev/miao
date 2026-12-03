use crate::tools::ToolError;
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Selector {
    pub job_id: String,
}
impl Selector {
    pub fn parse(input: Value) -> Result<Self, ToolError> {
        let selector: Self = serde_json::from_value(input).map_err(|_| ToolError::InvalidInput)?;
        if selector.job_id.is_empty()
            || selector.job_id.len() > 64
            || !selector
                .job_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(ToolError::InvalidInput);
        }
        Ok(selector)
    }
}

/// A bounded wait on one Session-owned job. The cap matches the model-facing
/// contract so a tool call cannot block a turn indefinitely.
pub(crate) const MAX_WAIT_MS: u64 = 600_000;

/// Running-only concurrency caps for background jobs and monitors. Completed
/// jobs are removed from the active map and never consume quota.
pub(crate) const MAX_CONCURRENT_GLOBAL: usize = 32;
pub(crate) const MAX_CONCURRENT_PER_SESSION: usize = 16;

pub(crate) fn check_running_quota(
    global_running: usize,
    session_running: usize,
) -> Result<(), String> {
    if session_running >= MAX_CONCURRENT_PER_SESSION {
        return Err(format!(
            "background job quota reached: {session_running}/{MAX_CONCURRENT_PER_SESSION} running jobs in this session (wait for or cancel a running job before starting another)"
        ));
    }
    if global_running >= MAX_CONCURRENT_GLOBAL {
        return Err(format!(
            "background job quota reached: {global_running}/{MAX_CONCURRENT_GLOBAL} running jobs across the engine (wait for or cancel a running job before starting another)"
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Wait {
    pub job_id: String,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

fn default_timeout() -> u64 {
    MAX_WAIT_MS
}

impl Wait {
    pub fn parse(input: Value) -> Result<Self, ToolError> {
        let wait: Self = serde_json::from_value(input).map_err(|_| ToolError::InvalidInput)?;
        Selector::parse(serde_json::json!({"job_id": wait.job_id}))?;
        if wait.timeout_ms > MAX_WAIT_MS {
            return Err(ToolError::InvalidInput);
        }
        Ok(wait)
    }
}

#[cfg(test)]
mod tests {
    use super::{check_running_quota, MAX_CONCURRENT_GLOBAL, MAX_CONCURRENT_PER_SESSION};

    #[test]
    fn running_only_quota_enforces_per_session_and_global_caps() {
        assert!(check_running_quota(0, 0).is_ok());
        assert!(
            check_running_quota(MAX_CONCURRENT_GLOBAL - 1, MAX_CONCURRENT_PER_SESSION - 1).is_ok()
        );
        let session_err =
            check_running_quota(MAX_CONCURRENT_PER_SESSION, MAX_CONCURRENT_PER_SESSION)
                .unwrap_err();
        assert!(session_err.contains("in this session"), "{session_err}");
        let global_err = check_running_quota(MAX_CONCURRENT_GLOBAL, 0).unwrap_err();
        assert!(global_err.contains("across the engine"), "{global_err}");
    }
}
