//! Ingest reads the repository and writes nothing into it, so the same
//! repository ingests twice.
//!
//! The dirty-tree refusal is ratified and stays: a work tree that matches no
//! commit may not be stamped with one. What may not happen is ingest TRIPPING
//! THAT GUARD ITSELF — a language server rooted at the user's checkout
//! materialises build state there (rust-analyzer lands `Cargo.lock` and a
//! whole `target/` tree), and the next ingest of that repository is refused.

use crate::support;

use hylla_model::{EdgeFamily, NodeId};
use hylla_storage::RowWindowTimes;
use hylla_storage_sqlite::SqliteStorage;
use support::*;

const CALLER_FILE: &str = "src/lib.rs";
const CALLEE_FILE: &str = "src/shapes.rs";

fn rust_fixture() -> Foundation {
    require_server("rust");
    Foundation::with_files(files_under(&format!("{}/rust", fixture_dir())))
}

async fn call_windows(
    store: &SqliteStorage,
    caller: &NodeId,
    callee: &NodeId,
) -> Vec<RowWindowTimes> {
    store
        .edge_windows(
            &scope(),
            caller,
            callee,
            EdgeFamily::DependsOn.as_str(),
            Some("calls"),
        )
        .await
        .expect("read call history")
}

/// A live edge must name the open node rows, not just their path identities.
async fn assert_open_edge_endpoints(world: &Foundation) {
    let store = world.storage().await;
    for edge in world.edges().await {
        let windows = store
            .edge_windows(
                &edge.scope,
                &edge.from,
                &edge.to,
                edge.edge_family.as_str(),
                edge.relation_kind.as_deref(),
            )
            .await
            .expect("read incident edge windows");
        let live = windows
            .iter()
            .find(|row| row.start.snapshot == edge.version.snapshot_start && row.end.is_none())
            .expect("live edge has an open row");
        let (from, to) = store
            .edge_endpoint_rows(&live.uuid)
            .await
            .expect("read stored edge endpoints")
            .expect("live edge row exists");
        for (id, bound) in [(&edge.from, from), (&edge.to, to)] {
            let nodes = store
                .node_windows(&edge.scope, id)
                .await
                .expect("read endpoint windows");
            assert!(
                nodes.iter().any(|row| {
                    row.end.is_none()
                        && row.start.snapshot <= live.start.snapshot
                        && bound.as_deref() == Some(row.uuid.as_str())
                }),
                "{} -[{}]-> {}: {id} is bound to {bound:?}, not an open row: {nodes:?}",
                edge.from,
                edge.label(),
                edge.to,
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn reingest_rebinds_the_call_to_the_successor_callee() {
    let world = rust_fixture();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let caller = unit(&nodes, CALLER_FILE, "total_area");
    let callee = unit(&nodes, CALLEE_FILE, "area_sum");
    let store = world.storage().await;
    let before = call_windows(&store, &caller.core.id, &callee.core.id).await;
    assert_eq!(before.len(), 1, "real LSP call from total_area to area_sum");
    assert!(before[0].end.is_none());
    assert_open_edge_endpoints(&world).await;

    let mut files = world.git.files(BRANCH);
    let body = files.get_mut(CALLEE_FILE).expect("fixture callee file");
    let text = std::str::from_utf8(body).expect("fixture callee text");
    let changed = text.replace("side * side", "side * side * 2.0");
    assert_ne!(changed, text, "edit changes callee bytes");
    *body = changed.into_bytes();
    world.git.commit(BRANCH, None, files, "change callee body");
    world.git.checkout(BRANCH);
    world.ingest_ok().await;

    let head = world.head().await;
    let caller_rows = store
        .node_windows(&scope(), &caller.core.id)
        .await
        .expect("read caller history");
    assert_eq!(caller_rows.len(), 1, "unchanged caller keeps its row");
    assert_eq!(caller_rows[0].start.snapshot, caller.version.snapshot_start);
    assert!(caller_rows[0].end.is_none());
    let callee_rows = store
        .node_windows(&scope(), &callee.core.id)
        .await
        .expect("read callee history");
    let [old_callee, new_callee] = callee_rows.as_slice() else {
        panic!("changed callee must have two generations: {callee_rows:?}");
    };
    assert_eq!(old_callee.start.snapshot, callee.version.snapshot_start);
    assert_eq!(old_callee.end.as_ref().map(|end| end.snapshot), Some(head));
    assert_eq!(new_callee.start.snapshot, head);
    assert!(new_callee.end.is_none());

    let after = call_windows(&store, &caller.core.id, &callee.core.id).await;
    let [old_call, new_call] = after.as_slice() else {
        panic!("old and new call windows must both survive: {after:?}");
    };
    assert_eq!(old_call.uuid, before[0].uuid);
    assert_eq!(old_call.start, before[0].start);
    assert_eq!(old_call.end.as_ref().map(|end| end.snapshot), Some(head));
    assert_ne!(new_call.uuid, old_call.uuid);
    assert_eq!(new_call.start.snapshot, head);
    assert!(new_call.end.is_none());
    for (call, target) in [(old_call, old_callee), (new_call, new_callee)] {
        assert_eq!(
            store
                .edge_endpoint_rows(&call.uuid)
                .await
                .expect("read stored call endpoints"),
            Some((Some(caller_rows[0].uuid.clone()), Some(target.uuid.clone()))),
            "each call binds to the callee row it opened on"
        );
    }
    assert_open_edge_endpoints(&world).await;

    world.git.commit(
        BRANCH,
        None,
        world.git.files(BRANCH),
        "same bytes at later commit",
    );
    world.git.checkout(BRANCH);
    world.ingest_ok().await;
    assert_eq!(
        store
            .node_windows(&scope(), &caller.core.id)
            .await
            .expect("read caller history after unchanged re-ingest"),
        caller_rows,
        "unchanged re-ingest keeps the caller row"
    );
    assert_eq!(
        call_windows(&store, &caller.core.id, &callee.core.id).await,
        after,
        "unchanged re-ingest keeps the live call without another generation"
    );
    assert_open_edge_endpoints(&world).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reingest_keeps_concept_membership_at_head_and_the_original_pin() {
    use hylla_model::{
        ChangeSet, ConfidenceTier, Edge, Node, NodeCore, NodeIdBuilder, Scope, Snapshot,
        SnapshotPredicate, SnapshotWindow, corpus_concept_namespace,
    };
    use hylla_search::analytics::get_concept_group_bounded;

    let world = rust_fixture();
    world.ingest_ok().await;
    let original = world.head().await;
    let member = unit(&world.nodes().await, CALLEE_FILE, "area_sum")
        .core
        .id
        .clone();
    let store = world.storage().await;
    let concept_id = NodeIdBuilder::new(&corpus_concept_namespace())
        .segment("area")
        .build();
    let concept = Node {
        core: NodeCore {
            id: concept_id.clone(),
            scope: Scope::Corpus,
            kind: "concept.Concept".into(),
            name: "area".into(),
            content: Some("Calculating the area of shapes".into()),
            locator: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: vec![],
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::committed(20).unwrap()),
        enrichment: None,
        position: None,
    };
    store
        .apply(ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: vec![],
            nodes: vec![concept],
            edges: vec![],
        })
        .await
        .unwrap();
    let link = Edge {
        from: member.clone(),
        to: concept_id.clone(),
        scope: scope(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("expresses".into()),
        algo_provenance: "human-curated".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(original),
    };
    store
        .apply(ChangeSet {
            scope: scope(),
            evict_file_paths: vec![],
            nodes: vec![],
            edges: vec![link],
        })
        .await
        .unwrap();
    let read_members = |at| get_concept_group_bounded(&store, Some(scope()), at);
    let before = read_members(None).await.unwrap();
    assert_eq!(
        before
            .iter()
            .find(|g| g.concept_id == concept_id)
            .unwrap()
            .members
            .as_slice(),
        std::slice::from_ref(&member)
    );

    let mut files = world.git.files(BRANCH);
    let body = files.get_mut(CALLEE_FILE).unwrap();
    let text = std::str::from_utf8(body).unwrap();
    let changed = text.replace(
        "sides.iter().map(|side| side * side).sum()",
        "sides.iter().map(|side| side * side * 2.0).sum()",
    );
    assert_ne!(text, changed);
    *body = changed.into_bytes();
    world
        .git
        .commit(BRANCH, None, files, "change concept member body");
    world.git.checkout(BRANCH);
    world.ingest_ok().await;

    let rows = store.node_windows(&scope(), &member).await.unwrap();
    let [old, new] = rows.as_slice() else {
        panic!("expected two member generations: {rows:?}")
    };
    assert_ne!(old.uuid, new.uuid);
    assert_eq!(old.end.as_ref().unwrap().snapshot, new.start.snapshot);
    assert!(new.end.is_none());
    for at in [Some(SnapshotPredicate::At(original)), None] {
        let groups = read_members(at).await.unwrap();
        let group = groups.iter().find(|g| g.concept_id == concept_id).unwrap();
        assert_eq!(
            group.members.as_slice(),
            std::slice::from_ref(&member),
            "membership at {at:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn reingest_closes_deleted_caller_edges_and_preserves_history() {
    let world = rust_fixture();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let caller = &unit(&nodes, CALLER_FILE, "total_area").core.id;
    let callee = &unit(&nodes, CALLEE_FILE, "area_sum").core.id;
    let store = world.storage().await;
    let before = call_windows(&store, caller, callee).await;
    assert_eq!(before.len(), 1, "real LSP call before deletion");
    assert!(before[0].end.is_none());
    assert_open_edge_endpoints(&world).await;
    let original_endpoints = store
        .edge_endpoint_rows(&before[0].uuid)
        .await
        .expect("read original call endpoints");

    let mut files = world.git.files(BRANCH);
    let body = files.get_mut(CALLER_FILE).expect("fixture caller file");
    let text = std::str::from_utf8(body).expect("fixture caller text");
    let declaration = "pub fn total_area(side: f64) -> f64 {\n    let square = Square { side };\n    describe(&square) + area_sum(&[side])\n}\n";
    assert!(
        text.contains(declaration),
        "fixture has the caller to delete"
    );
    *body = text.replace(declaration, "").into_bytes();
    world
        .git
        .commit(BRANCH, None, files, "delete sample caller");
    world.git.checkout(BRANCH);
    world.ingest_ok().await;

    assert!(
        !world
            .nodes()
            .await
            .iter()
            .any(|node| &node.core.id == caller),
        "caller deleted"
    );
    assert!(
        !world
            .edges()
            .await
            .iter()
            .any(|edge| &edge.from == caller || &edge.to == caller),
        "deleted caller has no open incident edge"
    );
    let after = call_windows(&store, caller, callee).await;
    let [closed_call] = after.as_slice() else {
        panic!("deleted call must retain one historical window: {after:?}");
    };
    assert_eq!(closed_call.uuid, before[0].uuid);
    assert_eq!(closed_call.start, before[0].start);
    assert_eq!(
        closed_call.end.as_ref().map(|end| end.snapshot),
        Some(world.head().await)
    );
    assert_eq!(
        store
            .edge_endpoint_rows(&closed_call.uuid)
            .await
            .expect("read historical call endpoints"),
        original_endpoints,
        "deletion does not rewrite the historical endpoint bindings"
    );
    assert_open_edge_endpoints(&world).await;
}

/// The same repository, a commit later. Re-ingesting the IDENTICAL commit is
/// separately refused — one git hash maps to one snapshot, write-once — so the
/// second ingest gets a new commit, which is the case every re-ingest of a
/// worked-on repository actually is.
#[tokio::test(flavor = "multi_thread")]
async fn same_repository_ingests_again_after_a_commit() {
    let world = Foundation::new();
    world.ingest_ok().await;

    let mut files = world.git.files(BRANCH);
    files.insert(
        "rust/src/added.rs".to_owned(),
        b"pub fn added() {}\n".into(),
    );
    world.git.commit(BRANCH, None, files, "add a file");
    world.git.checkout(BRANCH);

    if let Err(e) = world.ingest().await {
        panic!("the second ingest of the same repository was refused: {e:#}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ingest_writes_no_file_into_the_repository_it_reads() {
    let world = Foundation::new();
    let before = world.git.worktree_files();
    world.ingest_ok().await;
    let after = world.git.worktree_files();
    let written: Vec<&String> = after.difference(&before).collect();
    assert!(
        written.is_empty(),
        "ingest wrote {} file(s) into the checkout it was reading: {written:#?}",
        written.len()
    );
}
