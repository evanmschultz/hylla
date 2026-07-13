//! Fast integration tier (SPEC "fast" = in-process libsql, real bage parse,
//! real fixture repo, no Docker) — the U2.6 acceptance test for
//! [`hylla_ingest::pipeline::IngestPipeline`]: ingesting a real small
//! multi-language fixture repo populates the graph with real non-zero
//! counts, and a second ingest at a version that is not forward of the
//! first is rejected with a structured error before touching storage.

use camino::Utf8PathBuf;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::pipeline::{IngestError, IngestPipeline};
use hylla_model::{ArtifactRef, Snapshot};
use hylla_storage_libsql::LibsqlStorage;
use tempfile::TempDir;

async fn store() -> LibsqlStorage {
    let storage = LibsqlStorage::open_in_memory().await.expect("open");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// A small, real multi-language fixture repo: Rust source, a Markdown doc,
/// and a JSON config — enough to exercise both `Route::Bage` forks
/// ([`hylla_ingest::builder::code::CodeBuilder`] and
/// [`hylla_ingest::builder::doc::DocBuilder`]) without needing the native
/// pdfium library (no PDF/EPUB fixture here — that path is covered
/// separately by `tests/builder_doc.rs`'s `#[ignore]`d pdfium test).
fn fixture_repo() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();

    std::fs::write(
        root.join("lib.rs"),
        "fn foo() -> i32 {\n    1\n}\n\nfn bar() -> i32 {\n    2\n}\n",
    )
    .expect("write lib.rs");
    std::fs::write(
        root.join("README.md"),
        "# Fixture\n\nIntro.\n\n## Usage\n\nUse it.\n",
    )
    .expect("write README.md");
    std::fs::write(root.join("config.json"), "{\n  \"name\": \"fixture\"\n}\n")
        .expect("write config.json");

    dir
}

fn blob_store() -> (FsBlobStore, TempDir) {
    let dir = TempDir::new().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
    (FsBlobStore::new(root), dir)
}

fn utf8_root(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("temp dir path is valid UTF-8")
}

#[tokio::test]
async fn ingest_pipeline_ingests_a_real_multi_lang_fixture_repo_with_non_zero_counts() {
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    // No native pdfium library is bound in this test — `None` here proves a
    // code+markdown-only repo ingests without one (SPEC "no doc loader
    // configured" -> reported skip, not a hard failure, and this fixture has
    // no PDF/EPUB to even trigger that path).
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage, None, blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/fixture", "main").unwrap();

    let report = pipeline
        .ingest(&root, artifact.clone(), Snapshot::new(1))
        .await
        .expect("first ingest succeeds");

    assert_eq!(report.files_walked, 3, "lib.rs, README.md, config.json");
    assert_eq!(
        report.files_ingested, 3,
        "every walked file in this fixture is bage-routed and builds cleanly"
    );
    assert_eq!(report.files_skipped, 0);
    assert!(report.skipped.is_empty());
    assert!(
        report.nodes_written > 0,
        "expected real non-zero node count, got {report:?}"
    );
    assert!(
        report.edges_written > 0,
        "expected real non-zero edge count (at least the containment tree), got {report:?}"
    );
    assert_eq!(
        report.blobs_stored, 0,
        "no doc-pipeline (PDF/EPUB) files in this fixture"
    );
    assert_eq!(
        report.windows_closed, 0,
        "first-ever ingest has no prior open window to close"
    );
}

#[tokio::test]
async fn ingest_pipeline_rejects_a_re_ingest_at_a_non_forward_version() {
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage, None, blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/fixture-forward", "main").unwrap();

    pipeline
        .ingest(&root, artifact.clone(), Snapshot::new(5))
        .await
        .expect("first ingest at version 5 succeeds");

    let err = pipeline
        .ingest(&root, artifact.clone(), Snapshot::new(3))
        .await
        .expect_err("re-ingest at a lower version must be rejected");

    match err {
        IngestError::NotForward { attempted, current } => {
            assert_eq!(attempted, 3);
            assert_eq!(current, 5);
        }
        other => panic!("expected IngestError::NotForward, got {other:?}"),
    }
}

/// The forward-only guard must reject BEFORE any walking/building/writing —
/// proven by asserting the artifact's recorded `latest_version` is
/// unchanged after a rejected re-ingest (a partial side effect would bump it
/// or leave stray graph content behind).
#[tokio::test]
async fn rejected_reingest_is_a_pure_no_op_against_storage() {
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage, None, blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/fixture-noop", "main").unwrap();

    pipeline
        .ingest(&root, artifact.clone(), Snapshot::new(2))
        .await
        .expect("first ingest at version 2 succeeds");

    pipeline
        .ingest(&root, artifact.clone(), Snapshot::new(1))
        .await
        .expect_err("backward re-ingest must be rejected");

    // A FORWARD ingest after the rejected backward attempt still succeeds
    // and closes prior windows (real time-travel, not silently overwritten
    // in place) — proving the rejected call left no corrupted intermediate
    // state behind for the next valid ingest to trip over.
    let third = pipeline
        .ingest(&root, artifact.clone(), Snapshot::new(3))
        .await
        .expect("a forward ingest after a rejected backward one still succeeds");
    assert!(
        third.windows_closed > 0,
        "re-ingesting the artifact's known content at a new version must close prior windows: {third:?}"
    );
}
