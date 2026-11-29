use miao_engine::store::Store;
use serde_json::json;

async fn admitted(store: &Store, session: &str) {
    store
        .admit(miao_engine::protocol::Input {
            agent_references: Default::default(),
            command: None,
            session_id: session.into(),
            input_id: format!("seed-{session}"),
            prompt: "task".into(),
            delivery: miao_engine::protocol::Delivery::Steer,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_fallback_turn_keeps_its_usage_and_names_what_failed_first() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("engine.db")).await.unwrap();
    admitted(&store, "fb").await;

    // A recorded fallback carries the routing record beside the billed axes.
    // The axes must stay at the top level: a wrapper would zero the report.
    store
        .record(
            "fb",
            "usage",
            json!({
                "run_id":"r1","step":0,
                "usage":{"inputTokens":4000,"outputTokens":20,"cacheReadInputTokens":1000,
                         "routing":{"identity":{"protocol":"anthropic","model":"backup"},
                                    "route":"fallback",
                                    "fallback_reason":"provider HTTP 429 Too Many Requests",
                                    "http_attempts":1}},
                "model":"backup",
                "fallback":{"identity":{"protocol":"anthropic","model":"backup"},
                            "route":"fallback",
                            "fallback_reason":"provider HTTP 429 Too Many Requests",
                            "http_attempts":1},
            }),
        )
        .await
        .unwrap();

    let report = store.usage_report("fb").await.unwrap();
    assert_eq!(report["tokens"]["input"], json!(4000));
    assert_eq!(report["tokens"]["cacheRead"], json!(1000));
    assert_eq!(report["fallbacks"]["turns"], json!(1));
    assert_eq!(report["fallbacks"]["byCause"]["rate-limit"], json!(1));
    assert_eq!(report["fallbacks"]["last"]["cause"], json!("rate-limit"));
    assert_eq!(report["fallbacks"]["last"]["model"], json!("backup"));
}
