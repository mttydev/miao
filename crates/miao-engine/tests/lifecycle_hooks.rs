use async_trait::async_trait;
use miao_engine::{
    hooks::{Event, Hook, OnFailure},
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
struct OneRead {
    turns: Mutex<usize>,
    seen_results: Mutex<Vec<Value>>,
}

#[async_trait]
impl Provider for OneRead {
    async fn stream(
        &self,
        request: ModelRequest,
        _: tokio::sync::mpsc::Sender<Value>,
        _: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        let mut turns = self.turns.lock().unwrap();
        let turn = *turns;
        *turns += 1;
        drop(turns);
        if turn == 0 {
            return Ok(Reply {
                content: json!([{"type":"tool_use","id":"c1","name":"read_file","input":{"path":"a.txt"}}]),
                usage: json!({}),
                needs_tools: true,
            });
        }
        for message in &request.messages {
            if let Some(parts) = message.content.as_array() {
                for part in parts {
                    if part["type"] == "tool_result" {
                        self.seen_results.lock().unwrap().push(part.clone());
                    }
                }
            }
        }
        Ok(Reply {
            content: json!([{"type":"text","text":"done"}]),
            usage: json!({}),
            needs_tools: false,
        })
    }
}

#[tokio::test]
async fn lifecycle_hooks_fire_on_session_start_stop_and_block_with_stderr_reason() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::write(workspace.join("a.txt"), "secret").unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let provider = Arc::new(OneRead::default());
    let tools = Tools::new(&workspace)
        .await
        .unwrap()
        .with_process_runner(env!("CARGO_BIN_EXE_miao-engine").into())
        .with_hooks(vec![
            Hook {
                event: Event::SessionStart,
                tool: "*".into(),
                argv: vec!["sh".into(), "-c".into(), "echo started".into()],
                timeout_ms: 5_000,
                enabled: true,
                on_failure: None,
            },
            Hook {
                event: Event::PreToolUse,
                tool: "read_file".into(),
                argv: vec![
                    "sh".into(),
                    "-c".into(),
                    "echo 'policy: file read blocked by guard' >&2; exit 2".into(),
                ],
                timeout_ms: 5_000,
                enabled: true,
                on_failure: Some(OnFailure::Block),
            },
            Hook {
                event: Event::PreToolUse,
                tool: "read_file".into(),
                argv: vec!["sh".into(), "-c".into(), "exit 9".into()],
                timeout_ms: 5_000,
                enabled: false,
                on_failure: Some(OnFailure::Block),
            },
            Hook {
                event: Event::Stop,
                tool: "*".into(),
                argv: vec!["sh".into(), "-c".into(), "echo stopped".into()],
                timeout_ms: 5_000,
                enabled: true,
                on_failure: None,
            },
        ])
        .unwrap();
    let runtime = Runtime::with_policy(
        store.clone(),
        provider.clone(),
        tools,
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
                session_id: "s-hooks".into(),
                input_id: "u1".into(),
                prompt: "read a.txt".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let events = store.events("s-hooks", 0, 500).await.unwrap();
            let stop_hook_done = events
                .iter()
                .any(|e| e.kind == "hook.completed" && e.data["phase"] == "stop");
            if stop_hook_done {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("session_start, pre_tool_use, and stop hooks completed");
    runtime.shutdown().await;

    let events = store.events("s-hooks", 0, 500).await.unwrap();
    let hooks: Vec<_> = events
        .iter()
        .filter(|e| e.kind == "hook.completed")
        .collect();
    assert!(
        hooks
            .iter()
            .any(|e| e.data["phase"] == "session_start" && e.data["outcome"] == "ok"),
        "expected session_start hook: {hooks:?}"
    );
    assert!(
        hooks
            .iter()
            .any(|e| e.data["phase"] == "stop" && e.data["outcome"] == "ok"),
        "expected stop hook: {hooks:?}"
    );
    let pre_hooks: Vec<_> = hooks
        .iter()
        .filter(|e| e.data["phase"] == "pre_tool_use")
        .collect();
    assert_eq!(
        pre_hooks.len(),
        1,
        "disabled hook must not run: {pre_hooks:?}"
    );
    assert_eq!(pre_hooks[0].data["outcome"], "failed");
    assert_eq!(
        pre_hooks[0].data["detail"],
        "policy: file read blocked by guard"
    );

    let results = provider.seen_results.lock().unwrap();
    let result_text = serde_json::to_string(&*results).unwrap();
    assert!(
        result_text.contains("policy: file read blocked by guard"),
        "blocking hook stderr reason must reach the model: {result_text}"
    );
}
