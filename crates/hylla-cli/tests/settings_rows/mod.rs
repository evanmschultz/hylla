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

/// Keep the fixture's environment intact except for the operator's login shell.
pub fn command_without_login_shell(executable: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(executable);
    command.env_remove("SHELL");
    command
}

/// Child commands must not inherit the operator's Hylla paths or declarations.
pub fn fixture_command(executable: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = command_without_login_shell(executable);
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

/// Turns the language-server pass off in `data_dir`'s settings.db, for a test whose subject is
/// not the cross-file edges a server finds: every language is declared as needing no server and
/// every server row is removed, so an ingest parses each code file and starts no server. The
/// shipped rows are seeded first, so the ingest's own seeding keeps these edits.
pub async fn declare_no_language_server(data_dir: &Path) {
    std::fs::create_dir_all(data_dir).expect("create the data root");
    let path = camino::Utf8PathBuf::from_path_buf(data_dir.join("settings.db"))
        .expect("utf8 settings path");
    let db = hylla_settings::SettingsDb::open(&path)
        .await
        .expect("open settings.db");
    db.seed_default_unit_rules()
        .await
        .expect("seed the shipped unit rules");
    db.seed_default_lsp_servers()
        .await
        .expect("seed the shipped server rows");
    let languages = db
        .unit_language_requirements()
        .await
        .expect("read the server requirements");
    for language in languages.keys() {
        db.unit_language_set_requires_server(language, false)
            .await
            .expect("declare the language as needing no server");
    }
    for declaration in db
        .lsp_declarations(None)
        .await
        .expect("list the server rows")
        .items
    {
        db.lsp_remove(declaration.language())
            .await
            .expect("remove the server row");
    }
}

/// [`declare_no_language_server`], for a test that runs on no async runtime of its own.
pub fn declare_no_language_server_blocking(data_dir: &Path) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime for the settings writes")
        .block_on(declare_no_language_server(data_dir));
}

/// One corpus node, a function `lib.rs`, in a new corpus at `db` under `artifact` and
/// `branch`, so a serve against that corpus starts.
pub async fn seed_corpus_node(db: &Path, artifact: &str, branch: &str) {
    use hylla_model::{
        ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
    };

    let storage = hylla_storage_sqlite::SqliteStorage::open_local(db)
        .await
        .expect("open corpus");
    storage.ensure_schema().await.expect("schema");
    let artifact = ArtifactRef::new(artifact, branch).expect("artifact ref");
    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![Node {
                core: NodeCore {
                    id: NodeIdBuilder::new(&artifact).segment("lib.rs").build(),
                    scope: Scope::Artifact(artifact),
                    kind: "code.Function".into(),
                    name: "lib.rs".into(),
                    locator: None,
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                version: SnapshotWindow::open(Snapshot::committed(1).expect("band 1")),
                enrichment: None,
                position: None,
            }],
            edges: Vec::new(),
        })
        .await
        .expect("seed node");
}
