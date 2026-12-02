//! The real `hylla board name remove` takes a name off the board through the core's removal,
//! and refuses, exiting non-zero, without `--yes`, while a living session holds the name, and
//! for a name not on the board.

use std::path::Path;
use std::process::Output;

use camino::Utf8PathBuf;
use hylla_settings::SettingsDb;

use crate::settings_rows;

/// The settings store in `data`, as the real CLI opens it.
async fn settings(data: &Path) -> SettingsDb {
    let path = Utf8PathBuf::from_path_buf(data.join("settings.db")).expect("path");
    SettingsDb::open(&path).await.expect("settings")
}

/// `hylla board name remove <args>` in `data`.
fn remove(data: &Path, args: &[&str]) -> Output {
    settings_rows::hylla(data)
        .args(["board", "name", "remove"])
        .args(args)
        .output()
        .expect("real CLI")
}

/// It fails when the command is not wired to the core's removal, when a refusal exits 0, or
/// when a refusal deletes the row.
#[tokio::test]
async fn board_name_remove_takes_a_free_name_off_and_refuses_the_rest() {
    let data = tempfile::tempdir().expect("data");
    let db = settings(data.path()).await;
    db.board_identity_bind("test1", "u-test1")
        .await
        .expect("bound");
    let stderr = |output: &Output| String::from_utf8_lossy(&output.stderr).into_owned();

    let unconfirmed = remove(data.path(), &["test1"]);
    assert!(!unconfirmed.status.success(), "{}", stderr(&unconfirmed));
    assert!(
        stderr(&unconfirmed).contains("hylla board name remove test1 --yes"),
        "{}",
        stderr(&unconfirmed)
    );
    assert!(db.board_identity("test1").await.expect("read").is_some());

    let living = hylla_settings::claim_board_name(&data.path().join("board-sessions"), "test1")
        .expect("a living session holds test1");
    let held = remove(data.path(), &["test1", "--yes"]);
    assert!(!held.status.success(), "{}", stderr(&held));
    assert!(
        stderr(&held).contains(&format!("pid {}", std::process::id())),
        "{}",
        stderr(&held)
    );
    assert!(db.board_identity("test1").await.expect("read").is_some());
    drop(living);

    let removed = remove(data.path(), &["test1", "--yes"]);
    assert!(removed.status.success(), "{}", stderr(&removed));
    assert!(
        String::from_utf8_lossy(&removed.stdout).contains("took test1 off the board"),
        "{}",
        String::from_utf8_lossy(&removed.stdout)
    );
    assert!(db.board_identity("test1").await.expect("read").is_none());

    let again = remove(data.path(), &["test1", "--yes"]);
    assert!(!again.status.success(), "{}", stderr(&again));
    assert!(
        stderr(&again).contains("no session on this board is called test1"),
        "{}",
        stderr(&again)
    );
}
