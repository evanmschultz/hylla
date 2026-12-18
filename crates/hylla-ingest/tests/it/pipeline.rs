//! Fast integration tier ("fast" =in-process SQLite, real bage parse,
//! real fixture repo, no Docker) — the acceptance test for
//! [`hylla_ingest::pipeline::IngestPipeline`]: ingesting a real small
//! multi-language fixture repo populates the graph with real non-zero
//! counts, and a second ingest at a version that is not forward of the
//! first is rejected with a structured error before touching storage.

use camino::Utf8PathBuf;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::pipeline::{IngestError, IngestPipeline};
use hylla_ingest::testing;
use hylla_model::{ArtifactRef, Snapshot};
use hylla_storage::{ArtifactMeta, Storage, StorageError, WorkingOpen, WorkingSetOp};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixtures::make_located_node;
use tempfile::TempDir;

async fn store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// Store matching the shared fixture declaration's vector width.
async fn embedding_store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// Pipeline carrying the shared fixture embedding declaration, for the tests
/// whose subject is downstream of the eligible-content declaration gate.
fn embedding_pipeline(
    storage: SqliteStorage,
    blobs: FsBlobStore,
) -> IngestPipeline<SqliteStorage, PdfiumDocLoader, FsBlobStore> {
    IngestPipeline::new(storage, None, blobs)
        .with_language_servers(testing::serverless_languages())
        .with_content_embedding(testing::content_embedding_runtime())
        .with_embedding_units(testing::shipped_embedding_units())
}

/// A small, real multi-language fixture repo: Rust source, a Markdown doc,
/// and a JSON config — enough to exercise both `Route::Bage` forks
/// ([`hylla_ingest::builder::code::CodeBuilder`] and
/// [`hylla_ingest::builder::doc::DocBuilder`]) without needing the native
/// pdfium library (no PDF/EPUB fixture here — that path is covered
/// separately by `tests/it/builder_doc.rs`'s real-pdfium test).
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

#[derive(Clone, Copy)]
enum RetainedCallerRoute {
    Full,
    Update,
}

impl RetainedCallerRoute {
    fn name(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Update => "update",
        }
    }
}

/// Path endpoints must have an open node window; this does not bind edges to node UUIDs.
async fn open_edge_endpoint_violations(
    storage: &SqliteStorage,
    scope: &hylla_model::Scope,
    through: Snapshot,
) -> Vec<(
    hylla_model::NodeId,
    hylla_model::NodeId,
    hylla_model::NodeId,
)> {
    use futures::TryStreamExt;
    use hylla_model::EdgeQuery;

    // Ruling 2 hides a link with a closed recorded end at HEAD. Inspect the writer's rows instead.
    let mut edges: Vec<hylla_model::Edge> = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(hylla_model::SnapshotPredicate::AtOrBefore(through)),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("stored edges");
    edges.retain(|edge| edge.version.is_open());
    assert!(!edges.is_empty(), "endpoint oracle must read an open edge");
    let mut violations = Vec::new();
    for edge in edges {
        for endpoint in [&edge.from, &edge.to] {
            let windows = storage
                .node_windows(scope, endpoint)
                .await
                .expect("endpoint windows");
            if !windows.iter().any(|window| window.end.is_none()) {
                violations.push((edge.from.clone(), edge.to.clone(), endpoint.clone()));
            }
        }
    }
    violations
}

async fn retained_caller_reversioned_target_case(route: RetainedCallerRoute) {
    use hylla_model::{NodeQuery, Scope, SnapshotPredicate};

    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let repo = TempDir::new().expect("tempdir");
    let root = utf8_root(&repo);
    let workspace_dir = TempDir::new().expect("workspace tempdir");
    let workspace = utf8_root(&workspace_dir);
    // The call rust-analyzer finds: `foo` calls `bar`, in another file.
    let server = testing::scripted_server_as("rust", &[&testing::calls(&[("foo", "bar")])]);
    let pipeline = embedding_pipeline(storage.clone(), blobs).with_language_servers(
        server
            .clone()
            .in_workspace_root(workspace.clone())
            .with_session_bounds(hylla_ingest::SessionBounds {
                initialize_timeout: std::time::Duration::from_secs(60),
                call_timeout: std::time::Duration::from_secs(10),
                rename_deadline: std::time::Duration::from_secs(10),
                rename_retry: std::time::Duration::from_millis(50),
                query_deadline: std::time::Duration::from_secs(10),
                query_retry: std::time::Duration::from_millis(50),
                ready_deadline: std::time::Duration::from_secs(120),
                ready_retry: std::time::Duration::from_millis(50),
                shutdown_timeout: std::time::Duration::from_secs(2),
                exit_deadline: std::time::Duration::from_secs(2),
                exit_poll: std::time::Duration::from_millis(20),
                ..Default::default()
            })
            .with_session_pool_policy(hylla_ingest::SessionPoolPolicy {
                idle_timeout: std::time::Duration::ZERO,
                max_idle: 0,
                query_parallelism: std::num::NonZeroUsize::MIN,
                query_in_flight: std::num::NonZeroUsize::new(4).expect("nonzero"),
            }),
    );
    std::fs::create_dir(root.join("src")).expect("src dir");
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"edge_lock\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .expect("manifest");
    std::fs::write(
        root.join("src/lib.rs"),
        "mod callee;\nuse callee::bar;\npub fn foo() -> i32 {\n    bar()\n}\n",
    )
    .expect("caller file");
    std::fs::write(
        root.join("src/callee.rs"),
        "pub fn bar() -> i32 {\n    2\n}\n",
    )
    .expect("callee file");
    let artifact =
        ArtifactRef::new(format!("github.com/me/edge-{}", route.name()), "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    async fn call_windows(
        storage: &SqliteStorage,
        scope: &Scope,
        from: &hylla_model::NodeId,
        to: &hylla_model::NodeId,
    ) -> Vec<hylla_storage::RowWindowTimes> {
        storage
            .edge_windows(scope, from, to, "depends_on", Some("calls"))
            .await
            .expect("call edge windows")
    }
    let (s1, s2) = (
        Snapshot::committed(1).unwrap(),
        Snapshot::committed(2).unwrap(),
    );
    pipeline
        .ingest(&root, artifact.clone(), s1)
        .await
        .expect("seed caller and callee");
    let at_s1 = NodeQuery {
        scope: Some(scope.clone()),
        snapshot: Some(SnapshotPredicate::at(s1)),
        ..Default::default()
    };
    let old_nodes = storage
        .nodes_page(at_s1, std::num::NonZeroU32::new(100).unwrap(), None)
        .await
        .expect("snapshot-one nodes");
    assert!(!old_nodes.truncated);
    let caller_id = old_nodes
        .items
        .iter()
        .find(|node| {
            node.core.name == "foo"
                && node
                    .core
                    .locator
                    .as_ref()
                    .is_some_and(|locator| locator.file_path == "src/lib.rs")
        })
        .expect("caller function in its own file")
        .core
        .id
        .clone();
    let callee_id = old_nodes
        .items
        .iter()
        .find(|node| {
            node.core.name == "bar"
                && node
                    .core
                    .locator
                    .as_ref()
                    .is_some_and(|locator| locator.file_path == "src/callee.rs")
        })
        .expect("callee function in its own file")
        .core
        .id
        .clone();
    let old_windows = storage
        .node_windows(&scope, &caller_id)
        .await
        .expect("caller windows");
    let old_caller = old_windows[0].uuid.clone();
    let old_windows = storage
        .node_windows(&scope, &callee_id)
        .await
        .expect("callee windows");
    let old_callee = old_windows[0].uuid.clone();
    let old_edge = call_windows(&storage, &scope, &caller_id, &callee_id).await;
    assert_eq!(old_edge.len(), 1, "one caller-to-callee edge");
    let old_edge_uuid = old_edge[0].uuid.clone();

    std::fs::write(
        repo.path().join("src/callee.rs"),
        "pub fn bar() -> i32 {\n    3\n}\n",
    )
    .expect("edit only the callee declaration");
    if matches!(route, RetainedCallerRoute::Full) {
        let pipeline =
            IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blob_store().0)
                .with_content_embedding(testing::content_embedding_runtime_for_model(
                    "full-route-model",
                ))
                .with_embedding_units(testing::shipped_embedding_units())
                .with_language_servers(testing::serverless_languages())
                .with_language_servers(
                    server
                        .in_workspace_root(workspace.clone())
                        .with_session_bounds(hylla_ingest::SessionBounds {
                            initialize_timeout: std::time::Duration::from_secs(60),
                            call_timeout: std::time::Duration::from_secs(10),
                            rename_deadline: std::time::Duration::from_secs(10),
                            rename_retry: std::time::Duration::from_millis(50),
                            query_deadline: std::time::Duration::from_secs(10),
                            query_retry: std::time::Duration::from_millis(50),
                            ready_deadline: std::time::Duration::from_secs(120),
                            ready_retry: std::time::Duration::from_millis(50),
                            shutdown_timeout: std::time::Duration::from_secs(2),
                            exit_deadline: std::time::Duration::from_secs(2),
                            exit_poll: std::time::Duration::from_millis(20),
                            ..Default::default()
                        })
                        .with_session_pool_policy(hylla_ingest::SessionPoolPolicy {
                            idle_timeout: std::time::Duration::ZERO,
                            max_idle: 0,
                            query_parallelism: std::num::NonZeroUsize::MIN,
                            query_in_flight: std::num::NonZeroUsize::new(4).expect("nonzero"),
                        }),
                );
        let full = pipeline
            .ingest(&root, artifact.clone(), s2)
            .await
            .expect("full restatement");
        assert_eq!(full.unchanged.nodes, 0);
    } else {
        pipeline
            .ingest(&root, artifact.clone(), s2)
            .await
            .expect("re-ingest changed callee");
    }

    let new_nodes = storage
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
            std::num::NonZeroU32::new(100).unwrap(),
            None,
        )
        .await
        .expect("open nodes");
    assert!(!new_nodes.truncated);
    if matches!(route, RetainedCallerRoute::Update) {
        let caller_at = |nodes: &[hylla_model::Node]| {
            nodes
                .iter()
                .find(|node| node.core.id == caller_id)
                .expect("the same caller path identity remains present")
                .core
                .locator
                .clone()
                .expect("caller carries persisted file identity")
        };
        let before = caller_at(&old_nodes.items);
        let after = caller_at(&new_nodes.items);
        assert_eq!(before.file_path, Utf8PathBuf::from("src/lib.rs"));
        assert_eq!(after, before, "caller file hashes and span stay identical");
        let callee_at = |nodes: &[hylla_model::Node]| {
            nodes
                .iter()
                .find(|node| node.core.id == callee_id)
                .expect("callee path identity remains present")
                .core
                .locator
                .clone()
                .expect("callee carries persisted file identity")
        };
        assert_ne!(
            callee_at(&old_nodes.items).file_raw_hash,
            callee_at(&new_nodes.items).file_raw_hash,
            "the edited callee must not retain its old file-byte identity"
        );
    }
    let new_caller = storage
        .node_windows(&scope, &caller_id)
        .await
        .expect("caller windows")
        .into_iter()
        .find(|window| window.end.is_none())
        .expect("open caller")
        .uuid;
    let new_callee = storage
        .node_windows(&scope, &callee_id)
        .await
        .expect("callee windows")
        .into_iter()
        .find(|window| window.end.is_none())
        .expect("open callee")
        .uuid;
    assert_ne!(
        old_callee, new_callee,
        "callee UUID changes at snapshot two"
    );
    // A full restatement writes every row again. An update writes a new row
    // only where a summary is at stake. The caller keeps its row, but its
    // call needs a new generation because the callee got a new row.
    let full = matches!(route, RetainedCallerRoute::Full);
    let mut restated = vec![(&callee_id, &old_callee, &new_callee)];
    if full {
        assert_ne!(
            old_caller, new_caller,
            "caller UUID changes at snapshot two"
        );
        restated.push((&caller_id, &old_caller, &new_caller));
    } else {
        assert_eq!(old_caller, new_caller, "the caller keeps its row");
    }
    for (id, old_uuid, new_uuid) in restated {
        let windows = storage
            .node_windows(&scope, id)
            .await
            .expect("node windows");
        let old = windows
            .iter()
            .find(|w| &w.uuid == old_uuid)
            .expect("old window");
        let new = windows
            .iter()
            .find(|w| &w.uuid == new_uuid)
            .expect("new window");
        assert_eq!(old.end.as_ref().map(|end| end.snapshot), Some(s2));
        assert_eq!(new.start.snapshot, s2);
        assert!(new.end.is_none());
    }

    let calls = call_windows(&storage, &scope, &caller_id, &callee_id).await;
    let old = calls
        .iter()
        .find(|edge| edge.uuid == old_edge_uuid)
        .expect("old call generation");
    assert_eq!(calls.len(), 2, "one call generation per callee row");
    assert_eq!(old.end.as_ref().map(|end| end.snapshot), Some(s2));
    let replacement = calls
        .iter()
        .find(|edge| edge.start.snapshot == s2 && edge.end.is_none())
        .expect("replacement call generation");
    assert_ne!(replacement.uuid, old_edge_uuid);
    assert_eq!(
        storage
            .edge_endpoint_rows(&replacement.uuid)
            .await
            .unwrap()
            .unwrap(),
        (Some(new_caller.clone()), Some(new_callee.clone()))
    );
    for endpoint in [&caller_id, &callee_id] {
        let windows = storage
            .node_windows(&scope, endpoint)
            .await
            .expect("endpoint windows");
        assert!(
            windows.iter().any(|window| window.end.is_none()),
            "open edge endpoint {endpoint} has no open generation"
        );
    }

    assert_eq!(
        open_edge_endpoint_violations(&storage, &scope, s2).await,
        Vec::new(),
        "every open edge path endpoint must have an open node generation"
    );
}

#[tokio::test]
async fn open_edge_endpoint_oracle_rejects_a_closed_only_endpoint() {
    use futures::TryStreamExt;
    use hylla_model::{ChangeSet, EdgeQuery, NodeQuery, Scope};

    let source = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let repo = fixture_repo();
    let artifact = ArtifactRef::new("example/closed-endpoint-oracle", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let s1 = Snapshot::committed(1).unwrap();
    let s2 = Snapshot::committed(2).unwrap();
    embedding_pipeline(source.clone(), blobs)
        .ingest(&utf8_root(&repo), artifact, s1)
        .await
        .expect("real bage fixture");
    let edges: Vec<hylla_model::Edge> = source
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("fixture edges");
    let edge = edges
        .into_iter()
        .find(|edge| edge.from != edge.to)
        .expect("fixture has a non-self containment edge");
    let nodes = source
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
            std::num::NonZeroU32::new(100).unwrap(),
            None,
        )
        .await
        .expect("bage nodes");
    assert!(!nodes.truncated);
    let mut pair: Vec<_> = nodes
        .items
        .into_iter()
        .filter(|node| node.core.id == edge.from || node.core.id == edge.to)
        .collect();
    assert_eq!(pair.len(), 2, "both real endpoints must be present");
    for closed_only in [false, true] {
        let storage = store().await;
        if closed_only {
            let endpoint = pair
                .iter_mut()
                .find(|node| node.core.id == edge.to)
                .expect("target endpoint");
            endpoint.version = endpoint.version.close(s2).expect("forward close");
        }
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: pair.clone(),
                edges: vec![edge.clone()],
            })
            .await
            .expect("persist the oracle control fixture");
        let windows = storage
            .node_windows(&scope, &edge.to)
            .await
            .expect("target windows");
        assert_eq!(windows.len(), 1);
        assert_eq!(
            windows[0].end.as_ref().map(|end| end.snapshot),
            closed_only.then_some(s2)
        );
        let violations = open_edge_endpoint_violations(&storage, &scope, s2).await;
        if closed_only {
            assert_eq!(
                violations,
                vec![(edge.from.clone(), edge.to.clone(), edge.to.clone())],
                "guard must identify the edge and its closed-only endpoint"
            );
        } else {
            assert!(violations.is_empty(), "normal open endpoints must pass");
        }
    }
}

#[tokio::test]
async fn retained_caller_reversioned_target_full_route() {
    retained_caller_reversioned_target_case(RetainedCallerRoute::Full).await;
}

#[tokio::test]
async fn retained_caller_reversioned_target_update_route() {
    retained_caller_reversioned_target_case(RetainedCallerRoute::Update).await;
}

#[tokio::test]
async fn ingest_pipeline_ingests_a_real_multi_lang_fixture_repo_with_non_zero_counts() {
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    // No native pdfium library is bound in this test — `None` here proves a
    // code+markdown-only repo ingests without one ("no doc loader
    // configured" -> reported skip, not a hard failure, and this fixture has
    // no PDF/EPUB to even trigger that path).
    let pipeline = embedding_pipeline(storage, blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/fixture", "main").unwrap();

    let report = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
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
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage, blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/fixture-forward", "main").unwrap();

    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(5).unwrap())
        .await
        .expect("first ingest at committed band 5 succeeds");

    let err = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(3).unwrap())
        .await
        .expect_err("re-ingest at a lower committed band must be rejected");

    // Values are the PACKED snapshots (committed = band×SCALE), not the bare
    // band index — the forward guard reports `version.value()`.
    match err {
        IngestError::NotForward { attempted, current } => {
            assert_eq!(attempted, Snapshot::committed(3).unwrap().value());
            assert_eq!(current, Snapshot::committed(5).unwrap().value());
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
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/fixture-noop", "main").unwrap();

    let first = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
        .await
        .expect("first ingest at committed band 2 succeeds");

    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect_err("backward re-ingest must be rejected");

    // A FORWARD ingest after the rejected backward attempt still succeeds
    // and finds exactly the graph the first ingest wrote — every row
    // identical, so every row kept open and none written — proving the
    // rejected call left no intermediate state behind for the next valid
    // ingest to trip over.
    let third = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(3).unwrap())
        .await
        .expect("a forward ingest after a rejected backward one still succeeds");
    assert_eq!(
        (
            third.nodes_written,
            third.edges_written,
            third.windows_closed
        ),
        (0, 0, 0),
        "{third:?}"
    );
    assert_eq!(
        (third.unchanged.nodes, third.unchanged.edges),
        (first.nodes_written, first.edges_written),
        "the forward ingest found other rows than the first wrote: {third:?}"
    );
    assert_eq!(
        Storage::get_artifact(&storage, &artifact)
            .await
            .expect("artifact")
            .latest_version,
        Snapshot::committed(3).unwrap(),
        "the head advanced to the forward ingest"
    );
}

/// Call-site discriminator: an out-of-band `display_name`
/// (e.g. an FE/orch rename) survives a re-ingest. The atomic band-advance
/// PRESERVES an existing row's `display_name`; the superseded blind
/// `upsert_artifact` leg clobbered it back to `artifact_id`. Reverting
/// pipeline.rs's advance call to a blind upsert MUST fail this assertion.
#[tokio::test]
async fn display_name_is_preserved_through_a_reingest() {
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/rename", "main").unwrap();

    // First ingest seeds the artifact row (display_name defaults to artifact_id).
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("first ingest seeds the artifact row");

    // Out-of-band rename: a human label distinct from the artifact_id.
    Storage::upsert_artifact(
        &storage,
        &artifact,
        &ArtifactMeta {
            display_name: "Human Label".to_string(),
            latest_version: Snapshot::committed(1).unwrap(),
            split_label: None,
            structural_only: false,
        },
    )
    .await
    .expect("set custom display_name");

    // Re-ingest at the next committed band must NOT clobber display_name.
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
        .await
        .expect("re-ingest at the next band");

    let meta = Storage::get_artifact(&storage, &artifact)
        .await
        .expect("artifact recorded");
    assert_eq!(
        meta.display_name, "Human Label",
        "re-ingest must preserve the out-of-band display_name, not clobber it to artifact_id"
    );
    assert_eq!(
        meta.latest_version,
        Snapshot::committed(2).unwrap(),
        "the head advanced to the re-ingest band"
    );
}

/// Every node version row a real ingest
/// writes dates itself through its snapshots, with no time of its own. A
/// second ingest after an edit closes windows at its own snapshot, and the
/// closed windows read back ending then.
#[tokio::test]
async fn every_ingested_node_window_is_dated_through_its_snapshots() {
    use hylla_model::{NodeQuery, Scope};

    let db_dir = TempDir::new().expect("tempdir");
    let storage = SqliteStorage::open_local(db_dir.path().join("hylla.db"))
        .await
        .expect("open");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure_schema");
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);
    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/dated", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let (c1, c2) = (
        Snapshot::committed(1).unwrap(),
        Snapshot::committed(2).unwrap(),
    );

    pipeline
        .ingest(&root, artifact.clone(), c1)
        .await
        .expect("first ingest");
    std::fs::write(
        repo.path().join("lib.rs"),
        "fn foo() -> i32 {\n    10\n}\n\nfn bar() -> i32 {\n    2\n}\n",
    )
    .expect("edit lib.rs");
    pipeline
        .ingest(&root, artifact.clone(), c2)
        .await
        .expect("second ingest");

    let first = storage
        .snapshot_time(&scope, c1)
        .await
        .expect("read")
        .expect("the first ingest's snapshot is dated");
    let second = storage
        .snapshot_time(&scope, c2)
        .await
        .expect("read")
        .expect("the second ingest's snapshot is dated");
    assert!(!first.backfilled && !second.backfilled);
    assert!(first.created_at <= second.created_at);

    let page = storage
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
            std::num::NonZeroU32::new(10_000).unwrap(),
            None,
        )
        .await
        .expect("open nodes");
    assert!(!page.truncated);
    assert!(!page.items.is_empty(), "the ingest wrote nodes");
    let mut closed = 0;
    let mut uuids = std::collections::HashSet::new();
    for node in &page.items {
        let windows = storage
            .node_windows(&scope, &node.core.id)
            .await
            .expect("windows");
        assert!(!windows.is_empty(), "{} has a dated window", node.core.id);
        for window in &windows {
            assert!(uuids.insert(window.uuid.clone()), "{} repeats", window.uuid);
            assert!([c1, c2].contains(&window.start.snapshot));
            if let Some(end) = &window.end {
                assert_eq!(end.created_at, second.created_at);
                closed += 1;
            }
            let by_uuid = storage
                .row_window_times(&window.uuid)
                .await
                .expect("read")
                .expect("found by its uuid");
            assert_eq!(&by_uuid, window);
        }
        assert!(
            windows.last().is_some_and(|w| w.end.is_none()),
            "HEAD is open"
        );
    }
    assert!(
        closed > 0,
        "the edit closed at least one window at the second ingest"
    );
}

/// Discriminator: a NON-COMMITTED
/// (working-band) ingest snapshot is a TYPED [`IngestError::NonCommittedSnapshot`]
/// reject at the ingest boundary, BEFORE reconcile / walk / apply — the
/// artifact row is never seeded and no graph content lands. Reverting the
/// up-front guard would NOT let rows land on the working path (`Storage::apply`
/// itself refuses a working-band write, `reject_working_band`) — but it WOULD
/// (a) surface a generic `StorageError` instead of this typed variant, and
/// (b) run the `reconcile_working_band` WRITE before that reject, breaking the
/// pure-no-op guarantee. This test locks the typed-reject-before-any-write
/// shape; the residue-untouched ordering is locked separately by
/// `non_committed_ingest_rejects_above_reconcile`.
#[tokio::test]
async fn non_committed_snapshot_is_rejected_through_the_pipeline_before_any_write() {
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_language_servers(testing::serverless_languages());

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/working-band", "main").unwrap();

    // Working-band snapshot (band 1, seq 5) — off a committed boundary.
    let working = Snapshot::working(1, 5).unwrap();
    let err = pipeline
        .ingest(&root, artifact.clone(), working)
        .await
        .expect_err("a non-committed (working-band) ingest snapshot must be rejected");

    match err {
        IngestError::NonCommittedSnapshot { attempted, scale } => {
            assert_eq!(attempted, working.value());
            assert_eq!(scale, Snapshot::SCALE);
        }
        other => panic!("expected IngestError::NonCommittedSnapshot, got {other:?}"),
    }

    // Pure no-op: the pre-apply reject writes nothing, so the artifact is absent.
    let read = Storage::get_artifact(&storage, &artifact).await;
    assert!(
        matches!(read, Err(StorageError::ArtifactNotFound(_))),
        "rejected non-committed ingest must write nothing, got {read:?}"
    );
}

/// A NEGATIVE multiple of `SCALE` is NOT a
/// committed snapshot even though `is_working()` is FALSE for it
/// (`-SCALE % SCALE == 0`). The old `if version.is_working()` guard admitted
/// it, and `Storage::apply`'s `reject_working_band` also misses it (only tests
/// `is_working`) — so a negative band would write rows uncaught. The
/// broadened `is_working() || value < 0` guard typed-rejects it up front.
#[tokio::test]
async fn negative_multiple_of_scale_is_rejected_through_the_pipeline() {
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_language_servers(testing::serverless_languages());

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/negative-band", "main").unwrap();

    // Band -1: a NON-negative-multiple committed shape (`is_working()` FALSE).
    let negative = Snapshot::new(-Snapshot::SCALE);
    assert!(
        !negative.is_working(),
        "guard-condition premise: -SCALE reads committed"
    );

    let err = pipeline
        .ingest(&root, artifact.clone(), negative)
        .await
        .expect_err("a negative-band snapshot must be rejected");
    match err {
        IngestError::NonCommittedSnapshot { attempted, scale } => {
            assert_eq!(attempted, negative.value());
            assert_eq!(scale, Snapshot::SCALE);
        }
        other => panic!("expected IngestError::NonCommittedSnapshot, got {other:?}"),
    }

    // Pure no-op: nothing written.
    let read = Storage::get_artifact(&storage, &artifact).await;
    assert!(
        matches!(read, Err(StorageError::ArtifactNotFound(_))),
        "rejected negative-band ingest must write nothing, got {read:?}"
    );
}

/// Guard-PLACEMENT discriminator: the committedness guard sits
/// ABOVE the `reconcile_working_band` sweep — and reconcile is a WRITE (it
/// DELETES stranded GDD working residue). Seed an open working-band residue row,
/// then attempt a non-committed ingest whose `version` IS forward of the head
/// (so the counterfactual "guard below reconcile" WOULD reach + run reconcile).
/// The typed reject fires first, so the residue is UNTOUCHED — proven by a
/// POST-check reconcile that still finds + removes it. If the guard were below
/// reconcile, the ingest's own sweep would have removed the residue and this
/// post-check would be clean.
#[tokio::test]
async fn non_committed_ingest_rejects_above_reconcile() {
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/residue", "main").unwrap();

    // Committed head at band 1 (so reconcile's head_band == 1 in a real ingest).
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("seed committed band 1");

    // Seed an OPEN working-band residue row (a crashed/abandoned GDD create):
    // it only ever existed as working(1,1), so reconcile removes it with no
    // committed original to reopen.
    let residue = make_located_node(
        &artifact,
        "residue",
        Snapshot::working(1, 1).unwrap().value(),
        "aaaaaaaaaaaaaaaa",
    );
    Storage::advance_working_set(
        &storage,
        vec![WorkingSetOp::Open(WorkingOpen { node: residue })],
    )
    .await
    .expect("seed open working residue");

    // A non-committed ingest whose value IS forward of the head (2*SCALE+5 >
    // 1*SCALE) — the forward guard would pass, so only the committedness guard's
    // placement ABOVE reconcile keeps the sweep from running.
    let working = Snapshot::working(2, 5).unwrap();
    let err = pipeline
        .ingest(&root, artifact.clone(), working)
        .await
        .expect_err("non-committed ingest must be rejected");
    assert!(
        matches!(err, IngestError::NonCommittedSnapshot { .. }),
        "expected NonCommittedSnapshot, got {err:?}"
    );

    // Residue UNTOUCHED: the post-check reconcile still finds + removes it,
    // proving the rejected ingest never ran its own reconcile write.
    let report = storage
        .reconcile_working_band(&artifact, 1)
        .await
        .expect("post-check reconcile");
    assert_eq!(
        report.working_rows_removed, 1,
        "the residue survived the rejected ingest (guard is above reconcile): {report:?}"
    );
}

/// Meta-committedness coherence: a
/// POLLUTED/legacy `latest_version` (a negative multiple, seeded out-of-band
/// via a raw `upsert_artifact`) is a typed [`IngestError::NonCommittedMeta`]
/// reject at the forward-read leg. Without it, the raw-value `>` forward guard
/// admits a same-band committed re-ingest that REWRITES rows in place: seed meta
/// `-1`, then `committed(0)` re-ingests twice both `Ok` (the head never advances
/// past `-1`, so the guard keeps passing). The fail-loud reject closes that.
#[tokio::test]
async fn polluted_meta_latest_version_is_typed_reject() {
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_language_servers(testing::serverless_languages());

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/polluted-meta", "main").unwrap();

    // Seed the artifact row via a raw out-of-band upsert with a NON-committed
    // (negative) latest_version — a polluted head.
    Storage::upsert_artifact(
        &storage,
        &artifact,
        &ArtifactMeta {
            display_name: artifact.artifact_id.to_string(),
            latest_version: Snapshot::new(-1),
            split_label: None,
            structural_only: false,
        },
    )
    .await
    .expect("seed polluted meta");

    let err = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(0).unwrap())
        .await
        .expect_err("a polluted non-committed head must be a typed reject");
    match err {
        IngestError::NonCommittedMeta { current, scale } => {
            assert_eq!(current, -1);
            assert_eq!(scale, Snapshot::SCALE);
        }
        other => panic!("expected IngestError::NonCommittedMeta, got {other:?}"),
    }

    // The head is UNCHANGED (still the polluted -1) — the reject wrote nothing,
    // so a second identical re-ingest hits the SAME typed reject, never the
    // rewrite in place the unguarded path admitted.
    let meta = Storage::get_artifact(&storage, &artifact)
        .await
        .expect("meta still present");
    assert_eq!(
        meta.latest_version,
        Snapshot::new(-1),
        "reject left the head untouched"
    );
    let err2 = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(0).unwrap())
        .await
        .expect_err("second re-ingest is the SAME typed reject, not a silent rewrite");
    assert!(matches!(err2, IngestError::NonCommittedMeta { .. }));
}

/// An open edit session SURVIVES a re-ingest of its own artifact. The product
/// goal is that agents edit through GDD tools rather than their built-in file
/// tools, which holds only while a session is durable against ordinary
/// re-ingest; a sweep that deletes a live session's rows is silent data loss.
///
/// On-disk store, because durability is the subject: the surviving rows are
/// read back through a SEPARATE connection to the same file, so the assertion
/// rests on committed bytes rather than one handle's view.
#[tokio::test]
async fn reingest_refuses_and_the_open_edit_session_survives_on_disk() {
    let db_dir = TempDir::new().expect("tempdir");
    let db_path = db_dir.path().join("hylla.db");
    let storage = SqliteStorage::open_local(&db_path).await.expect("open");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure_schema");

    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);
    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/live-session", "main").unwrap();

    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("seed committed band 1");

    // The edit session: one open working row over the committed band.
    let edited = make_located_node(
        &artifact,
        "live-edit",
        Snapshot::working(1, 1).unwrap().value(),
        "bbbbbbbbbbbbbbbb",
    );
    Storage::advance_working_set(
        &storage,
        vec![WorkingSetOp::Open(WorkingOpen { node: edited })],
    )
    .await
    .expect("open an edit session");

    let before = Storage::working_band_state(&storage, &artifact)
        .await
        .expect("read band state")
        .expect("the session exists before the re-ingest");
    assert_eq!(before.row_count, 1, "one open working row: {before:?}");

    // The re-ingest a user runs without realising the session is open.
    let err = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
        .await
        .expect_err("ingest must REFUSE while an edit session is open");
    assert!(
        matches!(err, IngestError::EditSessionOpen { .. }),
        "expected EditSessionOpen, got {err:?}"
    );

    // Read the rows back from a fresh connection to the same file: the session
    // is still on disk, unswept.
    drop(storage);
    let reopened = SqliteStorage::open_local(&db_path)
        .await
        .expect("reopen the same file");
    let after = Storage::working_band_state(&reopened, &artifact)
        .await
        .expect("read band state after the refusal")
        .expect("the session SURVIVED the re-ingest");
    assert_eq!(
        after, before,
        "the refused ingest must leave the edit session byte-identical"
    );

    // Zero mutation: the refusal did not advance the head either.
    let meta = Storage::get_artifact(&reopened, &artifact)
        .await
        .expect("meta present");
    assert_eq!(
        meta.latest_version,
        Snapshot::committed(1).unwrap(),
        "a refused ingest advances nothing"
    );
}

/// The checked-in Markdown link fixture copied to a fresh directory, so an
/// ingest never reads the repository it is part of and a test may edit it.
fn doc_links_fixture() -> TempDir {
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).expect("mkdir");
        for entry in std::fs::read_dir(from).expect("read fixture dir") {
            let entry = entry.expect("fixture entry");
            let target = to.join(entry.file_name());
            if entry.file_type().expect("file type").is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).expect("copy fixture file");
            }
        }
    }
    let dir = TempDir::new().expect("tempdir");
    let fixture = std::path::Path::new(hylla_config::source_root::test_package_dir_str())
        .join("tests/fixtures/doc_links");
    copy(&fixture, dir.path());
    dir
}

/// Every open `links-to` edge of `scope` as (from, to) labels, with the
/// snapshot it opened at. A heading section is `path#Title:line`, any other
/// node its name.
async fn open_link_edges(
    storage: &SqliteStorage,
    scope: &hylla_model::Scope,
) -> std::collections::BTreeMap<(String, String), i64> {
    use futures::TryStreamExt;
    use hylla_model::{EdgeQuery, NodeQuery};

    let nodes: Vec<hylla_model::Node> = storage
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("open nodes");
    let label: std::collections::HashMap<hylla_model::NodeId, String> = nodes
        .into_iter()
        .map(|n| {
            let label = match (&n.core.locator, n.core.kind.as_str()) {
                (Some(at), hylla_ingest::builder::MARKDOWN_SECTION_KIND) => {
                    format!("{}#{}:{}", at.file_path, n.core.name, at.start_line)
                }
                _ => n.core.name.to_string(),
            };
            (n.core.id, label)
        })
        .collect();
    let edges: Vec<hylla_model::Edge> = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("open edges");
    edges
        .into_iter()
        .filter(|e| e.relation_kind.as_deref() == Some(hylla_model::edge::LINKS_TO_VERB))
        .map(|e| {
            assert_eq!(e.edge_family, hylla_model::EdgeFamily::DependsOn, "{e:?}");
            assert_eq!(
                e.confidence_tier,
                hylla_model::ConfidenceTier::Extracted,
                "{e:?}"
            );
            assert!((e.confidence - 1.0).abs() < f32::EPSILON, "{e:?}");
            assert_eq!(
                e.algo_provenance,
                hylla_ingest::doc_links::DOC_LINKS_PROVENANCE,
                "{e:?}"
            );
            let name = |id: &hylla_model::NodeId| {
                label
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| panic!("an edge end with no open node: {id}"))
            };
            (
                (name(&e.from), name(&e.to)),
                e.version.snapshot_start.value(),
            )
        })
        .collect()
}

/// The fixture's links, each in its own row: the edges a first ingest writes.
const FIXTURE_LINK_EDGES: &[(&str, &str, &str)] = &[
    (
        "a link before the first heading leaves the file node",
        "README.md",
        "docs/guide.md",
    ),
    (
        "a root-relative path with a fragment names a heading",
        "README.md#Project:3",
        "docs/setup.md#Install:1",
    ),
    (
        "a doc links a code file",
        "README.md#Project:3",
        "src/main.py",
    ),
    (
        "a fragment no heading has keeps the file",
        "README.md#Missing:7",
        "docs/guide.md",
    ),
    (
        "../ with a fragment",
        "docs/guide.md#Guide:1",
        "README.md#Project:3",
    ),
    (
        "a fragment of a repeated heading names the first",
        "docs/guide.md#Guide:1",
        "docs/guide.md#Step:5",
    ),
    ("../ then back down", "docs/setup.md#Install:1", "README.md"),
    (
        "a nested folder",
        "docs/setup.md#Install:1",
        "docs/nested/deep.md",
    ),
    (
        "two folders up to code",
        "docs/nested/deep.md#Deep:1",
        "src/main.py",
    ),
    (
        "../ to a heading",
        "docs/nested/deep.md#Deep:1",
        "docs/guide.md#Guide:1",
    ),
    (
        "another file's HTML anchor above a heading names that heading",
        "README.md#Missing:7",
        "docs/anchors.md#Later:6",
    ),
    (
        "an HTML anchor inside a section names that section",
        "docs/anchors.md",
        "docs/anchors.md#Later:6",
    ),
    (
        "an HTML anchor above text before the first heading names the file",
        "docs/anchors.md#More:10",
        "docs/anchors.md",
    ),
    (
        "a heading's anchor is made without its inline HTML, and its id names the same \
         section; the stored title drops the HTML too",
        "README.md#Missing:7",
        "docs/anchors.md#Sub:14",
    ),
];

/// Each Markdown link that names a file of the artifact is one `links-to`
/// edge from the block holding it; every other link is counted by reason:
/// a missing file, a path out of the root and an image of a file the walk
/// holds not (outside), `https:` and `mailto:` (scheme), a repeated
/// heading's `#step-1` and `#deep` inside their own sections (self), and
/// `#nowhere` and `#gone` (anchor misses). A fragment naming an HTML anchor
/// (`<a id>`, `<a name>`) is a hit, not a miss, and so is a heading's anchor
/// made with its inline HTML dropped (`#sub`).
#[tokio::test]
async fn markdown_links_become_links_to_edges_and_the_rest_are_counted() {
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);
    let repo = doc_links_fixture();
    let artifact = ArtifactRef::new("github.com/me/doc-links", "main").unwrap();
    let report = pipeline
        .ingest(
            &utf8_root(&repo),
            artifact.clone(),
            Snapshot::committed(1).unwrap(),
        )
        .await
        .expect("ingest");

    let got: std::collections::BTreeSet<(String, String)> =
        open_link_edges(&storage, &hylla_model::Scope::Artifact(artifact))
            .await
            .into_keys()
            .collect();
    let mut missing = Vec::new();
    for (case, from, to) in FIXTURE_LINK_EDGES {
        if !got.contains(&((*from).to_owned(), (*to).to_owned())) {
            missing.push(*case);
        }
    }
    assert!(missing.is_empty(), "no edge for {missing:?} in {got:#?}");
    assert_eq!(
        got.len(),
        FIXTURE_LINK_EDGES.len(),
        "no other edge: {got:#?}"
    );
    assert_eq!(
        report.doc_links,
        hylla_ingest::DocLinkReport {
            outside_artifact: 3,
            with_scheme: 2,
            self_links: 2,
            anchor_misses: 2,
        }
    );
}

/// The fixture's `docs/setup.md` with one link pointed elsewhere.
fn retarget_setup_link(repo: &TempDir) {
    std::fs::write(
        repo.path().join("docs/setup.md"),
        "# Install\n\nSee [the readme](../docs/../README.md) and [the guide](guide.md).\n",
    )
    .expect("edit setup.md");
}

/// Edges into and out of the changed heading get new rows. Links between
/// unchanged endpoints keep their original windows.
#[tokio::test]
async fn a_changed_link_rewrites_only_incident_edges() {
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);
    let repo = doc_links_fixture();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/doc-links-again", "main").unwrap();
    let scope = hylla_model::Scope::Artifact(artifact.clone());
    let first = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("first ingest");
    retarget_setup_link(&repo);
    let second = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
        .await
        .expect("second ingest");

    let one = Snapshot::committed(1).unwrap().value();
    let two = Snapshot::committed(2).unwrap().value();
    let edges = open_link_edges(&storage, &scope).await;
    for ((from, to), at) in &edges {
        let changed = "docs/setup.md#Install:1";
        assert_eq!(
            *at,
            if from == changed || to == changed {
                two
            } else {
                one
            },
            "{from} -> {to}"
        );
    }
    assert_eq!(
        edges.get(&(
            "README.md#Project:3".into(),
            "docs/setup.md#Install:1".into()
        )),
        Some(&two),
        "the kept source links to the replacement heading"
    );
    assert_eq!(
        edges.get(&(
            "docs/setup.md#Install:1".to_owned(),
            "docs/guide.md".to_owned()
        )),
        Some(&two),
        "the new link's edge: {edges:#?}"
    );
    assert_eq!(
        second.unchanged.files,
        first.files_ingested - 1,
        "every file but setup.md is kept: {second:?}"
    );
}

/// A link a re-ingest no longer reads leaves no edge open: the doc's restated
/// block closes the `links-to` edge it no longer carries.
#[tokio::test]
async fn a_dropped_link_closes_its_edge() {
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);
    let repo = doc_links_fixture();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/doc-links-dropped", "main").unwrap();
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("first ingest");
    retarget_setup_link(&repo);
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
        .await
        .expect("second ingest");

    let edges = open_link_edges(&storage, &hylla_model::Scope::Artifact(artifact)).await;
    assert!(
        !edges.contains_key(&(
            "docs/setup.md#Install:1".to_owned(),
            "docs/nested/deep.md".to_owned()
        )),
        "the dropped link's edge is still open: {edges:#?}"
    );
}
