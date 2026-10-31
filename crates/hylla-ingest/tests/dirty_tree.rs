//! Ingest refuses uncommitted changes to the files it would read, and only
//! those (DL-673 item 1).
//!
//! Real git repos made with the `git` binary, the real SQLite adapter on a
//! file, and row counts read through a second connection. A path Hylla's
//! ignore rules leave out (the branch's committed `.ignore` files, the call's
//! ignore list) never refuses: the ingest does not read it.

use camino::{Utf8Path, Utf8PathBuf};
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::CallIgnore;
use hylla_ingest::pipeline::{IngestError, IngestPipeline};
use hylla_ingest::testing;
use hylla_model::{ArtifactRef, Snapshot};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixtures::{CorpusRowCounts, corpus_row_counts};
use tempfile::TempDir;

/// One repo on `main` plus a corpus file the tests ingest it into.
struct World {
    _repo: TempDir,
    root: Utf8PathBuf,
    _data: TempDir,
    db: std::path::PathBuf,
    _blobs: TempDir,
    blob_root: Utf8PathBuf,
    artifact: ArtifactRef,
}

impl World {
    /// A repo on `main` whose one commit holds `files`, checked out clean.
    fn committed(files: &[(&str, &str)]) -> Self {
        let repo = TempDir::new().expect("repo dir");
        let root = utf8(repo.path());
        for (path, body) in files {
            write(&root, path, body);
        }
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["add", "-A"]);
        git(
            &root,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t.test",
                "commit",
                "-qm",
                "c1",
            ],
        );
        let data = TempDir::new().expect("data dir");
        let db = data.path().join("hylla.db");
        let blobs = TempDir::new().expect("blob dir");
        let blob_root = utf8(blobs.path());
        Self {
            _repo: repo,
            root,
            _data: data,
            db,
            _blobs: blobs,
            blob_root,
            artifact: ArtifactRef::new("github.com/me/dirty-tree", "main").expect("artifact"),
        }
    }

    async fn pipeline(
        &self,
        ignore: CallIgnore,
    ) -> IngestPipeline<SqliteStorage, PdfiumDocLoader, FsBlobStore> {
        let storage = SqliteStorage::open_local(&self.db).await.expect("open");
        storage
            .configure_embedding_dim(testing::dimension())
            .expect("dimension");
        storage.ensure_schema().await.expect("schema");
        IngestPipeline::new(storage, None, FsBlobStore::new(self.blob_root.clone()))
            .with_language_servers(testing::serverless_languages())
            .with_content_embedding(testing::content_embedding_runtime())
            .with_embedding_units(testing::shipped_embedding_units())
            .with_call_ignore(ignore)
    }

    async fn ingest(
        &self,
        ignore: CallIgnore,
        snapshot: i64,
    ) -> Result<hylla_ingest::IngestReport, Box<IngestError<hylla_doc::DocLoadError>>> {
        self.pipeline(ignore)
            .await
            .ingest(
                &self.root,
                self.artifact.clone(),
                Snapshot::committed(snapshot).expect("snapshot"),
            )
            .await
            .map_err(Box::new)
    }

    fn rows(&self) -> CorpusRowCounts {
        corpus_row_counts(&self.db)
    }
}

fn utf8(path: &std::path::Path) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(path.to_path_buf()).expect("utf-8 temp path")
}

fn write(root: &Utf8Path, path: &str, body: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().expect("parent").as_std_path()).expect("dirs");
    std::fs::write(path.as_std_path(), body).expect("write");
}

fn git(root: &Utf8Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(root.as_std_path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("run git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn dirty_paths<E: std::error::Error + Send + Sync + 'static>(
    result: Result<hylla_ingest::IngestReport, Box<IngestError<E>>>,
) -> Vec<String> {
    match result.map_err(|error| *error) {
        Err(IngestError::DirtyTree { paths, .. }) => paths,
        other => panic!("expected DirtyTree, got {other:?}"),
    }
}

const LIB: &str = "pub fn kept() -> i32 {\n    1\n}\n";

/// An edit to a file the ingest reads refuses, naming the file and the
/// remedy, and no table the ingest writes gains or loses a row.
#[tokio::test]
async fn dirty_included_file_refuses_before_any_write() {
    let world = World::committed(&[("lib.rs", LIB)]);
    world
        .ingest(CallIgnore::none(), 1)
        .await
        .expect("a clean tree ingests");
    let before = world.rows();
    assert!(
        before.nodes > 0 && before.edges > 0,
        "precondition: {before:?}"
    );

    write(&world.root, "lib.rs", "pub fn kept() -> i32 {\n    2\n}\n");
    write(&world.root, "new.rs", "pub fn added() {}\n");
    let refused = world.ingest(CallIgnore::none(), 2).await;
    let text = format!("{}", refused.as_ref().expect_err("dirty refuses"));
    assert_eq!(dirty_paths(refused), ["lib.rs", "new.rs"]);
    assert!(
        text.contains("lib.rs") && text.contains("commit them") && text.contains("ignore"),
        "the refusal names the paths and the remedy: {text}"
    );
    assert!(!text.contains("allow_dirty"), "no retired escape: {text}");
    assert_eq!(world.rows(), before, "a refused ingest wrote rows");
}

/// A changed or new file a committed `.ignore` rule leaves out is not read,
/// so it never refuses. The control: the same tree with an included edit
/// refuses, naming only that edit.
#[tokio::test]
async fn dirty_file_under_a_committed_ignore_rule_does_not_refuse() {
    let world = World::committed(&[
        ("lib.rs", LIB),
        (".ignore", "scratch/\n*.local.rs\n"),
        ("gen.local.rs", "pub fn local() {}\n"),
    ]);
    write(&world.root, "gen.local.rs", "pub fn local_edited() {}\n");
    write(
        &world.root,
        "scratch/deep/notes.rs",
        "pub fn untracked() {}\n",
    );
    write(&world.root, "other.local.rs", "pub fn untracked_too() {}\n");
    let report = world
        .ingest(CallIgnore::none(), 1)
        .await
        .expect("ignored dirt never refuses");
    assert!(report.files_ingested >= 1, "{report:?}");

    write(&world.root, "lib.rs", "pub fn kept() -> i32 {\n    3\n}\n");
    assert_eq!(
        dirty_paths(world.ingest(CallIgnore::none(), 2).await),
        ["lib.rs"],
        "only the included edit is named"
    );
}

/// The call's own ignore list ("temporarily ignored", DL-673 item 1) leaves
/// a path out of the dirty check exactly as it leaves it out of the walk.
#[tokio::test]
async fn dirty_file_under_the_call_ignore_list_does_not_refuse() {
    let world = World::committed(&[("lib.rs", LIB), ("wip.rs", "pub fn wip() {}\n")]);
    write(&world.root, "wip.rs", "pub fn wip_edited() {}\n");
    write(&world.root, "tmp/probe.rs", "pub fn probe() {}\n");
    assert_eq!(
        dirty_paths(world.ingest(CallIgnore::none(), 1).await),
        ["tmp/probe.rs", "wip.rs"],
        "the control: without the list both refuse"
    );
    let ignore = CallIgnore::new(&["wip.rs", "tmp/"]).expect("patterns");
    world
        .ingest(ignore, 1)
        .await
        .expect("dirt the call ignores never refuses");
}

/// The rules come from the committed `.ignore`, never the disk: an
/// uncommitted edit to `.ignore` counts as dirt, even one that would list
/// `.ignore` itself.
#[tokio::test]
async fn uncommitted_edit_to_a_dot_ignore_file_refuses() {
    let world = World::committed(&[("lib.rs", LIB), (".ignore", "scratch/\n")]);
    write(&world.root, ".ignore", "scratch/\nlib.rs\n.ignore\n");
    assert_eq!(
        dirty_paths(world.ingest(CallIgnore::none(), 1).await),
        [".ignore"]
    );
}
