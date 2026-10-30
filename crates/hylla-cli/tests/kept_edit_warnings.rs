//! Every CLI path that seeds shipped defaults names a kept edit on stderr, through the real
//! binary: an edit that holds back a newer default is otherwise invisible to the operator.

use std::path::Path;
use std::process::{Command, Output};

use hylla_audit::AuditDb;
use hylla_runtime::admission::mint_and_record_root;
use hylla_settings::{LspServer, SettingsDb, kept_edit_warning};

/// `hylla` with `data` as the only declared location.
fn hylla(data: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hylla"));
    command.env("HYLLA_DATA_DIR", data);
    command
}

const WF_ID: &str = "wf-kept-edit-warn-5c1e";
const ARTIFACT: &str = "github.com/hylla/kept-edit-warn";
const BRANCH: &str = "main";
const SNAPSHOT: i64 = 31_415;

async fn settings(data: &Path) -> SettingsDb {
    SettingsDb::open(data.join("settings.db").to_str().expect("utf8 tempdir"))
        .await
        .expect("open settings.db")
}

/// The developer's own row: a hand-added rust server from before the shipped one.
async fn edit_rust_server(db: &SettingsDb) {
    db.lsp_set(&LspServer {
        language: "rust".into(),
        command: "rust-analyzer".into(),
        args: vec![],
        root_markers: Some(vec!["Cargo.toml".into(), "Cargo.lock".into()]),
        install_hint: None,
    })
    .await
    .expect("edit rust");
}

/// Asserts `out`'s stderr carries each id's WARN line.
fn assert_warned(out: &Output, ids: &[&str]) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    for id in ids {
        let line = kept_edit_warning(id);
        assert!(
            stderr
                .lines()
                .any(|l| l.contains("WARN") && l.contains(&line)),
            "{id} not warned: {stderr}"
        );
    }
}

/// Startup warnings name kept edits and skipped kinds with a repair action.
#[tokio::test]
async fn routes_list_warns_on_kept_edits_and_a_skipped_kind() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let db = settings(data).await;
    db.seed_default_ingest_declarations().await.expect("seed");
    db.seed_default_harness_profiles().await.expect("seed");
    edit_rust_server(&db).await;
    db.board_colour_remove("teal")
        .await
        .expect("remove unused colour");
    let mut claude = db
        .harness_get("claude")
        .await
        .expect("read")
        .expect("the claude profile ships");
    claude.timeout_ms += 1;
    db.harness_upsert(&claude).await.expect("edit profile");
    drop(db);

    let out = hylla(data)
        .args(["routes", "list"])
        .output()
        .expect("run hylla routes list");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_warned(&out, &["lsp_servers/rust", "harness_profiles/claude"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.lines().any(|line| line.contains("WARN")
            && line.contains("skill")
            && line.contains("teal")
            && line.contains("declare the kind by hand or offer the colour again")),
        "{stderr}"
    );
}

/// `workflow run` seeds the shipped process and the routes after admission: a kept route edit
/// and a kept composite edit are both named, even when the run then refuses.
#[tokio::test]
async fn workflow_run_names_a_kept_route_edit_and_a_kept_composite_edit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path();
    let db = settings(data).await;
    hylla_workflow::seed_shipped_defaults(&db)
        .await
        .expect("seed");
    db.seed_default_agent_routes().await.expect("seed");
    let mut route = db
        .routes_get("enrichment")
        .await
        .expect("read")
        .expect("the enrichment route ships");
    route.model = "my-own-model".into();
    db.routes_set(&route).await.expect("edit route");
    db.composite_upsert("judge", &serde_json::json!({"mine": true}))
        .await
        .expect("edit judge");
    drop(db);
    let audit = AuditDb::open(
        data.join("audit.db").to_str().expect("utf8 tempdir"),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("open audit.db");
    let minted = mint_and_record_root(&audit, WF_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
        .await
        .expect("mint the grant the run is admitted under");
    drop(audit);

    let out = hylla(data)
        .args([
            "workflow",
            "run",
            WF_ID,
            "--artifact-id",
            ARTIFACT,
            "--branch",
            BRANCH,
            "--snapshot",
            &SNAPSHOT.to_string(),
            "--capability",
            &minted.token,
            "--hook-seed",
            "1",
        ])
        .output()
        .expect("run hylla workflow run");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && stderr.contains("no workflow declared under id"),
        "the run reached the definition read, past the seed: {stderr}"
    );
    assert_warned(
        &out,
        &["agent_routes/enrichment", "workflow_composites/judge"],
    );
}
