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
        .prepare_card_question_words(std::slice::from_ref(&edited.id))
        .await
        .unwrap();
    assert_eq!(
        open.card_question_words(&question, &edited.id)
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
        .prepare_card_question_words(std::slice::from_ref(&edited.id))
        .await
        .unwrap();
    for view in [&answered, &targeted, &retained, &prepared] {
        assert_eq!(
            view.card_question_words(&question, &edited.id)
                .await
                .unwrap(),
            (Some("Changed choice".into()), "Changed choice".into())
        );
    }
    assert_eq!(
        open.card_question_words(&question, &edited.id)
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
        .prepare_card_question_words(&[good.id.clone(), bad.id.clone()])
        .await
        .unwrap();
    assert_eq!(prepared.node(&good.id).unwrap().body, "body");
    assert!(matches!(
        prepared.card_question_words(&question, &bad.id).await,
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
        head.card_question_words(&question, &original.id)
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
        head.card_question_words(&question, &original.id)
            .await
            .unwrap(),
        (original.title.clone(), original.body.clone())
    );
    head.prepare_card_question_words(std::slice::from_ref(&original.id))
        .await
        .unwrap();
    assert_eq!(
        head.card_question_words(&question, &original.id)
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
                head.card_question_words(&question, &a.id).await,
                Err(WorkError::Corrupt { .. })
            ),
            "{key}"
        );
        assert_eq!(head.node(&b.id).unwrap().body, "body");
    }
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
        .work_card_facts(&scope, pin)
        .await
        .expect("compact facts");
    assert_eq!(
        work.reader_payload_row_count(),
        Some(before),
        "compact facts map no full payloads"
    );
    assert_eq!(facts.len(), 2);
    let before_order = work.reader_payload_row_count().expect("observer");
    let compact_order = work.board_order_at(pin).await.expect("compact board order");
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
    let order = work
        .board_order_at(placed)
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
    let order = work
        .board_order_at(active)
        .await
        .expect("compact active order");
    assert_eq!(
        work.reader_payload_row_count(),
        Some(before + 1),
        "only manual order payload is mapped"
    );
    assert_eq!(order.columns["todo"], vec![b.id.clone(), a.id.clone()]);
    assert_eq!(
        work.board_order_at(placed).await.expect("old pin").columns["todo"],
        vec![a.id, b.id]
    );
    let head = work.head_at(active).await.expect("reference");
    let created = work
        .first_versions(WorkNodeKind::Card)
        .await
        .expect("origins");
    assert_eq!(order, head.board_order(&created).expect("reference order"));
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
