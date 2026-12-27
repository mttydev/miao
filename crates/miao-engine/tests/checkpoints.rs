use miao_engine::protocol::{Delivery, Input};
use miao_engine::store::Store;
use std::fs;
use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@local")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@local")
        .output()
        .expect("git should execute");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn input(session: &str, id: &str, prompt: &str) -> Input {
    Input {
        agent_references: Default::default(),
        command: None,
        session_id: session.into(),
        input_id: id.into(),
        prompt: prompt.into(),
        delivery: Delivery::Steer,
    }
}

async fn setup_session(dir: &Path, workspace: &Path, session_id: &str) -> Store {
    let store = Store::open(dir.join("engine.db")).await.unwrap();
    store
        .initialize(session_id, "checkpoint-test", workspace.to_str().unwrap())
        .await
        .unwrap();
    store
}

#[tokio::test]
async fn store_atomic_git_ref_checkpoint_and_rewind_with_zero_pollution() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("repo");
    fs::create_dir_all(&workspace).unwrap();
    git(&workspace, &["init", "-b", "main"]);
    git(&workspace, &["config", "core.autocrlf", "false"]);
    fs::write(
        workspace.join("app.rs"),
        "fn main() { println!(\"v1\"); }\n",
    )
    .unwrap();
    git(&workspace, &["add", "app.rs"]);
    git(&workspace, &["commit", "-m", "init"]);

    let store = setup_session(dir.path(), &workspace, "s1").await;

    // Turn 1: user prompt + assistant reply + hidden ref capture.
    store.admit(input("s1", "u1", "first turn")).await.unwrap();
    let promoted1 = store.promote("s1", true).await.unwrap();
    assert_eq!(promoted1.len(), 1);
    let a1 = store
        .message(
            "s1",
            "assistant",
            serde_json::json!([{"type": "text", "text": "done v1"}]),
        )
        .await
        .unwrap();
    let c1 = store.capture_turn_checkpoint("s1", a1.seq).await.unwrap();
    assert_eq!(c1["status"], "captured");
    assert_eq!(c1["degraded"], false);
    assert_eq!(c1["git_ref"], "refs/miao/turn/s1-1");

    // Turn 2: edit app.rs + create extra.rs + assistant reply + hidden ref capture.
    fs::write(
        workspace.join("app.rs"),
        "fn main() { println!(\"v2\"); }\n",
    )
    .unwrap();
    fs::write(workspace.join("extra.rs"), "// added in turn 2\n").unwrap();
    store.admit(input("s1", "u2", "second turn")).await.unwrap();
    store.promote("s1", true).await.unwrap();
    let a2 = store
        .message(
            "s1",
            "assistant",
            serde_json::json!([{"type": "text", "text": "done v2"}]),
        )
        .await
        .unwrap();
    let c2 = store.capture_turn_checkpoint("s1", a2.seq).await.unwrap();
    assert_eq!(c2["git_ref"], "refs/miao/turn/s1-2");

    let listed = store.list_turn_checkpoints("s1").await.unwrap();
    assert_eq!(listed["checkpoints"].as_array().unwrap().len(), 2);

    // Rewind atomically back to turn 1 boundary: restores files + rewinds turn 2 messages.
    let rewound = store
        .rewind_turn_checkpoint("s1", Some(a1.seq), None, false)
        .await
        .unwrap();
    assert_eq!(rewound["mode"], "atomic_git_ref");
    assert_eq!(rewound["degraded"], false);
    assert_eq!(rewound["reverted"], 2); // u2 + a2
    assert_eq!(
        fs::read_to_string(workspace.join("app.rs")).unwrap(),
        "fn main() { println!(\"v1\"); }\n"
    );
    assert!(!workspace.join("extra.rs").exists());

    // Conversation history only has Turn 1 (u1 + a1).
    let history = store.history("s1").await.unwrap();
    assert_eq!(history.len(), 2);

    // Zero workspace/branch pollution.
    assert_eq!(git(&workspace, &["status", "--porcelain"]).trim(), "");
    let heads = git(
        &workspace,
        &["for-each-ref", "--format=%(refname)", "refs/heads"],
    );
    assert_eq!(heads.trim(), "refs/heads/main");
    let miao_refs = git(
        &workspace,
        &["for-each-ref", "--format=%(refname)", "refs/miao"],
    );
    assert!(miao_refs.contains("refs/miao/turn/s1-1"));
    assert!(!workspace.join(".miao/checkpoints").exists());
}

#[tokio::test]
async fn store_rewind_detects_external_conflict_and_allows_force() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("repo");
    fs::create_dir_all(&workspace).unwrap();
    git(&workspace, &["init", "-b", "main"]);
    git(&workspace, &["config", "core.autocrlf", "false"]);
    fs::write(workspace.join("lib.rs"), "pub const V: u32 = 1;\n").unwrap();
    git(&workspace, &["add", "lib.rs"]);
    git(&workspace, &["commit", "-m", "init"]);

    let store = setup_session(dir.path(), &workspace, "s2").await;
    store.admit(input("s2", "u1", "turn 1")).await.unwrap();
    store.promote("s2", true).await.unwrap();
    let a1 = store
        .message(
            "s2",
            "assistant",
            serde_json::json!([{"type": "text", "text": "ok"}]),
        )
        .await
        .unwrap();
    store.capture_turn_checkpoint("s2", a1.seq).await.unwrap();

    // Turn 2 edits lib.rs and captures checkpoint.
    fs::write(workspace.join("lib.rs"), "pub const V: u32 = 2;\n").unwrap();
    store.admit(input("s2", "u2", "turn 2")).await.unwrap();
    store.promote("s2", true).await.unwrap();
    let a2 = store
        .message(
            "s2",
            "assistant",
            serde_json::json!([{"type": "text", "text": "ok2"}]),
        )
        .await
        .unwrap();
    store.capture_turn_checkpoint("s2", a2.seq).await.unwrap();

    // External modification after Turn 2.
    fs::write(workspace.join("lib.rs"), "pub const V: u32 = 999;\n").unwrap();

    let err = store
        .rewind_turn_checkpoint("s2", Some(a1.seq), None, false)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("checkpoint_conflict"),
        "expected conflict json: {msg}"
    );
    assert!(
        msg.contains("pub const V: u32 = 1;"),
        "must report target side: {msg}"
    );
    assert!(
        msg.contains("pub const V: u32 = 999;"),
        "must report current side: {msg}"
    );
    // History must NOT have been rewound on conflict!
    assert_eq!(store.history("s2").await.unwrap().len(), 4);

    // Passing force=true overwrites the conflict and rewinds conversation atomically.
    let forced = store
        .rewind_turn_checkpoint("s2", Some(a1.seq), None, true)
        .await
        .unwrap();
    assert_eq!(forced["conflicts_overwritten"].as_array().unwrap().len(), 1);
    assert_eq!(
        fs::read_to_string(workspace.join("lib.rs")).unwrap(),
        "pub const V: u32 = 1;\n"
    );
    assert_eq!(store.history("s2").await.unwrap().len(), 2);
}

#[tokio::test]
async fn store_non_git_workspace_explicitly_degrades_to_conversation_only() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("plain-dir");
    fs::create_dir_all(&workspace).unwrap();
    fs::write(workspace.join("notes.txt"), "user text\n").unwrap();

    let store = setup_session(dir.path(), &workspace, "s3").await;
    store.admit(input("s3", "u1", "first")).await.unwrap();
    store.promote("s3", true).await.unwrap();
    let a1 = store
        .message(
            "s3",
            "assistant",
            serde_json::json!([{"type": "text", "text": "r1"}]),
        )
        .await
        .unwrap();
    let c1 = store.capture_turn_checkpoint("s3", a1.seq).await.unwrap();
    assert_eq!(c1["status"], "degraded");
    assert_eq!(c1["degraded"], true);
    assert_eq!(c1["reason"], "not_a_git_repository");

    store.admit(input("s3", "u2", "second")).await.unwrap();
    store.promote("s3", true).await.unwrap();
    let _a2 = store
        .message(
            "s3",
            "assistant",
            serde_json::json!([{"type": "text", "text": "r2"}]),
        )
        .await
        .unwrap();
    fs::write(workspace.join("notes.txt"), "edited text\n").unwrap();

    let rewound = store
        .rewind_turn_checkpoint("s3", Some(a1.seq), None, false)
        .await
        .unwrap();
    assert_eq!(rewound["mode"], "conversation_only");
    assert_eq!(rewound["degraded"], true);
    assert_eq!(rewound["reason"], "not_a_git_repository");
    assert!(rewound["notice"]
        .as_str()
        .unwrap()
        .contains("not a git repository"));
    assert_eq!(rewound["reverted"], 2);
    // Conversation rewound, workspace untouched, zero `.miao/checkpoints/` pollution.
    assert_eq!(store.history("s3").await.unwrap().len(), 2);
    assert_eq!(
        fs::read_to_string(workspace.join("notes.txt")).unwrap(),
        "edited text\n"
    );
    assert!(!workspace.join(".miao/checkpoints").exists());
}
