//! Who an item is for, when it was sent, and what each recipient has done with
//! it. Real SQLite, through the public surface only.

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::EdgeQuery;
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewQuestion, NewWorkNode, ReceiptStage, WorkEdgeKind,
    WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    // As every process opens it, so a second handle's write waits its turn.
    let declared = hylla_config::resolve_storage_write_contention(&cascade()).expect("contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    let settings = hylla_settings::SettingsDb::open_with_lock_budget(
        path.with_file_name("settings.db"),
        budget,
    )
    .await
    .expect("settings.db");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
        .with_board_settings(&settings)
        .await
        .expect("board settings")
}

#[tokio::test]
async fn empty_receipt_batch_does_not_resolve_a_corrupt_writer_id() {
    let dir = tempfile::tempdir().expect("tempdir");
    let settings = hylla_settings::SettingsDb::open(
        Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8"),
    )
    .await
    .expect("settings");
    settings
        .seed_default_board_aliases()
        .await
        .expect("aliases");
    settings
        .setting_set("board.author.orch", &serde_json::json!({"uuid": 17}))
        .await
        .expect("malformed writer id");
    let work = open(&dir).await;
    let on = card(&work, "empty-corrupt-author", &[]).await;
    let work = work
        .with_author_ids(settings)
        .await
        .expect("associate author settings");
    let mark = work.high_water().await.expect("mark");
    let revision = work.metadata_revision().await.expect("revision");
    for stage in [ReceiptStage::Delivered, ReceiptStage::Received] {
        assert!(
            work.record_receipts(&[], &who("orchestrator"), stage)
                .await
                .expect("empty batch needs no writer identity")
                .is_empty()
        );
        let error = work
            .record_receipts(std::slice::from_ref(&on.id), &who("orchestrator"), stage)
            .await
            .expect_err("nonempty batch must resolve the writer identity");
        assert!(matches!(
            error,
            WorkError::AuthorId { source, .. }
                if matches!(*source, hylla_settings::SettingsError::CorruptRow(_))
        ));
    }
    assert_eq!(work.high_water().await.expect("unchanged mark"), mark);
    assert_eq!(
        work.metadata_revision().await.expect("unchanged revision"),
        revision
    );
    assert!(
        work.receipts_of(&[on.id])
            .await
            .expect("receipts")
            .values()
            .all(Vec::is_empty)
    );
}

#[tokio::test]
async fn empty_receipt_batch_does_not_acquire_a_work_writer_lock() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "empty-held-writer", &[]).await;
    let mark = work.high_water().await.expect("mark");
    let revision = work.metadata_revision().await.expect("revision");
    let writer = rusqlite::Connection::open(dir.path().join("work.db")).expect("writer");
    writer
        .execute_batch("BEGIN IMMEDIATE")
        .expect("held writer");
    for stage in [ReceiptStage::Delivered, ReceiptStage::Received] {
        assert!(
            work.record_receipts(&[], &who("orchestrator"), stage)
                .await
                .expect("empty batch must not need the held writer lock")
                .is_empty()
        );
    }
    writer.execute_batch("ROLLBACK").expect("release writer");
    assert_eq!(work.high_water().await.expect("unchanged mark"), mark);
    assert_eq!(
        work.metadata_revision().await.expect("unchanged revision"),
        revision
    );
    assert!(
        work.record_receipt(&on.id, &who("orchestrator"), ReceiptStage::Delivered)
            .await
            .expect("nonempty control after releasing the lock")
            .written
    );
    assert_eq!(
        work.metadata_revision().await.expect("written revision"),
        revision + 1
    );
    assert_eq!(work.high_water().await.expect("metadata only"), mark);
}

#[tokio::test]
async fn receipt_batches_are_atomic_idempotent_and_converge_when_overlapping() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "batch", &["orchestrator"]).await;
    let a = comment(&work, &on, "a", "developer", &["orchestrator"]).await;
    let b = comment(&work, &on, "b", "developer", &["orchestrator"]).await;
    let c = comment(&work, &on, "c", "developer", &["orchestrator"]).await;
    let recipient = who("orchestrator");
    let before = work.cas_commit_count().expect("owned adapter");
    let mark = work.high_water().await.expect("graph mark");
    let revision = work.metadata_revision().await.expect("metadata revision");
    let first = work
        .record_receipts(
            &[a.id.clone(), b.id.clone()],
            &recipient,
            ReceiptStage::Received,
        )
        .await
        .expect("batch");
    assert!(first.iter().all(|receipt| receipt.written));
    assert_eq!(work.cas_commit_count().expect("owned adapter"), before);
    assert_eq!(work.high_water().await.expect("graph unchanged"), mark);
    assert_eq!(
        work.metadata_revision().await.expect("metadata revision"),
        revision + 1
    );
    let repeated = work
        .record_receipts(
            &[a.id.clone(), b.id.clone()],
            &recipient,
            ReceiptStage::Received,
        )
        .await
        .expect("repeat");
    assert!(repeated.iter().all(|receipt| !receipt.written));
    assert_eq!(first[0].node, repeated[0].node);
    assert_eq!(work.cas_commit_count().expect("owned adapter"), before);
    assert_eq!(work.high_water().await.expect("graph unchanged"), mark);
    assert_eq!(
        work.metadata_revision().await.expect("metadata revision"),
        revision + 1
    );
    let rival = open(&dir).await;
    let left_ids = [a.id.clone(), c.id.clone()];
    let right_ids = [b.id.clone(), c.id.clone()];
    let (left, right) = tokio::join!(
        work.record_receipts(&left_ids, &recipient, ReceiptStage::Delivered),
        rival.record_receipts(&right_ids, &recipient, ReceiptStage::Delivered),
    );
    assert_eq!(left.expect("left").len(), 2);
    assert_eq!(right.expect("right").len(), 2);
    assert_eq!(
        work.metadata_revision().await.expect("overlapping batches"),
        revision + 3
    );
    assert_eq!(work.high_water().await.expect("graph unchanged"), mark);
    assert_eq!(work.cas_commit_count().expect("owned adapter"), before);
    let delivered = work
        .receipts_of(&[a.id.clone(), b.id.clone(), c.id.clone()])
        .await
        .expect("converged receipts");
    for id in [&a.id, &b.id, &c.id] {
        assert_eq!(
            delivered[id]
                .iter()
                .filter(|row| row.stage == ReceiptStage::Delivered)
                .count(),
            1
        );
    }
    let invalid = work.id_for(WorkNodeKind::Comment, "missing").expect("id");
    let before = work.cas_commit_count().expect("owned adapter");
    let revision = work
        .metadata_revision()
        .await
        .expect("before invalid batch");
    assert!(
        work.record_receipts(&[c.id.clone(), invalid], &recipient, ReceiptStage::Received)
            .await
            .is_err()
    );
    assert_eq!(work.cas_commit_count().expect("owned adapter"), before);
    assert_eq!(
        work.metadata_revision()
            .await
            .expect("rejected batch revision"),
        revision
    );
    assert_eq!(work.high_water().await.expect("graph unchanged"), mark);
    assert!(
        work.receipts_of(std::slice::from_ref(&c.id))
            .await
            .expect("receipts")[&c.id]
            .iter()
            .all(|receipt| receipt.stage != ReceiptStage::Received)
    );
}

#[tokio::test]
async fn indexed_head_receipts_hold_their_capture_across_metadata_writes_and_refresh() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "indexed-capture", &["orchestrator"]).await;
    let a = comment(&work, &on, "indexed-a", "developer", &["orchestrator"]).await;
    let b = comment(&work, &on, "indexed-b", "developer", &["orchestrator"]).await;
    let recipient = who("orchestrator");
    work.record_receipts(
        &[a.id.clone(), b.id.clone()],
        &recipient,
        ReceiptStage::Delivered,
    )
    .await
    .expect("delivered");
    let mut head = work.head().await.expect("capture");
    let before = head
        .receipts()
        .expect("captured receipts")
        .collect::<Vec<_>>();
    for item in [&a.id, &b.id, &on.id] {
        assert_eq!(
            head.receipts_of(item).expect("indexed"),
            before
                .iter()
                .filter(|row| &row.item == item)
                .cloned()
                .collect::<Vec<_>>()
        );
    }
    work.record_receipt(&a.id, &recipient, ReceiptStage::Received)
        .await
        .expect("later metadata");
    assert_eq!(
        head.receipts()
            .expect("unchanged capture")
            .collect::<Vec<_>>(),
        before
    );
    assert_eq!(head.receipts_of(&a.id).expect("held item").len(), 1);
    let held = head.clone();
    head.refresh(&work, head.at())
        .await
        .expect("same-pin metadata refresh");
    assert_eq!(head.receipts_of(&a.id).expect("refreshed item").len(), 2);
    assert_eq!(held.receipts_of(&a.id).expect("cloned capture").len(), 1);
    let old_at = head.at();
    comment(&work, &on, "indexed-new-pin", "developer", &[]).await;
    let old = work.head_at(old_at).await.expect("historical graph");
    assert!(
        matches!(old.receipts_of(&a.id), Err(WorkError::CurrentMetadataUnavailable { at }) if at == old_at)
    );
    head.refresh(&work, work.high_water().await.expect("new pin"))
        .await
        .expect("advance capture");
    assert_eq!(head.receipts_of(&a.id).expect("advanced item").len(), 2);
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

async fn card(work: &WorkGraph, key: &str, to: &[&str]) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: who("developer"),
            title: format!("card {key}"),
            column: "todo".to_owned(),
            body: "body".to_owned(),
            to: names(to),
        },
        &DeclaredColumns::new(["todo"]).expect("columns"),
    )
    .await
    .expect("card")
}

async fn comment(work: &WorkGraph, on: &WorkNode, key: &str, by: &str, to: &[&str]) -> WorkNode {
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: key.to_owned(),
            author: who(by),
            body: "a remark".to_owned(),
            to: names(to),
        },
        &[(WorkEdgeKind::On, on.id.clone())],
    )
    .await
    .expect("comment")
}

fn question(key: &str, by: &str) -> NewQuestion {
    NewQuestion {
        key: key.to_owned(),
        author: who(by),
        title: format!("question {key}"),
        body: "which?".to_owned(),
        refs: Vec::new(),
        to: Vec::new(),
        terminal: None,
    }
}

fn is_rfc3339_utc(at: &str) -> bool {
    time::OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339)
        .is_ok_and(|t| t.offset().is_utc())
}

/// An item keeps who it is for and when it was sent, and a later version of
/// it keeps both.
#[tokio::test]
async fn an_item_carries_its_recipients_and_the_time_it_was_sent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let made = card(&work, "c", &["orchestrator", "builder"]).await;
    assert_eq!(made.to, names(&["orchestrator", "builder"]));
    let sent = made
        .sent_at
        .clone()
        .expect("a card records when it was sent");
    assert!(is_rfc3339_utc(&sent), "{sent}");

    let read = work.node(&made.id).await.expect("read");
    assert_eq!(read.to, made.to);
    assert_eq!(read.sent_at, made.sent_at);

    let moved = work
        .move_card(
            &read,
            who("developer"),
            "todo2",
            &DeclaredColumns::new(["todo", "todo2"]).expect("columns"),
        )
        .await
        .expect("move");
    assert_eq!(moved.to, made.to, "a move keeps the recipients");
    assert_eq!(moved.sent_at, made.sent_at, "a move keeps the send time");

    let said = comment(&work, &made, "c1", "developer", &["orchestrator"]).await;
    assert_eq!(
        work.node(&said.id).await.expect("read").to,
        names(&["orchestrator"])
    );
    assert!(said.sent_at.as_deref().is_some_and(is_rfc3339_utc));
}

/// Recipients belong to things a person reads; a blank, padded or repeated
/// name is refused, and so is a list on any other kind. Nothing is written.
#[tokio::test]
async fn bad_recipients_are_refused_before_anything_is_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "c", &[]).await;
    for (i, to) in [
        names(&[" "]),
        names(&["orchestrator "]),
        names(&["a", "a"]),
        names(&[""]),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("bad-{i}");
        let refused = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: key.clone(),
                    author: who("developer"),
                    body: "x".to_owned(),
                    to: to.clone(),
                },
                &[(WorkEdgeKind::On, on.id.clone())],
            )
            .await;
        assert!(
            matches!(refused, Err(WorkError::BadRecipient { .. })),
            "{to:?}: {refused:?}"
        );
        let id = work.id_for(WorkNodeKind::Comment, &key).expect("id");
        assert!(work.node(&id).await.is_err(), "{to:?}: nothing written");
    }
    for kind in [WorkNodeKind::Run, WorkNodeKind::Outcome] {
        let links = if kind == WorkNodeKind::Outcome {
            vec![(WorkEdgeKind::On, on.id.clone())]
        } else {
            Vec::new()
        };
        let refused = work
            .create(
                NewWorkNode {
                    kind,
                    key: "k".to_owned(),
                    author: who("developer"),
                    body: "x".to_owned(),
                    to: names(&["orchestrator"]),
                },
                &links,
            )
            .await;
        assert!(
            matches!(refused, Err(WorkError::RecipientsNotTaken { kind: k }) if k == kind),
            "{kind:?}: {refused:?}"
        );
    }
}

/// An answer goes to whoever asked unless the writer names others; so does a
/// follow-up to the original question.
#[tokio::test]
async fn an_answer_and_a_follow_up_go_to_the_asker_by_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let on = card(&work, "c", &[]).await;
    let asked = work
        .ask(&on.id, question("q", "orchestrator"), &limits, &[])
        .await
        .expect("ask");
    let answered = work
        .answer(&asked, who("developer"), "yes")
        .await
        .expect("answer");
    assert_eq!(answered.to, names(&["orchestrator"]));
    assert!(answered.sent_at.is_some());

    let other = work
        .ask(&on.id, question("q2", "builder"), &limits, &[])
        .await
        .expect("ask");
    let addressed = work
        .answer_addressed(
            &other,
            who("developer"),
            "no",
            names(&["builder", "orchestrator"]),
        )
        .await
        .expect("answer");
    assert_eq!(addressed.to, names(&["builder", "orchestrator"]));

    let followed = work
        .follow_up(&asked.id, question("q3", "developer"), &limits, &[])
        .await
        .expect("follow-up");
    assert_eq!(followed.to, names(&["orchestrator"]));
}

/// Each literal item/recipient/stage key keeps its first acknowledgment.
/// Distinct stages remain distinct current metadata records.
#[tokio::test]
async fn a_receipt_is_written_once_per_item_recipient_and_stage() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "c", &["orchestrator"]).await;
    let said = comment(&work, &on, "c1", "developer", &["orchestrator"]).await;
    let orch = who("orchestrator");

    let first = work
        .record_receipt(&said.id, &orch, ReceiptStage::Delivered)
        .await
        .expect("delivered");
    assert!(first.written);
    let receipt = first.node.receipt.clone().expect("a receipt record");
    assert_eq!(receipt.to, "orchestrator");
    assert_eq!(receipt.stage, ReceiptStage::Delivered);
    assert!(is_rfc3339_utc(&receipt.at), "{}", receipt.at);
    assert_eq!(first.node.author, orch, "the recipient writes its receipt");

    let again = work
        .record_receipt(&said.id, &orch, ReceiptStage::Delivered)
        .await
        .expect("again");
    assert!(!again.written, "a second write writes nothing");
    assert_eq!(again.node, first.node, "and returns the first");

    let received = work
        .record_receipt(&said.id, &orch, ReceiptStage::Received)
        .await
        .expect("received");
    assert!(received.written);
    assert_ne!(received.node.id, first.node.id);
    work.record_receipt(&on.id, &orch, ReceiptStage::Delivered)
        .await
        .expect("the card's own");

    let all = work
        .receipts_of(&[said.id.clone(), on.id.clone()])
        .await
        .expect("receipts");
    let stages = |id| {
        let mut got: Vec<(String, ReceiptStage)> = all
            .get(id)
            .map(|v| v.iter().map(|r| (r.to.clone(), r.stage)).collect())
            .unwrap_or_default();
        got.sort_by_key(|(_, s)| s.as_str());
        got
    };
    assert_eq!(
        stages(&said.id),
        vec![
            ("orchestrator".to_owned(), ReceiptStage::Delivered),
            ("orchestrator".to_owned(), ReceiptStage::Received),
        ]
    );
    assert_eq!(
        stages(&on.id),
        vec![("orchestrator".to_owned(), ReceiptStage::Delivered)]
    );

    let head = work.head().await.expect("head");
    let mut seen: Vec<ReceiptStage> = head
        .receipts_of(&said.id)
        .expect("head receipts")
        .into_iter()
        .map(|r| r.stage)
        .collect();
    seen.sort_by_key(|s| s.as_str());
    assert_eq!(seen, vec![ReceiptStage::Delivered, ReceiptStage::Received]);
}

/// A receipt is about something a person reads: an outcome or a run takes
/// none.
#[tokio::test]
async fn a_receipt_on_anything_but_an_item_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "c", &[]).await;
    let outcome = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Outcome,
                key: "o".to_owned(),
                author: who("builder"),
                body: "done".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, on.id.clone())],
        )
        .await
        .expect("outcome");
    let refused = work
        .record_receipt(&outcome.id, &who("orchestrator"), ReceiptStage::Delivered)
        .await;
    assert!(
        matches!(
            refused,
            Err(WorkError::IllegalEdge {
                edge: WorkEdgeKind::ReceiptOf,
                ..
            })
        ),
        "{refused:?}"
    );
}

/// A delete takes each item's receipts with it, and the person is never asked
/// to have seen them.
#[tokio::test]
async fn a_card_delete_takes_its_receipts_and_does_not_ask_to_have_seen_them() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card(&work, "c", &["orchestrator"]).await;
    let said = comment(&work, &on, "c1", "developer", &["orchestrator"]).await;
    let orch = who("orchestrator");
    let mut receipts = Vec::new();
    for (item, stage) in [
        (&on.id, ReceiptStage::Delivered),
        (&said.id, ReceiptStage::Delivered),
        (&said.id, ReceiptStage::Received),
    ] {
        receipts.push(
            work.record_receipt(item, &orch, stage)
                .await
                .expect("receipt")
                .node
                .id,
        );
    }

    let shown = std::collections::BTreeSet::from([said.id.clone()]);
    let deleted = work
        .delete_card_seen(&on, &shown)
        .await
        .expect("the thread the person saw is the items, not their receipts");
    for id in &receipts {
        assert!(
            !deleted.nodes.contains(id),
            "{id} is metadata, not a retired graph node"
        );
        assert!(work.node(id).await.is_err());
    }
    let current = work
        .receipts_of(&[on.id.clone(), said.id.clone()])
        .await
        .expect("current receipts");
    assert!(
        current.values().all(Vec::is_empty),
        "deletion removes current metadata atomically"
    );
    let open_edges: Vec<_> = work
        .storage()
        .edges(EdgeQuery::default())
        .try_collect()
        .await
        .expect("edges");
    assert!(open_edges.is_empty(), "{open_edges:?}");
}

/// A receipt written while its card is being deleted either lands first and
/// goes with the card, or finds its item gone. It never stays open on a
/// closed item.
#[tokio::test]
async fn a_receipt_racing_a_delete_never_hangs_on_a_closed_item() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let orch = who("orchestrator");
    for i in 0..40 {
        let on = card(&work, &format!("race-{i}"), &["orchestrator"]).await;
        let said = comment(
            &work,
            &on,
            &format!("race-c-{i}"),
            "developer",
            &["orchestrator"],
        )
        .await;
        let shown = std::collections::BTreeSet::from([said.id.clone()]);
        let (deleted, receipt) = tokio::join!(
            work.delete_card_seen(&on, &shown),
            work.record_receipt(&said.id, &orch, ReceiptStage::Delivered)
        );
        match (&deleted, &receipt) {
            (Ok(_), Ok(_) | Err(_)) | (Err(WorkError::Drift { .. }), Ok(_)) => {}
            other => panic!("iteration {i}: unexpected outcome {other:?}"),
        }
        if let (Ok(_), Ok(r)) = (&deleted, &receipt) {
            assert!(work.node(&r.node.id).await.is_err(), "iteration {i}");
        }
        let edges: Vec<_> = work
            .storage()
            .edges(EdgeQuery::default())
            .try_collect()
            .await
            .expect("edges");
        for edge in edges {
            for end in [&edge.from, &edge.to] {
                assert!(
                    work.storage().get_node(&edge.scope, end).await.is_ok(),
                    "iteration {i}: {} -> {} dangles",
                    edge.from,
                    edge.to
                );
            }
        }
    }
}
