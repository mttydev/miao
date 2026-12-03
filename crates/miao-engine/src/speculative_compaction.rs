//! Speculative background compaction off the critical path.
//!
//! Pre-computes a hot-prefix summary in the background once a session nears its
//! compaction threshold at a stable settled turn boundary, keyed by
//! `(session, cut_seq, context_epoch, model)`. On the next compaction gate, an
//! exact key match reuses the ready summary with zero provider latency; any key
//! mismatch invalidates and falls back to synchronous compaction.

use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    pub session: String,
    pub cut_seq: u64,
    pub context_epoch: u64,
    pub model: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TakeOutcome {
    Hit,
    Miss,
    InFlight,
    Invalidated,
}

enum State {
    InFlight {
        cancel: CancellationToken,
        handle: JoinHandle<()>,
    },
    Ready(Result<String, String>),
}

struct Entry {
    key: Key,
    state: State,
}

impl Entry {
    fn abort(&self) {
        if let State::InFlight { cancel, handle } = &self.state {
            cancel.cancel();
            handle.abort();
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct SpeculativeCompaction {
    entries: Arc<Mutex<HashMap<String, Entry>>>,
}

impl SpeculativeCompaction {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Idempotently start at most one background summary per session for `key`.
    /// If an entry with the same `key` is already in-flight or ready, this is a
    /// no-op. If a stale entry exists for another key, it is cancelled first.
    pub(crate) fn maybe_start<F>(&self, key: Key, work: F) -> bool
    where
        F: FnOnce(
                CancellationToken,
            )
                -> std::pin::Pin<Box<dyn Future<Output = Result<String, String>> + Send>>
            + Send
            + 'static,
    {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.get(&key.session) {
            if existing.key == key {
                return false;
            }
            existing.abort();
        }
        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();
        let entries = Arc::clone(&self.entries);
        let task_key = key.clone();
        let handle = tokio::spawn(async move {
            let result = work(task_cancel.clone()).await;
            if task_cancel.is_cancelled() {
                return;
            }
            let mut guard = entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.get_mut(&task_key.session) {
                if entry.key == task_key {
                    entry.state = State::Ready(result);
                }
            }
        });
        guard.insert(
            key.session.clone(),
            Entry {
                key,
                state: State::InFlight { cancel, handle },
            },
        );
        true
    }

    /// Attempt to claim a ready speculative summary matching `key`.
    /// Returns `(Some(result), Hit)` only on an exact ready match; stale entries
    /// are invalidated and aborted immediately.
    pub(crate) fn take(&self, key: &Key) -> (Option<Result<String, String>>, TakeOutcome) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let Some(existing) = guard.get(&key.session) else {
            return (None, TakeOutcome::Miss);
        };
        if existing.key != *key {
            if let Some(stale) = guard.remove(&key.session) {
                stale.abort();
            }
            return (None, TakeOutcome::Invalidated);
        }
        if matches!(existing.state, State::InFlight { .. }) {
            return (None, TakeOutcome::InFlight);
        }
        let Some(entry) = guard.remove(&key.session) else {
            return (None, TakeOutcome::Miss);
        };
        match entry.state {
            State::Ready(result) => (Some(result), TakeOutcome::Hit),
            State::InFlight { .. } => (None, TakeOutcome::InFlight),
        }
    }

    /// Cancel and discard any speculative compaction task for `session`.
    pub(crate) fn cancel_session(&self, session: &str) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.remove(session) {
            entry.abort();
        }
    }

    #[cfg(test)]
    fn active_count(&self) -> usize {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

#[cfg(test)]
mod tests {
    use super::{Key, SpeculativeCompaction, TakeOutcome};

    fn key(session: &str, cut_seq: u64, context_epoch: u64, model: &str) -> Key {
        Key {
            session: session.into(),
            cut_seq,
            context_epoch,
            model: model.into(),
        }
    }

    #[tokio::test]
    async fn ready_speculative_summary_hits_on_exact_key_and_is_consumed_once() {
        let spec = SpeculativeCompaction::new();
        let k = key("s1", 42, 1, "model-a");
        assert!(spec.maybe_start(k.clone(), |_| Box::pin(async { Ok("summary-42".into()) })));
        // Idempotent for identical key.
        assert!(!spec.maybe_start(k.clone(), |_| Box::pin(async { Ok("other".into()) })));
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;

        let (result, outcome) = spec.take(&k);
        assert_eq!(outcome, TakeOutcome::Hit);
        assert_eq!(result, Some(Ok("summary-42".into())));
        assert_eq!(spec.active_count(), 0);

        let (second, outcome) = spec.take(&k);
        assert_eq!(outcome, TakeOutcome::Miss);
        assert!(second.is_none());
    }

    #[tokio::test]
    async fn mismatched_cut_epoch_or_model_invalidates_entry() {
        let spec = SpeculativeCompaction::new();
        let k = key("s1", 10, 1, "model-a");
        spec.maybe_start(k.clone(), |_| Box::pin(async { Ok("summary-10".into()) }));
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;

        let (result, outcome) = spec.take(&key("s1", 12, 1, "model-a"));
        assert_eq!(outcome, TakeOutcome::Invalidated);
        assert!(result.is_none());
        assert_eq!(spec.active_count(), 0);

        spec.maybe_start(k.clone(), |_| Box::pin(async { Ok("summary-10".into()) }));
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let (_, outcome) = spec.take(&key("s1", 10, 2, "model-a"));
        assert_eq!(outcome, TakeOutcome::Invalidated);

        spec.maybe_start(k, |_| Box::pin(async { Ok("summary-10".into()) }));
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let (_, outcome) = spec.take(&key("s1", 10, 1, "model-b"));
        assert_eq!(outcome, TakeOutcome::Invalidated);
    }

    #[tokio::test]
    async fn cancel_session_aborts_inflight_task_and_clears_entry() {
        let spec = SpeculativeCompaction::new();
        let k = key("s1", 5, 1, "model-a");
        spec.maybe_start(k.clone(), |cancel| {
            Box::pin(async move {
                cancel.cancelled().await;
                Err("cancelled".into())
            })
        });
        let (res, outcome) = spec.take(&k);
        assert_eq!(outcome, TakeOutcome::InFlight);
        assert!(res.is_none());

        spec.cancel_session("s1");
        assert_eq!(spec.active_count(), 0);
        let (_, outcome) = spec.take(&k);
        assert_eq!(outcome, TakeOutcome::Miss);
    }
}
