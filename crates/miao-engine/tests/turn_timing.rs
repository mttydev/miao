//! The settle row carries how long a step took, not when it happened: the
//! status dialog renders the value as seconds, so an epoch stamp reads as
//! hundreds of thousands of seconds.

use async_trait::async_trait;
use miao_engine::{
    protocol::{Delivery, Input, ModelRequest},
    provider::{Provider, ProviderError, Reply},
    runtime::Runtime,
    store::Store,
    tools::Tools,
};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

struct Instant;

#[async_trait]
impl Provider for Instant {
    async fn stream(
        &self,
        _: ModelRequest,
        _: mpsc::Sender<Value>,
        _: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        Ok(Reply {
            content: json!([{"type":"text","text":"done"}]),
            usage: json!({}),
            needs_tools: false,
        })
    }
}

#[tokio::test]
async fn a_settled_step_reports_a_duration_not_an_epoch_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let runtime = Runtime::new(
        store.clone(),
        Arc::new(Instant),
        Tools::new(dir.path()).await.unwrap(),
    )
    .await
    .unwrap();
    runtime
        .admit(
            Input {
                agent_references: Default::default(),
                command: None,
                session_id: "s".into(),
                input_id: "one".into(),
                prompt: "go".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if store
                .events("s", 0, 500)
                .await
                .unwrap()
                .iter()
                .any(|event| event.kind == "run.finished")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the turn settled");
    let report = store.usage_report("s").await.unwrap();
    let detail = report["providerDetail"]
        .as_array()
        .expect("provider detail");
    let turn_ms = detail
        .last()
        .and_then(|row| row["turnMs"].as_u64())
        .expect("a settled turn carries its duration");
    assert!(
        turn_ms < 60_000,
        "a duration, not a wall-clock stamp: {turn_ms}"
    );
    runtime.shutdown().await;
}

/// Answers the first request with a tool call and the second with text, so the
/// step that dispatched tools has a tool time to report.
struct OneTool;

#[async_trait]
impl Provider for OneTool {
    async fn stream(
        &self,
        request: ModelRequest,
        _: mpsc::Sender<Value>,
        _: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        let has_result = request.messages.iter().any(|message| {
            message
                .content
                .as_array()
                .is_some_and(|parts| parts.iter().any(|part| part["type"] == "tool_result"))
        });
        if has_result {
            return Ok(Reply {
                content: json!([{"type":"text","text":"done"}]),
                usage: json!({}),
                needs_tools: false,
            });
        }
        Ok(Reply {
            content: json!([{"type":"tool_use","id":"r1","name":"read_file","input":{"path":"file"}}]),
            usage: json!({}),
            needs_tools: true,
        })
    }
}

#[tokio::test]
async fn a_step_that_dispatched_tools_reports_their_time() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("file"), "contents").unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let runtime = Runtime::new(
        store.clone(),
        Arc::new(OneTool),
        Tools::new(dir.path()).await.unwrap(),
    )
    .await
    .unwrap();
    runtime
        .admit(
            Input {
                agent_references: Default::default(),
                command: None,
                session_id: "s".into(),
                input_id: "one".into(),
                prompt: "go".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if store
                .events("s", 0, 500)
                .await
                .unwrap()
                .iter()
                .any(|event| event.kind == "run.finished")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the turn settled");
    let report = store.usage_report("s").await.unwrap();
    let row = report["providerDetail"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["step"] == json!(0))
        .expect("the tool-calling step");
    let tool_ms = row["toolMs"]
        .as_u64()
        .expect("a step that dispatched tools reports their time");
    assert!(tool_ms < 60_000, "a duration: {tool_ms}");
    assert!(
        row["assemblyMs"].as_u64().is_some_and(|v| v < 60_000),
        "expected assemblyMs on step row: {row}"
    );
    assert!(
        row["approvalMs"].as_u64().is_some_and(|v| v < 60_000),
        "expected approvalMs on step row: {row}"
    );
    assert!(
        row["hookMs"].as_u64().is_some_and(|v| v < 60_000),
        "expected hookMs on step row: {row}"
    );
    assert!(
        row["compactMs"].as_u64().is_some_and(|v| v < 60_000),
        "expected compactMs on step row: {row}"
    );
    let breakdown = &report["timingBreakdown"];
    assert!(breakdown["assemblyMs"].as_u64().is_some(), "{breakdown}");
    assert!(breakdown["turnMs"].as_u64().is_some(), "{breakdown}");
    assert!(breakdown["toolMs"].as_u64().is_some(), "{breakdown}");
    assert!(breakdown["approvalMs"].as_u64().is_some(), "{breakdown}");
    assert!(breakdown["hookMs"].as_u64().is_some(), "{breakdown}");
    assert!(breakdown["compactMs"].as_u64().is_some(), "{breakdown}");
    runtime.shutdown().await;
}

/// Emits a text delta before finishing so TTFT and stream tail are both measured.
struct Streamed;

#[async_trait]
impl Provider for Streamed {
    async fn stream(
        &self,
        _: ModelRequest,
        progress: mpsc::Sender<Value>,
        _: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let _ = progress
            .send(json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"hi"}}))
            .await;
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        Ok(Reply {
            content: json!([{"type":"text","text":"hi"}]),
            usage: json!({}),
            needs_tools: false,
        })
    }
}

#[tokio::test]
async fn settled_step_emits_turn_timing_breakdown_and_stream_tail() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let runtime = Runtime::new(
        store.clone(),
        Arc::new(Streamed),
        Tools::new(dir.path()).await.unwrap(),
    )
    .await
    .unwrap();
    let mut progress = runtime.progress();
    runtime
        .admit(
            Input {
                agent_references: Default::default(),
                command: None,
                session_id: "s".into(),
                input_id: "one".into(),
                prompt: "go".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    let timing_event = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if let Some(event) = progress.recv().await {
                if event["kind"] == "turn.timing" {
                    return event;
                }
            }
        }
    })
    .await
    .expect("the turn settled with turn.timing event");
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if store
                .events("s", 0, 500)
                .await
                .unwrap()
                .iter()
                .any(|event| event.kind == "run.finished")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("run finished");
    let event = timing_event;
    assert!(event["assembly_ms"].as_u64().is_some(), "{event}");
    assert!(event["ttft_ms"].as_u64().is_some(), "{event}");
    assert!(event["stream_ms"].as_u64().is_some(), "{event}");
    assert!(event["turn_ms"].as_u64().is_some(), "{event}");
    assert!(event["approval_ms"].as_u64().is_some(), "{event}");
    assert!(event["hook_ms"].as_u64().is_some(), "{event}");
    assert!(event["compact_ms"].as_u64().is_some(), "{event}");

    let report = store.usage_report("s").await.unwrap();
    let row = report["providerDetail"]
        .as_array()
        .unwrap()
        .last()
        .expect("settled row");
    assert!(row["streamMs"].as_u64().is_some(), "{row}");
    assert!(row["assemblyMs"].as_u64().is_some(), "{row}");
    runtime.shutdown().await;
}
