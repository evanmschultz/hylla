//! `first_versions` returns what every node of a kind was when it was created:
//! the first version, never a later one, and a deleted node's too. Real SQLite,
//! through the public surface only.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind,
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
    DeclaredColumns::new(["todo", "doing", "done"]).expect("declared columns")
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn card(key: &str, by: &str) -> NewCard {
    NewCard {
        key: key.to_owned(),
        author: who(by),
        title: format!("card {key}"),
        column: "todo".to_owned(),
        body: "body".to_owned(),
        to: Vec::new(),
    }
}

#[tokio::test]
async fn first_versions_are_the_created_ones_including_deleted_nodes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let kept = work
        .create_card(card("kept", "writer"), &columns())
        .await
        .expect("card");
    let gone = work
        .create_card(card("gone", "orch"), &columns())
        .await
        .expect("card");
    let moved = work
        .move_card(&kept, who("mover"), "doing", &columns())
        .await
        .expect("move");
    work.move_card(&moved, who("mover"), "done", &columns())
        .await
        .expect("move again");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "kept-comment".to_owned(),
            author: who("orch"),
            body: "a comment is not a card".to_owned(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, kept.id.clone())],
    )
    .await
    .expect("comment");
    work.delete_card(&gone).await.expect("delete");

    let first = work
        .first_versions(WorkNodeKind::Card)
        .await
        .expect("first versions");

    assert_eq!(
        first.keys().cloned().collect::<Vec<_>>(),
        {
            let mut ids = vec![kept.id.clone(), gone.id.clone()];
            ids.sort();
            ids
        },
        "every card ever written, the deleted one too, and nothing of another kind"
    );
    let history = work.history(&kept.id).await.expect("history");
    assert_eq!(history.len(), 3, "{history:?}");
    let kept_first = &first[&kept.id];
    assert_eq!(kept_first.window, history[0].window, "the first window");
    assert_eq!(kept_first.node.author.as_str(), "writer", "the creator");
    assert_eq!(kept_first.node.column.as_deref(), Some("todo"));
    assert_eq!(first[&gone.id].node.author.as_str(), "orch");
    assert!(
        first[&gone.id].window.snapshot_start > kept_first.window.snapshot_start,
        "created after"
    );
}
