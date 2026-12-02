//! The real CLI plans without mutation, then closes only declared eligible cards.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph};
use serde_json::Value;

use crate::settings_rows;

#[test]
fn archive_purge_refuses_an_unknown_declared_keep_rule_before_planning() {
    let data = tempfile::tempdir().expect("data");
    let project = tempfile::tempdir().expect("project");
    let keep = project.path().join("keep.txt");
    std::fs::write(&keep, "").expect("empty explicit key list");
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let path = Utf8PathBuf::from_path_buf(data.path().join("settings.db")).expect("path");
        let settings = hylla_settings::SettingsDb::open(&path)
            .await
            .expect("settings");
        settings
            .setting_set(
                "board.archive_purge",
                &serde_json::json!({
                    "keep_rules": ["unknown-keep-rule"],
                    "private_columns": []
                }),
            )
            .await
            .expect("declare invalid policy");
    });
    let output = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", data.path())
        .args([
            "--json",
            "board",
            "purge-archived",
            "--keep-author",
            "developer",
            "--keep-file",
        ])
        .arg(&keep)
        .arg("--project")
        .arg(project.path())
        .arg("--dry-run")
        .output()
        .expect("real CLI");
    assert!(
        !output.status.success(),
        "invalid policy was ignored: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("unknown-keep-rule"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn archive_purge_mention_preservation_follows_the_stored_rule() {
    let data = tempfile::tempdir().expect("data");
    let project = tempfile::tempdir().expect("project");
    let keep = project.path().join("keep.txt");
    std::fs::write(&keep, "").expect("keys");
    let mut config = Cascade::new();
    config.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    config.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let work = WorkGraph::open_at(
        &Utf8PathBuf::from_path_buf(data.path().join("work.db")).expect("path"),
        &config,
    )
    .await
    .expect("work");
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    for (key, body, archived) in [("target", "fixture", true), ("live", "Read target.", false)] {
        let node = work
            .create_card(
                NewCard {
                    key: key.into(),
                    author: Author::new("orch").expect("author"),
                    title: "Fixture".into(),
                    column: "ready".into(),
                    body: body.into(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        if archived {
            work.archive_card(&node, Author::new("orch").expect("author"))
                .await
                .expect("archive");
        }
    }
    let settings = hylla_settings::SettingsDb::open(
        Utf8PathBuf::from_path_buf(data.path().join("settings.db")).expect("settings path"),
    )
    .await
    .expect("settings");
    for (rules, expected) in [
        (
            serde_json::json!(["live", "mentioned"]),
            serde_json::json!([]),
        ),
        (serde_json::json!(["live"]), serde_json::json!(["target"])),
    ] {
        settings
            .setting_set(
                "board.archive_purge",
                &serde_json::json!({
                    "keep_rules": rules, "private_columns": []
                }),
            )
            .await
            .expect("policy");
        let output = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
            .env("HYLLA_DATA_DIR", data.path())
            .args([
                "--json",
                "board",
                "purge-archived",
                "--keep-author",
                "developer",
                "--keep-file",
            ])
            .arg(&keep)
            .arg("--project")
            .arg(project.path())
            .arg("--dry-run")
            .output()
            .expect("CLI");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: Value = serde_json::from_slice(&output.stdout).expect("report");
        assert_eq!(report["result"]["delete_keys"], expected, "rules={rules}");
    }
}

#[tokio::test]
#[ignore = "requires an approved older CLI in HYLLA_PURGE_COMPAT_CLI"]
async fn older_cli_reads_a_fixture_with_a_cleanup_journal_kind() {
    let binary =
        std::env::var_os("HYLLA_PURGE_COMPAT_CLI").expect("approved older CLI path is required");
    let data = tempfile::tempdir().expect("compatibility data");
    let files = tempfile::tempdir().expect("binary copy");
    let mut config = Cascade::new();
    config.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    let path = Utf8PathBuf::from_path_buf(data.path().join("work.db")).expect("path");
    let work = WorkGraph::open_at(&path, &config).await.expect("work");
    work.create(
        hylla_work::NewWorkNode {
            kind: hylla_work::WorkNodeKind::AttachmentCleanup,
            key: "compatibility-journal".into(),
            author: Author::new("orch").expect("author"),
            body: "fixture-only journal".into(),
            to: Vec::new(),
        },
        &[],
    )
    .await
    .expect("new node kind fixture");
    let copied = files.path().join("older-hylla");
    std::fs::copy(binary, &copied).expect("copy approved older CLI");
    let output = settings_rows::fixture_command(&copied)
        .env("HYLLA_DATA_DIR", data.path())
        .args(["--json", "board", "order"])
        .output()
        .expect("older CLI fixture read");
    assert!(
        output.status.success(),
        "older board read refused journal kind: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    use std::io::Write;
    use std::process::Stdio;
    let mut child = settings_rows::fixture_command(&copied)
        .env("HYLLA_DATA_DIR", data.path())
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("older MCP fixture");
    {
        let mut input = child.stdin.take().expect("stdin");
        for request in [
            serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"purge-compatibility","version":"1"}}}),
            serde_json::json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"hylla_board_get","arguments":{"include_archived":true}}}),
        ] {
            writeln!(input, "{request}").expect("request");
        }
    }
    let output = child.wait_with_output().expect("MCP completion");
    let stdout = String::from_utf8(output.stdout).expect("stdout");
    let response = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value["id"] == 2)
        .expect("MCP response");
    assert!(
        response.get("error").is_none(),
        "{response}; stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_ne!(response["result"]["isError"], true, "{response}");
    assert!(
        response["result"]["structuredContent"]["cards"].is_array(),
        "{response}"
    );
}

#[tokio::test]
async fn archive_purge_cli_dry_run_and_execution_preserve_declared_cards() {
    let data = tempfile::tempdir().expect("data");
    let project = tempfile::tempdir().expect("project");
    let keep = project.path().join("keep.txt");
    std::fs::write(&keep, "ruling\n").expect("keep declaration");
    let mut config = Cascade::new();
    config.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    config.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let path = Utf8PathBuf::from_path_buf(data.path().join("work.db")).expect("path");
    let work = WorkGraph::open_at(&path, &config).await.expect("work");
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let mut ids = Vec::new();
    for (key, writer) in [
        ("human", "developer"),
        ("ruling", "orch"),
        ("doomed", "orch"),
    ] {
        let author = Author::new(writer).expect("author");
        let made = work
            .create_card(
                NewCard {
                    key: key.into(),
                    author: author.clone(),
                    title: key.into(),
                    column: "ready".into(),
                    body: "isolated CLI fixture".into(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        work.archive_card(&made, author).await.expect("archive");
        ids.push(made.id);
    }
    work.create(
        hylla_work::NewWorkNode {
            kind: hylla_work::WorkNodeKind::Comment,
            key: "human-comment".into(),
            author: Author::new("developer").expect("author"),
            body: "Participation is not card ownership.".into(),
            to: Vec::new(),
        },
        &[(hylla_work::WorkEdgeKind::On, ids[2].clone())],
    )
    .await
    .expect("comment");
    let run = |expected: Option<&str>, keep_commenter: bool| {
        let mut command = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
        command
            .env("HYLLA_DATA_DIR", data.path())
            .args([
                "--json",
                "board",
                "purge-archived",
                "--keep-author",
                "developer",
                "--keep-file",
            ])
            .arg(&keep)
            .arg("--project")
            .arg(project.path());
        if keep_commenter {
            command.args(["--keep-commenter", "developer"]);
        }
        if let Some(hash) = expected {
            command.arg("--expected-selection").arg(hash);
        } else {
            command.arg("--dry-run");
        }
        let output = command.output().expect("real CLI");
        assert!(
            output.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).expect("JSON report")
    };
    let with_commenter = run(None, true);
    assert_eq!(
        with_commenter["result"]["delete_keys"],
        serde_json::json!([])
    );
    let planned = run(None, false);
    assert_eq!(
        planned["result"]["delete_keys"],
        serde_json::json!(["doomed"]),
        "{planned}"
    );
    for id in &ids {
        assert!(work.node(id).await.is_ok());
    }
    for hash in [None, Some("wrong-hash")] {
        let mut command = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
        command
            .env("HYLLA_DATA_DIR", data.path())
            .args([
                "--json",
                "board",
                "purge-archived",
                "--keep-author",
                "developer",
                "--keep-file",
            ])
            .arg(&keep)
            .arg("--project")
            .arg(project.path());
        if let Some(hash) = hash {
            command.arg("--expected-selection").arg(hash);
        }
        let refused = command.output().expect("refused execution");
        assert!(!refused.status.success());
        assert!(
            String::from_utf8_lossy(&refused.stderr)
                .contains("reviewed selection is missing or changed")
        );
        assert!(
            work.node(&ids[2]).await.is_ok(),
            "refusal leaves target open"
        );
    }
    work.create(
        hylla_work::NewWorkNode {
            kind: hylla_work::WorkNodeKind::AttachmentCleanup,
            key: "malformed-cleanup-fixture".into(),
            author: Author::new("orch").expect("author"),
            body: "not JSON".into(),
            to: Vec::new(),
        },
        &[],
    )
    .await
    .expect("cleanup failure fixture");
    let executed = run(
        Some(
            planned["result"]["selection_hash"]
                .as_str()
                .expect("reviewed selection"),
        ),
        false,
    );
    assert_eq!(
        executed["result"]["closed"]["cards_closed"], 1,
        "{executed}"
    );
    assert!(
        executed["result"]["cleanup_error"]
            .as_str()
            .expect("cleanup error")
            .contains("attachment cleanup journal")
    );
    assert!(work.node(&ids[0]).await.is_ok());
    assert!(work.node(&ids[1]).await.is_ok());
    assert!(work.node(&ids[2]).await.is_err());
}
