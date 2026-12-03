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
struct WriteThenReads {
    turns: Mutex<usize>,
}

#[async_trait]
impl Provider for WriteThenReads {
    async fn stream(
        &self,
        _: ModelRequest,
        _: tokio::sync::mpsc::Sender<Value>,
        _: CancellationToken,
    ) -> Result<Reply, ProviderError> {
        let mut turns = self.turns.lock().unwrap();
        let turn = *turns;
        *turns += 1;
        drop(turns);
        if turn == 0 {
            return Ok(Reply {
                content: json!([
                    {"type":"tool_use","id":"w1","name":"write_file","input":{"path":"x.txt","text":"fresh","expected_sha256":null}},
                    {"type":"tool_use","id":"r1","name":"read_file","input":{"path":"x.txt"}},
                    {"type":"tool_use","id":"r2","name":"read_file","input":{"path":"a.txt"}},
                    {"type":"tool_use","id":"r3","name":"read_file","input":{"path":"b.txt"}}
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

#[tokio::test]
async fn non_prefix_reads_after_a_write_barrier_run_as_a_parallel_wave() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::write(workspace.join("a.txt"), "alpha").unwrap();
    std::fs::write(workspace.join("b.txt"), "beta").unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    let runtime = Runtime::with_policy(
        store.clone(),
        Arc::new(WriteThenReads::default()),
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
                session_id: "s-pool".into(),
                input_id: "u1".into(),
                prompt: "write x then read x, a, b".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if store
                .events("s-pool", 0, 500)
                .await
                .unwrap()
                .iter()
                .any(|e| e.kind == "run.finished")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("run finished");
    runtime.shutdown().await;

    let events = store.events("s-pool", 0, 500).await.unwrap();
    let started = events
        .iter()
        .find(|e| e.kind == "tool.parallel.started")
        .expect("post-write read wave must emit tool.parallel.started");
    assert_eq!(started.data["call_ids"], json!(["r1", "r2", "r3"]));
    let finished = events
        .iter()
        .find(|e| e.kind == "tool.parallel.finished")
        .expect("post-write read wave must emit tool.parallel.finished");
    assert_eq!(finished.data["admitted"], json!(3));
    assert!(
        finished.data["peak_in_flight"].as_u64().unwrap_or(0) >= 2,
        "expected concurrent execution in wave: {finished:?}"
    );
    // Verify r1 observed the freshly written content from w1 (write barrier respected).
    let history = store.history("s-pool").await.unwrap();
    let history_json = serde_json::to_string(&history).unwrap();
    assert!(
        history_json.contains("fresh"),
        "r1 must see write_file output after barrier: {history_json}"
    );
}
