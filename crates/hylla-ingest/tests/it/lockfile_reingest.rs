//! A package a lock file no longer states is closed at the next ingest.
//!
//! A `deps.Package` id carries its version and the node has no locator, so
//! nothing keyed on a file path reaches it. These tests ingest a committed
//! tree twice through the real pipeline and real SQLite, and read which
//! packages and `depends_on` edges are open at HEAD and at the first snapshot.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use futures::TryStreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_deps::{
    DEP_PACKAGE_SEGMENT, DepDrift, DriftKind, LockSource, LockedDep, dep_package_id,
    land_drift_findings,
};
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::IngestReport;
use hylla_ingest::pipeline::IngestPipeline;
use hylla_ingest::testing;
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Node, NodeCore, NodeId,
    NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
};
use hylla_storage_sqlite::SqliteStorage;
use pretty_assertions::assert_eq;
use tempfile::TempDir;

const PACKAGE_KIND_PREFIX: &str = "deps.Package.";

/// A committed git tree on branch `main`, ingested as a branch is.
struct Repo {
    _dir: TempDir,
    root: Utf8PathBuf,
    _blobs: TempDir,
    storage: SqliteStorage,
    pipeline: IngestPipeline<SqliteStorage, PdfiumDocLoader, FsBlobStore>,
    artifact: ArtifactRef,
}

fn git(dir: &Utf8Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

impl Repo {
    async fn new(name: &str) -> Self {
        let dir = TempDir::new().expect("repo tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 repo");
        git(&root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("lib.rs"), "pub fn answer() -> u32 { 42 }\n").expect("lib.rs");
        let blobs = TempDir::new().expect("blob tempdir");
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(testing::dimension())
            .expect("configure embedding dimension before schema");
        storage.ensure_schema().await.expect("schema");
        let pipeline = IngestPipeline::new(
            storage.clone(),
            None,
            FsBlobStore::new(
                Utf8PathBuf::from_path_buf(blobs.path().to_path_buf()).expect("utf8 blobs"),
            ),
        )
        .with_language_servers(testing::serverless_languages())
        .with_content_embedding(testing::content_embedding_runtime())
        .with_embedding_units(testing::shipped_embedding_units());
        Self {
            _dir: dir,
            root,
            _blobs: blobs,
            storage,
            pipeline,
            artifact: ArtifactRef::new(format!("example/{name}"), "main").expect("artifact"),
        }
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, text).expect("write");
    }

    fn remove(&self, path: &str) {
        std::fs::remove_file(self.root.join(path)).expect("remove");
    }

    /// Commits the tree and ingests it at snapshot `n`.
    async fn commit_and_ingest(&self, n: i64) -> IngestReport {
        git(&self.root, &["add", "-A"]);
        git(
            &self.root,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                &format!("snapshot {n}"),
            ],
        );
        self.pipeline
            .ingest(
                &self.root,
                self.artifact.clone(),
                Snapshot::committed(n).expect("snapshot"),
            )
            .await
            .expect("ingest")
    }

    fn scope(&self) -> Scope {
        Scope::Artifact(self.artifact.clone())
    }

    /// The open `deps.Package` nodes by id, as their names, at `at` or at HEAD.
    async fn packages(&self, at: Option<i64>) -> BTreeMap<NodeId, String> {
        self.storage
            .nodes(NodeQuery {
                scope: Some(self.scope()),
                snapshot: at.map(|n| SnapshotPredicate::at(Snapshot::committed(n).expect("n"))),
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
            .await
            .expect("nodes")
            .into_iter()
            .filter(|n| n.core.kind.starts_with(PACKAGE_KIND_PREFIX))
            .map(|n| (n.core.id, n.core.name.to_string()))
            .collect()
    }

    /// Each open package's name with the snapshot its open row started at.
    async fn package_starts(&self) -> BTreeMap<String, i64> {
        self.storage
            .nodes(NodeQuery {
                scope: Some(self.scope()),
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
            .await
            .expect("nodes")
            .into_iter()
            .filter(|n| n.core.kind.starts_with(PACKAGE_KIND_PREFIX))
            .map(|n| (n.core.name.to_string(), n.version.snapshot_start.value()))
            .collect()
    }

    /// The `flags` edges into `target`, open at `at` or at HEAD.
    async fn flags_into(&self, target: &NodeId, at: Option<i64>) -> usize {
        self.storage
            .edges(EdgeQuery {
                scope: Some(self.scope()),
                to: Some(target.clone()),
                snapshot: at.map(|n| SnapshotPredicate::at(Snapshot::committed(n).expect("n"))),
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
            .await
            .expect("edges")
            .into_iter()
            .filter(|e| e.relation_kind.as_deref() == Some("flags"))
            .count()
    }

    async fn package_names(&self, at: Option<i64>) -> BTreeSet<String> {
        self.packages(at).await.into_values().collect()
    }

    /// The open edges whose two ends are packages, as (from, to, verb) names.
    async fn package_edges(&self, at: Option<i64>) -> BTreeSet<(String, String, String)> {
        let every_package: BTreeMap<NodeId, String> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope()),
                snapshot: Some(SnapshotPredicate::AtOrAfter(
                    Snapshot::committed(1).expect("first"),
                )),
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
            .await
            .expect("nodes")
            .into_iter()
            .filter(|n| n.core.kind.starts_with(PACKAGE_KIND_PREFIX))
            .map(|n| (n.core.id, n.core.name.to_string()))
            .collect();
        self.storage
            .edges(EdgeQuery {
                scope: Some(self.scope()),
                snapshot: at.map(|n| SnapshotPredicate::at(Snapshot::committed(n).expect("n"))),
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
            .await
            .expect("edges")
            .into_iter()
            .filter_map(|e| {
                Some((
                    every_package.get(&e.from)?.clone(),
                    every_package.get(&e.to)?.clone(),
                    e.relation_kind.map(|v| v.to_string()).unwrap_or_default(),
                ))
            })
            .collect()
    }

    /// The open `depends_on` edges, as (from, to) ids, at `at` or at HEAD.
    async fn package_edge_ids(&self, at: Option<i64>) -> BTreeSet<(String, String)> {
        self.storage
            .edges(EdgeQuery {
                scope: Some(self.scope()),
                kinds: vec!["depends_on".into()],
                snapshot: at.map(|n| SnapshotPredicate::at(Snapshot::committed(n).expect("n"))),
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
            .await
            .expect("edges")
            .into_iter()
            .map(|e| (e.from.to_string(), e.to.to_string()))
            .collect()
    }
}

fn names(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn edges(items: &[(&str, &str)]) -> BTreeSet<(String, String, String)> {
    items
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned(), "depends_on".to_owned()))
        .collect()
}

const LOCK_V1: &str = r#"
[[package]]
name = "app"
version = "0.1.0"
dependencies = ["itoa", "serde"]

[[package]]
name = "itoa"
version = "1.0.0"

[[package]]
name = "serde"
version = "1.0.1"
"#;

/// `serde` moves to 1.0.2 and `itoa` leaves the lock.
const LOCK_V2: &str = r#"
[[package]]
name = "app"
version = "0.1.0"
dependencies = ["serde"]

[[package]]
name = "serde"
version = "1.0.2"
"#;

#[tokio::test]
async fn a_package_the_lock_file_no_longer_states_is_closed_and_history_keeps_it() {
    let repo = Repo::new("lock-update").await;
    repo.write("Cargo.lock", LOCK_V1);
    repo.commit_and_ingest(1).await;
    repo.write("Cargo.lock", LOCK_V2);
    repo.commit_and_ingest(2).await;

    assert_eq!(
        (
            repo.package_names(None).await,
            repo.package_edges(None).await
        ),
        (
            names(&["app 0.1.0", "serde 1.0.2"]),
            edges(&[("app 0.1.0", "serde 1.0.2")]),
        ),
        "only what the new lock states is open at HEAD"
    );
    assert_eq!(
        (
            repo.package_names(Some(1)).await,
            repo.package_edges(Some(1)).await
        ),
        (
            names(&["app 0.1.0", "itoa 1.0.0", "serde 1.0.1"]),
            edges(&[("app 0.1.0", "itoa 1.0.0"), ("app 0.1.0", "serde 1.0.1")]),
        ),
        "a read at the first snapshot still shows the old lock"
    );
}

#[tokio::test]
async fn a_deleted_lock_file_closes_every_package_it_stated() {
    let repo = Repo::new("lock-delete").await;
    repo.write("Cargo.lock", LOCK_V1);
    repo.commit_and_ingest(1).await;
    repo.remove("Cargo.lock");
    repo.commit_and_ingest(2).await;

    assert_eq!(
        (
            repo.package_names(None).await,
            repo.package_edges(None).await
        ),
        (BTreeSet::new(), BTreeSet::new()),
        "no package of a deleted lock file is open at HEAD"
    );
    assert_eq!(
        repo.package_names(Some(1)).await,
        names(&["app 0.1.0", "itoa 1.0.0", "serde 1.0.1"]),
        "a read at the first snapshot still shows the deleted lock's packages"
    );
}

#[tokio::test]
async fn a_finding_that_flags_a_closed_package_loses_its_edge_at_head() {
    let repo = Repo::new("lock-finding").await;
    repo.write("Cargo.lock", LOCK_V1);
    repo.commit_and_ingest(1).await;
    // `LOCK_V1` writes no source, so `itoa` is a path pin.
    let pin = LockedDep {
        package: "itoa".into(),
        version: "1.0.0".into(),
        source: LockSource::Path(None),
        checksums: Vec::new(),
    };
    let itoa = dep_package_id(&repo.artifact, "cargo", &pin);
    land_drift_findings(
        &repo.storage,
        &repo.artifact,
        Snapshot::committed(1).expect("snapshot"),
        &Utf8PathBuf::from("Cargo.toml"),
        &[DepDrift {
            package: "itoa".into(),
            ecosystem: "cargo".into(),
            kind: DriftKind::LockOnly,
            manifest_version: None,
            locked_version: Some("1.0.0".into()),
        }],
        &HashMap::from([("itoa".to_owned(), itoa.clone())]),
    )
    .await
    .expect("land a finding that flags itoa");
    assert_eq!(
        repo.flags_into(&itoa, None).await,
        1,
        "precondition: flagged"
    );

    repo.write("Cargo.lock", LOCK_V2);
    repo.commit_and_ingest(2).await;

    assert_eq!(
        (
            repo.flags_into(&itoa, None).await,
            repo.flags_into(&itoa, Some(1)).await
        ),
        (0, 1),
        "the flags edge into the closed package closes with it; history keeps it"
    );
}

/// The root lock file of a workspace and a nested one, as this repository has.
const ROOT_LOCK: &str = r#"
[[package]]
name = "core"
version = "1.0.0"
dependencies = ["shared"]

[[package]]
name = "shared"
version = "2.0.0"
"#;

const NESTED_LOCK_V1: &str = r#"
[[package]]
name = "tauri-app"
version = "0.1.0"
dependencies = ["shared", "tokio"]

[[package]]
name = "shared"
version = "2.0.0"

[[package]]
name = "tokio"
version = "1.0.0"
"#;

const NESTED_LOCK_V2: &str = r#"
[[package]]
name = "tauri-app"
version = "0.1.0"
dependencies = ["shared", "tokio"]

[[package]]
name = "shared"
version = "2.0.0"

[[package]]
name = "tokio"
version = "1.1.0"
"#;

#[tokio::test]
async fn two_lock_files_never_close_each_others_packages_and_an_unchanged_package_keeps_its_row() {
    let repo = Repo::new("two-locks").await;
    repo.write("Cargo.lock", ROOT_LOCK);
    repo.write("app/src-tauri/Cargo.lock", NESTED_LOCK_V1);
    repo.commit_and_ingest(1).await;
    repo.write("app/src-tauri/Cargo.lock", NESTED_LOCK_V2);
    repo.commit_and_ingest(2).await;

    let starts = repo.package_starts().await;
    let first = Snapshot::committed(1).expect("first").value();
    assert_eq!(
        (
            starts.keys().cloned().collect::<BTreeSet<_>>(),
            repo.package_edges(None).await
        ),
        (
            names(&[
                "core 1.0.0",
                "shared 2.0.0",
                "tauri-app 0.1.0",
                "tokio 1.1.0"
            ]),
            edges(&[
                ("core 1.0.0", "shared 2.0.0"),
                ("tauri-app 0.1.0", "shared 2.0.0"),
                ("tauri-app 0.1.0", "tokio 1.1.0"),
            ]),
        ),
        "the root lock's packages stay open beside the nested lock's new ones"
    );
    assert_eq!(
        (starts["core 1.0.0"], starts["shared 2.0.0"]),
        (first, first),
        "a package both ingests state unchanged keeps its first open row"
    );
}

/// The lock of `LOCK_V1` as an unfinished merge leaves it: the reader refuses it.
const LOCK_CONFLICTED: &str = r#"
[[package]]
name = "app"
version = "0.1.0"
dependencies = ["itoa", "serde"]

<<<<<<< HEAD
[[package]]
name = "itoa"
version = "1.0.0"
=======
[[package]]
name = "itoa"
version = "1.0.1"
>>>>>>> other

[[package]]
name = "serde"
version = "1.0.1"
"#;

/// `LOCK_V1` less `itoa`.
const LOCK_V1_LESS_ITOA: &str = r#"
[[package]]
name = "app"
version = "0.1.0"
dependencies = ["serde"]

[[package]]
name = "serde"
version = "1.0.1"
"#;

#[tokio::test]
async fn a_lock_file_the_reader_refuses_closes_none_of_its_packages() {
    let repo = Repo::new("lock-refused").await;
    repo.write("Cargo.lock", LOCK_V1);
    repo.commit_and_ingest(1).await;
    let stated = (
        names(&["app 0.1.0", "itoa 1.0.0", "serde 1.0.1"]),
        edges(&[("app 0.1.0", "itoa 1.0.0"), ("app 0.1.0", "serde 1.0.1")]),
    );

    repo.write("Cargo.lock", LOCK_CONFLICTED);
    let report = repo.commit_and_ingest(2).await;
    let refused: Vec<(&str, bool)> = report
        .lockfile_dependencies
        .iter()
        .filter_map(|r| Some((r.path.as_str(), r.not_read.as_ref()?.shadowed)))
        .collect();
    assert_eq!(
        refused,
        [("Cargo.lock", false)],
        "the report names the refused lock"
    );
    assert_eq!(
        (
            repo.package_names(None).await,
            repo.package_edges(None).await
        ),
        stated,
        "a lock the reader refused keeps every package and edge it stated open"
    );

    repo.write("Cargo.lock", LOCK_V1_LESS_ITOA);
    repo.commit_and_ingest(3).await;
    assert_eq!(
        (
            repo.package_names(None).await,
            repo.package_edges(None).await
        ),
        (
            names(&["app 0.1.0", "serde 1.0.1"]),
            edges(&[("app 0.1.0", "serde 1.0.1")]),
        ),
        "a readable lock again closes exactly the package it dropped"
    );
}

/// `LOCK_V1` with `itoa` and `serde` from crates.io.
const LOCK_FROM_CRATES_IO: &str = r#"
[[package]]
name = "app"
version = "0.1.0"
dependencies = ["itoa", "serde"]

[[package]]
name = "itoa"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "serde"
version = "1.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;

/// A store written before registry pins were named by their registry
/// identity holds their ids in the ecosystem form. A re-ingest closes those
/// rows and their edges and opens the new form in the same apply, so HEAD
/// holds one form and the first snapshot keeps the old one.
#[tokio::test]
async fn a_re_ingest_replaces_ecosystem_form_package_ids_with_registry_identities() {
    let repo = Repo::new("id-forms").await;
    let first = Snapshot::committed(1).expect("first");
    let ecosystem_form = |name: &str, version: &str| {
        NodeIdBuilder::new(&repo.artifact)
            .segment(DEP_PACKAGE_SEGMENT)
            .segment("cargo")
            .segment(name)
            .segment(version)
            .build()
    };
    let package = |id: NodeId, name: &str| Node {
        core: NodeCore {
            id,
            scope: repo.scope(),
            kind: "deps.Package.cargo".into(),
            name: name.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(first),
        enrichment: None,
    };
    let depends_on = |from: &NodeId, to: &NodeId| Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("depends_on".into()),
        scope: repo.scope(),
        algo_provenance: "hylla-deps@0.0.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(first),
    };
    let app = ecosystem_form("app", "0.1.0");
    let old_itoa = ecosystem_form("itoa", "1.0.0");
    let old_serde = ecosystem_form("serde", "1.0.1");
    // The store publishes the first snapshot by an ingest; the old rows are
    // written into it as that snapshot held them.
    repo.commit_and_ingest(1).await;
    repo.storage
        .apply(ChangeSet {
            scope: repo.scope(),
            evict_file_paths: Vec::new(),
            nodes: vec![
                package(app.clone(), "app 0.1.0"),
                package(old_itoa.clone(), "itoa 1.0.0"),
                package(old_serde.clone(), "serde 1.0.1"),
            ],
            edges: vec![depends_on(&app, &old_itoa), depends_on(&app, &old_serde)],
        })
        .await
        .expect("plant the ecosystem-form rows");

    repo.write("Cargo.lock", LOCK_FROM_CRATES_IO);
    repo.commit_and_ingest(2).await;

    let new_itoa = format!("{}/deps-package/crates.io/itoa@1.0.0", repo.artifact);
    let new_serde = format!("{}/deps-package/crates.io/serde@1.0.1", repo.artifact);
    let ids = |rows: BTreeMap<NodeId, String>| -> BTreeSet<String> {
        rows.into_keys().map(|id| id.to_string()).collect()
    };
    assert_eq!(
        (
            ids(repo.packages(None).await),
            repo.package_edge_ids(None).await
        ),
        (
            BTreeSet::from([app.to_string(), new_itoa.clone(), new_serde.clone()]),
            BTreeSet::from([(app.to_string(), new_itoa), (app.to_string(), new_serde)]),
        ),
        "HEAD holds only the registry-identity form"
    );
    assert_eq!(
        (
            ids(repo.packages(Some(1)).await),
            repo.package_edge_ids(Some(1)).await
        ),
        (
            BTreeSet::from([app.to_string(), old_itoa.to_string(), old_serde.to_string()]),
            BTreeSet::from([
                (app.to_string(), old_itoa.to_string()),
                (app.to_string(), old_serde.to_string()),
            ]),
        ),
        "the first snapshot keeps the ecosystem form"
    );
}
