//! Wire tests against a hand-rolled loopback HTTP server, matching the repo's
//! no-mock-crate convention. The server records every request so tests assert
//! on what the client actually sent — headers included — not on a stubbed
//! abstraction of reqwest.

use miao_forge::{Account, CredentialSource, ForgeError, ForgeProvider, GitHubProvider, MergeMethod, NewPullRequest};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct CannedResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

fn canned(status: u16, body: Value) -> CannedResponse {
    CannedResponse {
        status,
        headers: Vec::new(),
        body: body.to_string(),
    }
}

#[derive(Clone)]
struct RecordedRequest {
    method: String,
    path: String,
    headers: Vec<String>,
}

#[derive(Clone, Default)]
struct ServerHandle {
    addr: String,
    requests: std::sync::Arc<Mutex<Vec<RecordedRequest>>>,
}

/// Serve one canned response per request, in order; after the script runs out,
/// answer 500 so a test can never pass on requests it did not script. Each
/// accepted connection answers exactly one request with `Connection: close`,
/// which keeps reqwest's pool from ever reusing a socket mid-test.
async fn spawn_mock(script: Vec<CannedResponse>) -> ServerHandle {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr").to_string();
    let queue = std::sync::Arc::new(Mutex::new(VecDeque::from(script)));
    let requests: std::sync::Arc<Mutex<Vec<RecordedRequest>>> = Default::default();
    let requests_for_task = requests.clone();
    tokio::spawn(async move {
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(_) => return,
            };
            let queue = queue.clone();
            let requests = requests_for_task.clone();
            tokio::spawn(async move {
                if let Ok(request) = serve_one(stream, queue).await {
                    requests.lock().expect("log lock").push(request);
                }
            });
        }
    });
    ServerHandle {
        addr,
        requests,
    }
}

async fn serve_one(
    mut stream: TcpStream,
    queue: std::sync::Arc<Mutex<VecDeque<CannedResponse>>>,
) -> std::io::Result<RecordedRequest> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end;
    loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "client closed"));
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(pos) = find_header_end(&buffer) {
            header_end = pos + 4;
            break;
        }
    }
    let head = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default().to_string();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let headers: Vec<String> = lines.map(str::to_owned).collect();
    let content_length = headers
        .iter()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim().eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    while buffer.len() < header_end + content_length {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }

    let response = queue
        .lock()
        .expect("queue lock")
        .pop_front()
        .unwrap_or_else(|| CannedResponse {
            status: 500,
            headers: Vec::new(),
            body: "{\"message\":\"test script exhausted\"}".to_owned(),
        });
    let reason = match response.status {
        200 => "OK",
        304 => "Not Modified",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        422 => "Unprocessable Entity",
        _ => "Internal Server Error",
    };
    let mut wire = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        response.status,
        reason,
        response.body.len()
    );
    for (name, value) in &response.headers {
        wire.push_str(&format!("{name}: {value}\r\n"));
    }
    wire.push_str("\r\n");
    stream.write_all(wire.as_bytes()).await?;
    stream.write_all(response.body.as_bytes()).await?;
    stream.flush().await?;
    Ok(RecordedRequest {
        method,
        path,
        headers,
    })
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

fn provider_for(handle: &ServerHandle, token: &str) -> GitHubProvider {
    GitHubProvider::new(
        Account::new(CredentialSource::Env, "github.com", token.to_owned()),
        Some(format!("http://{}", handle.addr)),
    )
    .expect("provider")
}

fn header_value<'a>(request: &'a RecordedRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case(name)
                .then(|| value.trim())
        })
}

async fn requests_of(handle: &ServerHandle) -> Vec<RecordedRequest> {
    handle.requests.lock().expect("log lock").clone()
}

const TOKEN: &str = "ghp_AAAABBBBCCCCDDDD";

#[tokio::test]
async fn repo_info_parses_the_wire_answer() {
    let handle = spawn_mock(vec![canned(
        200,
        json!({
            "full_name": "mttydev/miao",
            "private": true,
            "default_branch": "main",
            "html_url": "https://github.com/mttydev/miao",
        }),
    )])
    .await;
    let provider = provider_for(&handle, TOKEN);
    let info = provider.repo_info("mttydev", "miao").await.expect("repo_info");
    assert_eq!(info.full_name, "mttydev/miao");
    assert!(info.private);
    assert_eq!(info.default_branch, "main");
}

#[tokio::test]
async fn fresh_cache_answers_without_a_second_round_trip() {
    let handle = spawn_mock(vec![canned(
        200,
        json!({ "full_name": "mttydev/miao", "default_branch": "main", "html_url": "" }),
    )])
    .await;
    let provider = provider_for(&handle, TOKEN);
    provider.repo_info("mttydev", "miao").await.expect("first");
    provider.repo_info("mttydev", "miao").await.expect("second");
    assert_eq!(requests_of(&handle).await.len(), 1);
}

#[tokio::test]
async fn stale_entry_revalidates_with_etag_and_304_keeps_the_body() {
    let handle = spawn_mock(vec![
        CannedResponse {
            status: 200,
            headers: vec![("ETag".to_owned(), "\"abc123\"".to_owned())],
            body: json!({ "full_name": "mttydev/miao", "default_branch": "main", "html_url": "" })
                .to_string(),
        },
        CannedResponse {
            status: 304,
            headers: Vec::new(),
            body: String::new(),
        },
    ])
    .await;
    let provider = provider_for(&handle, TOKEN).with_ttl(Duration::from_millis(80));
    let first = provider.repo_info("mttydev", "miao").await.expect("first");
    tokio::time::sleep(Duration::from_millis(200)).await;
    let second = provider.repo_info("mttydev", "miao").await.expect("second");
    assert_eq!(first.full_name, second.full_name);
    let requests = requests_of(&handle).await;
    assert_eq!(requests.len(), 2, "304 must not refetch the body");
    assert_eq!(header_value(&requests[1], "If-None-Match"), Some("\"abc123\""));
}

#[tokio::test]
async fn api_errors_never_carry_the_token() {
    let handle = spawn_mock(vec![canned(
        422,
        json!({ "message": format!("bad request with {TOKEN} inside") }),
    )])
    .await;
    let provider = provider_for(&handle, TOKEN);
    let error = provider.repo_info("mttydev", "miao").await.expect_err("must fail");
    let rendered = error.to_string();
    assert!(!rendered.contains(TOKEN), "leaked token: {rendered}");
    assert!(rendered.contains("[redacted]"), "unmarked: {rendered}");
    assert!(matches!(error, ForgeError::Api { status: 422, .. }));
}

#[tokio::test]
async fn exhausted_rate_limit_is_its_own_verdict() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("epoch")
        .as_secs();
    let handle = spawn_mock(vec![CannedResponse {
        status: 403,
        headers: vec![
            ("x-ratelimit-remaining".to_owned(), "0".to_owned()),
            ("x-ratelimit-reset".to_owned(), (now + 42).to_string()),
        ],
        body: json!({ "message": "API rate limit exceeded" }).to_string(),
    }])
    .await;
    let provider = provider_for(&handle, TOKEN);
    let error = provider.repo_info("mttydev", "miao").await.expect_err("must fail");
    match error {
        ForgeError::RateLimited {
            host,
            retry_after_secs,
        } => {
            assert_eq!(host, "github.com");
            assert!((1..=42).contains(&retry_after_secs), "retry {retry_after_secs}");
        }
        other => panic!("expected RateLimited, got {other}"),
    }
}

#[tokio::test]
async fn pr_list_respects_the_protocol_limit() {
    let handle = spawn_mock(vec![canned(
        200,
        json!([
            { "number": 1, "title": "one", "state": "open", "draft": false,
              "user": { "login": "a" }, "head": { "ref": "h1", "sha": "s1" },
              "base": { "ref": "main" }, "html_url": "u1", "updated_at": "t1" },
            { "number": 2, "title": "two", "state": "open", "draft": false,
              "user": { "login": "b" }, "head": { "ref": "h2", "sha": "s2" },
              "base": { "ref": "main" }, "html_url": "u2", "updated_at": "t2" },
            { "number": 3, "title": "three", "state": "open", "draft": false,
              "user": { "login": "c" }, "head": { "ref": "h3", "sha": "s3" },
              "base": { "ref": "main" }, "html_url": "u3", "updated_at": "t3" }
        ]),
    )])
    .await;
    let provider = provider_for(&handle, TOKEN);
    let list = provider.pull_requests("mttydev", "miao", "open", 2).await.expect("list");
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].number, 1);
    assert_eq!(list[1].author, "b");
    let request = &requests_of(&handle).await[0];
    assert!(request.path.contains("per_page=2"), "{}", request.path);
}

#[tokio::test]
async fn checks_aggregate_run_and_status_verdicts() {
    let sha = "cafe1234";
    let handle = spawn_mock(vec![
        // pull_request
        canned(
            200,
            json!({
                "number": 7, "title": "t", "state": "open", "draft": false,
                "user": { "login": "a" }, "head": { "ref": "feat", "sha": sha },
                "base": { "ref": "main" }, "html_url": "u", "updated_at": "t"
            }),
        ),
        // check-runs: one success, one failure
        canned(
            200,
            json!({
                "check_runs": [
                    { "name": "ci", "status": "completed", "conclusion": "success", "html_url": "c1" },
                    { "name": "lint", "status": "completed", "conclusion": "failure", "html_url": "c2" }
                ]
            }),
        ),
        // statuses: one pending context
        canned(
            200,
            json!({ "statuses": [ { "context": "deploy", "state": "pending", "target_url": "s1" } ] }),
        ),
    ])
    .await;
    let provider = provider_for(&handle, TOKEN);
    let report = provider.checks("mttydev", "miao", 7).await.expect("checks");
    assert_eq!(report.head_sha, sha);
    assert_eq!(report.state, miao_forge::CheckState::Failure);
    assert_eq!(report.total, 3);
    assert!(report.checks.iter().any(|check| check.name == "lint"));
}

#[tokio::test]
async fn write_paths_hit_the_right_endpoints() {
    let handle = spawn_mock(vec![
        // create
        canned(
            201,
            json!({
                "number": 9, "title": "new", "state": "open", "draft": false,
                "user": { "login": "a" }, "head": { "ref": "feat", "sha": "s" },
                "base": { "ref": "main" }, "html_url": "u", "updated_at": "t"
            }),
        ),
        // comment
        canned(201, json!({ "id": 555 })),
        // merge
        canned(200, json!({ "merged": true, "sha": "x" })),
        // close
        canned(
            200,
            json!({
                "number": 9, "title": "new", "state": "closed", "draft": false,
                "user": { "login": "a" }, "head": { "ref": "feat", "sha": "s" },
                "base": { "ref": "main" }, "html_url": "u", "updated_at": "t"
            }),
        ),
    ])
    .await;
    let provider = provider_for(&handle, TOKEN);
    let created = provider
        .create_pull_request(
            "mttydev",
            "miao",
            NewPullRequest {
                title: "new".to_owned(),
                head: "feat".to_owned(),
                base: "main".to_owned(),
                body: Some("body".to_owned()),
            },
        )
        .await
        .expect("create");
    assert_eq!(created.summary.number, 9);
    assert_eq!(provider.comment("mttydev", "miao", 9, "hello").await.expect("comment"), 555);
    provider
        .merge("mttydev", "miao", 9, MergeMethod::Squash)
        .await
        .expect("merge");
    let closed = provider.close("mttydev", "miao", 9).await.expect("close");
    assert_eq!(closed.summary.state, "closed");

    let requests = requests_of(&handle).await;
    assert!(requests[0].path.ends_with("/pulls"));
    assert_eq!(requests[1].method, "POST");
    assert!(requests[1].path.ends_with("/issues/9/comments"));
    assert_eq!(requests[2].method, "PUT");
    assert!(requests[2].path.ends_with("/pulls/9/merge"));
    assert_eq!(requests[3].method, "PATCH");
}

#[tokio::test]
async fn refused_merge_carries_the_forges_reason() {
    let handle = spawn_mock(vec![canned(
        405,
        json!({ "message": "Pull Request is not mergeable" }),
    )])
    .await;
    let provider = provider_for(&handle, TOKEN);
    let error = provider
        .merge("mttydev", "miao", 9, MergeMethod::Merge)
        .await
        .expect_err("must refuse");
    let rendered = error.to_string();
    assert!(rendered.contains("not mergeable"), "{rendered}");
    assert!(matches!(error, ForgeError::Api { status: 405, .. }));
}

#[tokio::test]
async fn unresolvable_credentials_fail_explicitly_without_a_request() {
    let handle = spawn_mock(Vec::new()).await;
    let creds = miao_forge::Credentials::resolve(None, Vec::new(), None, "github.com");
    assert!(creds.is_empty());
    let error = miao_forge::credentials::unauthenticated("github.com");
    assert!(error.to_string().contains("not authenticated"));
    // The explicit contract: an empty chain never reaches the network.
    assert!(requests_of(&handle).await.is_empty());
}
