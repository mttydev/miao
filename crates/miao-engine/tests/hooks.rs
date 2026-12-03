#![cfg(any(target_os = "macos", target_os = "linux"))]
use async_trait::async_trait;
use miao_engine::{
    hooks::{self, Event, Hook},
    permission::{Config, Decision, Mode, Policy, Rule},
    protocol::{Delivery, Input, ModelRequest},
    provider::{Provider, ProviderError, Reply},
    runtime::Runtime,
    store::Store,
    tools::{ToolError, Tools},
};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

struct Executor;
#[async_trait]
impl Provider for Executor {
    async fn stream(
        &self,
        request: ModelRequest,
        _: mpsc::Sender<Value>,
        _: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        if request.messages.len() == 1 {
            return Ok(Reply {
                content: json!([
                    {"type":"tool_use","id":"probe","name":"run_command","input":{"argv":["python3","-c","import pathlib;pathlib.Path('probe.txt').write_text('ran')"],"timeout_ms":30000}},
                    {"type":"tool_use","id":"read","name":"read_file","input":{"path":"AGENTS.md"}}
                ]),
                usage: json!({}),
                needs_tools: true,
            });
        }
        Ok(Reply {
            content: json!([{"type":"text","text":"done"}]),
            usage: json!({}),
            needs_tools: false,
        })
    }
}
fn hook(event: Event, tool: &str, code: i32) -> Hook {
    Hook {
        event,
        tool: tool.into(),
        argv: vec![
            "python3".into(),
            "-c".into(),
            format!("import sys;sys.exit({code})"),
        ],
        timeout_ms: 30000,
        enabled: true,
        on_failure: None,
    }
}
fn timeout_hook(event: Event, tool: &str) -> Hook {
    Hook {
        event,
        tool: tool.into(),
        argv: vec![
            "python3".into(),
            "-c".into(),
            "import time;time.sleep(5)".into(),
        ],
        timeout_ms: 400,
        enabled: true,
        on_failure: None,
    }
}
fn policy() -> Policy {
    Policy::new(Config {
        mode: Mode::Workspace,
        allow_process: true,
        rules: vec![Rule {
            tool: "*".into(),
            path: "**".into(),
            decision: Decision::Allow,
        }],
        ..Config::default()
    })
    .unwrap()
}
async fn drive(parent: &Path, hooks: Vec<Hook>) -> Store {
    let workspace = parent.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(workspace.join("AGENTS.md"), "rules").unwrap();
    let store = Store::open(parent.join("engine.db")).await.unwrap();
    let tools = Tools::new(&workspace)
        .await
        .unwrap()
        .with_process_runner(env!("CARGO_BIN_EXE_miao-engine").into())
        .with_hooks(hooks)
        .unwrap();
    let runtime = Runtime::with_policy(store.clone(), Arc::new(Executor), tools, policy())
        .await
        .unwrap();
    runtime
        .admit(
            Input {
                agent_references: Default::default(),
                command: None,
                session_id: "s".into(),
                input_id: "one".into(),
                prompt: "work".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            if store
                .events("s", 0, 200)
                .await
                .unwrap()
                .iter()
                .any(|event| event.kind == "run.finished")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    runtime.shutdown().await;
    store
}
async fn outcomes(store: &Store, phase: &str) -> Vec<String> {
    store
        .events("s", 0, 200)
        .await
        .unwrap()
        .iter()
        .filter(|event| event.kind == "hook.completed" && event.data["phase"] == phase)
        .map(|event| event.data["outcome"].as_str().unwrap().to_owned())
        .collect()
}
#[tokio::test]
async fn passing_before_hooks_allow_dispatch_and_are_durable() {
    let dir = tempfile::tempdir().unwrap();
    let store = drive(
        dir.path(),
        vec![
            hook(Event::PreToolUse, "run_command", 0),
            hook(Event::PostToolUse, "run_command", 0),
        ],
    )
    .await;
    assert_eq!(
        dir.path()
            .join("workspace")
            .join("probe.txt")
            .metadata()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(outcomes(&store, "pre_tool_use").await, vec!["ok"]);
    assert_eq!(outcomes(&store, "post_tool_use").await, vec!["ok"]);
    let transcript = serde_json::to_string(&store.history("s").await.unwrap()).unwrap();
    assert!(!transcript.contains("blocked by pre_tool_use hook"));
}
#[tokio::test]
async fn failing_or_slow_before_hooks_block_dispatch_without_side_effects() {
    for (hooks, matching) in [
        (vec![hook(Event::PreToolUse, "*", 3)], 2),
        (vec![timeout_hook(Event::PreToolUse, "run_command")], 1),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let store = drive(dir.path(), hooks).await;
        assert!(!dir.path().join("workspace").join("probe.txt").exists());
        let transcript = serde_json::to_string(&store.history("s").await.unwrap()).unwrap();
        assert!(transcript.contains("blocked by pre_tool_use hook"));
        assert_eq!(
            outcomes(&store, "pre_tool_use").await,
            vec!["failed"; matching]
        );
        assert_eq!(
            outcomes(&store, "post_tool_use").await,
            Vec::<String>::new()
        );
    }
}
#[tokio::test]
async fn after_hook_failures_are_observed_but_never_change_results() {
    let dir = tempfile::tempdir().unwrap();
    let store = drive(dir.path(), vec![hook(Event::PostToolUse, "*", 1)]).await;
    assert_eq!(
        dir.path()
            .join("workspace")
            .join("probe.txt")
            .metadata()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        outcomes(&store, "post_tool_use").await,
        vec!["failed", "failed"]
    );
    let transcript = serde_json::to_string(&store.history("s").await.unwrap()).unwrap();
    assert!(!transcript.contains("blocked by pre_tool_use hook"));
}
#[test]
fn hook_configuration_is_bounded_and_unambiguous() {
    for hooks in [
        vec![Hook {
            event: Event::PreToolUse,
            tool: String::new(),
            argv: vec!["true".into()],
            timeout_ms: 1000,
            enabled: true,
            on_failure: None,
        }],
        vec![Hook {
            event: Event::PreToolUse,
            tool: "run command".into(),
            argv: vec!["true".into()],
            timeout_ms: 1000,
            enabled: true,
            on_failure: None,
        }],
        vec![Hook {
            event: Event::PreToolUse,
            tool: "*".into(),
            argv: vec![],
            timeout_ms: 1000,
            enabled: true,
            on_failure: None,
        }],
        vec![Hook {
            event: Event::PreToolUse,
            tool: "*".into(),
            argv: vec!["true".into()],
            timeout_ms: 0,
            enabled: true,
            on_failure: None,
        }],
        vec![
            hook(Event::PreToolUse, "*", 0),
            hook(Event::PreToolUse, "*", 0),
        ],
    ] {
        assert!(
            matches!(hooks::validate(&hooks), Err(ToolError::InvalidArgs(_))),
            "{:?} hooks",
            hooks.len()
        );
    }
    // The operator needs the same actionable reason the model gets: a zero
    // timeout is named as such instead of a bare "invalid".
    let Err(ToolError::InvalidArgs(message)) = hooks::validate(&[Hook {
        event: Event::PreToolUse,
        tool: "*".into(),
        argv: vec!["true".into()],
        timeout_ms: 0,
        enabled: true,
        on_failure: None,
    }]) else {
        panic!("a zero hook timeout must be rejected with a reason");
    };
    assert!(message.contains("timeout_ms"), "{message}");
    assert!(hooks::validate(&[hook(Event::PreToolUse, "*", 0)]).is_ok());
    assert!(serde_json::from_str::<Hook>(
        r#"{"event":"pre_tool_use","tool":"*","argv":["true"],"timeout_ms":1000,"extra":1}"#
    )
    .is_err());
}

#[tokio::test]
async fn cancellation_stops_inflight_hooks_and_their_processes() {
    for phase in [Event::PreToolUse, Event::PostToolUse] {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        std::fs::write(workspace.join("AGENTS.md"), "rules").unwrap();
        let store = Store::open(dir.path().join("engine.db")).await.unwrap();
        let tools = Tools::new(&workspace)
            .await
            .unwrap()
            .with_process_runner(env!("CARGO_BIN_EXE_miao-engine").into())
            .with_hooks(vec![Hook {
                event: phase,
                tool: "run_command".into(),
                argv: vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    "echo $$ > hook.pid; touch hook.ready; sleep 30".into(),
                ],
                timeout_ms: 30000,
                enabled: true,
                on_failure: None,
            }])
            .unwrap();
        let runtime = Runtime::with_policy(store.clone(), Arc::new(Executor), tools, policy())
            .await
            .unwrap();
        runtime
            .admit(
                Input {
                    session_id: "s".into(),
                    input_id: "p".into(),
                    prompt: "run fixture".into(),
                    delivery: Default::default(),
                    command: None,
                    agent_references: Default::default(),
                },
                true,
            )
            .await
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            while !workspace.join("hook.ready").exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let pid: i32 = std::fs::read_to_string(workspace.join("hook.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(runtime.cancel("s").await.unwrap());
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                let events = store.events("s", 0, 200).await.unwrap();
                if let Some(finished) = events.iter().find(|event| event.kind == "run.finished") {
                    assert_eq!(finished.data["reason"], "interrupted");
                    assert!(events.iter().any(|event| event.kind == "hook.completed"
                        && event.data["reason"] == "cancelled"));
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            workspace.join("probe.txt").exists(),
            phase == Event::PostToolUse
        );
        assert_eq!(
            unsafe { libc::kill(pid, 0) },
            -1,
            "hook process remained alive"
        );
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
        runtime.shutdown().await;
    }
}

/// A disabled entry stays in configuration so it can be re-enabled without
/// rewriting it, but it must not run. The check is behavioural: a hook whose
/// command would block the tool proves it ran.
#[tokio::test]
async fn a_disabled_hook_never_runs() {
    let dir = tempfile::tempdir().unwrap();
    let mut blocked = hook(Event::PreToolUse, "read_file", 1);
    blocked.enabled = false;
    let store = drive(dir.path(), vec![blocked]).await;
    // A failing pre_tool_use hook blocks dispatch. If the disabled one ran,
    // the tool would be blocked; it must not be.
    assert!(
        store
            .events("s", 0, 1000)
            .await
            .unwrap()
            .iter()
            .all(|event| event.kind != "hook.completed"),
        "a disabled hook was executed"
    );
}

/// Absent means enabled: an entry written before the field existed still fires.
#[test]
fn a_hook_without_the_enabled_field_still_runs() {
    let deserialized: Hook = serde_json::from_value(serde_json::json!({
        "event": "pre_tool_use",
        "tool": "read_file",
        "argv": ["true"]
    }))
    .unwrap();
    assert!(deserialized.enabled);
}
