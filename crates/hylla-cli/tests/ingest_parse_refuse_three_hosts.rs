//! Parse-or-refuse, the declared artifact type
//! and the open-edit-session refusal, put to all three ingest hosts:
//! the CLI binary, `hylla_ingest` over the real `hylla serve` stdio binary, and
//! the FE contract crate's `ingest_start`, over one on-disk corpus and one
//! settings.db.
//!
//! Every refusal is checked twice: each host's answer carries the pipeline's
//! own message, and the corpus, the settings.db pin and the blob dir are READ
//! BACK afterwards to show nothing was written.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_fe_api::{FeApi, FeError, IngestRequest, LiveFeApi, SettingsPromptGate};
use hylla_model::ArtifactRef;
use hylla_settings::{LspServer, ProfileName, SettingsDb};
use serde_json::{Value, json};

const ABSENT_SERVER: &str = "hylla-absent-rust-analyzer";
const INSTALL_HINT: &str = "cargo install hylla-absent-rust-analyzer";

mod settings_rows;

struct World {
    _root: tempfile::TempDir,
    data_dir: Utf8PathBuf,
    corpus: Utf8PathBuf,
    blobs: Utf8PathBuf,
    repo: Utf8PathBuf,
}

/// The call every host makes: one repo, one artifact, one declaration.
#[derive(Clone)]
struct Call<'a> {
    artifact: &'a str,
    artifact_type: &'a str,
    prompt_set: &'a str,
    ignore: &'a [&'a str],
    /// The refusal switch. The CLI and MCP declare it; the FE request has no
    /// such field, so the FE always takes the default.
    refuse_plain_text: bool,
}

impl<'a> Call<'a> {
    fn code(artifact: &'a str) -> Self {
        Self {
            artifact,
            artifact_type: "code",
            prompt_set: "default",
            ignore: &[],
            refuse_plain_text: false,
        }
    }

    /// This call under the refusal switch.
    fn refusing(self) -> Self {
        Self {
            refuse_plain_text: true,
            ..self
        }
    }
}

/// A repo holding `files`, and a data dir seeded the way a fresh install is.
async fn world(files: &[(&str, &str)]) -> World {
    let root = tempfile::tempdir().expect("tempdir");
    let base = Utf8PathBuf::from_path_buf(root.path().to_path_buf()).expect("utf8 tempdir");
    let data_dir = base.join("state");
    let corpus = base.join("corpus.db");
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    for (path, body) in files {
        let path = repo.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("repo dir");
        std::fs::write(path, body).expect("write repo file");
    }
    let embed = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
        hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
    );
    settings_rows::declare_serve(
        data_dir.as_std_path(),
        corpus.as_str(),
        &format!("{embed}/v1"),
    );
    // The CLI's own opening seeds the shipped declarations and artifact types.
    let seeded = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", &data_dir)
        .args(["--json", "lsp", "list"])
        .output()
        .expect("spawn hylla lsp list");
    assert!(
        seeded.status.success(),
        "setup: {}",
        String::from_utf8_lossy(&seeded.stderr)
    );
    hylla_workflow::seed_shipped_defaults(&settings(&data_dir).await)
        .await
        .expect("seed the shipped prompt sets");
    World {
        blobs: base.join("mcp-blobs"),
        _root: root,
        data_dir,
        corpus,
        repo,
    }
}

async fn settings(data_dir: &Utf8Path) -> SettingsDb {
    SettingsDb::open(&data_dir.join("settings.db"))
        .await
        .expect("open settings.db")
}

/// The CLI binary: exit status, stdout, stderr.
fn cli(w: &World, call: &Call<'_>) -> (bool, String, String) {
    cli_with_options(w, call, true, &[])
}

fn cli_with_options(
    w: &World,
    call: &Call<'_>,
    json: bool,
    options: &[&str],
) -> (bool, String, String) {
    let mut args = vec![
        "ingest",
        "repo",
        w.repo.as_str(),
        "--artifact-id",
        call.artifact,
        "--mode",
        "embeddings",
        "--type",
        call.artifact_type,
        "--prompt-profile",
        call.prompt_set,
    ];
    if json {
        args.insert(0, "--json");
    }
    args.extend_from_slice(options);
    if call.refuse_plain_text {
        args.push("--refuse-plain-text");
    }
    for pattern in call.ignore {
        args.extend(["--ignore", pattern]);
    }
    let out = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", &w.data_dir)
        .args(&args)
        .output()
        .expect("spawn hylla ingest");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// `hylla_ingest` over `hylla serve`: the JSON-RPC response.
fn mcp_raw(w: &World, arguments: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", &w.data_dir)
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    let mut stdin = child.stdin.take().expect("stdin");
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": {"name": "parse-refuse", "version": "0.1.0"},
    }});
    writeln!(stdin, "{init}").expect("initialize");
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    )
    .expect("initialized");
    let request = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
        "name": "hylla_ingest",
        "arguments": arguments,
    }});
    writeln!(stdin, "{request}").expect("tools/call");
    stdin.flush().expect("flush");
    let stdout = child.stdout.take().expect("stdout");
    let mut response = None;
    for line in BufReader::new(stdout).lines() {
        let value: Value = serde_json::from_str(&line.expect("line")).expect("JSON-RPC line");
        if value.get("id") == Some(&json!(2)) {
            response = Some(value);
            break;
        }
    }
    drop(stdin);
    let output = child.wait_with_output().expect("wait for serve");
    response.unwrap_or_else(|| {
        panic!(
            "no answer; stderr={}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn mcp_arguments(w: &World, call: &Call<'_>) -> Value {
    json!({
        "repo": w.repo.as_str(),
        "artifact_id": call.artifact,
        "branch": "main",
        "version": "0.0.1",
        "mode": "embeddings",
        "blob_root": w.blobs.as_str(),
        "artifact_type": call.artifact_type,
        "prompt_profile": call.prompt_set,
        "ignore": call.ignore,
        "refuse_plain_text": call.refuse_plain_text,
    })
}

fn mcp(w: &World, call: &Call<'_>) -> Value {
    mcp_raw(w, mcp_arguments(w, call))
}

/// The refusal an MCP response carries, checked as the caller's (-32602).
fn mcp_refusal(response: &Value) -> String {
    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("the MCP ingest did not refuse: {response}"));
    assert_eq!(
        error["code"], -32602,
        "a refusal is the caller's: {response}"
    );
    error["message"].as_str().expect("message").to_owned()
}

/// The FE host the desktop app and the devserver build, over the same corpus
/// file and settings.db.
async fn fe_api(w: &World) -> LiveFeApi {
    let (storage, cascade, dim) = hylla_cli::cmd::common::open_corpus_with_cascade(
        &hylla_cli::cmd::common::HostEnv::with_data_dir(&w.data_dir),
    )
    .await
    .expect("open the corpus the CLI wrote");
    let runtime =
        hylla_ingest::resolve_content_embedding_runtime(&cascade, &dim.expect("a declared width"));
    let settings = settings(&w.data_dir).await;
    LiveFeApi::new(Arc::new(storage))
        .with_content_embedding(runtime)
        .with_language_server_source(Arc::new(settings.clone()))
        .with_lsp_workspace_root(w.data_dir.join("lsp-workspaces"))
        .with_prompt_profile_gate(Arc::new(SettingsPromptGate::new(settings)))
}

async fn fe(w: &World, call: &Call<'_>) -> Result<hylla_fe_api::IngestSummary, FeError> {
    fe_api(w)
        .await
        .ingest_start(IngestRequest {
            repo: w.repo.clone(),
            artifact: ArtifactRef::new(call.artifact, "main").expect("ref"),
            version: "0.0.1".into(),
            artifact_type: call.artifact_type.into(),
            prompt_profile: call.prompt_set.into(),
            ignore: call.ignore.iter().map(|p| (*p).to_owned()).collect(),
        })
        .await
}

/// One count over the corpus file, keyed on a real column (never `count(*)`).
/// A corpus whose `table` was never created holds no row of it: a refusal ahead
/// of the corpus open is the strongest form of writing nothing.
fn count(w: &World, table: &str, sql: &str, artifact: &str) -> i64 {
    let conn = rusqlite::Connection::open(w.corpus.as_std_path()).expect("open corpus file");
    let present: i64 = conn
        .query_row(
            "SELECT count(name) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |row| row.get(0),
        )
        .expect("sqlite_master");
    if present == 0 {
        return 0;
    }
    conn.query_row(sql, [artifact], |row| row.get(0))
        .expect("query")
}

/// Everything an ingest of `artifact` could have written, read back.
async fn assert_nothing_written(w: &World, artifact: &str, host: &str) {
    for (table, sql) in [
        (
            "nodes",
            "SELECT count(node_id) FROM nodes WHERE artifact_id = ?1",
        ),
        (
            "artifacts",
            "SELECT count(artifact_id) FROM artifacts WHERE artifact_id = ?1",
        ),
        (
            "snapshot_versions",
            "SELECT count(artifact_id) FROM snapshot_versions WHERE artifact_id = ?1",
        ),
        (
            "ingest_checkpoints",
            "SELECT count(artifact_id) FROM ingest_checkpoints WHERE artifact_id = ?1",
        ),
    ] {
        assert_eq!(
            count(w, table, sql, artifact),
            0,
            "{host}: a refused ingest wrote {table} rows"
        );
    }
    assert_eq!(
        settings(&w.data_dir)
            .await
            .artifact_prompt_profile_get(artifact, "main")
            .await
            .expect("read the pin"),
        None,
        "{host}: a refused ingest recorded a prompt set"
    );
    for blobs in [w.data_dir.join("blobs"), w.blobs.clone()] {
        let stored = std::fs::read_dir(&blobs).map(|d| d.count()).unwrap_or(0);
        assert_eq!(
            stored, 0,
            "{host}: a refused ingest stored blobs in {blobs}"
        );
    }
}

struct TraceHost {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    responses: std::sync::mpsc::Receiver<Result<Value, String>>,
    stdout: Option<std::thread::JoinHandle<()>>,
    stderr: Option<std::thread::JoinHandle<std::io::Result<u64>>>,
    next_id: u64,
}

impl TraceHost {
    fn open(w: &World) -> Self {
        let stderr_file =
            std::fs::File::create(w.data_dir.join("host.stderr")).expect("owned host stderr");
        let mut child = settings_rows::hylla(w.data_dir.as_std_path())
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("persistent MCP host");
        let stdout = child.stdout.take().expect("stdout");
        let mut stderr = child.stderr.take().expect("stderr");
        let (sender, responses) = std::sync::mpsc::sync_channel(16);
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let value = line
                    .map_err(|e| e.to_string())
                    .and_then(|line| serde_json::from_str(&line).map_err(|e| e.to_string()));
                if sender.send(value).is_err() {
                    break;
                }
            }
        });
        let stderr = std::thread::spawn(move || std::io::copy(&mut stderr, &mut &stderr_file));
        let mut host = Self {
            stdin: child.stdin.take(),
            child,
            responses,
            stdout: Some(reader),
            stderr: Some(stderr),
            next_id: 1,
        };
        let initialized = host.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "trace-measurement", "version": "0.0.1"},
            }),
        );
        assert!(initialized.get("result").is_some(), "{initialized}");
        host.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        host
    }

    fn send(&mut self, value: Value) {
        let stdin = self.stdin.as_mut().expect("open host");
        writeln!(stdin, "{value}")
            .and_then(|()| stdin.flush())
            .expect("MCP request");
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            let message = self
                .responses
                .recv_timeout(remaining)
                .expect("MCP response exceeded declared 60-second fixture bound")
                .expect("valid MCP response");
            if message.get("id") == Some(&json!(id)) {
                return message;
            }
        }
    }
}

impl Drop for TraceHost {
    fn drop(&mut self) {
        drop(self.stdin.take());
        // This child is created and owned by this fixture, never a shared host.
        if self.child.try_wait().expect("host status").is_none() {
            self.child.kill().expect("stop owned fixture host");
        }
        self.child.wait().expect("reap fixture host");
        // Release a reader blocked by notifications before joining it.
        let (_, empty) = std::sync::mpsc::sync_channel(1);
        drop(std::mem::replace(&mut self.responses, empty));
        self.stdout
            .take()
            .expect("stdout reader")
            .join()
            .expect("stdout joined");
        self.stderr
            .take()
            .expect("stderr reader")
            .join()
            .expect("stderr joined")
            .expect("stderr persisted");
    }
}

#[tokio::test]
async fn request_trace_persistent_mcp_cold_then_warm_measurement() {
    let w = world(&[]).await;
    hylla_test_support::fixtures::write_rust_crate(
        w.repo.as_std_path(),
        "pub fn answer() -> i32 { 42 }\npub fn caller() -> i32 { answer() }\n",
    );
    let repo = gix::init(w.repo.as_std_path()).expect("isolated fixture repository");
    std::fs::write(w.repo.join(".git/HEAD"), "ref: refs/heads/main\n").expect("fixture branch");
    let mut tree = gix::objs::Tree::empty();
    for name in ["Cargo.toml", "lib.rs"] {
        let bytes = std::fs::read(w.repo.join(name)).expect("fixture bytes");
        tree.entries.push(gix::objs::tree::Entry {
            mode: gix::objs::tree::EntryKind::Blob.into(),
            filename: name.into(),
            oid: repo.write_blob(bytes).expect("fixture blob").detach(),
        });
    }
    let tree = repo.write_object(&tree).expect("fixture tree").detach();
    let signature = gix::actor::SignatureRef {
        name: "Trace fixture".into(),
        email: "fixture@example.invalid".into(),
        time: "1700000000 +0000",
    };
    repo.commit_as(
        signature,
        signature,
        "HEAD",
        "fixture",
        tree,
        None::<gix::ObjectId>,
    )
    .expect("isolated fixture commit");
    repo.index_from_tree(&tree)
        .expect("fixture index matches committed tree")
        .write(Default::default())
        .expect("persist clean fixture index");
    let mut policy = hylla_settings::shipped_lsp_session_pool().expect("declared policy");
    policy.idle_timeout_ms = 60_000;
    policy.max_idle_sessions = 1;
    settings(&w.data_dir)
        .await
        .lsp_session_pool_set(&policy)
        .await
        .expect("warm policy");
    let mut host = TraceHost::open(&w);
    let pid = host.child.id();
    let mut session_labels = Vec::new();
    for (run, version) in [("cold", "0.0.1"), ("warm", "0.0.2")] {
        let path = w.data_dir.join(format!("{run}.jsonl"));
        let started = std::time::Instant::now();
        let response = host.request("tools/call", json!({
            "name": "hylla_ingest", "arguments": {
                "repo": w.repo.as_str(), "artifact_id": "trace-persistent-host", "branch": "main",
                "version": version, "mode": "structural", "artifact_type": "code",
                "prompt_profile": "default", "request_trace_path": path.as_str(),
                "request_trace_capacity": 4096,
            },
        }));
        assert!(response.get("error").is_none(), "{response}");
        assert_ne!(
            response.pointer("/result/isError"),
            Some(&json!(true)),
            "{response}"
        );
        assert_eq!(host.child.id(), pid);
        let events: Vec<Value> = std::fs::read_to_string(&path)
            .expect("durable run trace")
            .lines()
            .map(|line| serde_json::from_str(line).expect("JSONL event"))
            .collect();
        let initialize = events
            .iter()
            .filter(|event| event["method"] == "initialize")
            .count();
        assert_eq!(initialize, if run == "cold" { 2 } else { 0 });
        let label = events
            .iter()
            .find(|event| event["hop"] == "send")
            .expect("run made real requests")["session"]
            .clone();
        session_labels.push(label);
        println!(
            "{}",
            json!({
                "run": run, "host_pid": pid, "elapsed_ms": started.elapsed().as_millis(),
                "server_start_ms": null, "server_start_status": "not measured by request events",
                "events": events,
            })
        );
    }
    assert_eq!(
        session_labels[0], session_labels[1],
        "same warm server session"
    );
}

#[tokio::test]
async fn request_trace_cli_binary_writes_only_the_declared_file() {
    let w = world(&[("notes.md", "# Trace fixture\n\nA short document.\n")]).await;
    for enabled in [false, true] {
        let artifact = if enabled {
            "trace-cli-enabled"
        } else {
            "trace-cli-disabled"
        };
        let path = w.data_dir.join("requests.jsonl");
        let mut command = settings_rows::hylla(w.data_dir.as_std_path());
        command.args([
            "--json",
            "ingest",
            "repo",
            w.repo.as_str(),
            "--artifact-id",
            artifact,
            "--mode",
            "structural",
            "--type",
            "docs",
            "--prompt-profile",
            "default",
        ]);
        if enabled {
            command.args([
                "--request-trace-path",
                path.as_str(),
                "--request-trace-capacity",
                "64",
            ]);
        }
        let output = command.output().expect("real CLI ingest");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: Value = serde_json::from_slice(&output.stdout).expect("CLI JSON report");
        if enabled {
            assert!(path.is_file());
            assert!(String::from_utf8_lossy(&output.stdout).contains(path.as_str()));
        } else {
            assert!(!path.exists(), "no destination was declared");
            assert!(report.to_string().contains("request_trace_path"));
        }
    }
}

#[tokio::test]
async fn request_trace_invalid_capacity_refuses_in_cli_and_mcp_without_evidence() {
    let w = world(&[("notes.md", "# Trace fixture\n")]).await;
    let capacity = usize::MAX;
    let path = w.data_dir.join("invalid-capacity.jsonl");
    let artifact = "trace-cli-invalid-capacity";
    let output = settings_rows::hylla(w.data_dir.as_std_path())
        .args([
            "--json",
            "ingest",
            "repo",
            w.repo.as_str(),
            "--artifact-id",
            artifact,
            "--mode",
            "structural",
            "--type",
            "docs",
            "--prompt-profile",
            "default",
            "--request-trace-path",
            path.as_str(),
            "--request-trace-capacity",
            &capacity.to_string(),
        ])
        .output()
        .expect("real CLI refusal");
    assert!(!output.status.success());
    let failure: Value = serde_json::from_slice(&output.stdout).expect("structured CLI refusal");
    assert!(
        failure.to_string().contains("exceeds supported maximum"),
        "{failure}"
    );
    assert!(!path.exists());
    assert_nothing_written(&w, artifact, "CLI capacity refusal").await;

    let artifact = "trace-mcp-invalid-capacity";
    let response = mcp_raw(
        &w,
        json!({
            "repo": w.repo.as_str(), "artifact_id": artifact, "branch": "main",
            "version": "0.0.1", "mode": "structural", "artifact_type": "docs",
            "prompt_profile": "default", "request_trace_path": path.as_str(),
            "request_trace_capacity": capacity,
        }),
    );
    assert_eq!(
        response.pointer("/error/code"),
        Some(&json!(-32602)),
        "{response}"
    );
    assert!(
        response.to_string().contains("exceeds supported maximum"),
        "{response}"
    );
    assert!(!path.exists());
    assert_nothing_written(&w, artifact, "MCP capacity refusal").await;
}

#[tokio::test]
async fn request_trace_mcp_binary_refuses_existing_evidence_without_publication() {
    let w = world(&[("notes.md", "# Trace fixture\n")]).await;
    let path = w.data_dir.join("retained.jsonl");
    std::fs::write(&path, b"retained evidence").expect("evidence");
    let artifact = "trace-mcp-refused";
    let response = mcp_raw(
        &w,
        json!({
            "repo": w.repo.as_str(), "artifact_id": artifact, "branch": "main",
            "version": "0.0.1", "mode": "structural", "artifact_type": "docs",
            "prompt_profile": "default", "request_trace_path": path.as_str(),
            "request_trace_capacity": 64,
        }),
    );
    assert!(response.get("error").is_some(), "{response}");
    assert!(response.to_string().contains(path.as_str()), "{response}");
    assert_eq!(std::fs::read(path).expect("retained"), b"retained evidence");
    assert_nothing_written(&w, artifact, "MCP trace refusal").await;
}

/// Every open node's file of `artifact`, read from the corpus file.
fn node_files(w: &World, artifact: &str) -> Vec<String> {
    let mut out: Vec<String> = rusqlite::Connection::open(w.corpus.as_std_path())
        .expect("open corpus file")
        .prepare(
            "SELECT DISTINCT file_path FROM nodes \
             WHERE artifact_id = ?1 AND version_end IS NULL AND file_path IS NOT NULL",
        )
        .expect("prepare")
        .query_map([artifact], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("row");
    out.sort();
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_refuse_plain_text_refuses_before_any_corpus_write() {
    let w = world(&[("notes.txt", "These notes take the plain-text route.\n")]).await;
    let artifact = "github.com/hylla-io/plain-control";
    let (ok, stdout, stderr) = cli(&w, &Call::code(artifact).refusing());
    assert!(!ok, "the refusal switch ingested plain text: {stdout}");
    let refusal: Value = serde_json::from_str(&stdout).expect("typed refusal");
    assert_eq!(refusal["error"]["type"], "unparseable", "{refusal}");
    assert!(stderr.contains("notes.txt"), "{stderr}");
    assert!(stderr.contains("drop `refuse_plain_text`"), "{stderr}");
    assert_nothing_written(&w, artifact, "cli refusal switch").await;
}

/// Text Hylla has no parser for, beside two files bage parses (`go.mod`,
/// `justfile`), a file that is not UTF-8, a private key known by its
/// extension, one known by its name, and a fake one whose name says nothing.
/// The key markers are built in pieces so no scanner takes this source for a
/// key.
const UNPARSED_TEXT_REPO: &[(&str, &str)] = &[
    ("README.md", "# Notes\n\nStructured control.\n"),
    ("LICENSE", "Permission is hereby granted.\n"),
    ("notes.txt", "First paragraph.\n\nSecond paragraph.\n"),
    ("go.mod", "module example.com/demo\n\ngo 1.22\n"),
    ("justfile", "build:\n    cargo build\n"),
    (
        "server.pem",
        concat!(
            "-----BEGIN PRIVATE ",
            "KEY-----\nsecret\n-----END PRIVATE ",
            "KEY-----\n"
        ),
    ),
    ("id_rsa", "FAKEKEYFILLER\n"),
    (
        "deploy_key",
        concat!(
            "-----BEGIN OPENSSH ",
            "PRIVATE KEY-----\nFAKEKEYFILLERFAKEKEYFILLER\n-----END OPENSSH ",
            "PRIVATE KEY-----\n"
        ),
    ),
];

/// With no flag, every host splits text with no parser as plain text and
/// names each such file, and names the binary and every key as not read, each
/// with its reason: a key whose name says nothing is known by its first bytes.
#[tokio::test(flavor = "multi_thread")]
async fn every_host_splits_text_with_no_parser_by_default_and_names_what_it_did_not_read() {
    let w = world(UNPARSED_TEXT_REPO).await;
    std::fs::write(w.repo.join("blob.bin"), [0xff, 0xfe, 0x00, 0x01]).expect("binary");
    let plain = json!(["LICENSE", "notes.txt"]);
    let not_read = json!([
        {"reason": "key_or_certificate", "group": "deploy_key", "files": ["deploy_key"]},
        {"reason": "key_or_certificate", "group": "id_rsa", "files": ["id_rsa"]},
        {"reason": "key_or_certificate", "group": "server.pem", "files": ["server.pem"]},
        {"reason": "not_text", "group": "blob.bin", "files": ["blob.bin"]},
    ]);

    let (ok, stdout, stderr) = cli(&w, &Call::code("github.com/hylla-io/plain-default-cli"));
    assert!(ok, "cli: {stdout} {stderr}");
    let report: Value = serde_json::from_str(&stdout).expect("--json report");
    let report = report.get("ingest").unwrap_or(&report);
    assert_eq!(report["plain_text"]["files"], plain, "{report}");
    assert_eq!(report["not_read"]["groups"], not_read, "{report}");

    let response = mcp(&w, &Call::code("github.com/hylla-io/plain-default-mcp"));
    let out = response
        .pointer("/result/structuredContent")
        .unwrap_or_else(|| panic!("mcp did not ingest: {response}"));
    assert_eq!(out["plain_text"]["files"], plain, "{out}");
    let named: Vec<(&str, &str)> = out["not_read"]
        .as_array()
        .expect("not_read list")
        .iter()
        .flat_map(|g| {
            let reason = g["reason"].as_str().expect("reason");
            g["files"]
                .as_array()
                .expect("files")
                .iter()
                .map(move |f| (reason, f.as_str().expect("path")))
        })
        .collect();
    assert_eq!(
        named,
        [
            ("key_or_certificate", "deploy_key"),
            ("key_or_certificate", "id_rsa"),
            ("key_or_certificate", "server.pem"),
            ("not_text", "blob.bin")
        ],
        "{out}"
    );

    let summary = fe(&w, &Call::code("github.com/hylla-io/plain-default-fe"))
        .await
        .expect("fe ingests text with no parser by default");
    assert_eq!(
        serde_json::to_value(&summary.plain_text).expect("serializes")["files"],
        plain
    );
    assert_eq!(
        serde_json::to_value(&summary.not_read).expect("serializes")["groups"],
        not_read
    );

    for artifact in [
        "github.com/hylla-io/plain-default-cli",
        "github.com/hylla-io/plain-default-mcp",
        "github.com/hylla-io/plain-default-fe",
    ] {
        assert_eq!(
            node_files(&w, artifact),
            ["LICENSE", "README.md", "go.mod", "justfile", "notes.txt"],
            "{artifact}: the binary and the key reached the graph"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_plain_text_by_default_publishes_real_chunks_and_reports_every_path() {
    let mut paths: Vec<String> = (0..70).map(|i| format!("notes/note-{i:03}.txt")).collect();
    paths.extend([
        "notes/new\n  forged-entry.txt".into(),
        "notes/escape-\u{1b}[2J-control-\r\t\u{7}\u{7f}.txt".into(),
        "notes/literal-\\n-\"quoted\".txt".into(),
    ]);
    paths.sort();
    let files: Vec<(&str, &str)> = paths
        .iter()
        .map(|path| (path.as_str(), "A complete plain text note.\n"))
        .chain(std::iter::once((
            "README.md",
            "# Notes\n\nStructured control.\n",
        )))
        .collect();
    let w = world(&files).await;
    for (json, artifact) in [
        (true, "github.com/hylla-io/plain-json"),
        (false, "github.com/hylla-io/plain-human"),
    ] {
        let (ok, stdout, stderr) = cli_with_options(&w, &Call::code(artifact), json, &[]);
        assert!(ok, "the default refused: stdout={stdout} stderr={stderr}");
        if json {
            let report: Value = serde_json::from_str(&stdout).expect("JSON report");
            let plain = &report["plain_text"];
            assert_eq!(plain["files"], json!(paths), "{report}");
            assert_eq!(plain["label"], "plain-text", "{report}");
            assert_eq!(plain["size_chars"], 4000, "{report}");
            assert!(plain["splitter_version"].as_u64().is_some(), "{report}");
            assert!(
                plain["warning"]
                    .as_str()
                    .expect("warning")
                    .starts_with("WEAKER RESULT")
            );
        } else {
            assert!(stdout.contains("WEAKER RESULT"), "{stdout}");
            let named: Vec<&str> = stdout
                .lines()
                .filter_map(|line| line.strip_prefix("  "))
                .collect();
            let escaped: Vec<String> = paths.iter().map(|path| format!("{path:?}")).collect();
            assert_eq!(named, escaped, "one quoted, escaped entry per file");
            assert!(
                stdout.chars().all(|ch| ch == '\n' || !ch.is_control()),
                "filename controls must not reach the terminal: {stdout:?}"
            );
        }
        let conn = rusqlite::Connection::open(w.corpus.as_std_path()).expect("corpus");
        let chunks: Vec<(String, String)> = conn
            .prepare(
                "SELECT file_path, content FROM nodes WHERE artifact_id = ?1 \
                 AND version_end IS NULL AND kind = 'plain-text.Chunk' ORDER BY file_path",
            )
            .expect("prepare chunks")
            .query_map([artifact], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("read chunks")
            .collect::<Result<_, _>>()
            .expect("chunk rows");
        assert_eq!(chunks.len(), paths.len(), "every file has one real chunk");
        for ((path, content), expected) in chunks.iter().zip(&paths) {
            assert_eq!(path, expected);
            assert_eq!(content, "A complete plain text note.\n");
        }
        let mut expected_files = paths.clone();
        expected_files.push("README.md".into());
        expected_files.sort();
        assert_eq!(node_files(&w, artifact), expected_files);
        assert_eq!(
            settings(&w.data_dir)
                .await
                .artifact_prompt_profile_get(artifact, "main")
                .await
                .expect("prompt pin")
                .expect("the prompt declaration was enforced")
                .as_str(),
            "default"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_plain_text_refuses_code_without_its_declared_server() {
    let w = world(&[("notes.txt", "A plain text control.\n")]).await;
    hylla_test_support::fixtures::write_rust_crate(
        w.repo.as_std_path(),
        "pub fn f() -> u32 {\n    1\n}\n",
    );
    settings(&w.data_dir)
        .await
        .lsp_set(&LspServer {
            language: "rust".to_owned(),
            command: ABSENT_SERVER.to_owned(),
            args: vec![],
            root_markers: None,
            install_hint: Some(INSTALL_HINT.to_owned()),
        })
        .await
        .expect("declare an absent rust server");
    let artifact = "github.com/hylla-io/plain-code-missing-server";
    let (ok, stdout, stderr) = cli_with_options(&w, &Call::code(artifact), true, &[]);
    assert!(!ok, "plain text bypassed the code server: {stdout}");
    let refusal: Value = serde_json::from_str(&stdout).expect("typed server refusal");
    assert_eq!(
        refusal["error"]["type"], "language_server_missing",
        "{refusal}"
    );
    for part in [ABSENT_SERVER, INSTALL_HINT, "again"] {
        assert!(stderr.contains(part), "{part:?} missing: {stderr}");
    }
    assert_nothing_written(&w, artifact, "cli plain code server").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_plain_text_keeps_real_server_code_as_code() {
    let w = world(&[("notes.txt", "A plain text control.\n")]).await;
    hylla_test_support::fixtures::write_rust_crate(
        w.repo.as_std_path(),
        "pub fn f() -> u32 {\n    1\n}\n",
    );
    let artifact = "github.com/hylla-io/plain-code-real-server";
    let (ok, stdout, stderr) = cli_with_options(&w, &Call::code(artifact), true, &[]);
    assert!(ok, "real-server code refused: {stdout} {stderr}");
    let report: Value = serde_json::from_str(&stdout).expect("JSON report");
    assert_eq!(
        report["plain_text"]["files"],
        json!(["notes.txt"]),
        "{report}"
    );
    let conn = rusqlite::Connection::open(w.corpus.as_std_path()).expect("corpus");
    let kinds: Vec<String> = conn
        .prepare(
            "SELECT kind FROM nodes WHERE artifact_id = ?1 \
             AND version_end IS NULL AND file_path = 'lib.rs'",
        )
        .expect("prepare code rows")
        .query_map([artifact], |row| row.get(0))
        .expect("read code rows")
        .collect::<Result<_, _>>()
        .expect("code kinds");
    assert!(
        kinds.iter().any(|kind| kind == "code.function_item"),
        "{kinds:?}"
    );
    assert!(
        kinds.iter().all(|kind| matches!(
            kind.as_str(),
            "file.Source" | "code.function_item" | "code.interstitial"
        )),
        "lib.rs must keep its declared Rust kinds, never plain-text routing: {kinds:?}"
    );
    assert_eq!(
        count(
            &w,
            "nodes",
            "SELECT count(node_id) FROM nodes WHERE artifact_id = ?1 \
             AND version_end IS NULL AND kind = 'plain-text.Chunk' AND file_path = 'notes.txt'",
            artifact,
        ),
        1,
        "the non-code control still takes the declared plain-text route"
    );
}

/// With no embeddings, text with no parser has no split size to cut at. The
/// CLI and MCP refusals lead with the ignore list, which works in that mode,
/// and never name `split_max_chars`, which that mode refuses. The FE always
/// embeds, so it has no such mode.
#[tokio::test(flavor = "multi_thread")]
async fn a_structural_ingest_of_plain_text_offers_the_ignore_list_not_the_split_size() {
    let w = world(&[("notes.txt", "A plain text note.\n")]).await;
    let refused = |host: &str, text: &str| {
        for part in [
            "1 file is text with no parser",
            ": add them to this call's ignore list",
            "Nothing was ingested",
        ] {
            assert!(text.contains(part), "{host}: {part:?} unnamed in {text}");
        }
        assert!(!text.contains("split_max_chars"), "{host}: {text}");
    };
    let artifact = "github.com/hylla-io/plain-structural-cli";
    let output = settings_rows::hylla(w.data_dir.as_std_path())
        .args([
            "ingest",
            "repo",
            w.repo.as_str(),
            "--artifact-id",
            artifact,
            "--mode",
            "structural",
            "--type",
            "code",
            "--prompt-profile",
            "default",
        ])
        .output()
        .expect("real CLI refusal");
    assert!(!output.status.success());
    refused("cli", &String::from_utf8_lossy(&output.stderr));
    assert_nothing_written(&w, artifact, "cli").await;

    let artifact = "github.com/hylla-io/plain-structural-mcp";
    let response = mcp_raw(
        &w,
        json!({
            "repo": w.repo.as_str(), "artifact_id": artifact, "branch": "main",
            "version": "0.0.1", "mode": "structural", "artifact_type": "code",
            "prompt_profile": "default",
        }),
    );
    refused("mcp", &mcp_refusal(&response));
    assert_eq!(
        response["error"]["data"]["type"], "plain_text_needs_split_size",
        "{response}"
    );
    assert_eq!(
        response["error"]["data"]["why"], "no_embeddings",
        "{response}"
    );
    assert_nothing_written(&w, artifact, "mcp").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_plain_text_keeps_the_declared_split_guard() {
    let w = world(&[("notes.txt", "A plain text note.\n")]).await;
    declare_code_split(&w, hylla_model::Splitter::Paragraphs, 1200).await;
    let artifact = "github.com/hylla-io/plain-split";
    let (ok, stdout, stderr) = cli_with_options(&w, &Call::code(artifact), true, &[]);
    assert!(!ok, "a mismatched split published: {stdout}");
    let refusal: Value = serde_json::from_str(&stdout).expect("typed split refusal");
    assert_eq!(refusal["error"]["type"], "type_split_mismatch", "{refusal}");
    for part in ["1200", "4000", "split_max_chars"] {
        assert!(stderr.contains(part), "{stderr}");
    }
    assert_nothing_written(&w, artifact, "cli plain split").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_plain_text_keeps_coverage_for_structured_files() {
    let w = world(&[
        ("notes.txt", "A note.\n"),
        ("README.md", "# Notes\n\nIntro.\n"),
    ])
    .await;
    let artifact = "github.com/hylla-io/plain-cover";
    let call = Call {
        artifact_type: "paper",
        ..Call::code(artifact)
    };
    let (ok, stdout, stderr) = cli_with_options(&w, &call, true, &[]);
    assert!(!ok, "plain text bypassed structured coverage: {stdout}");
    let refusal: Value = serde_json::from_str(&stdout).expect("typed coverage refusal");
    assert_eq!(refusal["error"]["type"], "type_does_not_cover", "{refusal}");
    for part in ["paper", "markdown", "README.md"] {
        assert!(stderr.contains(part), "{stderr}");
    }
    assert_nothing_written(&w, artifact, "cli plain coverage").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_plain_text_keeps_prompt_profile_enforcement() {
    let w = world(&[("notes.txt", "A plain text note.\n")]).await;
    let db = settings(&w.data_dir).await;
    let books = ProfileName::parse("books").expect("name");
    db.group_create(&books).await.expect("books");
    db.prompt_group_types_set(&books, &[ProfileName::parse("ebook").expect("type")])
        .await
        .expect("books serves ebook");
    let artifact = "github.com/hylla-io/plain-prompt";
    let call = Call {
        prompt_set: "books",
        ..Call::code(artifact)
    };
    let (ok, stdout, stderr) = cli_with_options(&w, &call, true, &[]);
    assert!(!ok, "plain text bypassed prompt enforcement: {stdout}");
    for part in ["books", "code", "It serves: ebook"] {
        assert!(stderr.contains(part), "{stderr}");
    }
    assert_nothing_written(&w, artifact, "cli plain prompt").await;
}

const JULIA_REPO: &[(&str, &str)] = &[
    ("README.md", "# Solver\n\nSolves things.\n"),
    ("data.json", "{\n  \"n\": 1\n}\n"),
    ("solver.jl", "solve(x) = x + 1\n"),
];

/// The oracle every host must repeat: the pipeline's own refusal for this walk.
fn julia_oracle() -> String {
    hylla_ingest::Unparseable::from_files(&[Utf8PathBuf::from("solver.jl")], &[])
        .expect("a refusal")
        .to_string()
}

/// Under the refusal switch the CLI and MCP refuse a file with no parser with
/// one answer and write nothing. The FE has no switch: it splits the file as
/// plain text and names it.
#[tokio::test(flavor = "multi_thread")]
async fn the_hosts_refuse_an_unsupported_file_under_the_switch_with_one_answer() {
    let w = world(JULIA_REPO).await;
    let expected = julia_oracle();
    for part in [
        "solver.jl",
        ".jl",
        "Not supported",
        "ignore",
        "Open an issue",
    ] {
        assert!(expected.contains(part), "{part:?} unnamed in {expected}");
    }

    let (ok, stdout, stderr) = cli(&w, &Call::code("github.com/hylla-io/refuse-cli").refusing());
    assert!(!ok, "the CLI ingested a .jl file: {stdout}");
    assert!(stderr.contains(&expected), "cli: {stderr}");
    let json: Value = serde_json::from_str(&stdout).expect("--json failure object");
    assert_eq!(json["error"]["type"], "unparseable", "{json}");
    assert_eq!(
        json["error"]["formats"][0]["files"][0], "solver.jl",
        "{json}"
    );
    assert_nothing_written(&w, "github.com/hylla-io/refuse-cli", "cli").await;

    let response = mcp(&w, &Call::code("github.com/hylla-io/refuse-mcp").refusing());
    assert!(
        mcp_refusal(&response).contains(&expected),
        "mcp: {response}"
    );
    assert_eq!(
        response["error"]["data"]["type"], "unparseable",
        "{response}"
    );
    assert_nothing_written(&w, "github.com/hylla-io/refuse-mcp", "mcp").await;

    let summary = fe(&w, &Call::code("github.com/hylla-io/refuse-fe"))
        .await
        .expect("the FE splits a .jl file as plain text by default");
    assert_eq!(
        summary.plain_text.expect("the FE names the split").files,
        [Utf8PathBuf::from("solver.jl")]
    );
}

/// Files Hylla leaves out before routing: every one lands in the walk's
/// not-read list, none is parsed, none is silently dropped.
const LEFT_OUT_REPO: &[(&str, &str)] = &[
    ("README.md", "# Solver\n\nSolves things.\n"),
    ("control.jl", "solve(x) = x + 1\n"),
    ("vendor/solver.jl", "f(x) = x\n"),
    ("dist/app.jl", "g() = 1\n"),
    (".config/tool.jl", "h() = 2\n"),
    ("logo.png", ""),
    ("archive.zip", ""),
    (".env", "KEY=secret\n"),
    ("build/notes.md", "# notes\n"),
    (
        "Cargo.lock",
        "version = 3\n\n[[package]]\nname = \"solver\"\nversion = \"0.1.0\"\n",
    ),
];

fn left_out_oracle() -> hylla_ingest::NotRead {
    use hylla_ingest::NotReadReason::{DependencyData, Hidden, NeverIngested, SkipList};
    let mut not_read = hylla_ingest::NotRead::default();
    for (reason, path) in [
        (DependencyData, "Cargo.lock"),
        (NeverIngested, ".env"),
        (SkipList, "vendor/solver.jl"),
        (SkipList, "dist/app.jl"),
        (SkipList, "logo.png"),
        (SkipList, "archive.zip"),
        (SkipList, "build/notes.md"),
        (Hidden, ".config/tool.jl"),
    ] {
        not_read.push(reason, Utf8PathBuf::from(path));
    }
    not_read
}

/// Every file the walk leaves out before routing is named on every host: in
/// the refusal when the ingest refuses, in the report when it lands. The FE
/// has no refusal switch, so it lands both times.
#[tokio::test(flavor = "multi_thread")]
async fn files_left_out_before_routing_are_named_on_every_host() {
    let w = world(LEFT_OUT_REPO).await;
    let oracle = left_out_oracle();
    let expected = hylla_ingest::Unparseable::from_files(&[Utf8PathBuf::from("control.jl")], &[])
        .expect("a refusal")
        .with_not_read(oracle.clone())
        .to_string();
    for part in [
        "Not read: 7 files.",
        "`.env`",
        "and 1 more",
        "`build/notes.md`",
        "Read another way: 1 file.",
        "As dependency data: 1 file: `Cargo.lock`.",
    ] {
        assert!(expected.contains(part), "{part:?} unnamed in {expected}");
    }
    let groups = serde_json::to_value(&oracle.groups).expect("serializes");

    let (ok, stdout, stderr) = cli(
        &w,
        &Call::code("github.com/hylla-io/left-out-cli").refusing(),
    );
    assert!(!ok, "the CLI ingested a .jl file: {stdout}");
    assert!(stderr.contains(&expected), "cli: {stderr}");
    let json: Value = serde_json::from_str(&stdout).expect("--json failure object");
    assert_eq!(json["error"]["not_read"]["groups"], groups, "{json}");

    let response = mcp(
        &w,
        &Call::code("github.com/hylla-io/left-out-mcp").refusing(),
    );
    assert!(
        mcp_refusal(&response).contains(&expected),
        "mcp: {response}"
    );

    let summary = fe(&w, &Call::code("github.com/hylla-io/left-out-fe"))
        .await
        .expect("the FE splits a .jl file as plain text by default");
    assert_eq!(summary.not_read, oracle);

    let ignore = ["control.jl"];
    let with = |artifact| Call {
        ignore: &ignore,
        ..Call::code(artifact)
    };
    let (ok, stdout, stderr) = cli(&w, &with("github.com/hylla-io/left-out-cli"));
    assert!(ok, "cli: {stderr}");
    let report: Value = serde_json::from_str(&stdout).expect("--json report");
    let report = report.get("ingest").unwrap_or(&report);
    assert_eq!(report["not_read"]["groups"], groups, "{report}");
    // Reported as read another way, and read: the lockfile has a node.
    assert!(
        count(
            &w,
            "nodes",
            "SELECT count(node_id) FROM nodes WHERE artifact_id = ?1 AND file_path = 'Cargo.lock'",
            "github.com/hylla-io/left-out-cli",
        ) > 0,
        "Cargo.lock reported as read but has no node"
    );

    let response = mcp(&w, &with("github.com/hylla-io/left-out-mcp"));
    let out = response
        .pointer("/result/structuredContent")
        .unwrap_or_else(|| panic!("mcp did not ingest: {response}"));
    let named: Vec<(&str, &str)> = out["not_read"]
        .as_array()
        .expect("not_read list")
        .iter()
        .flat_map(|g| {
            let reason = g["reason"].as_str().expect("reason");
            g["files"]
                .as_array()
                .expect("files")
                .iter()
                .map(move |f| (reason, f.as_str().expect("path")))
        })
        .collect();
    assert_eq!(
        named,
        [
            ("never_ingested", ".env"),
            ("skip_list", "archive.zip"),
            ("skip_list", "build/notes.md"),
            ("skip_list", "dist/app.jl"),
            ("skip_list", "logo.png"),
            ("skip_list", "vendor/solver.jl"),
            ("hidden", ".config/tool.jl"),
            ("dependency_data", "Cargo.lock"),
        ],
        "{out}"
    );
    let read_another_way: Vec<bool> = out["not_read"]
        .as_array()
        .expect("not_read list")
        .iter()
        .map(|g| g["read_another_way"].as_bool().expect("flag"))
        .collect();
    assert_eq!(read_another_way.last(), Some(&true), "{out}");
    assert!(
        read_another_way[..read_another_way.len() - 1]
            .iter()
            .all(|r| !r),
        "{out}"
    );

    let summary = fe(&w, &with("github.com/hylla-io/left-out-fe-ignored"))
        .await
        .expect("fe ingests with the file ignored");
    assert_eq!(summary.not_read, oracle);
}

/// A code-looking file bage has no grammar for, beside a Rust crate and
/// Markdown it does parse. No language list decides it: the parser does.
const UNPARSED_CODE_FILES: &[(&str, &str)] = &[
    (
        "src/Main.java",
        "class Main { static int one() { return 1; } }\n",
    ),
    ("README.md", "# Mixed\n\nSome code.\n"),
];

/// The oracle every host must repeat: the pipeline's own unparseable refusal.
fn unparsed_code_oracle() -> String {
    hylla_ingest::Unparseable::from_files(&[Utf8PathBuf::from("src/Main.java")], &[])
        .expect("a refusal")
        .to_string()
}

/// Under the refusal switch, code in a format bage does not parse refuses the
/// whole ingest on the CLI and MCP through the unparseable path, naming the
/// file and the fix; the corpus, the pin and the blob dirs read back empty.
/// The FE has no switch: it splits the file as plain text and names it.
#[tokio::test(flavor = "multi_thread")]
async fn code_bage_does_not_parse_refuses_under_the_switch_and_writes_nothing() {
    let w = world(UNPARSED_CODE_FILES).await;
    hylla_test_support::fixtures::write_rust_crate(
        w.repo.as_std_path(),
        "pub fn f() -> u32 {\n    1\n}\n",
    );
    let expected = unparsed_code_oracle();
    for part in [
        "Hylla cannot parse 1 file. Nothing was ingested.",
        "- .java: 1 file, e.g. src/Main.java. Not supported.",
        "`*.java`",
    ] {
        assert!(expected.contains(part), "{part:?} unnamed in {expected}");
    }

    let (ok, stdout, stderr) = cli(
        &w,
        &Call::code("github.com/hylla-io/unparsed-cli").refusing(),
    );
    assert!(!ok, "the CLI ingested a file bage cannot parse: {stdout}");
    assert!(stderr.contains(&expected), "cli: {stderr}");
    let json: Value = serde_json::from_str(&stdout).expect("--json failure object");
    assert_eq!(json["error"]["type"], "unparseable", "{json}");
    assert_eq!(
        json["error"]["formats"][0]["files"][0], "src/Main.java",
        "{json}"
    );
    assert_nothing_written(&w, "github.com/hylla-io/unparsed-cli", "cli").await;

    let response = mcp(
        &w,
        &Call::code("github.com/hylla-io/unparsed-mcp").refusing(),
    );
    assert!(
        mcp_refusal(&response).contains(&expected),
        "mcp: {response}"
    );
    assert_eq!(
        response["error"]["data"]["type"], "unparseable",
        "{response}"
    );
    assert_nothing_written(&w, "github.com/hylla-io/unparsed-mcp", "mcp").await;

    let summary = fe(&w, &Call::code("github.com/hylla-io/unparsed-fe"))
        .await
        .expect("the FE splits a file bage cannot parse as plain text by default");
    assert_eq!(
        summary.plain_text.expect("the FE names the split").files,
        [Utf8PathBuf::from("src/Main.java")]
    );
}

/// The same repo with that file ignored ingests: the refusal was about that
/// file and nothing else.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_repo_without_the_unparsed_file_ingests() {
    let w = world(UNPARSED_CODE_FILES).await;
    hylla_test_support::fixtures::write_rust_crate(
        w.repo.as_std_path(),
        "pub fn f() -> u32 {\n    1\n}\n",
    );
    let ignore = ["*.java"];
    let call = Call {
        ignore: &ignore,
        ..Call::code("github.com/hylla-io/unparsed-ignored")
    };
    let (ok, stdout, stderr) = cli(&w, &call);
    assert!(ok, "the parsed half refused: {stdout} {stderr}");
    let files = node_files(&w, "github.com/hylla-io/unparsed-ignored");
    assert!(
        files.iter().any(|f| f.ends_with(".rs")) && files.iter().any(|f| f == "README.md"),
        "the Rust and Markdown files must be in the graph: {files:?}"
    );
    assert!(
        !files.iter().any(|f| f.ends_with(".java")),
        "an ignored file reached the graph: {files:?}"
    );
}

/// With every language declaration removed, no host treats the empty set as
/// "anything goes": MVP-language code refuses on each, typed, saying no code
/// language is declared and how to restore one, and nothing is written.
#[tokio::test(flavor = "multi_thread")]
async fn an_empty_language_declaration_refuses_code_on_every_host() {
    let w = world(&[("README.md", "# Doc\n\nProse.\n")]).await;
    hylla_test_support::fixtures::write_rust_crate(
        w.repo.as_std_path(),
        "pub fn f() -> u32 {\n    1\n}\n",
    );
    rusqlite::Connection::open(w.data_dir.join("settings.db").as_std_path())
        .expect("open settings.db")
        .execute("DELETE FROM unit_language_rules", ())
        .expect("the user removed every language");
    let refused = |host: &str, text: &str| {
        for part in [
            "not a supported code language",
            "No code languages are declared in settings.db",
            "hylla settings reset unit_language_rules/<language>",
            "Nothing was ingested",
        ] {
            assert!(text.contains(part), "{host}: {part:?} unnamed in {text}");
        }
    };

    let (ok, stdout, stderr) = cli(&w, &Call::code("github.com/hylla-io/nolang-cli"));
    assert!(
        !ok,
        "the CLI ingested code under an empty declaration: {stdout}"
    );
    refused("cli", &stderr);
    let json: Value = serde_json::from_str(&stdout).expect("--json failure object");
    assert_eq!(json["error"]["type"], "unsupported_language", "{json}");
    assert_eq!(json["error"]["supported"], json!([]), "{json}");
    assert_nothing_written(&w, "github.com/hylla-io/nolang-cli", "cli").await;

    let response = mcp(&w, &Call::code("github.com/hylla-io/nolang-mcp"));
    refused("mcp", &mcp_refusal(&response));
    assert_eq!(
        response["error"]["data"]["type"], "unsupported_language",
        "{response}"
    );
    assert_nothing_written(&w, "github.com/hylla-io/nolang-mcp", "mcp").await;

    let error = fe(&w, &Call::code("github.com/hylla-io/nolang-fe"))
        .await
        .expect_err("the FE ingested code under an empty declaration");
    assert!(
        matches!(error, FeError::UnsupportedLanguage(_)),
        "{error:?}"
    );
    refused("fe", &error.to_string());
    assert_nothing_written(&w, "github.com/hylla-io/nolang-fe", "fe").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_per_call_ignore_makes_the_same_call_pass_on_every_host() {
    let w = world(JULIA_REPO).await;
    let ignore = ["*.jl"];
    let with = |artifact| Call {
        ignore: &ignore,
        ..Call::code(artifact)
    };

    let (ok, stdout, stderr) = cli(&w, &with("github.com/hylla-io/ignore-cli"));
    assert!(ok, "cli: {stderr}");
    let report: Value = serde_json::from_str(&stdout).expect("--json report");
    let report = report.get("ingest").unwrap_or(&report);
    assert_eq!(report["files_ignored_by_call"], 1, "{report}");
    assert_eq!(report["ignore_patterns"], json!(["*.jl"]), "{report}");

    let response = mcp(&w, &with("github.com/hylla-io/ignore-mcp"));
    let out = response
        .pointer("/result/structuredContent")
        .unwrap_or_else(|| panic!("mcp did not ingest: {response}"));
    assert_eq!(out["files_ignored_by_call"], 1, "{out}");
    assert_eq!(out["ignore_patterns"], json!(["*.jl"]), "{out}");

    let summary = fe(&w, &with("github.com/hylla-io/ignore-fe"))
        .await
        .expect("fe ingests with the file ignored");
    assert_eq!(summary.files_ignored_by_call, 1);
    assert_eq!(summary.ignore_patterns, ["*.jl"]);

    for artifact in [
        "github.com/hylla-io/ignore-cli",
        "github.com/hylla-io/ignore-mcp",
        "github.com/hylla-io/ignore-fe",
    ] {
        assert_eq!(
            node_files(&w, artifact),
            ["README.md", "data.json"],
            "{artifact}: the graph must hold the kept files and nothing of the ignored one"
        );
        assert_eq!(
            settings(&w.data_dir)
                .await
                .artifact_prompt_profile_get(artifact, "main")
                .await
                .expect("read the pin")
                .map(|p| p.as_str().to_owned()),
            Some("default".to_owned()),
            "{artifact}: the declared prompt set was not recorded"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_server_names_it_says_to_install_and_run_again_on_every_host() {
    let w = world(&[]).await;
    hylla_test_support::fixtures::write_rust_crate(
        w.repo.as_std_path(),
        "pub fn f() -> u32 {\n    1\n}\n",
    );
    settings(&w.data_dir)
        .await
        .lsp_set(&LspServer {
            language: "rust".to_owned(),
            command: ABSENT_SERVER.to_owned(),
            args: vec![],
            root_markers: None,
            install_hint: Some(INSTALL_HINT.to_owned()),
        })
        .await
        .expect("declare an absent rust server");
    let named = |host: &str, text: &str| {
        for part in [ABSENT_SERVER, INSTALL_HINT, "again"] {
            assert!(text.contains(part), "{host}: {part:?} unnamed in {text}");
        }
    };

    let (ok, _, stderr) = cli(&w, &Call::code("github.com/hylla-io/server-cli"));
    assert!(!ok, "cli ingested with no runnable server");
    named("cli", &stderr);
    assert_nothing_written(&w, "github.com/hylla-io/server-cli", "cli").await;

    let response = mcp(&w, &Call::code("github.com/hylla-io/server-mcp"));
    named("mcp", &mcp_refusal(&response));
    assert_nothing_written(&w, "github.com/hylla-io/server-mcp", "mcp").await;

    let error = fe(&w, &Call::code("github.com/hylla-io/server-fe"))
        .await
        .expect_err("fe ingested with no runnable server");
    assert!(
        matches!(error, FeError::LanguageServerMissing(_)),
        "{error:?}"
    );
    named("fe", &error.to_string());
    assert_nothing_written(&w, "github.com/hylla-io/server-fe", "fe").await;
}

/// A prompt set that serves only `ebook`, named on a `code` ingest, refuses on
/// every host naming the set, the type and what the set does serve.
#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_type_prompt_set_refuses_on_every_host() {
    let w = world(&[("README.md", "# Notes\n\nIntro.\n")]).await;
    let db = settings(&w.data_dir).await;
    let books = ProfileName::parse("books").expect("name");
    db.group_create(&books).await.expect("books");
    db.prompt_group_types_set(&books, &[ProfileName::parse("ebook").expect("type")])
        .await
        .expect("books serves ebook");
    let call = |artifact| Call {
        prompt_set: "books",
        ..Call::code(artifact)
    };
    let refused = |host: &str, text: &str| {
        for part in ["\"books\"", "\"code\"", "It serves: ebook"] {
            assert!(text.contains(part), "{host}: {part:?} unnamed in {text}");
        }
    };

    let (ok, _, stderr) = cli(&w, &call("github.com/hylla-io/wrong-cli"));
    assert!(!ok);
    refused("cli", &stderr);
    assert_nothing_written(&w, "github.com/hylla-io/wrong-cli", "cli").await;

    let response = mcp(&w, &call("github.com/hylla-io/wrong-mcp"));
    refused("mcp", &mcp_refusal(&response));
    assert_nothing_written(&w, "github.com/hylla-io/wrong-mcp", "mcp").await;

    let error = fe(&w, &call("github.com/hylla-io/wrong-fe"))
        .await
        .expect_err("refused");
    assert!(matches!(error, FeError::PromptProfile(_)), "{error:?}");
    refused("fe", &error.to_string());
    assert_nothing_written(&w, "github.com/hylla-io/wrong-fe", "fe").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_undeclared_type_refuses_naming_the_declared_ones_on_every_host() {
    let w = world(&[("README.md", "# Notes\n\nIntro.\n")]).await;
    let call = |artifact| Call {
        artifact_type: "novel",
        ..Call::code(artifact)
    };
    let refused = |host: &str, text: &str| {
        for part in ["\"novel\"", "not declared", "code, docs, ebook, paper"] {
            assert!(text.contains(part), "{host}: {part:?} unnamed in {text}");
        }
    };
    let (ok, _, stderr) = cli(&w, &call("github.com/hylla-io/novel-cli"));
    assert!(!ok);
    refused("cli", &stderr);
    refused(
        "mcp",
        &mcp_refusal(&mcp(&w, &call("github.com/hylla-io/novel-mcp"))),
    );
    let error = fe(&w, &call("github.com/hylla-io/novel-fe"))
        .await
        .expect_err("refused");
    refused("fe", &error.to_string());
    for artifact in ["novel-cli", "novel-mcp", "novel-fe"] {
        assert_nothing_written(&w, &format!("github.com/hylla-io/{artifact}"), artifact).await;
    }
}

/// Neither declaration is ever filled in: a call leaving one out is refused at
/// each host's own boundary, naming what is missing.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_type_or_prompt_set_is_refused_on_every_host() {
    let w = world(&[("README.md", "# Notes\n\nIntro.\n")]).await;
    for (field, flag) in [
        ("artifact_type", "--type"),
        ("prompt_profile", "--prompt-profile"),
    ] {
        let mut args = vec![
            "ingest",
            "repo",
            w.repo.as_str(),
            "--artifact-id",
            "github.com/hylla-io/missing",
            "--mode",
            "embeddings",
        ];
        if flag != "--type" {
            args.extend(["--type", "code"]);
        }
        if flag != "--prompt-profile" {
            args.extend(["--prompt-profile", "default"]);
        }
        let out = Command::new(env!("CARGO_BIN_EXE_hylla"))
            .env("HYLLA_DATA_DIR", &w.data_dir)
            .args(&args)
            .output()
            .expect("spawn");
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(flag),
            "cli did not name {flag}"
        );

        // rmcp answers a parameter it cannot deserialize as a tool error, before
        // the handler runs.
        let mut arguments = mcp_arguments(&w, &Call::code("github.com/hylla-io/missing"));
        arguments.as_object_mut().expect("object").remove(field);
        let response = mcp_raw(&w, arguments);
        assert_eq!(response["result"]["isError"], true, "{response}");
        assert!(
            response["result"]["content"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains(&format!("missing field `{field}`"))),
            "mcp did not name {field}: {response}"
        );

        let mut wire = json!({
            "repo": w.repo.as_str(),
            "artifact": {"artifact_id": "github.com/hylla-io/missing", "branch": "main"},
            "version": "0.0.1",
            "artifact_type": "code",
            "prompt_profile": "default",
        });
        wire.as_object_mut().expect("object").remove(field);
        let err = serde_json::from_value::<IngestRequest>(wire)
            .expect_err("the FE wire refuses a missing declaration");
        assert!(
            err.to_string().contains(field),
            "fe did not name {field}: {err}"
        );
    }
    assert_nothing_written(&w, "github.com/hylla-io/missing", "all").await;
}

/// A `paper` type over a Markdown file refuses naming the kind and the file.
#[tokio::test(flavor = "multi_thread")]
async fn a_type_that_does_not_cover_a_walked_format_refuses_naming_files() {
    let w = world(&[("README.md", "# Notes\n\nIntro.\n")]).await;
    let call = |artifact| Call {
        artifact_type: "paper",
        ..Call::code(artifact)
    };
    let refused = |host: &str, text: &str| {
        for part in ["\"paper\"", "markdown", "README.md", "ignore list"] {
            assert!(text.contains(part), "{host}: {part:?} unnamed in {text}");
        }
    };
    let (ok, stdout, stderr) = cli(&w, &call("github.com/hylla-io/cover-cli"));
    assert!(!ok);
    refused("cli", &stderr);
    let json: Value = serde_json::from_str(&stdout).expect("--json failure");
    assert_eq!(json["error"]["type"], "type_does_not_cover", "{json}");
    let response = mcp(&w, &call("github.com/hylla-io/cover-mcp"));
    refused("mcp", &mcp_refusal(&response));
    assert_eq!(response["error"]["data"]["type"], "type_does_not_cover");
    let error = fe(&w, &call("github.com/hylla-io/cover-fe"))
        .await
        .expect_err("refused");
    assert!(matches!(error, FeError::TypeDoesNotCover(_)), "{error:?}");
    refused("fe", &error.to_string());
    for artifact in ["cover-cli", "cover-mcp", "cover-fe"] {
        assert_nothing_written(&w, &format!("github.com/hylla-io/{artifact}"), artifact).await;
    }
}

/// Declares `splitter` at `chars` on the `code` type, keeping the rest.
async fn declare_code_split(w: &World, splitter: hylla_model::Splitter, chars: usize) {
    let db = settings(&w.data_dir).await;
    let code = ProfileName::parse("code").expect("type");
    let row = db.artifact_type_get(&code).await.expect("code");
    db.artifact_type_update(
        &code,
        &row.description,
        &row.covers,
        hylla_model::TypeSplit {
            splitter,
            max_chars: std::num::NonZeroUsize::new(chars).expect("positive"),
        },
    )
    .await
    .expect("declare the split");
}

/// The type and the ingest are checked together: every host
/// resolves the shipped 4000-char split, the `code` type declares 1200, and
/// each refuses naming both sizes before any write. Declared at 4000, the
/// same call publishes.
#[tokio::test(flavor = "multi_thread")]
async fn a_split_size_the_type_does_not_declare_refuses_on_every_host() {
    let w = world(&[("README.md", "# Notes\n\nIntro.\n")]).await;
    declare_code_split(&w, hylla_model::Splitter::Paragraphs, 1200).await;
    let refused = |host: &str, text: &str| {
        for part in [
            "\"code\"",
            "paragraphs at 1200 chars",
            "split at 4000 chars",
            "split_max_chars",
            "Nothing was ingested",
        ] {
            assert!(text.contains(part), "{host}: {part:?} unnamed in {text}");
        }
    };
    let (ok, stdout, stderr) = cli(&w, &Call::code("github.com/hylla-io/split-cli"));
    assert!(!ok);
    refused("cli", &stderr);
    let json: Value = serde_json::from_str(&stdout).expect("--json failure");
    assert_eq!(json["error"]["type"], "type_split_mismatch", "{json}");
    let response = mcp(&w, &Call::code("github.com/hylla-io/split-mcp"));
    refused("mcp", &mcp_refusal(&response));
    assert_eq!(response["error"]["data"]["type"], "type_split_mismatch");
    let error = fe(&w, &Call::code("github.com/hylla-io/split-fe"))
        .await
        .expect_err("refused");
    assert!(matches!(error, FeError::TypeSplitMismatch(_)), "{error:?}");
    refused("fe", &error.to_string());
    for artifact in ["split-cli", "split-mcp", "split-fe"] {
        assert_nothing_written(&w, &format!("github.com/hylla-io/{artifact}"), artifact).await;
    }

    declare_code_split(&w, hylla_model::Splitter::Paragraphs, 4000).await;
    let (ok, _, stderr) = cli(&w, &Call::code("github.com/hylla-io/split-cli"));
    assert!(ok, "the type's own size publishes: {stderr}");
    assert_eq!(
        node_files(&w, "github.com/hylla-io/split-cli"),
        ["README.md"]
    );
}

/// A user's own type an earlier release wrote, with no split declared, refuses
/// on every host naming the type and the two fields to declare. A SHIPPED type
/// in that state takes this release's split on the next open instead, so only
/// a user's type can reach an ingest without one.
#[tokio::test(flavor = "multi_thread")]
async fn a_type_with_no_declared_split_refuses_on_every_host() {
    let w = world(&[("README.md", "# Notes\n\nIntro.\n")]).await;
    let db = settings(&w.data_dir).await;
    let notes = ProfileName::parse("notes").expect("type");
    db.artifact_type_create(
        &notes,
        &hylla_settings::Description::parse("Markdown notes.").expect("description"),
        &["markdown".into()],
        hylla_model::TypeSplit {
            splitter: hylla_model::Splitter::Lines,
            max_chars: std::num::NonZeroUsize::new(4000).expect("positive"),
        },
    )
    .await
    .expect("the user's type");
    let default = ProfileName::parse("default").expect("set");
    let mut served = db.prompt_group_types(&default).await.expect("served");
    served.push(notes);
    db.prompt_group_types_set(&default, &served)
        .await
        .expect("default serves notes");
    rusqlite::Connection::open(w.data_dir.join("settings.db").as_std_path())
        .expect("open settings.db")
        .execute(
            "UPDATE artifact_types SET splitter = NULL, split_max_chars = NULL
             WHERE name = 'notes'",
            (),
        )
        .expect("a row an earlier release left");
    let call = |artifact| Call {
        artifact_type: "notes",
        ..Call::code(artifact)
    };
    let refused = |host: &str, text: &str| {
        for part in ["\"notes\"", "declares no splitter", "split_max_chars"] {
            assert!(text.contains(part), "{host}: {part:?} unnamed in {text}");
        }
    };
    let (ok, _, stderr) = cli(&w, &call("github.com/hylla-io/nosplit-cli"));
    assert!(!ok, "{stderr}");
    refused("cli", &stderr);
    refused(
        "mcp",
        &mcp_refusal(&mcp(&w, &call("github.com/hylla-io/nosplit-mcp"))),
    );
    let error = fe(&w, &call("github.com/hylla-io/nosplit-fe"))
        .await
        .expect_err("refused");
    assert!(matches!(error, FeError::PromptProfile(_)), "{error:?}");
    refused("fe", &error.to_string());
    for artifact in ["nosplit-cli", "nosplit-mcp", "nosplit-fe"] {
        assert_nothing_written(&w, &format!("github.com/hylla-io/{artifact}"), artifact).await;
    }
}

/// `.jsonl` routes by its own declared rule, so a line that is not one JSON
/// value reaches every host. It is the caller's to fix (the file, or the
/// ignore list), exactly like an unparseable file: MCP must answer -32602 and
/// the FE must not report it as a storage fault, which the desktop shows as a
/// 500 that sends the user to file a bug.
#[tokio::test(flavor = "multi_thread")]
async fn a_broken_jsonl_line_is_the_callers_refusal_on_every_host() {
    let w = world(&[
        ("README.md", "# Rows\n\nData.\n"),
        ("rows.jsonl", "{\"a\":1}\n{\"b\":\n"),
    ])
    .await;
    let refused = |host: &str, text: &str| {
        for part in ["rows.jsonl line 2", "Nothing was ingested", "ignore list"] {
            assert!(text.contains(part), "{host}: {part:?} unnamed in {text}");
        }
    };

    let (ok, stdout, stderr) = cli(&w, &Call::code("github.com/hylla-io/jsonl-cli"));
    assert!(!ok, "the CLI ingested a broken .jsonl: {stdout}");
    refused("cli", &stderr);
    assert_nothing_written(&w, "github.com/hylla-io/jsonl-cli", "cli").await;

    let error = fe(&w, &Call::code("github.com/hylla-io/jsonl-fe"))
        .await
        .expect_err("the FE ingested a broken .jsonl");
    refused("fe", &error.to_string());
    assert_nothing_written(&w, "github.com/hylla-io/jsonl-fe", "fe").await;
    let fe_is_storage = matches!(error, FeError::Storage(_));

    let response = mcp(&w, &Call::code("github.com/hylla-io/jsonl-mcp"));
    assert_nothing_written(&w, "github.com/hylla-io/jsonl-mcp", "mcp").await;
    let mcp_code = response["error"]["code"].clone();

    assert!(
        !fe_is_storage && mcp_code == -32602,
        "a broken .jsonl line is the caller's to fix: FE reported a storage fault = {fe_is_storage} ({error:?}); MCP code = {mcp_code} (want -32602): {response}"
    );
    refused("mcp", &mcp_refusal(&response));
}

/// Opens a GDD edit session on `artifact` the way the edit leg does — one
/// located node advanced into the working band — and returns that node's id.
async fn open_edit_session(w: &World, artifact: &str) -> hylla_model::NodeId {
    let located: String = rusqlite::Connection::open(w.corpus.as_std_path())
        .expect("open corpus file")
        .query_row(
            "SELECT node_id FROM nodes WHERE artifact_id = ?1 \
             AND version_end IS NULL AND file_path IS NOT NULL ORDER BY node_id LIMIT 1",
            [artifact],
            |row| row.get(0),
        )
        .expect("a located node to edit");
    let (storage, _, _) = hylla_cli::cmd::common::open_corpus_with_cascade(
        &hylla_cli::cmd::common::HostEnv::with_data_dir(&w.data_dir),
    )
    .await
    .expect("open the corpus");
    let scope = hylla_model::Scope::Artifact(ArtifactRef::new(artifact, "main").expect("ref"));
    let id: hylla_model::NodeId =
        serde_json::from_value(Value::String(located)).expect("a stored node id");
    let original = storage
        .get_node(&scope, &id)
        .await
        .expect("read the located node");
    let mut edited = original.clone();
    edited.core.content = Some("EDITED".into());
    storage
        .advance_working(hylla_storage::WorkingAdvance {
            node: edited,
            expected_snapshot: original.version.version_start,
            expected_region_hash: original.core.locator.expect("located").region_hash,
        })
        .await
        .expect("open an edit session");
    original.core.id
}

/// The edit the session holds is still the open row.
fn assert_edit_survives(w: &World, host: &str, id: &hylla_model::NodeId) {
    let content: Option<String> = rusqlite::Connection::open(w.corpus.as_std_path())
        .expect("open corpus file")
        .query_row(
            "SELECT content FROM nodes WHERE node_id = ?1 AND version_end IS NULL",
            [id.as_str()],
            |row| row.get(0),
        )
        .expect("the edited row is open");
    assert_eq!(
        content.as_deref(),
        Some("EDITED"),
        "{host}: a refused ingest touched the edit session"
    );
}

/// An open GDD edit session refuses a re-ingest on every host with ONE typed
/// object, the pipeline's own: the same fields from the CLI's `--json` error,
/// the MCP error data and the FE wire body, and the edit stays open.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_edit_session_refuses_with_one_typed_object_on_every_host() {
    let w = world(&[("README.md", "# Notes\n\nIntro.\n\n## Detail\n\nMore.\n")]).await;
    let oracle = |artifact: &str| {
        serde_json::to_value(hylla_ingest::EditSessionOpen {
            artifact: ArtifactRef::new(artifact, "main").expect("ref"),
            band: 1,
            // The open edit plus the committed original it closed.
            row_count: 2,
        })
        .expect("the refusal serializes")
    };
    let without_type = |mut object: Value| {
        object
            .as_object_mut()
            .expect("an object")
            .remove("type")
            .expect("tagged with its type");
        object
    };

    let cli_artifact = "github.com/hylla-io/session-cli";
    let (ok, _, stderr) = cli(&w, &Call::code(cli_artifact));
    assert!(ok, "first cli ingest: {stderr}");
    let edited = open_edit_session(&w, cli_artifact).await;
    let (ok, stdout, stderr) = cli(&w, &Call::code(cli_artifact));
    assert!(!ok, "the CLI ingested over an open edit session: {stdout}");
    assert!(stderr.contains("has unsaved edits"), "cli: {stderr}");
    let json: Value = serde_json::from_str(&stdout).expect("--json failure object");
    assert_eq!(json["error"]["type"], "edit_session_open", "{json}");
    assert_eq!(without_type(json["error"].clone()), oracle(cli_artifact));
    assert_edit_survives(&w, "cli", &edited);

    let mcp_artifact = "github.com/hylla-io/session-mcp";
    let first = mcp(&w, &Call::code(mcp_artifact));
    assert!(first.get("result").is_some(), "first mcp ingest: {first}");
    let edited = open_edit_session(&w, mcp_artifact).await;
    let mut again = mcp_arguments(&w, &Call::code(mcp_artifact));
    again["version"] = json!("0.0.2");
    let response = mcp_raw(&w, again);
    assert!(
        mcp_refusal(&response).contains("has unsaved edits"),
        "mcp: {response}"
    );
    let data = response["error"]["data"].clone();
    assert_eq!(data["type"], "edit_session_open", "{response}");
    assert_eq!(without_type(data), oracle(mcp_artifact));
    assert_edit_survives(&w, "mcp", &edited);

    let fe_artifact = "github.com/hylla-io/session-fe";
    fe(&w, &Call::code(fe_artifact))
        .await
        .expect("first fe ingest");
    let edited = open_edit_session(&w, fe_artifact).await;
    let error = fe_api(&w)
        .await
        .ingest_start(IngestRequest {
            repo: w.repo.clone(),
            artifact: ArtifactRef::new(fe_artifact, "main").expect("ref"),
            version: "0.0.2".into(),
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
        })
        .await
        .expect_err("the FE ingested over an open edit session");
    let body = error.wire_body();
    assert!(
        body["error"]
            .as_str()
            .is_some_and(|m| m.contains("has unsaved edits")),
        "fe: {body}"
    );
    assert_eq!(body["edit_session_open"], oracle(fe_artifact), "fe: {body}");
    assert_edit_survives(&w, "fe", &edited);
}
