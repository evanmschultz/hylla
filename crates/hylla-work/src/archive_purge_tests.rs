use super::*;
use crate::{AttachPolicy, AttachmentFile, DeclaredColumns, NewCard};
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};

#[test]
fn exclusive_rename_never_overwrites_an_occupied_restore_path() {
    let dir = tempfile::tempdir().expect("fixture");
    let root = dir.path().canonicalize().expect("root");
    let source = root.join("quarantined");
    let target = root.join("original");
    std::fs::write(&source, b"old attachment").expect("source");
    std::fs::write(&target, b"new unrelated bytes").expect("target");
    assert!(rename_without_replace(&source, &target).is_err());
    assert_eq!(
        std::fs::read(&source).expect("source kept"),
        b"old attachment"
    );
    assert_eq!(
        std::fs::read(&target).expect("target kept"),
        b"new unrelated bytes"
    );
}

#[cfg(unix)]
#[test]
fn a_symlinked_parent_refuses_a_move_without_changing_bytes() {
    let dir = tempfile::tempdir().expect("fixture");
    let root = dir.path().canonicalize().expect("root");
    let actual = root.join("actual");
    std::fs::create_dir(&actual).expect("actual");
    let alias = root.join("alias");
    std::os::unix::fs::symlink(&actual, &alias).expect("symlink");
    std::fs::write(actual.join("bytes"), b"kept").expect("bytes");
    let refusal = rename_without_replace(&alias.join("bytes"), &root.join("target"))
        .expect_err("symlinked parent");
    assert_eq!(
        refusal.to_string(),
        "attachment parent is symlinked or changed; no paths changed"
    );
    assert_eq!(std::fs::read(actual.join("bytes")).expect("kept"), b"kept");
    assert!(!root.join("target").exists());
}

#[tokio::test]
async fn an_attachment_committed_during_the_move_restores_the_original_path() {
    exercise_move(false, false).await;
}

#[tokio::test]
async fn restart_after_rename_recovers_the_journaled_destination() {
    exercise_move(true, false).await;
}

#[tokio::test]
async fn two_cleanup_runs_preserve_the_winning_journal_and_all_bytes() {
    exercise_move(false, true).await;
}

async fn exercise_move(interrupt: bool, parallel: bool) {
    let data = tempfile::tempdir().expect("data");
    let files = tempfile::tempdir().expect("project");
    let root = files.path().canonicalize().expect("root");
    let folder = root.join(".hylla/attachments");
    std::fs::create_dir_all(&folder).expect("folder");
    let path = folder.join("race.txt");
    std::fs::write(&path, b"recoverable race bytes").expect("fixture bytes");
    let mut config = Cascade::new();
    config.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    config.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let db = camino::Utf8PathBuf::from_path_buf(data.path().join("work.db")).expect("path");
    let work = WorkGraph::open_at(&db, &config).await.expect("work");
    let concurrent = WorkGraph::open_at(&db, &config)
        .await
        .expect("second connection");
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    settings
        .attachment_folder_for_set(
            root.to_str().expect("root"),
            Some(folder.to_str().expect("folder")),
        )
        .await
        .expect("declare");
    let author = Author::new("orch").expect("author");
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    let mut cards = Vec::new();
    for key in ["archived", "live"] {
        cards.push(
            work.create_card(
                NewCard {
                    key: key.into(),
                    author: author.clone(),
                    title: key.into(),
                    column: "ready".into(),
                    body: "fixture".into(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card"),
        );
    }
    let file = AttachmentFile::probe(
        &path,
        None,
        &AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("limit")),
    )
    .expect("probe");
    work.attach(&cards[0].id, author.clone(), file.clone())
        .await
        .expect("attach");
    work.archive_card(&cards[0], author.clone())
        .await
        .expect("archive");
    let plan = work
        .plan_archive_purge(
            &ArchivePurgePolicy::new(vec!["developer".into()], Vec::new())
                .expect("policy")
                .with_declaration(hylla_settings::shipped_archive_purge().expect("declaration")),
        )
        .await
        .expect("plan");
    let prekey = uuid::Uuid::new_v4().to_string();
    let preid = work
        .id_for(WorkNodeKind::AttachmentCleanup, &prekey)
        .expect("journal id");
    let prerecord = AttachmentCleanup {
        id: preid.clone(),
        files: vec![file.clone()],
        nodes: plan.rows.iter().map(|row| row.core.id.clone()).collect(),
        versions: plan
            .rows
            .iter()
            .map(|row| crate::decode(row).map(|node| (node.id, node.uuid)))
            .collect::<Result<_, _>>()
            .expect("versions"),
        retired_at: None,
        awaiting_retire: true,
        targets_closed: false,
        moves: BTreeMap::new(),
        loaded_version: None,
    };
    work.create(
        crate::NewWorkNode {
            kind: WorkNodeKind::AttachmentCleanup,
            key: prekey,
            author: author.clone(),
            body: serde_json::to_string(&prerecord).expect("journal"),
            to: Vec::new(),
        },
        &[],
    )
    .await
    .expect("live or crashed prerecord");
    let untouched = concurrent
        .cleanup_purged_attachments(&settings, &root)
        .await
        .expect("concurrent cleanup");
    assert_eq!(untouched.retained.len(), 1);
    assert!(
        untouched.retained[0]
            .1
            .contains("awaiting Retire, or crashed before Retire")
    );
    assert!(
        work.node(&preid).await.is_ok(),
        "live prerecord never closed by cleanup"
    );
    assert!(path.exists());
    let restart = WorkGraph::open_at(&db, &config)
        .await
        .expect("restart before Retire");
    let crash_report = restart
        .cleanup_purged_attachments(&settings, &root)
        .await
        .expect("crashed prerecord report");
    assert_eq!(crash_report.retained.len(), 1);
    assert!(
        crash_report.retained[0]
            .1
            .contains("awaiting Retire, or crashed before Retire")
    );
    assert!(path.exists());
    drop(restart);
    let mut abandoned = concurrent
        .pending_attachment_cleanup()
        .await
        .expect("durable prerecord");
    assert_eq!(abandoned.len(), 1);
    work.execute_archive_purge(&plan).await.expect("purge");
    let losing = concurrent
        .pending_attachment_cleanup()
        .await
        .expect("lost-race record");
    assert!(
        losing
            .iter()
            .any(|record| record.id == preid && record.awaiting_retire)
    );
    abandoned[0].loaded_version = Some(work.node(&preid).await.expect("kept journal").uuid);
    work.close_attachment_cleanup(&abandoned[0])
        .await
        .expect("fixture disposes its own unused prerecord");
    if parallel {
        let (left, right) = tokio::join!(
            work.cleanup_purged_attachments(&settings, &root),
            concurrent.cleanup_purged_attachments(&settings, &root),
        );
        let mut destinations = Vec::new();
        for result in [left, right].into_iter().flatten() {
            destinations.extend(
                result
                    .quarantined
                    .into_iter()
                    .map(|(_, destination)| destination),
            );
        }
        assert!(!destinations.is_empty(), "one run must quarantine the file");
        for destination in destinations {
            assert_eq!(
                std::fs::read(destination).expect("all bytes retained"),
                b"recoverable race bytes"
            );
        }
        return;
    }
    let result = work
        .quarantine_with_observer(&settings, &root, || {
            let concurrent = &concurrent;
            let id = cards[1].id.clone();
            let author = author.clone();
            let file = file.clone();
            async move {
                if interrupt {
                    return Err(WorkError::Corrupt {
                        id,
                        reason: "injected stop after rename".into(),
                    });
                }
                concurrent.attach(&id, author, file).await?;
                Ok(())
            }
        })
        .await;
    if interrupt {
        assert!(result.is_err());
        assert!(!path.exists());
        drop(plan);
        drop(work);
        drop(concurrent);
        let reopened = WorkGraph::open_at(&db, &config)
            .await
            .expect("reopen after interrupted move");
        let pending = reopened
            .pending_attachment_cleanup()
            .await
            .expect("journal");
        assert_eq!(pending.len(), 1);
        let mut first_writer = pending[0].clone();
        let mut stale_writer = pending[0].clone();
        first_writer
            .moves
            .insert("first-writer".into(), "kept-value".into());
        reopened
            .save_attachment_cleanup(&mut first_writer)
            .await
            .expect("first CAS");
        stale_writer
            .moves
            .insert("stale-writer".into(), "must-not-land".into());
        let refusal = reopened
            .save_attachment_cleanup(&mut stale_writer)
            .await
            .expect_err("stale CAS refuses");
        assert!(matches!(refusal, WorkError::Drift { .. }));
        let stale_close = reopened
            .close_attachment_cleanup(&stale_writer)
            .await
            .expect_err("stale close refuses");
        assert!(matches!(stale_close, WorkError::Drift { .. }));
        let saved = reopened
            .pending_attachment_cleanup()
            .await
            .expect("saved journal");
        assert_eq!(
            saved[0].moves.get("first-writer").map(String::as_str),
            Some("kept-value")
        );
        assert!(!saved[0].moves.contains_key("stale-writer"));
        let destination = pending[0]
            .moves
            .get(path.to_str().expect("path"))
            .expect("journaled destination");
        assert_eq!(
            std::fs::read(destination).expect("recoverable quarantined bytes"),
            b"recoverable race bytes"
        );
        let mut tampered = saved[0].clone();
        tampered.moves.insert(
            path.to_str().expect("path").into(),
            root.join("outside-bytes").to_string_lossy().into_owned(),
        );
        reopened
            .save_attachment_cleanup(&mut tampered)
            .await
            .expect("tamper fixture");
        let refused = reopened
            .cleanup_purged_attachments(&settings, &root)
            .await
            .expect("tamper report");
        assert_eq!(refused.retained.len(), 1);
        assert_eq!(
            refused.retained[0].1,
            "invalid or replaced quarantine destination; no paths changed"
        );
        assert_eq!(
            std::fs::read(destination).expect("original quarantine kept"),
            b"recoverable race bytes"
        );
        tampered
            .moves
            .insert(path.to_str().expect("path").into(), destination.clone());
        reopened
            .save_attachment_cleanup(&mut tampered)
            .await
            .expect("restore valid fixture journal");
        let retry = reopened
            .cleanup_purged_attachments(&settings, &root)
            .await
            .expect("retry");
        assert!(retry.retained.is_empty(), "{retry:?}");
        assert!(
            reopened
                .pending_attachment_cleanup()
                .await
                .expect("complete")
                .is_empty()
        );
        return;
    }
    assert!(result.is_ok());
    assert_eq!(
        std::fs::read(&path).expect("restored original path"),
        b"recoverable race bytes"
    );
    let report = result.expect("report");
    assert!(report.quarantined.is_empty());
    assert_eq!(report.retained.len(), 1);
}
