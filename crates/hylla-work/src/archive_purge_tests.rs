use super::*;
use crate::{AttachPolicy, AttachmentFile, DeclaredColumns, NewCard};
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_test_support::rows::open_sql;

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

/// A duty's edge to an archived card neither keeps the card nor stands as a
/// linked conflict. The purge closes the edge with the card and leaves the duty
/// open as it was.
#[tokio::test]
async fn a_duty_edge_does_not_hold_a_purged_card_and_closes_with_it() {
    let (data, config, work) = duty_board().await;
    let author = Author::new("orch").expect("author");
    let card = duty_card(&work, "archived").await;
    let duty = duty_on(&work, &config, &card).await;
    work.archive_card(&card, author).await.expect("archive");
    let plan = plan_shipped(&work).await;
    assert!(
        hylla_settings::shipped_archive_purge()
            .expect("declaration")
            .keep_rules
            .contains(&hylla_settings::ArchiveKeepRule::Linked),
        "control: the linked rule is on"
    );
    assert_eq!(plan.delete_keys, ["archived"], "the card is not kept");
    assert!(plan.kept.is_empty(), "{:?}", plan.kept);
    assert!(plan.conflicts.is_empty(), "{:?}", plan.conflicts);
    assert!(
        plan.edges
            .iter()
            .any(|edge| edge.from == duty.id && edge.to == card.id),
        "the purge closes the duty's edge"
    );

    work.execute_archive_purge(&plan).await.expect("purge");

    let plain = rusqlite::Connection::open(data.path().join("work.db")).expect("plain");
    let open: i64 = plain
        .query_row(
            &format!(
                "SELECT COUNT(*) FROM edges WHERE {open} AND (from_id = ?1 OR to_id = ?1)",
                open = open_sql("")
            ),
            [card.id.as_str()],
            |row| row.get(0),
        )
        .expect("count");
    assert_eq!(open, 0, "no open edge names the purged card");
    assert_eq!(
        work.assignment(&card.id, None).await.expect("read"),
        Some(duty),
        "the duty is left open as it was"
    );
}

/// Only a duty's edge to its own card is the card's. A `duty_of` edge into an
/// archived card from another card's duty still keeps it.
#[tokio::test]
async fn a_duty_edge_from_another_cards_duty_still_keeps_the_card() {
    let (data, config, work) = duty_board().await;
    let author = Author::new("orch").expect("author");
    let archived = duty_card(&work, "archived").await;
    let other = duty_card(&work, "other").await;
    let duty = duty_on(&work, &config, &other).await;
    let plain = rusqlite::Connection::open(data.path().join("work.db")).expect("plain");
    let moved = plain
        .execute(
            "UPDATE edges SET to_id = ?1 WHERE from_id = ?2 AND relation_kind = 'duty_of'",
            [archived.id.as_str(), duty.id.as_str()],
        )
        .expect("point the edge at the archived card");
    assert_eq!(moved, 1, "control: the duty had its edge");
    work.archive_card(&archived, author).await.expect("archive");

    let plan = plan_shipped(&work).await;

    assert!(
        !plan.delete_keys.iter().any(|key| key == "archived"),
        "{:?}",
        plan.delete_keys
    );
    assert!(
        plan.kept.iter().any(|kept| kept.key == "archived"),
        "{:?}",
        plan.kept
    );
}

/// An empty board with the shipped storage and limits defaults.
async fn duty_board() -> (tempfile::TempDir, Cascade, WorkGraph) {
    let data = tempfile::tempdir().expect("data");
    let mut config = Cascade::new();
    config.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
    config.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    let db = camino::Utf8PathBuf::from_path_buf(data.path().join("work.db")).expect("path");
    let work = WorkGraph::open_at(&db, &config).await.expect("work");
    (data, config, work)
}

/// A card named `key` in the one column `ready`.
async fn duty_card(work: &WorkGraph, key: &str) -> WorkNode {
    let columns = DeclaredColumns::new(["ready"]).expect("columns");
    work.create_card(
        NewCard {
            key: key.into(),
            author: Author::new("orch").expect("author"),
            title: key.into(),
            column: "ready".into(),
            body: "fixture".into(),
            to: Vec::new(),
        },
        &columns,
    )
    .await
    .expect("card")
}

/// The shipped purge plan, with the developer protected.
async fn plan_shipped(work: &WorkGraph) -> ArchivePurgePlan {
    work.plan_archive_purge(
        &ArchivePurgePolicy::new(vec!["developer".into()], Vec::new())
            .expect("policy")
            .with_declaration(hylla_settings::shipped_archive_purge().expect("declaration")),
    )
    .await
    .expect("plan")
}

/// A waiting duty on `card`, written by a queue with no triggers.
async fn duty_on(work: &WorkGraph, config: &Cascade, card: &WorkNode) -> crate::Assignment {
    let author = Author::new("orch").expect("author");
    let mut queue = hylla_settings::shipped_board_queue().expect("queue");
    queue.triggers.clear();
    let waiting = queue
        .states
        .iter()
        .find(|state| state.means == hylla_settings::QueueStateMeans::Waiting)
        .expect("declared")
        .name
        .clone();
    let sight = crate::Sight::new(crate::Reader::Agent, BTreeSet::new());
    let names = hylla_settings::BoardNames::default();
    let columns = crate::BoardColumns::new(["ready", "running", "done"], &BTreeSet::new());
    let settled = hylla_settings::shipped_board_settled().expect("the seed");
    work.assignment_set(
        crate::AssignmentSet {
            card: card.id.clone(),
            duty: None,
            owner: Some("orch".into()),
            assignee: None,
            rank: Some(1),
            state: waiting,
            blocked_by: Vec::new(),
            scope: "scope".into(),
            author,
        },
        None,
        crate::QueueRules {
            queue: &queue,
            sight: &sight,
            names: &names,
            columns: &columns,
            settled: &settled,
        },
        &[],
        &crate::WorkLimits::resolve(config).expect("limits"),
    )
    .await
    .expect("duty")
}
