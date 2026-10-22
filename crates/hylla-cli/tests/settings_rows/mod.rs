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

/// Child commands must not inherit the operator's Hylla paths or declarations.
pub fn fixture_command(executable: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(executable);
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"HYLLA_") {
            command.env_remove(key);
        }
    }
    command
}

/// `hylla <args>` with `data_dir` as the only declared location.
pub fn hylla(data_dir: &Path) -> Command {
    let mut command = fixture_command(env!("CARGO_BIN_EXE_hylla"));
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
    declare_embedding_at(data_dir, UNREACHABLE_EMBED_BASE_URL);
}

/// A content-embedding route, routed at `base_url`, as rows.
pub fn declare_embedding_at(data_dir: &Path, base_url: &str) {
    for (key, json) in hylla_test_support::embed_content_rows(base_url) {
        settings_set(data_dir, key, &json);
    }
}

/// The `storage` row placing the corpus at `db_path` (`:memory:` keeps it
/// off disk). It moves the corpus only: `settings.db` stays under `data_dir`.
pub fn declare_corpus(data_dir: &Path, db_path: &str) {
    settings_set(
        data_dir,
        "storage",
        &serde_json::json!({ "db_path": db_path }).to_string(),
    );
}

/// The `gdd` row placing the write-ahead logs under `wal_dir`.
pub fn declare_gdd_wal(data_dir: &Path, wal_dir: &Path) {
    settings_set(
        data_dir,
        "gdd",
        &serde_json::json!({ "wal_dir": wal_dir.to_str().expect("utf8 wal dir") }).to_string(),
    );
}

/// A serve fixture: the corpus at `db_path` and a content-embedding route at
/// `base_url`.
pub fn declare_serve(data_dir: &Path, db_path: &str, base_url: &str) {
    declare_corpus(data_dir, db_path);
    declare_embedding_at(data_dir, base_url);
}
