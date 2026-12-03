//! Prefix stability measurement.
//!
//! DeepSeek caches prompt prefixes on a fixed block boundary and invalidates
//! everything from the first changed token, so a session only keeps hitting its
//! cache while the system prompt, the tool catalog and the committed history
//! stay byte-identical between consecutive provider turns. This test measures
//! that property on a real runtime rather than assuming it.

use async_trait::async_trait;
use miao_engine::{
    permission::{Config, Decision, Mode, Policy, Rule},
    protocol::{Delivery, Input, ModelRequest},
    provider::{Provider, ProviderError, Reply},
    runtime::Runtime,
    store::Store,
    tools::Tools,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Recording {
    requests: Mutex<Vec<ModelRequest>>,
}

#[async_trait]
impl Provider for Recording {
    async fn stream(
        &self,
        request: ModelRequest,
        _: tokio::sync::mpsc::Sender<Value>,
        _: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        let turn = self.requests.lock().unwrap().len();
        self.requests.lock().unwrap().push(request);
        Ok(if turn == 0 {
            Reply {
                content: json!([{"type":"tool_use","id":"call","name":"read_file","input":{"path":"a"}}]),
                usage: json!({"inputTokens":1,"outputTokens":1}),
                needs_tools: true,
            }
        } else {
            Reply {
                content: json!([{"type":"text","text":"done"}]),
                usage: json!({"inputTokens":1,"outputTokens":1}),
                needs_tools: false,
            }
        })
    }
}

fn first_byte_diff(left: &str, right: &str) -> Option<(usize, String, String)> {
    let lb = left.as_bytes();
    let rb = right.as_bytes();
    let min_len = lb.len().min(rb.len());
    let offset = (0..min_len).find(|&i| lb[i] != rb[i]).or_else(|| {
        if lb.len() != rb.len() {
            Some(min_len)
        } else {
            None
        }
    })?;
    let start = offset.saturating_sub(24);
    let l_end = (offset + 40).min(lb.len());
    let r_end = (offset + 40).min(rb.len());
    Some((
        offset,
        String::from_utf8_lossy(&lb[start..l_end]).into_owned(),
        String::from_utf8_lossy(&rb[start..r_end]).into_owned(),
    ))
}

fn assert_prefix_stable(requests: &[ModelRequest]) {
    assert!(
        requests.len() >= 2,
        "expected at least two provider turns, got {}",
        requests.len()
    );
    for (turn, pair) in requests.windows(2).enumerate() {
        let [prev, next] = pair else { unreachable!() };
        if let Some((offset, a, b)) = first_byte_diff(&prev.system, &next.system) {
            panic!(
                "prefix break at turn {}->{}: system prompt diverged at byte {offset}\n  prev: {a:?}\n  next: {b:?}",
                turn,
                turn + 1
            );
        }
        let prev_tools = serde_json::to_string(&prev.tools).unwrap();
        let next_tools = serde_json::to_string(&next.tools).unwrap();
        if let Some((offset, a, b)) = first_byte_diff(&prev_tools, &next_tools) {
            panic!(
                "prefix break at turn {}->{}: tool catalog diverged at byte {offset}\n  prev: {a:?}\n  next: {b:?}",
                turn,
                turn + 1
            );
        }
        assert!(
            next.messages.len() > prev.messages.len(),
            "prefix break at turn {}->{}: history must grow, not shrink/stall ({} -> {})",
            turn,
            turn + 1,
            prev.messages.len(),
            next.messages.len()
        );
        for (index, message) in prev.messages.iter().enumerate() {
            let a = serde_json::to_string(message).unwrap();
            let b = serde_json::to_string(&next.messages[index]).unwrap();
            if let Some((offset, la, lb)) = first_byte_diff(&a, &b) {
                panic!(
                    "prefix break at turn {}->{}: message[{index}] rewritten at byte {offset}\n  prev: {la:?}\n  next: {lb:?}",
                    turn,
                    turn + 1
                );
            }
        }
    }
}

#[tokio::test]
async fn consecutive_turns_keep_a_byte_stable_provider_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::write(workspace.join("a"), "hi").unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let provider = Arc::new(Recording::default());
    let runtime = Runtime::with_policy(
        store.clone(),
        provider.clone(),
        Tools::new(&workspace).await.unwrap(),
        Policy::new(Config {
            mode: Mode::Workspace,
            rules: vec![Rule {
                tool: "*".into(),
                path: "**".into(),
                decision: Decision::Allow,
            }],
            ..Config::default()
        })
        .unwrap(),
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
                prompt: "read a".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if store
                .events("s", 0, 1000)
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
    .unwrap();
    runtime.shutdown().await;

    let requests = provider.requests.lock().unwrap();
    assert_prefix_stable(&requests);
}

#[derive(Default)]
struct MultiStepRecording {
    requests: Mutex<Vec<ModelRequest>>,
}

#[async_trait]
impl Provider for MultiStepRecording {
    async fn stream(
        &self,
        request: ModelRequest,
        _: tokio::sync::mpsc::Sender<Value>,
        _: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        let turn = self.requests.lock().unwrap().len();
        self.requests.lock().unwrap().push(request);
        Ok(match turn {
            0 => Reply {
                content: json!([{"type":"tool_use","id":"c1","name":"read_file","input":{"path":"a"}}]),
                usage: json!({"inputTokens":10,"outputTokens":5}),
                needs_tools: true,
            },
            1 => Reply {
                content: json!([{"type":"tool_use","id":"c2","name":"write_file","input":{"path":"b.txt","content":"hello"}}]),
                usage: json!({"inputTokens":20,"outputTokens":5}),
                needs_tools: true,
            },
            _ => Reply {
                content: json!([{"type":"text","text":"all done"}]),
                usage: json!({"inputTokens":30,"outputTokens":5}),
                needs_tools: false,
            },
        })
    }
}

#[tokio::test]
async fn multi_turn_mixed_tools_and_followup_run_keep_prefix_byte_identical() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::write(workspace.join("a"), "hi").unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let provider = Arc::new(MultiStepRecording::default());
    let runtime = Runtime::with_policy(
        store.clone(),
        provider.clone(),
        Tools::new(&workspace).await.unwrap(),
        Policy::new(Config {
            mode: Mode::Workspace,
            rules: vec![Rule {
                tool: "*".into(),
                path: "**".into(),
                decision: Decision::Allow,
            }],
            ..Config::default()
        })
        .unwrap(),
    )
    .await
    .unwrap();
    runtime
        .admit(
            Input {
                agent_references: Default::default(),
                command: None,
                session_id: "s-multi".into(),
                input_id: "u1".into(),
                prompt: "read a, write b, list files".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if store
                .events("s-multi", 0, 2000)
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
    .unwrap();
    // Second user turn in the same session should also extend the prefix cleanly.
    runtime
        .admit(
            Input {
                agent_references: Default::default(),
                command: None,
                session_id: "s-multi".into(),
                input_id: "u2".into(),
                prompt: "summarize what changed".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if store
                .events("s-multi", 0, 2000)
                .await
                .unwrap()
                .iter()
                .filter(|event| event.kind == "run.finished")
                .count()
                >= 2
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    runtime.shutdown().await;

    let requests = provider.requests.lock().unwrap();
    assert!(
        requests.len() >= 4,
        "expected 4 provider turns across two runs, got {}",
        requests.len()
    );
    assert_prefix_stable(&requests);
}

#[test]
fn prefix_diff_reports_exact_byte_offset_on_regression() {
    let (offset, prev, next) =
        first_byte_diff("system-prefix-v1-stable", "system-prefix-v2-stable")
            .expect("must detect prefix break");
    assert_eq!(offset, 15);
    assert!(prev.contains("v1"));
    assert!(next.contains("v2"));
    assert!(first_byte_diff("identical", "identical").is_none());
}
