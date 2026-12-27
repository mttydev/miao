//! A small native Chrome DevTools Protocol client for `miao browser`.
//!
//! The session drives the installed Chrome/Chromium headlessly over a local
//! debugging port. It is a browser, not a page fetcher: scripts run in the page,
//! cookies live in a persistent profile, and screenshots are the rendered page.
//! There is no Playwright or Node dependency.
//!
//! Unless `MIAO_BROWSER_POOL=off`, launched instances are resident: the
//! [`crate::browser_pool`] keeps one Chrome per workspace profile alive across
//! actions and reclaims it after idle timeout, under instance, page-wait and
//! RSS caps (ADR: `specs/adr-browser-pool-tunnel.md`).

use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::{Child, Command};
use tokio_tungstenite::{connect_async, tungstenite::Message, MaybeTlsStream, WebSocketStream};

pub enum Action {
    Open(String),
    Screenshot {
        url: String,
        path: PathBuf,
    },
    Eval {
        url: String,
        expression: String,
    },
    Snapshot {
        url: Option<String>,
        max_elements: usize,
    },
    Click {
        url: Option<String>,
        selector: String,
    },
    Type {
        url: Option<String>,
        selector: String,
        text: String,
        submit: bool,
    },
}

pub(crate) struct Session {
    pub(crate) child: Option<Child>,
    socket: WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
    pub(crate) browser: Option<WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>>,
    next: u64,
    pub(crate) pgid: i32,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            #[cfg(unix)]
            if self.pgid != 0 {
                unsafe {
                    libc::kill(-self.pgid, libc::SIGKILL);
                }
            }
            let _ = child.start_kill();
        }
    }
}

impl Session {
    async fn call(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        let request = json!({"id": id, "method": method, "params": params}).to_string();
        self.socket
            .send(Message::Text(request.into()))
            .await
            .map_err(|error| error.to_string())?;
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(format!("{method} timed out"));
            }
            let message = tokio::time::timeout(remaining, self.socket.next())
                .await
                .map_err(|_| format!("{method} timed out"))?
                .ok_or_else(|| format!("{method}: browser closed the connection"))?
                .map_err(|error| error.to_string())?;
            let Message::Text(text) = message else {
                continue;
            };
            let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
            if value["id"] != json!(id) {
                continue;
            }
            if let Some(error) = value.get("error") {
                return Err(error.to_string());
            }
            return Ok(value["result"].clone());
        }
    }
}

pub async fn execute(
    action: Action,
    workspace: &Path,
    chrome: Option<&str>,
    profile: Option<&Path>,
    timeout: Duration,
) -> Result<Value, String> {
    execute_with_options(action, workspace, chrome, profile, None, timeout).await
}

/// Execute a CDP browser action either by attaching to an already-running
/// Chrome/Edge debugging port (`attach_port`, leaving the user's browser and
/// login state untouched) or by launching an isolated headless instance.
pub async fn execute_with_options(
    action: Action,
    workspace: &Path,
    chrome: Option<&str>,
    profile: Option<&Path>,
    attach_port: Option<u16>,
    timeout: Duration,
) -> Result<Value, String> {
    if let Some(url) = action_url(&action) {
        require_http_url(url)?;
    } else if attach_port.is_none() {
        return Err("url is required unless attach_port is provided".into());
    }

    if let Some(port) = attach_port {
        let target = wait_for_page(port, timeout).await?;
        let (socket, _) = connect_async(&target)
            .await
            .map_err(|error| format!("could not attach to browser on port {port}: {error}"))?;
        let mut session = Session {
            child: None,
            socket,
            browser: None,
            next: 1,
            pgid: 0,
        };
        return drive(&mut session, action, timeout).await;
    }

    if crate::browser_pool::enabled() {
        return crate::browser_pool::execute_pooled(action, workspace, chrome, profile, timeout)
            .await;
    }

    let chrome = find_chrome(chrome).ok_or_else(|| {
        "Chrome/Chromium/Edge not found; set MIAO_CHROME to its executable".to_string()
    })?;
    let profile = profile
        .map(Path::to_path_buf)
        .unwrap_or_else(|| workspace.join(".miao/browser-profile"));
    let mut session = launch_resident(&chrome, &profile, timeout).await?;
    let outcome = drive(&mut session, action, timeout).await;
    shutdown(&mut session).await;
    outcome
}

/// Launch one isolated headless Chrome on `profile` and connect a page-level
/// CDP session. The instance stays alive until [`shutdown`] (or its `Drop`,
/// which process-group-kills the child), so a resident pool can hand the same
/// browser to the next action.
pub(crate) async fn launch_resident(
    chrome: &Path,
    profile: &Path,
    timeout: Duration,
) -> Result<Session, String> {
    std::fs::create_dir_all(profile).map_err(|error| format!("{}: {error}", profile.display()))?;
    for lock in [
        "SingletonLock",
        "SingletonSocket",
        "SingletonCookie",
        "DevToolsActivePort",
    ] {
        let _ = std::fs::remove_file(profile.join(lock));
    }
    let mut command = Command::new(chrome);
    command
        .arg("--headless=new")
        .arg("--disable-gpu")
        .arg("--disable-dev-shm-usage")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--remote-debugging-port=0")
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("--window-size=1280,800")
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if std::env::var_os("MIAO_BROWSER_NO_SANDBOX").is_some() {
        command.arg("--no-sandbox");
    }
    #[cfg(unix)]
    command.process_group(0);
    command.kill_on_drop(true);
    struct ProcessGuard {
        child: Option<Child>,
        pgid: i32,
    }
    impl Drop for ProcessGuard {
        fn drop(&mut self) {
            if let Some(child) = self.child.as_mut() {
                #[cfg(unix)]
                if self.pgid != 0 {
                    unsafe {
                        libc::kill(-self.pgid, libc::SIGKILL);
                    }
                }
                let _ = child.start_kill();
            }
        }
    }

    let child = command
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", chrome.display()))?;
    let pgid = child.id().unwrap_or(0) as i32;
    let mut guard = ProcessGuard {
        child: Some(child),
        pgid,
    };
    let active = profile.join("DevToolsActivePort");
    let (port, browser_path) = wait_for_port(&active, timeout).await?;
    let browser = if browser_path.is_empty() {
        None
    } else {
        connect_async(format!("ws://127.0.0.1:{port}{browser_path}"))
            .await
            .ok()
            .map(|(socket, _)| socket)
    };
    let target = wait_for_page(port, timeout).await?;
    let (socket, _) = connect_async(&target)
        .await
        .map_err(|error| format!("could not attach to Chrome: {error}"))?;
    Ok(Session {
        child: guard.child.take(),
        socket,
        browser,
        next: 1,
        pgid,
    })
}

pub(crate) fn action_url(action: &Action) -> Option<&str> {
    match action {
        Action::Open(url) | Action::Screenshot { url, .. } | Action::Eval { url, .. } => Some(url),
        Action::Snapshot { url, .. } | Action::Click { url, .. } | Action::Type { url, .. } => {
            url.as_deref()
        }
    }
}

pub(crate) async fn shutdown(session: &mut Session) {
    let Some(child) = session.child.as_mut() else {
        return;
    };
    // `Browser.close` is the protocol's normal shutdown: Chrome flushes the
    // profile's cookies and storage before exiting. A signal alone can leave
    // the profile without the login the next command expects.
    if let Some(mut browser) = session.browser.take() {
        let _ = browser
            .send(Message::Text(
                json!({"id": 1, "method": "Browser.close"})
                    .to_string()
                    .into(),
            ))
            .await;
    }
    if tokio::time::timeout(Duration::from_secs(5), child.wait())
        .await
        .is_ok()
    {
        return;
    }
    #[cfg(unix)]
    if session.pgid != 0 {
        unsafe {
            libc::kill(-session.pgid, libc::SIGTERM);
        }
    }
    #[cfg(not(unix))]
    let _ = session.pgid;
    if tokio::time::timeout(Duration::from_secs(3), child.wait())
        .await
        .is_err()
    {
        #[cfg(unix)]
        if session.pgid != 0 {
            unsafe {
                libc::kill(-session.pgid, libc::SIGKILL);
            }
        }
        let _ = child.kill().await;
        let _ = child.wait().await;
    }
}

/// Shape the page's accessibility skeleton: drop empty names, cap the list.
/// The page collects `role` + `name` pairs; this is the model- and human-
/// readable structure of the page without its prose.
fn ax_summary(raw: Option<&Value>, limit: usize) -> Vec<Value> {
    let Some(items) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?.trim();
            if name.is_empty() {
                return None;
            }
            let role = item.get("role")?.as_str()?;
            Some(json!({
                "role": role,
                "name": name.chars().take(120).collect::<String>(),
            }))
        })
        .take(limit.clamp(1, 80))
        .collect()
}

pub(crate) async fn drive(
    session: &mut Session,
    action: Action,
    timeout: Duration,
) -> Result<Value, String> {
    session.call("Page.enable", json!({}), timeout).await?;
    session.call("Runtime.enable", json!({}), timeout).await?;
    if let Some(url) = action_url(&action) {
        session
            .call("Page.navigate", json!({"url": url}), timeout)
            .await?;
        wait_for_load(session, timeout).await?;
    }
    match action {
        Action::Open(_) => {
            let value = session
                .call(
                    "Runtime.evaluate",
                    json!({
                        "expression": "JSON.stringify({title: document.title, url: location.href, text: (document.body ? document.body.innerText : '').slice(0, 20000)})",
                        "returnByValue": true,
                    }),
                    timeout,
                )
                .await?;
            let text = value["result"]["value"].as_str().unwrap_or("{}");
            Ok(serde_json::from_str(text).unwrap_or_else(|_| json!({"title": "", "text": text})))
        }
        Action::Snapshot { max_elements, .. } => {
            let limit = max_elements.clamp(1, 200);
            let expr = format!(
                r#"(() => {{
  const els = Array.from(document.querySelectorAll('a,button,input,textarea,select,[role="button"],[role="link"]')).slice(0, {limit});
  const items = els.map((el, i) => {{
    const rect = el.getBoundingClientRect();
    const sel = el.id ? '#' + CSS.escape(el.id) : (el.getAttribute('name') ? el.tagName.toLowerCase() + '[name="' + el.getAttribute('name') + '"]' : el.tagName.toLowerCase());
    return {{
      index: i + 1,
      tag: el.tagName.toLowerCase(),
      text: (el.innerText || el.value || el.getAttribute('aria-label') || el.getAttribute('placeholder') || '').trim().slice(0, 120),
      href: el.getAttribute('href') || undefined,
      selector: sel,
      visible: rect.width > 0 && rect.height > 0
    }};
  }}).filter(x => x.visible || x.text);
  const ax = Array.from(document.querySelectorAll('h1,h2,h3,h4,h5,h6,nav,header,footer,main,aside,[role="banner"],[role="main"],[role="navigation"],[role="contentinfo"],[role="search"],[role="form"]')).slice(0, 80).map(el => ({{
    role: el.getAttribute('role') || el.tagName.toLowerCase(),
    name: (el.getAttribute('aria-label') || el.innerText || '').trim().slice(0, 120)
  }});
  return JSON.stringify({{
    title: document.title,
    url: location.href,
    text: (document.body ? document.body.innerText : '').slice(0, 8000),
    elements: items,
    ax: ax
  }});
}})()"#
            );
            let value = session
                .call(
                    "Runtime.evaluate",
                    json!({"expression": expr, "returnByValue": true}),
                    timeout,
                )
                .await?;
            let text = value["result"]["value"].as_str().unwrap_or("{}");
            let mut snapshot: Value =
                serde_json::from_str(text).unwrap_or_else(|_| json!({"title": "", "text": text}));
            let accessibility = ax_summary(snapshot.get("ax"), limit);
            snapshot["accessibility"] = Value::Array(accessibility);
            Ok(snapshot)
        }
        Action::Click { selector, .. } => {
            let sel_json = serde_json::to_string(&selector).map_err(|e| e.to_string())?;
            let expr = format!(
                r#"(() => {{
  const el = document.querySelector({sel_json});
  if (!el) return JSON.stringify({{ok: false, error: 'selector not found'}});
  el.scrollIntoView({{block: 'center'}});
  el.click();
  return JSON.stringify({{ok: true, url: location.href, title: document.title}});
}})()"#
            );
            let value = session
                .call(
                    "Runtime.evaluate",
                    json!({"expression": expr, "returnByValue": true}),
                    timeout,
                )
                .await?;
            let text = value["result"]["value"].as_str().unwrap_or("{}");
            Ok(serde_json::from_str(text).unwrap_or_else(|_| json!({"ok": false, "raw": text})))
        }
        Action::Type {
            selector,
            text: typed,
            submit,
            ..
        } => {
            let sel_json = serde_json::to_string(&selector).map_err(|e| e.to_string())?;
            let text_json = serde_json::to_string(&typed).map_err(|e| e.to_string())?;
            let expr = format!(
                r#"(() => {{
  const el = document.querySelector({sel_json});
  if (!el) return JSON.stringify({{ok: false, error: 'selector not found'}});
  el.focus();
  if ('value' in el) {{ el.value = {text_json}; }} else {{ el.textContent = {text_json}; }}
  el.dispatchEvent(new Event('input', {{bubbles: true}}));
  el.dispatchEvent(new Event('change', {{bubbles: true}}));
  if ({submit} && el.form) {{ el.form.requestSubmit ? el.form.requestSubmit() : el.form.submit(); }}
  return JSON.stringify({{ok: true, url: location.href, title: document.title}});
}})()"#
            );
            let value = session
                .call(
                    "Runtime.evaluate",
                    json!({"expression": expr, "returnByValue": true}),
                    timeout,
                )
                .await?;
            let text = value["result"]["value"].as_str().unwrap_or("{}");
            Ok(serde_json::from_str(text).unwrap_or_else(|_| json!({"ok": false, "raw": text})))
        }
        Action::Screenshot { path, .. } => {
            let value = session
                .call(
                    "Page.captureScreenshot",
                    json!({"format": "png", "captureBeyondViewport": true}),
                    timeout,
                )
                .await?;
            let data = value["data"]
                .as_str()
                .ok_or_else(|| "Chrome returned no screenshot".to_string())?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .map_err(|error| error.to_string())?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("{}: {error}", parent.display()))?;
            }
            std::fs::write(&path, &bytes)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            Ok(json!({"path": path.display().to_string(), "bytes": bytes.len()}))
        }
        Action::Eval { expression, .. } => {
            let value = session
                .call(
                    "Runtime.evaluate",
                    json!({
                        "expression": expression,
                        "returnByValue": true,
                        "awaitPromise": true,
                    }),
                    timeout,
                )
                .await?;
            Ok(value)
        }
    }
}

pub async fn execute_operator_action(input: Value, workspace: &Path) -> Result<Value, String> {
    let action = input["action"].as_str().unwrap_or_default();
    if action == "eval" && !eval_enabled_by_env() {
        return Err(
            "browser eval is disabled by default; set MIAO_BROWSER_EVAL=1 to opt in".into(),
        );
    }
    execute_tool(input, workspace).await
}

fn eval_enabled_by_env() -> bool {
    matches!(
        std::env::var("MIAO_BROWSER_EVAL").ok().as_deref(),
        Some("1" | "true" | "TRUE" | "yes")
    )
}

const COMMON_DEV_PORTS: &[(u16, &str)] = &[
    (3000, "dev"),
    (3001, "dev"),
    (3002, "dev"),
    (4000, "dev"),
    (4173, "vite-preview"),
    (4200, "angular"),
    (4321, "astro"),
    (5000, "dev"),
    (5173, "vite"),
    (5174, "vite"),
    (8000, "http"),
    (8080, "http"),
    (8888, "http"),
    (9000, "http"),
];

pub async fn detect_local_dev_ports() -> Vec<Value> {
    probe_loopback_ports(COMMON_DEV_PORTS).await
}

pub async fn probe_loopback_ports(candidates: &[(u16, &str)]) -> Vec<Value> {
    let mut set = tokio::task::JoinSet::new();
    for &(port, label) in candidates {
        let label = label.to_owned();
        set.spawn(async move {
            let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
            let reachable = tokio::time::timeout(
                Duration::from_millis(120),
                tokio::net::TcpStream::connect(addr),
            )
            .await
            .is_ok_and(|res| res.is_ok());
            reachable.then_some((port, label))
        });
    }
    let mut found = Vec::new();
    while let Some(res) = set.join_next().await {
        if let Ok(Some((port, label))) = res {
            found.push((port, label));
        }
    }
    found.sort_by_key(|(port, _)| *port);
    found
        .into_iter()
        .map(|(port, label)| {
            json!({
                "port": port,
                "label": label,
                "url": format!("http://127.0.0.1:{port}"),
            })
        })
        .collect()
}

pub fn enabled_by_env() -> bool {
    matches!(
        std::env::var("MIAO_BROWSER_USE").ok().as_deref(),
        Some("1" | "true" | "TRUE" | "yes")
    )
}

/// `browser_eval` runs arbitrary JavaScript in the page, so it is opt-in per
/// the browser ADR; everything else in the tool family works without it.
pub(crate) fn eval_opted_in() -> bool {
    matches!(
        std::env::var("MIAO_BROWSER_EVAL").ok().as_deref(),
        Some("1" | "true" | "TRUE" | "yes")
    )
}

pub fn tool_definition() -> crate::protocol::ToolDefinition {
    crate::protocol::ToolDefinition {
        name: "browser_use".into(),
        description: "Control a local Chrome/Chromium/Edge browser over native CDP (no Node/Playwright required). Supports attaching to an already-open debugging port (`attach_port`, preserving user login state) or launching an isolated headless profile. Actions: open, snapshot, click, type, screenshot, eval.".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["open", "snapshot", "click", "type", "screenshot", "eval"]
                },
                "url": { "type": "string" },
                "selector": { "type": "string" },
                "text": { "type": "string" },
                "submit": { "type": "boolean" },
                "expression": { "type": "string" },
                "path": { "type": "string" },
                "attach_port": { "type": "integer", "minimum": 1024, "maximum": 65535 },
                "max_elements": { "type": "integer", "minimum": 1, "maximum": 200 }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
    }
}

pub async fn execute_tool(input: Value, workspace: &Path) -> Result<Value, String> {
    let kind = input["action"]
        .as_str()
        .ok_or_else(|| "browser_use requires an action".to_string())?;
    let url = input["url"].as_str().map(str::to_owned);
    let attach_port = input["attach_port"]
        .as_u64()
        .and_then(|p| u16::try_from(p).ok());
    let action = match kind {
        "open" => Action::Open(url.ok_or_else(|| "open requires url".to_string())?),
        "snapshot" => Action::Snapshot {
            url,
            max_elements: input["max_elements"].as_u64().unwrap_or(60) as usize,
        },
        "click" => Action::Click {
            url,
            selector: input["selector"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "click requires selector".to_string())?
                .to_owned(),
        },
        "type" => Action::Type {
            url,
            selector: input["selector"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "type requires selector".to_string())?
                .to_owned(),
            text: input["text"]
                .as_str()
                .ok_or_else(|| "type requires text".to_string())?
                .to_owned(),
            submit: input["submit"].as_bool().unwrap_or(false),
        },
        "screenshot" => {
            let target_url = url.ok_or_else(|| "screenshot requires url".to_string())?;
            let path = match input["path"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw) => resolve_workspace_output_path(workspace, raw)?,
                None => workspace.join(".miao/browser-screenshot.png"),
            };
            Action::Screenshot {
                url: target_url,
                path,
            }
        }
        "eval" => {
            if !eval_opted_in() {
                return Err(
                    "browser eval is opt-in: it runs arbitrary JavaScript in the page. Set MIAO_BROWSER_EVAL=1 to enable"
                        .to_string(),
                );
            }
            Action::Eval {
                url: url.ok_or_else(|| "eval requires url".to_string())?,
                expression: input["expression"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| "eval requires expression".to_string())?
                    .to_owned(),
            }
        }
        other => return Err(format!("unsupported browser_use action: {other}")),
    };
    execute_with_options(
        action,
        workspace,
        None,
        None,
        attach_port,
        Duration::from_secs(30),
    )
    .await
}

fn require_http_url(url: &str) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|error| error.to_string())?;
    if matches!(parsed.scheme(), "http" | "https") {
        Ok(())
    } else {
        Err("browser URLs must use http or https".into())
    }
}

async fn wait_for_port(path: &Path, timeout: Duration) -> Result<(u16, String), String> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Ok(body) = std::fs::read_to_string(path) {
            if let Some(port) = body
                .lines()
                .next()
                .and_then(|line| line.trim().parse().ok())
            {
                let browser = body.lines().nth(1).unwrap_or_default().trim().to_owned();
                return Ok((port, browser));
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("Chrome did not open its debugging port".into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn resolve_workspace_output_path(workspace: &Path, raw: &str) -> Result<PathBuf, String> {
    let root = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let candidate = {
        let p = PathBuf::from(raw);
        if p.is_absolute() {
            p
        } else {
            root.join(p)
        }
    };
    let mut normalized = PathBuf::new();
    for comp in candidate.components() {
        match comp {
            std::path::Component::ParentDir => {
                if !normalized.pop() {
                    return Err("screenshot path escapes workspace".into());
                }
            }
            std::path::Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    if !normalized.starts_with(&root) {
        return Err("screenshot path must stay inside the workspace".into());
    }
    Ok(normalized)
}

async fn wait_for_page(port: u16, timeout: Duration) -> Result<String, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|error| error.to_string())?;
    loop {
        let response = client
            .get(format!("http://127.0.0.1:{port}/json/list"))
            .send()
            .await;
        if let Ok(response) = response {
            if let Ok(targets) = response.json::<Value>().await {
                if let Some(target) = targets.as_array().and_then(|targets| {
                    targets.iter().find(|target| {
                        target["type"] == "page" && target["webSocketDebuggerUrl"].is_string()
                    })
                }) {
                    return Ok(target["webSocketDebuggerUrl"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned());
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("Chrome did not expose a page target".into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn wait_for_load(session: &mut Session, timeout: Duration) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let value = session
            .call(
                "Runtime.evaluate",
                json!({"expression": "document.readyState", "returnByValue": true}),
                timeout,
            )
            .await?;
        if value["result"]["value"] == "complete" {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("page did not finish loading".into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub fn find_chrome(overridden: Option<&str>) -> Option<PathBuf> {
    if let Some(path) = overridden {
        return Path::new(path).is_file().then(|| PathBuf::from(path));
    }
    if let Some(path) = std::env::var_os("MIAO_CHROME") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut candidates = vec![
        PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"),
        PathBuf::from("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"),
        PathBuf::from("/Applications/Chromium.app/Contents/MacOS/Chromium"),
        PathBuf::from("/opt/google/chrome/chrome"),
        PathBuf::from("/usr/bin/google-chrome"),
        PathBuf::from("/usr/bin/google-chrome-stable"),
        PathBuf::from("/usr/bin/chromium"),
        PathBuf::from("/usr/bin/chromium-browser"),
        PathBuf::from("/usr/bin/microsoft-edge"),
    ];
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(&program_files).join("Google/Chrome/Application/chrome.exe"));
        candidates
            .push(PathBuf::from(&program_files).join("Microsoft/Edge/Application/msedge.exe"));
    }
    if let Some(program_files_x86) = std::env::var_os("ProgramFiles(x86)") {
        candidates
            .push(PathBuf::from(program_files_x86).join("Microsoft/Edge/Application/msedge.exe"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("Google/Chrome/Application/chrome.exe"));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for name in [
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "chrome",
            "msedge",
            "microsoft-edge",
        ] {
            for directory in std::env::split_paths(&path) {
                let candidate = directory.join(if cfg!(windows) {
                    format!("{name}.exe")
                } else {
                    name.to_owned()
                });
                candidates.push(candidate);
            }
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_http_and_https_urls_are_browser_addresses() {
        assert!(require_http_url("https://example.com/a?b=1").is_ok());
        assert!(require_http_url("http://127.0.0.1:8080/").is_ok());
        assert!(require_http_url("file:///etc/passwd").is_err());
        assert!(require_http_url("javascript:alert(1)").is_err());
        assert!(require_http_url("not a url").is_err());
    }

    #[test]
    fn an_explicit_missing_chrome_is_not_silently_replaced() {
        assert!(find_chrome(Some("/definitely/missing/chrome")).is_none());
    }

    #[tokio::test]
    async fn eval_is_opt_in_and_names_the_switch_when_refused() {
        let input = serde_json::json!({
            "action": "eval",
            "url": "https://example.com/",
            "expression": "document.title"
        });
        std::env::remove_var("MIAO_BROWSER_EVAL");
        let refused = execute_tool(input.clone(), Path::new("/tmp"))
            .await
            .unwrap_err();
        assert!(refused.contains("opt-in"), "{refused}");
        assert!(refused.contains("MIAO_BROWSER_EVAL=1"), "{refused}");

        // The switch itself, tested without touching a real browser: opting
        // in must flip the gate off deterministically.
        assert!(!eval_opted_in());
        std::env::set_var("MIAO_BROWSER_EVAL", "1");
        assert!(eval_opted_in());
        std::env::remove_var("MIAO_BROWSER_EVAL");
        assert!(!eval_opted_in());
        let _ = input; // the refusal above already exercised the real path
    }

    #[test]
    fn the_accessibility_summary_drops_empty_names_and_caps() {
        let raw = serde_json::json!([
            {"role": "h1", "name": "  Title  "},
            {"role": "nav", "name": ""},
            {"role": "main", "name": "content"},
            {"role": "footer", "name": "   "}
        ]);
        let summary = ax_summary(Some(&raw), 80);
        assert_eq!(summary.len(), 2);
        assert_eq!(summary[0]["role"], "h1");
        assert_eq!(summary[0]["name"], "Title");
        assert_eq!(summary[1]["role"], "main");

        let cap = serde_json::json!([
            {"role": "h1", "name": "a"},
            {"role": "h2", "name": "b"},
            {"role": "h3", "name": "c"}
        ]);
        assert_eq!(ax_summary(Some(&cap), 2).len(), 2);
        assert!(ax_summary(None, 80).is_empty());
    }

    #[test]
    fn browser_use_definition_declares_interactive_and_attach_fields() {
        let def = tool_definition();
        assert_eq!(def.name, "browser_use");
        let props = def.input_schema["properties"].as_object().unwrap();
        assert!(props.contains_key("attach_port"));
        assert!(props.contains_key("selector"));
        assert!(props.contains_key("max_elements"));
    }

    #[tokio::test]
    async fn operator_eval_is_blocked_by_default() {
        let res = execute_operator_action(
            json!({ "action": "eval", "url": "http://127.0.0.1:3000", "expression": "1+1" }),
            Path::new("."),
        )
        .await;
        if !eval_enabled_by_env() {
            assert!(res.is_err());
            assert!(res.unwrap_err().contains("MIAO_BROWSER_EVAL"));
        }
    }

    #[tokio::test]
    async fn probe_loopback_ports_detects_bound_listener() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let found = probe_loopback_ports(&[(port, "test-dev")]).await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["port"].as_u64(), Some(u64::from(port)));
        assert_eq!(found[0]["label"].as_str(), Some("test-dev"));
        assert_eq!(
            found[0]["url"].as_str(),
            Some(format!("http://127.0.0.1:{port}").as_str())
        );
    }
}
