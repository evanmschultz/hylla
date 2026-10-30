//! Characterization only: passing stale cases are RED EVIDENCE, not a fixed invariant.
//! These public legacy writes have no typed decision/evidence input. The probe
//! shows why a caller-side read or token check cannot supply that missing guard.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::SettingsDb;
use hylla_work::{Author, NewWorkNode, WorkError, WorkGraph, WorkNode, WorkNodeKind};
use serde_json::json;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage declaration"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("work declaration"));
    cascade
}

fn who() -> Author {
    Author::new("publication-probe").expect("author")
}

fn path(dir: &tempfile::TempDir, name: &str) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().join(name)).expect("utf8 path")
}

async fn node(work: &WorkGraph, key: &str, body: &str) -> WorkNode {
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Card,
            key: key.into(),
            author: who(),
            body: body.into(),
            to: Vec::new(),
        },
        &[],
    )
    .await
    .expect("create probe node")
}

#[tokio::test]
async fn fresh_evidence_publication_is_accepted_and_target_cas_still_refuses_drift() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = WorkGraph::open_at(&path(&dir, "work.db"), &cascade())
        .await
        .expect("work");
    let evidence = node(&work, "evidence", "eligible").await;
    let target = node(&work, "target", "unpublished").await;
    let head = work.head().await.expect("fresh evidence pin");
    assert_eq!(head.node(&evidence.id).expect("evidence").body, "eligible");
    let published = work
        .revise(&target, who(), "published")
        .await
        .expect("accepted fresh control");
    assert_ne!(published.uuid, target.uuid);
    assert!(matches!(
        work.revise(&target, who(), "overwrite").await,
        Err(WorkError::Drift { .. })
    ));
    drop(work);
    let reopened = WorkGraph::open_at(&path(&dir, "work.db"), &cascade())
        .await
        .expect("reopen");
    assert_eq!(
        reopened
            .node(&target.id)
            .await
            .expect("durable result")
            .body,
        "published"
    );
    assert_eq!(
        reopened.history(&target.id).await.expect("history").len(),
        2
    );
    eprintln!("CONTROL: fresh publication persisted; stale target UUID refused");
}

#[tokio::test]
async fn red_evidence_cached_dependency_can_change_before_legacy_publication() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work_path = path(&dir, "work.db");
    let work = WorkGraph::open_at(&work_path, &cascade())
        .await
        .expect("work");
    let rival = WorkGraph::open_at(&work_path, &cascade())
        .await
        .expect("rival");
    let evidence = node(&work, "evidence", "eligible").await;
    let target = node(&work, "target", "unpublished").await;
    let held = work.head().await.expect("held evidence pin");
    assert_eq!(
        held.node(&evidence.id).expect("held evidence").body,
        "eligible"
    );

    let changed = rival
        .revise(&evidence, who(), "ineligible")
        .await
        .expect("rival change");
    assert_ne!(changed.uuid, evidence.uuid);
    assert!(work.high_water().await.expect("current mark") > held.at());
    assert_eq!(
        work.node(&evidence.id)
            .await
            .expect("current evidence")
            .body,
        "ineligible"
    );
    assert_eq!(
        held.node(&evidence.id).expect("old evidence").body,
        "eligible"
    );

    work.revise(&target, who(), "published from held evidence")
        .await
        .expect("RED EVIDENCE: legacy target CAS accepts changed dependency");
    drop(rival);
    drop(work);
    let reopened = WorkGraph::open_at(&work_path, &cascade())
        .await
        .expect("reopen");
    assert_eq!(
        reopened
            .node(&target.id)
            .await
            .expect("durable publication")
            .body,
        "published from held evidence"
    );
    assert_eq!(
        reopened
            .node(&evidence.id)
            .await
            .expect("durable evidence")
            .body,
        "ineligible"
    );
    eprintln!(
        "RED EVIDENCE: stale dependency accepted; no dependency guard supplied by legacy revise"
    );
}

#[tokio::test]
async fn red_evidence_settings_can_change_after_the_last_token_check() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work_path = path(&dir, "work.db");
    let work = WorkGraph::open_at(&work_path, &cascade())
        .await
        .expect("work");
    let settings_path = path(&dir, "settings.db");
    let settings = SettingsDb::open(&settings_path).await.expect("settings");
    let rival = SettingsDb::open(&settings_path)
        .await
        .expect("rival settings");
    // This is declared probe evidence, not an implemented product rights schema.
    let key = "probe.publication_permission";
    settings
        .setting_set(key, &json!(true))
        .await
        .expect("allow evidence");
    let control = node(&work, "control", "unpublished").await;
    assert_eq!(
        settings
            .setting_get(key)
            .await
            .expect("fresh control evidence")
            .map(|entry| entry.value),
        Some(json!(true))
    );
    work.revise(&control, who(), "fresh settings control")
        .await
        .expect("accepted fresh settings control");
    assert_eq!(
        work.node(&control.id).await.expect("stored control").body,
        "fresh settings control"
    );
    let target = node(&work, "target", "unpublished").await;
    let before = settings.change_token().await.expect("before evidence");
    assert_eq!(
        settings
            .setting_get(key)
            .await
            .expect("read evidence")
            .map(|entry| entry.value),
        Some(json!(true))
    );
    assert_eq!(
        before,
        settings.change_token().await.expect("last token check")
    );

    // The writer must be able to commit in this gap; sleeps would not prove it.
    rival
        .setting_set(key, &json!(false))
        .await
        .expect("revoke evidence after check");
    work.revise(&target, who(), "published after evidence revocation")
        .await
        .expect("RED EVIDENCE: final token check does not serialize publication");
    assert_ne!(
        before,
        settings.change_token().await.expect("change is observable")
    );
    assert_eq!(
        settings
            .setting_get(key)
            .await
            .expect("current evidence")
            .map(|entry| entry.value),
        Some(json!(false))
    );
    drop(work);
    let reopened = WorkGraph::open_at(&work_path, &cascade())
        .await
        .expect("reopen");
    assert_eq!(
        reopened
            .node(&target.id)
            .await
            .expect("durable publication")
            .body,
        "published after evidence revocation"
    );
    eprintln!(
        "RED EVIDENCE: settings change after last check accepted; token detects but does not fence commit"
    );
}
