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

    // A delete after the view: the view still holds the card and its thread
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
async fn an_empty_graph_has_an_empty_head() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let head = work.head().await.expect("head");
    assert!(head.ids_of(WorkNodeKind::Card).is_empty());
    assert_eq!(head.at().value(), 0);
}
