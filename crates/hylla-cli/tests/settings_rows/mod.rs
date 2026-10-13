//! Declares settings the way an operator does: the real `hylla settings set`,
//! against a temp data root named by `HYLLA_DATA_DIR`, with no config file.

// Each test binary compiles this module on its own, so a helper only some of
// them need is genuinely dead in the others.
#![allow(dead_code)]

use std::path::Path;
use std::process::{Command, Output};

/// Route every fixture here declares. Never dialled: only an ingest would
/// issue a request.
pub const UNREACHABLE_EMBED_BASE_URL: &str = "http://127.0.0.1:1/v1";

/// `hylla <args>` with `data_dir` as the only declared location.
pub fn hylla(data_dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hylla"));
    command.env("HYLLA_DATA_DIR", data_dir);
    command
}

/// `hylla settings set <key> <json>`, returned whatever it did.
pub fn try_settings_set(data_dir: &Path, key: &str, json: &str) -> Output {
    hylla(data_dir)
        .args(["settings", "set", key, json])
        .output()
        .expect("run hylla settings set")
}

/// `hylla settings set <key> <json>`; panics on refusal.
pub fn settings_set(data_dir: &Path, key: &str, json: &str) {
    let out = try_settings_set(data_dir, key, json);
    assert!(
        out.status.success(),
        "settings set {key} refused: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A content-embedding route, as rows.
pub fn declare_embedding(data_dir: &Path) {
    for (key, json) in hylla_test_support::embed_content_rows(UNREACHABLE_EMBED_BASE_URL) {
        settings_set(data_dir, key, &json);
    }
}
