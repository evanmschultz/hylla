//! Integration test: who a linked file's first open asks, decided by the route the link was
//! written through. A link an agent writes through the real `hylla serve` over stdio records no
//! trust, so opening it asks the person first; the same link written through the desktop's own
//! write path is the person's, and opens with no prompt.
//!
//! Driven over stdio because the claim is about the MCP route as it ships: an in-process call
//! would pass with a trust write added anywhere outside it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_fe_api::dto::{CardCommentRequest, LinkLines, LinkRequest, LinkRequestTarget};
use hylla_fe_api::testing::git_repo::GitRepo;
use hylla_fe_api::work_board::{LinkRead, link_read};
use hylla_settings::{FileTrust, SettingsDb};
use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph, WorkNodeKind};
use serde_json::{Value, json};

use crate::settings_rows;

const AGENT_CARD: &str = "agent-linked";
const PERSON_CARD: &str = "person-linked";
const FILE: &str = "src/lib.rs";

fn numbered(n: usize) -> Vec<u8> {
    (1..=n)
        .map(|i| format!("line {i}\n"))
        .collect::<String>()
        .into_bytes()
}

/// A committed project, the serve's data root beside it, and two board cards.
struct Sandbox {
    _dir: tempfile::TempDir,
    project: PathBuf,
    data_dir: PathBuf,
}

impl Sandbox {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = std::fs::canonicalize(dir.path()).expect("real");
        let project = base.join("project");
        std::fs::create_dir(&project).expect("project");
        let repo = GitRepo::init(&project);
        let files: [(&str, &[u8]); 1] = [(FILE, &numbered(10))];
        repo.commit("main", None, &files);
        repo.checkout("main", &files);
        let data_dir = base.join("state");
        settings_rows::declare_serve(
            &data_dir,
            ":memory:",
            settings_rows::UNREACHABLE_EMBED_BASE_URL,
        );
        // Declared as the person declares it: an agent's MCP call would wait for their yes.
        settings_rows::settings_set(
            &data_dir,
            hylla_settings::ATTACHMENT_LIMITS_KEY,
            &json!({"max_bytes": 1024 * 1024}).to_string(),
        );
        let sandbox = Self {
            _dir: dir,
            project,
            data_dir,
        };
        let work = sandbox.work().await;
        for key in [AGENT_CARD, PERSON_CARD] {
            work.create_card(
                NewCard {
                    key: key.to_owned(),
                    author: Author::new("orchestrator").expect("author"),
                    title: key.to_owned(),
                    column: "backlog".to_owned(),
                    body: "b".to_owned(),
                    to: Vec::new(),
                },
                &DeclaredColumns::new(["backlog"]).expect("columns"),
            )
            .await
            .expect("card");
        }
        sandbox
    }

    async fn work(&self) -> WorkGraph {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
        let path = Utf8PathBuf::from_path_buf(self.data_dir.join("work.db")).expect("utf8");
        WorkGraph::open_at(&path, &cascade).await.expect("work.db")
    }

    async fn settings(&self) -> SettingsDb {
        SettingsDb::open(
            Utf8PathBuf::from_path_buf(self.data_dir.join("settings.db")).expect("utf8"),
        )
        .await
        .expect("settings.db")
    }

    fn file(&self) -> String {
        self.project.join(FILE).display().to_string()
    }

    /// The one attachment on `card`'s thread, with its id.
    async fn linked_file(&self, work: &WorkGraph, card: &str) -> (String, String, String) {
        let id = work.id_for(WorkNodeKind::Card, card).expect("id");
        let files = work.card_files(&id).await.expect("files");
        let [node] = files.as_slice() else {
            panic!("one linked file on {card}: {files:?}");
        };
        let file = node.attachment.as_ref().expect("a file");
        assert!(file.pinned().is_some(), "the link pins the file: {file:?}");
        (
            node.id.to_string(),
            file.path().to_owned(),
            file.sha256().to_owned(),
        )
    }
}

/// Serves `initialize` then one `tools/call` from `cwd`, and returns its response.
fn serve_one_call(data_dir: &Path, cwd: &Path, name: &str, args: Value) -> Value {
    let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", data_dir)
        .arg("serve")
        .current_dir(cwd)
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
                    "clientInfo": {"name": "card-links-test", "version": "0.1.0"},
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
    stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|v| v.get("id") == Some(&json!(2)))
        .unwrap_or_else(|| panic!("no response; stdout={stdout:?} stderr={stderr}"))
}

/// T17. The agent's link, written over stdio, leaves no trust row for the pinned file, and
/// opening it asks; the person's link to the same file, written through the desktop's path, is
/// recorded trusted at write and opens with no prompt.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_link_asks_on_first_open_and_the_persons_does_not() {
    let sandbox = Sandbox::new().await;

    let response = serve_one_call(
        &sandbox.data_dir,
        &sandbox.project,
        "hylla_card_comment",
        json!({
            "card_key": AGENT_CARD,
            "author": "orchestrator",
            "body": "see [the lines](./ref/r1)",
            "links": [{
                "key": "r1",
                "target": {"kind": "file", "path": sandbox.file(), "lines": {"start": 2, "end": 4}},
            }],
        }),
    );
    // A refusal may come as a JSON-RPC error or as a result marked isError; both are ruled out.
    assert!(response.get("error").is_none(), "{response}");
    assert!(response.get("result").is_some(), "{response}");
    assert_ne!(response["result"]["isError"], json!(true), "{response}");

    let work = sandbox.work().await;
    let settings = sandbox.settings().await;
    let (agent_file, path, sha256) = sandbox.linked_file(&work, AGENT_CARD).await;
    assert_eq!(path, sandbox.file());
    assert_eq!(
        settings
            .file_trust_check(&path, &sha256)
            .await
            .expect("trust read"),
        FileTrust::Unknown,
        "the agent's write recorded no trust row"
    );
    let read = link_read(&work, &settings, &agent_file)
        .await
        .expect("link read");
    assert!(
        matches!(read, LinkRead::TrustRequired { .. }),
        "the first open asks: {read:?}"
    );

    let person_card = work.id_for(WorkNodeKind::Card, PERSON_CARD).expect("id");
    hylla_fe_api::card_write::card_comment(
        &work,
        &settings,
        &Author::new("developer").expect("author"),
        CardCommentRequest {
            card_id: person_card.to_string(),
            key: "person-link".to_owned(),
            text: "see [the lines](./ref/r1)".to_owned(),
            to: Some(vec!["orchestrator".to_owned()]),
            attachments: Vec::new(),
            markups: Vec::new(),
            label: None,
            links: vec![LinkRequest {
                key: "r1".to_owned(),
                target: LinkRequestTarget::File {
                    path: sandbox.file(),
                    lines: Some(LinkLines { start: 2, end: 4 }),
                    branch: None,
                },
            }],
        },
    )
    .await
    .expect("the person's comment");
    let (person_file, path, sha256) = sandbox.linked_file(&work, PERSON_CARD).await;
    assert_eq!(
        settings
            .file_trust_check(&path, &sha256)
            .await
            .expect("trust read"),
        FileTrust::Trusted,
        "the person's own link is trusted at write"
    );
    let read = link_read(&work, &settings, &person_file)
        .await
        .expect("link read");
    assert!(
        matches!(read, LinkRead::Pinned { .. }),
        "the person's link opens with no prompt: {read:?}"
    );
}
