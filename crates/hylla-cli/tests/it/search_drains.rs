//! A shell search must return every matching identity across adapter pages.

use std::collections::BTreeSet;

use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::Storage;
use hylla_storage_sqlite::SqliteStorage;
use serde_json::Value;

use crate::settings_rows;

#[tokio::test]
async fn mixed_search_refuses_a_structural_only_artifact() {
    let dir = tempfile::tempdir().expect("fixture root");
    let data = dir.path().join("data");
    let db = dir.path().join("corpus.db");
    settings_rows::declare_corpus(&data, db.to_str().expect("utf8 corpus path"));
    settings_rows::declare_embedding(&data);
    let id = "github.com/hylla-io/structural-search";
    let artifact = ArtifactRef::new(id, "main").expect("artifact");
    let storage = SqliteStorage::open_local(&db).await.expect("open corpus");
    Storage::ensure_schema(&storage).await.expect("schema");
    let node = hylla_test_support::fixtures::make_node(&artifact, "needle", 1);
    storage
        .apply(hylla_test_support::fixtures::make_changeset(
            Scope::Artifact(artifact.clone()),
            vec![node],
        ))
        .await
        .expect("seed searchable node");
    for structural_only in [false, true] {
        storage
            .upsert_artifact(
                &artifact,
                &hylla_storage::ArtifactMeta {
                    display_name: "fixture".into(),
                    latest_version: Snapshot::new(1),
                    split_label: None,
                    structural_only,
                },
            )
            .await
            .expect("label artifact");
        let output = settings_rows::hylla(&data)
            .args([
                "search",
                "needle",
                "--mode",
                "mixed",
                "--limit",
                "10",
                "--artifact-id",
                id,
                "--branch",
                "main",
            ])
            .output()
            .expect("run mixed search");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.success(),
            !structural_only,
            "structural_only={structural_only}: {output:?}"
        );
        if structural_only {
            assert!(
                stderr.contains("structural-only") && stderr.contains(id),
                "{stderr}"
            );
        }
    }
}

#[tokio::test]
async fn default_search_drains_every_identity_and_explicit_limit_reports_the_cut() {
    let dir = tempfile::tempdir().expect("fixture root");
    let data = dir.path().join("data");
    let db = dir.path().join("corpus.db");
    settings_rows::declare_corpus(&data, db.to_str().expect("utf8 corpus path"));
    settings_rows::declare_embedding(&data);
    let artifact =
        ArtifactRef::new("github.com/hylla-io/cli-drain-fixture", "main").expect("artifact");
    let storage = SqliteStorage::open_local(&db).await.expect("open corpus");
    Storage::ensure_schema(&storage).await.expect("schema");
    let mut expected = BTreeSet::new();
    // More than one production page, with insertion order unlike key order.
    let nodes = (0..4099)
        .rev()
        .map(|i| {
            let key = format!("group{}/item{:05}", i % 7, (i * 17) % 4099);
            let id = NodeIdBuilder::new(&artifact).segment(&key).build();
            assert!(
                expected.insert(id.to_string()),
                "fixture identities are unique"
            );
            Node {
                core: NodeCore {
                    id,
                    scope: Scope::Artifact(artifact.clone()),
                    kind: "code.Function".into(),
                    name: format!("drainword item{i}").into(),
                    locator: None,
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                version: SnapshotWindow::open(Snapshot::committed(1).expect("snapshot")),
                enrichment: None,
                position: None,
            }
        })
        .collect();
    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact),
            evict_file_paths: Vec::new(),
            nodes,
            edges: Vec::new(),
        })
        .await
        .expect("seed matching nodes");
    drop(storage);

    let search = |limit: Option<&str>| {
        let mut command = settings_rows::hylla(&data);
        command.args(["--json", "search", "drainword"]);
        if let Some(limit) = limit {
            command.args(["--limit", limit]);
        }
        let out = command.output().expect("run shell search");
        assert!(
            out.status.success(),
            "search failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let report: Value = serde_json::from_slice(&out.stdout).expect("search JSON");
        assert_eq!(report["kind"], "Search");
        report
    };
    let drained = search(None);
    let hits = drained["hits"].as_array().expect("hits");
    assert_eq!(hits.len(), 4099, "default search must cross the first page");
    let actual: BTreeSet<_> = hits
        .iter()
        .map(|hit| hit["id"].as_str().expect("hit id").to_owned())
        .collect();
    assert_eq!(actual, expected, "no missing or substituted identities");
    assert_eq!(drained["total_drained"], 4099);
    assert_eq!(drained["truncated"], false);

    let limited = search(Some("5"));
    let hits = limited["hits"].as_array().expect("limited hits");
    assert_eq!(hits.len(), 5);
    let kept: BTreeSet<_> = hits
        .iter()
        .map(|hit| hit["id"].as_str().expect("limited id").to_owned())
        .collect();
    assert_eq!(kept.len(), 5, "the limited hits must be distinct");
    assert!(kept.is_subset(&expected));
    assert_eq!(limited["total_drained"], 4099);
    assert_eq!(limited["truncated"], true);
}
