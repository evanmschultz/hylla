//! The ingest report must make the per-language embedding rule traceable, and
//! must refuse loudly when a language it built nodes for has no declared rule.
//!
//! A declaration nothing reports is indistinguishable from a hardcode, and a
//! language silently omitted from the report reads as "no code of that
//! language" rather than "governed by nothing".

use camino::Utf8PathBuf;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::report::EmbeddingRuleProvenance;
use hylla_ingest::{EmbeddingUnits, IngestError, IngestPipeline, testing};
use hylla_model::{ArtifactRef, Snapshot, UnitClass, UnitRules};
use hylla_storage_sqlite::SqliteStorage;
use tempfile::TempDir;

async fn store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
        .await
        .expect("open SQLite");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// A repo holding exactly one Rust file, so the language set under test is
/// unambiguous.
fn rust_repo() -> (TempDir, Utf8PathBuf) {
    let dir = TempDir::new().expect("tempdir");
    std::fs::write(
        dir.path().join("lib.rs"),
        "/// Adds two numbers.\npub fn add(a: u32, b: u32) -> u32 { a + b }\n",
    )
    .expect("write fixture source");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
    (dir, root)
}

fn blobs() -> (FsBlobStore, TempDir) {
    let dir = TempDir::new().expect("blob tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 blob tempdir");
    (FsBlobStore::new(root), dir)
}

#[tokio::test]
async fn report_names_the_declared_rule_for_each_ingested_language() {
    let storage = store().await;
    let (blob_store, _blob_dir) = blobs();
    let (_repo_dir, root) = rust_repo();

    let report = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage, None, blob_store)
        .with_position_request(testing::gitless_position_request())
        .with_language_servers(testing::serverless_languages())
        .with_content_embedding(testing::content_embedding_runtime())
        .with_embedding_units(testing::shipped_embedding_units())
        .ingest(
            &root,
            ArtifactRef::new("example/rule-provenance", "main").expect("artifact"),
            Snapshot::committed(1).expect("committed snapshot"),
            testing::first_gitless_position(),
        )
        .await
        .expect("declared ingest succeeds");

    let EmbeddingRuleProvenance::Declared { languages } = &report.embedding_rules else {
        panic!("a declared ingest must report its rules: {report:?}");
    };
    let rust = languages
        .iter()
        .find(|r| r.language == "rust")
        .unwrap_or_else(|| panic!("rust must be named: {languages:?}"));
    assert!(
        rust.content_embedded_kinds
            .iter()
            .any(|k| k == "function_item"),
        "the reported rule must carry the declaration's own kinds, not a label: {rust:?}"
    );
    assert!(
        !rust.graph_only_kinds.is_empty(),
        "the reported rule must carry every class the declaration names: {rust:?}"
    );
}

#[tokio::test]
async fn undeclared_language_fails_loud_naming_the_language() {
    let storage = store().await;
    let (blob_store, _blob_dir) = blobs();
    let (_repo_dir, root) = rust_repo();

    // Declares a language the walk never reaches, so the refusal is about the
    // missing rust rule and not about an empty declaration.
    let python_only = EmbeddingUnits::new([UnitRules::new(
        "python",
        [("function_definition".to_string(), UnitClass::Unit)],
    )
    .expect("distinct kinds")])
    .expect("one language");

    let err = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage, None, blob_store)
        .with_position_request(testing::gitless_position_request())
        .with_language_servers(testing::serverless_languages())
        .with_content_embedding(testing::content_embedding_runtime())
        .with_embedding_units(python_only)
        .ingest(
            &root,
            ArtifactRef::new("example/rule-provenance-undeclared", "main").expect("artifact"),
            Snapshot::committed(1).expect("committed snapshot"),
            testing::first_gitless_position(),
        )
        .await
        .expect_err("rust has no declared rule here");

    assert!(
        matches!(&err, IngestError::UndeclaredLanguageRule(e) if e.language == "rust"),
        "the refusal must be typed and name the language: {err:?}"
    );
    assert!(
        err.to_string().contains("`rust`"),
        "the message a user reads must name the language: {err}"
    );
}
