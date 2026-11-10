//! `high_water` moves on every write and on nothing else, and `head` is the
//! whole graph as it stood at one write: what it holds does not change when a
//! later write lands. Real SQLite, through the public surface only.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_storage::StorageError;
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkNodeKind,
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

/// Every card's facts, for a test comparing them with the whole head. No tool reads
/// the board this way: each names its cards or their column.
async fn every_card(
    work: &WorkGraph,
    at: hylla_model::Snapshot,
) -> Result<Vec<hylla_storage::WorkCardFacts>, WorkError> {
    work.card_facts_starting_at("", at).await
}

/// The order those facts make with the board's order rows.
async fn whole_order(
    work: &WorkGraph,
    at: hylla_model::Snapshot,
) -> Result<hylla_work::BoardOrder, WorkError> {
    let facts = every_card(work, at).await?;
    work.board_order_from_facts_at(&facts, at).await
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["todo", "doing"]).expect("declared columns")
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn card(key: &str) -> NewCard {
    NewCard {
        key: key.to_owned(),
        author: who("orch"),
        title: format!("card {key}"),
        column: "todo".to_owned(),
        body: "body".to_owned(),
        to: Vec::new(),
    }
}

#[tokio::test]
async fn selected_card_keeps_reveal_provenance_outside_delivery_candidates() {
    use hylla_work::{Board, BoardChange, ReceiptStage};
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    let declared = hylla_work::board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let mut input = card("revealed-support");
    input.author = who(hylla_work::DEVELOPER);
    input.column = "drafts".into();
    input.to = vec!["reader".into()];
    let item = work.create_card(input, &declared).await.expect("draft");
    Board::new(&work, &settings)
        .place(&item, &who(hylla_work::DEVELOPER), "ready", None)
        .await
        .expect("reveal");
    let outcome = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Outcome,
                key: "reveal-outcome".into(),
                author: who("orch"),
                body: "Full outcome rendering text".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, item.id.clone())],
        )
        .await
        .expect("outcome");
    let pin = work.high_water().await.expect("pin");
    let full = work.head_at(pin).await.expect("full head");
    let thread = work
        .card_thread_head_at(&item.id, pin)
        .await
        .expect("thread");
    assert_eq!(
        thread.node(&outcome.id).expect("outcome").body,
        outcome.body
    );
    let reveal = full
        .sources_into(&item.id, WorkEdgeKind::On)
        .into_iter()
        .find(|id| {
            matches!(
                full.node(id).expect("line").change,
                Some(BoardChange::Moved { revealed: true, .. })
            )
        })
        .expect("reveal id");
    work.record_receipt(&reveal, &who("reader"), ReceiptStage::Received)
        .await
        .expect("received");
    let later = work.high_water().await.expect("later pin");
    let mut control_input = card("no-reveal-control");
    control_input.column = "ready".into();
    control_input.to = vec!["reader".into()];
    let ordinary = work
        .create_card(control_input, &declared)
        .await
        .expect("ordinary control");
    let control = work
        .recipient_items_head_at(
            vec![ordinary.id.clone()],
            work.high_water().await.expect("control pin"),
        )
        .await
        .expect("control head");
    assert!(control.is_delivery_candidate(&ordinary.id));
    assert!(
        control
            .sources_into(&ordinary.id, WorkEdgeKind::On)
            .is_empty()
    );
    for pin in [pin, later] {
        let selected = work
            .recipient_items_head_at(vec![item.id.clone()], pin)
            .await
            .expect("selected head");
        assert!(selected.is_delivery_candidate(&item.id));
        assert!(!selected.is_delivery_candidate(&reveal));
        assert!(
            selected
                .sources_into(&item.id, WorkEdgeKind::On)
                .contains(&reveal)
        );
        let line = selected.node(&reveal).expect("same-pin provenance");
        assert!(matches!(
            line.change,
            Some(BoardChange::Moved { revealed: true, .. })
        ));
        assert_eq!(line.to, vec!["reader".to_owned()]);
        assert_eq!(line.body, full.node(&reveal).expect("full reveal").body);
        assert!(!line.body.is_empty(), "provenance retains rendering text");
    }
}

#[tokio::test]
async fn node_version_at_keeps_identity_and_history_at_each_pin_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let work = open(&dir).await;
    let before_creation = work.high_water().await.unwrap();
    let original = work
        .create_card(card("pinned-identity"), &columns())
        .await
        .unwrap();
    let created_at = work.high_water().await.unwrap();
    let revised = work
        .revise(&original, who("editor"), "Revised body")
        .await
        .unwrap();
    let revised_at = work.high_water().await.unwrap();
    let other = work
        .create_card(card("other-identity"), &columns())
        .await
        .unwrap();
    let other_at = work.high_water().await.unwrap();
    work.delete_card(&revised).await.unwrap();
    let deleted_at = work.high_water().await.unwrap();
    drop(work);

    let work = open(&dir).await;
    for (pin, expected, start, end) in [
        (created_at, &original, created_at, Some(revised_at)),
        (revised_at, &revised, revised_at, Some(deleted_at)),
        (other_at, &revised, revised_at, Some(deleted_at)),
    ] {
        let version = work.node_version_at(&original.id, pin).await.unwrap();
        assert_eq!(&version.node, expected, "identity and payload at {pin:?}");
        assert_eq!(version.window.version_start, start);
        assert_eq!(version.window.version_end, end);
    }
    let other_version = work.node_version_at(&other.id, deleted_at).await.unwrap();
    assert_eq!(other_version.node, other);
    assert_eq!(other_version.window.version_start, other_at);
    assert_eq!(other_version.window.version_end, None);
    let never = work.id_for(WorkNodeKind::Card, "never-pinned").unwrap();
    for (id, pin) in [
        (&original.id, before_creation),
        (&original.id, deleted_at),
        (&never, created_at),
    ] {
        let result = work.node_version_at(id, pin).await;
        assert!(
            matches!(&result, Err(WorkError::Storage(StorageError::NodeNotFound { id: actual, .. })) if actual == id),
            "missing identity must fail at {pin:?}: {result:?}"
        );
    }
}

/// The earliest card first version the whole-history read holds, ties by id.
async fn earliest_of_all(work: &WorkGraph) -> hylla_work::WorkNodeVersion {
    work.first_versions(WorkNodeKind::Card)
        .await
        .unwrap()
        .into_values()
        .min_by(|a, b| {
            (a.window.version_start, a.node.id.as_str())
                .cmp(&(b.window.version_start, b.node.id.as_str()))
        })
        .expect("a card was made")
}

/// The board sync names its store by the first card ever made, and every reader
/// reloads the whole board when that name moves. The one-row read must name what
/// the whole-history read names, and keep naming it once that card is edited
/// and deleted. Keys sort against creation order, so an id order would differ.
#[tokio::test]
async fn first_card_at_is_the_earliest_first_version_even_once_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let work = open(&dir).await;
    let empty = work.high_water().await.unwrap();
    assert!(work.first_card_at(empty).await.unwrap().is_none());

    let oldest = work
        .create_card(card("zz-made-first"), &columns())
        .await
        .unwrap();
    let oldest_at = work.high_water().await.unwrap();
    work.create_card(card("aa-made-second"), &columns())
        .await
        .unwrap();
    let revised = work
        .revise(&oldest, who("editor"), "Revised body")
        .await
        .unwrap();
    let live = work.high_water().await.unwrap();
    let read = work.first_card_at(live).await.unwrap().expect("first card");
    assert_eq!(
        read,
        earliest_of_all(&work).await,
        "matches the history read"
    );
    assert_eq!(
        read.node.uuid, oldest.uuid,
        "the oldest card's first version"
    );
    assert_eq!(read.window.version_start, oldest_at);

    work.delete_card(&revised).await.unwrap();
    let deleted = work.high_water().await.unwrap();
    let read = work
        .first_card_at(deleted)
        .await
        .unwrap()
        .expect("first card");
    assert_eq!(read, earliest_of_all(&work).await, "matches after delete");
    assert_eq!(read.node.uuid, oldest.uuid, "deleting it does not move it");
    assert_eq!(read.window.version_start, oldest_at);
}

/// The board sync's change check reads `cards_touched_at` for every card, and the
/// card it sends carries `card_touched` from its thread: if the two ever differ, a
/// reader's digest misses or a change never travels. Files on the card, on an
/// entry and on an answer each move it; a receipt on an entry or an answer moves
/// neither, because reading never touches a card; a deleted card leaves it.
#[tokio::test]
async fn cards_touched_matches_each_cards_thread_at_every_pin() {
    use hylla_work::{AttachPolicy, AttachmentFile, ReceiptStage};

    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let shot = outside.path().join("shot.png");
    std::fs::write(&shot, b"\x89PNG\r\n\x1a\ntouched-payload").unwrap();
    let file = || {
        AttachmentFile::probe(
            &shot,
            None,
            &AttachPolicy::new(std::num::NonZeroU64::new(1024 * 1024).unwrap()),
        )
        .unwrap()
    };
    let work = open(&dir).await;
    let mut pins = Vec::new();
    let commented = work
        .create_card(card("touched-comment"), &columns())
        .await
        .unwrap();
    let asked = work
        .create_card(card("touched-question"), &columns())
        .await
        .unwrap();
    let plain = work
        .create_card(card("touched-plain"), &columns())
        .await
        .unwrap();
    let gone = work
        .create_card(card("touched-gone"), &columns())
        .await
        .unwrap();
    pins.push(work.high_water().await.unwrap());
    let comment = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "touched-comment-1".into(),
                author: who("writer"),
                body: "a comment".into(),
                to: vec!["reader".into()],
            },
            &[(WorkEdgeKind::On, commented.id.clone())],
        )
        .await
        .unwrap();
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "touched-question-1".into(),
                author: who("writer"),
                body: "a question".into(),
                to: vec!["reader".into()],
            },
            &[(WorkEdgeKind::On, asked.id.clone())],
        )
        .await
        .unwrap();
    pins.push(work.high_water().await.unwrap());
    let answer = work
        .answer(&question, who("reader"), "an answer")
        .await
        .unwrap();
    pins.push(work.high_water().await.unwrap());
    // Each receipt and file lands after the thread's last entry, so only it could
    // move the seq. The receipts land before any file, so at their pins no card
    // may be moved past its thread.
    let mut receipt_pins = Vec::new();
    work.record_receipt(&comment.id, &who("reader"), ReceiptStage::Received)
        .await
        .unwrap();
    receipt_pins.push(work.high_water().await.unwrap());
    work.record_receipt(&answer.id, &who("writer"), ReceiptStage::Delivered)
        .await
        .unwrap();
    receipt_pins.push(work.high_water().await.unwrap());
    pins.extend(receipt_pins.iter().copied());
    work.attach(&comment.id, who("writer"), file())
        .await
        .unwrap();
    pins.push(work.high_water().await.unwrap());
    work.attach(&answer.id, who("reader"), file())
        .await
        .unwrap();
    pins.push(work.high_water().await.unwrap());
    work.attach(&plain.id, who("writer"), file()).await.unwrap();
    pins.push(work.high_water().await.unwrap());
    work.revise(&plain, who("editor"), "edited").await.unwrap();
    let archived = work
        .archive_card(&work.node(&asked.id).await.unwrap(), who("orch"))
        .await
        .unwrap();
    assert!(archived.archived);
    work.delete_card(&gone).await.unwrap();
    pins.push(work.high_water().await.unwrap());

    let mut moved_by_file = 0;
    for pin in pins {
        let facts = every_card(&work, pin).await.unwrap();
        let touched = work.cards_touched_at(&facts, pin).await.unwrap();
        let head = work.head_at(pin).await.unwrap();
        let mut cards = head.ids_of(WorkNodeKind::Card);
        cards.sort();
        assert_eq!(
            touched.keys().cloned().collect::<Vec<_>>(),
            cards,
            "every card at {pin:?} and no other"
        );
        for id in cards {
            let expected = head.card_touched(&id).unwrap();
            assert_eq!(touched[&id], expected, "{id} at {pin:?}");
            let thread = head.thread_latest(&id).unwrap();
            if receipt_pins.contains(&pin) {
                assert_eq!(expected, thread, "a receipt touched {id} at {pin:?}");
            }
            if expected > thread {
                moved_by_file += 1;
            }
        }
        if pin != work.high_water().await.unwrap() {
            assert!(matches!(
                head.receipts_of(&comment.id),
                Err(hylla_work::WorkError::CurrentMetadataUnavailable { .. })
            ));
        } else {
            assert!(!head.receipts_of(&comment.id).unwrap().is_empty());
        }
    }
    // Positive control: the files really did move seqs past the facts' own.
    assert!(moved_by_file >= 4, "{moved_by_file}");
}

/// A card's touched seq is the newest of its thread and its files. A file
/// hung before a later comment must not pull the seq back to the file's, or
/// the comment never travels to a reader whose copy is past the file.
#[tokio::test]
async fn cards_touched_keeps_a_later_comment_over_an_older_file() {
    use hylla_work::{AttachPolicy, AttachmentFile};

    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let shot = outside.path().join("shot.png");
    std::fs::write(&shot, b"\x89PNG\r\n\x1a\nolder-file").unwrap();
    let work = open(&dir).await;
    let card = work
        .create_card(card("file-then-comment"), &columns())
        .await
        .unwrap();
    work.attach(
        &card.id,
        who("writer"),
        AttachmentFile::probe(
            &shot,
            None,
            &AttachPolicy::new(std::num::NonZeroU64::new(1024 * 1024).unwrap()),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    let filed = work.high_water().await.unwrap();
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "after-the-file".into(),
            author: who("writer"),
            body: "said after the file".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, card.id.clone())],
    )
    .await
    .unwrap();
    let said = work.high_water().await.unwrap();
    assert!(said > filed, "the comment is the later write");

    let facts = every_card(&work, said).await.unwrap();
    let touched = work.cards_touched_at(&facts, said).await.unwrap();
    let head = work.head_at(said).await.unwrap();
    let expected = head.card_touched(&card.id).unwrap();
    assert_eq!(
        expected, said,
        "the whole head says the comment touched it last"
    );
    assert_eq!(touched[&card.id], expected, "the file pulled the seq back");

    // Control: at the file's own pin the file is what touched the card, so the
    // file is really counted and the check above compared two live sources.
    let facts = every_card(&work, filed).await.unwrap();
    let touched = work.cards_touched_at(&facts, filed).await.unwrap();
    assert_eq!(touched[&card.id], filed, "the file touched the card");
}

#[tokio::test]
async fn cards_thread_head_holds_each_named_thread_and_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let work = open(&dir).await;
    let mut cards = Vec::new();
    for key in ["batched-a", "batched-b", "batched-other"] {
        let made = work.create_card(card(key), &columns()).await.unwrap();
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: format!("{key}-comment"),
                author: who("writer"),
                body: "thread text".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, made.id.clone())],
        )
        .await
        .unwrap();
        cards.push(made.id);
    }
    let at = work.high_water().await.unwrap();
    let batched = work.cards_thread_head_at(&cards[..2], at).await.unwrap();
    for id in &cards[..2] {
        let alone = work.card_thread_head_at(id, at).await.unwrap();
        assert_eq!(
            batched.sources_into(id, WorkEdgeKind::On),
            alone.sources_into(id, WorkEdgeKind::On)
        );
        assert_eq!(
            batched.card_touched(id).unwrap(),
            alone.card_touched(id).unwrap()
        );
    }
    assert!(
        batched.sources_into(&cards[2], WorkEdgeKind::On).is_empty(),
        "an unnamed card's discussion is never read"
    );
}

#[tokio::test]
async fn automatic_question_words_follow_only_the_open_question_at_the_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let work = open(&dir).await;
    let original = work
        .create_card(card("question-words"), &columns())
        .await
        .unwrap();
    let limits = hylla_work::WorkLimits::resolve(&cascade()).unwrap();
    let question = work
        .ask_about_card(&original, who("orch"), &limits, None)
        .await
        .unwrap();
    let settings = hylla_settings::SettingsDb::open_in_memory().await.unwrap();
    let edited = hylla_work::Board::new(&work, &settings)
        .edit(
            &original,
            &who("orch"),
            Some("Changed choice".into()),
            Some(String::new()),
            &limits,
        )
        .await
        .unwrap();
    let open = work.head().await.unwrap();
    let mut retained = open.clone();
    retained
        .prepare_card_question_words(
            &hylla_work::Sight::person(),
            std::slice::from_ref(&edited.id),
        )
        .await
        .unwrap();
    assert_eq!(
        open.card_question_words(&hylla_work::Sight::person(), &question, &edited.id)
            .await
            .unwrap(),
        (Some("Changed choice".into()), "Changed choice".into())
    );
    work.answer(&question, who("orch"), "yes").await.unwrap();
    let after_answer = hylla_work::Board::new(&work, &settings)
        .edit(
            &edited,
            &who("orch"),
            Some("A later choice".into()),
            Some("Later body".into()),
            &limits,
        )
        .await
        .unwrap();
    let answered = work.head().await.unwrap();
    assert_eq!(answered.node(&after_answer.id).unwrap().body, "Later body");
    let targeted = work
        .card_thread_head_at(&edited.id, answered.at())
        .await
        .unwrap();
    retained.refresh(&work, answered.at()).await.unwrap();
    let mut prepared = answered.clone();
    prepared
        .prepare_card_question_words(
            &hylla_work::Sight::person(),
            std::slice::from_ref(&edited.id),
        )
        .await
        .unwrap();
    for view in [&answered, &targeted, &retained, &prepared] {
        assert_eq!(
            view.card_question_words(&hylla_work::Sight::person(), &question, &edited.id)
                .await
                .unwrap(),
            (Some("Changed choice".into()), "Changed choice".into())
        );
    }
    assert_eq!(
        open.card_question_words(&hylla_work::Sight::person(), &question, &edited.id)
            .await
            .unwrap(),
        (Some("Changed choice".into()), "Changed choice".into())
    );
}

#[tokio::test]
async fn malformed_answer_does_not_poison_an_unrelated_card_read() {
    use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};

    let dir = tempfile::tempdir().unwrap();
    let work = open(&dir).await;
    let good = work
        .create_card(card("unrelated-good"), &columns())
        .await
        .unwrap();
    let bad = work
        .create_card(card("malformed-answer"), &columns())
        .await
        .unwrap();
    let limits = hylla_work::WorkLimits::resolve(&cascade()).unwrap();
    let question = work
        .ask_about_card(&bad, who("orch"), &limits, None)
        .await
        .unwrap();
    let answer = work.answer(&question, who("orch"), "yes").await.unwrap();
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
    let mut row = work.storage().get_node(&scope, &answer.id).await.unwrap();
    let at = Snapshot::new(work.high_water().await.unwrap().value() + Snapshot::SCALE);
    row.core.content = Some("not valid work payload".into());
    row.version = SnapshotWindow::open(at);
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![row],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .unwrap();

    let head = work
        .head_at(at)
        .await
        .expect("unrelated readers can obtain a head");
    assert_eq!(head.node(&good.id).unwrap().body, "body");
    let targeted = work
        .card_thread_head_at(&good.id, at)
        .await
        .expect("unrelated card loads");
    assert_eq!(targeted.node(&good.id).unwrap().body, "body");
    assert!(matches!(
        head.node(&answer.id),
        Err(WorkError::Corrupt { .. })
    ));
    let mut prepared = head.clone();
    prepared
        .prepare_card_question_words(
            &hylla_work::Sight::person(),
            &[good.id.clone(), bad.id.clone()],
        )
        .await
        .unwrap();
    assert_eq!(prepared.node(&good.id).unwrap().body, "body");
    assert!(matches!(
        prepared
            .card_question_words(&hylla_work::Sight::person(), &question, &bad.id)
            .await,
        Err(WorkError::QuestionRead { .. })
    ));
}

#[tokio::test]
async fn automatic_question_uses_the_earliest_of_two_answer_rows() {
    let dir = tempfile::tempdir().unwrap();
    let work = open(&dir).await;
    let original = work
        .create_card(card("two-answers"), &columns())
        .await
        .unwrap();
    let limits = hylla_work::WorkLimits::resolve(&cascade()).unwrap();
    let question = work
        .ask_about_card(&original, who("orch"), &limits, None)
        .await
        .unwrap();
    work.answer(&question, who("orch"), "first").await.unwrap();
    let settings = hylla_settings::SettingsDb::open_in_memory().await.unwrap();
    hylla_work::Board::new(&work, &settings)
        .edit(
            &original,
            &who("orch"),
            Some("Later card".into()),
            Some("Later body".into()),
            &limits,
        )
        .await
        .unwrap();
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Answer,
            key: "earlier-row-later-edge".into(),
            author: who("orch"),
            body: "second".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::Answers, question.id.clone())],
    )
    .await
    .unwrap();
    let head = work.head().await.unwrap();
    assert_eq!(
        head.card_question_words(&hylla_work::Sight::person(), &question, &original.id)
            .await
            .unwrap(),
        (original.title.clone(), original.body.clone())
    );
}

#[tokio::test]
async fn automatic_question_keeps_card_words_before_the_answer_write() {
    use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};
    let dir = tempfile::tempdir().unwrap();
    let work = open(&dir).await;
    let original = work
        .create_card(card("atomic-answer-edit"), &columns())
        .await
        .unwrap();
    let limits = hylla_work::WorkLimits::resolve(&cascade()).unwrap();
    let question = work
        .ask_about_card(&original, who("orch"), &limits, None)
        .await
        .unwrap();
    let answer = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Answer,
                key: "atomic-answer".into(),
                author: who("orch"),
                body: "yes".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::Answers, question.id.clone())],
        )
        .await
        .unwrap();
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
    let mut answer_row = work.storage().get_node(&scope, &answer.id).await.unwrap();
    let mut card_row = work.storage().get_node(&scope, &original.id).await.unwrap();
    let mut payload: serde_json::Value =
        serde_json::from_str(card_row.core.content.as_deref().unwrap()).unwrap();
    payload["body"] = serde_json::json!("Outcome words");
    card_row.core.content = Some(serde_json::to_string(&payload).unwrap());
    let at = Snapshot::new(work.high_water().await.unwrap().value() + Snapshot::SCALE);
    answer_row.version = SnapshotWindow::open(at);
    card_row.version = SnapshotWindow::open(at);
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![answer_row, card_row],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .unwrap();
    let mut head = work.head_at(at).await.unwrap();
    assert_eq!(head.node(&original.id).unwrap().body, "Outcome words");
    assert_eq!(
        head.card_question_words(&hylla_work::Sight::person(), &question, &original.id)
            .await
            .unwrap(),
        (original.title.clone(), original.body.clone())
    );
    head.prepare_card_question_words(
        &hylla_work::Sight::person(),
        std::slice::from_ref(&original.id),
    )
    .await
    .unwrap();
    assert_eq!(
        head.card_question_words(&hylla_work::Sight::person(), &question, &original.id)
            .await
            .unwrap(),
        (original.title.clone(), original.body.clone())
    );
}

#[tokio::test]
async fn automatic_question_requires_ownership_and_one_cause() {
    let dir = tempfile::tempdir().unwrap();
    let work = open(&dir).await;
    let a = work.create_card(card("cause-a"), &columns()).await.unwrap();
    let b = work.create_card(card("cause-b"), &columns()).await.unwrap();
    for (key, edges) in [
        ("missing-on", vec![(WorkEdgeKind::CausedBy, a.id.clone())]),
        (
            "two-causes",
            vec![
                (WorkEdgeKind::On, a.id.clone()),
                (WorkEdgeKind::CausedBy, a.id.clone()),
                (WorkEdgeKind::CausedBy, b.id.clone()),
            ],
        ),
    ] {
        let question = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Question,
                    key: key.into(),
                    author: who("orch"),
                    body: "Independent words".into(),
                    to: Vec::new(),
                },
                &edges,
            )
            .await
            .unwrap();
        let head = work.head().await.unwrap();
        assert!(
            matches!(
                head.card_question_words(&hylla_work::Sight::person(), &question, &a.id)
                    .await,
                Err(WorkError::Corrupt { .. })
            ),
            "{key}"
        );
        assert_eq!(head.node(&b.id).unwrap().body, "body");
    }
}

#[tokio::test]
async fn recipient_cached_head_reuses_only_unchanged_decoded_rows() {
    use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let mut input = card("cached-version");
    input.to = vec!["reader".into()];
    let item = work.create_card(input, &columns()).await.expect("card");
    let pin = work.high_water().await.expect("pin");
    let (first, _, _) = work
        .recipient_head_cached_at(&["reader".into()], pin, None)
        .await
        .expect("first");
    assert_eq!(first.node(&item.id).expect("decoded").body, "body");
    let before = first.decode_count();
    let (same, _, _) = work
        .recipient_head_cached_at(&["reader".into()], pin, Some(&first))
        .await
        .expect("same");
    assert_eq!(
        same.decode_count(),
        before,
        "identical rows reuse the decoded value"
    );
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let mut row = work
        .storage()
        .get_node(&scope, &item.id)
        .await
        .expect("row");
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().expect("content")).expect("json");
    payload["body"] = serde_json::json!("revised body");
    row.core.content = Some(payload.to_string());
    row.version =
        SnapshotWindow::open(Snapshot::committed(pin.value() / Snapshot::SCALE + 1).expect("next"));
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![row],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("revision");
    let (changed, _, _) = work
        .recipient_head_cached_at(
            &["reader".into()],
            work.high_water().await.expect("new pin"),
            Some(&same),
        )
        .await
        .expect("changed");
    assert_eq!(
        changed.node(&item.id).expect("new decoded row").body,
        "revised body"
    );
    assert_eq!(first.node(&item.id).expect("old decoded row").body, "body");
}

#[tokio::test]
async fn recipient_head_does_not_hydrate_receipts_for_filtered_candidates() {
    use hylla_work::ReceiptStage;
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let mut pending = card("still-pending");
    pending.to = vec!["reader".into()];
    let pending = work
        .create_card(pending, &columns())
        .await
        .expect("pending");
    let mut received = card("already-received");
    received.to = vec!["reader".into()];
    let received = work
        .create_card(received, &columns())
        .await
        .expect("received");
    let receipt = work
        .record_receipt(&received.id, &who("reader"), ReceiptStage::Received)
        .await
        .expect("receipt");
    let pin = work.high_water().await.expect("pin");
    let ids = work
        .recipient_ids_at(&["reader".into()], pin)
        .await
        .expect("ids");
    assert_eq!(ids, vec![pending.id.clone()]);
    let ordinary = work
        .recipient_items_head_at(ids, pin)
        .await
        .expect("ordinary");
    let (reused, _, _) = work
        .recipient_head_timed_at(&["reader".into()], pin)
        .await
        .expect("reused");
    assert_eq!(
        reused.ids_of(WorkNodeKind::Card),
        ordinary.ids_of(WorkNodeKind::Card)
    );
    assert_eq!(
        reused.ids_of(WorkNodeKind::Receipt),
        ordinary.ids_of(WorkNodeKind::Receipt)
    );
    assert!(reused.ids_of(WorkNodeKind::Receipt).is_empty());
    assert!(reused.node(&receipt.node.id).is_err());
    assert!(reused.node(&received.id).is_err());
    assert!(reused.is_delivery_candidate(&pending.id));
}

#[tokio::test]
async fn recipient_head_reuses_receipts_with_same_pin_parity() {
    use hylla_work::ReceiptStage;
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let parent = work
        .create_card(card("reuse-parent"), &columns())
        .await
        .expect("card");
    let item = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "reuse-comment".into(),
                author: who("writer"),
                body: "visible body".into(),
                to: vec!["reader".into()],
            },
            &[(WorkEdgeKind::On, parent.id.clone())],
        )
        .await
        .expect("comment");
    work.record_receipt(&item.id, &who("reader"), ReceiptStage::Delivered)
        .await
        .expect("delivered");
    work.record_receipt(&item.id, &who("other"), ReceiptStage::Received)
        .await
        .expect("foreign receipt");
    let pin = work.high_water().await.expect("pin");
    let ids = work
        .recipient_ids_at(&["reader".into()], pin)
        .await
        .expect("ids");
    assert_eq!(ids, vec![item.id.clone()]);
    let ordinary = work
        .recipient_items_head_at(ids, pin)
        .await
        .expect("ordinary hydration");
    let before = work.reader_payload_row_count().expect("counter");
    let (reused, _, _) = work
        .recipient_head_timed_at(&["reader".into()], pin)
        .await
        .expect("reused hydration");
    assert_eq!(
        work.reader_payload_row_count().expect("counter") - before,
        2,
        "only the comment and parent are graph payload rows"
    );
    for kind in [
        WorkNodeKind::Card,
        WorkNodeKind::Comment,
        WorkNodeKind::Receipt,
    ] {
        let mut expected = ordinary.ids_of(kind);
        let mut actual = reused.ids_of(kind);
        expected.sort();
        actual.sort();
        assert_eq!(actual, expected);
        for id in expected {
            assert_eq!(
                reused.node(&id).expect("reused node"),
                ordinary.node(&id).expect("ordinary node")
            );
            assert_eq!(
                reused.is_delivery_candidate(&id),
                ordinary.is_delivery_candidate(&id)
            );
        }
    }
    assert_eq!(reused.rows_read(), ordinary.rows_read());
    let scoped = reused
        .receipts_of(&item.id)
        .expect("reader-scoped receipts");
    assert_eq!(scoped.len(), 1);
    assert_eq!(scoped[0].to, "reader");
    assert_eq!(scoped[0].stage, ReceiptStage::Delivered);
    let full = work
        .receipts_of(std::slice::from_ref(&item.id))
        .await
        .expect("explicit full receipt read");
    assert_eq!(full[&item.id].len(), 2);
    assert!(
        full[&item.id]
            .iter()
            .any(|receipt| receipt.to == "other" && receipt.stage == ReceiptStage::Received)
    );
    work.record_receipt(&item.id, &who("reader"), ReceiptStage::Received)
        .await
        .expect("later received");
    assert_eq!(work.high_water().await.expect("unchanged graph pin"), pin);
    assert!(
        work.recipient_ids_at(
            &["reader".into()],
            work.high_water().await.expect("current pin")
        )
        .await
        .expect("received filter")
        .is_empty()
    );
}

#[tokio::test]
async fn recipient_ids_keep_alias_pins_self_exclusion_and_receipt_stages() {
    use hylla_work::ReceiptStage;

    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let mut items = Vec::new();
    for (key, author) in [
        ("own", "reader"),
        ("pending", "orch"),
        ("delivered", "orch"),
        ("received", "orch"),
    ] {
        let mut input = card(key);
        input.author = who(author);
        input.to = vec!["old-reader".into()];
        items.push(work.create_card(input, &columns()).await.expect("card"));
    }
    let before = work.high_water().await.expect("before receipts");
    let aliases = vec!["reader".into(), "old-reader".into()];
    let mut old = work
        .recipient_ids_at(&aliases, before)
        .await
        .expect("before acknowledgments");
    let mut expected = items[1..]
        .iter()
        .map(|item| item.id.clone())
        .collect::<Vec<_>>();
    old.sort();
    expected.sort();
    assert_eq!(old, expected);
    work.record_receipt(&items[1].id, &who("foreign"), ReceiptStage::Received)
        .await
        .expect("foreign receipt");
    work.record_receipt(&items[1].id, &who("old-reader"), ReceiptStage::Pushed)
        .await
        .expect("pushed receipt");
    work.record_receipt(&items[2].id, &who("old-reader"), ReceiptStage::Delivered)
        .await
        .expect("delivered receipt");
    work.record_receipt(&items[3].id, &who("old-reader"), ReceiptStage::Received)
        .await
        .expect("received receipt");
    let after = work.high_water().await.expect("after receipts");
    assert_eq!(
        before, after,
        "acknowledgments do not advance the graph pin"
    );
    assert_eq!(
        work.recipient_ids_at(&aliases, before)
            .await
            .expect("current metadata at unchanged pin"),
        work.recipient_ids_at(&aliases, after)
            .await
            .expect("same pin")
    );
    let mut current = work
        .recipient_ids_at(&aliases, after)
        .await
        .expect("current pin");
    let mut expected = vec![items[1].id.clone(), items[2].id.clone()];
    current.sort();
    expected.sort();
    assert_eq!(current, expected);
    assert!(
        work.recipient_ids_at(&["nobody".into()], after)
            .await
            .expect("other recipient")
            .is_empty()
    );
}

#[tokio::test]
async fn malformed_json_reaches_work_decoding_with_ready_and_incomplete_projections() {
    use futures::TryStreamExt;
    use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};
    use hylla_work::ReceiptStage;

    for ready in [false, true] {
        for receipt_source in [false, true] {
            if receipt_source {
                assert_legacy_receipt_refused(
                    "malformed-json",
                    "reader",
                    |row| {
                        row.core.content = Some("not a payload".into());
                    },
                    ready,
                )
                .await;
                continue;
            }
            let dir = tempfile::tempdir().expect("tempdir");
            let work = open(&dir).await;
            let mut input = card("malformed-json");
            input.to = vec!["reader".into()];
            let item = work.create_card(input, &columns()).await.expect("card");
            let receipt = work
                .record_receipt(&item.id, &who("reader"), ReceiptStage::Delivered)
                .await
                .expect("receipt");
            assert!(
                work.refresh_addressed_projection()
                    .await
                    .expect("addressed ready")
            );
            assert!(
                work.refresh_receipt_projection()
                    .await
                    .expect("receipt ready")
            );
            let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
            let id = if receipt_source {
                receipt.node.id
            } else {
                item.id.clone()
            };
            let mut row = work.storage().get_node(&scope, &id).await.expect("row");
            let pin = Snapshot::committed(
                work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1,
            )
            .expect("pin");
            row.version = SnapshotWindow::open(pin);
            row.core.content = Some("not a payload".into());
            work.storage()
                .apply(ChangeSet {
                    scope: scope.clone(),
                    nodes: vec![row],
                    edges: vec![],
                    evict_file_paths: vec![],
                })
                .await
                .expect("malformed content");
            if ready {
                let state = work
                    .storage()
                    .work_addressed_projection_state(&scope)
                    .await
                    .expect("state");
                assert!(
                    work.storage()
                        .publish_work_addressed_routes(&scope, state.generation, &[])
                        .await
                        .expect("force addressed ready")
                );
                let state = work
                    .storage()
                    .work_receipt_projection_state(&scope)
                    .await
                    .expect("state");
                assert!(
                    work.storage()
                        .publish_work_receipt_routes(&scope, state.generation, &[])
                        .await
                        .expect("force receipt ready")
                );
            }
            if !receipt_source {
                let ids: Vec<_> = work
                    .storage()
                    .work_addressed_ids(scope.clone(), pin, vec!["reader".into()])
                    .try_collect()
                    .await
                    .expect("addressed SQL preserves malformed row");
                assert!(ids.contains(&id));
                let rows: Vec<_> = work
                    .storage()
                    .work_validation_nodes_at(&scope, std::slice::from_ref(&id), pin)
                    .try_collect()
                    .await
                    .expect("validation SQL preserves malformed content");
                assert_eq!(rows[0].core.content.as_deref(), Some("not a payload"));
                assert!(
                    matches!(every_card(&work, pin).await, Err(WorkError::Corrupt { id: actual, .. }) if actual == id)
                );
                assert!(
                    matches!(whole_order(&work, pin).await, Err(WorkError::Corrupt { id: actual, .. }) if actual == id)
                );
            } else if ready {
                let state = work
                    .storage()
                    .work_addressed_projection_state(&scope)
                    .await
                    .expect("state");
                let card_row = work
                    .storage()
                    .get_node(&scope, &item.id)
                    .await
                    .expect("card row");
                assert!(
                    work.storage()
                        .publish_work_addressed_routes(
                            &scope,
                            state.generation,
                            &[hylla_storage::WorkAddressedRoute {
                                node_id: item.id.clone(),
                                version_start: card_row.version.version_start,
                                validation_content: card_row.core.content.expect("content"),
                                recipients: vec!["reader".into()]
                            }]
                        )
                        .await
                        .expect("card routing control")
                );
            }
            let result = work.recipient_ids_at(&["reader".into()], pin).await;
            assert!(
                matches!(&result, Err(WorkError::Corrupt { id: actual, .. }) if *actual == id),
                "ready={ready} receipt={receipt_source}: {result:?}"
            );
        }
    }
}

#[tokio::test]
async fn malformed_removal_history_names_the_corrupt_row() {
    use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};

    for ready in [false, true] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let card = work
            .create_card(card("removal-history"), &columns())
            .await
            .expect("card");
        let item = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "removal-row".into(),
                    author: who("developer"),
                    body: "history".into(),
                    to: vec![],
                },
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .expect("history row");
        assert!(
            work.recipient_removals_at(&card.id, work.high_water().await.expect("pin"))
                .await
                .expect("valid history")
                .is_empty()
        );
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
        let mut row = work
            .storage()
            .get_node(&scope, &item.id)
            .await
            .expect("row");
        let pin = Snapshot::committed(
            work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1,
        )
        .expect("pin");
        row.core.content = Some("not a payload".into());
        row.version = SnapshotWindow::open(pin);
        work.storage()
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![row],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("malformed history");
        if ready {
            let state = work
                .storage()
                .work_addressed_projection_state(&scope)
                .await
                .expect("state");
            assert!(
                work.storage()
                    .publish_work_addressed_routes(&scope, state.generation, &[])
                    .await
                    .expect("ready")
            );
        }
        let result = work.recipient_removals_at(&card.id, pin).await;
        assert!(
            matches!(&result, Err(WorkError::Corrupt { id, .. }) if *id == item.id),
            "ready={ready}: {result:?}"
        );
    }
}

#[tokio::test]
async fn malformed_pending_request_remains_visible_for_work_decoding() {
    use futures::TryStreamExt;
    use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};

    for ready in [false, true] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let item = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Question,
                    key: "malformed-request".into(),
                    author: who("developer"),
                    body: "question".into(),
                    to: vec!["reader".into()],
                },
                &[],
            )
            .await
            .expect("question");
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
        let mut row = work
            .storage()
            .get_node(&scope, &item.id)
            .await
            .expect("row");
        let pin = Snapshot::committed(
            work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1,
        )
        .expect("pin");
        row.core.content = Some("not a payload".into());
        row.version = SnapshotWindow::open(pin);
        work.storage()
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![row],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("malformed question");
        if ready {
            let state = work
                .storage()
                .work_addressed_projection_state(&scope)
                .await
                .expect("state");
            assert!(
                work.storage()
                    .publish_work_addressed_routes(&scope, state.generation, &[])
                    .await
                    .expect("ready")
            );
        }
        let ids: Vec<_> = work
            .storage()
            .work_pending_request_ids(scope, pin)
            .try_collect()
            .await
            .expect("pending SQL");
        assert_eq!(ids, vec![item.id.clone()]);
        assert!(
            matches!(work.head_at(pin).await.expect("head").node(&item.id), Err(WorkError::Corrupt { id, .. }) if id == item.id)
        );
        assert!(
            matches!(work.recipient_ids_at(&["reader".into()], pin).await, Err(WorkError::Corrupt { id, .. }) if id == item.id)
        );
    }
}

#[tokio::test]
async fn addressed_projection_invalidates_raw_edits_and_caches_corruption() {
    use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let mut input = card("addressed-corruption");
    input.to = vec!["reader".into()];
    let item = work.create_card(input, &columns()).await.expect("card");
    assert!(work.refresh_addressed_projection().await.expect("ready"));
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let mut row = work
        .storage()
        .get_node(&scope, &item.id)
        .await
        .expect("row");
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().expect("content")).expect("json");
    let valid_content = row.core.content.clone();
    payload["to"] = serde_json::json!("invalid");
    row.core.content = Some(payload.to_string());
    row.version = SnapshotWindow::open(
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("pin"),
    );
    work.storage()
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: vec![row],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("raw edit");
    assert!(
        !work
            .storage()
            .work_addressed_projection_state(&scope)
            .await
            .expect("invalidated")
            .ready
    );
    assert!(
        matches!(work.refresh_addressed_projection().await,Err(WorkError::Corrupt { id,.. }) if id==item.id)
    );
    let before = work.reader_payload_row_count().expect("counter");
    assert!(matches!(
        work.refresh_addressed_projection().await,
        Err(WorkError::Corrupt { .. })
    ));
    assert_eq!(work.reader_payload_row_count().expect("counter"), before);
    assert!(
        matches!(work.receipt_projection_status().await,Err(WorkError::Corrupt { id,.. }) if id==item.id)
    );
    let mut repaired = work
        .storage()
        .get_node(&scope, &item.id)
        .await
        .expect("row");
    repaired.core.content = valid_content;
    repaired.version = SnapshotWindow::open(
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("repair pin"),
    );
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![repaired],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("repair current version");
    let before = work.reader_payload_row_count().expect("counter");
    assert!(
        matches!(
            work.refresh_addressed_projection().await,
            Err(WorkError::Corrupt { id, .. }) if id == item.id
        ),
        "a valid current item must not hide its corrupt historical version"
    );
    assert!(work.reader_payload_row_count().expect("counter") > before);
}

#[tokio::test]
async fn addressed_projection_keeps_new_comments_ready_without_body_scans() {
    use hylla_model::{ArtifactRef, Scope};
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let parent = work
        .create_card(card("addressed-live"), &columns())
        .await
        .expect("card");
    assert!(work.refresh_addressed_projection().await.expect("backfill"));
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let mut expected = Vec::new();
    for index in 0..4 {
        let item = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: format!("addressed-live-{index}"),
                    author: who("writer"),
                    body: "large body ".repeat(9600),
                    to: vec!["reader".into()],
                },
                &[(WorkEdgeKind::On, parent.id.clone())],
            )
            .await
            .expect("comment");
        expected.push(item.id);
        assert!(
            work.storage()
                .work_addressed_projection_state(&scope)
                .await
                .expect("state")
                .ready
        );
        let before = work.reader_payload_row_count().expect("counter");
        let mut actual = work
            .recipient_ids_at(&["reader".into()], work.high_water().await.expect("pin"))
            .await
            .expect("routing");
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected);
        assert_eq!(
            work.reader_payload_row_count().expect("counter"),
            before,
            "ready routing maps no full item bodies"
        );
    }
}

#[tokio::test]
async fn ordinary_card_moves_preserve_receipt_projection_without_refresh_scans() {
    use hylla_model::{ArtifactRef, Scope};
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let mut item = work
        .create_card(card("projection-moves"), &columns())
        .await
        .expect("card");
    assert!(work.refresh_receipt_projection().await.expect("ready"));
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let initial = work
        .storage()
        .work_receipt_projection_state(&scope)
        .await
        .expect("state");
    for index in 0..16 {
        let column = if index % 2 == 0 { "doing" } else { "todo" };
        item = work
            .move_card(&item, who("mover"), column, &columns())
            .await
            .expect("move");
        assert_eq!(
            work.storage()
                .work_receipt_projection_state(&scope)
                .await
                .expect("state"),
            initial
        );
        let before = work.reader_payload_row_count().expect("counter");
        assert!(
            work.refresh_receipt_projection()
                .await
                .expect("no refresh needed")
        );
        assert_eq!(work.reader_payload_row_count().expect("counter"), before);
    }
}

#[tokio::test]
async fn receipt_backfill_ignores_foreign_scope_but_rejects_local_misplaced_records() {
    use hylla_model::{ArtifactRef, ChangeSet, Scope};
    use hylla_work::ReceiptStage;

    for misplaced in [false, true] {
        let (store, item, mut source, edge, _fixture_dir) =
            legacy_receipt_fixture("backfill-scope", "reader", ReceiptStage::Received).await;
        let scope = item.core.scope.clone();
        let foreign_artifact = ArtifactRef::new("foreign", "main").expect("foreign");
        let foreign_scope = Scope::Artifact(foreign_artifact.clone());
        let mut foreign = source.clone();
        foreign.core.id = hylla_model::NodeIdBuilder::new(&foreign_artifact)
            .segment("bad-receipt")
            .build();
        foreign.core.scope = foreign_scope.clone();
        foreign.core.content = Some("{".into());
        store
            .apply(ChangeSet {
                scope: foreign_scope.clone(),
                nodes: vec![foreign.clone()],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("foreign corruption");
        if misplaced {
            source.core.kind = WorkNodeKind::Comment.as_str().into();
        }
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![item.clone(), source.clone()],
                edges: vec![edge],
                evict_file_paths: vec![],
            })
            .await
            .expect("legacy local receipt");
        for _ in 0..2 {
            let result = WorkGraph::from_storage(store.clone()).await;
            if misplaced {
                assert!(
                    result.is_err(),
                    "misplaced local record must refuse migration"
                );
                assert!(store.work_metadata_revision(&scope).await.is_err());
                assert_eq!(
                    store
                        .get_node(&scope, &source.core.id)
                        .await
                        .expect("retained local row"),
                    source
                );
            } else {
                let work = result.expect("foreign rows excluded from migration");
                let receipts = work
                    .receipts_of(std::slice::from_ref(&item.core.id))
                    .await
                    .expect("local receipt");
                assert_eq!(receipts[&item.core.id].len(), 1);
            }
            assert_eq!(
                store
                    .get_node(&foreign_scope, &foreign.core.id)
                    .await
                    .expect("foreign corruption retained"),
                foreign
            );
        }
    }
}

/// The gate's size: a tenth of the measured board, with every row kind on it. Its scan
/// has to cross the store's read chunks, which a board of a few cards never does, or the
/// count says nothing of a drain that loses or repeats a row where two chunks meet.
#[tokio::test]
async fn receipt_projection_backfill_scans_a_sized_board_once() {
    let scanned = receipt_backfill_over(290).await;
    assert!(
        scanned > 4096,
        "the scan crosses the store's read chunks: {scanned}"
    );
}

/// The measure behind that size. It prints the cost of a realistic board and takes
/// a third of the test limit alone, so it runs only when asked for by name.
#[tokio::test]
#[ignore = "a measure of a realistic board, too slow for the gate under load"]
async fn receipt_projection_backfill_reports_realistic_board_cost() {
    receipt_backfill_over(2900).await;
}

/// A sized fixture must exercise chunk boundaries without imposing the full-board
/// measure's cost on every gate run.
async fn receipt_backfill_over(cards: usize) -> u64 {
    use futures::TryStreamExt;
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, NodeIdBuilder, Scope, Snapshot,
        SnapshotWindow,
    };
    use hylla_work::ReceiptStage;

    let phases_started = std::time::Instant::now();
    eprintln!(
        "receipt backfill phase=fixture_construction event=start elapsed={:?}",
        phases_started.elapsed()
    );
    let (store, card_row, receipt_row, template_edge, _fixture_dir) =
        legacy_receipt_fixture("backfill-template", "reader", ReceiptStage::Received).await;
    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: vec![card_row.clone(), receipt_row.clone()],
            edges: vec![template_edge],
            evict_file_paths: vec![],
        })
        .await
        .expect("legacy template");
    let at = Snapshot::committed(3).expect("pin");
    let mut rows = Vec::new();
    let mut edges = Vec::new();
    let edge = |from, to, relation: &str| Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(relation.into()),
        scope: scope.clone(),
        algo_provenance: "fixture".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(at),
        span: None,
    };
    let mut history = [Vec::new(), Vec::new()];
    let mut serial = 10000_u64;
    for index in 0..cards {
        for (kind, template) in [("card", &card_row), ("receipt", &receipt_row)] {
            let mut row = template.clone();
            row.core.id = if kind == "receipt" {
                let target = NodeIdBuilder::new(&artifact)
                    .segment("card")
                    .segment(format!("backfill-{index}"))
                    .build();
                let part = |s: &str| {
                    s.replace('%', "%25")
                        .replace('/', "%2F")
                        .replace('.', "%2E")
                };
                NodeIdBuilder::new(&artifact)
                    .segment("receipt")
                    .segment(format!("{}.reader.received", part(target.as_str())))
                    .build()
            } else {
                NodeIdBuilder::new(&artifact)
                    .segment(kind)
                    .segment(format!("backfill-{index}"))
                    .build()
            };
            row.version = SnapshotWindow::open(at);
            let mut payload: serde_json::Value =
                serde_json::from_str(row.core.content.as_deref().expect("payload")).expect("json");
            payload["uuid"] = serde_json::json!(format!(
                "00000000-0000-4000-8000-{:012x}",
                index * 2 + usize::from(kind == "receipt") + 1
            ));
            if kind == "card" {
                payload["body"] = serde_json::json!("x".repeat(2048));
            }
            row.core.content = Some(payload.to_string());
            if kind == "receipt" {
                let target = NodeIdBuilder::new(&artifact)
                    .segment("card")
                    .segment(format!("backfill-{index}"))
                    .build();
                edges.push(edge(row.core.id.clone(), target, "receipt_of"));
            }
            rows.push(row);
        }
        let card_id = NodeIdBuilder::new(&artifact)
            .segment("card")
            .segment(format!("backfill-{index}"))
            .build();
        for version in 0..2 {
            let mut row = card_row.clone();
            row.core.id = card_id.clone();
            row.version = SnapshotWindow::open(Snapshot::committed(version + 1).expect("history"))
                .close(Snapshot::committed(version + 2).expect("history close"))
                .expect("window");
            history[version as usize].push(row);
        }
        for comment in 0..10 {
            let comment_id = NodeIdBuilder::new(&artifact)
                .segment("comment")
                .segment(format!("backfill-{index}-{comment}"))
                .build();
            let mut row = card_row.clone();
            row.core.id = comment_id.clone();
            row.core.kind = WorkNodeKind::Comment.as_str().into();
            row.version = SnapshotWindow::open(at);
            let mut payload = serde_json::json!({"uuid": format!("00000000-0000-4000-8000-{serial:012x}"), "author": "orch", "body": "comment payload".repeat(64), "to": ["reader-0", "reader-1", "reader-2"]});
            serial += 1;
            row.core.content = Some(payload.to_string());
            rows.push(row);
            edges.push(edge(comment_id.clone(), card_id.clone(), "on"));
            for owner in 0..3 {
                let mut receipt = receipt_row.clone();
                let part = |s: &str| {
                    s.replace('%', "%25")
                        .replace('/', "%2F")
                        .replace('.', "%2E")
                };
                receipt.core.id = NodeIdBuilder::new(&artifact)
                    .segment("receipt")
                    .segment(format!(
                        "{}.reader-{owner}.received",
                        part(comment_id.as_str())
                    ))
                    .build();
                receipt.version = SnapshotWindow::open(at);
                payload = serde_json::from_str(receipt.core.content.as_deref().expect("receipt"))
                    .expect("json");
                payload["uuid"] =
                    serde_json::json!(format!("00000000-0000-4000-8000-{serial:012x}"));
                serial += 1;
                payload["author"] = serde_json::json!(format!("reader-{owner}"));
                payload["receipt"]["to"] = serde_json::json!(format!("reader-{owner}"));
                receipt.core.content = Some(payload.to_string());
                edges.push(edge(
                    receipt.core.id.clone(),
                    comment_id.clone(),
                    "receipt_of",
                ));
                rows.push(receipt);
            }
        }
    }
    eprintln!(
        "receipt backfill phase=fixture_construction event=complete elapsed={:?}",
        phases_started.elapsed()
    );
    for (index, nodes) in history.into_iter().enumerate() {
        eprintln!(
            "receipt backfill phase=history_apply index={index} event=start elapsed={:?}",
            phases_started.elapsed()
        );
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes,
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("card history");
        eprintln!(
            "receipt backfill phase=history_apply index={index} event=complete elapsed={:?}",
            phases_started.elapsed()
        );
    }
    eprintln!(
        "receipt backfill phase=board_apply event=start elapsed={:?}",
        phases_started.elapsed()
    );
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: rows,
            edges,
            evict_file_paths: vec![],
        })
        .await
        .expect("owned legacy board fixture");
    eprintln!(
        "receipt backfill phase=board_apply event=complete elapsed={:?}",
        phases_started.elapsed()
    );
    let before = store.reader_payload_row_count();
    let legacy_rows: Vec<_> = store
        .nodes(hylla_model::NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(hylla_model::SnapshotPredicate::AtOrBefore(at)),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("legacy payload census");
    let expected_rows = cards * 44 + 2;
    assert_eq!(
        legacy_rows.len(),
        expected_rows,
        "all card history, comments and receipts are present"
    );
    let census_rows = store.reader_payload_row_count() - before;
    assert_eq!(
        census_rows,
        u64::try_from(expected_rows).expect("fits"),
        "the cost oracle sees real payload rows"
    );
    eprintln!(
        "receipt backfill phase=first_refresh event=start elapsed={:?}",
        phases_started.elapsed()
    );
    let migration_before = store.reader_payload_row_count();
    let started = std::time::Instant::now();
    let work = WorkGraph::from_storage(store.clone())
        .await
        .expect("legacy backfill migration");
    let elapsed = started.elapsed();
    let migration_payload_rows = store.reader_payload_row_count() - migration_before;
    assert!(
        migration_payload_rows <= u64::try_from(expected_rows + 1).expect("fits"),
        "migration payload cost regressed: {migration_payload_rows}"
    );
    let current = store
        .work_current_metadata(&scope)
        .await
        .expect("migrated receipts");
    assert_eq!(current.receipts.len(), cards * 31 + 1);
    assert!(
        work.nodes_of(WorkNodeKind::Receipt)
            .await
            .expect("retired graph receipts")
            .is_empty()
    );
    let before_repeat = store.reader_payload_row_count();
    eprintln!(
        "receipt backfill phase=first_refresh event=complete elapsed={:?}",
        phases_started.elapsed()
    );
    let scanned = census_rows;
    let before = before_repeat;
    eprintln!(
        "receipt backfill phase=repeat_refresh event=start elapsed={:?}",
        phases_started.elapsed()
    );
    assert!(work.refresh_receipt_projection().await.expect("repeat"));
    eprintln!(
        "receipt backfill phase=repeat_refresh event=complete elapsed={:?}",
        phases_started.elapsed()
    );
    assert_eq!(store.reader_payload_row_count(), before);
    eprintln!(
        "receipt backfill cards={} card_history_versions={} comments={} receipts={} generated_receipt_edges={} card_body_bytes=2048 payload_rows={scanned} elapsed={elapsed:?}; repeat_payload_rows=0",
        cards + 1,
        cards * 2,
        cards * 10,
        cards * 31 + 1,
        cards * 31,
    );
    scanned
}

#[tokio::test]
async fn current_receipts_reopen_idempotently_and_legacy_corruption_refuses_cutover() {
    use hylla_model::{ArtifactRef, Scope};
    use hylla_work::ReceiptStage;

    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let item = work
        .create_card(card("projection-reopen"), &columns())
        .await
        .expect("card");
    work.refresh_receipt_projection()
        .await
        .expect("validate source");
    let receipt = work
        .record_receipt(&item.id, &who("reader"), ReceiptStage::Received)
        .await
        .expect("receipt");
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let before_revision = work
        .storage()
        .work_metadata_revision(&scope)
        .await
        .expect("metadata revision");
    let before_pin = work.high_water().await.expect("graph pin");
    drop(work);
    let work = open(&dir).await;
    for _ in 0..3 {
        assert!(work.refresh_receipt_projection().await.expect("idempotent"));
        assert_eq!(
            work.storage()
                .work_metadata_revision(&scope)
                .await
                .expect("revision"),
            before_revision
        );
        assert_eq!(work.high_water().await.expect("pin"), before_pin);
        let receipts = work
            .receipts_of(std::slice::from_ref(&item.id))
            .await
            .expect("reopened receipt");
        assert_eq!(receipts[&item.id].len(), 1);
        assert_eq!(receipts[&item.id][0].id, receipt.node.id);
    }
    assert_eq!(
        work.node(&item.id).await.expect("card stays readable").id,
        item.id
    );
    assert!(
        work.storage()
            .get_node(&scope, &receipt.node.id)
            .await
            .is_err(),
        "current receipts are not graph versions"
    );
    for ready in [false, true] {
        assert_legacy_receipt_refused(
            "projection-corruption",
            "reader",
            |row| {
                row.core.content = Some("{".into());
            },
            ready,
        )
        .await;
    }
}

#[tokio::test]
async fn receipt_edge_without_receipt_payload_refuses_migration_even_with_ready_routes() {
    for ready in [false, true] {
        assert_legacy_receipt_refused(
            "receipt-edge-source",
            "other",
            |row| {
                let mut payload: serde_json::Value =
                    serde_json::from_str(row.core.content.as_deref().expect("content"))
                        .expect("json");
                payload["receipt"] = serde_json::Value::Null;
                row.core.kind = WorkNodeKind::Comment.as_str().into();
                row.core.content = Some(payload.to_string());
            },
            ready,
        )
        .await;
    }
}

#[tokio::test]
async fn receipt_with_null_source_content_refuses_migration() {
    for ready in [false, true] {
        assert_legacy_receipt_refused(
            "null-receipt-content",
            "reader",
            |row| {
                row.core.content = None;
            },
            ready,
        )
        .await;
    }
}

#[tokio::test]
async fn receipt_author_recipient_mismatch_refuses_migration() {
    for ready in [false, true] {
        assert_legacy_receipt_refused(
            "receipt-author-mismatch",
            "reader",
            |row| {
                let mut payload: serde_json::Value =
                    serde_json::from_str(row.core.content.as_deref().expect("content"))
                        .expect("json");
                assert_eq!(
                    payload["author"], payload["receipt"]["to"],
                    "accepted control agrees"
                );
                payload["author"] = serde_json::json!("other");
                row.core.content = Some(payload.to_string());
            },
            ready,
        )
        .await;
    }
}

async fn assert_legacy_receipt_refused(
    key: &str,
    recipient: &str,
    change: impl Fn(&mut hylla_model::Node),
    ready: bool,
) {
    use hylla_model::ChangeSet;
    use hylla_work::ReceiptStage;

    for rejected in [false, true] {
        let (store, item, mut receipt, edge, _fixture_dir) =
            legacy_receipt_fixture(key, recipient, ReceiptStage::Received).await;
        let scope = item.core.scope.clone();
        let item_id = item.core.id.clone();
        let receipt_id = receipt.core.id.clone();
        if rejected {
            change(&mut receipt);
        }
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![item, receipt.clone()],
                edges: vec![edge.clone()],
                evict_file_paths: vec![],
            })
            .await
            .expect("premigration source");
        let state = store
            .work_receipt_projection_state(&scope)
            .await
            .expect("premigration state");
        assert!(!state.ready, "legacy routes start incomplete");
        if ready {
            assert!(
                store
                    .publish_work_receipt_routes(&scope, state.generation, &[])
                    .await
                    .expect("ready routes")
            );
        }
        assert_eq!(
            store
                .work_receipt_projection_state(&scope)
                .await
                .expect("fixture readiness")
                .ready,
            ready
        );
        let before = store.high_water(&scope).await.expect("premigration clock");
        for _ in 0..2 {
            let result = WorkGraph::from_storage(store.clone()).await;
            if rejected {
                assert!(
                    matches!(result, Err(WorkError::Storage(StorageError::WorkNodeCorrupt { id, .. })) if id == receipt_id),
                    "{key}: migration must name corrupt source, ready={ready}"
                );
                assert_eq!(
                    store.high_water(&scope).await.expect("unchanged clock"),
                    before,
                    "refused migration must preserve high water"
                );
                assert_eq!(
                    store
                        .get_node(&scope, &receipt_id)
                        .await
                        .expect("source preserved"),
                    receipt
                );
                assert!(
                    store.get_node(&scope, &item_id).await.is_ok(),
                    "failed migration preserves the readable card"
                );
                assert!(
                    store.work_metadata_revision(&scope).await.is_err(),
                    "failed migration cannot publish the format stamp"
                );
                use futures::TryStreamExt;
                let edges: Vec<_> = store
                    .edges(hylla_model::EdgeQuery {
                        scope: Some(scope.clone()),
                        from: Some(receipt_id.clone()),
                        ..Default::default()
                    })
                    .try_collect()
                    .await
                    .expect("edges preserved");
                assert_eq!(edges, vec![edge.clone()]);
            } else {
                let work = result.expect("accepted control");
                assert_eq!(
                    work.receipts_of(std::slice::from_ref(&item_id))
                        .await
                        .expect("full receipt read")[&item_id]
                        .len(),
                    1
                );
                assert!(
                    work.refresh_receipt_projection()
                        .await
                        .expect("idempotent refresh")
                );
            }
        }
    }
}

/// Migration must see graph receipts before the current-metadata format is stamped.
// Bounded legacy oracle: valid current graph rows only. The contract is the
// graph-backed recipient_ids_with_receipts_at/without_received at 29cbe6d4d.
// It deliberately reads neither addressed routes nor current receipt metadata.
// Malformed payloads, overlapping windows and UI visibility are outside its scope.
async fn legacy_pending_graph_oracle(
    store: &hylla_storage_sqlite::SqliteStorage,
    at: hylla_model::Snapshot,
    readers: &[String],
) -> std::collections::BTreeSet<hylla_model::NodeId> {
    use futures::TryStreamExt;
    use hylla_model::{EdgeQuery, NodeQuery, SnapshotPredicate};
    let rows: Vec<_> = store
        .nodes(NodeQuery {
            scope: Some(work_scope()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("legacy graph rows before cutover");
    let edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(work_scope()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("legacy graph edges before cutover");
    let payloads: std::collections::BTreeMap<_, serde_json::Value> = rows
        .iter()
        .map(|row| {
            (
                row.core.id.clone(),
                serde_json::from_str(row.core.content.as_deref().expect("fixture content"))
                    .expect("valid legacy payload"),
            )
        })
        .collect();
    let names_match = |value: &serde_json::Value| {
        value.as_array().is_some_and(|names| {
            names.iter().any(|name| {
                name.as_str()
                    .is_some_and(|name| readers.iter().any(|reader| reader == name))
            })
        })
    };
    rows.iter()
        .filter(|row| {
            matches!(
                row.core.kind.as_str(),
                "work.card" | "work.comment" | "work.question" | "work.answer"
            )
        })
        .filter_map(|row| {
            let payload = &payloads[&row.core.id];
            let provenance = payload["change"]["action"] == "recipients"
                && names_match(&payload["change"]["added"]);
            if !names_match(&payload["to"]) && !provenance {
                return None;
            }
            if readers
                .iter()
                .any(|name| Some(name.as_str()) == payload["author"].as_str())
                && !provenance
            {
                return None;
            }
            let received = edges
                .iter()
                .filter(|edge| {
                    edge.to == row.core.id && edge.relation_kind.as_deref() == Some("receipt_of")
                })
                .any(|edge| {
                    let receipt = &payloads[&edge.from]["receipt"];
                    receipt["stage"] == "received"
                        && receipt["to"]
                            .as_str()
                            .is_some_and(|name| readers.iter().any(|reader| reader == name))
                });
            (!received || provenance).then(|| row.core.id.clone())
        })
        .collect()
}

#[tokio::test]
async fn legacy_pending_exact_sets_survive_metadata_cutover_and_reopen() {
    use hylla_model::{ChangeSet, NodeIdBuilder, Snapshot, SnapshotWindow};
    use hylla_work::ReceiptStage;
    use std::collections::BTreeSet;

    let (store, template, receipt_template, edge_template, dir) =
        legacy_receipt_fixture("pending-conservation", "reader", ReceiptStage::Received).await;
    let artifact = hylla_model::ArtifactRef::new("hylla.work", "main").expect("artifact");
    let at = Snapshot::committed(1).expect("fixture pin");
    let mut rows = Vec::new();
    let mut edges = Vec::new();
    let mut serial = 100_u64;
    let mut ids = std::collections::BTreeMap::new();
    let mut expected_receipts = Vec::new();
    let part = |text: &str| {
        text.replace('%', "%25")
            .replace('/', "%2F")
            .replace('.', "%2E")
    };
    for kind in ["card", "comment", "question", "answer"] {
        for state in ["none", "received", "pushed", "delivered"] {
            let key = format!("{kind}-{state}");
            let mut row = template.clone();
            row.core.id = NodeIdBuilder::new(&artifact)
                .segment(kind)
                .segment(&key)
                .build();
            row.core.kind = format!("work.{kind}").into();
            row.version = SnapshotWindow::open(at);
            serial += 1;
            row.core.content = Some(
                serde_json::json!({
                    "uuid": format!("00000000-0000-4000-8000-{serial:012x}"),
                    "author": "sender", "title": key, "column": "todo", "body": "fixture",
                    "to": ["reader", "alias.literal", "other"]
                })
                .to_string(),
            );
            ids.insert(key, row.core.id.clone());
            if state != "none" {
                let mut receipt = receipt_template.clone();
                receipt.core.id = NodeIdBuilder::new(&artifact)
                    .segment("receipt")
                    .segment(format!("{}.reader.{state}", part(row.core.id.as_str())))
                    .build();
                receipt.version = SnapshotWindow::open(at);
                serial += 1;
                let uuid = format!("00000000-0000-4000-8000-{serial:012x}");
                let timestamp = format!("2026-11-05T00:00:{:02}Z", serial % 60);
                receipt.core.content = Some(
                    serde_json::json!({
                        "uuid": uuid, "author": "reader", "body": state, "to": [],
                        "receipt": {"to": "reader", "stage": state, "at": timestamp}
                    })
                    .to_string(),
                );
                let mut edge = edge_template.clone();
                edge.from = receipt.core.id.clone();
                edge.to = row.core.id.clone();
                edge.version = SnapshotWindow::open(at);
                expected_receipts.push((
                    receipt.core.id.clone(),
                    row.core.id.clone(),
                    uuid,
                    "reader".to_string(),
                    state.to_string(),
                    timestamp,
                ));
                rows.push(receipt);
                edges.push(edge);
            }
            rows.push(row);
        }
    }
    for (key, author, to, extra) in [
        ("self", "reader", vec!["reader"], serde_json::json!({})),
        (
            "unaddressed",
            "sender",
            vec!["outsider"],
            serde_json::json!({}),
        ),
        (
            "literal-neighbor",
            "sender",
            vec!["alias"],
            serde_json::json!({}),
        ),
        (
            "private",
            "sender",
            vec!["reader"],
            serde_json::json!({"column": "secret"}),
        ),
        (
            "archived",
            "sender",
            vec!["reader"],
            serde_json::json!({"archived": true}),
        ),
        (
            "provenance",
            "reader",
            vec![],
            serde_json::json!({"change": {
                "action": "recipients", "added": ["reader"], "removed": ["other"]
            }}),
        ),
        (
            "excluded-kind",
            "sender",
            vec!["reader"],
            serde_json::json!({}),
        ),
    ] {
        let mut row = template.clone();
        let kind = if key == "excluded-kind" {
            "run"
        } else {
            "comment"
        };
        row.core.id = NodeIdBuilder::new(&artifact)
            .segment(kind)
            .segment(key)
            .build();
        row.core.kind = format!("work.{kind}").into();
        row.version = SnapshotWindow::open(at);
        serial += 1;
        let mut payload = serde_json::json!({
            "uuid": format!("00000000-0000-4000-8000-{serial:012x}"),
            "author": author, "body": key, "to": to, "column": "todo"
        });
        for (field, value) in extra.as_object().expect("extra fields") {
            payload[field] = value.clone();
        }
        row.core.content = Some(payload.to_string());
        ids.insert(key.to_string(), row.core.id.clone());
        if key == "provenance" {
            let mut receipt = receipt_template.clone();
            receipt.core.id = NodeIdBuilder::new(&artifact)
                .segment("receipt")
                .segment(format!("{}.reader.received", part(row.core.id.as_str())))
                .build();
            receipt.version = SnapshotWindow::open(at);
            let payload: serde_json::Value =
                serde_json::from_str(receipt.core.content.as_deref().expect("receipt payload"))
                    .expect("json");
            expected_receipts.push((
                receipt.core.id.clone(),
                row.core.id.clone(),
                payload["uuid"].as_str().unwrap().to_string(),
                "reader".to_string(),
                "received".to_string(),
                payload["receipt"]["at"].as_str().unwrap().to_string(),
            ));
            let mut edge = edge_template.clone();
            edge.from = receipt.core.id.clone();
            edge.to = row.core.id.clone();
            edge.version = SnapshotWindow::open(at);
            rows.push(receipt);
            edges.push(edge);
        }
        rows.push(row);
    }
    store
        .apply(ChangeSet {
            scope: work_scope(),
            nodes: rows,
            edges,
            evict_file_paths: vec![],
        })
        .await
        .expect("owned premigration graph");
    assert!(store.work_metadata_revision(&work_scope()).await.is_err());
    let floor = store.high_water(&work_scope()).await.expect("legacy floor");
    let readers: Vec<Vec<String>> = vec![
        vec!["reader"],
        vec!["alias.literal"],
        vec!["other"],
        vec!["reader", "alias.literal"],
        vec!["alias"],
        vec!["nobody"],
    ]
    .into_iter()
    .map(|names| names.into_iter().map(str::to_string).collect())
    .collect();
    let mut before = Vec::new();
    for names in &readers {
        before.push(legacy_pending_graph_oracle(&store, floor, names).await);
    }
    // Accepted/rejected controls make an empty or all-addressed oracle fail.
    assert_eq!(before[0].len(), 15);
    assert!(before[0].contains(&ids["card-pushed"]));
    assert!(before[0].contains(&ids["answer-delivered"]));
    assert!(before[0].contains(&ids["provenance"]));
    assert!(before[0].contains(&ids["private"]));
    assert!(before[0].contains(&ids["archived"]));
    for key in [
        "card-received",
        "self",
        "unaddressed",
        "literal-neighbor",
        "excluded-kind",
    ] {
        assert!(
            !before[0].contains(&ids[key]),
            "legacy reject control: {key}"
        );
    }
    assert_eq!(before[1].len(), 16);
    assert_eq!(before[2], before[1]);
    assert_eq!(before[3], before[0]);
    assert_eq!(before[4], BTreeSet::from([ids["literal-neighbor"].clone()]));
    assert!(before[5].is_empty());

    let work = WorkGraph::from_storage(store.clone())
        .await
        .expect("actual cutover");
    expected_receipts.sort();
    for graph in [
        &work,
        &WorkGraph::from_storage(store.clone())
            .await
            .expect("idempotent reopen"),
    ] {
        assert_eq!(graph.high_water().await.expect("graph floor"), floor);
        for (names, expected) in readers.iter().zip(&before) {
            let actual: BTreeSet<_> = graph
                .recipient_ids_at(names, floor)
                .await
                .expect("actual metadata recipient path")
                .into_iter()
                .collect();
            assert_eq!(
                &actual, expected,
                "exact pending conservation for {names:?}"
            );
        }
        let metadata = store
            .work_current_metadata(&work_scope())
            .await
            .expect("real metadata");
        let mut actual: Vec<_> = metadata
            .receipts
            .into_iter()
            .map(|row| {
                (
                    row.id,
                    row.item,
                    row.uuid,
                    row.recipient,
                    row.stage.as_str().to_string(),
                    row.at,
                )
            })
            .collect();
        actual.sort();
        assert_eq!(
            actual, expected_receipts,
            "first receipt identities and timestamps survive"
        );
    }
    drop(work);
    drop(store);
    let reopened = open(&dir).await;
    assert_eq!(
        reopened.high_water().await.expect("file reopen floor"),
        floor
    );
    for (names, expected) in readers.iter().zip(&before) {
        let actual: BTreeSet<_> = reopened
            .recipient_ids_at(names, floor)
            .await
            .expect("file reopen pending")
            .into_iter()
            .collect();
        assert_eq!(&actual, expected, "file reopen conservation for {names:?}");
    }
}

async fn legacy_receipt_fixture(
    key: &str,
    recipient: &str,
    stage: hylla_work::ReceiptStage,
) -> (
    std::sync::Arc<hylla_storage_sqlite::SqliteStorage>,
    hylla_model::Node,
    hylla_model::Node,
    hylla_model::Edge,
    tempfile::TempDir,
) {
    use hylla_model::{ArtifactRef, ConfidenceTier, Edge, EdgeFamily, NodeIdBuilder};

    let dir = tempfile::tempdir().expect("legacy fixture directory");
    let path = dir.path().join("work.db");
    let store = std::sync::Arc::new(
        hylla_storage_sqlite::SqliteStorage::open_local(&path)
            .await
            .expect("legacy adapter"),
    );
    store.ensure_schema().await.expect("base schema only");
    // A premigration file carries the old routing schema without a current-format stamp.
    let conn = rusqlite::Connection::open(&path).expect("legacy fixture connection");
    conn.execute_batch(
        "CREATE TABLE work_receipt_projection_state (
            uuid TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
            scope_kind TEXT NOT NULL,
            artifact_id TEXT NOT NULL,
            branch TEXT NOT NULL,
            generation INTEGER NOT NULL DEFAULT 0,
            validated_generation INTEGER,
            PRIMARY KEY (scope_kind, artifact_id, branch)
        );
        CREATE TABLE work_receipt_routes (
            uuid TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
            scope_kind TEXT NOT NULL,
            artifact_id TEXT NOT NULL,
            branch TEXT NOT NULL,
            node_id TEXT NOT NULL,
            version_start INTEGER NOT NULL,
            recipient TEXT NOT NULL,
            PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start)
        );
        CREATE INDEX idx_work_receipt_recipient ON work_receipt_routes
            (scope_kind, artifact_id, branch, recipient, node_id, version_start);
        INSERT INTO work_receipt_projection_state (scope_kind, artifact_id, branch)
            VALUES ('artifact', 'hylla.work', 'main');",
    )
    .expect("premigration receipt routing schema");
    drop(conn);
    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let mut card = hylla_test_support::fixtures::make_node(&artifact, key, 0);
    card.core.id = NodeIdBuilder::new(&artifact)
        .segment("card")
        .segment(key)
        .build();
    card.core.kind = WorkNodeKind::Card.as_str().into();
    card.core.content = Some(
        serde_json::json!({
            "uuid": "00000000-0000-4000-8000-000000000001", "author": "orch",
            "title": key, "column": "todo", "body": "body", "to": ["reader"]
        })
        .to_string(),
    );
    let part = |text: &str| {
        text.replace('%', "%25")
            .replace('/', "%2F")
            .replace('.', "%2E")
    };
    let receipt_key = format!(
        "{}.{}.{}",
        part(card.core.id.as_str()),
        part(recipient),
        stage.as_str()
    );
    let mut receipt = card.clone();
    receipt.core.id = NodeIdBuilder::new(&artifact)
        .segment("receipt")
        .segment(&receipt_key)
        .build();
    receipt.core.kind = WorkNodeKind::Receipt.as_str().into();
    receipt.core.name = receipt_key.into();
    receipt.core.content = Some(
        serde_json::json!({
            "uuid": "00000000-0000-4000-8000-000000000002", "author": recipient,
            "body": stage.as_str(), "to": [],
            "receipt": {"to": recipient, "stage": stage.as_str(), "at": "2026-11-05T00:00:00Z"}
        })
        .to_string(),
    );
    let edge = Edge {
        from: receipt.core.id.clone(),
        to: card.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("receipt_of".into()),
        scope: card.core.scope.clone(),
        algo_provenance: "fixture".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: receipt.version,
        span: None,
    };
    assert!(
        !store
            .work_receipt_projection_state(&card.core.scope)
            .await
            .expect("legacy state")
            .ready
    );
    assert!(
        store
            .work_metadata_revision(&card.core.scope)
            .await
            .is_err(),
        "fixture must precede cutover"
    );
    (store, card, receipt, edge, dir)
}

async fn receipt_source_coverage_case(
    case: &str,
    source_windows: &[(i64, Option<i64>)],
    edge_windows: &[(i64, Option<i64>)],
    query_offset: i64,
    covered: bool,
) {
    use futures::TryStreamExt;
    use hylla_model::{ChangeSet, EdgeQuery, Snapshot, SnapshotWindow};
    use hylla_work::ReceiptStage;

    let (store, item, original, mut edge, _fixture_dir) =
        legacy_receipt_fixture(case, "other", ReceiptStage::Delivered).await;
    let scope = item.core.scope.clone();
    let source_id = original.core.id.clone();
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: vec![item.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("legacy target");
    let pin = |offset: i64| Snapshot::committed(1 + offset).expect("pin");
    let window = |start, end: Option<i64>| {
        let window = SnapshotWindow::open(pin(start));
        end.map_or(window, |end| window.close(pin(end)).expect("window"))
    };
    for &(start, end) in source_windows {
        let mut source = original.clone();
        source.version = window(start, end);
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![source],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("source window fixture");
    }
    for &(start, end) in edge_windows {
        edge.version = window(start, end);
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![],
                edges: vec![edge.clone()],
                evict_file_paths: vec![],
            })
            .await
            .expect("receipt edge fixture");
    }
    let at = pin(query_offset);
    let source_at = store
        .work_validation_nodes_at(&scope, std::slice::from_ref(&source_id), at)
        .try_collect::<Vec<_>>()
        .await
        .expect("source at query pin");
    assert_eq!(
        !source_at.is_empty(),
        covered,
        "{case}: query window control"
    );
    let before = store.high_water(&scope).await.expect("legacy clock");
    let retained_edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(hylla_model::SnapshotPredicate::At(at)),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("legacy edges");
    for attempt in 0..3 {
        let result = WorkGraph::from_storage(store.clone()).await;
        if covered {
            let work =
                result.unwrap_or_else(|error| panic!("{case}: migration {attempt}: {error:?}"));
            assert_eq!(work.high_water().await.expect("preserved floor"), before);
            assert_eq!(
                work.recipient_ids_at(&["reader".into()], before)
                    .await
                    .expect("routing"),
                vec![item.core.id.clone()]
            );
            assert!(
                work.nodes_of(WorkNodeKind::Receipt)
                    .await
                    .expect("graph receipts removed")
                    .is_empty()
            );
        } else {
            assert!(
                result.is_err(),
                "{case}: incomplete source coverage must refuse cutover"
            );
            assert!(
                store.work_metadata_revision(&scope).await.is_err(),
                "no format stamp on failure"
            );
            assert_eq!(
                store.high_water(&scope).await.expect("unchanged clock"),
                before
            );
            let edges: Vec<_> = store
                .edges(EdgeQuery {
                    scope: Some(scope.clone()),
                    snapshot: Some(hylla_model::SnapshotPredicate::At(at)),
                    ..Default::default()
                })
                .try_collect()
                .await
                .expect("retained edges");
            assert_eq!(
                edges, retained_edges,
                "failed migration retains receipt edges"
            );
        }
    }
    if !covered {
        let mut later = original;
        later.version = SnapshotWindow::open(pin(20));
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![later],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("later source cannot fill historical gap");
        assert!(
            WorkGraph::from_storage(store.clone()).await.is_err(),
            "{case}: historical gap remains invalid"
        );
        assert!(store.work_metadata_revision(&scope).await.is_err());
    }
}

#[tokio::test]
async fn receipt_source_coverage_missing_source() {
    receipt_source_coverage_case("missing-source", &[], &[(0, None)], 0, false).await;
}

#[tokio::test]
async fn receipt_source_coverage_interior_hole() {
    receipt_source_coverage_case(
        "interior-hole",
        &[(0, Some(2)), (4, None)],
        &[(0, None)],
        3,
        false,
    )
    .await;
}

#[tokio::test]
async fn receipt_source_coverage_missing_prefix() {
    receipt_source_coverage_case("missing-prefix", &[(2, None)], &[(0, Some(4))], 0, false).await;
}

#[tokio::test]
async fn receipt_source_coverage_open_tail() {
    receipt_source_coverage_case("open-tail", &[(0, Some(2))], &[(0, None)], 2, false).await;
}

#[tokio::test]
async fn receipt_source_coverage_accepts_adjacent_versions() {
    receipt_source_coverage_case(
        "adjacent",
        &[(0, Some(2)), (2, None)],
        &[(0, None)],
        2,
        true,
    )
    .await;
}

#[tokio::test]
async fn receipt_source_coverage_accepts_exact_closed_interval() {
    receipt_source_coverage_case("exact-closed", &[(0, Some(4))], &[(0, Some(4))], 3, true).await;
}

#[tokio::test]
async fn receipt_source_coverage_missing_finite_suffix() {
    receipt_source_coverage_case("finite-suffix", &[(0, Some(2))], &[(0, Some(4))], 2, false).await;
}

#[tokio::test]
async fn receipt_source_coverage_accepts_overcoverage() {
    receipt_source_coverage_case("overcoverage", &[(0, Some(6))], &[(2, Some(4))], 3, true).await;
}

#[tokio::test]
async fn receipt_source_coverage_accepts_gap_between_edges() {
    receipt_source_coverage_case(
        "disjoint-edges",
        &[(0, Some(2)), (4, None)],
        &[(0, Some(2)), (4, None)],
        4,
        true,
    )
    .await;
}

async fn receipt_source_coverage_recovery() {
    use futures::TryStreamExt;
    use hylla_model::{ChangeSet, Snapshot, SnapshotWindow};
    use hylla_work::ReceiptStage;

    let (store, item, mut source, mut edge, _fixture_dir) =
        legacy_receipt_fixture("coverage-recovery", "other", ReceiptStage::Delivered).await;
    let scope = item.core.scope.clone();
    let source_id = source.core.id.clone();
    let pin = |offset: i64| Snapshot::committed(1 + offset).expect("pin");
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: vec![item.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("legacy target");
    for (start, end) in [(0, 2), (4, 6)] {
        source.version = SnapshotWindow::open(pin(start))
            .close(pin(end))
            .expect("source window");
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![source.clone()],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("source fixture");
    }
    edge.version = SnapshotWindow::open(pin(0))
        .close(pin(6))
        .expect("edge window");
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: vec![],
            edges: vec![edge],
            evict_file_paths: vec![],
        })
        .await
        .expect("legacy edge");
    let before = store.high_water(&scope).await.expect("legacy clock");
    for _ in 0..3 {
        assert!(
            WorkGraph::from_storage(store.clone()).await.is_err(),
            "the historical hole refuses migration"
        );
        assert!(
            store.work_metadata_revision(&scope).await.is_err(),
            "failed migration leaves no stamp"
        );
        assert_eq!(
            store.high_water(&scope).await.expect("unchanged clock"),
            before
        );
    }
    let missing: Vec<_> = store
        .work_validation_nodes_at(&scope, std::slice::from_ref(&source_id), pin(3))
        .try_collect()
        .await
        .expect("gap control");
    assert!(missing.is_empty());
    source.version = SnapshotWindow::open(pin(2))
        .close(pin(4))
        .expect("gap window");
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: vec![source],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("local covering source");
    let work = WorkGraph::from_storage(store.clone())
        .await
        .expect("repaired migration");
    assert_eq!(work.high_water().await.expect("preserved floor"), before);
    assert!(
        work.nodes_of(WorkNodeKind::Receipt)
            .await
            .expect("no graph receipts")
            .is_empty()
    );
    assert_eq!(
        work.recipient_ids_at(&["reader".into()], before)
            .await
            .expect("routing"),
        vec![item.core.id]
    );
    let revision = store
        .work_metadata_revision(&scope)
        .await
        .expect("metadata revision");
    let reopened = WorkGraph::from_storage(store.clone())
        .await
        .expect("repeat migration");
    assert_eq!(
        store
            .work_metadata_revision(&scope)
            .await
            .expect("unchanged revision"),
        revision
    );
    assert_eq!(reopened.high_water().await.expect("reopen floor"), before);
}

#[tokio::test]
async fn receipt_source_coverage_repair_clears_cached_corruption() {
    receipt_source_coverage_recovery().await;
}

#[tokio::test]
async fn receipt_source_coverage_foreign_source_cannot_fill_local_gap() {
    use hylla_model::{ArtifactRef, ChangeSet, NodeIdBuilder, Scope};
    use hylla_storage::Storage;
    use hylla_work::ReceiptStage;

    let (store, item, mut source, mut edge, _fixture_dir) =
        legacy_receipt_fixture("foreign-source", "other", ReceiptStage::Delivered).await;
    let scope = item.core.scope.clone();
    let foreign_artifact = ArtifactRef::new("hylla.work", "foreign").expect("foreign scope");
    let foreign_scope = Scope::Artifact(foreign_artifact.clone());
    let source_id = NodeIdBuilder::new(&foreign_artifact)
        .segment("foreign-receipt")
        .build();
    source.core.id = source_id.clone();
    source.core.scope = foreign_scope.clone();
    store
        .apply(ChangeSet {
            scope: foreign_scope.clone(),
            nodes: vec![source.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("scope-valid foreign source");
    assert_eq!(
        store
            .get_node(&foreign_scope, &source_id)
            .await
            .expect("foreign source"),
        source
    );
    assert!(matches!(
        Storage::get_node(store.as_ref(), &scope, &source_id).await,
        Err(StorageError::NodeNotFound { .. })
    ));
    edge.from = source_id.clone();
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: vec![item.clone()],
            edges: vec![edge],
            evict_file_paths: vec![],
        })
        .await
        .expect("local edge referencing a foreign source id");
    for _ in 0..2 {
        assert!(
            WorkGraph::from_storage(store.clone()).await.is_err(),
            "foreign source cannot supply local coverage"
        );
        assert!(
            store.work_metadata_revision(&scope).await.is_err(),
            "failed migration must not stamp readiness"
        );
        assert_eq!(
            store
                .get_node(&foreign_scope, &source_id)
                .await
                .expect("foreign source retained"),
            source
        );
        assert_eq!(
            store
                .get_node(&scope, &item.core.id)
                .await
                .expect("local target retained"),
            item
        );
    }

    // A separate local identity proves coverage can pass without violating node scope.
    receipt_source_coverage_case("local-source-control", &[(0, None)], &[(0, None)], 0, true).await;
}

#[tokio::test]
async fn receipt_migration_ignores_foreign_edges_with_local_source_ids() {
    use hylla_model::{ArtifactRef, ChangeSet, Scope};
    use hylla_work::ReceiptStage;

    let (store, item, receipt, edge, _fixture_dir) =
        legacy_receipt_fixture("foreign-receipt-source", "reader", ReceiptStage::Delivered).await;
    let scope = item.core.scope.clone();
    let mut foreign = edge.clone();
    foreign.scope = Scope::Artifact(ArtifactRef::new("hylla.work", "other").expect("scope"));
    foreign.from = item.core.id.clone();
    foreign.to = receipt.core.id.clone();
    store
        .apply(ChangeSet {
            scope: foreign.scope.clone(),
            nodes: vec![],
            edges: vec![foreign.clone()],
            evict_file_paths: vec![],
        })
        .await
        .expect("foreign edge with local ids");
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: vec![item.clone(), receipt],
            edges: vec![edge],
            evict_file_paths: vec![],
        })
        .await
        .expect("local legacy source");
    let work = WorkGraph::from_storage(store.clone())
        .await
        .expect("foreign edge does not poison migration");
    let pin = work.high_water().await.expect("pin");
    assert_eq!(
        work.recipient_ids_at(&["reader".into()], pin)
            .await
            .expect("local routing"),
        vec![item.core.id.clone()]
    );
    assert!(work.refresh_receipt_projection().await.expect("idempotent"));
    assert_eq!(
        work.receipts_of(std::slice::from_ref(&item.core.id))
            .await
            .expect("local receipt")[&item.core.id]
            .len(),
        1
    );
    use futures::TryStreamExt;
    let edges: Vec<_> = store
        .edges(hylla_model::EdgeQuery {
            scope: Some(foreign.scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("foreign edges preserved");
    assert_eq!(edges, vec![foreign]);
}

#[tokio::test]
async fn receipt_refresh_checks_only_overlapping_source_windows() {
    use hylla_model::{ChangeSet, Snapshot, SnapshotWindow};
    use hylla_work::ReceiptStage;
    let (store, item, mut original, mut edge, _fixture_dir) =
        legacy_receipt_fixture("receipt-window-target", "reader", ReceiptStage::Delivered).await;
    let scope = item.core.scope.clone();
    let close_at = Snapshot::committed(2).expect("close pin");
    original.version = original.version.close(close_at).expect("source window");
    edge.version = edge.version.close(close_at).expect("edge window");
    let mut later = original.clone();
    later.core.kind = WorkNodeKind::Comment.as_str().into();
    let mut content: serde_json::Value =
        serde_json::from_str(later.core.content.as_deref().expect("content")).expect("json");
    content["receipt"] = serde_json::Value::Null;
    later.core.content = Some(content.to_string());
    later.version = SnapshotWindow::open(close_at);
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: vec![item, original],
            edges: vec![edge],
            evict_file_paths: vec![],
        })
        .await
        .expect("closed receipt history");
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: vec![later.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("nonoverlapping comment");
    WorkGraph::from_storage(store.clone())
        .await
        .expect("non-overlapping comment is not a receipt source");
    assert_eq!(
        store
            .get_node(&scope, &later.core.id)
            .await
            .expect("nonmetadata row retained"),
        later
    );
}

#[tokio::test]
async fn receipt_migration_validates_historical_source_overlap_and_payload_kinds() {
    use hylla_model::{ChangeSet, Snapshot, SnapshotWindow};
    use hylla_work::ReceiptStage;
    for (case, corrupt_start, corrupt_end, edge_start, edge_end, valid) in [
        ("before", 1, 2, 2, 4, true),
        ("after", 4, 5, 2, 4, true),
        ("inside", 2, 3, 1, 4, false),
        ("closed-overlap", 1, 3, 2, 4, false),
    ] {
        let (store, item, original, mut edge, _fixture_dir) =
            legacy_receipt_fixture(case, "reader", ReceiptStage::Delivered).await;
        let scope = item.core.scope.clone();
        let receipt_id = original.core.id.clone();
        let pin = |offset| Snapshot::committed(offset).expect("pin");
        let mut first = original.clone();
        first.version = SnapshotWindow::open(pin(0))
            .close(pin(corrupt_start))
            .expect("first window");
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![item, first],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("valid prefix");
        edge.version = SnapshotWindow::open(pin(edge_start))
            .close(pin(edge_end))
            .expect("window");
        let mut malformed = original.clone();
        malformed.core.kind = WorkNodeKind::Comment.as_str().into();
        let mut content: serde_json::Value =
            serde_json::from_str(malformed.core.content.as_deref().expect("content"))
                .expect("json");
        content["receipt"] = serde_json::Value::Null;
        malformed.core.content = Some(content.to_string());
        malformed.version = SnapshotWindow::open(pin(corrupt_start))
            .close(pin(corrupt_end))
            .expect("source window");
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![malformed],
                edges: vec![edge],
                evict_file_paths: vec![],
            })
            .await
            .expect("history");
        let mut restored = original;
        restored.version = SnapshotWindow::open(pin(corrupt_end));
        restored.version = SnapshotWindow::open(pin(corrupt_end))
            .close(pin(6))
            .expect("closed restored source");
        store
            .apply(ChangeSet {
                scope,
                nodes: vec![restored],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("restore historical receipt");
        for _ in 0..2 {
            let result = WorkGraph::from_storage(store.clone()).await;
            if valid {
                let work = result.expect(case);
                assert!(
                    work.refresh_receipt_projection()
                        .await
                        .expect("idempotent migration")
                );
                assert!(
                    work.node(&receipt_id).await.is_err(),
                    "historical metadata leaves the graph"
                );
            } else {
                assert!(
                    result.is_err(),
                    "{case}: overlapping malformed source must refuse cutover"
                );
                use futures::TryStreamExt;
                let history: Vec<_> = store
                    .nodes(hylla_model::NodeQuery {
                        scope: Some(work_scope()),
                        snapshot: Some(hylla_model::SnapshotPredicate::AtOrBefore(pin(6))),
                        ..Default::default()
                    })
                    .try_collect()
                    .await
                    .expect("history retained");
                assert!(
                    history.iter().any(|row| row.core.id == receipt_id),
                    "failed migration preserves source history"
                );
            }
        }
    }

    for ready in [false, true] {
        assert_legacy_receipt_refused(
            "payload-kind",
            "reader",
            |row| {
                row.core.kind = WorkNodeKind::Comment.as_str().into();
            },
            ready,
        )
        .await;
    }
}

#[tokio::test]
async fn receipt_refresh_rejects_unlinked_receipt_without_record() {
    use hylla_model::ChangeSet;
    use hylla_work::ReceiptStage;
    for missing_record in [false, true] {
        let (store, item, mut row, _, _fixture_dir) =
            legacy_receipt_fixture("unlinked-receipt", "reader", ReceiptStage::Delivered).await;
        let scope = item.core.scope.clone();
        if missing_record {
            let mut content: serde_json::Value =
                serde_json::from_str(row.core.content.as_deref().expect("content")).expect("json");
            content["receipt"] = serde_json::Value::Null;
            row.core.content = Some(content.to_string());
        }
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![item, row.clone()],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("unlinked legacy receipt");
        for _ in 0..2 {
            assert!(
                WorkGraph::from_storage(store.clone()).await.is_err(),
                "unlinked receipt must refuse, missing_record={missing_record}"
            );
            assert!(store.work_metadata_revision(&scope).await.is_err());
            assert_eq!(
                store
                    .get_node(&scope, &row.core.id)
                    .await
                    .expect("unlinked receipt retained"),
                row
            );
        }
    }
}

#[tokio::test]
async fn recipient_add_provenance_survives_self_and_received_filters() {
    use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};
    use hylla_work::ReceiptStage;

    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let parent = work
        .create_card(card("provenance-parent"), &columns())
        .await
        .expect("parent");
    let item = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "recipient-added".into(),
                author: who("reader"),
                body: "added reader".into(),
                to: vec![],
            },
            &[(WorkEdgeKind::On, parent.id.clone())],
        )
        .await
        .expect("entry");
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let mut row = work
        .storage()
        .get_node(&scope, &item.id)
        .await
        .expect("row");
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().expect("payload")).expect("json");
    payload["change"] =
        serde_json::json!({"action": "recipients", "added": ["reader"], "removed": []});
    row.core.content = Some(payload.to_string());
    let at =
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("pin");
    row.version = SnapshotWindow::open(at);
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![row],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("provenance");
    work.record_receipt(&item.id, &who("reader"), ReceiptStage::Received)
        .await
        .expect("received");
    assert_eq!(
        work.recipient_ids_at(&["reader".into()], work.high_water().await.expect("pin"))
            .await
            .expect("provenance remains"),
        vec![item.id]
    );
}

#[tokio::test]
async fn legacy_foreign_receipts_are_validated_before_metadata_cutover() {
    for kind in [WorkNodeKind::Receipt, WorkNodeKind::Comment] {
        for ready in [false, true] {
            assert_legacy_receipt_refused(
                "receipt-corruption",
                "foreign",
                |row| {
                    row.core.kind = kind.as_str().into();
                    if kind == WorkNodeKind::Receipt {
                        let mut payload: serde_json::Value =
                            serde_json::from_str(row.core.content.as_deref().expect("content"))
                                .expect("json");
                        payload["receipt"]["stage"] = serde_json::json!("invalid");
                        row.core.content = Some(payload.to_string());
                    }
                },
                ready,
            )
            .await;
        }
    }
}

fn work_scope() -> hylla_model::Scope {
    hylla_model::Scope::Artifact(
        hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"),
    )
}

/// Stores `content` as the row's next version, as a writer other than `WorkGraph`
/// would leave it, and returns the pin that version opened at.
async fn overwrite_row(
    work: &WorkGraph,
    id: &hylla_model::NodeId,
    content: String,
) -> hylla_model::Snapshot {
    use hylla_model::{ChangeSet, Snapshot, SnapshotWindow};

    let mut row = work
        .storage()
        .get_node(&work_scope(), id)
        .await
        .expect("row");
    let pin =
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("pin");
    row.version = SnapshotWindow::open(pin);
    row.core.content = Some(content);
    work.storage()
        .apply(ChangeSet {
            scope: work_scope(),
            nodes: vec![row],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("stored corruption");
    pin
}

/// The row's stored JSON with `change` applied.
async fn edited_payload(
    work: &WorkGraph,
    id: &hylla_model::NodeId,
    change: impl FnOnce(&mut serde_json::Value),
) -> String {
    let row = work
        .storage()
        .get_node(&work_scope(), id)
        .await
        .expect("row");
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().expect("content")).expect("json");
    change(&mut payload);
    payload.to_string()
}

/// Declares the addressed projection valid over exactly `routes`, so selection reads
/// the routes as a settled projection would and never falls back to the row bodies.
async fn force_addressed_ready(work: &WorkGraph, routes: &[hylla_storage::WorkAddressedRoute]) {
    let state = work
        .storage()
        .work_addressed_projection_state(&work_scope())
        .await
        .expect("state");
    assert!(
        work.storage()
            .publish_work_addressed_routes(&work_scope(), state.generation, routes)
            .await
            .expect("force addressed ready")
    );
}

/// As [`force_addressed_ready`], for the receipt projection.
async fn force_receipt_ready(work: &WorkGraph, routes: &[hylla_storage::WorkReceiptRoute]) {
    let state = work
        .storage()
        .work_receipt_projection_state(&work_scope())
        .await
        .expect("state");
    assert!(
        work.storage()
            .publish_work_receipt_routes(&work_scope(), state.generation, routes)
            .await
            .expect("force receipt ready")
    );
}

/// A route for the row's stored version, carrying the row's stored content.
async fn addressed_route(
    work: &WorkGraph,
    id: &hylla_model::NodeId,
) -> hylla_storage::WorkAddressedRoute {
    let row = work
        .storage()
        .get_node(&work_scope(), id)
        .await
        .expect("row");
    hylla_storage::WorkAddressedRoute {
        node_id: id.clone(),
        version_start: row.version.version_start,
        validation_content: row.core.content.expect("content"),
        recipients: vec!["reader".into()],
    }
}

#[track_caller]
fn assert_corrupt<T>(result: Result<T, WorkError>, expected: &hylla_model::NodeId, case: &str) {
    match result {
        Err(WorkError::Corrupt { id, .. }) if id == *expected => {}
        Err(other) => panic!("{case}: expected Corrupt naming {expected}, got {other:?}"),
        Ok(_) => panic!("{case}: expected Corrupt naming {expected}, the read succeeded"),
    }
}

/// Being already Received takes an item out of the result, but only after its row
/// has been read: a filter that ran first would hide the corruption for good.
#[tokio::test]
async fn corrupt_item_already_received_by_the_reader_fails_loud() {
    use hylla_work::ReceiptStage;

    for ready in [false, true] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let mut input = card("received-corrupt");
        input.to = vec!["reader".into()];
        let item = work.create_card(input, &columns()).await.expect("card");
        work.record_receipt(&item.id, &who("reader"), ReceiptStage::Received)
            .await
            .expect("received");
        assert!(
            work.recipient_ids_at(
                &["reader".into()],
                work.high_water().await.expect("before corruption")
            )
            .await
            .expect("valid selection")
            .is_empty(),
            "the item must be Received before its row breaks"
        );
        let pin = overwrite_row(&work, &item.id, "not a payload".into()).await;
        if ready {
            force_addressed_ready(&work, &[]).await;
            force_receipt_ready(&work, &[]).await;
        }
        assert_corrupt(
            work.recipient_ids_at(&["reader".into()], pin).await,
            &item.id,
            &format!("ready={ready}"),
        );
    }
}

/// Valid JSON is served from the settled route, so only the decoder can refuse it,
/// and a Received filter that ran first would hide the row for good. The accepted
/// arm proves this fixture really is a Received item under ready projections: there
/// the receipt takes the item out, and the rejected arm differs in its edit: it
/// writes a value the decoder refuses.
#[tokio::test]
async fn item_the_decoder_rejects_already_received_by_the_reader_fails_loud() {
    use hylla_work::ReceiptStage;

    for rejected in [false, true] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let mut input = card("received-settled");
        input.to = vec!["reader".into()];
        let item = work.create_card(input, &columns()).await.expect("card");
        work.record_receipt(&item.id, &who("reader"), ReceiptStage::Received)
            .await
            .expect("received");
        let content = edited_payload(&work, &item.id, |payload| {
            if rejected {
                payload["sent_at"] = serde_json::json!("not a time");
            } else {
                payload["body"] = serde_json::json!("edited, still valid");
            }
        })
        .await;
        let pin = overwrite_row(&work, &item.id, content).await;
        let route = addressed_route(&work, &item.id).await;
        force_addressed_ready(&work, &[route]).await;
        force_receipt_ready(&work, &[]).await;

        let selected = work.recipient_ids_at(&["reader".into()], pin).await;
        if rejected {
            assert_corrupt(selected, &item.id, "routed, received, send time invalid");
        } else {
            assert!(
                selected.expect("the row decodes").is_empty(),
                "the reader's own receipt must take the item out"
            );
        }
    }
}

/// Cutover validates every legacy sibling before a reader's own receipt can hide it.
#[tokio::test]
async fn corrupt_sibling_receipt_on_a_received_item_fails_loud() {
    use hylla_work::ReceiptStage;

    for (case, ready, malformed) in [
        ("structural, not ready", false, false),
        ("malformed, not ready", false, true),
        ("malformed, ready", true, true),
    ] {
        for rejected in [false, true] {
            let (store, item, own, own_edge, _fixture_dir) =
                legacy_receipt_fixture("sibling-corrupt", "reader", ReceiptStage::Received).await;
            let (_, _, mut sibling, sibling_edge, _sibling_fixture_dir) =
                legacy_receipt_fixture("sibling-corrupt", "foreign", ReceiptStage::Received).await;
            if rejected {
                if malformed {
                    sibling.core.content = Some("not a payload".into());
                } else {
                    let mut payload: serde_json::Value =
                        serde_json::from_str(sibling.core.content.as_deref().expect("content"))
                            .expect("json");
                    payload["receipt"]["stage"] = serde_json::json!("invalid");
                    sibling.core.content = Some(payload.to_string());
                }
            }
            let scope = item.core.scope.clone();
            let item_id = item.core.id.clone();
            store
                .apply(hylla_model::ChangeSet {
                    scope: scope.clone(),
                    nodes: vec![item, own, sibling.clone()],
                    edges: vec![own_edge, sibling_edge],
                    evict_file_paths: vec![],
                })
                .await
                .expect("legacy siblings");
            let state = store
                .work_receipt_projection_state(&scope)
                .await
                .expect("premigration state");
            assert!(!state.ready, "legacy sibling routes start incomplete");
            if ready {
                assert!(
                    store
                        .publish_work_receipt_routes(&scope, state.generation, &[])
                        .await
                        .expect("ready")
                );
            }
            assert_eq!(
                store
                    .work_receipt_projection_state(&scope)
                    .await
                    .expect("fixture readiness")
                    .ready,
                ready
            );
            for _ in 0..2 {
                let result = WorkGraph::from_storage(store.clone()).await;
                if rejected {
                    assert!(
                        matches!(result, Err(WorkError::Storage(StorageError::WorkNodeCorrupt { id, .. })) if id == sibling.core.id),
                        "{case}: sibling corruption refuses migration and names its source"
                    );
                    assert_eq!(
                        store
                            .get_node(&scope, &sibling.core.id)
                            .await
                            .expect("rollback"),
                        sibling
                    );
                } else {
                    let work = result.expect("valid sibling control");
                    let pin = work.high_water().await.expect("pin");
                    assert!(
                        work.recipient_ids_at(&["reader".into()], pin)
                            .await
                            .expect("own received")
                            .is_empty()
                    );
                    assert_eq!(
                        work.receipts_of(std::slice::from_ref(&item_id))
                            .await
                            .expect("explicit full read")[&item_id]
                            .len(),
                        2
                    );
                }
            }
        }
    }
}

/// `notify: false` keeps an item from being sent, which a later delivery stage
/// decides. Selection must still read the row, or a broken one would never surface.
#[tokio::test]
async fn corrupt_item_that_does_not_notify_fails_loud() {
    use hylla_work::EntryMeta;

    for (case, ready, malformed) in [
        ("structural, not ready", false, false),
        ("malformed, not ready", false, true),
        ("malformed, ready", true, true),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let on = work
            .create_card(card("silent-corrupt"), &columns())
            .await
            .expect("card");
        let item = work
            .create_entry(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "silent-row".into(),
                    author: who("developer"),
                    body: "recorded, not sent".into(),
                    to: vec!["reader".into()],
                },
                &[(WorkEdgeKind::On, on.id.clone())],
                EntryMeta {
                    label: None,
                    notify: Some(false),
                },
            )
            .await
            .expect("silent comment");
        let stored = edited_payload(&work, &item.id, |payload| {
            assert_eq!(
                payload["notify"],
                serde_json::json!(false),
                "the fixture must really be a silent item"
            );
            payload["sent_at"] = serde_json::json!("not a time");
        })
        .await;
        let content = if malformed {
            // Still carries the flag; only the closing brace is gone.
            stored[..stored.len() - 1].to_owned()
        } else {
            stored
        };
        let pin = overwrite_row(&work, &item.id, content).await;
        if ready {
            force_addressed_ready(&work, &[]).await;
            force_receipt_ready(&work, &[]).await;
        }
        assert_corrupt(
            work.recipient_ids_at(&["reader".into()], pin).await,
            &item.id,
            case,
        );
    }
}

/// Selection never reads columns, so a card's column cannot hide a broken row from
/// it. This column is only declared, never marked private: which columns are private
/// lives in settings and applies at delivery, and
/// `corrupt_comment_on_a_private_card_ends_the_poll_naming_the_row` holds that half.
#[tokio::test]
async fn corrupt_comment_on_a_card_in_a_named_column_fails_loud() {
    for ready in [false, true] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let mut input = card("named-column-corrupt");
        input.column = "named".into();
        let on = work
            .create_card(input, &DeclaredColumns::new(["named"]).expect("columns"))
            .await
            .expect("card");
        let item = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "named-column-row".into(),
                    author: who("developer"),
                    body: "comment".into(),
                    to: vec!["reader".into()],
                },
                &[(WorkEdgeKind::On, on.id.clone())],
            )
            .await
            .expect("comment");
        let pin = overwrite_row(&work, &item.id, "not a payload".into()).await;
        if ready {
            force_addressed_ready(&work, &[]).await;
            force_receipt_ready(&work, &[]).await;
        }
        assert_corrupt(
            work.recipient_ids_at(&["reader".into()], pin).await,
            &item.id,
            &format!("ready={ready}"),
        );
    }
}

/// A valid pending comment selects cleanly while its parent card is not addressed to
/// the reader, so the broken parent only shows when the head reads its context. A
/// head built without that row would render the comment against nothing.
#[tokio::test]
async fn corrupt_parent_card_of_a_pending_comment_fails_loud() {
    for (case, ready, malformed) in [
        ("structural, not ready", false, false),
        ("structural, ready", true, false),
        ("malformed, not ready", false, true),
        ("malformed, ready", true, true),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let on = work
            .create_card(card("parent-corrupt"), &columns())
            .await
            .expect("card");
        let item = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "pending-row".into(),
                    author: who("developer"),
                    body: "comment".into(),
                    to: vec!["reader".into()],
                },
                &[(WorkEdgeKind::On, on.id.clone())],
            )
            .await
            .expect("comment");
        let content = if malformed {
            "not a payload".to_owned()
        } else {
            edited_payload(&work, &on.id, |payload| {
                payload["sent_at"] = serde_json::json!("not a time");
            })
            .await
        };
        let pin = overwrite_row(&work, &on.id, content).await;
        if ready {
            let route = addressed_route(&work, &item.id).await;
            force_addressed_ready(&work, &[route]).await;
            force_receipt_ready(&work, &[]).await;
        }
        let selected = work.recipient_ids_at(&["reader".into()], pin).await;
        if malformed {
            // A row that is not JSON cannot say who it is for, so routing keeps it.
            assert_corrupt(selected, &on.id, case);
        } else {
            assert_eq!(
                selected.expect("the parent is not routed to the reader"),
                vec![item.id.clone()],
                "{case}"
            );
        }
        assert_corrupt(
            work.recipient_head_at(&["reader".into()], pin).await,
            &on.id,
            case,
        );
    }
}

/// A ready projection says a row was validated once. These rows parse as JSON and
/// are routed to the reader, so only the decoder can refuse them; a read that trusted
/// the projection would act on a receipt or item the decoder rejects.
#[tokio::test]
async fn settled_rows_the_decoder_rejects_fail_loud_under_a_ready_projection() {
    assert_legacy_receipt_refused(
        "settled-receipt",
        "other",
        |row| {
            let mut payload: serde_json::Value =
                serde_json::from_str(row.core.content.as_deref().expect("content")).expect("json");
            payload["receipt"]["to"] = serde_json::json!("reader");
            row.core.content = Some(payload.to_string());
        },
        true,
    )
    .await;

    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let mut input = card("settled-item");
    input.to = vec!["reader".into()];
    let item = work.create_card(input, &columns()).await.expect("card");
    let content = edited_payload(&work, &item.id, |payload| {
        payload["sent_at"] = serde_json::json!("not a time");
    })
    .await;
    let pin = overwrite_row(&work, &item.id, content).await;
    let route = addressed_route(&work, &item.id).await;
    force_addressed_ready(&work, &[route]).await;
    force_receipt_ready(&work, &[]).await;
    assert_corrupt(
        work.recipient_ids_at(&["reader".into()], pin).await,
        &item.id,
        "routed item with an invalid send time",
    );
}

#[tokio::test]
async fn closed_since_selects_only_the_requested_scope_kind_and_close_interval() {
    use hylla_model::{ArtifactRef, Scope, Snapshot, SnapshotWindow};
    use hylla_test_support::fixtures::{make_changeset, make_node};

    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let artifact = ArtifactRef::new("hylla.work", "main").expect("scope");
    let at = |band| Snapshot::new(band * Snapshot::SCALE);
    let mut rows = Vec::new();
    for (key, kind, close) in [
        ("old", WorkNodeKind::Card, Some(2)),
        ("wanted", WorkNodeKind::Card, Some(3)),
        ("later", WorkNodeKind::Card, Some(4)),
        ("open", WorkNodeKind::Card, None),
        ("comment", WorkNodeKind::Comment, Some(3)),
    ] {
        let mut row = make_node(&artifact, key, at(1).value());
        row.core.kind = kind.as_str().into();
        row.version = match close {
            Some(close) => SnapshotWindow::open(at(1))
                .close(at(close))
                .expect("window"),
            None => SnapshotWindow::open(at(1)),
        };
        rows.push(row);
    }
    let wanted = rows[1].core.id.clone();
    let comment = rows[4].core.id.clone();
    work.storage()
        .apply(make_changeset(Scope::Artifact(artifact), rows))
        .await
        .expect("local windows");
    let foreign = ArtifactRef::new("foreign", "main").expect("foreign scope");
    let mut row = make_node(&foreign, "foreign-card", at(1).value());
    row.core.kind = WorkNodeKind::Card.as_str().into();
    row.version = SnapshotWindow::open(at(1)).close(at(3)).expect("window");
    work.storage()
        .apply(make_changeset(Scope::Artifact(foreign), vec![row]))
        .await
        .expect("foreign window");

    assert_eq!(
        work.closed_since(WorkNodeKind::Card, at(2), at(3))
            .await
            .expect("card closes"),
        vec![wanted]
    );
    assert_eq!(
        work.closed_since(WorkNodeKind::Comment, at(2), at(3))
            .await
            .expect("comment closes"),
        vec![comment]
    );
    assert!(
        work.closed_since(WorkNodeKind::Card, at(3), at(3))
            .await
            .expect("empty interval")
            .is_empty()
    );
}

#[tokio::test]
async fn compact_order_does_not_decode_foreign_order_rows() {
    use hylla_model::{ArtifactRef, Scope};
    use hylla_test_support::fixtures::{make_changeset, make_node};

    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let card = work
        .create_card(card("local"), &columns())
        .await
        .expect("card");
    let pin = work.high_water().await.expect("pin");
    let foreign = ArtifactRef::new("foreign", "main").expect("scope");
    let mut row = make_node(&foreign, "invalid-order", pin.value());
    row.core.kind = WorkNodeKind::Order.as_str().into();
    work.storage()
        .apply(make_changeset(Scope::Artifact(foreign), vec![row]))
        .await
        .expect("foreign order");
    assert_eq!(
        whole_order(&work, pin).await.expect("local order").columns["todo"],
        vec![card.id.clone()]
    );
    let head = work.head_at(pin).await.expect("local head");
    assert_eq!(head.ids_of(WorkNodeKind::Card), vec![card.id]);
    assert!(head.ids_of(WorkNodeKind::Order).is_empty());
}

#[tokio::test]
async fn pinned_head_excludes_foreign_edges_between_local_endpoints() {
    use futures::TryStreamExt;
    use hylla_model::{ArtifactRef, EdgeQuery, Scope};
    use hylla_test_support::fixtures::make_changeset;

    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = work.create_card(card("a"), &columns()).await.expect("a");
    let b = work.create_card(card("b"), &columns()).await.expect("b");
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "scope-question".into(),
                author: who("orch"),
                body: "question".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .expect("question");
    let mut edge = work
        .storage()
        .edges(EdgeQuery {
            from: Some(question.id.clone()),
            ..EdgeQuery::default()
        })
        .try_collect::<Vec<_>>()
        .await
        .expect("local edge")
        .remove(0);
    let foreign = Scope::Artifact(ArtifactRef::new("foreign", "main").expect("scope"));
    edge.scope = foreign.clone();
    edge.to = b.id.clone();
    let mut changes = make_changeset(foreign, Vec::new());
    changes.edges.push(edge);
    work.storage().apply(changes).await.expect("foreign edge");

    let head = work.head().await.expect("head");
    assert_eq!(
        head.sources_into(&a.id, WorkEdgeKind::On),
        vec![question.id.clone()]
    );
    assert!(head.sources_into(&b.id, WorkEdgeKind::On).is_empty());
    let edges = head.edges_from(&question.id).expect("outgoing");
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].to, a.id);
}

#[tokio::test]
async fn high_water_moves_on_every_write_from_any_handle_and_on_nothing_else() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let other = open(&dir).await;
    let mut seen = vec![work.high_water().await.expect("mark")];
    let mut moved = |label: &str, now: hylla_model::Snapshot| {
        assert!(
            seen.iter().all(|s| *s < now),
            "{label}: {now:?} is not past {seen:?}"
        );
        seen.push(now);
    };
    let a = work.create_card(card("a"), &columns()).await.expect("card");
    moved("create", work.high_water().await.expect("mark"));
    let a = other
        .move_card(&a, who("mover"), "doing", &columns())
        .await
        .expect("move");
    moved(
        "move from another handle",
        work.high_water().await.expect("mark"),
    );
    let still = work.high_water().await.expect("mark");
    assert_eq!(other.high_water().await.expect("mark"), still);
    assert_eq!(
        work.high_water().await.expect("mark"),
        still,
        "reads move nothing"
    );
    work.delete_card(&a).await.expect("delete");
    moved(
        "a delete, which only closes",
        work.high_water().await.expect("mark"),
    );
}

#[tokio::test]
async fn head_is_the_graph_at_one_write_and_a_later_write_does_not_reach_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = work.create_card(card("a"), &columns()).await.expect("card");
    let b = work.create_card(card("b"), &columns()).await.expect("card");
    let q = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "q".into(),
                author: who("orch"),
                body: "which?".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .expect("question");

    let head = work.head().await.expect("head");
    assert_eq!(head.at(), work.high_water().await.expect("mark"));
    let mut cards = vec![a.id.clone(), b.id.clone()];
    cards.sort_by(|x, y| x.as_str().cmp(y.as_str()));
    assert_eq!(head.ids_of(WorkNodeKind::Card), cards);
    assert_eq!(
        head.sources_into(&a.id, WorkEdgeKind::On),
        std::slice::from_ref(&q.id)
    );
    assert_eq!(head.key(&a.id).expect("key"), "a");
    assert_eq!(head.node(&q.id).expect("question").body, "which?");

    // A delete that follows the view: the view still holds the card and its thread
    // as they stood; the next view holds neither.
    work.delete_card(&a).await.expect("delete");
    assert_eq!(
        head.sources_into(&a.id, WorkEdgeKind::On),
        std::slice::from_ref(&q.id)
    );
    assert!(head.node(&a.id).is_ok());
    let next = work.head().await.expect("head");
    assert!(next.at() > head.at());
    assert_eq!(next.ids_of(WorkNodeKind::Card), std::slice::from_ref(&b.id));
    assert!(next.sources_into(&a.id, WorkEdgeKind::On).is_empty());
    assert!(
        matches!(
            next.node(&q.id),
            Err(WorkError::Storage(StorageError::NodeNotFound { id, .. })) if id == q.id
        ),
        "a closed row reads as not found, as a lone read of it would"
    );
}

#[tokio::test]
async fn refresh_preserves_its_pin_updates_versions_and_removes_both_edge_directions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = work.create_card(card("a"), &columns()).await.expect("card");
    let mut retained = work.head().await.expect("initial head");
    assert_eq!(
        retained.node(&a.id).expect("cached card").column.as_deref(),
        Some("todo")
    );
    let initial = retained.at();
    assert_eq!(retained.refresh(&work, initial).await.expect("same pin"), 0);
    assert_eq!(
        retained
            .refresh(&work, hylla_model::Snapshot::new(0))
            .await
            .expect("older pin"),
        0
    );
    assert_eq!(retained.at(), initial);

    let moved = work
        .move_card(&a, who("mover"), "doing", &columns())
        .await
        .expect("move");
    let q = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "refresh-question".into(),
                author: who("orch"),
                body: "which?".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .expect("question");
    let pin = work.high_water().await.expect("captured mark");
    let late = work
        .create_card(card("later"), &columns())
        .await
        .expect("later card");
    let late_question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "later-question".into(),
                author: who("orch"),
                body: "outside captured pin".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, late.id.clone())],
        )
        .await
        .expect("later question");
    use futures::TryStreamExt;
    use hylla_model::{ArtifactRef, EdgeQuery, NodeQuery, Scope, SnapshotPredicate};
    let scope = Scope::Artifact(ArtifactRef {
        artifact_id: "hylla.work".into(),
        branch: "main".into(),
    });
    let mut counts = Vec::new();
    for predicate in [
        SnapshotPredicate::After(initial),
        SnapshotPredicate::ClosedAfter(initial),
    ] {
        counts.push(
            work.storage()
                .nodes(NodeQuery {
                    scope: Some(scope.clone()),
                    snapshot: Some(predicate),
                    ..NodeQuery::default()
                })
                .try_collect::<Vec<_>>()
                .await
                .expect("node windows")
                .len(),
        );
        counts.push(
            work.storage()
                .edges(EdgeQuery {
                    scope: Some(scope.clone()),
                    snapshot: Some(predicate),
                    ..EdgeQuery::default()
                })
                .try_collect::<Vec<_>>()
                .await
                .expect("edge windows")
                .len(),
        );
    }
    let read = retained.refresh(&work, pin).await.expect("refresh");
    assert_eq!(
        read,
        counts.into_iter().sum::<usize>(),
        "all four fetched streams counted exactly"
    );
    assert!(retained.sources_into(&late.id, WorkEdgeKind::On).is_empty());
    assert!(
        retained
            .edges_from(&late_question.id)
            .expect("future edge")
            .is_empty()
    );
    assert_eq!(retained.at(), pin);
    assert_eq!(
        retained.node(&a.id).expect("new version").column.as_deref(),
        Some("doing")
    );
    assert_eq!(retained.node(&q.id).expect("question").body, "which?");
    assert!(matches!(
        retained.node(&late.id),
        Err(WorkError::Storage(StorageError::NodeNotFound { .. }))
    ));
    assert_eq!(
        retained.sources_into(&a.id, WorkEdgeKind::On),
        vec![q.id.clone()]
    );
    assert!(
        retained
            .edges_from(&q.id)
            .expect("outgoing")
            .iter()
            .any(|edge| edge.kind == WorkEdgeKind::On && edge.to == a.id)
    );

    let through_late = work.high_water().await.expect("later mark");
    retained
        .refresh(&work, through_late)
        .await
        .expect("include later");
    assert_eq!(
        retained.node(&late.id).expect("later included").title,
        late.title
    );
    work.delete_card(&moved)
        .await
        .expect("delete card and question");
    let deleted = work.high_water().await.expect("delete mark");
    // The delete closes the card, its question and the question's edge, and
    // it mints an empty draft for the card's comment and for the question's
    // answer and closes both: those rows are what refuses the delete when a
    // first draft lands while it runs. Each draft is read once opened and
    // once closed.
    let mut opened = Vec::new();
    let mut closed = Vec::new();
    for (predicate, rows) in [
        (SnapshotPredicate::After(through_late), &mut opened),
        (SnapshotPredicate::ClosedAfter(through_late), &mut closed),
    ] {
        *rows = work
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(predicate),
                ..NodeQuery::default()
            })
            .try_collect::<Vec<_>>()
            .await
            .expect("node windows");
    }
    let edge_rows = |predicate| {
        work.storage()
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(predicate),
                ..EdgeQuery::default()
            })
            .try_collect::<Vec<_>>()
    };
    let opened_edges = edge_rows(SnapshotPredicate::After(through_late))
        .await
        .expect("opened edges");
    let closed_edges = edge_rows(SnapshotPredicate::ClosedAfter(through_late))
        .await
        .expect("closed edges");
    let drafts_for = |rows: &[hylla_model::Node]| {
        let mut drafts: Vec<(String, Option<String>, bool)> = rows
            .iter()
            .filter(|row| WorkNodeKind::of_id(&row.core.id) == Some(WorkNodeKind::Draft))
            .map(|row| {
                let payload: serde_json::Value =
                    serde_json::from_str(row.core.content.as_deref().expect("draft content"))
                        .expect("draft payload");
                let record: hylla_work::DraftRecord =
                    serde_json::from_value(payload["draft"].clone()).expect("draft record");
                (
                    record.card.as_str().to_owned(),
                    record.question.map(|q| q.as_str().to_owned()),
                    record.cleared,
                )
            })
            .collect();
        drafts.sort();
        drafts
    };
    let mut minted = vec![
        (a.id.as_str().to_owned(), None, true),
        (
            a.id.as_str().to_owned(),
            Some(q.id.as_str().to_owned()),
            true,
        ),
    ];
    minted.sort();
    assert_eq!(
        drafts_for(&opened),
        minted,
        "the delete mints two empty drafts"
    );
    assert_eq!(opened.len(), 2, "and opens nothing else: {opened:?}");
    assert_eq!(drafts_for(&closed), minted, "and closes both");
    let mut closed_ids: Vec<&str> = closed
        .iter()
        .filter(|row| WorkNodeKind::of_id(&row.core.id) != Some(WorkNodeKind::Draft))
        .map(|row| row.core.id.as_str())
        .collect();
    closed_ids.sort_unstable();
    let mut thread = vec![a.id.as_str(), q.id.as_str()];
    thread.sort_unstable();
    assert_eq!(closed_ids, thread, "the card and its question close");
    assert!(opened_edges.is_empty(), "{opened_edges:?}");
    assert_eq!(
        closed_edges
            .iter()
            .map(|edge| (edge.from.as_str(), edge.to.as_str()))
            .collect::<Vec<_>>(),
        vec![(q.id.as_str(), a.id.as_str())],
        "the question's edge onto the card closes"
    );
    assert_eq!(
        retained
            .refresh(&work, deleted)
            .await
            .expect("close windows"),
        opened.len() + closed.len() + opened_edges.len() + closed_edges.len(),
        "every row the delete opened or closed is read once"
    );
    assert!(retained.sources_into(&a.id, WorkEdgeKind::On).is_empty());
    assert!(
        retained
            .edges_from(&q.id)
            .expect("closed outgoing")
            .is_empty()
    );
    for id in [&a.id, &q.id] {
        assert!(matches!(
            retained.node(id),
            Err(WorkError::Storage(StorageError::NodeNotFound { .. }))
        ));
    }
    let fresh = work.head_at(deleted).await.expect("reference head");
    for kind in [
        WorkNodeKind::Card,
        WorkNodeKind::Question,
        WorkNodeKind::Comment,
    ] {
        assert_eq!(retained.ids_of(kind), fresh.ids_of(kind));
    }
    assert_eq!(retained.at(), fresh.at());
}

#[tokio::test]
async fn refresh_keeps_rows_closed_after_its_pin_then_removes_them_at_the_close() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = work.create_card(card("a"), &columns()).await.expect("card");
    let q = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "closing-question".into(),
                author: who("orch"),
                body: "keep until close".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .expect("question");
    let mut retained = work.head().await.expect("initial head");
    let opened_before_pin = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "closing-comment".into(),
                author: who("orch"),
                body: "opened before pin, closes later".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .expect("comment");
    let keep = work
        .create_card(card("keep"), &columns())
        .await
        .expect("other card");
    let pin = work.high_water().await.expect("before deletion");
    work.delete_card(&a).await.expect("delete");
    let closed = work.high_water().await.expect("close mark");

    retained
        .refresh(&work, pin)
        .await
        .expect("refresh before close");
    let historical = work.head_at(pin).await.expect("historical reference");
    for head in [&retained, &historical] {
        assert_eq!(
            head.node(&q.id).expect("question still visible").body,
            "keep until close"
        );
        let mut incoming = head.sources_into(&a.id, WorkEdgeKind::On);
        incoming.sort();
        let mut expected = vec![q.id.clone(), opened_before_pin.id.clone()];
        expected.sort();
        assert_eq!(incoming, expected);
        assert_eq!(
            head.node(&opened_before_pin.id)
                .expect("comment before close")
                .body,
            "opened before pin, closes later"
        );
        assert!(
            head.edges_from(&q.id)
                .expect("question edge")
                .iter()
                .any(|edge| edge.to == a.id)
        );
        assert_eq!(
            head.ids_of(WorkNodeKind::Card),
            historical.ids_of(WorkNodeKind::Card)
        );
    }
    retained
        .refresh(&work, closed)
        .await
        .expect("refresh at close");
    assert_eq!(retained.ids_of(WorkNodeKind::Card), vec![keep.id]);
    assert!(retained.ids_of(WorkNodeKind::Question).is_empty());
    assert!(retained.sources_into(&a.id, WorkEdgeKind::On).is_empty());
    assert!(retained.edges_from(&q.id).expect("closed edge").is_empty());
}

#[tokio::test]
async fn refresh_excludes_a_node_and_edge_created_and_closed_between_pins() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let keep = work
        .create_card(card("keep"), &columns())
        .await
        .expect("kept card");
    let mut retained = work.head().await.expect("initial head");
    let transient = work
        .create_card(card("transient"), &columns())
        .await
        .expect("transient card");
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "transient-question".into(),
                author: who("orch"),
                body: "closed between polls".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, transient.id.clone())],
        )
        .await
        .expect("transient question");
    work.delete_card(&transient)
        .await
        .expect("close transient rows");
    let closed = work.high_water().await.expect("close mark");
    retained
        .refresh(&work, closed)
        .await
        .expect("refresh across lifetime");
    assert_eq!(retained.ids_of(WorkNodeKind::Card), vec![keep.id]);
    assert!(retained.ids_of(WorkNodeKind::Question).is_empty());
    assert!(
        retained
            .sources_into(&transient.id, WorkEdgeKind::On)
            .is_empty()
    );
    assert!(
        retained
            .edges_from(&question.id)
            .expect("no transient edge")
            .is_empty()
    );
    for id in [&transient.id, &question.id] {
        assert!(matches!(
            retained.node(id),
            Err(WorkError::Storage(StorageError::NodeNotFound { .. }))
        ));
    }
    assert_eq!(retained.at(), closed);
}

#[tokio::test]
async fn refresh_does_not_reread_closed_history_before_its_pin() {
    let dir = tempfile::tempdir().expect("directory");
    let work = open(&dir).await;
    let old = work
        .create_card(card("old-history"), &columns())
        .await
        .expect("old");
    work.move_card(&old, who("mover"), "doing", &columns())
        .await
        .expect("move");
    let mut retained = work.head().await.expect("after move");
    let keep = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "new-only".into(),
                author: who("orch"),
                body: "one new row".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("new");
    let at = work.high_water().await.expect("pin");
    assert_eq!(retained.refresh(&work, at).await.expect("refresh"), 1);
    assert_eq!(retained.ids_of(WorkNodeKind::Card), vec![old.id.clone()]);
    assert_eq!(retained.ids_of(WorkNodeKind::Comment), vec![keep.id]);
    assert_eq!(
        retained
            .node(&old.id)
            .expect("current old")
            .column
            .as_deref(),
        Some("doing")
    );
}

#[tokio::test]
async fn refresh_does_not_read_foreign_scope_windows() {
    use futures::TryStreamExt;
    use hylla_model::{ArtifactRef, EdgeQuery, Scope, Snapshot};
    use hylla_test_support::fixtures::{make_changeset, make_node};

    let dir = tempfile::tempdir().expect("directory");
    let work = open(&dir).await;
    let a = work
        .create_card(card("local"), &columns())
        .await
        .expect("card");
    let q = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "local-question".into(),
                author: who("orch"),
                body: "local".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .expect("question");
    let mut retained = work.head().await.expect("initial");
    let old = retained.at();
    let pin = Snapshot::new(old.value() + Snapshot::SCALE * 3);
    let foreign = ArtifactRef {
        artifact_id: "foreign".into(),
        branch: "main".into(),
    };
    let mut first = make_node(&foreign, "first", old.value() + Snapshot::SCALE);
    let second = make_node(&foreign, "second", old.value() + Snapshot::SCALE);
    let mut edge = work
        .storage()
        .edges(EdgeQuery {
            from: Some(q.id.clone()),
            ..EdgeQuery::default()
        })
        .try_collect::<Vec<_>>()
        .await
        .expect("edge")
        .remove(0);
    edge.scope = Scope::Artifact(foreign.clone());
    edge.from = first.core.id.clone();
    edge.to = second.core.id.clone();
    edge.version = hylla_model::SnapshotWindow::open(first.version.version_start)
        .close(Snapshot::new(old.value() + Snapshot::SCALE * 2))
        .expect("closed edge");
    first.version = edge.version;
    let mut changes = make_changeset(Scope::Artifact(foreign), vec![first, second]);
    changes.edges.push(edge);
    work.storage()
        .apply(changes)
        .await
        .expect("foreign windows");
    assert_eq!(retained.refresh(&work, pin).await.expect("refresh"), 0);
    assert_eq!(retained.ids_of(WorkNodeKind::Card), vec![a.id.clone()]);
    assert_eq!(retained.ids_of(WorkNodeKind::Question), vec![q.id.clone()]);
    assert!(retained.ids_of(WorkNodeKind::Run).is_empty());
    assert_eq!(retained.sources_into(&a.id, WorkEdgeKind::On), vec![q.id]);
}

#[tokio::test]
async fn refresh_closing_one_edge_preserves_parallel_ownership_in_both_maps() {
    use futures::TryStreamExt;
    use hylla_model::{ArtifactRef, ChangeSet, EdgeQuery, Scope, Snapshot};

    let dir = tempfile::tempdir().expect("directory");
    let work = open(&dir).await;
    let a = work
        .create_card(card("edge-a"), &columns())
        .await
        .expect("a");
    let b = work
        .create_card(card("edge-b"), &columns())
        .await
        .expect("b");
    let q = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "parallel-question".into(),
                author: who("orch"),
                body: "two ownership edges".into(),
                to: Vec::new(),
            },
            &[
                (WorkEdgeKind::On, a.id.clone()),
                (WorkEdgeKind::On, b.id.clone()),
            ],
        )
        .await
        .expect("question");
    let mut retained = work.head().await.expect("initial head");
    let scope = Scope::Artifact(ArtifactRef {
        artifact_id: "hylla.work".into(),
        branch: "main".into(),
    });
    let mut edges: Vec<_> = work
        .storage()
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            from: Some(q.id.clone()),
            to: Some(a.id.clone()),
            ..EdgeQuery::default()
        })
        .try_collect()
        .await
        .expect("owned edge");
    assert_eq!(edges.len(), 1);
    let close = Snapshot::new(retained.at().value() + Snapshot::SCALE);
    edges[0].version = edges[0].version.close(close).expect("close edge");
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: Vec::new(),
            edges,
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("close exactly one edge");
    assert_eq!(retained.refresh(&work, close).await.expect("refresh"), 1);
    assert!(retained.sources_into(&a.id, WorkEdgeKind::On).is_empty());
    assert_eq!(
        retained.sources_into(&b.id, WorkEdgeKind::On),
        vec![q.id.clone()]
    );
    let outgoing = retained.edges_from(&q.id).expect("outgoing");
    assert_eq!(outgoing.len(), 1);
    assert_eq!(outgoing[0].to, b.id);
    assert_eq!(outgoing[0].kind, WorkEdgeKind::On);
}

#[tokio::test]
async fn compact_card_facts_match_pinned_activity_without_mapping_thread_payloads() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = work.create_card(card("a"), &columns()).await.expect("card");
    let b = work.create_card(card("b"), &columns()).await.expect("card");
    let initial = work.head().await.expect("initial reference");
    let first = initial
        .version(&a.id)
        .expect("first version")
        .window
        .version_start;
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "facts-question".into(),
                author: who("orch"),
                body: "activity without payload".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .expect("question");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Answer,
            key: "facts-answer".into(),
            author: who("orch"),
            body: "answer activity".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::Answers, question.id)],
    )
    .await
    .expect("answer");
    let pin = work.high_water().await.expect("pin");
    let reference = work.head_at(pin).await.expect("pinned reference");
    work.move_card(&b, who("mover"), "doing", &columns())
        .await
        .expect("later move");
    let scope = work
        .storage()
        .get_node(
            &hylla_model::Scope::Artifact(hylla_model::ArtifactRef {
                artifact_id: "hylla.work".into(),
                branch: "main".into(),
            }),
            &a.id,
        )
        .await
        .expect("target scope")
        .core
        .scope;
    let before = work.reader_payload_row_count().expect("observer");
    let facts = work
        .storage()
        .work_card_facts_of(
            &scope,
            &hylla_storage::WorkCardSelection::IdsStarting(String::new()),
            pin,
        )
        .await
        .expect("compact facts");
    assert_eq!(
        work.reader_payload_row_count(),
        Some(before),
        "compact facts map no full payloads"
    );
    assert_eq!(facts.len(), 2);
    let before_order = work.reader_payload_row_count().expect("observer");
    let compact_order = whole_order(&work, pin).await.expect("compact board order");
    assert_eq!(
        work.board_order_from_facts_at(&facts, pin)
            .await
            .expect("reused facts order"),
        compact_order
    );
    assert_eq!(
        work.reader_payload_row_count(),
        Some(before_order),
        "no order rows means no full payloads"
    );
    let created = work
        .first_versions(WorkNodeKind::Card)
        .await
        .expect("first versions");
    assert_eq!(
        compact_order,
        reference.board_order(&created).expect("reference order")
    );
    assert_eq!(
        reference
            .board_order_from_facts(&facts)
            .expect("compact order"),
        compact_order
    );
    for fact in &facts {
        let expected = reference.node(&fact.id).expect("reference card");
        assert_eq!(fact.key, reference.key(&fact.id).expect("key"));
        assert_eq!(fact.column, expected.column);
        assert_eq!(fact.archived, expected.archived);
        assert_eq!(fact.pinned, expected.pinned);
        assert_eq!(
            fact.thread_latest,
            reference.thread_latest(&fact.id).expect("activity")
        );
        assert_eq!(
            fact.current_start,
            reference
                .version(&fact.id)
                .expect("version")
                .window
                .version_start
        );
    }
    assert_eq!(
        facts
            .iter()
            .find(|fact| fact.id == a.id)
            .expect("a")
            .first_start,
        first
    );
}

#[tokio::test]
async fn compact_order_preserves_manual_placement_and_later_activity() {
    use hylla_work::{BoardChange, CardChange, ChangeLine, OrderWrite};

    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = work.create_card(card("a"), &columns()).await.expect("a");
    let b = work.create_card(card("b"), &columns()).await.expect("b");
    work.change_card(
        &a,
        CardChange::default(),
        vec![OrderWrite {
            column: "todo".into(),
            read: None,
            cards: vec![a.id.clone(), b.id.clone()],
        }],
        ChangeLine {
            author: who("orch"),
            body: "Placed".into(),
            change: BoardChange::Reordered {
                column: "todo".into(),
                position: 0,
            },
            to: Vec::new(),
        },
        &columns(),
    )
    .await
    .expect("manual placement");
    let placed = work.high_water().await.expect("placed pin");
    let order = whole_order(&work, placed)
        .await
        .expect("compact placed order");
    assert_eq!(order.columns["todo"], vec![a.id.clone(), b.id.clone()]);
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "activity".into(),
            author: who("orch"),
            body: "new activity".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, b.id.clone())],
    )
    .await
    .expect("comment");
    let active = work.high_water().await.expect("active pin");
    let before = work.reader_payload_row_count().expect("observer");
    let order = whole_order(&work, active)
        .await
        .expect("compact active order");
    assert_eq!(
        work.reader_payload_row_count(),
        Some(before + 1),
        "only manual order payload is mapped"
    );
    assert_eq!(order.columns["todo"], vec![b.id.clone(), a.id.clone()]);
    assert_eq!(
        whole_order(&work, placed).await.expect("old pin").columns["todo"],
        vec![a.id.clone(), b.id.clone()]
    );
    let head = work.head_at(active).await.expect("reference");
    let created = work
        .first_versions(WorkNodeKind::Card)
        .await
        .expect("origins");
    assert_eq!(order, head.board_order(&created).expect("reference order"));
    work.change_card(
        &b,
        CardChange::default(),
        vec![OrderWrite {
            column: "todo".into(),
            read: head.order_node("todo").expect("order row"),
            cards: vec![a.id.clone(), b.id.clone()],
        }],
        ChangeLine {
            author: who("orch"),
            body: "Placed again".into(),
            change: BoardChange::Reordered {
                column: "todo".into(),
                position: 1,
            },
            to: Vec::new(),
        },
        &columns(),
    )
    .await
    .expect("later placement");
    assert_eq!(
        whole_order(&work, active).await.expect("historical order"),
        order
    );
}

/// A run's card holds its column in its body. Read here and not through a tool,
/// because `hylla_board_get` and `hylla_card_get` give a run's card no position.
#[tokio::test]
async fn the_order_around_a_run_card_is_the_column_its_body_names() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let older = work
        .create_card(card("older"), &columns())
        .await
        .expect("older");
    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "a-run".into(),
                author: who("orch"),
                body: "wf".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    let step = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: "a-step".into(),
                author: who("orch"),
                body: "todo".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::StepOf, run.id)],
        )
        .await
        .expect("step card");
    let newer = work
        .create_card(card("newer"), &columns())
        .await
        .expect("newer");
    let at = work.high_water().await.expect("pin");
    let named = work
        .card_facts_of_at(std::slice::from_ref(&step.id), at)
        .await
        .expect("the run card's facts");
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].column, None);
    assert_eq!(named[0].step_column.as_deref(), Some("todo"));

    let order = work
        .board_order_around_at(
            &named,
            &hylla_work::settings_request::DecisionsAhead::default(),
            at,
        )
        .await
        .expect("the order around the card");
    assert_eq!(order.position("todo", &step.id), Some(1), "{order:?}");
    assert_eq!(
        order.columns["todo"],
        vec![newer.id.clone(), step.id.clone(), older.id.clone()]
    );
    assert_eq!(
        order,
        whole_order(&work, at).await.expect("the whole board")
    );
}

#[tokio::test]
async fn targeted_thread_head_ignores_unrelated_discussion_growth() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let target = work
        .create_card(card("target"), &columns())
        .await
        .expect("target");
    let other = work
        .create_card(card("other"), &columns())
        .await
        .expect("other");
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "target-question".into(),
                author: who("orch"),
                body: "target body".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, target.id.clone())],
        )
        .await
        .expect("question");
    let pin = work.high_water().await.expect("pin");
    let before = work.reader_payload_row_count().expect("observer");
    let first = work
        .card_thread_head_at(&target.id, pin)
        .await
        .expect("target thread");
    let read = work.reader_payload_row_count().expect("observer") - before;
    assert_eq!(read, 2);
    assert_eq!(
        first.sources_into(&target.id, WorkEdgeKind::On),
        vec![question.id.clone()]
    );
    for n in 0..24 {
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: format!("unrelated-{n}"),
                author: who("orch"),
                body: "unrelated body".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, other.id.clone())],
        )
        .await
        .expect("unrelated comment");
    }
    let before = work.reader_payload_row_count().expect("observer");
    let next = work
        .card_thread_head_at(&target.id, work.high_water().await.expect("next pin"))
        .await
        .expect("target thread");
    assert_eq!(
        work.reader_payload_row_count().expect("observer") - before,
        read
    );
    assert_eq!(
        next.node(&question.id).expect("question").body,
        "target body"
    );
    assert!(next.node(&other.id).is_err());
}

#[tokio::test]
async fn targeted_thread_retains_follow_up_context_without_its_other_discussion() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let target = work
        .create_card(card("target"), &columns())
        .await
        .expect("target");
    let other = work
        .create_card(card("other"), &columns())
        .await
        .expect("other");
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "original".into(),
                author: who("orch"),
                body: "original question".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, target.id.clone())],
        )
        .await
        .expect("question");
    let answer = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Answer,
                key: "original-answer".into(),
                author: who("responder"),
                body: "answer belongs in the target thread".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::Answers, question.id.clone())],
        )
        .await
        .expect("answer");
    let answer_receipt = work
        .record_receipt(
            &answer.id,
            &who("responder"),
            hylla_work::ReceiptStage::Delivered,
        )
        .await
        .expect("answer receipt");
    let recipient_head = work
        .recipient_items_head_at(
            vec![question.id.clone()],
            work.high_water().await.expect("pin"),
        )
        .await
        .expect("recipient view");
    assert!(
        recipient_head.node(&answer.id).is_err(),
        "an unaddressed answer is not a delivery candidate or its support"
    );
    let follow = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "follow".into(),
                author: who("orch"),
                body: "follow-up elsewhere".into(),
                to: Vec::new(),
            },
            &[
                (WorkEdgeKind::On, other.id.clone()),
                (WorkEdgeKind::CausedBy, question.id.clone()),
            ],
        )
        .await
        .expect("follow-up");
    let support_follow = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "support-follow".into(),
                author: who("orch"),
                body: "not part of the rendered question's follow-ups".into(),
                to: Vec::new(),
            },
            &[
                (WorkEdgeKind::On, other.id.clone()),
                (WorkEdgeKind::CausedBy, follow.id.clone()),
            ],
        )
        .await
        .expect("support-only follow-up");
    let unrelated = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "other-comment".into(),
                author: who("orch"),
                body: "not needed".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, other.id.clone())],
        )
        .await
        .expect("unrelated");
    let head = work
        .card_thread_head_at(&target.id, work.high_water().await.expect("pin"))
        .await
        .expect("target view");
    assert_eq!(
        head.sources_into(&question.id, WorkEdgeKind::CausedBy),
        vec![follow.id.clone()]
    );
    assert_eq!(
        head.node(&follow.id).expect("follow-up kind").kind,
        WorkNodeKind::Question
    );
    assert_eq!(
        head.node(&answer.id).expect("target answer").body,
        "answer belongs in the target thread"
    );
    assert!(
        head.node(&support_follow.id).is_err(),
        "a support-only question does not expand its follow-ups"
    );
    let receipts = head.receipts_of(&answer.id).expect("answer metadata");
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].id, answer_receipt.node.id);
    assert!(head.node(&other.id).is_ok(), "ownership context exists");
    assert!(
        head.node(&unrelated.id).is_err(),
        "support card discussion stays out"
    );
}

#[tokio::test]
async fn an_empty_graph_has_an_empty_head() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let head = work.head().await.expect("head");
    assert!(head.ids_of(WorkNodeKind::Card).is_empty());
    assert_eq!(head.at().value(), 0);
}
