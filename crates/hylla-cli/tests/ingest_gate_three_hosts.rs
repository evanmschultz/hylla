//! The three ingest hosts give ONE answer to one input (DL-378 item 7): the
//! CLI binary, `hylla_ingest` over the real `hylla serve` stdio binary, and the
//! FE contract crate's `ingest_start`, all over the same settings.db and the
//! same repository, refuse with the same prompt-gate refusal.
//!
//! The oracle is the shared gate run in-process on the same walk. Each host's
//! message must carry that refusal verbatim, so a host that resolved the
//! taxonomy differently, planned different kinds, or skipped the gate fails
//! here rather than answering its own way.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_fe_api::{FeApi, IngestRequest, LiveFeApi, SettingsPromptGate};
use hylla_model::ArtifactRef;
use hylla_settings::{ProfileName, SettingsDb};
use serde_json::{Value, json};

const ARTIFACT: &str = "github.com/hylla-io/three-host-gate";

struct Setup {
    root: tempfile::TempDir,
    config: Utf8PathBuf,
    repo: Utf8PathBuf,
    blobs: Utf8PathBuf,
    settings: SettingsDb,
}

/// A Markdown + Rust repository, and a settings.db whose `docs` prompt set
/// serves `code` and holds the markdown and artifact bodies but no code body.
async fn setup() -> Setup {
    let root = tempfile::tempdir().expect("tempdir");
    let base = Utf8PathBuf::from_path_buf(root.path().to_path_buf()).expect("utf8 tempdir");
    let config = base.join("hylla.toml");
    let data_dir = base.join("state");
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    std::fs::write(repo.join("README.md"), "# Notes\n\nIntro.\n").expect("markdown");
    std::fs::write(repo.join("lib.rs"), "pub fn f() -> u32 {\n    1\n}\n").expect("rust");
    std::fs::write(
        &config,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            data_dir.as_str(),
            // Every host refuses before any embedding call.
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");

    // The CLI's own opening seeds the shipped declarations.
    let seeded = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config.as_str(), "--json", "lsp", "list"])
        .output()
        .expect("spawn hylla lsp list");
    assert!(
        seeded.status.success(),
        "setup: {}",
        String::from_utf8_lossy(&seeded.stderr)
    );
    let settings = SettingsDb::open(&data_dir.join("settings.db"))
        .await
        .expect("open settings.db");
    // `serve` seeds the shipped profile at startup; seeding it first keeps the
    // saved-profile half of every answer the same whichever host runs first.
    hylla_workflow::seed_shipped_defaults(&settings)
        .await
        .expect("seed the shipped defaults");
    let docs = ProfileName::parse("docs").expect("name");
    settings.group_create(&docs).await.expect("create profile");
    for key in ["markdown.document", "markdown.section", "code.project"] {
        settings
            .prompt_upsert(&[], &docs, key, "summarize", &format!("summarize {key}"))
            .await
            .expect("seed body");
    }
    settings
        .prompt_group_types_set(&docs, &[ProfileName::parse("code").expect("type")])
        .await
        .expect("docs serves code");

    Setup {
        blobs: base.join("blobs"),
        root,
        config,
        repo,
        settings,
    }
}

/// The shared gate, run in-process on the same walk: what every host must say.
async fn oracle(s: &Setup) -> String {
    let taxonomy = hylla_prompt::Taxonomy::resolve(Some(&s.config), Some(&s.settings))
        .await
        .expect("taxonomy");
    let declaration = hylla_prompt::resolve_ingest_declaration(
        &taxonomy,
        &s.settings,
        "code",
        "docs",
        hylla_prompt::SUMMARIZE_ACTION,
    )
    .await
    .expect("resolve");
    let units =
        hylla_ingest::EmbeddingUnits::new(s.settings.unit_rules_all().await.expect("rules"))
            .expect("units");
    let containers = s
        .settings
        .unit_language_containers()
        .await
        .expect("containers");
    let walked = hylla_ingest::walk(&s.repo).expect("walk").files;
    let plan = hylla_ingest::plan_kinds(
        &hylla_ingest::FileParser::new(),
        &walked,
        &|path| std::fs::read(s.repo.join(path)),
        &units,
        &containers,
    )
    .expect("the walk parses");
    declaration
        .gate()
        .check_plan(&plan)
        .expect_err("the pinned profile holds no code body")
        .to_string()
}

fn cli_answer(s: &Setup) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args([
            "--config",
            s.config.as_str(),
            "ingest",
            "repo",
            s.repo.as_str(),
            "--artifact-id",
            ARTIFACT,
            "--mode",
            "structural",
            "--type",
            "code",
            "--prompt-profile",
            "docs",
        ])
        .output()
        .expect("spawn hylla ingest");
    assert!(!out.status.success(), "the CLI ingest did not refuse");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn mcp_answer(s: &Setup) -> String {
    let response = mcp_ingest(s);
    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("the MCP ingest did not refuse: {response}"));
    assert_eq!(
        error["code"], -32602,
        "a refused declaration is the caller's: {response}"
    );
    error["message"].as_str().expect("message").to_owned()
}

/// The JSON-RPC response to one `hylla_ingest` call over `hylla serve`.
fn mcp_ingest(s: &Setup) -> Value {
    mcp_ingest_from(s, Some(&s.blobs), s.root.path())
}

/// As [`mcp_ingest`], naming `blob_root` only when given, with `serve` started in `cwd`.
fn mcp_ingest_from(s: &Setup, blob_root: Option<&Utf8PathBuf>, cwd: &std::path::Path) -> Value {
    let mut arguments = json!({
        "repo": s.repo.as_str(),
        "artifact_id": ARTIFACT,
        "branch": "main",
        "version": "0.0.1",
        "mode": "structural",
        "artifact_type": "code",
        "prompt_profile": "docs",
    });
    if let Some(blobs) = blob_root {
        arguments["blob_root"] = json!(blobs.as_str());
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", s.config.as_str(), "serve"])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    let mut stdin = child.stdin.take().expect("stdin");
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": {"name": "three-host-gate", "version": "0.1.0"},
    }});
    writeln!(stdin, "{init}").expect("initialize");
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    )
    .expect("initialized");
    let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
        "name": "hylla_ingest",
        "arguments": arguments,
    }});
    writeln!(stdin, "{call}").expect("tools/call");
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

async fn fe_answer(s: &Setup) -> String {
    let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("corpus");
    storage.ensure_schema().await.expect("schema");
    let api = LiveFeApi::new(Arc::new(storage))
        .with_language_server_source(Arc::new(s.settings.clone()))
        .with_prompt_profile_gate(Arc::new(SettingsPromptGate::new(
            s.settings.clone(),
            Some(s.config.clone()),
        )));
    api.ingest_start(IngestRequest {
        repo: s.repo.clone(),
        artifact: ArtifactRef::new(ARTIFACT, "main").expect("ref"),
        version: "0.0.1".into(),
        artifact_type: "code".into(),
        prompt_profile: "docs".into(),
        ignore: Vec::new(),
    })
    .await
    .expect_err("the FE ingest did not refuse")
    .to_string()
}

/// Every host reads the one `ingest.skip` row, so a literal that can never
/// match refuses on all three before the walk, naming the key.
#[tokio::test(flavor = "multi_thread")]
async fn the_three_ingest_hosts_refuse_one_malformed_skip_row_alike() {
    let s = setup().await;
    s.settings
        .setting_set(hylla_config::SKIP_LIST_ROW, &json!({"dirs": ["a/b"]}))
        .await
        .expect("write the skip-list row");
    let expected = hylla_config::resolve_skip_list(Some(&json!({"dirs": ["a/b"]})))
        .expect_err("a separator never matches")
        .to_string();
    assert!(expected.contains("ingest.skip.dirs"), "{expected}");

    for (host, answer) in [
        ("cli", cli_answer(&s)),
        ("mcp", mcp_answer(&s)),
        ("fe", fe_answer(&s).await),
    ] {
        assert!(
            answer.contains(&expected),
            "{host} did not refuse on the row.\nexpected to contain: {expected}\ngot: {answer}"
        );
    }
}

/// A VALID row is applied, not only read: the row skips both files, so a
/// structural ingest has no embeddable content and publishes, while an MCP host
/// that fell back to the shipped list would walk `lib.rs` and refuse on the
/// code body the pinned profile lacks.
#[tokio::test(flavor = "multi_thread")]
async fn the_mcp_ingest_applies_a_valid_skip_row() {
    let s = setup().await;
    let row = json!({"filenames": ["lib.rs", "README.md"]});
    s.settings
        .setting_set(hylla_config::SKIP_LIST_ROW, &row)
        .await
        .expect("write the skip-list row");

    let response = mcp_ingest(&s);
    assert!(
        response.get("error").is_none(),
        "the skip row did not reach the walk: {response}"
    );
    let result = &response["result"];
    let output: Value = match result.get("structuredContent") {
        Some(structured) => structured.clone(),
        None => serde_json::from_str(result["content"][0]["text"].as_str().expect("text"))
            .expect("JSON tool output"),
    };
    let skip = &output["skip_list"];
    assert_eq!(
        skip["declared"]["filenames"],
        json!({"literals": ["lib.rs", "README.md"], "provenance": "settings:ingest.skip"}),
        "{output}"
    );
    let mut skipped: Vec<&str> = output["not_read"]
        .as_array()
        .expect("not_read list")
        .iter()
        .filter(|group| group["reason"] == "skip_list")
        .flat_map(|group| group["files"].as_array().expect("files").iter())
        .map(|path| path.as_str().expect("path"))
        .collect();
    skipped.sort_unstable();
    assert_eq!(skipped, ["README.md", "lib.rs"], "{output}");
}

/// An MCP ingest naming no `blob_root` is served rather than refused: `serve` hands it the blob
/// root it resolved from its data dir, and nothing lands in the dir `serve` was started from.
/// Only a PDF writes blobs and this fixture has none, so WHERE blobs land is
/// `serve_ingest_blob_root.rs`'s to prove.
#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_ingest_naming_no_blob_root_uses_the_data_dir_not_the_cwd() {
    let s = setup().await;
    // Both files skipped, so the structural ingest publishes past the prompt gate.
    s.settings
        .setting_set(
            hylla_config::SKIP_LIST_ROW,
            &json!({"filenames": ["lib.rs", "README.md"]}),
        )
        .await
        .expect("write the skip-list row");
    let cwd = tempfile::tempdir().expect("cwd tempdir");

    let response = mcp_ingest_from(&s, None, cwd.path());
    assert!(
        response.get("error").is_none(),
        "the host's blob root did not serve the call: {response}"
    );
    let left: Vec<_> = std::fs::read_dir(cwd.path())
        .expect("read cwd")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert!(
        left.is_empty(),
        "serve wrote into its working dir: {left:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_three_ingest_hosts_refuse_one_input_with_one_answer() {
    let s = setup().await;
    let expected = oracle(&s).await;
    for part in ["code.function", "rust files", "docs", "saved in default"] {
        assert!(expected.contains(part), "{part:?} unnamed in {expected}");
    }

    let answers = [
        ("cli", cli_answer(&s)),
        ("mcp", mcp_answer(&s)),
        ("fe", fe_answer(&s).await),
    ];
    for (host, answer) in &answers {
        assert!(
            answer.contains(&expected),
            "{host} answered differently.\nexpected to contain: {expected}\ngot: {answer}"
        );
    }
}
