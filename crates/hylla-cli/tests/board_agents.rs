//! The real `hylla board agents` lists the agents running now through the core's read: a name
//! whose lock a running program holds is listed, a bound name with no running program is not,
//! and the line on pinned agents is always there. A lock is read on macOS alone, so the file
//! runs there alone.
#![cfg(target_os = "macos")]

use std::path::Path;
use std::process::Output;

use camino::Utf8PathBuf;
use hylla_settings::SettingsDb;
use serde_json::Value;

mod settings_rows;

/// The settings store in `data`, as the real CLI opens it.
async fn settings(data: &Path) -> SettingsDb {
    let path = Utf8PathBuf::from_path_buf(data.join("settings.db")).expect("path");
    SettingsDb::open(&path).await.expect("settings")
}

/// `hylla board agents <args>` in `data`, which must succeed.
fn agents(data: &Path, args: &[&str]) -> Output {
    let output = settings_rows::hylla(data)
        .args(["board", "agents"])
        .args(args)
        .output()
        .expect("real CLI");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// It fails when the command is not wired to the core's read: a held name is not listed, a
/// name nobody runs under is, the pinned line is missing, the person is not given every field,
/// or the list does not empty when the program holding the name ends.
#[tokio::test]
async fn board_agents_lists_a_held_name_and_not_one_nobody_runs_under() {
    let data = tempfile::tempdir().expect("data");
    let db = settings(data.path()).await;
    for name in ["b-held", "b-idle"] {
        db.board_identity_bind(name, &format!("u-{name}"))
            .await
            .expect("bound");
    }
    let living = hylla_settings::claim_board_name(&data.path().join("board-sessions"), "b-held")
        .expect("a living session holds b-held");

    let line = stdout(&agents(data.path(), &[]));
    assert!(line.contains("b-held: no current work"), "{line}");
    assert!(!line.contains("b-idle"), "{line}");
    assert!(line.contains(hylla_work::PINNED_NOT_LISTED), "{line}");
    assert!(!line.contains(hylla_work::NOBODY_RUNNING), "{line}");

    let report: Value = serde_json::from_str(&stdout(&agents(data.path(), &["--json"])))
        .expect("the report is JSON");
    let result = &report["result"];
    let running = result["running"].as_array().expect("running");
    assert_eq!(running.len(), 1, "{report}");
    assert_eq!(running[0]["name"], "b-held", "{report}");
    assert_eq!(
        running[0]["agent"],
        Value::Null,
        "no record holds b-held: {report}"
    );
    assert_eq!(running[0]["work"], Value::Null, "{report}");
    assert_eq!(result["unread"], Value::Null, "{report}");
    assert_eq!(result["pinned"], hylla_work::PINNED_NOT_LISTED, "{report}");
    assert!(result["queue_declared"].is_boolean(), "{report}");
    assert_eq!(
        result["withheld"],
        serde_json::json!([]),
        "the person reads every field"
    );

    drop(living);
    let after = stdout(&agents(data.path(), &[]));
    assert!(after.contains(hylla_work::NOBODY_RUNNING), "{after}");
    assert!(!after.contains("b-held"), "{after}");
    assert!(after.contains(hylla_work::PINNED_NOT_LISTED), "{after}");
}
