//! The work graph persists in its own `work.db`, resolved through
//! hylla-config, and is invisible to the corpus db's search surface.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_data_dirs};
use hylla_model::SearchQuery;
use hylla_storage::Storage;
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};

/// A term present only in the comment body, so a hit can only be that node.
const NEEDLE: &str = "quokkafjord";

fn cascade(root: &Utf8PathBuf) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    cascade.push(Layer::from_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        root.to_string(),
    ))));
    cascade
}

fn search(term: &str) -> SearchQuery {
    SearchQuery {
        query: term.to_owned(),
        ..SearchQuery::default()
    }
}

#[tokio::test]
async fn comment_on_card_survives_reopen_and_never_reaches_a_corpus_search() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8 tempdir");
    let cascade = cascade(&root);
    let dirs = resolve_data_dirs(&cascade, None).expect("data dirs resolve");

    let (card_id, comment_id) = {
        let work = WorkGraph::open(&dirs, &cascade)
            .await
            .expect("open work graph");
        let card = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Card,
                    key: "w1-store".to_owned(),
                    author: Author::new("orchestrator").expect("author"),
                    body: "Build the work-graph store".to_owned(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("create card");
        let comment = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "w1-store-1".to_owned(),
                    author: Author::new("builder").expect("author"),
                    body: format!("the {NEEDLE} lands in work.db"),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .expect("create comment on card");
        (card.id, comment.id)
    };

    assert!(
        dirs.work_db().path.exists(),
        "work.db must exist at the hylla-config path {}",
        dirs.work_db().path
    );

    let reopened = WorkGraph::open(&dirs, &cascade)
        .await
        .expect("reopen work graph");
    let comment = reopened.node(&comment_id).await.expect("read comment back");
    assert_eq!(comment.kind, WorkNodeKind::Comment);
    assert!(
        !comment.author.as_str().is_empty(),
        "comment must carry an author"
    );
    assert_eq!(comment.author.as_str(), "builder");
    assert!(!comment.uuid.is_nil(), "comment must carry a uuid");
    assert!(comment.body.contains(NEEDLE));

    let edges = reopened
        .edges_from(&comment_id)
        .await
        .expect("read comment edges");
    assert_eq!(
        edges
            .iter()
            .filter(|e| e.kind == WorkEdgeKind::On && e.to == card_id)
            .count(),
        1,
        "comment must carry exactly one `on` edge to its card, got {edges:?}"
    );

    // Positive control: the same search surface over work.db DOES find it, so
    // a zero below is the file boundary and not a query that matches nothing.
    let work_hits = Storage::search(reopened.storage().as_ref(), search(NEEDLE))
        .await
        .expect("work.db search");
    assert!(
        work_hits.items.iter().any(|h| h.id == comment_id),
        "control: work.db search must return the comment, got {:?}",
        work_hits.items
    );

    let corpus = SqliteStorage::open_local(
        dirs.corpus_db.path.as_std_path(),
        hylla_model::GraphRole::Corpus,
        Some(hylla_storage_sqlite::WriteContention::from(
            hylla_settings::declared_lock_policy(&cascade).expect("storage policy"),
        )),
    )
    .await
    .expect("open corpus db");
    Storage::ensure_schema(&corpus)
        .await
        .expect("corpus schema");
    let corpus_hits = Storage::search(&corpus, search(NEEDLE))
        .await
        .expect("corpus search");
    assert!(
        corpus_hits.items.is_empty(),
        "corpus search must return zero work nodes, got {:?}",
        corpus_hits.items
    );
    assert_ne!(dirs.corpus_db.path, dirs.work_db().path);
}
