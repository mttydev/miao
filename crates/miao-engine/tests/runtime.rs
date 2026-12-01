use async_trait::async_trait;
use miao_engine::{
    context_trigger::ContextLimits,
    protocol::{Delivery, Input, Message, ModelRequest},
    provider::{Provider, ProviderError, Reply},
    runtime::Runtime,
    store::Store,
    tools::Tools,
};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

struct Scripted {
    calls: mpsc::Sender<Vec<Message>>,
    release: Arc<Notify>,
}

#[async_trait]
impl Provider for Scripted {
    async fn stream(
        &self,
        request: ModelRequest,
        _progress: mpsc::Sender<Value>,
        cancel: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        let history = request.messages;
        self.calls.send(history.clone()).await.unwrap();
        if history.len() == 1 {
            tokio::select! {_=cancel.cancelled()=>return Err(ProviderError::Interrupted),_=self.release.notified()=>{}}
            return Ok(Reply {
                content: json!([{"type":"tool_use","id":"call","name":"read_file","input":{"path":"file"}}]),
                usage: json!({"input_tokens":1}),
                needs_tools: true,
            });
        }
        Ok(Reply {
            content: json!([{"type":"text","text":"done"}]),
            usage: json!({"output_tokens":1}),
            needs_tools: false,
        })
    }
}

fn input(id: &str, mode: Delivery) -> Input {
    Input {
        agent_references: Default::default(),
        command: None,
        session_id: "s".into(),
        input_id: id.into(),
        prompt: id.into(),
        delivery: mode,
    }
}

async fn finished(store: &Store, reason: &str) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if store
                .events("s", 0, 1000)
                .await
                .unwrap()
                .iter()
                .any(|e| e.kind == "run.finished" && e.data["reason"] == reason)
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn steer_promotes_at_tool_boundary_queue_at_idle_and_retry_does_not_run_again() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("file"), "contents").unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let (calls, mut receive) = mpsc::channel(10);
    let release = Arc::new(Notify::new());
    let runtime = Runtime::new(
        store.clone(),
        Arc::new(Scripted {
            calls,
            release: release.clone(),
        }),
        Tools::new(dir.path()).await.unwrap(),
    )
    .await
    .unwrap();
    runtime
        .admit(input("first", Delivery::Steer), true)
        .await
        .unwrap();
    let first = receive.recv().await.unwrap();
    assert_eq!(first.len(), 1);
    runtime
        .admit(input("queued", Delivery::Queue), true)
        .await
        .unwrap();
    runtime
        .admit(input("steer", Delivery::Steer), true)
        .await
        .unwrap();
    release.notify_one();
    let second = receive.recv().await.unwrap();
    assert!(second.iter().any(|m| m.content[0]["text"] == "steer"));
    assert!(!second.iter().any(|m| m.content[0]["text"] == "queued"));
    assert!(second.iter().any(|m| m.content[0]["tool_use_id"] == "call"));
    let third = receive.recv().await.unwrap();
    assert!(third.iter().any(|m| m.content[0]["text"] == "queued"));
    finished(&store, "completed").await;
    assert!(
        runtime
            .admit(input("first", Delivery::Steer), true)
            .await
            .unwrap()
            .duplicate
    );
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), receive.recv())
            .await
            .is_err()
    );
    runtime.shutdown().await;
}

#[tokio::test]
async fn cancellation_is_handled_while_provider_is_waiting_and_does_not_block_other_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let (calls, mut receive) = mpsc::channel(10);
    let runtime = Runtime::new(
        store.clone(),
        Arc::new(Scripted {
            calls,
            release: Arc::new(Notify::new()),
        }),
        Tools::new(dir.path()).await.unwrap(),
    )
    .await
    .unwrap();
    runtime
        .admit(input("first", Delivery::Steer), true)
        .await
        .unwrap();
    receive.recv().await.unwrap();
    runtime
        .admit(
            Input {
                session_id: "other".into(),
                ..input("other-input", Delivery::Steer)
            },
            true,
        )
        .await
        .unwrap();
    receive.recv().await.unwrap();
    let cancelled =
        tokio::time::timeout(std::time::Duration::from_millis(250), runtime.cancel("s"))
            .await
            .unwrap()
            .unwrap();
    assert!(cancelled);
    finished(&store, "interrupted").await;
    assert!(
        store
            .events("s", 0, 1000)
            .await
            .unwrap()
            .iter()
            .any(|e| e.kind == "run.cancel_requested" && e.data["reason"] == "operator"),
        "an operator interrupt records who stopped the run"
    );
    assert!(!store
        .events("other", 0, 100)
        .await
        .unwrap()
        .iter()
        .any(|e| e.kind == "run.finished"));
    assert!(!runtime.cancel("missing").await.unwrap());
    runtime.shutdown().await;
    assert!(store
        .events("other", 0, 100)
        .await
        .unwrap()
        .iter()
        .any(|e| e.kind == "run.finished" && e.data["reason"] == "interrupted"));
}

#[tokio::test]
async fn shutdown_names_itself_as_the_stop_origin() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let (calls, mut receive) = mpsc::channel(10);
    let runtime = Runtime::new(
        store.clone(),
        Arc::new(Scripted {
            calls,
            release: Arc::new(Notify::new()),
        }),
        Tools::new(dir.path()).await.unwrap(),
    )
    .await
    .unwrap();
    runtime
        .admit(input("first", Delivery::Steer), true)
        .await
        .unwrap();
    receive.recv().await.unwrap();
    runtime.shutdown().await;
    let events = store.events("s", 0, 1000).await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.kind == "run.cancel_requested" && e.data["reason"] == "shutdown"),
        "a shutdown stop must not read like an operator's Escape; saw {:?}",
        events
            .iter()
            .map(|e| (e.kind.as_str(), e.data.get("reason").cloned()))
            .collect::<Vec<_>>()
    );
    assert!(events
        .iter()
        .any(|e| e.kind == "run.finished" && e.data["reason"] == "interrupted"));
}

#[tokio::test]
async fn detaching_a_session_records_that_it_was_closed() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let (calls, mut receive) = mpsc::channel(10);
    let runtime = Runtime::new(
        store.clone(),
        Arc::new(Scripted {
            calls,
            release: Arc::new(Notify::new()),
        }),
        Tools::new(dir.path()).await.unwrap(),
    )
    .await
    .unwrap();
    runtime
        .admit(input("first", Delivery::Steer), true)
        .await
        .unwrap();
    receive.recv().await.unwrap();
    assert!(runtime.detach("s").await.unwrap());
    let events = store.events("s", 0, 1000).await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.kind == "run.cancel_requested" && e.data["reason"] == "session_closed"),
        "closing the Session is its own stop origin; saw {:?}",
        events
            .iter()
            .map(|e| (e.kind.as_str(), e.data.get("reason").cloned()))
            .collect::<Vec<_>>()
    );
    runtime.shutdown().await;
}

#[tokio::test]
async fn interrupted_committed_tool_calls_have_unknown_results_without_rerun() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    store.admit(input("first", Delivery::Steer)).await.unwrap();
    store.promote("s", true).await.unwrap();
    store.start_run("s", "run").await.unwrap();
    store
        .assistant_reply(
            "s",
            "run",
            None,
            json!([{"type":"tool_use","id":"call","name":"read_file","input":{"path":"file"}}]),
        )
        .await
        .unwrap();
    store.mark_dispatched("s", "run", "call").await.unwrap();
    let (calls, _receive) = mpsc::channel(10);
    let runtime = Runtime::new(
        store.clone(),
        Arc::new(Scripted {
            calls,
            release: Arc::new(Notify::new()),
        }),
        Tools::new(dir.path()).await.unwrap(),
    )
    .await
    .unwrap();
    let history = store.history("s").await.unwrap();
    assert_eq!(history.last().unwrap().content[0]["tool_use_id"], "call");
    assert_eq!(history.last().unwrap().content[0]["is_error"], true);
    assert!(store
        .tool_result("s", "run", "call", json!({}), false)
        .await
        .is_err());
    assert!(store.recover().await.unwrap().is_empty());
    runtime.shutdown().await;
}

#[tokio::test]
async fn wrong_session_cannot_commit_assistant_dispatch_and_settlement_is_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    store.admit(input("first", Delivery::Steer)).await.unwrap();
    store
        .admit(Input {
            session_id: "other".into(),
            ..input("other", Delivery::Steer)
        })
        .await
        .unwrap();
    store.start_run("s", "run").await.unwrap();
    let tool = json!([{"type":"tool_use","id":"call","name":"read_file","input":{"path":"file"}}]);
    assert!(store
        .assistant_reply("other", "run", None, tool.clone())
        .await
        .is_err());
    assert!(store.history("other").await.unwrap().is_empty());
    store.assistant_reply("s", "run", None, tool).await.unwrap();
    assert!(store
        .tool_result("other", "run", "call", json!({}), false)
        .await
        .is_err());
    store
        .tool_result("s", "run", "call", json!({"text":"contents"}), false)
        .await
        .unwrap();
    assert_eq!(
        store.history("s").await.unwrap().last().unwrap().content[0]["tool_use_id"],
        "call"
    );
    assert!(store
        .tool_result("s", "run", "call", json!({}), false)
        .await
        .is_err());
    assert!(store
        .recover_session(Some("other"))
        .await
        .unwrap()
        .is_empty());
    assert!(!store
        .events("s", 0, 100)
        .await
        .unwrap()
        .iter()
        .any(|e| e.kind == "run.finished"));
}

/// Replies with gate-2-normalized usage far above any sane threshold so the
/// configured limits trip on the first settled turn; summarizer requests are
/// recognized by their system prompt and answered with fixed text.
struct BigUsage;

#[async_trait]
impl Provider for BigUsage {
    async fn stream(
        &self,
        request: ModelRequest,
        _progress: mpsc::Sender<Value>,
        _cancel: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        if request.system.starts_with("Summarize the conversation") {
            return Ok(Reply {
                content: json!([{"type": "text", "text": "the summary"}]),
                usage: json!({}),
                needs_tools: false,
            });
        }
        Ok(Reply {
            content: json!([{"type": "text", "text": "done"}]),
            usage: json!({"inputTokens": 1_000_000, "outputTokens": 1}),
            needs_tools: false,
        })
    }
}

#[tokio::test]
async fn configured_context_limits_compact_at_the_settled_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let runtime = Runtime::new(
        store.clone(),
        Arc::new(BigUsage),
        Tools::new(dir.path()).await.unwrap(),
    )
    .await
    .unwrap();
    runtime
        .set_context_limits(Some(miao_engine::context_trigger::ContextLimits {
            window: 1_000,
            ratio: 0.5,
            headroom: 0,
            per_pass: 10,
            fold_ratio: 0.0,
            prune_chars: None,
            prune_total_chars: None,
            protect_turns: 2,
            prefix_scope: Default::default(),
            retention: None,
            ..ContextLimits::default()
        }))
        .await;
    runtime
        .admit(input("prompt", Delivery::Steer), true)
        .await
        .unwrap();
    finished(&store, "completed").await;
    let events = store.events("s", 0, 1000).await.unwrap();
    assert!(events.iter().any(|event| event.kind == "history.compacted"));
    // Gate-6 progress notices are runtime progress (ephemeral); the durable
    // markers are the store's own pre_compact/post_compact events.
    assert!(events.iter().any(|event| event.kind == "post_compact"));
    let selected = store.selected_history("s").await.unwrap();
    assert_eq!(selected.len(), 1);
    assert!(selected[0].content.to_string().contains("history-summary"));
}
