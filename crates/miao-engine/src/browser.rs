//! A small native Chrome DevTools Protocol client for `miao browser`.
//!
//! The session drives the installed Chrome/Chromium headlessly over a local
//! debugging port. It is a browser, not a page fetcher: scripts run in the page,
//! cookies live in a persistent profile, and screenshots are the rendered page.
//! There is no Playwright or Node dependency.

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
    Screenshot { url: String, path: PathBuf },
    Eval { url: String, expression: String },
}

struct Session {
    child: Child,
    socket: WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
    browser: Option<WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>>,
    next: u64,
    pgid: i32,
}

impl Drop for Session {
    fn drop(&mut self) {
        #[cfg(unix)]
        if self.pgid != 0 {
            unsafe {
                libc::kill(-self.pgid, libc::SIGKILL);
            }
        }
        let _ = self.child.start_kill();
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
    let url = match &action {
        Action::Open(url) | Action::Screenshot { url, .. } | Action::Eval { url, .. } => url,
    };
    require_http_url(url)?;
    let chrome = find_chrome(chrome).ok_or_else(|| {
        "Chrome/Chromium not found; set MIAO_CHROME to its executable".to_string()
    })?;
    let profile = profile
        .map(Path::to_path_buf)
        .unwrap_or_else(|| workspace.join(".miao/browser-profile"));
    std::fs::create_dir_all(&profile).map_err(|error| format!("{}: {error}", profile.display()))?;
    for lock in [
        "SingletonLock",
        "SingletonSocket",
        "SingletonCookie",
        "DevToolsActivePort",
    ] {
        let _ = std::fs::remove_file(profile.join(lock));
    }
    let mut command = Command::new(&chrome);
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
    let child = command
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", chrome.display()))?;
    let pgid = child.id().unwrap_or(0) as i32;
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
    let mut session = Session {
        child,
        socket,
        browser,
        next: 1,
        pgid,
    };
    let outcome = drive(&mut session, action, timeout).await;
    shutdown(&mut session).await;
    outcome
}

async fn shutdown(session: &mut Session) {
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
    if tokio::time::timeout(Duration::from_secs(5), session.child.wait())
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
    if tokio::time::timeout(Duration::from_secs(3), session.child.wait())
        .await
        .is_err()
    {
        #[cfg(unix)]
        if session.pgid != 0 {
            unsafe {
                libc::kill(-session.pgid, libc::SIGKILL);
            }
        }
        let _ = session.child.kill().await;
        let _ = session.child.wait().await;
    }
}

async fn drive(session: &mut Session, action: Action, timeout: Duration) -> Result<Value, String> {
    let url = match &action {
        Action::Open(url) | Action::Screenshot { url, .. } | Action::Eval { url, .. } => url,
    };
    session.call("Page.enable", json!({}), timeout).await?;
    session.call("Runtime.enable", json!({}), timeout).await?;
    session
        .call("Page.navigate", json!({"url": url}), timeout)
        .await?;
    wait_for_load(session, timeout).await?;
    match action {
        Action::Open(_) => {
            let value = session
                .call(
                    "Runtime.evaluate",
                    json!({
                        "expression": "JSON.stringify({title: document.title, text: (document.body ? document.body.innerText : '').slice(0, 20000)})",
                        "returnByValue": true,
                    }),
                    timeout,
                )
                .await?;
            let text = value["result"]["value"].as_str().unwrap_or("{}");
            Ok(serde_json::from_str(text).unwrap_or_else(|_| json!({"title": "", "text": text})))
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

async fn wait_for_page(port: u16, timeout: Duration) -> Result<String, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let response = reqwest::get(format!("http://127.0.0.1:{port}/json/list")).await;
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
        PathBuf::from("/Applications/Chromium.app/Contents/MacOS/Chromium"),
        PathBuf::from("/opt/google/chrome/chrome"),
        PathBuf::from("/usr/bin/google-chrome"),
        PathBuf::from("/usr/bin/google-chrome-stable"),
        PathBuf::from("/usr/bin/chromium"),
        PathBuf::from("/usr/bin/chromium-browser"),
    ];
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(program_files).join("Google/Chrome/Application/chrome.exe"));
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
}
