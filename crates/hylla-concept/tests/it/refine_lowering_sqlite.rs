//! Atomicity of a multi-scope refine lowering, proven by INJECTING a failure at
//! each scope boundary in turn and reading the rows back.
//!
//! A merge spans the corpus scope and every artifact scope that expressed the
//! retiring sense, and a `ChangeSet` is single-scope. The property under test is
//! that the whole lowering lands or none of it does — so each test breaks the
//! write at one boundary and asserts the SCOPES ALREADY WRITTEN rolled back.
//!
//! Rows, not reports: a returned `Err` says only that the call failed, never
//! that it left nothing behind.

use std::collections::BTreeSet;

use futures::TryStreamExt;
use hylla_concept::lower::{LiveRefineState, lower};
use hylla_concept::{ConceptSenseId, ConceptSenseRef, RefineContext, RefineOp};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Node, NodeCore, NodeId,
    NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::{ConceptRefineWrite, Storage, StorageError};
use hylla_storage_sqlite::SqliteStorage;
use pretty_assertions::assert_eq;
use smol_str::SmolStr;

const LIVE: Snapshot = Snapshot(Snapshot::SCALE);
const AT: Snapshot = Snapshot(2 * Snapshot::SCALE);

async fn store() -> SqliteStorage {
    let store = SqliteStorage::open_in_memory()
        .await
        .expect("open in-memory");
    store.ensure_schema().await.expect("ensure_schema");
    store
}

fn sense(n: u64) -> ConceptSenseId {
    ConceptSenseId::from_mint_key(
        uuid::Uuid::parse_str(&format!("00000000-0000-4000-8000-{n:012x}")).unwrap(),
    )
    .unwrap()
}

fn concept_node(sense_id: &ConceptSenseId, name: &str) -> Node {
    Node {
        core: NodeCore {
            id: sense_id.as_node_id().clone(),
            scope: Scope::Corpus,
            kind: SmolStr::from("concept.Concept"),
            name: SmolStr::from(name),
            locator: None,
            content: Some("grounded".to_owned()),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(LIVE),
        enrichment: None,
        position: None,
    }
}

fn member_node(artifact: &ArtifactRef, segment: &str) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(artifact).segment(segment).build(),
            scope: Scope::Artifact(artifact.clone()),
            kind: SmolStr::from("code.Function"),
            name: SmolStr::from(segment),
            locator: None,
            content: Some("fn body".to_owned()),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(LIVE),
        enrichment: None,
        position: None,
    }
}

fn expresses(member: &NodeId, sense_id: &ConceptSenseId, artifact: &ArtifactRef) -> Edge {
    Edge {
        from: member.clone(),
        to: sense_id.as_node_id().clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(SmolStr::from("expresses")),
        scope: Scope::Artifact(artifact.clone()),
        algo_provenance: SmolStr::from("human-curated@v1"),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(LIVE),
    }
}

/// Two artifacts, each with one member expressing sense 1; sense 2 survives the
/// merge. Returns `(from, to, [(artifact, member)])`.
async fn seed(
    store: &SqliteStorage,
) -> (ConceptSenseId, ConceptSenseId, Vec<(ArtifactRef, NodeId)>) {
    seed_with_member_start(store, LIVE).await
}

async fn seed_with_member_start(
    store: &SqliteStorage,
    member_start: Snapshot,
) -> (ConceptSenseId, ConceptSenseId, Vec<(ArtifactRef, NodeId)>) {
    let from = sense(1);
    let to = sense(2);
    Storage::apply(
        store,
        ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![concept_node(&from, "alpha"), concept_node(&to, "beta")],
            edges: Vec::new(),
        },
    )
    .await
    .expect("seed corpus");

    let mut members = Vec::new();
    for id in ["github.com/me/one", "github.com/me/two"] {
        let artifact = ArtifactRef::new(id, "main").unwrap();
        let mut member = member_node(&artifact, "m");
        member.version = SnapshotWindow::open(member_start);
        Storage::apply(
            store,
            ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![member.clone()],
                edges: vec![expresses(&member.core.id, &from, &artifact)],
            },
        )
        .await
        .expect("seed artifact");
        members.push((artifact, member.core.id));
    }
    (from, to, members)
}

/// Compiles the real merge plan and lowers it against the seeded live rows.
async fn merge_write(
    store: &SqliteStorage,
    from: &ConceptSenseId,
    to: &ConceptSenseId,
    members: &[(ArtifactRef, NodeId)],
) -> ConceptRefineWrite {
    let ctx = RefineContext::new(
        vec![
            ConceptSenseRef::from_node(&concept_node(from, "alpha")).unwrap(),
            ConceptSenseRef::from_node(&concept_node(to, "beta")).unwrap(),
        ],
        members
            .iter()
            .map(|(_, member)| (member.clone(), from.clone()))
            .collect(),
        Vec::new(),
    )
    .expect("refine context");
    let plan = RefineOp::Merge {
        from: from.clone(),
        to: to.clone(),
    }
    .compile(&ctx)
    .expect("compile merge");

    let live = LiveRefineState {
        memberships: live_expresses(store, from).await,
        concepts: vec![concept_node(from, "alpha"), concept_node(to, "beta")],
        aliases: Vec::new(),
    };
    lower(&plan, &live, to, AT).expect("lower merge")
}

async fn live_expresses(store: &SqliteStorage, sense_id: &ConceptSenseId) -> Vec<Edge> {
    Storage::edges(
        store,
        EdgeQuery {
            kinds: vec![SmolStr::from("expresses")],
            to: Some(sense_id.as_node_id().clone()),
            ..Default::default()
        },
    )
    .try_collect()
    .await
    .expect("read live expresses")
}

/// Open `expresses` edges targeting `sense_id`, by artifact id.
async fn open_membership_scopes(
    store: &SqliteStorage,
    sense_id: &ConceptSenseId,
) -> BTreeSet<String> {
    live_expresses(store, sense_id)
        .await
        .into_iter()
        .filter(|edge| edge.version.snapshot_end.is_none())
        .map(|edge| match edge.scope {
            Scope::Artifact(artifact) => artifact.artifact_id.to_string(),
            Scope::Corpus => "corpus".to_owned(),
        })
        .collect()
}

/// The open corpus row for `sense_id`, or `None` if the identity has no open
/// window.
async fn open_corpus_row(store: &SqliteStorage, sense_id: &ConceptSenseId) -> Option<Node> {
    let nodes: Vec<Node> = Storage::nodes(
        store,
        NodeQuery {
            scope: Some(Scope::Corpus),
            ..Default::default()
        },
    )
    .try_collect()
    .await
    .expect("read corpus nodes");
    nodes
        .into_iter()
        .find(|node| node.core.id == *sense_id.as_node_id() && node.version.snapshot_end.is_none())
}

#[tokio::test]
async fn a_merge_across_two_artifacts_lands_every_scope() {
    let store = store().await;
    let (from, to, members) = seed(&store).await;
    let write = merge_write(&store, &from, &to, &members).await;
    assert_eq!(write.memberships.len(), 2, "one batch per artifact scope");

    Storage::apply_concept_refine(&store, write)
        .await
        .expect("merge lands");

    assert_eq!(
        open_membership_scopes(&store, &from).await,
        BTreeSet::new(),
        "every artifact's membership on the retired sense closed"
    );
    assert_eq!(
        open_membership_scopes(&store, &to).await,
        BTreeSet::from([
            "github.com/me/one".to_owned(),
            "github.com/me/two".to_owned()
        ]),
        "both members now express the surviving sense"
    );
    let replaced = open_corpus_row(&store, &from)
        .await
        .expect("retired sense keeps an open alias row");
    assert_eq!(replaced.core.kind.as_str(), "concept.ConceptAlias");
    assert_eq!(replaced.core.content.as_deref(), Some(to.as_str()));
}

/// A repoint touches ONE artifact and no corpus row, so the lowering carries no
/// corpus batch at all — the multi-scope write is not a merge-only path.
#[tokio::test]
async fn a_repoint_lands_with_no_corpus_batch() {
    let store = store().await;
    let (from, to, members) = seed(&store).await;
    let (_, member) = members[0].clone();

    let ctx = RefineContext::new(
        vec![
            ConceptSenseRef::from_node(&concept_node(&from, "alpha")).unwrap(),
            ConceptSenseRef::from_node(&concept_node(&to, "beta")).unwrap(),
        ],
        vec![(member.clone(), from.clone())],
        Vec::new(),
    )
    .expect("refine context");
    let plan = RefineOp::Repoint {
        member_id: member.clone(),
        from: from.clone(),
        to: to.clone(),
    }
    .compile(&ctx)
    .expect("compile repoint");
    let live = LiveRefineState {
        memberships: live_expresses(&store, &from)
            .await
            .into_iter()
            .filter(|edge| edge.from == member)
            .collect(),
        concepts: vec![concept_node(&from, "alpha"), concept_node(&to, "beta")],
        aliases: Vec::new(),
    };
    let write = lower(&plan, &live, &to, AT).expect("lower repoint");
    assert!(write.corpus.is_none(), "a repoint mutates no corpus row");
    assert!(write.retirements.is_empty());

    Storage::apply_concept_refine(&store, write)
        .await
        .expect("repoint lands");

    assert_eq!(
        open_membership_scopes(&store, &to).await,
        BTreeSet::from(["github.com/me/one".to_owned()]),
        "only the repointed artifact moved"
    );
    assert_eq!(
        open_membership_scopes(&store, &from).await,
        BTreeSet::from(["github.com/me/two".to_owned()]),
        "the untouched artifact still expresses the source"
    );
}

/// A split sends each artifact's member to a DIFFERENT surviving sense, so one
/// lowering writes two artifact scopes whose edges point at two distinct
/// corpus concepts. Nothing retires, so the corpus batch stays empty.
#[tokio::test]
async fn a_split_fans_two_artifacts_to_two_different_senses() {
    let store = store().await;
    let (from, to, members) = seed(&store).await;
    let third = sense(3);
    Storage::apply(
        &store,
        ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![concept_node(&third, "gamma")],
            edges: Vec::new(),
        },
    )
    .await
    .expect("seed third sense");

    let ctx = RefineContext::new(
        vec![
            ConceptSenseRef::from_node(&concept_node(&from, "alpha")).unwrap(),
            ConceptSenseRef::from_node(&concept_node(&to, "beta")).unwrap(),
            ConceptSenseRef::from_node(&concept_node(&third, "gamma")).unwrap(),
        ],
        members
            .iter()
            .map(|(_, member)| (member.clone(), from.clone()))
            .collect(),
        Vec::new(),
    )
    .expect("refine context");
    let plan = RefineOp::Split {
        source: from.clone(),
        targets: vec![
            (members[0].1.clone(), to.clone()),
            (members[1].1.clone(), third.clone()),
        ],
    }
    .compile(&ctx)
    .expect("compile split");

    let live = LiveRefineState {
        memberships: live_expresses(&store, &from).await,
        concepts: vec![
            concept_node(&from, "alpha"),
            concept_node(&to, "beta"),
            concept_node(&third, "gamma"),
        ],
        aliases: Vec::new(),
    };
    let write = lower(&plan, &live, &from, AT).expect("lower split");
    assert_eq!(write.memberships.len(), 2, "one batch per artifact scope");
    assert!(write.retirements.is_empty(), "a split retires nothing");

    Storage::apply_concept_refine(&store, write)
        .await
        .expect("split lands");

    assert_eq!(
        open_membership_scopes(&store, &from).await,
        BTreeSet::new(),
        "the source sense kept no membership"
    );
    assert_eq!(
        open_membership_scopes(&store, &to).await,
        BTreeSet::from(["github.com/me/one".to_owned()])
    );
    assert_eq!(
        open_membership_scopes(&store, &third).await,
        BTreeSet::from(["github.com/me/two".to_owned()])
    );
}

/// A prune is corpus-only: no membership batch exists, and the retirement gate
/// still has to prove the sense is empty.
#[tokio::test]
async fn a_prune_of_an_empty_sense_lands_corpus_only() {
    let store = store().await;
    let (_, to, _) = seed(&store).await;

    let ctx = RefineContext::new(
        vec![ConceptSenseRef::from_node(&concept_node(&to, "beta")).unwrap()],
        Vec::new(),
        Vec::new(),
    )
    .expect("refine context");
    let plan = RefineOp::Prune {
        sense_id: to.clone(),
    }
    .compile(&ctx)
    .expect("compile prune");
    let live = LiveRefineState {
        memberships: Vec::new(),
        concepts: vec![concept_node(&to, "beta")],
        aliases: Vec::new(),
    };
    let write = lower(&plan, &live, &to, AT).expect("lower prune");
    assert!(write.memberships.is_empty(), "a prune touches no artifact");

    Storage::apply_concept_refine(&store, write)
        .await
        .expect("prune lands");

    assert!(
        open_corpus_row(&store, &to).await.is_none(),
        "the pruned sense has no open window left"
    );
}

#[tokio::test]
async fn refine_refuses_a_replaced_source_of_an_opening_membership() {
    use hylla_model::SnapshotPredicate;
    use hylla_storage::{CasDriftCause, traits::ConceptMutationAnchor};

    for replace_source in [false, true] {
        let store = store().await;
        let target = sense(3);
        let mut concept = concept_node(&target, "gamma");
        let corpus_at = Snapshot::committed(20).unwrap();
        concept.version = SnapshotWindow::open(corpus_at);
        Storage::apply(
            &store,
            ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: vec![],
                nodes: vec![concept],
                edges: vec![],
            },
        )
        .await
        .expect("publish the target on the independent corpus clock");

        let mut memberships = Vec::new();
        let mut sources = Vec::new();
        for id in ["github.com/me/first", "github.com/me/second"] {
            let artifact = ArtifactRef::new(id, "main").unwrap();
            let member = member_node(&artifact, "member");
            let scope = member.core.scope.clone();
            Storage::apply(
                &store,
                ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: vec![],
                    nodes: vec![member.clone()],
                    edges: vec![],
                },
            )
            .await
            .expect("publish member");
            let mut edge = expresses(&member.core.id, &target, &artifact);
            edge.version = SnapshotWindow::open(AT);
            memberships.push(ChangeSet {
                scope,
                evict_file_paths: vec![],
                nodes: vec![],
                edges: vec![edge],
            });
            sources.push(member);
        }
        // Isolate the public write's opens: no close of an old membership can
        // fail on a newer generation before storage examines the opening edge.
        let write = ConceptRefineWrite {
            corpus: None,
            memberships,
            anchors: [(
                target.as_node_id().clone(),
                ConceptMutationAnchor {
                    expected_snapshot_start: corpus_at,
                    expected_aliases: BTreeSet::new(),
                },
            )]
            .into(),
            retirements: BTreeSet::new(),
            gated: target.as_node_id().clone(),
        };
        if replace_source {
            let mut replacement = sources[1].clone();
            replacement.version = SnapshotWindow::open(Snapshot::committed(3).unwrap());
            replacement.core.content = Some("new function body".into());
            Storage::apply(
                &store,
                ChangeSet {
                    scope: replacement.core.scope.clone(),
                    evict_file_paths: vec![],
                    nodes: vec![replacement],
                    edges: vec![],
                },
            )
            .await
            .expect("publish a distinct source row after planning");
        }

        let result = Storage::apply_concept_refine(&store, write).await;
        for source in &sources {
            let rows: Vec<Edge> = Storage::edges(
                &store,
                EdgeQuery {
                    scope: Some(source.core.scope.clone()),
                    snapshot: Some(SnapshotPredicate::AtOrAfter(LIVE)),
                    ..Default::default()
                },
            )
            .try_collect()
            .await
            .expect("membership history, including hidden rows");
            if replace_source {
                assert!(
                    rows.is_empty(),
                    "partial membership history in {:?}: {rows:?}; result: {result:?}",
                    source.core.scope
                );
            } else {
                assert_eq!(rows.len(), 1);
                assert_eq!(
                    (&rows[0].from, &rows[0].to),
                    (&source.core.id, target.as_node_id())
                );
                assert_eq!(rows[0].version, SnapshotWindow::open(AT));
            }
        }
        if replace_source {
            assert!(
                matches!(&result, Err(StorageError::CasDrift { cause: CasDriftCause::StaleSnapshot, id, .. }) if id == &sources[1].core.id),
                "expected stale second source, got {result:?}"
            );
        } else {
            result.expect("unchanged source rows admit both openings");
        }
    }
}

/// Boundary 1: the corpus batch has landed, the first artifact batch fails.
#[tokio::test]
async fn a_failure_in_the_first_artifact_batch_rolls_the_corpus_back() {
    let store = store().await;
    let (from, to, members) = seed_with_member_start(&store, Snapshot(1)).await;
    let mut write = merge_write(&store, &from, &to, &members).await;
    // A backward window is refused INSIDE the write, after the corpus batch has
    // already written its rows in this transaction.
    break_batch(&mut write.memberships[0]);

    let error = Storage::apply_concept_refine(&store, write)
        .await
        .expect_err("backward membership window is refused");
    assert_fails_inside_the_transaction(&error);

    assert_rolled_back(&store, &from, &to, error).await;
}

/// Boundary 2: the corpus batch and the FIRST artifact batch have landed, the
/// second artifact batch fails.
#[tokio::test]
async fn a_failure_in_the_second_artifact_batch_rolls_the_first_one_back() {
    let store = store().await;
    let (from, to, members) = seed_with_member_start(&store, Snapshot(1)).await;
    let mut write = merge_write(&store, &from, &to, &members).await;
    break_batch(&mut write.memberships[1]);

    let error = Storage::apply_concept_refine(&store, write)
        .await
        .expect_err("backward membership window is refused");
    assert_fails_inside_the_transaction(&error);

    assert_rolled_back(&store, &from, &to, error).await;
}

/// The whole point of a boundary test is that earlier scopes ALREADY WROTE. A
/// pre-transaction refusal rolls nothing back and would make the rollback
/// assertion vacuous, so the variant is checked: validation and the
/// vocabulary/anchor guards all run before `BEGIN IMMEDIATE`.
fn assert_fails_inside_the_transaction(error: &StorageError) {
    assert!(
        !matches!(
            error,
            StorageError::Validation(_) | StorageError::CasDrift { .. }
        ),
        "injection must fail during the write, not before it: {error:?}"
    );
}

/// Boundary 3: every batch has landed and the POST-WRITE retirement gate fails.
///
/// Dropping one artifact's batch leaves that artifact still expressing the
/// retiring sense, which is exactly the state the zero-member predicate exists
/// to catch — and it runs after the other artifact's closes and the corpus
/// replacement have already written.
#[tokio::test]
async fn a_retirement_with_membership_left_elsewhere_rolls_every_scope_back() {
    let store = store().await;
    let (from, to, members) = seed(&store).await;
    let mut write = merge_write(&store, &from, &to, &members).await;
    write.memberships.remove(1);

    let error = Storage::apply_concept_refine(&store, write)
        .await
        .expect_err("a concept with live membership cannot retire");
    let StorageError::CasDrift { detail, .. } = &error else {
        panic!("expected CasDrift, got {error:?}");
    };
    assert!(
        detail.contains("live expresses membership"),
        "gate names the surviving membership: {detail}"
    );

    assert_rolled_back(&store, &from, &to, error).await;
}

#[tokio::test]
async fn two_batches_at_one_artifact_scope_are_refused() {
    let store = store().await;
    let (from, to, members) = seed(&store).await;
    let mut write = merge_write(&store, &from, &to, &members).await;
    let duplicate = write.memberships[0].clone();
    write.memberships.push(duplicate);

    let error = Storage::apply_concept_refine(&store, write)
        .await
        .expect_err("one scope, one batch");
    let StorageError::CasDrift { detail, .. } = &error else {
        panic!("expected CasDrift, got {error:?}");
    };
    assert!(
        detail.contains("twice"),
        "refusal names the repeat: {detail}"
    );
}

/// The gated id MUST be an anchor key: the attempt indexes `anchors[gated]`
/// with an `expect`, so an unanchored gated id would panic inside the write.
///
/// The refusal is DEFENCE IN DEPTH, not a sole guard — the per-batch
/// vocabulary check refuses the same state with the same words, and it runs on
/// every batch a non-empty write carries. Removing either alone leaves this
/// test green; removing both turns it red. What it locks is that the refusal is
/// REACHABLE and typed, and that it names the gated id rather than some other
/// anchor.
#[tokio::test]
async fn a_write_whose_anchors_omit_the_gated_id_is_refused() {
    let store = store().await;
    let (from, to, members) = seed(&store).await;
    let mut write = merge_write(&store, &from, &to, &members).await;
    let gated = write.gated.clone();
    assert!(
        write.anchors.remove(&gated).is_some(),
        "the lowering anchors the gated sense"
    );

    let error = Storage::apply_concept_refine(&store, write)
        .await
        .expect_err("an unanchored gated id is refused");
    let StorageError::CasDrift { id, detail, .. } = &error else {
        panic!("expected CasDrift, got {error:?}");
    };
    assert_eq!(id, &gated, "refusal names the gated id");
    assert!(
        detail.contains("omits the gated node_id"),
        "refusal names the missing anchor: {detail}"
    );
}

/// The corpus batch carries corpus rows. An artifact-scoped one would write
/// concept identities into an artifact scope.
#[tokio::test]
async fn a_corpus_batch_that_is_not_corpus_scoped_is_refused() {
    let store = store().await;
    let (from, to, members) = seed(&store).await;
    let mut write = merge_write(&store, &from, &to, &members).await;
    let corpus = write
        .corpus
        .as_mut()
        .expect("a merge lowering carries a corpus batch");
    corpus.scope = Scope::Artifact(members[0].0.clone());

    let error = Storage::apply_concept_refine(&store, write)
        .await
        .expect_err("an artifact-scoped corpus batch is refused");
    let StorageError::CasDrift { detail, .. } = &error else {
        panic!("expected CasDrift, got {error:?}");
    };
    assert!(
        detail.contains("corpus batch is not corpus-scoped"),
        "refusal names the mis-scoped batch: {detail}"
    );
}

/// A membership batch carries artifact-scoped `expresses` edges. A corpus-scoped
/// one would land membership in the scope that holds concept identity.
#[tokio::test]
async fn a_membership_batch_that_is_not_artifact_scoped_is_refused() {
    let store = store().await;
    let (from, to, members) = seed(&store).await;
    let mut write = merge_write(&store, &from, &to, &members).await;
    write.memberships[0].scope = Scope::Corpus;

    let error = Storage::apply_concept_refine(&store, write)
        .await
        .expect_err("a corpus-scoped membership batch is refused");
    let StorageError::CasDrift { detail, .. } = &error else {
        panic!("expected CasDrift, got {error:?}");
    };
    assert!(
        detail.contains("membership batch is not artifact-scoped"),
        "refusal names the mis-scoped batch: {detail}"
    );
}

/// A write with nothing in it is refused rather than reported as a landed
/// refine: the anchor gate would still run and the call would return an empty
/// `ApplyReport` a caller reads as success.
#[tokio::test]
async fn a_write_carrying_no_batches_at_all_is_refused() {
    let store = store().await;
    let (from, to, members) = seed(&store).await;
    let mut write = merge_write(&store, &from, &to, &members).await;
    write.corpus = None;
    write.memberships.clear();
    write.retirements.clear();

    let error = Storage::apply_concept_refine(&store, write)
        .await
        .expect_err("an empty write is refused");
    let StorageError::CasDrift { detail, .. } = &error else {
        panic!("expected CasDrift, got {error:?}");
    };
    assert!(
        detail.contains("carries no batches"),
        "refusal names the empty write: {detail}"
    );
}

/// Makes a batch fail INSIDE the write transaction rather than in validation:
/// an edge window opening BEHIND the live open row is a forward-only violation
/// the adapter raises while writing, which is the only way to reach a boundary
/// AFTER earlier scopes have written.
fn break_batch(batch: &mut ChangeSet) {
    for edge in &mut batch.edges {
        edge.version = SnapshotWindow {
            snapshot_start: Snapshot(1),
            snapshot_end: edge.version.snapshot_end.map(|_| Snapshot(2)),
        };
    }
}

/// Every scope is back to its seeded state: both artifacts still express the
/// source sense, neither expresses the target, and the source is still an open
/// canonical concept.
async fn assert_rolled_back(
    store: &SqliteStorage,
    from: &ConceptSenseId,
    to: &ConceptSenseId,
    error: StorageError,
) {
    assert_eq!(
        open_membership_scopes(store, from).await,
        BTreeSet::from([
            "github.com/me/one".to_owned(),
            "github.com/me/two".to_owned()
        ]),
        "no artifact's membership close survived {error:?}"
    );
    assert_eq!(
        open_membership_scopes(store, to).await,
        BTreeSet::new(),
        "no repointed membership survived {error:?}"
    );
    let row = open_corpus_row(store, from)
        .await
        .expect("the source concept is still live");
    assert_eq!(
        row.core.kind.as_str(),
        "concept.Concept",
        "the corpus replacement did not survive {error:?}"
    );
    assert_eq!(row.version.snapshot_start, LIVE);
}
