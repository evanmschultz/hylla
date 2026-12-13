//! The board graph over each stored shape of `work.db`: the format it reports,
//! what a Compact file holds after open, and a small board round trip run over
//! both formats through the shared fixture. Real files.

use std::num::NonZeroU32;
use std::sync::Arc;

use camino::Utf8PathBuf;
use futures::stream::BoxStream;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery,
};
use hylla_storage::{
    ArtifactMeta, CasExpectation, GraphHead, SnapshotVersion, Storage, StorageError, VectorIndex,
    WORK_FORMAT_COMPACT, WORK_FORMAT_LEAN,
};
use hylla_storage_sqlite::SqliteStorage;
use hylla_storage_sqlite::schema::CORPUS_SCHEMA_VERSION;
use hylla_test_support::board_format::{
    BOARD_FORMATS, create_compact_at, create_lean_at, prepare_board_file,
};
use hylla_work::{
    Author, BoardFormat, DeclaredColumns, NewCard, NewWorkNode, ReceiptStage, WorkEdgeKind,
    WorkError, WorkGraph, WorkNode, WorkNodeKind,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    cascade
}

fn board_path(dir: &tempfile::TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8")
}

fn names(path: &Utf8PathBuf) -> Vec<String> {
    let conn = rusqlite::Connection::open(path.as_std_path()).expect("raw");
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master ORDER BY name")
        .expect("prepare");
    stmt.query_map([], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

fn stamp(path: &Utf8PathBuf) -> i64 {
    rusqlite::Connection::open(path.as_std_path())
        .expect("raw")
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("user_version")
}

fn is_legacy_object(name: &str) -> bool {
    name.starts_with("nodes_fts")
        || name.starts_with("work_receipt_")
        || name.starts_with("work_addressed_")
        || name == "idx_work_receipt_recipient"
        || name == "idx_work_addressed_recipient"
}

#[tokio::test]
async fn a_compact_board_opens_compact_and_holds_no_legacy_search_or_projection() {
    let dir = tempfile::tempdir().expect("dir");
    let path = board_path(&dir);
    create_compact_at(path.as_std_path()).expect("compact file");

    let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
    assert_eq!(work.format(), BoardFormat::Compact);
    drop(work);
    // Open twice: the second open must not add what the first left out.
    let work = WorkGraph::open_at(&path, &cascade()).await.expect("reopen");
    assert_eq!(work.format(), BoardFormat::Compact);
    assert_eq!(stamp(&path), WORK_FORMAT_COMPACT, "the stamp is kept");
    let legacy: Vec<_> = names(&path)
        .into_iter()
        .filter(|name| is_legacy_object(name))
        .collect();
    assert_eq!(legacy, Vec::<String>::new());
}

#[tokio::test]
async fn a_legacy_board_opens_legacy_at_the_corpus_version() {
    let dir = tempfile::tempdir().expect("dir");
    let path = board_path(&dir);
    drop(WorkGraph::open_at(&path, &cascade()).await.expect("first"));
    let work = WorkGraph::open_at(&path, &cascade()).await.expect("reopen");
    assert_eq!(work.format(), BoardFormat::Legacy);
    assert_eq!(stamp(&path), CORPUS_SCHEMA_VERSION);
    assert!(names(&path).iter().any(|name| name == "nodes_fts"));
}

/// A Legacy board stamped below the corpus version was written by an older
/// build: its open is refused as too old, and the file keeps its stamp.
#[tokio::test]
async fn a_legacy_board_below_the_corpus_version_is_refused_and_keeps_its_stamp() {
    for found in 1..CORPUS_SCHEMA_VERSION {
        let dir = tempfile::tempdir().expect("dir");
        let path = board_path(&dir);
        drop(WorkGraph::open_at(&path, &cascade()).await.expect("first"));
        rusqlite::Connection::open(path.as_std_path())
            .expect("raw")
            .execute_batch(&format!("PRAGMA user_version = {found}"))
            .expect("stamp");
        let refused = WorkGraph::open_at(&path, &cascade()).await;
        let text = match refused {
            Err(WorkError::Storage(
                ref error @ StorageError::SchemaTooOld {
                    kind: "board",
                    found: f,
                    supported,
                },
            )) if f == found && supported == CORPUS_SCHEMA_VERSION => error.to_string(),
            other => panic!("stamp {found}: {:?}", other.err()),
        };
        // A board file cannot be ingested again.
        assert!(!text.contains("ingest"), "stamp {found}: {text}");
        assert_eq!(stamp(&path), found, "stamp {found}");
    }
}

#[tokio::test]
async fn a_board_stamped_past_lean_is_refused_before_any_ddl() {
    let dir = tempfile::tempdir().expect("dir");
    let path = board_path(&dir);
    let newer = WORK_FORMAT_LEAN + 1;
    rusqlite::Connection::open(path.as_std_path())
        .expect("raw")
        .execute_batch(&format!("PRAGMA user_version = {newer}"))
        .expect("stamp");
    let refused = WorkGraph::open_at(&path, &cascade()).await;
    assert!(
        matches!(
            refused,
            Err(WorkError::Storage(StorageError::SchemaTooNew { found, supported }))
                if found == newer && supported == WORK_FORMAT_LEAN
        ),
        "{:?}",
        refused.err()
    );
    assert_eq!(names(&path), Vec::<String>::new(), "no DDL");
    assert_eq!(stamp(&path), newer);
}

/// A Lean board's open is refused by the board graph, as no Lean read or
/// write is built: the file keeps its stamp and gets no Legacy object, at the
/// first open and at a second one.
#[tokio::test]
async fn a_lean_board_is_refused_by_the_board_graph_and_keeps_its_stamp() {
    let dir = tempfile::tempdir().expect("dir");
    let path = board_path(&dir);
    create_lean_at(path.as_std_path()).expect("lean file");
    for round in ["first", "second"] {
        let refused = WorkGraph::open_at(&path, &cascade()).await;
        assert!(
            matches!(
                refused,
                Err(WorkError::Storage(StorageError::NotBuiltForLean { .. }))
            ),
            "{round}: {:?}",
            refused.err()
        );
        assert_eq!(stamp(&path), WORK_FORMAT_LEAN, "{round}: the stamp is kept");
        let legacy: Vec<_> = names(&path)
            .into_iter()
            .filter(|name| is_legacy_object(name) || name == "snapshots")
            .collect();
        assert_eq!(legacy, Vec::<String>::new(), "{round}");
    }
}

/// A store that reports no format is refused, never taken as Legacy.
#[tokio::test]
async fn a_store_that_reports_no_format_is_refused() {
    // Forwards the schema open and nothing else: the graph refuses before it
    // could call any other method.
    struct Silent(SqliteStorage);
    #[async_trait::async_trait]
    impl Storage for Silent {
        async fn ensure_schema(&self) -> Result<(), StorageError> {
            Storage::ensure_schema(&self.0).await
        }
        async fn upsert_artifact(
            &self,
            _: &ArtifactRef,
            _: &ArtifactMeta,
        ) -> Result<(), StorageError> {
            unreachable!("refused first")
        }
        async fn get_artifact(&self, _: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
            unreachable!("refused first")
        }
        async fn delete_artifact(&self, _: &ArtifactRef) -> Result<(), StorageError> {
            unreachable!("refused first")
        }
        async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
            unreachable!("refused first")
        }
        async fn record_snapshot_version(
            &self,
            _: &ArtifactRef,
            _: &SnapshotVersion,
        ) -> Result<(), StorageError> {
            unreachable!("refused first")
        }
        async fn snapshot_versions(
            &self,
            _: &ArtifactRef,
        ) -> Result<Vec<SnapshotVersion>, StorageError> {
            unreachable!("refused first")
        }
        async fn apply(&self, _: ChangeSet) -> Result<ApplyReport, StorageError> {
            unreachable!("refused first")
        }
        async fn apply_cas(
            &self,
            _: ChangeSet,
            _: CasExpectation,
        ) -> Result<ApplyReport, StorageError> {
            unreachable!("refused first")
        }
        async fn get_node(&self, _: &Scope, _: &NodeId) -> Result<Node, StorageError> {
            unreachable!("refused first")
        }
        fn nodes(&self, _: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
            unreachable!("refused first")
        }
        async fn nodes_page(
            &self,
            _: NodeQuery,
            _: NonZeroU32,
            _: Option<Cursor>,
        ) -> Result<Page<Node>, StorageError> {
            unreachable!("refused first")
        }
        fn edges(&self, _: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
            unreachable!("refused first")
        }
        async fn edges_page(
            &self,
            _: EdgeQuery,
            _: NonZeroU32,
            _: Option<Cursor>,
        ) -> Result<Page<Edge>, StorageError> {
            unreachable!("refused first")
        }
        async fn dep_drift(&self, _: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
            unreachable!("refused first")
        }
        async fn search(&self, _: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
            unreachable!("refused first")
        }
        async fn graph_head(&self, _: Option<Scope>) -> Result<GraphHead, StorageError> {
            unreachable!("refused first")
        }
        fn vector(&self) -> Option<&dyn VectorIndex> {
            unreachable!("refused first")
        }
    }
    let inner = SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
        .await
        .expect("store");
    let refused = WorkGraph::from_storage(Arc::new(Silent(inner))).await;
    assert!(
        matches!(
            refused,
            Err(WorkError::Storage(StorageError::BoardFormatUnreported))
        ),
        "{:?}",
        refused.err()
    );
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: who("developer"),
            title: format!("card {key}"),
            column: "todo".to_owned(),
            body: "body".to_owned(),
            to: vec!["orchestrator".to_owned()],
        },
        &DeclaredColumns::new(["todo"]).expect("columns"),
    )
    .await
    .expect("card")
}

async fn comment(work: &WorkGraph, on: &WorkNode, key: &str) -> WorkNode {
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: key.to_owned(),
            author: who("developer"),
            body: "a remark".to_owned(),
            to: vec!["orchestrator".to_owned()],
        },
        &[(WorkEdgeKind::On, on.id.clone())],
    )
    .await
    .expect("comment")
}

/// The both-formats mode later PRs extend: one board round trip, run over
/// every format the fixture makes. Writes, an addressed read and a reopen
/// work alike on both shapes today.
#[tokio::test]
async fn a_board_round_trip_runs_over_both_formats() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let path = board_path(&dir);
        prepare_board_file(path.as_std_path(), format).expect("fixture");
        let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
        assert_eq!(work.format(), format);
        let on = card(&work, "c").await;
        let remark = comment(&work, &on, "r").await;
        let at = work.high_water().await.expect("pin");
        let ids = work
            .recipient_ids_at(&["orchestrator".to_owned()], at)
            .await
            .expect("addressed");
        assert!(
            ids.contains(&on.id) && ids.contains(&remark.id),
            "{format}: {ids:?}"
        );
        drop(work);
        let again = WorkGraph::open_at(&path, &cascade()).await.expect("reopen");
        assert_eq!(again.format(), format);
        let at = again.high_water().await.expect("pin");
        let ids = again
            .recipient_ids_at(&["orchestrator".to_owned()], at)
            .await
            .expect("addressed after reopen");
        assert!(ids.contains(&remark.id), "{format}: {ids:?}");
        // A received item leaves the recipient's list on both shapes.
        again
            .record_receipts(
                std::slice::from_ref(&remark.id),
                &who("orchestrator"),
                ReceiptStage::Received,
            )
            .await
            .expect("receipt");
        let at = again.high_water().await.expect("pin");
        let ids = again
            .recipient_ids_at(&["orchestrator".to_owned()], at)
            .await
            .expect("addressed after receipt");
        assert!(!ids.contains(&remark.id), "{format}: {ids:?}");
    }
}
