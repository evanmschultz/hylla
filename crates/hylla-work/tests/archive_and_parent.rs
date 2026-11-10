//! A board card can be archived and unarchived without losing anything, and a
//! card can be created under a parent card. Real SQLite, through the public
//! surface only.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkLimits,
    WorkNodeKind,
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

#[tokio::test]
async fn archive_hides_nothing_it_stores_and_unarchive_restores_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let created = work.create_card(card("a"), &columns()).await.expect("card");
    let comment = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "a-comment".to_owned(),
                author: orch(),
                body: "kept".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, created.id.clone())],
        )
        .await
        .expect("comment");
    assert!(!created.archived);

    let archived = work.archive_card(&created, orch()).await.expect("archive");
    assert!(archived.archived);
    assert!(work.node(&created.id).await.expect("read").archived);
    let again = work
        .archive_card(&archived, orch())
        .await
        .expect("re-archive");
    assert_eq!(again.uuid, archived.uuid, "archiving twice writes nothing");

    // The comment and every version survive.
    assert_eq!(work.node(&comment.id).await.expect("comment").body, "kept");
    let history = work.history(&created.id).await.expect("history");
    assert_eq!(history.len(), 2, "{history:?}");
    assert!(!history[0].node.archived && history[1].node.archived);

    // An archived card still moves, and stays archived.
    let moved = work
        .move_card(&archived, orch(), "doing", &columns())
        .await
        .expect("move archived");
    assert!(moved.archived);

    let back = work
        .unarchive_card(&moved, orch())
        .await
        .expect("unarchive");
    assert!(!back.archived);
    assert_eq!(back.column.as_deref(), Some("doing"));
    assert_eq!(work.history(&created.id).await.expect("history").len(), 4);
}

#[tokio::test]
async fn archive_refuses_a_stale_version_and_a_run_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let created = work.create_card(card("s"), &columns()).await.expect("card");
    work.move_card(&created, orch(), "doing", &columns())
        .await
        .expect("move");
    assert!(matches!(
        work.archive_card(&created, orch()).await,
        Err(WorkError::Drift { .. })
    ));

    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "run".to_owned(),
                author: orch(),
                body: "wf".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    let run_card = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: "run:card".to_owned(),
                author: orch(),
                body: "todo".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::StepOf, run.id)],
        )
        .await
        .expect("run card");
    assert!(matches!(
        work.archive_card(&run_card, orch()).await,
        Err(WorkError::NotABoardCard { .. })
    ));
    assert!(matches!(
        work.unarchive_card(&run_card, orch()).await,
        Err(WorkError::NotABoardCard { .. })
    ));
}

#[tokio::test]
async fn a_child_card_names_its_parent_across_later_versions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let parent = work
        .create_card(card("decision"), &columns())
        .await
        .expect("parent");
    let child = work
        .create_card_referencing(
            card("lane"),
            &columns(),
            &limits,
            Vec::new(),
            &[],
            Some(&parent.id),
        )
        .await
        .expect("child");
    assert_eq!(
        work.parent_of(&child.id).await.expect("parent"),
        Some(parent.id.clone())
    );
    assert_eq!(work.parent_of(&parent.id).await.expect("none"), None);
    assert_eq!(
        work.key_of(&parent.id).await.expect("key"),
        "decision",
        "the key is what card tools take"
    );

    let moved = work
        .move_card(&child, orch(), "doing", &columns())
        .await
        .expect("move");
    work.archive_card(&moved, orch()).await.expect("archive");
    assert_eq!(
        work.parent_of(&child.id)
            .await
            .expect("parent after writes"),
        Some(parent.id.clone()),
        "a later version keeps its parent"
    );
}

#[tokio::test]
async fn a_parent_must_be_an_existing_board_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let create = |key: &'static str, parent| {
        let work = &work;
        let limits = &limits;
        async move {
            work.create_card_referencing(card(key), &columns(), limits, Vec::new(), &[], parent)
                .await
        }
    };

    let missing = work.id_for(WorkNodeKind::Card, "nope").expect("id");
    assert!(matches!(
        create("c1", Some(&missing)).await,
        Err(WorkError::UnknownParent { .. })
    ));

    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "r".to_owned(),
                author: orch(),
                body: "wf".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    assert!(matches!(
        create("c2", Some(&run.id)).await,
        Err(WorkError::WrongKind { .. })
    ));

    let run_card = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: "r:rc".to_owned(),
                author: orch(),
                body: "todo".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::StepOf, run.id.clone())],
        )
        .await
        .expect("run card");
    assert!(matches!(
        create("c3", Some(&run_card.id)).await,
        Err(WorkError::NotABoardCard { .. })
    ));
    for key in ["c1", "c2", "c3"] {
        let id = work.id_for(WorkNodeKind::Card, key).expect("id");
        assert!(
            work.node(&id).await.is_err(),
            "{key}: a refusal writes nothing"
        );
    }
}
