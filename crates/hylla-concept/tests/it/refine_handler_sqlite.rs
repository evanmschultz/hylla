//! The production refine path — read the live registry, compile, lower,
//! commit — over a REAL SQLite store whose rows were written by the production
//! submit path. Rows are read back; a returned `Ok` is never the evidence.

use std::collections::BTreeSet;

use futures::TryStreamExt;
use hylla_concept::handlers::{
    RefineConceptsError, SelectedSubmitConceptRequest, refine_concepts, submit_selected_concepts,
};
use hylla_concept::{ConceptSenseId, RefineError, RefineOp, SenseMintKey, SenseSelection};
use hylla_model::{
    ArtifactRef, ChangeSet, EdgeQuery, Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage_sqlite::SqliteStorage;
use pretty_assertions::assert_eq;
use smol_str::SmolStr;

async fn store() -> SqliteStorage {
    let s = SqliteStorage::open_in_memory().await.expect("open");
    s.ensure_schema().await.expect("schema");
    s
}

fn artifact(id: &str) -> ArtifactRef {
    ArtifactRef::new(id, "main").unwrap()
}

fn band(n: i64) -> Snapshot {
    Snapshot::committed(n).unwrap()
}

async fn seed_member(store: &SqliteStorage, artifact: &ArtifactRef, segment: &str) -> NodeId {
    let id = NodeIdBuilder::new(artifact).segment(segment).build();
    store
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![Node {
                core: NodeCore {
                    id: id.clone(),
                    scope: Scope::Artifact(artifact.clone()),
                    kind: "code.Function".into(),
                    name: segment.into(),
                    locator: None,
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                version: SnapshotWindow::open(band(1)),
                enrichment: None,
                position: None,
            }],
            edges: Vec::new(),
        })
        .await
        .expect("seed member");
    id
}

async fn sense(
    store: &SqliteStorage,
    artifact: &ArtifactRef,
    name: &str,
    members: Vec<NodeId>,
    key: u128,
) -> ConceptSenseId {
    submit_selected_concepts(
        store,
        artifact,
        band(1),
        vec![SelectedSubmitConceptRequest {
            name: SmolStr::from(name),
            summary: SmolStr::from(format!("a grounded summary of {name}")),
            domain: SmolStr::from("test"),
            node_ids: members,
            selection: SenseSelection::New(
                SenseMintKey::new(uuid::Uuid::from_u128(
                    0x4d1c_2b3a_9f8e_4a7b_8c6d_0000_0000_0000 | key,
                ))
                .unwrap(),
            ),
        }],
    )
    .await
    .expect("submit")
    .remove(0)
    .sense_id
}

/// Artifacts holding an open `expresses` edge to `sense`.
async fn open_members(store: &SqliteStorage, sense: &ConceptSenseId) -> BTreeSet<String> {
    let edges: Vec<hylla_model::Edge> = store
        .edges(EdgeQuery {
            kinds: vec![SmolStr::from("expresses")],
            to: Some(sense.as_node_id().clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("edges");
    edges
        .into_iter()
        .filter(|edge| edge.version.snapshot_end.is_none())
        .map(|edge| edge.from.to_string())
        .collect()
}

async fn open_kind(store: &SqliteStorage, sense: &ConceptSenseId) -> Option<String> {
    let nodes: Vec<Node> = store
        .nodes(NodeQuery {
            scope: Some(Scope::Corpus),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("nodes");
    nodes
        .into_iter()
        .find(|node| node.core.id == *sense.as_node_id() && node.version.snapshot_end.is_none())
        .map(|node| node.core.kind.to_string())
}

/// A merge of a sense two artifacts express into a third artifact's sense
/// moves both memberships and turns the retired sense into an alias — every
/// scope in one commit, read back from the rows.
#[tokio::test]
async fn a_merge_across_artifacts_moves_every_membership_and_leaves_an_alias() {
    let store = store().await;
    let one = artifact("github.com/me/one");
    let two = artifact("github.com/me/two");
    let three = artifact("github.com/me/three");
    let m1 = seed_member(&store, &one, "m1").await;
    let m2 = seed_member(&store, &two, "m2").await;
    let m3 = seed_member(&store, &three, "m3").await;
    let from = sense(&store, &one, "halving", vec![m1.clone()], 1).await;
    // The same sense, expressed from a second artifact.
    submit_selected_concepts(
        &store,
        &two,
        band(1),
        vec![SelectedSubmitConceptRequest {
            name: "halving".into(),
            summary: "a grounded summary of halving".into(),
            domain: "test".into(),
            node_ids: vec![m2.clone()],
            selection: SenseSelection::Exact(from.clone()),
        }],
    )
    .await
    .expect("second artifact expresses the sense");
    let to = sense(&store, &three, "bisection", vec![m3.clone()], 2).await;

    let outcome = refine_concepts(
        &store,
        &RefineOp::Merge {
            from: from.clone(),
            to: to.clone(),
        },
        band(2),
    )
    .await
    .expect("merge");
    assert_eq!(outcome.memberships_closed, 2);
    assert_eq!(outcome.memberships_opened, 2);
    assert_eq!(outcome.senses_retired, vec![from.clone()]);
    assert_eq!(outcome.artifact_scopes, 2);

    assert!(open_members(&store, &from).await.is_empty());
    assert_eq!(
        open_members(&store, &to).await,
        BTreeSet::from([m1.to_string(), m2.to_string(), m3.to_string()])
    );
    assert_eq!(
        open_kind(&store, &from).await.as_deref(),
        Some("concept.ConceptAlias")
    );
}

/// The registry sees one redirect, but retiring that alias version must also
/// close the projection that outlived its earlier source row.
#[tokio::test]
async fn merge_retargets_an_alias_and_closes_its_hidden_projection() {
    check_hidden_projection_retarget(false).await;
}

#[tokio::test]
async fn merge_retargets_an_alias_after_the_hidden_target_was_pruned() {
    check_hidden_projection_retarget(true).await;
}

async fn check_hidden_projection_retarget(prune_old: bool) {
    use hylla_concept::sense_alias_of_edge;
    use hylla_model::SnapshotPredicate;

    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStorage::open_local(dir.path().join("concepts.db"))
        .await
        .unwrap();
    store
        .configure_write_contention(
            hylla_storage_sqlite::WriteContention::from_millis(5_000, 8, 5, 200).unwrap(),
        )
        .await
        .unwrap();
    store.ensure_schema().await.unwrap();
    let one = artifact("github.com/me/one");
    let alias = sense(&store, &one, "halving", vec![], 1).await;
    let old = sense(&store, &one, "partition", vec![], 2).await;
    let current = sense(&store, &one, "bisection", vec![], 3).await;
    let next = sense(&store, &one, "division", vec![], 4).await;
    refine_concepts(
        &store,
        &RefineOp::Merge {
            from: alias.clone(),
            to: old.clone(),
        },
        band(2),
    )
    .await
    .expect("create the original alias");

    let corpus = |node, edges| ChangeSet {
        scope: Scope::Corpus,
        nodes: vec![node],
        edges,
        evict_file_paths: vec![],
    };
    let mut row = store
        .get_node(&Scope::Corpus, alias.as_node_id())
        .await
        .unwrap();
    row.version = row.version.close(band(3)).unwrap();
    store.apply(corpus(row.clone(), vec![])).await.unwrap();
    row.version = SnapshotWindow::open(band(4));
    row.core.content = Some(current.as_str().to_owned());
    let mut projection = sense_alias_of_edge(&alias, &current).unwrap();
    projection.version = row.version;
    store.apply(corpus(row, vec![projection])).await.unwrap();

    if prune_old {
        refine_concepts(
            &store,
            &RefineOp::Prune {
                sense_id: old.clone(),
            },
            band(4),
        )
        .await
        .expect("prune the former target with no visible aliases");
        assert!(open_kind(&store, &old).await.is_none());
    }

    let projections = |snapshot| {
        store
            .edges(EdgeQuery {
                scope: Some(Scope::Corpus),
                from: Some(alias.as_node_id().clone()),
                kinds: vec!["alias-of".into()],
                snapshot,
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
    };
    let history = Some(SnapshotPredicate::AtOrBefore(band(5)));
    let live = projections(None).await.unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(&live[0].to, current.as_node_id());
    let stored = projections(history).await.unwrap();
    assert_eq!(stored.len(), 2);
    for (target, start) in [(&old, 2), (&current, 4)] {
        assert!(stored.iter().any(|edge| &edge.to == target.as_node_id()
            && edge.version == SnapshotWindow::open(band(start))));
    }

    refine_concepts(
        &store,
        &RefineOp::Merge {
            from: current.clone(),
            to: next.clone(),
        },
        band(5),
    )
    .await
    .expect("merge retargets the live alias and closes both stored-open projections");

    let live = projections(None).await.unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(&live[0].to, next.as_node_id());
    let stored = projections(history).await.unwrap();
    assert_eq!(stored.len(), 3);
    for (target, window) in [
        (&old, SnapshotWindow::open(band(2)).close(band(5)).unwrap()),
        (
            &current,
            SnapshotWindow::open(band(4)).close(band(5)).unwrap(),
        ),
        (&next, SnapshotWindow::open(band(5))),
    ] {
        assert!(
            stored
                .iter()
                .any(|edge| &edge.to == target.as_node_id() && edge.version == window)
        );
    }
}

/// Pruning a sense that still has members is refused by the live state, and
/// nothing is written.
#[tokio::test]
async fn pruning_a_populated_sense_is_refused_and_writes_nothing() {
    let store = store().await;
    let one = artifact("github.com/me/one");
    let m1 = seed_member(&store, &one, "m1").await;
    let s = sense(&store, &one, "halving", vec![m1.clone()], 1).await;

    let err = refine_concepts(
        &store,
        &RefineOp::Prune {
            sense_id: s.clone(),
        },
        band(2),
    )
    .await
    .expect_err("populated prune");
    assert!(
        matches!(
            err,
            RefineConceptsError::Refine(RefineError::ConceptHasMembers { count: 1, .. })
        ),
        "{err:?}"
    );
    assert_eq!(
        open_members(&store, &s).await,
        BTreeSet::from([m1.to_string()])
    );
    assert_eq!(
        open_kind(&store, &s).await.as_deref(),
        Some("concept.Concept")
    );
}

/// An empty sense prunes: its row closes and nothing replaces it.
#[tokio::test]
async fn pruning_an_empty_sense_closes_its_row() {
    let store = store().await;
    let one = artifact("github.com/me/one");
    let s = sense(&store, &one, "orphan", Vec::new(), 1).await;

    let outcome = refine_concepts(
        &store,
        &RefineOp::Prune {
            sense_id: s.clone(),
        },
        band(2),
    )
    .await
    .expect("prune");
    assert_eq!(outcome.senses_retired, vec![s.clone()]);
    assert_eq!(open_kind(&store, &s).await, None);
}

/// A refine closing rows in the band they opened in would write an empty
/// window; storage refuses the transaction and every row stays as it was.
#[tokio::test]
async fn a_refine_in_the_band_its_rows_opened_writes_nothing() {
    let store = store().await;
    let one = artifact("github.com/me/one");
    let two = artifact("github.com/me/two");
    let m1 = seed_member(&store, &one, "m1").await;
    let m2 = seed_member(&store, &two, "m2").await;
    let from = sense(&store, &one, "halving", vec![m1.clone()], 1).await;
    let to = sense(&store, &two, "bisection", vec![m2.clone()], 2).await;

    let err = refine_concepts(
        &store,
        &RefineOp::Merge {
            from: from.clone(),
            to: to.clone(),
        },
        band(1),
    )
    .await
    .expect_err("same-band close");
    assert!(matches!(err, RefineConceptsError::Storage(_)), "{err:?}");
    assert_eq!(
        open_members(&store, &from).await,
        BTreeSet::from([m1.to_string()])
    );
    assert_eq!(
        open_members(&store, &to).await,
        BTreeSet::from([m2.to_string()])
    );
    assert_eq!(
        open_kind(&store, &from).await.as_deref(),
        Some("concept.Concept")
    );
}

/// A working-looking snapshot is refused before anything is read.
#[tokio::test]
async fn a_working_band_is_refused() {
    let store = store().await;
    let one = artifact("github.com/me/one");
    let s = sense(&store, &one, "orphan", Vec::new(), 1).await;
    let err = refine_concepts(
        &store,
        &RefineOp::Prune {
            sense_id: s.clone(),
        },
        Snapshot::new(Snapshot::SCALE + 1),
    )
    .await
    .expect_err("working band");
    assert!(
        matches!(err, RefineConceptsError::UncommittedBand { .. }),
        "{err:?}"
    );
    assert_eq!(
        open_kind(&store, &s).await.as_deref(),
        Some("concept.Concept")
    );
}
