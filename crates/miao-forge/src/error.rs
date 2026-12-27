//! Errors and the one redaction path every forge failure travels through.
//!
//! Tokens are only ever held in memory by the client that uses them, but an
//! HTTP layer lovelessly echoes request material into error text (`duplicate
//! header`, `invalid token ghp_…`). Every message this crate produces is
//! pushed through [`redact`] with the secrets it was built with, so a leaked
//! credential cannot survive into a log line or an event frame.

/// A failure of one forge API call, already safe to display.
#[derive(Debug, thiserror::Error)]
pub enum ForgeError {
    /// No usable credential resolved for this host. Explicit, never anonymous.
    #[error("not authenticated for {host}: {reason}")]
    Unauthenticated { host: String, reason: String },
    /// The forge answered the call but refused it.
    #[error("{api} failed ({status}): {message}")]
    Api {
        api: String,
        status: u16,
        message: String,
    },
    /// The forge's rate limit is exhausted; the answer names when to retry.
    #[error("rate limited by {host}: retry after {retry_after_secs}s")]
    RateLimited { host: String, retry_after_secs: u64 },
    /// The request never completed a useful HTTP exchange.
    #[error("network: {0}")]
    Network(String),
    /// The forge answered with bytes this crate refuses to interpret.
    #[error("invalid response from {api}: {reason}")]
    BadResponse { api: String, reason: String },
    /// The caller's request was wrong before any network round trip.
    #[error("{0}")]
    Invalid(String),
}

/// Replace every secret with a fixed marker. Order matters for overlapping
/// secrets only in the sense that each pass must complete before the next;
/// a fixed marker cannot itself re-enter a later pass.
pub fn redact(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_owned();
    for secret in secrets {
        if secret.len() >= 8 && out.contains(secret.as_str()) {
            out = out.replace(secret.as_str(), "[redacted]");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_hides_secrets_and_keeps_short_fragments() {
        let secrets = vec!["ghp_AAAABBBBCCCCDDDD".to_owned()];
        assert_eq!(
            redact("token ghp_AAAABBBBCCCCDDDD rejected", &secrets),
            "token [redacted] rejected"
        );
        assert_eq!(redact("short ghp_", &secrets), "short ghp_");
    }
}
