mod common;
use miao_engine::{
    gemini::Gemini,
    openai_chat::OpenAIChat,
    openai_responses::OpenAIResponses,
    permission::{Config, Decision, Mode, Policy, Rule},
    protocol::{Delivery, Input},
    provider::{Anthropic, Provider},
    runtime::Runtime,
    store::Store,
    tools::Tools,
};
use serde_json::{json, Value};
use std::sync::Arc;

fn fixture(backend: usize, calls: &[(&str, &str, &str)], text: Option<&str>) -> String {
    let events = match backend {
        0 => {
            let mut events =
                vec![json!({"type":"message_start","message":{"usage":{"input_tokens":1}}})];
            for (index, (id, name, arguments)) in calls.iter().enumerate() {
                events.extend([
                    json!({"type":"content_block_start","index":index,"content_block":{"type":"tool_use","id":id,"name":name,"input":{}}}),
                    json!({"type":"content_block_delta","index":index,"delta":{"type":"input_json_delta","partial_json":arguments}}),
                    json!({"type":"content_block_stop","index":index}),
                ]);
            }
            if let Some(text) = text {
                events.extend([
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":text}}),
                    json!({"type":"content_block_stop","index":0}),
                ]);
            }
            events.extend([
                json!({"type":"message_delta","delta":{"stop_reason":if calls.is_empty(){"end_turn"}else{"tool_use"}},"usage":{"output_tokens":1}}),
                json!({"type":"message_stop"}),
            ]);
            events
        }
        1 => {
            let delta = if let Some(text) = text {
                json!({"content":text})
            } else {
                json!({"tool_calls":calls.iter().enumerate().map(|(index,(id,name,arguments))|json!({"index":index,"id":id,"type":"function","function":{"name":name,"arguments":arguments}})).collect::<Vec<_>>()})
            };
            vec![
                json!({"choices":[{"index":0,"delta":delta,"finish_reason":if calls.is_empty(){"stop"}else{"tool_calls"}}],"usage":{"prompt_tokens":1,"completion_tokens":1}}),
            ]
        }
        _ => {
            let output = if let Some(text) = text {
                vec![
                    json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}),
                ]
            } else {
                calls.iter().map(|(id,name,arguments)|json!({"type":"function_call","call_id":id,"name":name,"arguments":arguments,"status":"completed"})).collect()
            };
            vec![
                json!({"type":"response.created","response":{"id":"r"}}),
                json!({"type":"response.completed","response":{"status":"completed","output":output,"usage":{"input_tokens":1,"output_tokens":1}}}),
            ]
        }
    };
    let stream = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect::<String>();
    if backend == 1 {
        format!("{stream}data: [DONE]\n\n")
    } else {
        stream
    }
}

async fn finished(store: &Store) -> Vec<miao_engine::protocol::Event> {
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let events = store.events("s", 0, 1000).await.unwrap();
            if events.iter().any(|event| event.kind == "run.finished") {
                return events;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn real_wire_correction_preserves_completed_write_and_durable_error_without_raw_arguments() {
    for backend in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let first = fixture(
            backend,
            &[
                (
                    "write",
                    "write_file",
                    &json!({"path":dir.path().join("audit"),"text":"once","expected_sha256":null})
                        .to_string(),
                ),
                (
                    "invalid-1",
                    "read_file",
                    "{\"path\":\"private-fixture-secret\",",
                ),
            ],
            None,
        );
        let second = fixture(backend, &[("invalid-2", "read_file", "{")], None);
        let third = fixture(
            backend,
            &[("corrected", "read_file", "{\"path\":\"audit\"}")],
            None,
        );
        let last = fixture(backend, &[], Some("RECOVERED"));
        let (url, mut requests, server) =
            common::endpoint(vec![(200, first), (200, second), (200, third), (200, last)]).await;
        let provider: Arc<dyn Provider> = match backend {
            0 => Arc::new(Anthropic::new(url, "fixture".into(), "model".into()).unwrap()),
            1 => Arc::new(OpenAIChat::new(url, "fixture".into(), "model".into()).unwrap()),
            _ => Arc::new(OpenAIResponses::new(url, "fixture".into(), "model".into()).unwrap()),
        };
        let store = Store::open(dir.path().join("engine.db")).await.unwrap();
        let runtime = Runtime::with_policy(
            store.clone(),
            provider,
            Tools::new(dir.path()).await.unwrap(),
            Policy::new(Config {
                mode: Mode::Workspace,
                rules: vec![Rule {
                    tool: "write_file".into(),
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
                    input_id: "human".into(),
                    prompt: "write once then read".into(),
                    delivery: Delivery::Steer,
                },
                true,
            )
            .await
            .unwrap();
        let events = finished(&store).await;
        assert_eq!(
            events
                .iter()
                .find(|event| event.kind == "run.finished")
                .unwrap()
                .data["reason"],
            "completed"
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == "tool.input_error")
                .count(),
            2
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == "tool.planned" && event.data["name"] == "write_file")
                .count(),
            1
        );
        assert_eq!(
            events.iter().filter(|event| event.kind == "usage").count(),
            4
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("audit")).unwrap(),
            "once"
        );
        // Absolute tool paths must be captured under their workspace-relative
        // identity, and remain restorable after the provider continues.
        std::fs::write(dir.path().join("audit"), "later").unwrap();
        // A later settled boundary captures that write, which is what makes it
        // this Session's own work instead of an outside edit.
        store.record_file_touch("s", "audit").await.unwrap();
        store.capture_file_snapshot("s", 99).await.unwrap();
        store
            .revert_stage(
                "s",
                store.snapshot("s").await.unwrap()["cursor"]
                    .as_u64()
                    .unwrap(),
                true,
                true,
                false,
            )
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("audit")).unwrap(),
            "once"
        );
        let history = store.history("s").await.unwrap();
        assert_eq!(history[1].content[1]["input_error"], "invalid_json");
        assert!(history[1].content[1]["input"].is_null());
        assert!(!serde_json::to_string(&history)
            .unwrap()
            .contains("private-fixture-secret"));
        assert!(!serde_json::to_string(&events)
            .unwrap()
            .contains("private-fixture-secret"));
        assert_eq!(history.last().unwrap().content[0]["text"], "RECOVERED");
        server.await.unwrap();
        let mut captured = Vec::<Value>::new();
        while let Some(request) = requests.recv().await {
            captured.push(request);
        }
        assert_eq!(captured.len(), 4);
        assert!(captured
            .iter()
            .skip(1)
            .all(|request| !request.to_string().contains("private-fixture-secret")));
        assert!(captured[1]
            .to_string()
            .contains("This call was not executed"));
        runtime.shutdown().await;
    }
}

// A schema-rejected call (a field the write face refuses) never executes: the
// rejection rides back to the model marked as an input correction, and the
// same leash that bounds invalid-JSON replies stops the drain at the third
// strike instead of looping red failures until the turn allowance runs out.
#[tokio::test]
async fn schema_rejection_settles_as_a_budgeted_input_correction() {
    for backend in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let first = fixture(
            backend,
            &[(
                "bad-1",
                "write_file",
                &json!({
                    "path": dir.path().join("audit"),
                    "text": "once",
                    "expected_sha256": null,
                    "unexpected_field": true,
                })
                .to_string(),
            )],
            None,
        );
        let second = fixture(
            backend,
            &[(
                "bad-2",
                "write_file",
                &json!({
                    "path": dir.path().join("audit"),
                    "text": "twice",
                    "expected_sha256": null,
                    "unexpected_field": true,
                })
                .to_string(),
            )],
            None,
        );
        let third = fixture(
            backend,
            &[(
                "bad-3",
                "write_file",
                &json!({
                    "path": dir.path().join("audit"),
                    "text": "thrice",
                    "expected_sha256": null,
                    "unexpected_field": true,
                })
                .to_string(),
            )],
            None,
        );
        let (url, mut requests, server) =
            common::endpoint(vec![(200, first), (200, second), (200, third)]).await;
        let provider: Arc<dyn Provider> = match backend {
            0 => Arc::new(Anthropic::new(url, "fixture".into(), "model".into()).unwrap()),
            1 => Arc::new(OpenAIChat::new(url, "fixture".into(), "model".into()).unwrap()),
            _ => Arc::new(OpenAIResponses::new(url, "fixture".into(), "model".into()).unwrap()),
        };
        let store = Store::open(dir.path().join("engine.db")).await.unwrap();
        let runtime = Runtime::with_policy(
            store.clone(),
            provider,
            Tools::new(dir.path()).await.unwrap(),
            Policy::new(Config {
                mode: Mode::Workspace,
                rules: vec![Rule {
                    tool: "write_file".into(),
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
                    input_id: "human".into(),
                    prompt: "write with a field the schema refuses".into(),
                    delivery: Delivery::Steer,
                },
                true,
            )
            .await
            .unwrap();
        let stopped = async {
            for _ in 0..1500 {
                let events = store.events("s", 0, 1000).await.unwrap();
                if events
                    .iter()
                    .any(|event| event.kind == "tool.input_recovery.stopped")
                {
                    return true;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            false
        };
        let saw_stopped = tokio::time::timeout(std::time::Duration::from_secs(15), stopped)
            .await
            .unwrap_or(false);
        let events = store.events("s", 0, 1000).await.unwrap();
        if !saw_stopped {
            panic!(
                "stopped event never arrived; events: {}",
                serde_json::to_string(&events).unwrap()
            );
        }
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == "tool.input_error" && event.data["reason"] == "input")
                .count(),
            3
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| {
                    event.kind == "tool.completed"
                        && event.data["result"]["input_correction"] == true
                })
                .count(),
            3
        );
        assert_eq!(
            events
                .iter()
                .find(|event| event.kind == "tool.input_recovery.stopped")
                .unwrap()
                .data["reason"],
            "correction_budget"
        );
        // The rejected call never executed, so nothing reached the workspace.
        assert!(!dir.path().join("audit").exists());
        server.await.unwrap();
        let mut captured = Vec::<Value>::new();
        while let Some(request) = requests.recv().await {
            captured.push(request);
        }
        // The budget stops the drain at the third strike: no fourth turn.
        assert_eq!(captured.len(), 3);
        runtime.shutdown().await;
    }
}

#[tokio::test]
async fn changing_invalid_calls_cannot_bypass_the_two_correction_allowance() {
    for backend in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let bodies = (0..3)
            .map(|index| {
                (
                    200,
                    fixture(
                        backend,
                        &[(
                            if index == 0 {
                                "bad-1"
                            } else if index == 1 {
                                "bad-2"
                            } else {
                                "bad-3"
                            },
                            "read_file",
                            "{",
                        )],
                        None,
                    ),
                )
            })
            .collect();
        let (url, mut requests, server) = common::endpoint(bodies).await;
        let provider: Arc<dyn Provider> = match backend {
            0 => Arc::new(Anthropic::new(url, "fixture".into(), "model".into()).unwrap()),
            1 => Arc::new(OpenAIChat::new(url, "fixture".into(), "model".into()).unwrap()),
            _ => Arc::new(OpenAIResponses::new(url, "fixture".into(), "model".into()).unwrap()),
        };
        let store = Store::open(dir.path().join("engine.db")).await.unwrap();
        let runtime = Runtime::new(
            store.clone(),
            provider,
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
                    input_id: "human".into(),
                    prompt: "read file".into(),
                    delivery: Delivery::Steer,
                },
                true,
            )
            .await
            .unwrap();
        let events = finished(&store).await;
        // Exhausting the allowance pauses the drain; it is not a provider
        // failure, so the Session stays usable and the transcript says why.
        assert_eq!(
            events
                .iter()
                .find(|event| event.kind == "run.finished")
                .unwrap()
                .data["reason"],
            "completed"
        );
        assert!(!events.iter().any(|event| event.kind == "stop_failure"));
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == "tool.input_error")
                .count(),
            3
        );
        assert!(events
            .iter()
            .any(|event| event.kind == "tool.input_recovery.stopped"));
        assert!(events.iter().any(|event| event.kind == "message.synthetic"));
        assert!(!events.iter().any(|event| event.kind == "tool.dispatched"));
        server.await.unwrap();
        let mut count = 0;
        while requests.recv().await.is_some() {
            count += 1;
        }
        assert_eq!(count, 3);
        runtime.shutdown().await;
    }
}

/// Gemini's wire carries tool arguments as parsed objects, so its malformed
/// flavor is never truncated JSON: schema-invalid arguments settle the same
/// corrective result the other codecs produce for unparseable ones.
fn gemini_fixture(calls: &[(&str, &str, Value)], text: Option<&str>) -> String {
    let mut events = Vec::new();
    if !calls.is_empty() {
        let parts = calls
            .iter()
            .map(|(id, name, args)| json!({"functionCall":{"name":name,"args":args,"id":id}}))
            .collect::<Vec<_>>();
        events.push(json!({"candidates":[{"content":{"role":"model","parts":parts}}]}));
    }
    if let Some(text) = text {
        events.push(json!({"candidates":[{"content":{"role":"model","parts":[{"text":text}]}}]}));
    }
    events.push(json!({"candidates":[{"finishReason":"STOP"}]}));
    events
        .iter()
        .map(|event| format!("data: {event}\r\n\r\n"))
        .collect()
}

/// The correction flow through the Gemini codec: a valid write completes, the
/// malformed call settles a rejection the model can correct from, and the
/// corrected call recovers the turn without the invalid call ever dispatching.
#[tokio::test]
async fn gemini_wire_correction_settles_invalid_arguments_and_recovers_the_completed_write() {
    let dir = tempfile::tempdir().unwrap();
    let first = gemini_fixture(
        &[
            (
                "write",
                "write_file",
                json!({"path":dir.path().join("audit"),"text":"once","expected_sha256":null}),
            ),
            ("invalid-1", "read_file", json!({})),
        ],
        None,
    );
    let second = gemini_fixture(&[("corrected", "read_file", json!({"path":"audit"}))], None);
    let last = gemini_fixture(&[], Some("RECOVERED"));
    let (url, mut requests, server) =
        common::endpoint(vec![(200, first), (200, second), (200, last)]).await;
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let runtime = Runtime::with_policy(
        store.clone(),
        Arc::new(Gemini::new(url, "fixture".into(), "fixture-model".into()).unwrap()),
        Tools::new(dir.path()).await.unwrap(),
        Policy::new(Config {
            mode: Mode::Workspace,
            rules: vec![Rule {
                tool: "write_file".into(),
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
                input_id: "human".into(),
                prompt: "write once then read".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    let events = finished(&store).await;
    assert_eq!(
        events
            .iter()
            .find(|event| event.kind == "run.finished")
            .unwrap()
            .data["reason"],
        "completed"
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "tool.planned" && event.data["name"] == "write_file")
            .count(),
        1
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("audit")).unwrap(),
        "once"
    );
    let results = store
        .history("s")
        .await
        .unwrap()
        .iter()
        .filter_map(|message| message.content.as_array())
        .flatten()
        .filter(|block| block["type"] == "tool_result")
        .map(|block| block["content"].to_string())
        .collect::<Vec<_>>();
    assert!(results
        .iter()
        .any(|result| result.contains("invalid tool input: read_file requires path")));
    let history = store.history("s").await.unwrap();
    assert_eq!(history.last().unwrap().content[0]["text"], "RECOVERED");
    server.await.unwrap();
    let mut captured = Vec::<Value>::new();
    while let Some(request) = requests.recv().await {
        captured.push(request);
    }
    assert_eq!(captured.len(), 3);
    assert!(captured[1].to_string().contains("requires path"));
    runtime.shutdown().await;
}

struct Ineligible {
    hosted: bool,
    calls: std::sync::atomic::AtomicUsize,
}
#[async_trait::async_trait]
impl Provider for Ineligible {
    async fn stream(
        &self,
        _: miao_engine::protocol::ModelRequest,
        _: tokio::sync::mpsc::Sender<Value>,
        _: tokio_util::sync::CancellationToken,
    ) -> Result<miao_engine::provider::Reply, miao_engine::provider::ProviderError> {
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(miao_engine::provider::Reply {
            content: json!([{"type":"tool_use","id":format!("ineligible-{call}"),"name":if self.hosted{"read_file"}else{"unknown_local_tool"},"input":null,"input_error":"invalid_json","provider_executed":self.hosted}]),
            needs_tools: true,
            usage: json!({}),
        })
    }
}

async fn run_ineligible(hosted: bool) -> (Vec<miao_engine::protocol::Event>, usize) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let provider = Arc::new(Ineligible {
        hosted,
        calls: std::sync::atomic::AtomicUsize::new(0),
    });
    let runtime = Runtime::new(
        store.clone(),
        provider.clone(),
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
                input_id: "human".into(),
                prompt: "read file".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    let events = finished(&store).await;
    runtime.shutdown().await;
    (
        events,
        provider.calls.load(std::sync::atomic::Ordering::SeqCst),
    )
}

#[tokio::test]
async fn provider_executed_calls_are_never_corrected_or_dispatched() {
    let (events, calls) = run_ineligible(true).await;
    assert_eq!(
        events
            .iter()
            .find(|event| event.kind == "run.finished")
            .unwrap()
            .data["reason"],
        "failed"
    );
    assert_eq!(calls, 1);
    assert!(!events
        .iter()
        .any(|event| event.kind == "tool.dispatched"
            || event.kind == "tool.input_recovery.continuation"));
}

/// A name the catalog does not know is still the model's to correct. A MiMo
/// gateway reply whose second call reused stream index zero arrived as one
/// call named `write_filewrite_file`; treating it like a hosted action ended
/// the Session with "invalid request" on the first slip.
#[tokio::test]
async fn unregistered_calls_are_corrected_within_the_same_budget_and_never_dispatched() {
    let (events, calls) = run_ineligible(false).await;
    assert_eq!(calls, 3);
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "tool.input_error")
            .count(),
        3
    );
    assert!(events
        .iter()
        .any(|event| event.kind == "tool.input_recovery.stopped"));
    assert!(!events.iter().any(|event| event.kind == "tool.dispatched"));
    let results = events
        .iter()
        .filter(|event| event.kind == "message.committed")
        .flat_map(|event| {
            event.data["content"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|block| block["type"] == "tool_result")
        .map(|block| block["content"].to_string())
        .collect::<Vec<_>>();
    assert!(!results.is_empty());
    assert!(results
        .iter()
        .all(|result| result.contains("Unknown tool: unknown_local_tool")));
}
