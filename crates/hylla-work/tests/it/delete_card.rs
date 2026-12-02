//! A board card can be deleted with everything hanging on it, in one write,
//! without erasing its history. Real SQLite, through the public surface only.

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{EdgeQuery, NodeQuery, Snapshot, SnapshotPredicate};
use hylla_storage::StorageError;
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, DeclaredColumns, DraftTarget, DraftText, NewCard,
    NewQuestion, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNodeKind,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["todo", "doing"]).expect("declared columns")
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

fn card(key: &str) -> NewCard {
    NewCard {
        key: key.to_owned(),
        author: orch(),
        title: format!("card {key}"),
        column: "todo".to_owned(),
        body: "body".to_owned(),
        to: Vec::new(),
    }
}

fn comment(key: &str) -> NewWorkNode {
    NewWorkNode {
        kind: WorkNodeKind::Comment,
        key: key.to_owned(),
        author: orch(),
        body: "a remark".to_owned(),
        to: Vec::new(),
    }
}

fn question(key: &str) -> NewQuestion {
    NewQuestion {
        key: key.to_owned(),
        author: orch(),
        title: format!("question {key}"),
        body: "why?".to_owned(),
        refs: Vec::new(),
        to: Vec::new(),
        terminal: None,
    }
}

/// Every work node open at HEAD, by id.
async fn open_ids(work: &WorkGraph) -> Vec<String> {
    let mut ids: Vec<String> = work
        .storage()
        .nodes(NodeQuery::default())
        .map_ok(|n| n.core.id.to_string())
        .try_collect()
        .await
        .expect("read nodes");
    ids.sort();
    ids
}

async fn open_edge_count(work: &WorkGraph) -> usize {
    work.storage()
        .edges(EdgeQuery::default())
        .try_collect::<Vec<_>>()
        .await
        .expect("read edges")
        .len()
}

#[tokio::test]
async fn delete_closes_the_card_and_its_whole_thread_and_keeps_its_history() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let keep = work
        .create_card(card("keep"), &columns())
        .await
        .expect("card");
    let doomed = work
        .create_card(card("doomed"), &columns())
        .await
        .expect("card");
    let doomed = work
        .move_card(&doomed, orch(), "doing", &columns())
        .await
        .expect("move");
    let doomed = work
        .link_branch(&doomed, orch(), "work/doomed")
        .await
        .expect("branch");
    let remark = work
        .create(comment("c"), &[(WorkEdgeKind::On, doomed.id.clone())])
        .await
        .expect("comment");
    let asked = work
        .ask(&doomed.id, question("q"), &limits, &[])
        .await
        .expect("question");
    let answered = work
        .answer(&asked, orch(), "because")
        .await
        .expect("answer");
    let followed = work
        .follow_up(&asked.id, question("q2"), &limits, &[])
        .await
        .expect("follow-up");
    let kept_remark = work
        .create(comment("k"), &[(WorkEdgeKind::On, keep.id.clone())])
        .await
        .expect("comment on the kept card");
    let edges_before = open_edge_count(&work).await;

    let deleted = work.delete_card(&doomed).await.expect("delete");

    let mut closed: Vec<String> = deleted.nodes.iter().map(ToString::to_string).collect();
    closed.sort();
    let mut expected: Vec<String> = [
        &doomed.id,
        &remark.id,
        &asked.id,
        &answered.id,
        &followed.id,
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    expected.sort();
    assert_eq!(closed, expected, "the card and exactly its thread close");
    assert_eq!(deleted.card, doomed.id);

    let branch = work
        .id_for(WorkNodeKind::Branch, "work%2Fdoomed")
        .expect("id");
    let column = |name: &str| {
        work.id_for(WorkNodeKind::Column, &format!("column-{name}"))
            .expect("id")
            .to_string()
    };
    let mut still_open = vec![
        keep.id.to_string(),
        kept_remark.id.to_string(),
        branch.to_string(),
        column("todo"),
        column("doing"),
    ];
    still_open.sort();
    assert_eq!(
        open_ids(&work).await,
        still_open,
        "only the other card, its thread, the shared branch node and the columns' own nodes stay at HEAD"
    );
    assert_eq!(
        open_edge_count(&work).await,
        edges_before - deleted.edges_closed,
        "every closed edge left HEAD and no other did"
    );
    assert_eq!(
        open_edge_count(&work).await,
        1,
        "the kept card's comment edge"
    );
    assert!(matches!(
        work.node(&doomed.id).await,
        Err(WorkError::Storage(StorageError::NodeNotFound { .. }))
    ));

    // Closed, not erased: a read pinned before the delete still sees the card.
    let before = Snapshot::new(deleted.closed_at.value() - 1);
    let at_before: Vec<String> = work
        .storage()
        .nodes(NodeQuery {
            snapshot: Some(SnapshotPredicate::At(before)),
            ..NodeQuery::default()
        })
        .map_ok(|n| n.core.id.to_string())
        .try_collect()
        .await
        .expect("temporal read");
    for id in &expected {
        assert!(at_before.contains(id), "{id} readable before the delete");
    }
}

#[tokio::test]
async fn delete_refuses_a_stale_version_and_a_run_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let created = work.create_card(card("s"), &columns()).await.expect("card");
    work.move_card(&created, orch(), "doing", &columns())
        .await
        .expect("move");
    assert!(matches!(
        work.delete_card(&created).await,
        Err(WorkError::Drift { .. })
    ));
    assert!(
        work.node(&created.id).await.is_ok(),
        "a refusal closes nothing"
    );

    let run_card = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: "run-card".to_owned(),
                author: orch(),
                body: "todo".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run card");
    assert!(matches!(
        work.delete_card(&run_card).await,
        Err(WorkError::NotABoardCard { .. })
    ));
    let remark = work
        .create(comment("c"), &[(WorkEdgeKind::On, created.id.clone())])
        .await
        .expect("comment");
    assert!(matches!(
        work.delete_card(&remark).await,
        Err(WorkError::WrongKind { .. })
    ));
}

/// A node outside the card's thread that points into it would dangle; the
/// delete names it and closes nothing.
#[tokio::test]
async fn delete_refuses_while_anything_outside_the_thread_points_at_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let parent = work
        .create_card(card("parent"), &columns())
        .await
        .expect("card");
    let child = work
        .create_card_referencing(
            card("child"),
            &columns(),
            &limits,
            Vec::new(),
            &[],
            Some(&parent.id),
        )
        .await
        .expect("child");

    let err = work
        .delete_card(&parent)
        .await
        .expect_err("a parent with a child must not be deleted");
    assert!(
        matches!(&err, WorkError::StillReferenced { node, by } if *node == parent.id && by.contains(&child.id)),
        "{err:?}"
    );
    assert!(
        work.node(&parent.id).await.is_ok(),
        "a refusal closes nothing"
    );

    // A question elsewhere pointing at this card's question also holds it.
    let other = work
        .create_card(card("other"), &columns())
        .await
        .expect("card");
    let target = work
        .create_card(card("target"), &columns())
        .await
        .expect("card");
    let asked = work
        .ask(&target.id, question("tq"), &limits, &[])
        .await
        .expect("question");
    let pointer = work
        .create(
            comment("pointer"),
            &[
                (WorkEdgeKind::On, other.id.clone()),
                (WorkEdgeKind::RefersTo, asked.id.clone()),
            ],
        )
        .await
        .expect("comment");
    let err = work
        .delete_card(&target)
        .await
        .expect_err("a thread node referred to from outside holds the card");
    assert!(
        matches!(&err, WorkError::StillReferenced { node, by } if *node == asked.id && by.contains(&pointer.id)),
        "{err:?}"
    );
    assert!(work.node(&asked.id).await.is_ok());

    // Once the child goes, the parent may.
    work.delete_card(&child).await.expect("delete child");
    work.delete_card(&parent).await.expect("delete parent");
}

/// Writes an open edge of a kind no build writes from `from` to `to`,
/// straight through storage, as a later build with a new kind would.
async fn write_later_kind_edge(
    work: &WorkGraph,
    from: &hylla_model::NodeId,
    to: &hylla_model::NodeId,
) {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Scope, SnapshotWindow,
    };
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("work scope"));
    let at =
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("next band");
    work.storage()
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: Vec::new(),
            edges: vec![Edge {
                from: from.clone(),
                to: to.clone(),
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some("kind_from_a_later_build".into()),
                scope,
                algo_provenance: "fixture".into(),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                version: SnapshotWindow::open(at),
                span: None,
            }],
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("edge of a later build's kind");
}

/// An edge of a kind this build does not know, from outside the thread, still
/// holds the card: deleting it would leave that edge pointing at nothing.
#[tokio::test]
async fn delete_refuses_while_an_edge_of_an_unknown_kind_points_at_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let target = work
        .create_card(card("target"), &columns())
        .await
        .expect("card");
    let outside = work
        .create_card(card("outside"), &columns())
        .await
        .expect("card");
    write_later_kind_edge(&work, &outside.id, &target.id).await;
    let edges_before = open_edge_count(&work).await;

    let err = work
        .delete_card(&target)
        .await
        .expect_err("an unknown kind from outside must hold the card");
    assert!(
        matches!(
            &err,
            WorkError::StillReferenced { node, by }
                if *node == target.id && *by == vec![outside.id.clone()]
        ),
        "{err:?}"
    );
    assert!(
        work.node(&target.id).await.is_ok(),
        "a refusal closes nothing"
    );
    assert_eq!(open_edge_count(&work).await, edges_before, "no edge closed");
}

/// The same holds for an edge of an unknown kind into a node of the card's
/// thread: the comment would close and leave that edge pointing at nothing.
#[tokio::test]
async fn delete_refuses_while_an_edge_of_an_unknown_kind_points_into_its_thread() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let target = work
        .create_card(card("target"), &columns())
        .await
        .expect("card");
    let remark = work
        .create(comment("remark"), &[(WorkEdgeKind::On, target.id.clone())])
        .await
        .expect("comment");
    let outside = work
        .create_card(card("outside"), &columns())
        .await
        .expect("card");
    write_later_kind_edge(&work, &outside.id, &remark.id).await;
    let edges_before = open_edge_count(&work).await;

    let err = work
        .delete_card(&target)
        .await
        .expect_err("an unknown kind from outside into the thread must hold the card");
    assert!(
        matches!(
            &err,
            WorkError::StillReferenced { node, by }
                if *node == remark.id && *by == vec![outside.id.clone()]
        ),
        "{err:?}"
    );
    assert!(
        work.node(&target.id).await.is_ok(),
        "a refusal closes nothing"
    );
    assert!(work.node(&remark.id).await.is_ok(), "the comment stays");
    assert_eq!(open_edge_count(&work).await, edges_before, "no edge closed");
}

#[tokio::test]
async fn a_deleted_card_key_is_not_silently_reused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let created = work
        .create_card(card("once"), &columns())
        .await
        .expect("card");
    let remark = work
        .create(comment("once-c"), &[(WorkEdgeKind::On, created.id.clone())])
        .await
        .expect("comment");
    work.delete_card(&created).await.expect("delete");
    let reused = work.create_card(card("once"), &columns()).await;
    assert!(
        matches!(&reused, Err(WorkError::AlreadyExists { id }) if *id == created.id),
        "a deleted key's history is never overwritten, and the refusal says why: {reused:?}"
    );
    let other = work
        .create_card(card("elsewhere"), &columns())
        .await
        .expect("card");
    let reused = work
        .create(comment("once-c"), &[(WorkEdgeKind::On, other.id.clone())])
        .await;
    assert!(
        matches!(&reused, Err(WorkError::AlreadyExists { id }) if *id == remark.id),
        "{reused:?}"
    );
    assert!(work.node(&created.id).await.is_err(), "nothing reopened");
}

/// An attachment belongs to the item it is attached to, so it goes with the
/// card's thread rather than holding the card open.
#[tokio::test]
async fn delete_takes_attachments_on_the_card_and_its_thread_with_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let files = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let policy = AttachPolicy::new(std::num::NonZeroU64::new(1024 * 1024).expect("non-zero"));
    let shot = files.path().join("shot.png");
    std::fs::write(&shot, b"\x89PNG\r\n\x1a\nbytes").expect("write");
    let file = || AttachmentFile::probe(&shot, None, &policy).expect("probe");

    let doomed = work
        .create_card(card("with-files"), &columns())
        .await
        .expect("card");
    let remark = work
        .create(
            comment("with-files-c"),
            &[(WorkEdgeKind::On, doomed.id.clone())],
        )
        .await
        .expect("comment");
    let asked = work
        .ask(&doomed.id, question("with-files-q"), &limits, &[])
        .await
        .expect("question");
    let answered = work.answer(&asked, orch(), "here").await.expect("answer");
    let mut attached = Vec::new();
    for target in [&doomed.id, &remark.id, &asked.id, &answered.id] {
        attached.push(
            work.attach(target, orch(), file())
                .await
                .expect("attach")
                .id,
        );
    }
    let keep = work
        .create_card(card("keeps-file"), &columns())
        .await
        .expect("card");
    let kept_file = work.attach(&keep.id, orch(), file()).await.expect("attach");

    let deleted = work.delete_card(&doomed).await.expect("delete");

    for id in &attached {
        assert!(deleted.nodes.contains(id), "{id} closes with the card");
        assert!(work.node(id).await.is_err(), "{id} is gone from HEAD");
    }
    assert!(
        work.node(&kept_file.id).await.is_ok(),
        "another card's file stays"
    );
    assert_eq!(dangling_edges(&work).await, Vec::<String>::new());
}

/// Open edges whose either end has no open row: what a delete must never
/// leave behind.
async fn dangling_edges(work: &WorkGraph) -> Vec<String> {
    let edges: Vec<_> = work
        .storage()
        .edges(EdgeQuery::default())
        .try_collect()
        .await
        .expect("read edges");
    let mut dangling = Vec::new();
    for edge in edges {
        for end in [&edge.from, &edge.to] {
            if work.storage().get_node(&edge.scope, end).await.is_err() {
                dangling.push(format!("{} -> {}", edge.from, edge.to));
            }
        }
    }
    dangling
}

/// A comment or question created while its card is being deleted either
/// lands before the delete and goes with the thread, or finds the card gone
/// and lands nothing. It never stays open on a closed card.
#[tokio::test]
async fn a_thread_write_racing_a_delete_never_hangs_on_a_closed_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let (mut both_ok, mut create_lost, mut delete_lost) = (0, 0, 0);
    for i in 0..60 {
        let target = work
            .create_card(card(&format!("race-{i}")), &columns())
            .await
            .expect("card");
        let on = [(WorkEdgeKind::On, target.id.clone())];
        let (deleted, created) = if i % 2 == 0 {
            tokio::join!(
                work.delete_card(&target),
                work.create(comment(&format!("race-c-{i}")), &on)
            )
        } else {
            tokio::join!(
                work.delete_card(&target),
                work.ask(&target.id, question(&format!("race-q-{i}")), &limits, &[])
            )
        };
        match (&deleted, &created) {
            (Ok(_), Ok(_)) => both_ok += 1,
            (Ok(_), Err(_)) => create_lost += 1,
            (Err(WorkError::Drift { .. }), Ok(_)) => delete_lost += 1,
            other => panic!("iteration {i}: unexpected outcome {other:?}"),
        }
        assert_eq!(
            dangling_edges(&work).await,
            Vec::<String>::new(),
            "iteration {i}: {deleted:?} / {created:?}"
        );
        if let Ok(new) = &created
            && deleted.is_ok()
        {
            assert!(
                work.node(&new.id).await.is_err(),
                "iteration {i}: a thread node that landed first goes with the card"
            );
        }
    }
    eprintln!("RACE both_ok={both_ok} create_lost={create_lost} delete_lost={delete_lost}");
}

/// A delete lands after everything already recorded, closes included: a
/// snapshot some earlier delete already closed at is the past, and closing
/// another card there would change what a read pinned at it reported.
#[tokio::test]
async fn a_delete_never_lands_at_or_before_an_earlier_close() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let early = work
        .create_card(card("early"), &columns())
        .await
        .expect("card");
    let late = work
        .create_card(card("late"), &columns())
        .await
        .expect("card");
    let first = work.delete_card(&late).await.expect("delete late");
    let second = work.delete_card(&early).await.expect("delete early");
    assert!(
        second.closed_at > first.closed_at,
        "second close {:?} must follow the first {:?}",
        second.closed_at,
        first.closed_at
    );

    // A read pinned at the first close still sees the card closed second.
    let at_first: Vec<String> = work
        .storage()
        .nodes(NodeQuery {
            snapshot: Some(SnapshotPredicate::At(first.closed_at)),
            ..NodeQuery::default()
        })
        .map_ok(|n| n.core.id.to_string())
        .try_collect()
        .await
        .expect("temporal read");
    assert!(at_first.contains(&early.id.to_string()), "{at_first:?}");

    let after = work
        .create_card(card("after"), &columns())
        .await
        .expect("card");
    let version = work.node_version(&after.id).await.expect("version");
    assert!(
        version.window.snapshot_start > second.closed_at,
        "a create after the deletes opens after them"
    );
}

/// The person's unsent comment and answer on a card are written for that
/// card alone, so they go with it, a cleared one included; a draft on
/// another card stays.
#[tokio::test]
async fn delete_takes_the_persons_drafts_on_the_card_with_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let keep = work
        .create_card(card("keep"), &columns())
        .await
        .expect("card");
    let doomed = work
        .create_card(card("doomed"), &columns())
        .await
        .expect("card");
    let asked = work
        .ask(&doomed.id, question("q"), &limits, &[])
        .await
        .expect("question");
    let other = work
        .ask(&doomed.id, question("q2"), &limits, &[])
        .await
        .expect("question");
    let words = |text: &str| DraftText {
        text: text.to_owned(),
        to: Vec::new(),
        links: Vec::new(),
    };
    let comment_on = |card: &hylla_work::WorkNode| DraftTarget::Comment {
        card: card.id.clone(),
    };
    let answer_to = |question: &hylla_work::WorkNode| DraftTarget::Answer {
        card: doomed.id.clone(),
        question: question.id.clone(),
    };
    for (target, text) in [
        (comment_on(&doomed), "not sent yet"),
        (answer_to(&asked), "an answer not sent yet"),
        (answer_to(&other), "sent, so cleared"),
        (comment_on(&keep), "on the card that stays"),
    ] {
        work.draft_save(&target, words(text), None, &limits)
            .await
            .expect("draft");
    }
    let sent = work
        .draft(&answer_to(&other))
        .await
        .expect("read")
        .expect("kept");
    work.draft_clear(&answer_to(&other), sent.version)
        .await
        .expect("cleared");
    let drafts = || async {
        work.storage()
            .nodes(NodeQuery::default())
            .try_filter(|n| {
                std::future::ready(WorkNodeKind::of_id(&n.core.id) == Some(WorkNodeKind::Draft))
            })
            .try_collect::<Vec<_>>()
            .await
            .expect("read nodes")
            .len()
    };
    assert_eq!(drafts().await, 4, "each draft is a node");

    let doomed = work.node(&doomed.id).await.expect("read");
    let deleted = work.delete_card(&doomed).await.expect("delete");
    // The deletion is reported to whoever deleted, an agent included, so it
    // names the thread alone and never the person's drafts.
    assert!(
        deleted
            .nodes
            .iter()
            .all(|id| WorkNodeKind::of_id(id) != Some(WorkNodeKind::Draft)),
        "{:?}",
        deleted.nodes
    );

    for target in [comment_on(&doomed), answer_to(&asked), answer_to(&other)] {
        assert_eq!(work.draft(&target).await.expect("read"), None, "{target:?}");
    }
    assert_eq!(
        drafts().await,
        1,
        "only the draft on the card that stays is left"
    );
    assert_eq!(
        work.draft(&comment_on(&keep))
            .await
            .expect("read")
            .map(|d| d.content.text),
        Some("on the card that stays".to_owned())
    );
}
