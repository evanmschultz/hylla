//! PLAN-TIME PROBE (scratch copy only, never in the repository): with
//! `Cargo.lock` removed from the skip list, does a real pipeline ingest mint a
//! colliding main-walk node beside the lockfile surface node?

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::pipeline::IngestPipeline;
use hylla_ingest::testing;
use hylla_model::{ArtifactRef, NodeQuery, Scope, Snapshot};
use hylla_storage::Storage;
use hylla_storage_libsql::LibsqlStorage;
use tempfile::TempDir;

#[tokio::test]
async fn planprobe_cargo_lock_collision() {
    let storage = LibsqlStorage::open_in_memory().await.expect("open");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("dim");
    storage.ensure_schema().await.expect("schema");
    let blob_dir = TempDir::new().unwrap();
    let blobs = FsBlobStore::new(Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).unwrap());
    let storage = std::sync::Arc::new(storage);
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::from_shared(storage.clone(), None, blobs)
        .with_content_embedding(testing::content_embedding_runtime());

    let repo = TempDir::new().unwrap();
    std::fs::write(repo.path().join("lib.rs"), "fn foo() -> i32 {\n    1\n}\n").unwrap();
    std::fs::write(
        repo.path().join("Cargo.lock"),
        "version = 3\n\n[[package]]\nname = \"root\"\nversion = \"1.0.0\"\ndependencies = [\"a\"]\n\n[[package]]\nname = \"a\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    let root = Utf8PathBuf::from_path_buf(repo.path().to_path_buf()).unwrap();
    let art = ArtifactRef::new("github.com/me/probe", "main").unwrap();

    let result = pipeline
        .ingest(&root, art.clone(), Snapshot::committed(1).unwrap())
        .await;
    match &result {
        Ok(report) => println!(
            "PLANPROBE ingest OK files_walked={} files_ingested={} nodes_written={}",
            report.files_walked, report.files_ingested, report.nodes_written
        ),
        Err(err) => println!("PLANPROBE ingest ERR {err:?}"),
    }

    let nodes: Vec<_> = storage
        .nodes(NodeQuery {
            scope: Some(Scope::Artifact(art.clone())),
            ..Default::default()
        })
        .map(|r| r.expect("node"))
        .collect()
        .await;
    for n in &nodes {
        let loc = format!("{:?}", n.core.locator);
        let id = format!("{:?}", n.core.id);
        if n.core.name.contains("Cargo.lock") || loc.contains("Cargo.lock") || id.contains("Cargo.lock") {
            println!("PLANPROBE node kind={} name={} id={id}", n.core.kind, n.core.name);
        }
    }
    println!("PLANPROBE total_nodes={}", nodes.len());
}
