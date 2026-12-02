//! A settings.db written by a newer build is a PROCESS-level refusal: the exit
//! status, stderr and the refusal file are observable only from outside.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_settings::{SettingsDb, SettingsError, SCHEMA_VERSION};

/// SQLite database header: the `user_version` pragma is the 4-byte big-endian
/// integer at offset 60 (sqlite.org/fileformat2.html §1.3).
const USER_VERSION_OFFSET: usize = 60;

/// A real settings.db, then stamped past what this build migrates to — the
/// state a newer build leaves behind.
fn settings_db_from_the_future(root: &std::path::Path, found: i64) -> Utf8PathBuf {
    let path = Utf8PathBuf::from_path_buf(root.join("settings.db")).expect("utf-8 temp root");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    rt.block_on(async {
        drop(
            SettingsDb::open(&path)
                .await
                .expect("a current settings.db"),
        );
    });
    // A WAL still holding page 1 would outrank the patched header.
    let wal = root.join("settings.db-wal");
    assert!(
        std::fs::metadata(&wal).map_or(true, |m| m.len() == 0),
        "the closed db left a non-empty WAL; the header patch would be shadowed"
    );
    let mut bytes = std::fs::read(&path).expect("read settings.db");
    let stamp = u32::try_from(found).expect("version fits the header field");
    bytes[USER_VERSION_OFFSET..USER_VERSION_OFFSET + 4].copy_from_slice(&stamp.to_be_bytes());
    std::fs::write(&path, bytes).expect("write settings.db");

    // Positive control on the fixture itself: the store must refuse it.
    let refused = rt.block_on(async { SettingsDb::open(&path).await.map(drop) });
    assert!(
        matches!(
            refused,
            Err(SettingsError::UnsupportedSchemaVersion { found: f, supported })
                if f == found && supported == SCHEMA_VERSION
        ),
        "the fixture is not a future-version settings.db: {refused:?}"
    );
    path
}

/// Only a refusal is safe to spawn: a launch that got past it would open a
/// window on whoever runs the suite.
#[test]
fn a_settings_db_newer_than_the_build_stops_the_launch_naming_both_versions() {
    let data_root = tempfile::tempdir().expect("a temp data root");
    let found = SCHEMA_VERSION + 2;
    let settings = settings_db_from_the_future(data_root.path(), found);
    let before = std::fs::read(&settings).expect("read settings.db");

    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla-app"))
        .env_remove("RUST_LOG")
        .env("HYLLA_DATA_DIR", data_root.path())
        // Nobody is at the suite to dismiss a native dialog.
        .env("HYLLA_DESKTOP__REFUSAL_DIALOG", "none")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the built binary spawns");

    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        match child.try_wait().expect("the child is waitable") {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the launch did not stop at the newer settings.db within the deadline");
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let out = child
        .wait_with_output()
        .expect("the child's output is readable");
    let stderr = String::from_utf8(out.stderr).expect("stderr is utf-8");
    let written =
        std::fs::read_to_string(data_root.path().join("startup-refusal.txt")).unwrap_or_default();

    assert_eq!(
        (
            status.code(),
            stderr.contains(settings.as_str()),
            stderr.contains(&format!("version {found}")),
            stderr.contains(&format!("version {SCHEMA_VERSION}")),
            stderr.contains("panicked at"),
            !written.is_empty() && stderr.starts_with(&written),
            // Never migrated down, never reset.
            std::fs::read(&settings).expect("read settings.db") == before,
        ),
        (Some(1), true, true, true, false, true, true),
        "status: {status}\nstderr: {stderr}"
    );
}
