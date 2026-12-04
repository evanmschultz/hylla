//! A lane is a linked worktree of the repository on its own branch. An
//! ingest of its folder, with no artifact or branch named, stores under the
//! main checkout's repository id and the lane's own branch, through the same
//! core function every entry uses: [`hylla_ingest::checkout_artifact`].

use std::num::NonZeroU32;

use camino::Utf8PathBuf;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::pipeline::IngestPipeline;
use hylla_ingest::testing;
use hylla_ingest::testing::git_repo::GitRepo;
use hylla_ingest::{GitCheckout, checkout_artifact};
use hylla_model::{ArtifactRef, NodeQuery, Scope, Snapshot};
use hylla_storage_sqlite::SqliteStorage;
use tempfile::TempDir;

async fn embedding_store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

fn utf8(path: std::path::PathBuf) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(path).expect("utf8 temp path")
}

/// The files the nodes stored under `artifact` are located in, sorted.
async fn stored_files(storage: &SqliteStorage, artifact: &ArtifactRef) -> Vec<String> {
    let page = storage
        .nodes_page(
            NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            },
            NonZeroU32::new(500).expect("nonzero"),
            None,
        )
        .await
        .expect("open nodes");
    assert!(!page.truncated, "{artifact}: more nodes than one page");
    let mut files: Vec<String> = page
        .items
        .iter()
        .filter_map(|node| node.core.locator.as_ref())
        .map(|locator| locator.file_path.to_string())
        .collect();
    files.sort();
    files.dedup();
    files
}

#[tokio::test]
async fn a_lane_ingests_under_the_main_checkouts_id_and_its_own_branch() {
    let temp = TempDir::new().expect("tempdir");
    let main_root = temp.path().join("checkout");
    std::fs::create_dir_all(&main_root).expect("the main checkout");
    let repo = GitRepo::init(&main_root);
    let on_main: &[(&str, &[u8])] = &[("lib.rs", b"fn foo() -> i32 {\n    1\n}\n")];
    repo.commit("main", None, on_main);
    repo.checkout("main", on_main);
    repo.set_origin("https://GitHub.com/a/b.git");
    let on_lane: &[(&str, &[u8])] = &[
        ("lib.rs", b"fn foo() -> i32 {\n    1\n}\n"),
        ("lane.rs", b"fn lane() -> i32 {\n    2\n}\n"),
    ];
    repo.commit("feature-x", Some("main"), on_lane);
    let lane_root = temp.path().join("lane");
    repo.add_worktree(&lane_root, "feature-x", on_lane);

    let storage = embedding_store().await;
    let (blobs, _blob_dir) = {
        let dir = TempDir::new().expect("blob tempdir");
        (FsBlobStore::new(utf8(dir.path().to_path_buf())), dir)
    };
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_language_servers(testing::serverless_languages())
        .with_content_embedding(testing::content_embedding_runtime())
        .with_embedding_units(testing::shipped_embedding_units());

    let cases = [
        ("the main checkout", utf8(main_root), "main", false),
        ("the lane", utf8(lane_root), "feature-x", true),
    ];
    for (name, root, branch, holds_lane_file) in cases {
        let artifact = checkout_artifact(&GitCheckout, &root, None, None)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            artifact,
            ArtifactRef::new("github.com/a/b", branch).unwrap(),
            "{name}"
        );
        let report = pipeline
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .unwrap_or_else(|e| panic!("{name}: ingest: {e}"));
        assert!(report.nodes_written > 0, "{name}");
        storage
            .get_artifact(&artifact)
            .await
            .unwrap_or_else(|e| panic!("{name}: not stored: {e}"));
        let files = stored_files(&storage, &artifact).await;
        assert!(files.iter().any(|f| f == "lib.rs"), "{name}: {files:?}");
        assert_eq!(
            files.iter().any(|f| f == "lane.rs"),
            holds_lane_file,
            "{name}: {files:?}"
        );
    }
}
