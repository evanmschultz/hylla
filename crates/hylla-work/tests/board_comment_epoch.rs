//! An artifact-wide mutation token cannot isolate the runs projection from board activity.

use hylla_model::ArtifactRef;
use hylla_work::{Author, NewCard, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};

#[tokio::test]
async fn an_ordinary_card_comment_advances_the_artifact_epoch() {
    let storage = std::sync::Arc::new(
        hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("real store"),
    );
    let work = WorkGraph::from_storage(storage)
        .await
        .expect("real work graph");
    let author = Author::new("writer").unwrap();
    let card = work
        .create_card(
            NewCard {
                key: "epoch-control".into(),
                author: author.clone(),
                title: "Epoch control".into(),
                column: "ready".into(),
                body: "Body".into(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["ready"]).unwrap(),
        )
        .await
        .expect("card");
    let artifact = ArtifactRef::new("hylla.work", "main").unwrap();
    let before = work
        .storage()
        .artifact_mutation_epoch(&artifact)
        .await
        .expect("epoch before");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "epoch-comment".into(),
            author,
            body: "An ordinary comment".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, card.id)],
    )
    .await
    .expect("comment");
    let after = work
        .storage()
        .artifact_mutation_epoch(&artifact)
        .await
        .expect("epoch after");
    assert!(after > before, "a comment changes the artifact-wide epoch");
    eprintln!("ordinary comment artifact epoch before={before:?} after={after:?}");
}
