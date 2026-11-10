//! Header drift must be visible through Work's public graph reader, not a second
//! call to the storage projection's own reconstruction code.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;
use std::sync::Arc;

use hylla_model::{ArtifactRef, NodeId, NodeIdBuilder, Scope, Snapshot, work_order_key};
use hylla_storage::{WorkBoardHeader, WorkBoardHeaderFeed};
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardChange, CardChange, ChangeLine, DeclaredColumns,
    NewCard, NewWorkNode, OrderWrite, WorkEdgeKind, WorkGraph, WorkHead, WorkNodeKind,
};

const COLUMN: &str = "Review%/needs:eyes";

fn scope() -> Scope {
    Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap())
}

fn who(name: &str) -> Author {
    Author::new(name).unwrap()
}

fn card(key: &str) -> NewCard {
    NewCard {
        key: key.into(),
        author: who("maker"),
        title: format!("Card {key}"),
        column: COLUMN.into(),
        body: "Card body".into(),
        to: Vec::new(),
    }
}

fn entry(kind: WorkNodeKind, key: &str) -> NewWorkNode {
    NewWorkNode {
        kind,
        key: key.into(),
        author: who("writer"),
        body: format!("Thread {key}"),
        to: Vec::new(),
    }
}

fn line(change: BoardChange) -> ChangeLine {
    ChangeLine {
        author: who("editor"),
        body: "A board change".into(),
        change,
        to: Vec::new(),
    }
}

async fn fixture() -> (Arc<SqliteStorage>, WorkGraph, DeclaredColumns) {
    let settings = hylla_settings::SettingsDb::open_in_memory().await.unwrap();
    let storage = Arc::new(
        SqliteStorage::open_in_memory()
            .await
            .unwrap()
            .with_board_header_settings(settings.board_header_participant())
            .unwrap(),
    );
    let work = WorkGraph::from_storage(storage.clone()).await.unwrap();
    let columns = DeclaredColumns::new([COLUMN, "Done"]).unwrap();
    (storage, work, columns)
}

async fn feed(storage: &SqliteStorage, after: Option<i64>) -> WorkBoardHeaderFeed {
    storage
        .work_board_header_feed(&scope(), after)
        .await
        .unwrap()
}

fn file_count(head: &WorkHead, id: &NodeId) -> i64 {
    i64::try_from(head.attachments_of(id).unwrap().len()).unwrap()
}

/// Membership comes from the decoded graph, never from the headers being checked.
async fn assert_current_headers(storage: &SqliteStorage, work: &WorkGraph, stage: &str) {
    let head = work.head().await.unwrap();
    let first = work.first_versions(WorkNodeKind::Card).await.unwrap();
    let order = head.board_order(&first).unwrap();
    let current = feed(storage, None).await;
    assert_eq!(current.graph_pin, head.at(), "{stage}: graph_pin");
    let by_id: BTreeMap<_, _> = current
        .headers
        .iter()
        .map(|h| (h.card_id.clone(), h))
        .collect();
    assert_eq!(
        by_id.len(),
        current.headers.len(),
        "{stage}: duplicate headers"
    );
    assert_eq!(
        by_id.keys().cloned().collect::<Vec<_>>(),
        head.ids_of(WorkNodeKind::Card),
        "{stage}: complete current card membership"
    );
    for id in head.ids_of(WorkNodeKind::Card) {
        let header = by_id[&id];
        let now = head.version(&id).unwrap();
        let born = &first[&id];
        macro_rules! field {
            ($name:ident, $expected:expr) => {
                assert_eq!(
                    header.$name,
                    $expected,
                    "{}: {} {}",
                    stage,
                    id,
                    stringify!($name)
                );
            };
        }
        field!(card_id, now.node.id);
        field!(uuid, born.node.uuid.to_string());
        field!(card_version, now.node.uuid.to_string());
        field!(title, now.node.title);
        field!(column_name, head.column_of(&id).unwrap());
        field!(author, born.node.author.as_str());
        field!(pinned, now.node.pinned);
        field!(archived, now.node.archived);
        field!(deleted, false);
        field!(kind, now.node.card_kind);
        field!(colour, now.node.colour);
        field!(created_seq, born.window.version_start);
        field!(updated_seq, head.thread_latest(&id).unwrap());
        field!(
            activity_seq,
            head.active_at(&id, born.window.version_start).unwrap()
        );
        field!(touched_seq, head.card_touched(&id).unwrap());
        let edges = head.edges_from(&id).unwrap();
        let parent = edges
            .iter()
            .find(|e| e.kind == WorkEdgeKind::ChildOf)
            .map(|e| e.to.clone());
        field!(parent_id, parent);
        let run = edges
            .iter()
            .find(|e| e.kind == WorkEdgeKind::StepOf)
            .map(|e| e.to.clone());
        assert!(
            run.is_none(),
            "{stage}: this fixture uses free board cards, not run steps"
        );
        field!(run_id, None::<NodeId>);
        field!(step_key, None::<String>);

        let mut comments = 0;
        let mut unanswered = 0;
        let mut last_other_comment: Option<Snapshot> = None;
        let mut last_open_question: Option<Snapshot> = None;
        let mut files = file_count(&head, &id);
        let mut topped = born.window.version_start;
        for item_id in head.sources_into(&id, WorkEdgeKind::On) {
            let item = head.version(&item_id).unwrap();
            assert!(
                item.node.to.is_empty(),
                "{stage}: unaddressed entry fixture"
            );
            files += file_count(&head, &item_id);
            match item.node.kind {
                WorkNodeKind::Comment => {
                    comments += 1;
                    if item.node.author.as_str() != hylla_work::DEVELOPER {
                        let start = item.window.version_start;
                        last_other_comment =
                            Some(last_other_comment.map_or(start, |seq| seq.max(start)));
                    }
                    if item.node.escalated {
                        topped = topped.max(item.window.version_start);
                    }
                }
                WorkNodeKind::Question => {
                    let answers = head.sources_into(&item_id, WorkEdgeKind::Answers);
                    unanswered += i64::from(answers.is_empty());
                    if answers.is_empty() {
                        let start = item.window.version_start;
                        last_open_question =
                            Some(last_open_question.map_or(start, |seq| seq.max(start)));
                    }
                    for answer in answers {
                        assert!(head.node(&answer).unwrap().to.is_empty());
                        files += file_count(&head, &answer);
                    }
                }
                WorkNodeKind::Outcome => {}
                other => panic!("{stage}: unexpected thread kind {other:?}"),
            }
        }
        field!(comment_count, comments);
        field!(open_question_count, unanswered);
        field!(last_other_comment_seq, last_other_comment);
        field!(last_open_question_seq, last_open_question);
        field!(attachment_count, files);
        field!(topped_seq, topped);
        assert!(now.node.to.is_empty(), "{stage}: unaddressed card fixture");
        // Alias-resolved addressed counts are outside this graph-only fixture.
        field!(unreceived_count, 0);

        let column = head.column_of(&id).unwrap().unwrap();
        let manual = head.order_node(&column).unwrap();
        let placement = manual.as_ref().and_then(|row| {
            row.order
                .as_ref()
                .unwrap()
                .iter()
                .position(|card| card == &id)
                .map(|position| {
                    (
                        i64::try_from(position).unwrap(),
                        head.version(&row.id).unwrap().window.version_start,
                    )
                })
        });
        field!(manual_order_key, placement.map(|(key, _)| key));
        field!(manual_order_seq, placement.map(|(_, seq)| seq));
        if let Some(manual) = manual {
            let artifact = ArtifactRef::new("hylla.work", "main").unwrap();
            assert_eq!(
                manual.id,
                NodeIdBuilder::new(&artifact)
                    .segment("order")
                    .segment(work_order_key(&column))
                    .build(),
                "{stage}: Work-written manual order identity"
            );
        }
        if !now.node.archived {
            assert!(
                order.position(&column, &id).is_some(),
                "{stage}: current BoardOrder membership"
            );
        } else {
            assert!(
                order.archived.contains(&id),
                "{stage}: archived BoardOrder membership"
            );
        }
        assert!(
            header.last_change > 0 && header.last_change <= current.revision,
            "{stage}: last_change belongs to the metadata cursor, not the graph clock"
        );
    }
}

#[tokio::test]
async fn work_writes_keep_every_header_in_step_with_the_decoded_graph() {
    let (storage, work, columns) = fixture().await;
    assert_current_headers(&storage, &work, "empty").await;
    let a = work.create_card(card("a"), &columns).await.unwrap();
    assert_current_headers(&storage, &work, "create a").await;
    let b = work.create_card(card("b"), &columns).await.unwrap();
    assert_current_headers(&storage, &work, "create b").await;
    let comment = work
        .create(
            entry(WorkNodeKind::Comment, "comment"),
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .unwrap();
    assert_current_headers(&storage, &work, "comment").await;
    let question = work
        .create(
            entry(WorkNodeKind::Question, "question"),
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .unwrap();
    assert_current_headers(&storage, &work, "open question").await;
    let answer = work
        .answer_addressed(&question, who("answerer"), "Yes", Vec::new())
        .await
        .unwrap();
    assert_current_headers(&storage, &work, "answer closes question").await;
    let outcome = work
        .create(
            entry(WorkNodeKind::Outcome, "outcome"),
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .unwrap();
    assert_current_headers(&storage, &work, "outcome").await;
    work.escalate(entry(WorkNodeKind::Comment, "escalated"), a.id.clone())
        .await
        .unwrap();
    assert_current_headers(&storage, &work, "escalation tops card").await;

    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("evidence.txt");
    std::fs::write(&path, b"Header drift attachment evidence\n").unwrap();
    let policy = AttachPolicy::new(NonZeroU64::new(1024).unwrap());
    for (label, target) in [
        ("card", &a.id),
        ("comment", &comment.id),
        ("question", &question.id),
        ("answer", &answer.id),
        ("outcome", &outcome.id),
    ] {
        work.attach(
            target,
            who("file-writer"),
            AttachmentFile::probe(&path, Some("text/plain"), &policy).unwrap(),
        )
        .await
        .unwrap();
        assert_current_headers(&storage, &work, &format!("attach to {label}")).await;
    }
    let current = work.node(&a.id).await.unwrap();
    work.reparent_card(
        &current,
        Some(&b.id),
        line(BoardChange::Reparented {
            from: None,
            to: Some(b.id.clone()),
        }),
    )
    .await
    .unwrap();
    assert_current_headers(&storage, &work, "parent edge").await;
    let current = work.node(&a.id).await.unwrap();
    work.change_card(
        &current,
        CardChange {
            title: Some("Edited title".into()),
            pinned: Some(true),
            card_kind: Some(Some("task".into())),
            colour: Some(Some("blue".into())),
            ..CardChange::default()
        },
        Vec::new(),
        line(BoardChange::Edited {
            title: true,
            body: false,
        }),
        &columns,
    )
    .await
    .unwrap();
    assert_current_headers(&storage, &work, "edit style and pin by another author").await;

    let current = work.node(&a.id).await.unwrap();
    work.change_card(
        &current,
        CardChange::default(),
        vec![OrderWrite {
            column: COLUMN.into(),
            read: work.column_order(COLUMN).await.unwrap(),
            cards: vec![b.id.clone(), a.id.clone()],
        }],
        line(BoardChange::Reordered {
            column: COLUMN.into(),
            position: 1,
        }),
        &columns,
    )
    .await
    .unwrap();
    assert_current_headers(&storage, &work, "manual order in escaped column").await;
    let ordered = work.column_order(COLUMN).await.unwrap().unwrap();
    assert_eq!(ordered.order, Some(vec![b.id.clone(), a.id.clone()]));
    let all = feed(&storage, None).await;
    assert_eq!(
        all.headers
            .iter()
            .find(|h| h.card_id == a.id)
            .unwrap()
            .manual_order_key,
        Some(1)
    );
    assert_eq!(
        all.headers
            .iter()
            .find(|h| h.card_id == a.id)
            .unwrap()
            .attachment_count,
        5
    );
    work.create(
        entry(WorkNodeKind::Comment, "after-order"),
        &[(WorkEdgeKind::On, b.id.clone())],
    )
    .await
    .unwrap();
    assert_current_headers(&storage, &work, "activity after manual order").await;
    let current = work.node(&a.id).await.unwrap();
    work.move_card(&current, who("mover"), "Done", &columns)
        .await
        .unwrap();
    assert_current_headers(&storage, &work, "move column").await;
    let current = work.node(&a.id).await.unwrap();
    work.archive_card(&current, who("archiver")).await.unwrap();
    assert_current_headers(&storage, &work, "archive").await;
}

async fn unseen_sequences(
    storage: &SqliteStorage,
    id: &NodeId,
) -> (Option<Snapshot>, Option<Snapshot>) {
    let current = feed(storage, None).await;
    let header = current
        .headers
        .iter()
        .find(|header| &header.card_id == id)
        .unwrap();
    (header.last_other_comment_seq, header.last_open_question_seq)
}

#[tokio::test]
async fn unseen_sequences_ignore_non_news_and_follow_only_current_unanswered_questions() {
    let (storage, work, columns) = fixture().await;
    let a = work.create_card(card("unseen"), &columns).await.unwrap();
    assert_eq!(unseen_sequences(&storage, &a.id).await, (None, None));
    let mut own = entry(WorkNodeKind::Comment, "own-first");
    own.author = who(hylla_work::DEVELOPER);
    work.create(own, &[(WorkEdgeKind::On, a.id.clone())])
        .await
        .unwrap();
    assert_eq!(unseen_sequences(&storage, &a.id).await, (None, None));
    let other = work
        .create(
            entry(WorkNodeKind::Comment, "other-first"),
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .unwrap();
    let older = work
        .create(
            entry(WorkNodeKind::Question, "older-open"),
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .unwrap();
    let older_seq = work
        .head()
        .await
        .unwrap()
        .version(&older.id)
        .unwrap()
        .window
        .version_start;
    let newer = work
        .create(
            entry(WorkNodeKind::Question, "newer-open"),
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .unwrap();
    assert_current_headers(&storage, &work, "two open questions").await;
    let before_answer = unseen_sequences(&storage, &a.id).await;
    assert!(before_answer.0.is_some());
    assert!(before_answer.1.unwrap() > older_seq);
    work.answer_addressed(&newer, who("answerer"), "Yes", Vec::new())
        .await
        .unwrap();
    let held = (before_answer.0, Some(older_seq));
    assert_eq!(
        unseen_sequences(&storage, &a.id).await,
        held,
        "an answer exposes the older open question, not its own start"
    );
    assert_current_headers(&storage, &work, "newest question answered").await;

    for kind in [WorkNodeKind::Comment, WorkNodeKind::Outcome] {
        let mut item = entry(kind, &format!("non-news-{kind:?}"));
        item.author = who(hylla_work::DEVELOPER);
        work.create(item, &[(WorkEdgeKind::On, a.id.clone())])
            .await
            .unwrap();
        assert_eq!(unseen_sequences(&storage, &a.id).await, held);
        assert_current_headers(&storage, &work, "developer comment or outcome").await;
    }
    let current = work.node(&a.id).await.unwrap();
    let mut edit_line = line(BoardChange::Edited {
        title: true,
        body: false,
    });
    edit_line.author = who(hylla_work::DEVELOPER);
    work.change_card(
        &current,
        CardChange {
            title: Some("Unseen title edit".into()),
            ..CardChange::default()
        },
        Vec::new(),
        edit_line,
        &columns,
    )
    .await
    .unwrap();
    assert_eq!(
        unseen_sequences(&storage, &a.id).await,
        held,
        "card edits are not news"
    );
    assert_current_headers(&storage, &work, "non-news card edit").await;
    work.move_card(
        &work.node(&a.id).await.unwrap(),
        who(hylla_work::DEVELOPER),
        "Done",
        &columns,
    )
    .await
    .unwrap();
    assert_eq!(
        unseen_sequences(&storage, &a.id).await,
        held,
        "moves are not news"
    );
    assert_current_headers(&storage, &work, "non-news card move").await;
    work.answer_addressed(&older, who("answerer"), "Yes", Vec::new())
        .await
        .unwrap();
    assert_eq!(unseen_sequences(&storage, &a.id).await, (held.0, None));
    assert_current_headers(&storage, &work, "all questions answered").await;
    work.revise(&other, who("writer"), "Edited qualifying comment")
        .await
        .unwrap();
    let edited_comment = unseen_sequences(&storage, &a.id).await;
    assert!(edited_comment.0.unwrap() > held.0.unwrap());
    assert_eq!(edited_comment.1, None);
    assert_current_headers(&storage, &work, "qualifying comment edit").await;
    let pending = work
        .create(
            entry(WorkNodeKind::Question, "edited-open"),
            &[(WorkEdgeKind::On, a.id.clone())],
        )
        .await
        .unwrap();
    let before_edit = unseen_sequences(&storage, &a.id).await;
    work.revise(&pending, who("writer"), "Edited open question")
        .await
        .unwrap();
    let after_edit = unseen_sequences(&storage, &a.id).await;
    assert_eq!(after_edit.0, before_edit.0);
    assert!(after_edit.1.unwrap() > before_edit.1.unwrap());
    assert_current_headers(&storage, &work, "qualifying question edit").await;
}

#[tokio::test]
async fn header_feed_cursor_is_empty_unchanged_then_one_card_then_retained_delete() {
    let (storage, work, columns) = fixture().await;
    let empty = feed(&storage, None).await;
    assert!(empty.headers.is_empty() && empty.tombstones.is_empty());
    assert_eq!(feed(&storage, Some(empty.revision)).await, empty);
    let a = work.create_card(card("delta-a"), &columns).await.unwrap();
    assert_current_headers(&storage, &work, "delta create a").await;
    work.create_card(card("delta-control"), &columns)
        .await
        .unwrap();
    assert_current_headers(&storage, &work, "delta create control").await;
    let before = feed(&storage, None).await;
    let unchanged = feed(&storage, Some(before.revision)).await;
    assert!(unchanged.headers.is_empty() && unchanged.tombstones.is_empty());
    assert_eq!(unchanged.revision, before.revision);
    assert_eq!(unchanged.graph_pin, before.graph_pin);
    work.create(
        entry(WorkNodeKind::Comment, "delta-comment"),
        &[(WorkEdgeKind::On, a.id.clone())],
    )
    .await
    .unwrap();
    assert_current_headers(&storage, &work, "delta comment").await;
    let changed = feed(&storage, Some(before.revision)).await;
    assert!(changed.revision > before.revision);
    assert_eq!(changed.headers.len(), 1, "only the commented card changes");
    assert!(changed.tombstones.is_empty());
    assert_eq!(changed.headers[0].card_id, a.id);
    assert_eq!(changed.headers[0].last_change, changed.revision);
    assert_eq!(changed.headers[0].comment_count, 1);
    let held: WorkBoardHeader = changed.headers[0].clone();
    work.delete_card(&work.node(&a.id).await.unwrap())
        .await
        .unwrap();
    assert_current_headers(&storage, &work, "delete").await;
    let deleted = feed(&storage, Some(changed.revision)).await;
    assert!(deleted.revision > changed.revision);
    assert!(deleted.headers.is_empty());
    assert_eq!(deleted.tombstones.len(), 1);
    let mut expected = held;
    expected.deleted = true;
    expected.last_change = deleted.revision;
    assert_eq!(
        deleted.tombstones[0], expected,
        "delete retains every last-known header field"
    );
    let repeated = feed(&storage, Some(changed.revision)).await;
    assert_eq!(repeated, deleted, "reading a tombstone does not consume it");
    let caught_up = feed(&storage, Some(deleted.revision)).await;
    assert!(caught_up.headers.is_empty() && caught_up.tombstones.is_empty());
    assert_eq!(caught_up.revision, deleted.revision);
    assert_eq!(
        feed(&storage, None)
            .await
            .headers
            .iter()
            .map(|h| h.card_id.clone())
            .collect::<BTreeSet<_>>(),
        work.head()
            .await
            .unwrap()
            .ids_of(WorkNodeKind::Card)
            .into_iter()
            .collect()
    );
}
