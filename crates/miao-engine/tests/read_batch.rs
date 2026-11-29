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
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

fn sha(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

struct Batch(Value);
#[async_trait]
impl Provider for Batch {
    async fn stream(
        &self,
        request: ModelRequest,
        _: tokio::sync::mpsc::Sender<Value>,
        _: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        Ok(if request.messages.len() == 1 {
            Reply {
                content: self.0.clone(),
                usage: json!({}),
                needs_tools: true,
            }
        } else {
            Reply {
                content: json!([{"type":"text","text":"done"}]),
                usage: json!({}),
                needs_tools: false,
            }
        })
    }
}
fn call(id: &str, name: &str, input: Value) -> Value {
    json!({"type":"tool_use","id":id,"name":name,"input":input})
}
async fn execute(root: &std::path::Path, calls: Value, denied: bool) -> Store {
    let store = Store::open(root.join("engine.db")).await.unwrap();
    let policy = Policy::new(Config {
        mode: Mode::Workspace,
        rules: if denied {
            vec![Rule {
                tool: "read_file".into(),
                path: "a".into(),
                decision: Decision::Deny,
            }]
        } else {
            vec![Rule {
                tool: "*".into(),
                path: "**".into(),
                decision: Decision::Allow,
            }]
        },
        ..Config::default()
    })
    .unwrap();
    let runtime = Runtime::with_policy(
        store.clone(),
        Arc::new(Batch(calls)),
        Tools::new(root).await.unwrap().with_writes(true),
        policy,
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
                prompt: "run tools".into(),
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
    store
}

#[tokio::test]
async fn native_reads_dispatch_together_and_project_results_in_call_order() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), "alpha").unwrap();
    std::fs::write(dir.path().join("b"), "beta").unwrap();
    let store = execute(
        dir.path(),
        json!([
            call("one", "read_file", json!({"path":"a"})),
            call("two", "read_file", json!({"path":"b"})),
            call("three", "list_files", json!({"path":"."})),
            call("four", "glob", json!({"pattern":"*"})),
        ]),
        false,
    )
    .await;
    let events = store.events("s", 0, 1000).await.unwrap();
    let batch = events
        .iter()
        .find(|event| event.kind == "tool.parallel.started")
        .unwrap();
    assert_eq!(batch.data["concurrency"], 4);
    assert_eq!(
        batch.data["call_ids"],
        json!(["one", "two", "three", "four"])
    );
    let first_result = events
        .iter()
        .find(|event| event.kind == "tool.completed")
        .unwrap()
        .seq;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "tool.dispatched" && event.seq < first_result)
            .count(),
        4
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "post_tool_use")
            .count(),
        4
    );
    let history = store.history("s").await.unwrap();
    let results: Vec<&Value> = history
        .iter()
        .flat_map(|message| message.content.as_array().unwrap())
        .filter(|block| block["type"] == "tool_result")
        .collect();
    assert_eq!(
        results
            .iter()
            .map(|result| result["tool_use_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["one", "two", "three", "four"]
    );
    assert_eq!(
        serde_json::from_str::<Value>(results[0]["content"].as_str().unwrap()).unwrap()["text"],
        "alpha"
    );
    assert_eq!(
        serde_json::from_str::<Value>(results[1]["content"].as_str().unwrap()).unwrap()["text"],
        "beta"
    );
    assert!(results.iter().all(|result| result["is_error"] == false));
}

#[tokio::test]
async fn runtime_owned_session_reads_are_barriers_not_local_executor_batch_members() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), "alpha").unwrap();
    std::fs::write(dir.path().join("b"), "beta").unwrap();
    let store = execute(
        dir.path(),
        json!([
            call("file-a", "read_file", json!({"path":"a"})),
            call("history", "recall", json!({"query":"run tools"})),
            call("file-b", "read_file", json!({"path":"b"}))
        ]),
        false,
    )
    .await;
    let events = store.events("s", 0, 1000).await.unwrap();
    assert!(!events
        .iter()
        .any(|event| event.kind == "tool.parallel.started"));
    let history = store.history("s").await.unwrap();
    let results: Vec<_> = history
        .iter()
        .flat_map(|message| message.content.as_array().into_iter().flatten())
        .filter(|block| block["type"] == "tool_result")
        .collect();
    assert_eq!(results.len(), 3);
    assert!(results.iter().all(|block| block["is_error"] != true));
    let recalled: Value = serde_json::from_str(results[1]["content"].as_str().unwrap()).unwrap();
    assert!(!recalled["matches"].as_array().unwrap().is_empty());
}

/// `session_state` and `list_sessions` read this engine's ledger, not a file.
/// Both used to declare a read resource, so a turn that issued them together
/// batched them into the local executor, which does not know the names and
/// answered `tool is not available`; the TUI then painted an empty-result
/// summary over it. They are barriers now and run through the runtime.
#[tokio::test]
async fn session_state_and_peer_listing_are_barriers_not_local_executor_batch_members() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), "alpha").unwrap();
    let store = execute(
        dir.path(),
        json!([
            call("state", "session_state", json!({})),
            call("sessions", "list_sessions", json!({})),
            call("file-a", "read_file", json!({"path":"a"}))
        ]),
        false,
    )
    .await;
    let events = store.events("s", 0, 1000).await.unwrap();
    assert!(!events
        .iter()
        .any(|event| event.kind == "tool.parallel.started"));
    let history = store.history("s").await.unwrap();
    let results: Vec<_> = history
        .iter()
        .flat_map(|message| message.content.as_array().into_iter().flatten())
        .filter(|block| block["type"] == "tool_result")
        .collect();
    assert_eq!(results.len(), 3);
    assert!(
        results.iter().all(|block| block["is_error"] != true),
        "{results:?}"
    );
    let state: Value = serde_json::from_str(results[0]["content"].as_str().unwrap()).unwrap();
    assert!(state.get("todos").is_some(), "{state}");
    let peers: Value = serde_json::from_str(results[1]["content"].as_str().unwrap()).unwrap();
    assert!(peers.get("sessions").is_some(), "{peers}");
}

#[tokio::test]
async fn long_read_prefixes_keep_the_bounded_parallel_prefix_and_ordered_remainder() {
    let dir = tempfile::tempdir().unwrap();
    let calls: Vec<_> = (0..20)
        .map(|index| {
            let path = format!("file-{index}");
            std::fs::write(dir.path().join(&path), format!("value-{index}")).unwrap();
            call(&format!("read-{index}"), "read_file", json!({"path":path}))
        })
        .collect();
    let store = execute(dir.path(), json!(calls), false).await;
    let events = store.events("s", 0, 1000).await.unwrap();
    let batch = events
        .iter()
        .find(|event| event.kind == "tool.parallel.started")
        .unwrap();
    assert_eq!(batch.data["call_ids"].as_array().unwrap().len(), 16);
    assert_eq!(batch.data["concurrency"], 4);
    let history = store.history("s").await.unwrap();
    let results: Vec<_> = history
        .iter()
        .flat_map(|message| message.content.as_array().into_iter().flatten())
        .filter(|block| block["type"] == "tool_result")
        .collect();
    assert_eq!(results.len(), 20);
    for (index, result) in results.iter().enumerate() {
        assert_eq!(result["tool_use_id"], format!("read-{index}"));
        assert!(result["is_error"] != true);
    }
}

#[tokio::test]
async fn mixed_turn_keeps_write_then_read_barrier() {
    let dir = tempfile::tempdir().unwrap();
    let store = execute(
        dir.path(),
        json!([
            call(
                "write",
                "write_file",
                json!({"path":"a","text":"created","expected_sha256":null})
            ),
            call("read", "read_file", json!({"path":"a"})),
        ]),
        false,
    )
    .await;
    let events = store.events("s", 0, 1000).await.unwrap();
    assert!(!events
        .iter()
        .any(|event| event.kind == "tool.parallel.started"));
    let first_result = events
        .iter()
        .find(|event| event.kind == "tool.completed")
        .unwrap()
        .seq;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "tool.dispatched" && event.seq < first_result)
            .count(),
        1
    );
    let history = store.history("s").await.unwrap();
    assert!(history
        .iter()
        .any(|message| message.content.to_string().contains("created")));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a")).unwrap(),
        "created"
    );
}

#[tokio::test]
async fn denied_read_keeps_policy_result_and_serial_admission() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), "secret").unwrap();
    std::fs::write(dir.path().join("b"), "public").unwrap();
    let store = execute(
        dir.path(),
        json!([
            call("one", "read_file", json!({"path":"a"})),
            call("two", "read_file", json!({"path":"b"})),
        ]),
        true,
    )
    .await;
    let events = store.events("s", 0, 1000).await.unwrap();
    assert!(!events
        .iter()
        .any(|event| event.kind == "tool.parallel.started"));
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "tool.dispatched")
            .count(),
        1
    );
    let history = store.history("s").await.unwrap();
    assert!(!history
        .iter()
        .any(|message| message.content.to_string().contains("secret")));
    assert!(history
        .iter()
        .any(|message| message.content.to_string().contains("permission denied")));
}

#[tokio::test]
async fn batched_reads_settle_and_report_the_identical_bound_without_stopping_the_run() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), "same").unwrap();
    let store = execute(
        dir.path(),
        json!((0..6)
            .map(|index| call(&format!("read{index}"), "read_file", json!({"path":"a"})))
            .collect::<Vec<_>>()),
        false,
    )
    .await;
    let events = store.events("s", 0, 1000).await.unwrap();
    assert!(events.iter().any(|event| event.kind == "loop.detected"));
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "tool.dispatched")
            .count(),
        6
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "tool.completed")
            .count(),
        6
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "post_tool_use")
            .count(),
        6
    );
    assert!(!events.iter().any(|event| event.kind == "tool.unknown"));
}

#[tokio::test]
async fn cancellation_settles_every_dispatched_read_without_unknown_results() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::write(workspace.join("a"), "alpha").unwrap();
    std::fs::write(workspace.join("b"), "beta").unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let runtime = Runtime::with_policy(
        store.clone(),
        Arc::new(Batch(json!([
            call("one", "read_file", json!({"path":"a"})),
            call("two", "read_file", json!({"path":"b"}))
        ]))),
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
                session_id: "reader".into(),
                input_id: "one".into(),
                prompt: "read".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    // Cancel as soon as both reads are admitted; settlement must still
    // complete for every dispatched call regardless of the race outcome.
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if store
                .events("reader", 0, 1000)
                .await
                .unwrap()
                .iter()
                .filter(|event| event.kind == "tool.dispatched")
                .count()
                == 2
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    let cancelled =
        tokio::time::timeout(std::time::Duration::from_secs(5), runtime.cancel("reader"))
            .await
            .unwrap()
            .unwrap();
    assert!(cancelled);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if store
                .events("reader", 0, 1000)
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
    let events = store.events("reader", 0, 1000).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "tool.dispatched")
            .count(),
        2
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "tool.completed")
            .count(),
        2
    );
    assert!(!events.iter().any(|event| event.kind == "tool.unknown"));
    assert!(events
        .iter()
        .any(|event| event.kind == "run.finished" && event.data["reason"] == "interrupted"));
    runtime.shutdown().await;
}

#[tokio::test]
async fn batch_membership_follows_declarations_not_names() {
    // read_image declares a read resource like its siblings, so the scheduler
    // admits it by declaration; the batch event names what each member reads.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), "alpha").unwrap();
    let store = execute(
        dir.path(),
        json!([
            call("one", "read_file", json!({"path":"a"})),
            call("two", "read_image", json!({"path":"a"})),
        ]),
        false,
    )
    .await;
    let events = store.events("s", 0, 1000).await.unwrap();
    let batch = events
        .iter()
        .find(|event| event.kind == "tool.parallel.started")
        .unwrap();
    assert_eq!(batch.data["call_ids"], json!(["one", "two"]));
    let resources = batch.data["resources"].as_array().unwrap();
    assert_eq!(resources.len(), 2);
    assert!(resources
        .iter()
        .all(|resource| !resource.as_str().unwrap_or_default().is_empty()));
}

#[tokio::test]
async fn a_declared_write_conflicts_with_the_batch_and_stays_serial() {
    // A write in the same turn conflicts with everything: the whole turn
    // settles serially and no batch is announced.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), "alpha").unwrap();
    let store = execute(
        dir.path(),
        json!([
            call("one", "read_file", json!({"path":"a"})),
            call("two", "write_file", json!({"path":"z","content":"z"})),
        ]),
        false,
    )
    .await;
    let events = store.events("s", 0, 1000).await.unwrap();
    assert!(!events
        .iter()
        .any(|event| event.kind == "tool.parallel.started"));
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "tool.completed")
            .count(),
        2
    );
}

#[tokio::test]
async fn partitions_a_mixed_turn_into_a_read_prefix_and_a_serial_tail() {
    // Two declared reads lead the turn and batch; the write ends the prefix.
    // The tail settles serially in request order, so the read after the write
    // observes the written file.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), "alpha").unwrap();
    let store = execute(
        dir.path(),
        json!([
            call("one", "read_file", json!({"path":"a"})),
            call("two", "read_file", json!({"path":"a"})),
            call(
                "three",
                "write_file",
                json!({"path":"b","text":"written","expected_sha256":null})
            ),
            call("four", "read_file", json!({"path":"b"})),
        ]),
        false,
    )
    .await;
    let events = store.events("s", 0, 1000).await.unwrap();
    let batch = events
        .iter()
        .find(|event| event.kind == "tool.parallel.started")
        .unwrap();
    assert_eq!(batch.data["call_ids"], json!(["one", "two"]));
    // The settlement order keeps the barrier: the trailing read ran after the
    // write completed. The events vector is seq-ordered, so positions are the
    // settlement order.
    let completed: Vec<String> = events
        .iter()
        .filter(|event| event.kind == "tool.completed")
        .map(|event| {
            event.data["call_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    let tail = |id: &str| {
        completed
            .iter()
            .position(|call| call.ends_with(&format!("/{id}")))
            .unwrap_or_else(|| panic!("{id} never settled"))
    };
    assert!(
        tail("three") < tail("four"),
        "the write must settle before the read that follows it"
    );
    let history = store.history("s").await.unwrap();
    let result = history
        .iter()
        .flat_map(|message| message.content.as_array().unwrap())
        .find(|block| block["type"] == "tool_result" && block["tool_use_id"] == "four")
        .unwrap();
    assert_eq!(result["is_error"], false);
    assert_eq!(
        serde_json::from_str::<Value>(result["content"].as_str().unwrap()).unwrap()["text"],
        "written"
    );
}

#[tokio::test]
async fn batched_reads_report_observed_peak_concurrency_above_one() {
    // The started event only declares a bound. The finished event must show
    // reads genuinely in flight together — the offline stand-in for a
    // wall-clock overlap measurement, so RwLock-style admission never passes.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), "alpha").unwrap();
    std::fs::write(dir.path().join("b"), "beta").unwrap();
    let store = execute(
        dir.path(),
        json!([
            call("one", "read_file", json!({"path":"a"})),
            call("two", "read_file", json!({"path":"b"})),
            call("three", "list_files", json!({"path":"."})),
            call("four", "glob", json!({"pattern":"*"})),
        ]),
        false,
    )
    .await;
    let events = store.events("s", 0, 1000).await.unwrap();
    let started = events
        .iter()
        .find(|event| event.kind == "tool.parallel.started")
        .unwrap();
    let finished = events
        .iter()
        .find(|event| event.kind == "tool.parallel.finished")
        .unwrap();
    assert!(started.seq < finished.seq);
    assert_eq!(finished.data["admitted"], 4);
    assert_eq!(finished.data["concurrency"], 4);
    assert!(
        finished.data["peak_in_flight"].as_u64().unwrap() >= 2,
        "batch admitted four reads but never observed two in flight: {}",
        finished.data["peak_in_flight"]
    );
}

#[tokio::test]
async fn overlapping_write_targets_settle_in_request_order_deterministically() {
    // Two writes to the same path conflict. Neither may race: the turn has no
    // batch, both writes settle in request order, and the last write wins.
    let dir = tempfile::tempdir().unwrap();
    let store = execute(
        dir.path(),
        json!([
            call(
                "one",
                "write_file",
                json!({"path":"a","text":"first","expected_sha256":null})
            ),
            call(
                "two",
                "write_file",
                json!({"path":"a","text":"second","expected_sha256":sha("first")})
            ),
            call("three", "read_file", json!({"path":"a"})),
        ]),
        false,
    )
    .await;
    let events = store.events("s", 0, 1000).await.unwrap();
    assert!(!events.iter().any(
        |event| event.kind == "tool.parallel.started" || event.kind == "tool.parallel.finished"
    ));
    let completed: Vec<String> = events
        .iter()
        .filter(|event| event.kind == "tool.completed")
        .map(|event| {
            event.data["call_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    let settled = |id: &str| {
        completed
            .iter()
            .position(|call| call.ends_with(&format!("/{id}")))
            .unwrap_or_else(|| panic!("{id} never settled"))
    };
    assert!(settled("one") < settled("two") && settled("two") < settled("three"));
    let history = store.history("s").await.unwrap();
    let results: Vec<&Value> = history
        .iter()
        .flat_map(|message| message.content.as_array().unwrap())
        .filter(|block| block["type"] == "tool_result")
        .collect();
    assert_eq!(
        results
            .iter()
            .map(|result| result["tool_use_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["one", "two", "three"]
    );
    assert!(results
        .iter()
        .take(2)
        .all(|result| result["is_error"] == false));
    assert_eq!(
        serde_json::from_str::<Value>(results[2]["content"].as_str().unwrap()).unwrap()["text"],
        "second"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a")).unwrap(),
        "second"
    );
}

#[tokio::test]
async fn an_undeclared_call_ends_the_declared_read_prefix() {
    // Membership is the declaration, so the batch stops at the first call it
    // cannot admit; the unknown call settles serially behind the reads.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), "alpha").unwrap();
    std::fs::write(dir.path().join("b"), "beta").unwrap();
    let store = execute(
        dir.path(),
        json!([
            call("one", "read_file", json!({"path":"a"})),
            call("two", "read_file", json!({"path":"b"})),
            call("three", "totally_unknown", json!({})),
        ]),
        false,
    )
    .await;
    let events = store.events("s", 0, 1000).await.unwrap();
    let batch = events
        .iter()
        .find(|event| event.kind == "tool.parallel.started")
        .unwrap();
    assert_eq!(batch.data["call_ids"], json!(["one", "two"]));
    assert_eq!(batch.data["concurrency"], 4);
    let finished = events
        .iter()
        .find(|event| event.kind == "tool.parallel.finished")
        .unwrap();
    assert_eq!(finished.data["admitted"], 2);
    let unknown = events
        .iter()
        .find(|event| {
            event.kind == "tool.completed"
                && event.data["call_id"]
                    .as_str()
                    .is_some_and(|call| call.ends_with("/three"))
        })
        .unwrap();
    assert_eq!(unknown.data["is_error"], true);
    let history = store.history("s").await.unwrap();
    let results: Vec<&Value> = history
        .iter()
        .flat_map(|message| message.content.as_array().unwrap())
        .filter(|block| block["type"] == "tool_result")
        .collect();
    assert_eq!(
        results
            .iter()
            .map(|result| result["tool_use_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["one", "two", "three"]
    );
    assert!(results[2]["is_error"] == true);
}
