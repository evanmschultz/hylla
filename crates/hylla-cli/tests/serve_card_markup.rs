//! Integration test: an agent reading a card through the real `hylla` binary
//! sees a marked copy on the person's comment as a copy, and of which file
//! (DL-585 items 1-2). The wire is the claim: a unit test on `AttachmentDto`
//! would pass with the field dropped on the way out.

use std::io::Write;
use std::process::{Command, Stdio};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, CopyOf, DeclaredColumns, NewAttachment, NewCard,
    NewWorkNode, WorkGraph, WorkNodeKind,
};
use serde_json::{Value, json};

const CARD: &str = "markup-card";

fn work_cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    cascade
}

fn probe(path: &std::path::Path, bytes: &[u8]) -> AttachmentFile {
    std::fs::write(path, bytes).expect("write file");
    AttachmentFile::probe(
        path,
        None,
        &AttachPolicy::new(std::num::NonZeroU64::new(1024 * 1024).expect("non-zero")),
    )
    .expect("probe")
}

/// Serves `initialize` then one `tools/call`; returns its structured result.
fn serve_one_call(config_path: &std::path::Path, name: &str, args: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config_path.to_str().expect("utf8"), "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    {
        let mut stdin = child.stdin.take().expect("stdin");
        for message in [
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": {"name": "card-markup-test", "version": "0.1.0"},
                },
            }),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": name, "arguments": args},
            }),
        ] {
            writeln!(stdin, "{message}").expect("write");
        }
        stdin.flush().expect("flush");
    }
    let output = child.wait_with_output().expect("serve exits on stdin EOF");
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    let stderr = String::from_utf8(output.stderr).expect("utf8");
    let response = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|v| v.get("id") == Some(&json!(2)))
        .unwrap_or_else(|| panic!("no response; stdout={stdout:?} stderr={stderr}"));
    assert!(
        response.get("error").is_none(),
        "{name}: {response} stderr={stderr}"
    );
    response["result"]["structuredContent"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_reads_a_marked_copy_as_a_copy_of_its_original() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let config_path = config_dir.path().join("hylla.toml");
    let data_dir = config_dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    std::fs::write(
        &config_path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            data_dir.to_str().expect("utf8"),
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("config");
    let desk = tempfile::tempdir().expect("desk");
    let desk = std::fs::canonicalize(desk.path()).expect("real");

    let (original_id, copy_id) = {
        let work_db = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&work_db, &work_cascade())
            .await
            .expect("open work graph");
        let person = Author::new("developer").expect("author");
        let card = work
            .create_card(
                NewCard {
                    key: CARD.to_owned(),
                    author: Author::new("orchestrator").expect("author"),
                    title: "The title is cut off".to_owned(),
                    column: "todo".to_owned(),
                    body: "see the screenshot".to_owned(),
                    to: Vec::new(),
                },
                &DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("card");
        let original = work
            .attach(
                &card.id,
                Author::new("orchestrator").expect("author"),
                probe(&desk.join("shot.png"), b"\x89PNG\r\n\x1a\noriginal"),
            )
            .await
            .expect("original");
        let (_, files) = work
            .comment_with_files(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "marked".to_owned(),
                    author: person,
                    body: "Cut off here.".to_owned(),
                    to: vec!["orchestrator".to_owned()],
                },
                &card.id,
                vec![NewAttachment {
                    file: probe(&desk.join("shot-markup.png"), b"\x89PNG\r\n\x1a\ninked"),
                    copy_of: Some(CopyOf::Attached(original.id.clone())),
                }],
            )
            .await
            .expect("the marked copy");
        (original.id.to_string(), files[0].id.to_string())
    };

    let card = serve_one_call(&config_path, "hylla_card_get", json!({"card_id": CARD}));
    let on_card = &card["attachments"][0];
    assert_eq!(on_card["attachment_id"], json!(original_id), "{card}");
    assert!(on_card.get("copy_of").is_none(), "{card}");
    let copy = &card["comments"][0]["attachments"][0];
    assert_eq!(copy["attachment_id"], json!(copy_id), "{card}");
    assert_eq!(copy["file_name"], json!("shot-markup.png"), "{card}");
    assert_eq!(copy["author"], json!("developer"), "{card}");
    assert_eq!(
        copy["copy_of"],
        json!({"attachment_id": original_id, "file_name": "shot.png"}),
        "{card}"
    );
}
