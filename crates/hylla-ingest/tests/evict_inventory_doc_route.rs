//! The locator-less `doc.Doc` paper root reaches the kind read from a real
//! pipeline ingest.
//!
//! `doc.Doc` is minted `locator: None`, so a `file_path` query is structurally
//! blind to it and only the kind-filtered read can see it. The two roots real
//! bage can produce are covered in `evict_inventory`'s own tests; the paper
//! root is not, because it needs the doc route.
//!
//! Everything is production: real on-disk SQLite, the real walker/router/runner,
//! Hylla's own pdfium loader, the real `DocLoadBuilder`, the real `FsBlobStore`,
//! the real apply path. pdfium comes from the shared test finder
//! (`hylla_test_support::pdfium`).

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_config::{Cascade, INGEST_DEFAULTS_TOML, Layer, resolve_file_root_kinds};
use hylla_ingest::{FileRootInventory, IngestPipeline, KindRoots, file_root_inventory};
use hylla_model::{ArtifactRef, NodeQuery, Scope, Snapshot};
use hylla_storage_sqlite::SqliteStorage;
use pretty_assertions::assert_eq;
use tempfile::TempDir;

fn blob_store(dir: &TempDir) -> FsBlobStore {
    FsBlobStore::new(
        Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 blob tempdir"),
    )
}

/// The declaration the kind read is a consumer of — resolved, never spelled.
fn declared_kinds() -> Vec<String> {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(INGEST_DEFAULTS_TOML).expect("valid defaults toml"));
    resolve_file_root_kinds(&cascade)
        .expect("defaults resolve")
        .value
}

/// THE ORACLE. One real `IngestPipeline` run over a tempdir holding one Rust
/// file and one two-page `paper.pdf`, into a real ON-DISK SQLite corpus,
/// compared as ONE literal pair: the whole kind-read inventory, and the number
/// of `doc.Page` rows open at HEAD.
///
/// The pair is what makes a degenerate loader visible — a loader returning
/// zero pages still mints the `doc.Doc` root, so only the paired count catches
/// it.
#[tokio::test]
async fn locator_less_doc_doc_root_reaches_the_kind_read_from_a_real_pipeline_ingest() {
    let Some(loader) = hylla_ingest::testing::pdfium_loader_or_skip(
        "locator_less_doc_doc_root_reaches_the_kind_read_from_a_real_pipeline_ingest",
    ) else {
        return;
    };
    let db_dir = TempDir::new().expect("db tempdir");
    let storage = SqliteStorage::open_local(
        db_dir.path().join("hylla.db"),
        hylla_model::GraphRole::Corpus,
        None,
    )
    .await
    .expect("open on-disk SQLite");
    // `open_local` yields a vector-LESS adapter, and an ingest carrying
    // eligible content is rejected before any write without a declaration.
    storage
        .configure_embedding_dim(hylla_ingest::testing::dimension())
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure schema");

    let repo_dir = TempDir::new().expect("repo tempdir");
    let repo = Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8 repo");
    std::fs::write(
        repo_dir.path().join("lib.rs"),
        "/// The one code root.\npub fn answer() -> u32 { 42 }\n",
    )
    .expect("write rust root");
    std::fs::write(
        repo_dir.path().join("paper.pdf"),
        hylla_test_support::pdf::paged_pdf_bytes(&[&["Hello Hylla"], &["Page two"]]),
    )
    .expect("write paper root");

    let blob_dir = TempDir::new().expect("blob tempdir");
    let artifact = ArtifactRef::new("example/evict-inventory-doc", "main").expect("artifact");

    IngestPipeline::new(storage.clone(), Some(loader), blob_store(&blob_dir))
        .with_position_request(hylla_ingest::testing::gitless_position_request())
        .with_language_servers(hylla_ingest::testing::serverless_languages())
        .with_content_embedding(hylla_ingest::testing::content_embedding_runtime())
        .with_embedding_units(hylla_ingest::testing::shipped_embedding_units())
        .ingest(
            &repo,
            artifact.clone(),
            Snapshot::committed(1).expect("committed snapshot"),
            hylla_ingest::testing::first_gitless_position(),
        )
        .await
        .expect("real ingest through the production pipeline");

    let scope = Scope::Artifact(artifact);
    let inventory = file_root_inventory(&storage, &scope, &declared_kinds())
        .await
        .expect("kind read drains HEAD");

    let mut pages = storage.nodes(NodeQuery {
        scope: Some(scope.clone()),
        kinds: vec!["doc.Page".into()],
        file_path: None,
        snapshot: None,
        axes: None,
    });
    let mut page_count = 0_usize;
    while let Some(row) = pages.next().await {
        row.expect("doc.Page row");
        page_count += 1;
    }

    assert_eq!(
        (inventory, page_count),
        (
            FileRootInventory {
                kinds: vec![
                    KindRoots {
                        kind: "file.Source".into(),
                        paths: vec![Utf8PathBuf::from("lib.rs")],
                    },
                    KindRoots {
                        kind: "doc.File".into(),
                        paths: Vec::new(),
                    },
                    KindRoots {
                        kind: "doc.Doc".into(),
                        paths: vec![Utf8PathBuf::from("paper.pdf")],
                    },
                    KindRoots {
                        kind: "plain-text.File".into(),
                        paths: Vec::new(),
                    },
                    KindRoots {
                        kind: "jsonl.File".into(),
                        paths: Vec::new(),
                    },
                    KindRoots {
                        kind: "dotenv.File".into(),
                        paths: Vec::new(),
                    },
                ],
            },
            2
        )
    );
}
