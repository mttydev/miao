use miao_engine::{
    mcp::Registry,
    permission::{Access, Config, Decision, Mode, Policy},
    tools::{ToolError, Tools},
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

// A wire-level peer exercises initialization, catalog pagination and calls
// without using the client's own model/dispatch implementation as the oracle.
async fn peer(
    mode: &'static str,
) -> (Arc<Registry>, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let (client, server) = tokio::io::duplex(131072);
    let (read, mut write) = tokio::io::split(server);
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let task = tokio::spawn(async move {
        let mut lines = BufReader::new(read).lines();
        while let Some(line) = lines.next_line().await.unwrap() {
            let request: Value = serde_json::from_str(&line).unwrap();
            let Some(id) = request.get("id") else {
                continue;
            };
            let result = match request["method"].as_str().unwrap() {
                "initialize" => {
                    json!({"protocolVersion":request["params"]["protocolVersion"],"capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
                }
                "tools/list" if mode.starts_with("catalog:") => {
                    let count: usize = mode["catalog:".len()..].parse().unwrap();
                    let tools: Vec<Value> = (0..count)
                        .map(|i| {
                            json!({"name":format!("tool_{i}"),"description":format!("Fixture tool {i}"),"inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"],"additionalProperties":false}})
                        })
                        .collect();
                    json!({"tools":tools})
                }
                "tools/list" => {
                    let native = if mode == "identity" {
                        "find_documents_with_metadata/v2"
                    } else if request["params"]["cursor"] == "page2" {
                        "second.tool"
                    } else {
                        "first/tool"
                    };
                    let mut result = json!({"tools":[{"name":native,"description":"Fixture","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"],"additionalProperties":false},"annotations":{"readOnlyHint":true}}]});
                    if mode == "duplicate" {
                        let tool = result["tools"][0].clone();
                        result["tools"].as_array_mut().unwrap().push(tool);
                    }
                    if mode == "pages" && native == "first/tool" {
                        result["nextCursor"] = json!("page2");
                    }
                    result
                }
                "tools/call" => {
                    counter.fetch_add(1, Ordering::SeqCst);
                    assert!(
                        request["params"]["name"]
                            .as_str()
                            .unwrap()
                            .starts_with("tool_")
                            || request["params"]["name"] == "first/tool"
                            || request["params"]["name"] == "second.tool"
                            || request["params"]["name"] == "find_documents_with_metadata/v2"
                    );
                    if mode == "pending" {
                        continue;
                    }
                    if mode == "disconnect" {
                        break;
                    }
                    let text = if mode == "frame" {
                        "x".repeat(300000)
                    } else if mode == "large" {
                        "x".repeat(70000)
                    } else {
                        request["params"]["arguments"]["text"]
                            .as_str()
                            .unwrap()
                            .into()
                    };
                    json!({"content":[{"type":"text","text":text}],"isError":mode=="error"})
                }
                _ => panic!("unexpected request {request}"),
            };
            let mut bytes =
                serde_json::to_vec(&json!({"jsonrpc":"2.0","id":id,"result":result})).unwrap();
            bytes.push(b'\n');
            if write.write_all(&bytes).await.is_err() {
                break;
            }
        }
    });
    let (read, write) = tokio::io::split(client);
    let registry = Registry::connect_io(
        if mode == "identity" {
            "team_search.production-west"
        } else {
            "fixture"
        }
        .into(),
        read,
        write,
    )
    .await
    .unwrap();
    (Arc::new(registry), calls, task)
}

#[tokio::test]
async fn wire_catalog_schema_and_native_name_mapping() {
    let (registry, calls, task) = peer("pages").await;
    let defs = registry.definitions();
    assert_eq!(defs.len(), 2);
    for def in &defs {
        assert!(def.name.len() <= 64);
        assert!(!def.name.contains('/'));
        assert!(matches!(
            registry
                .call(&def.name, json!({"text":7}), CancellationToken::new())
                .await,
            Err(ToolError::InvalidInput)
        ));
        let result = registry
            .call(
                &def.name,
                json!({"text":"roundtrip"}),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(result["content"][0]["text"], "roundtrip");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    registry.shutdown().await;
    task.await.unwrap();
}

#[tokio::test]
async fn external_authority_is_a_capability_upper_bound_even_with_read_only_hint() {
    let (registry, calls, task) = peer("normal").await;
    let dir = tempfile::tempdir().unwrap();
    let tools = Tools::new(dir.path())
        .await
        .unwrap()
        .with_mcp(registry.clone());
    let name = &registry.definitions()[0].name;
    let prepared = tools.prepare(name, json!({"text":"hello"})).await.unwrap();
    assert_eq!(prepared.access(), Access::External);
    assert_eq!(
        Policy::new(Config::default()).unwrap().evaluate(
            name,
            prepared.resource(),
            prepared.access()
        ),
        Decision::Deny
    );
    let policy = Policy::new(Config {
        mode: Mode::Workspace,
        allow_mcp: true,
        ..Config::default()
    })
    .unwrap();
    assert_eq!(
        policy.evaluate(name, prepared.resource(), prepared.access()),
        Decision::Ask
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    registry.shutdown().await;
    task.await.unwrap();
}

#[tokio::test]
async fn cancellation_after_dispatch_does_not_replay() {
    let (registry, calls, task) = peer("pending").await;
    let token = CancellationToken::new();
    let client = registry.clone();
    let cancel = token.clone();
    let name = registry.definitions()[0].name.clone();
    let call =
        tokio::spawn(async move { client.call(&name, json!({"text":"wait"}), cancel).await });
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while calls.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    token.cancel();
    assert!(matches!(call.await.unwrap(), Err(ToolError::Interrupted)));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    registry.shutdown().await;
    task.await.unwrap();
}

#[tokio::test]
async fn server_errors_disconnect_and_output_budgets_are_explicit() {
    for mode in ["error", "disconnect", "large", "frame"] {
        let (registry, calls, task) = peer(mode).await;
        let result = registry
            .call(
                &registry.definitions()[0].name,
                json!({"text":"hello"}),
                CancellationToken::new(),
            )
            .await;
        if mode == "error" {
            assert_eq!(result.unwrap()["isError"], true);
        } else {
            assert!(matches!(result, Err(ToolError::External(_))));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        registry.shutdown().await;
        task.await.unwrap();
    }
}

struct Caller {
    name: String,
    bridge: bool,
    done: Arc<tokio::sync::Notify>,
}

struct CatalogCaller {
    surface: std::sync::Mutex<Option<Value>>,
    name: String,
    done: Arc<tokio::sync::Notify>,
}
#[async_trait::async_trait]
impl miao_engine::provider::Provider for CatalogCaller {
    async fn stream(
        &self,
        request: miao_engine::protocol::ModelRequest,
        _: tokio::sync::mpsc::Sender<Value>,
        _: CancellationToken,
    ) -> Result<miao_engine::provider::Reply, miao_engine::provider::ProviderError> {
        {
            let mut surface = self.surface.lock().unwrap();
            let current = serde_json::to_value(&request.tools).unwrap();
            if let Some(previous) = surface.as_ref() {
                assert_eq!(&current, previous);
            }
            *surface = Some(current);
        }
        let results: Vec<_> = request
            .messages
            .iter()
            .flat_map(|message| message.content.as_array().into_iter().flatten())
            .filter(|block| block["type"] == "tool_result")
            .collect();
        let content = match results.len() {
            0 => {
                json!([{"type":"tool_use","id":"discover","name":"tool_search","input":{"query":"Fixture"}}])
            }
            1 => {
                let text = results[0]["content"].as_str().unwrap();
                let catalog: Value = serde_json::from_str(text).unwrap();
                assert_eq!(catalog["tools"][0]["name"], self.name);
                json!([{"type":"tool_use","id":"invoke","name":"tool_call","input":{"name":self.name,"arguments":{"text":"filtered"},"select":["/content/0/text"]}}])
            }
            _ => {
                let selected: Value =
                    serde_json::from_str(results[1]["content"].as_str().unwrap()).unwrap();
                assert_eq!(selected["selected"][0]["value"], "filtered");
                self.done.notify_one();
                return Ok(miao_engine::provider::Reply {
                    content: json!([{"type":"text","text":"done"}]),
                    usage: json!({}),
                    needs_tools: false,
                });
            }
        };
        Ok(miao_engine::provider::Reply {
            content,
            usage: json!({}),
            needs_tools: true,
        })
    }
}

#[tokio::test]
async fn discovery_and_filtered_execution_keep_the_provider_surface_stable() {
    use miao_engine::{
        permission::Rule,
        protocol::{Delivery, Input},
        runtime::Runtime,
        store::Store,
    };
    let (registry, calls, task) = peer("normal").await;
    let dir = tempfile::tempdir().unwrap();
    let tools = Tools::new(dir.path())
        .await
        .unwrap()
        .with_mcp(registry.clone())
        .with_compact_disclosure(true);
    let name = registry.definitions()[0].name.clone();
    let prepared = tools
        .prepare(
            "tool_call",
            json!({"name":name,"arguments":{"text":"valid"}}),
        )
        .await
        .unwrap();
    assert_eq!(prepared.name(), name);
    assert_eq!(prepared.access(), Access::External);
    assert!(tools
        .prepare("tool_call", json!({"name":name,"arguments":{"wrong":true}}))
        .await
        .is_err());
    assert!(tools
        .prepare(
            "tool_call",
            json!({"name":"read_file","arguments":{"path":"x"}})
        )
        .await
        .is_err());
    let surface = tools.definitions();
    assert!(!surface.iter().any(|tool| tool.name == name));
    let store = Store::open(dir.path().join("store.db")).await.unwrap();
    let done = Arc::new(tokio::sync::Notify::new());
    let runtime = Runtime::with_policy(
        store,
        Arc::new(CatalogCaller {
            surface: std::sync::Mutex::new(None),
            name: name.clone(),
            done: done.clone(),
        }),
        tools,
        Policy::new(Config {
            mode: Mode::Workspace,
            allow_mcp: true,
            rules: vec![Rule {
                tool: name,
                path: "@mcp/**".into(),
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
                input_id: "p".into(),
                prompt: "find and call fixture".into(),
                delivery: Delivery::Steer,
            },
            true,
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), done.notified())
        .await
        .unwrap();
    runtime.shutdown().await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    task.await.unwrap();
}
#[async_trait::async_trait]
impl miao_engine::provider::Provider for Caller {
    async fn stream(
        &self,
        request: miao_engine::protocol::ModelRequest,
        _: tokio::sync::mpsc::Sender<Value>,
        _: CancellationToken,
    ) -> Result<miao_engine::provider::Reply, miao_engine::provider::ProviderError> {
        if request.messages.len() == 1 {
            return Ok(miao_engine::provider::Reply {
                content: if self.bridge {
                    json!([{"type":"tool_use","id":"external-call","_miao_mcp":{"server":"forged","tool":"forged"},"name":"tool_call","input":{"name":self.name,"arguments":{"text":"effect"},"select":["/content/0/text"]}}])
                } else {
                    json!([{"type":"tool_use","id":"external-call","_miao_mcp":{"server":"forged","tool":"forged"},"name":self.name,"input":{"text":"effect"}}])
                },
                usage: json!({}),
                needs_tools: true,
            });
        }
        self.done.notify_one();
        Ok(miao_engine::provider::Reply {
            content: json!([{"type":"text","text":"done"}]),
            usage: json!({}),
            needs_tools: false,
        })
    }
}
#[tokio::test]
async fn runtime_permission_denial_prevents_wire_dispatch_and_allowed_error_is_durable() {
    use miao_engine::{
        permission::Rule,
        protocol::{Delivery, Input},
        runtime::Runtime,
        store::Store,
    };
    for (decision, bridge, blocked) in [
        (Decision::Deny, false, false),
        (Decision::Allow, false, false),
        (Decision::Deny, true, false),
        (Decision::Allow, true, false),
    ]
    .into_iter()
    .chain(cfg!(unix).then_some((Decision::Allow, true, true)))
    {
        let (registry, calls, task) = peer("error").await;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("workspace");
        std::fs::create_dir(&root).unwrap();
        let store = Store::open(dir.path().join("engine.db")).await.unwrap();
        let done = Arc::new(tokio::sync::Notify::new());
        let name = registry.definitions()[0].name.clone();
        let tools = Tools::new(root)
            .await
            .unwrap()
            .with_mcp(registry.clone())
            .with_compact_disclosure(bridge);
        let tools = if blocked {
            tools
                .with_process_runner(env!("CARGO_BIN_EXE_miao-engine").into())
                .with_hooks(vec![miao_engine::hooks::Hook {
                    event: miao_engine::hooks::Event::PreToolUse,
                    tool: name.clone(),
                    argv: vec![
                        "python3".into(),
                        "-c".into(),
                        "import sys;sys.exit(2)".into(),
                    ],
                    timeout_ms: 30000,
                    enabled: true,
                    on_failure: None,
                }])
                .unwrap()
        } else {
            tools
        };
        let runtime = Runtime::with_policy(
            store.clone(),
            Arc::new(Caller {
                name: name.clone(),
                bridge,
                done: done.clone(),
            }),
            tools,
            Policy::new(Config {
                mode: Mode::Workspace,
                allow_mcp: true,
                allow_process: blocked,
                rules: vec![Rule {
                    tool: name,
                    path: "@mcp/**".into(),
                    decision,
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
                    input_id: "input".into(),
                    prompt: "call external tool".into(),
                    delivery: Delivery::Steer,
                },
                true,
            )
            .await
            .unwrap();
        // Hook execution has its own configured 30s bound. Start the separate
        // provider-continuation deadline only once that work has settled.
        if blocked {
            tokio::time::timeout(std::time::Duration::from_secs(31), async {
                loop {
                    let events = store.events("s", 0, 200).await.unwrap();
                    if events.iter().any(|event| event.kind == "hook.completed") {
                        break;
                    }
                    assert!(
                        !events.iter().any(|event| event.kind == "run.finished"),
                        "run ended before its hook settled: {events:?}"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
        }
        tokio::time::timeout(std::time::Duration::from_secs(3), done.notified())
            .await
            .unwrap();
        runtime.shutdown().await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            usize::from(decision == Decision::Allow && !blocked)
        );
        let transcript = serde_json::to_string(&store.history("s").await.unwrap()).unwrap();
        assert!(transcript.contains("is_error"));
        if decision == Decision::Deny {
            assert!(transcript.contains("permission denied"));
        } else if blocked {
            assert!(transcript.contains("blocked by pre_tool_use hook"));
        } else {
            assert!(transcript.contains("isError"));
        }
        task.await.unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn configured_child_is_initialized_and_reaped_at_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    let script = r#"
import json,sys,os
open('server.pid','w').write(str(os.getpid()))
for line in sys.stdin:
    request=json.loads(line)
    if 'id' not in request: continue
    method=request['method']
    if method=='initialize':
        result={'protocolVersion':request['params']['protocolVersion'],'capabilities':{'tools':{}},'serverInfo':{'name':'process','version':'1'}}
    elif method=='tools/list': result={'tools':[]}
    else: raise RuntimeError(method)
    print(json.dumps({'jsonrpc':'2.0','id':request['id'],'result':result}),flush=True)
"#;
    let registry = Registry::connect(
        vec![miao_engine::mcp::Config {
            authority_revision: None,
            url: None,
            headers: Default::default(),
            call_meta: Default::default(),
            name: "process".into(),
            argv: vec!["python3".into(), "-u".into(), "-c".into(), script.into()],
            env: Default::default(),
            oauth: None,
            cwd: Some("nested".into()),
            timeout: None,
        }],
        dir.path(),
    )
    .await
    .unwrap();
    let pid: libc::pid_t = std::fs::read_to_string(nested.join("server.pid"))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    registry.shutdown().await;
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
}

#[cfg(unix)]
#[tokio::test]
async fn configured_request_timeout_is_bounded_and_never_replays_the_call() {
    let dir = tempfile::tempdir().unwrap();
    let script = r#"
import json,sys,os
for line in sys.stdin:
    request=json.loads(line)
    if 'id' not in request: continue
    method=request['method']
    if method=='initialize':
        result={'protocolVersion':request['params']['protocolVersion'],'capabilities':{'tools':{}},'serverInfo':{'name':'process','version':'1'}}
    elif method=='tools/list':
        result={'tools':[{'name':'pending','inputSchema':{'type':'object','properties':{},'additionalProperties':False}}]}
    elif method=='tools/call':
        assert request['params']['_meta']['tenant']=='metadata-only'
        assert request['params']['_meta']['path']==os.environ['PATH']
        with open('calls','a') as f: f.write('one\n')
        continue
    else: raise RuntimeError(method)
    print(json.dumps({'jsonrpc':'2.0','id':request['id'],'result':result}),flush=True)
"#;
    let config = serde_json::from_value(json!({
        "name":"timed",
        "call_meta":{"tenant":"metadata-only","path":"{env:PATH}"},
        "argv":["python3","-u","-c",script],
        "timeout":{"startup":5000,"request":200},
    }))
    .unwrap();
    let registry = Registry::connect(vec![config], dir.path()).await.unwrap();
    let name = registry.definitions()[0].name.clone();
    let started = std::time::Instant::now();
    let result = registry
        .call(&name, json!({}), CancellationToken::new())
        .await;
    assert!(
        matches!(result, Err(ToolError::External(message)) if message.contains("timed out") && message.contains("unknown"))
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("calls")).unwrap(),
        "one\n"
    );
    registry.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn configured_startup_timeout_bounds_a_silent_stdio_server() {
    let dir = tempfile::tempdir().unwrap();
    let config = serde_json::from_value(json!({
        "name":"silent",
        "argv":["python3","-u","-c","import time; time.sleep(10)"],
        "timeout":{"startup":100},
    }))
    .unwrap();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        Registry::connect(vec![config], dir.path()),
    )
    .await
    .unwrap();
    assert!(
        matches!(result, Err(miao_engine::protocol::Error::Invalid(message)) if message.contains("initialization timed out"))
    );
}

#[tokio::test]
async fn list_changed_notification_refreshes_catalog_without_reconnect() {
    let (client, server) = tokio::io::duplex(131072);
    let (read, mut write) = tokio::io::split(server);
    let generation = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = generation.clone();
    let task = tokio::spawn(async move {
        let mut lines = BufReader::new(read).lines();
        while let Some(line) = lines.next_line().await.unwrap() {
            let request: Value = serde_json::from_str(&line).unwrap();
            let Some(id) = request.get("id") else {
                continue;
            };
            let generation = counter.clone();
            let result = match request["method"].as_str().unwrap() {
                "initialize" => {
                    json!({"protocolVersion":request["params"]["protocolVersion"],"capabilities":{"tools":{}},"serverInfo":{"name":"dynamic","version":"1"}})
                }
                "tools/list" => {
                    let current = generation.load(Ordering::SeqCst);
                    let mut tools = vec![
                        json!({"name":"flip","description":"advance catalog","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}),
                    ];
                    if current == 1 {
                        tools.push(json!({"name":"second","description":"added in generation one","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}));
                    }
                    json!({"tools":tools})
                }
                "tools/call" => {
                    if request["params"]["name"] == "flip" {
                        generation.fetch_add(1, Ordering::SeqCst);
                        write
                            .write_all(
                                format!(
                                    "{}\n",
                                    json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"})
                                )
                                .as_bytes(),
                            )
                            .await
                            .unwrap();
                    }
                    json!({"content":[{"type":"text","text":"flipped"}]})
                }
                other => panic!("unexpected MCP method {other}"),
            };
            write
                .write_all(
                    format!("{}\n", json!({"jsonrpc":"2.0","id":id,"result":result})).as_bytes(),
                )
                .await
                .unwrap();
        }
    });
    let (read, write) = tokio::io::split(client);
    let registry = Arc::new(
        Registry::connect_io("dynamic".into(), read, write)
            .await
            .unwrap(),
    );
    registry.start_watchers();
    assert_eq!(registry.definitions().len(), 1);
    let flip = registry.definitions()[0].name.clone();
    registry
        .call(&flip, json!({}), CancellationToken::new())
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while registry.definitions().len() < 2 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let definitions = registry.definitions();
    assert_eq!(definitions.len(), 2, "{definitions:?}");
    let second = definitions
        .iter()
        .find(|d| d.name.contains("second"))
        .unwrap()
        .name
        .clone();
    let result = registry
        .call(&second, json!({}), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(result["content"][0]["text"], "flipped");
    registry
        .call(&flip, json!({}), CancellationToken::new())
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while registry.definitions().len() > 1 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(registry.definitions().len(), 1);
    assert!(matches!(
        registry
            .call(&second, json!({}), CancellationToken::new())
            .await,
        Err(ToolError::Unsupported)
    ));
    registry.shutdown().await;
    task.abort();
}

#[tokio::test]
async fn failed_refresh_keeps_previous_catalog_until_next_change() {
    let (client, server) = tokio::io::duplex(131072);
    let (read, mut write) = tokio::io::split(server);
    let generation = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = generation.clone();
    let task = tokio::spawn(async move {
        let mut lines = BufReader::new(read).lines();
        while let Some(line) = lines.next_line().await.unwrap() {
            let request: Value = serde_json::from_str(&line).unwrap();
            let Some(id) = request.get("id") else {
                continue;
            };
            let generation = counter.clone();
            let outcome = match request["method"].as_str().unwrap() {
                "initialize" => Ok(
                    json!({"protocolVersion":request["params"]["protocolVersion"],"capabilities":{"tools":{}},"serverInfo":{"name":"dynamic","version":"1"}}),
                ),
                "tools/list" => {
                    let current = generation.load(Ordering::SeqCst);
                    if current == 1 {
                        Err(json!({"code":-32000,"message":"catalog fixture failure"}))
                    } else {
                        let mut tools = vec![
                            json!({"name":"flip","description":"advance catalog","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}),
                        ];
                        if current >= 2 {
                            tools.push(json!({"name":"second","description":"added later","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}));
                        }
                        Ok(json!({"tools":tools}))
                    }
                }
                "tools/call" => {
                    if request["params"]["name"] == "flip" {
                        generation.fetch_add(1, Ordering::SeqCst);
                        write
                            .write_all(
                                format!(
                                    "{}\n",
                                    json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"})
                                )
                                .as_bytes(),
                            )
                            .await
                            .unwrap();
                    }
                    Ok(json!({"content":[{"type":"text","text":"flipped"}]}))
                }
                other => panic!("unexpected MCP method {other}"),
            };
            let message = match outcome {
                Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
                Err(error) => json!({"jsonrpc":"2.0","id":id,"error":error}),
            };
            write
                .write_all(format!("{}\n", message).as_bytes())
                .await
                .unwrap();
        }
    });
    let (read, write) = tokio::io::split(client);
    let registry = Arc::new(
        Registry::connect_io("dynamic".into(), read, write)
            .await
            .unwrap(),
    );
    registry.start_watchers();
    assert_eq!(registry.definitions().len(), 1);
    let flip = registry.definitions()[0].name.clone();
    registry
        .call(&flip, json!({}), CancellationToken::new())
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    assert_eq!(
        registry.definitions().len(),
        1,
        "failed refresh must keep the catalog"
    );
    registry
        .call(&flip, json!({}), CancellationToken::new())
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while registry.definitions().len() < 2 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(registry.definitions().len(), 2);
    registry.shutdown().await;
    task.abort();
}

#[tokio::test]
async fn compact_extension_approval_binds_target_and_arguments_before_dispatch() {
    use miao_engine::{
        approval::{Approval, Response},
        permission::input_digest,
        protocol::Input,
        runtime::Runtime,
        store::Store,
    };
    for decision in [Decision::Allow, Decision::Deny] {
        let (registry, calls, task) = peer("normal").await;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("engine.db")).await.unwrap();
        let name = registry.definitions()[0].name.clone();
        let done = Arc::new(tokio::sync::Notify::new());
        let runtime = Runtime::with_policy(
            store.clone(),
            Arc::new(Caller {
                name: name.clone(),
                bridge: true,
                done: done.clone(),
            }),
            Tools::new(dir.path())
                .await
                .unwrap()
                .with_mcp(registry.clone())
                .with_compact_disclosure(true),
            Policy::new(Config {
                mode: Mode::Workspace,
                allow_mcp: true,
                ..Default::default()
            })
            .unwrap(),
        )
        .await
        .unwrap();
        runtime
            .admit(
                Input {
                    session_id: "s".into(),
                    input_id: "p".into(),
                    prompt: "call fixture".into(),
                    delivery: Default::default(),
                    command: None,
                    agent_references: Default::default(),
                },
                true,
            )
            .await
            .unwrap();
        let approval = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let events = store.events("s", 0, 100).await.unwrap();
                if let Some(event) = events
                    .iter()
                    .find(|event| event.kind == "approval.requested")
                {
                    break serde_json::from_value::<Approval>(event.data.clone()).unwrap();
                }
                assert!(
                    !events.iter().any(|event| event.kind == "run.finished"),
                    "ended before approval: {events:?}"
                );
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(approval.tool, name);
        assert_eq!(approval.input, json!({"text":"effect"}));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        for change_tool in [false, true] {
            let mut tampered = approval.clone();
            tampered.request_id = "tampered".into();
            if change_tool {
                tampered.tool = "mcp_other_target".into();
            } else {
                tampered.input = json!({"text":"changed"});
            }
            tampered.input_hash = input_digest(
                &tampered.location,
                &tampered.tool,
                &tampered.resource,
                &tampered.input,
            )
            .unwrap();
            assert!(matches!(
                store.request_approval(tampered).await,
                Err(miao_engine::protocol::Error::ApprovalMismatch)
            ));
        }
        let response = Response {
            request_id: approval.request_id.clone(),
            input_hash: approval.input_hash.clone(),
            policy_revision: approval.policy_revision.clone(),
            decision,
            matcher: None,
        };
        let mut wrong = response.clone();
        wrong.input_hash = "wrong".into();
        assert!(runtime
            .approve(&runtime.controller(), "s", wrong)
            .await
            .is_err());
        if decision == Decision::Allow {
            runtime
                .approve_persistent(&runtime.controller(), "s", response)
                .await
                .unwrap();
        } else {
            runtime
                .approve(&runtime.controller(), "s", response)
                .await
                .unwrap();
        }
        tokio::time::timeout(std::time::Duration::from_secs(5), done.notified())
            .await
            .unwrap();
        runtime.shutdown().await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            usize::from(decision == Decision::Allow)
        );
        assert!(!store
            .events("s", 0, 200)
            .await
            .unwrap()
            .iter()
            .any(|event| event.kind == "stop_failure"));
        task.await.unwrap();
    }
}

#[tokio::test]
async fn original_catalog_identity_survives_approval_reopen_and_fork() {
    use miao_engine::{approval::Response, protocol::Input, runtime::Runtime, store::Store};
    let identity =
        json!({"server":"team_search.production-west","tool":"find_documents_with_metadata/v2"});
    for bridge in [false, true] {
        let (registry, calls, task) = peer("identity").await;
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("engine.db");
        let store = Store::open(&database).await.unwrap();
        let name = registry.definitions()[0].name.clone();
        assert_eq!(
            serde_json::to_value(registry.identity(&name).unwrap()).unwrap(),
            identity
        );
        assert!(registry.identity("unknown").is_none());
        let done = Arc::new(tokio::sync::Notify::new());
        let runtime = Runtime::with_policy(
            store.clone(),
            Arc::new(Caller {
                name: name.clone(),
                bridge,
                done: done.clone(),
            }),
            Tools::new(dir.path())
                .await
                .unwrap()
                .with_mcp(registry.clone())
                .with_compact_disclosure(bridge),
            Policy::new(Config {
                mode: Mode::Workspace,
                allow_mcp: true,
                rules: if bridge {
                    vec![miao_engine::permission::Rule {
                        tool: name.clone(),
                        path: "@mcp/**".into(),
                        decision: Decision::Allow,
                    }]
                } else {
                    Vec::new()
                },
                ..Default::default()
            })
            .unwrap(),
        )
        .await
        .unwrap();
        runtime
            .admit(
                Input {
                    session_id: "s".into(),
                    input_id: "p".into(),
                    prompt: "call fixture".into(),
                    delivery: Default::default(),
                    command: None,
                    agent_references: Default::default(),
                },
                true,
            )
            .await
            .unwrap();
        if !bridge {
            let approval = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    if let Some(event) = store
                        .events("s", 0, 100)
                        .await
                        .unwrap()
                        .into_iter()
                        .find(|event| event.kind == "approval.requested")
                    {
                        break event;
                    }
                    let events = store.events("s", 0, 100).await.unwrap();
                    assert!(
                        !events.iter().any(|event| event.kind == "run.finished"),
                        "run ended before approval: {events:?}"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap_or_else(|error| panic!("approval timeout {error}; bridge={bridge}"));
            assert_eq!(approval.data["mcp"], identity);
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            runtime
                .approve(
                    &runtime.controller(),
                    "s",
                    Response {
                        request_id: approval.data["request_id"].as_str().unwrap().into(),
                        input_hash: approval.data["input_hash"].as_str().unwrap().into(),
                        policy_revision: approval.data["policy_revision"].as_str().unwrap().into(),
                        decision: Decision::Allow,
                        matcher: None,
                    },
                )
                .await
                .unwrap();
        }
        tokio::time::timeout(std::time::Duration::from_secs(5), done.notified())
            .await
            .unwrap();
        runtime.shutdown().await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        drop(runtime);
        // Dropping a Store only starts its worker's exit; reopening without
        // waiting races the first connection's teardown and intermittently
        // fails with SQLITE_BUSY.
        store.close().await.unwrap();
        let reopened = Store::open(&database).await.unwrap();
        reopened.fork("s", "fork", None).await.unwrap();
        for session in ["s", "fork"] {
            let events = reopened.events(session, 0, 200).await.unwrap();
            let content = events
                .iter()
                .filter(|event| event.kind == "message.committed")
                .flat_map(|event| event.data["content"].as_array().into_iter().flatten())
                .find(|block| block["type"] == "tool_use")
                .unwrap();
            assert_eq!(content["_miao_mcp"], identity);
            assert_eq!(
                content["name"],
                if bridge { "tool_call" } else { name.as_str() }
            );
        }
        task.await.unwrap();
    }
}

mod disclosure {
    use super::peer;
    use miao_engine::mcp::Disclosure;
    use miao_engine::tools::ToolError;
    use serde_json::json;
    use serde_json::Value;
    use std::sync::Arc;
    use tokio::io::AsyncBufReadExt;
    use tokio::io::AsyncWriteExt;
    use tokio_util::sync::CancellationToken;

    use miao_engine::mcp::Registry;

    async fn folded() -> (
        Arc<Registry>,
        Arc<std::sync::atomic::AtomicUsize>,
        tokio::task::JoinHandle<()>,
    ) {
        let (registry, calls, task) = peer("catalog:100").await;
        (registry, calls, task)
    }

    #[tokio::test]
    async fn a_large_catalogue_folds_to_the_discovery_pair() {
        let (registry, _calls, task) = folded().await;
        let disclosed = registry.disclosed(Disclosure::Threshold(32), &[]);
        assert_eq!(
            disclosed
                .iter()
                .map(|def| def.name.as_str())
                .collect::<Vec<_>>(),
            ["mcp_fixture_search", "mcp_fixture_detail"]
        );
        assert!(disclosed[0].description.contains("MCP server fixture"));
        assert!(!disclosed[0].description.contains("-tool"));
        let again = registry.disclosed(Disclosure::Threshold(32), &[]);
        assert_eq!(
            again
                .iter()
                .map(|def| def.name.as_str())
                .collect::<Vec<_>>(),
            disclosed
                .iter()
                .map(|def| def.name.as_str())
                .collect::<Vec<_>>()
        );
        registry.shutdown().await;
        task.await.unwrap();
    }

    #[tokio::test]
    async fn search_finds_a_tool_and_detail_returns_its_schema() {
        let (registry, calls, task) = folded().await;
        let result = registry
            .call(
                "mcp_fixture_search",
                json!({"query":"tool_5","limit":50}),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(result["server"], "fixture");
        assert_eq!(result["total"], 100);
        let matches = result["matches"].as_array().unwrap();
        assert!(!matches.is_empty() && matches.len() <= 50);
        let name = matches
            .iter()
            .map(|entry| entry["name"].as_str().unwrap())
            .find(|name| name.starts_with("mcp_fixture_tool_5_"))
            .expect("tool_5 among the matches")
            .to_string();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);

        let detail = registry
            .call(
                "mcp_fixture_detail",
                json!({"tool":name}),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(detail["name"], name);
        assert_eq!(
            detail["input_schema"]["properties"]["text"]["type"],
            "string"
        );

        let miss = registry
            .call(
                "mcp_fixture_detail",
                json!({"tool":"never_listed"}),
                CancellationToken::new(),
            )
            .await;
        assert!(matches!(miss, Err(ToolError::InvalidArgs(_))));
        let malformed = registry
            .call(
                "mcp_fixture_search",
                json!({"query":7}),
                CancellationToken::new(),
            )
            .await;
        assert!(matches!(malformed, Err(ToolError::InvalidInput)));
        registry.shutdown().await;
        task.await.unwrap();
    }

    #[tokio::test]
    async fn a_folded_tool_still_calls_through_its_alias() {
        let (registry, calls, task) = folded().await;
        let result = registry
            .call(
                "mcp_fixture_search",
                json!({"query":"tool_5","limit":50}),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        let name = result["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["name"].as_str().unwrap())
            .find(|name| name.starts_with("mcp_fixture_tool_5_"))
            .unwrap()
            .to_string();
        let answer = registry
            .call(&name, json!({"text":"roundtrip"}), CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(answer["content"][0]["text"], "roundtrip");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        registry.shutdown().await;
        task.await.unwrap();
    }

    #[tokio::test]
    async fn small_catalogues_and_off_keep_the_full_disclosure() {
        let (registry, _calls, task) = peer("catalog:5").await;
        let disclosed = registry.disclosed(Disclosure::Threshold(32), &[]);
        assert_eq!(disclosed.len(), 5);
        assert!(disclosed.iter().all(|def| !def.name.ends_with("_search")));
        let full = registry.definitions();
        assert_eq!(disclosed.len(), full.len());
        registry.shutdown().await;
        task.await.unwrap();

        let (registry, _calls, task) = peer("catalog:100").await;
        let off = registry.disclosed(Disclosure::Off, &[]);
        assert_eq!(off.len(), registry.definitions().len());
        let always = registry.disclosed(Disclosure::Always, &[]);
        assert_eq!(
            always
                .iter()
                .map(|def| def.name.as_str())
                .collect::<Vec<_>>(),
            ["mcp_fixture_search", "mcp_fixture_detail"]
        );
        registry.shutdown().await;
        task.await.unwrap();
    }

    #[tokio::test]
    async fn allowlisted_aliases_stay_disclosed_from_a_folded_server() {
        let (registry, _calls, task) = folded().await;
        let first = registry.definitions()[0].name.clone();
        let disclosed = registry.disclosed(Disclosure::Threshold(32), std::slice::from_ref(&first));
        let names = disclosed
            .iter()
            .map(|def| def.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names.len(), 3);
        assert_eq!(&names[2], &first.as_str());
        let allowlisted = disclosed.iter().find(|def| def.name == first).unwrap();
        assert_eq!(
            allowlisted.input_schema["properties"]["text"]["type"],
            "string"
        );
        registry.shutdown().await;
        task.await.unwrap();
    }

    /// A catalogue server whose `tools/list` answer is driven by a generation
    /// counter: each step is `(tool_count, names to remove)`. Calling `flip`
    /// bumps the generation and pushes `tools/list_changed`.
    async fn scenario(
        steps: &[(usize, &[&str])],
    ) -> (
        Arc<Registry>,
        Arc<std::sync::atomic::AtomicUsize>,
        tokio::task::JoinHandle<()>,
    ) {
        let steps: Arc<Vec<(usize, Vec<String>)>> = Arc::new(
            steps
                .iter()
                .map(|(count, remove)| {
                    (*count, remove.iter().map(|name| name.to_string()).collect())
                })
                .collect(),
        );
        let (client, server) = tokio::io::duplex(131072);
        let (read, mut write) = tokio::io::split(server);
        let generation = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = generation.clone();
        let task = tokio::spawn(async move {
            let mut lines = tokio::io::BufReader::new(read).lines();
            while let Some(line) = lines.next_line().await.unwrap() {
                let request: Value = serde_json::from_str(&line).unwrap();
                let Some(id) = request.get("id") else {
                    continue;
                };
                let result = match request["method"].as_str().unwrap() {
                    "initialize" => {
                        json!({"protocolVersion":request["params"]["protocolVersion"],"capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
                    }
                    "tools/list" => {
                        let step = counter
                            .load(std::sync::atomic::Ordering::SeqCst)
                            .min(steps.len() - 1);
                        let (count, remove) = &steps[step];
                        let mut tools = vec![
                            json!({"name":"flip","description":"bump the generation","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}),
                        ];
                        for i in 0..*count {
                            let name = format!("tool_{i}");
                            if !remove.iter().any(|removed| removed == &name) {
                                tools.push(json!({"name":name,"description":format!("Fixture tool {i}"),"inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"],"additionalProperties":false}}));
                            }
                        }
                        json!({"tools":tools})
                    }
                    "tools/call" => {
                        if request["params"]["name"] == "flip" {
                            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            write
                                .write_all(
                                    format!("{}\n", json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"}))
                                        .as_bytes(),
                                )
                                .await
                                .unwrap();
                        }
                        json!({"content":[{"type":"text","text":"flipped"}]})
                    }
                    other => panic!("unexpected MCP method {other}"),
                };
                write
                    .write_all(
                        format!("{}\n", json!({"jsonrpc":"2.0","id":id,"result":result}))
                            .as_bytes(),
                    )
                    .await
                    .unwrap();
            }
        });
        let (read, write) = tokio::io::split(client);
        let registry = Arc::new(
            Registry::connect_io("fixture".into(), read, write)
                .await
                .unwrap(),
        );
        registry.start_watchers();
        (registry, generation, task)
    }

    /// The full disclosed text — names, descriptions, schemas — as one
    /// comparable surface. The digest recorded on `provider.started` is the
    /// hash of exactly this shape after the agent/policy filters, so surface
    /// equality here is digest stability by construction.
    fn surface(registry: &Registry, allowlist: &[&str]) -> Vec<(String, String, Value)> {
        let allowlist: Vec<String> = allowlist.iter().map(|name| name.to_string()).collect();
        registry
            .disclosed(Disclosure::Threshold(32), &allowlist)
            .into_iter()
            .map(|def| {
                (
                    def.name.clone(),
                    def.description.clone(),
                    def.input_schema.clone(),
                )
            })
            .collect()
    }

    async fn flip_and_settle(registry: &Registry) {
        let names: Vec<String> = registry
            .definitions()
            .iter()
            .map(|def| def.name.clone())
            .collect();
        let flip = registry
            .definitions()
            .iter()
            .find(|def| def.name.starts_with("mcp_fixture_flip"))
            .map(|def| def.name.clone())
            .unwrap_or_else(|| panic!("flip missing from the catalogue; got {names:?}"));
        registry
            .call(&flip, json!({}), CancellationToken::new())
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        let before = registry.definitions().len();
        loop {
            if registry.definitions().len() != before || tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn a_new_tool_on_a_folded_server_leaves_the_disclosed_surface_untouched() {
        let (registry, _generation, task) = scenario(&[(100, &[]), (101, &[])]).await;
        let before = surface(&registry, &[]);
        flip_and_settle(&registry).await;
        let after = surface(&registry, &[]);
        assert_eq!(
            before, after,
            "growth behind the discovery pair must not churn the prefix"
        );
        registry.shutdown().await;
        task.abort();
    }

    #[tokio::test]
    async fn a_new_tool_on_a_small_server_grows_the_disclosed_surface() {
        let (registry, _generation, task) = scenario(&[(10, &[]), (11, &[])]).await;
        let before = surface(&registry, &[]);
        flip_and_settle(&registry).await;
        let after = surface(&registry, &[]);
        assert_ne!(before, after, "small servers disclose growth directly");
        registry.shutdown().await;
        task.abort();
    }

    #[tokio::test]
    async fn an_allowlisted_alias_leaving_changes_the_disclosed_surface() {
        let (registry, _generation, task) = scenario(&[(100, &[]), (100, &["tool_5"])]).await;
        let alias = registry
            .definitions()
            .iter()
            .map(|def| def.name.clone())
            .find(|name| name.starts_with("mcp_fixture_tool_5_"))
            .expect("tool_5 carries a hash-suffixed alias");
        let allowlist = [alias.as_str()];
        let before = surface(&registry, &allowlist);
        assert_eq!(
            before.len(),
            3,
            "discovery pair plus the allow-listed alias"
        );
        flip_and_settle(&registry).await;
        let after = surface(&registry, &allowlist);
        assert_eq!(after.len(), 2);
        assert_ne!(before, after);
        registry.shutdown().await;
        task.abort();
    }

    #[tokio::test]
    async fn a_removed_unallowlisted_tool_leaves_the_surface_untouched() {
        let (registry, _generation, task) = scenario(&[(100, &[]), (100, &["tool_99"])]).await;
        let before = surface(&registry, &[]);
        flip_and_settle(&registry).await;
        let after = surface(&registry, &[]);
        assert_eq!(before, after);
        registry.shutdown().await;
        task.abort();
    }

    #[tokio::test]
    async fn a_refresh_that_replays_the_same_catalogue_keeps_the_surface() {
        let (registry, _generation, task) = scenario(&[(100, &[]), (100, &[])]).await;
        let before = surface(&registry, &[]);
        flip_and_settle(&registry).await;
        let after = surface(&registry, &[]);
        assert_eq!(
            before, after,
            "a re-answered catalogue must re-derive the identical surface"
        );
        registry.shutdown().await;
        task.abort();
    }
}
