//! A submitted summary is embedded (DL-320 item 3): a function-level unit ends
//! holding its content vector AND a summary vector, a container holds the
//! summary vector alone, and a provider failure leaves neither the summary nor
//! a vector behind.
//!
//! Real on-disk SQLite, real vector rows read back through a raw connection.

use std::collections::BTreeSet;

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::stream::BoxStream;
use hylla_enrich::handlers::submit::EnrichmentSubmitStore;
use hylla_enrich::{
    DeclaredEligibilityPolicy, EnrichmentStore, SubmitOutcome, SummaryEmbedError,
    SummaryEmbeddingRuntime, SummarySubmission, submit_summaries,
};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Enrichment,
    EnrichmentStatus, Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot,
    SnapshotWindow, UnitClass, UnitRules,
};
use hylla_storage::{
    CasExpectation, EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, Storage, StorageError,
};
use hylla_storage_sqlite::SqliteStorage;
use tempfile::TempDir;

const ARTIFACT: &str = "hylla-enrich/summary-embedding";

struct RealStore(SqliteStorage);

#[async_trait]
impl EnrichmentStore for RealStore {
    type Error = StorageError;

    async fn summary_replacement_due(
        &self,
        scope: &Scope,
        id: &NodeId,
        version: hylla_model::Snapshot,
        at: hylla_model::Snapshot,
    ) -> Result<bool, Self::Error> {
        Storage::summary_replacement_due(&self.0, scope, id, version, at).await
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        Storage::get_node(&self.0, scope, id).await
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        Storage::nodes(&self.0, q)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        Storage::edges(&self.0, q)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        Storage::apply(&self.0, cs).await
    }
}

#[async_trait]
impl EnrichmentSubmitStore for RealStore {
    async fn apply_enrichment_cas(
        &self,
        changes: ChangeSet,
        expectation: CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, StorageError> {
        Ok(
            SqliteStorage::apply_enrichment_submit(
                &self.0,
                changes,
                expectation,
                summary_embedding,
            )
            .await?,
        )
    }
}

/// The declared summary route: the shared test content declaration, so one
/// model identity and one width govern both facets.
fn embedder() -> SummaryEmbeddingRuntime {
    let content = hylla_ingest::testing::content_embedding_runtime();
    SummaryEmbeddingRuntime::new(
        content.bounded(),
        *content.guard(),
        *content.token_counter(),
        content.model(),
        content.dimension(),
    )
    .expect("setup: the shared test declaration is self-consistent")
}

/// `function_item` is the fixture's function-level unit; `mod_item` its
/// container. Both spellings are the declaration's, never a compiled kind.
fn policy() -> DeclaredEligibilityPolicy {
    let rules = UnitRules::new(
        "fixture",
        [
            ("function_item".to_string(), UnitClass::Unit),
            ("mod_item".to_string(), UnitClass::Container),
            ("use_declaration".to_string(), UnitClass::GraphOnly),
        ],
    )
    .expect("setup: distinct fixture kinds");
    DeclaredEligibilityPolicy::new([rules], |_| Some("fixture")).expect("setup: one language")
}

struct World {
    _dir: TempDir,
    db: Utf8PathBuf,
    storage: SqliteStorage,
    artifact: ArtifactRef,
}

impl World {
    async fn new() -> Self {
        let dir = TempDir::new().expect("setup: tempdir");
        let db = Utf8PathBuf::from_path_buf(dir.path().join("corpus.db")).expect("setup: utf8 db");
        let storage = SqliteStorage::open_local(db.as_std_path())
            .await
            .expect("setup: open on-disk corpus");
        storage
            .configure_embedding_dim(hylla_ingest::testing::dimension())
            .expect("setup: declare the vector width before schema");
        storage.ensure_schema().await.expect("setup: ensure schema");
        Self {
            _dir: dir,
            db,
            storage,
            artifact: ArtifactRef::new(ARTIFACT, "main").expect("setup: artifact"),
        }
    }

    fn scope(&self) -> Scope {
        Scope::Artifact(self.artifact.clone())
    }

    fn node(&self, segment: &str, kind: &str, content: Option<&str>) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&self.artifact).segment(segment).build(),
                scope: self.scope(),
                kind: kind.into(),
                name: segment.into(),
                locator: None,
                content: content.map(str::to_owned),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).expect("setup: committed")),
            enrichment: None,
        }
    }

    fn contains(&self, from: &NodeId, to: &NodeId) -> Edge {
        Edge {
            from: from.clone(),
            to: to.clone(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: self.scope(),
            algo_provenance: "fixture@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).expect("setup: committed")),
        }
    }

    /// The content vector ingest would have written for an embeddable unit.
    async fn seed_content_vector(&self, node: &Node) {
        self.storage
            .vector()
            .expect("setup: declared vector capability")
            .apply_embedding_outcomes(
                &self.scope(),
                vec![EmbeddingWrite {
                    node_id: node.core.id.clone(),
                    facet: EmbeddingFacet::Content,
                    expected_version_start: node.version.version_start,
                    expected_content_fingerprint: node.core.content_fingerprint(),
                    outcome: EmbeddingOutcome::Embedded(hylla_ingest::testing::expected_vector()),
                }],
            )
            .await
            .expect("setup: seed the content vector");
    }

    /// Open vector rows of `node`.
    fn open_vector_rows(&self, node: &NodeId) -> i64 {
        self.conn()
            .query_row(
                "SELECT count(node_id) FROM node_embeddings WHERE node_id = ?1 AND version_end IS NULL",
                [node.as_str()],
                |row| row.get(0),
            )
            .expect("setup: count vector rows")
    }

    fn conn(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.db.as_std_path()).expect("setup: open corpus file")
    }

    /// Open vector facets of `node`, read from the file with a raw connection.
    fn facets(&self, node: &NodeId) -> BTreeSet<String> {
        self.conn()
            .prepare("SELECT facet FROM node_embeddings WHERE node_id = ?1 AND version_end IS NULL")
            .expect("setup: prepare the facet read")
            .query_map([node.as_str()], |row| row.get(0))
            .expect("setup: read vector facets")
            .collect::<Result<_, _>>()
            .expect("setup: facet row")
    }
}

fn submission(node_id: NodeId, summary: &str) -> SummarySubmission {
    SummarySubmission {
        node_id,
        enrichment: Enrichment {
            algo_provenance: "hylla-enrich-test".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 0,
            status: EnrichmentStatus::Enriched,
            summary: summary.to_owned(),
        },
    }
}

fn both() -> BTreeSet<String> {
    ["content".to_owned(), "summary".to_owned()].into()
}

fn summary_only() -> BTreeSet<String> {
    ["summary".to_owned()].into()
}

#[tokio::test]
async fn submitted_summary_lands_beside_the_content_vector() {
    let world = World::new().await;
    let unit = world.node("area_sum", "code.function_item", Some("fn area_sum() {}"));
    let container = world.node("shapes", "code.mod_item", None);
    world
        .storage
        .apply(ChangeSet {
            scope: world.scope(),
            evict_file_paths: Vec::new(),
            nodes: vec![unit.clone(), container.clone()],
            edges: vec![world.contains(&container.core.id, &unit.core.id)],
        })
        .await
        .expect("setup: seed the graph");
    world.seed_content_vector(&unit).await;

    let store = RealStore(world.storage.clone());
    let policy = policy();
    let outcomes = submit_summaries(
        &store,
        &policy,
        &embedder(),
        &world.scope(),
        vec![submission(
            unit.core.id.clone(),
            "adds the squares of every side",
        )],
    )
    .await;
    assert!(
        matches!(outcomes.as_slice(), [SubmitOutcome::Accepted { .. }]),
        "the unit summary must be accepted: {outcomes:?}"
    );
    let held = world.facets(&unit.core.id);
    assert_eq!(
        held,
        both(),
        "`area_sum` must hold its content vector and its summary vector side by side"
    );

    // A re-review REPLACES the summary vector in place. Counting the rows is
    // the assertion: a second open row per facet is corrupt history, and the
    // facet set alone cannot see it.
    let outcomes = submit_summaries(
        &store,
        &policy,
        &embedder(),
        &world.scope(),
        vec![submission(unit.core.id.clone(), "a second, better summary")],
    )
    .await;
    assert!(
        matches!(outcomes.as_slice(), [SubmitOutcome::Accepted { .. }]),
        "the re-review must be accepted: {outcomes:?}"
    );
    assert_eq!(world.facets(&unit.core.id), both());
    assert_eq!(
        world.open_vector_rows(&unit.core.id),
        2,
        "one open row per facet after a re-review, never a second summary row"
    );

    let outcomes = submit_summaries(
        &store,
        &policy,
        &embedder(),
        &world.scope(),
        vec![submission(
            container.core.id.clone(),
            "the module holding area_sum",
        )],
    )
    .await;
    assert!(
        matches!(outcomes.as_slice(), [SubmitOutcome::Accepted { .. }]),
        "the container summary must be accepted: {outcomes:?}"
    );
    assert_eq!(
        world.facets(&container.core.id),
        summary_only(),
        "a container embeds its summary and never raw content"
    );
}

#[tokio::test]
async fn outside_dependency_requires_accepted_prose_without_a_due_record() {
    let world = World::new().await;
    let target = world.node(
        "outside-caller",
        "code.function_item",
        Some("fn caller() {}"),
    );
    let dependency = world.node(
        "outside-callee",
        "code.function_item",
        Some("fn callee() {}"),
    );
    let mut edge = world.contains(&target.core.id, &dependency.core.id);
    edge.edge_family = EdgeFamily::DependsOn;
    edge.relation_kind = Some("calls".into());
    world
        .storage
        .apply(ChangeSet {
            scope: world.scope(),
            nodes: vec![target.clone(), dependency.clone()],
            edges: vec![edge],
            evict_file_paths: Vec::new(),
        })
        .await
        .unwrap();
    let result = hylla_enrich::handlers::context::enrichment_context(
        &RealStore(world.storage.clone()),
        &policy(),
        &world.scope(),
        &target.core.id,
        hylla_model::SnapshotPredicate::At(target.version.version_start),
    )
    .await;
    assert!(
        matches!(result, Err(hylla_enrich::HandlerError::DependencySummaryMissing { ref id }) if *id == dependency.core.id),
        "eligible outside dependency without prose must refuse context: {result:?}"
    );
    let epoch_before = world
        .storage
        .artifact_mutation_epoch(&world.artifact)
        .await
        .unwrap();
    let mut submitted = target.clone();
    let mut accepted =
        submission(target.core.id.clone(), "must not publish without grounding").enrichment;
    accepted.review_pass = 1;
    submitted.enrichment = Some(accepted);
    let mut dependencies = std::collections::BTreeMap::new();
    dependencies.insert(
        dependency.core.id.clone(),
        hylla_storage::traits::EnrichmentChildAnchor {
            expected_version_start: dependency.version.version_start,
            expected_content_hash: dependency.core.content_fingerprint(),
            expected_prior_enrichment: None,
            requires_summary: true,
        },
    );
    let result = world
        .storage
        .apply_enrichment_submit(
            ChangeSet {
                scope: world.scope(),
                nodes: vec![submitted],
                edges: Vec::new(),
                evict_file_paths: Vec::new(),
            },
            hylla_storage::CasExpectation {
                node_id: target.core.id.clone(),
                expected_version_start: target.version.version_start,
                intent: hylla_storage::CasIntent::EnrichmentSubmit {
                    expected_content_fingerprint: target.core.content_fingerprint(),
                    expected_prior_enrichment: None,
                    children: std::collections::BTreeMap::new(),
                    dependencies,
                    dependency_kinds: None,
                },
            },
            hylla_ingest::testing::expected_vector(),
        )
        .await;
    assert!(
        matches!(
            result,
            Err(hylla_storage_sqlite::SqliteError::CasDrift {
                cause: hylla_storage::CasDriftCause::AnchorDrift,
                ..
            })
        ),
        "matching missing-prose anchors must refuse in final SQLite CAS: {result:?}"
    );
    assert_eq!(
        world
            .storage
            .get_node(&world.scope(), &target.core.id)
            .await
            .unwrap(),
        target
    );
    assert_eq!(
        world
            .storage
            .artifact_mutation_epoch(&world.artifact)
            .await
            .unwrap(),
        epoch_before
    );
    assert_eq!(world.open_vector_rows(&target.core.id), 0);
    let mut non_enriched = dependency.clone();
    non_enriched.enrichment =
        Some(submission(non_enriched.core.id.clone(), "not accepted").enrichment);
    non_enriched.enrichment.as_mut().unwrap().status = EnrichmentStatus::EnrichmentIneligible;
    world
        .storage
        .apply(ChangeSet {
            scope: world.scope(),
            nodes: vec![non_enriched],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .unwrap();
    let refused = hylla_enrich::handlers::context::enrichment_context(
        &RealStore(world.storage.clone()),
        &policy(),
        &world.scope(),
        &target.core.id,
        hylla_model::SnapshotPredicate::At(target.version.version_start),
    )
    .await;
    assert!(
        matches!(
            refused,
            Err(hylla_enrich::HandlerError::DependencySummaryMissing { .. })
        ),
        "non-Enriched status cannot satisfy an eligible dependency"
    );
    let epoch = world
        .storage
        .artifact_mutation_epoch(&world.artifact)
        .await
        .unwrap();
    let convenience = submit_summaries(
        &RealStore(world.storage.clone()),
        &policy(),
        &embedder(),
        &world.scope(),
        vec![submission(
            target.core.id.clone(),
            "non-Enriched convenience submit",
        )],
    )
    .await;
    assert!(
        matches!(
            convenience.as_slice(),
            [SubmitOutcome::Rejected {
                error: hylla_enrich::HandlerError::Store(hylla_storage::StorageError::CasDrift {
                    cause: hylla_storage::CasDriftCause::AnchorDrift,
                    ..
                }),
                ..
            }]
        ),
        "convenience path must enforce eligible dependency prose: {convenience:?}"
    );
    assert_eq!(
        world
            .storage
            .get_node(&world.scope(), &target.core.id)
            .await
            .unwrap(),
        target
    );
    assert_eq!(
        world
            .storage
            .artifact_mutation_epoch(&world.artifact)
            .await
            .unwrap(),
        epoch
    );
    assert_eq!(world.open_vector_rows(&target.core.id), 0);
    let mut fresh = dependency.clone();
    fresh.enrichment = Some(submission(fresh.core.id.clone(), "fresh dependency prose").enrichment);
    fresh.enrichment.as_mut().unwrap().review_due = true;
    world
        .storage
        .apply(ChangeSet {
            scope: world.scope(),
            nodes: vec![fresh],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .unwrap();
    let due = Snapshot::committed(2).unwrap();
    world.conn().execute("INSERT INTO summary_replacements_due \
        (scope_kind, artifact_id, branch, node_id, version_start, generation_uuid, invalidated_at) \
        SELECT scope_kind, artifact_id, branch, node_id, version_start, uuid, ?2 FROM nodes WHERE node_id=?1",
        rusqlite::params![dependency.core.id.as_str(), due.value()]).unwrap();
    let stale = hylla_enrich::handlers::context::enrichment_context(
        &RealStore(world.storage.clone()),
        &policy(),
        &world.scope(),
        &target.core.id,
        hylla_model::SnapshotPredicate::At(due),
    )
    .await;
    assert!(
        matches!(stale, Err(hylla_enrich::HandlerError::SummaryReplacementPending { ref id }) if *id == dependency.core.id),
        "already-stale outside-SCC prose refuses context: {stale:?}"
    );
    world
        .conn()
        .execute(
            "DELETE FROM summary_replacements_due WHERE node_id=?1",
            [dependency.core.id.as_str()],
        )
        .unwrap();
    let context = hylla_enrich::handlers::context::enrichment_context(
        &RealStore(world.storage.clone()),
        &policy(),
        &world.scope(),
        &target.core.id,
        hylla_model::SnapshotPredicate::At(target.version.version_start),
    )
    .await
    .expect("review_due alone does not invalidate accepted prose");
    hylla_enrich::handlers::submit::submit_summary(
        &RealStore(world.storage.clone()),
        &embedder(),
        &world.scope(),
        context,
        submission(target.core.id.clone(), "fresh outside control"),
    )
    .await
    .expect("accepted outside prose permits publication");
}

#[tokio::test]
async fn declared_ineligible_dependency_needs_no_summary_prose() {
    let world = World::new().await;
    let target = world.node(
        "graph-only-caller",
        "code.function_item",
        Some("fn caller() {}"),
    );
    let dependency = world.node(
        "graph-only-dependency",
        "code.use_declaration",
        Some("use crate::item;"),
    );
    let mut edge = world.contains(&target.core.id, &dependency.core.id);
    edge.edge_family = EdgeFamily::DependsOn;
    edge.relation_kind = Some("imports".into());
    world
        .storage
        .apply(ChangeSet {
            scope: world.scope(),
            nodes: vec![target.clone(), dependency],
            edges: vec![edge],
            evict_file_paths: Vec::new(),
        })
        .await
        .unwrap();
    let context = hylla_enrich::handlers::context::enrichment_context(
        &RealStore(world.storage.clone()),
        &policy(),
        &world.scope(),
        &target.core.id,
        hylla_model::SnapshotPredicate::At(target.version.version_start),
    )
    .await
    .expect("declared ineligible dependency is satisfied without prose");
    hylla_enrich::handlers::submit::submit_summary(
        &RealStore(world.storage.clone()),
        &embedder(),
        &world.scope(),
        context,
        submission(target.core.id, "graph-only control"),
    )
    .await
    .expect("declared graph-only dependency does not deadlock submit");
}

#[tokio::test]
async fn recursive_replacements_can_read_accepted_predecessor_grounding() {
    for self_recursive in [false, true] {
        let world = World::new().await;
        let mut a = world.node("recursive-a", "code.function_item", Some("fn a() {}"));
        let mut b = world.node("recursive-b", "code.function_item", Some("fn b() {}"));
        a.enrichment = Some(submission(a.core.id.clone(), "accepted A").enrichment);
        b.enrichment = Some(submission(b.core.id.clone(), "accepted B").enrichment);
        let mut ab = world.contains(
            &a.core.id,
            if self_recursive {
                &a.core.id
            } else {
                &b.core.id
            },
        );
        ab.edge_family = EdgeFamily::DependsOn;
        ab.relation_kind = Some("calls".into());
        let mut edges = vec![ab];
        if !self_recursive {
            let mut ba = world.contains(&b.core.id, &a.core.id);
            ba.edge_family = EdgeFamily::DependsOn;
            ba.relation_kind = Some("calls".into());
            edges.push(ba);
        }
        world
            .storage
            .apply(ChangeSet {
                scope: world.scope(),
                nodes: vec![a.clone(), b.clone()],
                edges,
                evict_file_paths: Vec::new(),
            })
            .await
            .unwrap();
        let due = Snapshot::committed(2).unwrap();
        world.conn().execute("INSERT INTO summary_replacements_due \
            (scope_kind, artifact_id, branch, node_id, version_start, generation_uuid, invalidated_at) \
            SELECT scope_kind, artifact_id, branch, node_id, version_start, uuid, ?1 FROM nodes", [due.value()]).unwrap();
        let context = hylla_enrich::handlers::context::enrichment_context(
            &RealStore(world.storage.clone()),
            &policy(),
            &world.scope(),
            &a.core.id,
            hylla_model::SnapshotPredicate::At(due),
        )
        .await
        .expect("recursive peers may use exact accepted predecessors");
        assert_eq!(context.dependencies.len(), 1);
        assert_eq!(
            context.dependencies[0].id,
            if self_recursive {
                a.core.id.clone()
            } else {
                b.core.id.clone()
            }
        );
        assert_eq!(
            context.dependencies[0].enrichment.as_ref().unwrap().summary,
            if self_recursive {
                "accepted A"
            } else {
                "accepted B"
            }
        );
        assert!(
            context.dependencies[0].accepted_predecessor,
            "recursive prose must carry its predecessor label"
        );
        world
            .storage
            .upsert_artifact(
                &world.artifact,
                &hylla_storage::ArtifactMeta {
                    display_name: "recursive".into(),
                    latest_version: due,
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .unwrap();
        world
            .storage
            .record_snapshot_version(
                &world.artifact,
                &hylla_storage::SnapshotVersion {
                    snapshot: due,
                    version: None,
                    label: None,
                    git_hash: Some("recursive-source".into()),
                },
            )
            .await
            .unwrap();
        let peer_context = if self_recursive {
            None
        } else {
            Some(
                hylla_enrich::handlers::context::enrichment_context(
                    &RealStore(world.storage.clone()),
                    &policy(),
                    &world.scope(),
                    &b.core.id,
                    hylla_model::SnapshotPredicate::At(due),
                )
                .await
                .expect("peer accepted predecessor context"),
            )
        };
        hylla_enrich::handlers::submit::submit_summary(
            &RealStore(world.storage.clone()),
            &embedder(),
            &world.scope(),
            context.clone(),
            submission(a.core.id.clone(), "recursive replacement"),
        )
        .await
        .expect("exact accepted recursive predecessor permits replacement");
        if self_recursive {
            let before = world
                .storage
                .get_node(&world.scope(), &a.core.id)
                .await
                .unwrap();
            let epoch = world
                .storage
                .artifact_mutation_epoch(&world.artifact)
                .await
                .unwrap();
            let vectors = world.open_vector_rows(&a.core.id);
            let stale = hylla_enrich::handlers::submit::submit_summary(
                &RealStore(world.storage.clone()),
                &embedder(),
                &world.scope(),
                context,
                submission(a.core.id.clone(), "stale self grounding"),
            )
            .await;
            assert!(matches!(
                stale,
                Err(hylla_enrich::HandlerError::Store(
                    hylla_storage::StorageError::CasDrift {
                        cause: hylla_storage::CasDriftCause::AnchorDrift,
                        ..
                    }
                ))
            ));
            assert_eq!(
                world
                    .storage
                    .get_node(&world.scope(), &a.core.id)
                    .await
                    .unwrap(),
                before
            );
            assert_eq!(
                world
                    .storage
                    .artifact_mutation_epoch(&world.artifact)
                    .await
                    .unwrap(),
                epoch
            );
            assert_eq!(world.open_vector_rows(&a.core.id), vectors);
        }
        if let Some(peer_context) = peer_context {
            let peer_before = world
                .storage
                .get_node(&world.scope(), &b.core.id)
                .await
                .unwrap();
            let epoch_before = world
                .storage
                .artifact_mutation_epoch(&world.artifact)
                .await
                .unwrap();
            let vectors_before = world.open_vector_rows(&b.core.id);
            let stale = hylla_enrich::handlers::submit::submit_summary(
                &RealStore(world.storage.clone()),
                &embedder(),
                &world.scope(),
                peer_context,
                submission(b.core.id.clone(), "stale peer grounding"),
            )
            .await;
            assert!(
                matches!(
                    stale,
                    Err(hylla_enrich::HandlerError::Store(
                        hylla_storage::StorageError::CasDrift {
                            cause: hylla_storage::CasDriftCause::AnchorDrift,
                            ..
                        }
                    ))
                ),
                "peer publication must invalidate the old accepted-generation anchor: {stale:?}"
            );
            assert_eq!(
                world
                    .storage
                    .get_node(&world.scope(), &b.core.id)
                    .await
                    .unwrap(),
                peer_before
            );
            assert_eq!(
                world
                    .storage
                    .artifact_mutation_epoch(&world.artifact)
                    .await
                    .unwrap(),
                epoch_before
            );
            assert_eq!(world.open_vector_rows(&b.core.id), vectors_before);
            let latest = world
                .storage
                .get_node(&world.scope(), &a.core.id)
                .await
                .unwrap()
                .version
                .version_start;
            let fresh = hylla_enrich::handlers::context::enrichment_context(
                &RealStore(world.storage.clone()),
                &policy(),
                &world.scope(),
                &b.core.id,
                hylla_model::SnapshotPredicate::At(latest),
            )
            .await
            .expect("refreshed peer context");
            hylla_enrich::handlers::submit::submit_summary(
                &RealStore(world.storage.clone()),
                &embedder(),
                &world.scope(),
                fresh,
                submission(b.core.id.clone(), "peer replacement"),
            )
            .await
            .expect("second SCC member publishes after refresh");
        }
    }
}

#[tokio::test]
async fn dependency_only_grounding_is_rechecked_after_context_read() {
    let world = World::new().await;
    let target = world.node("caller", "code.function_item", Some("fn caller() {}"));
    let mut dependency = world.node("callee", "code.function_item", Some("fn callee() {}"));
    dependency.enrichment =
        Some(submission(dependency.core.id.clone(), "accepted dependency").enrichment);
    let mut edge = world.contains(&target.core.id, &dependency.core.id);
    edge.edge_family = EdgeFamily::DependsOn;
    edge.relation_kind = Some("calls".into());
    world
        .storage
        .apply(ChangeSet {
            scope: world.scope(),
            nodes: vec![target.clone(), dependency.clone()],
            edges: vec![edge.clone()],
            evict_file_paths: Vec::new(),
        })
        .await
        .unwrap();
    let store = RealStore(world.storage.clone());
    let context = hylla_enrich::handlers::context::enrichment_context(
        &store,
        &policy(),
        &world.scope(),
        &target.core.id,
        hylla_model::SnapshotPredicate::At(target.version.version_start),
    )
    .await
    .expect("read dependency grounding");
    assert_eq!(
        context.dependencies.len(),
        1,
        "fixture grounds on direct dependency only"
    );
    let invalidated_at = Snapshot::committed(2).unwrap();
    world.conn().execute("INSERT INTO summary_replacements_due \
        (scope_kind, artifact_id, branch, node_id, version_start, generation_uuid, invalidated_at) \
        SELECT scope_kind, artifact_id, branch, node_id, version_start, uuid, ?2 FROM nodes WHERE node_id=?1",
        rusqlite::params![dependency.core.id.as_str(), invalidated_at.value()]).unwrap();
    let result = hylla_enrich::handlers::submit::submit_summary(
        &store,
        &embedder(),
        &world.scope(),
        context.clone(),
        submission(target.core.id.clone(), "stale dependency grounding"),
    )
    .await;
    assert!(
        result.is_err(),
        "dependency invalidation after context must refuse: {result:?}"
    );
    assert!(
        world
            .storage
            .get_node(&world.scope(), &target.core.id)
            .await
            .unwrap()
            .enrichment
            .is_none()
    );
    world
        .conn()
        .execute(
            "DELETE FROM summary_replacements_due WHERE node_id=?1",
            [dependency.core.id.as_str()],
        )
        .unwrap();
    world
        .conn()
        .execute(
            "DELETE FROM edges WHERE from_id=?1 AND edge_family='depends_on'",
            [target.core.id.as_str()],
        )
        .unwrap();
    let removed = hylla_enrich::handlers::submit::submit_summary(
        &store,
        &embedder(),
        &world.scope(),
        context.clone(),
        submission(target.core.id.clone(), "removed dependency"),
    )
    .await;
    assert!(
        removed.is_err(),
        "removed grounding edge must refuse: {removed:?}"
    );
    world
        .storage
        .apply(ChangeSet {
            scope: world.scope(),
            nodes: Vec::new(),
            edges: vec![edge],
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("restore dependency edge");
    let mut added_edge = world.contains(&target.core.id, &target.core.id);
    added_edge.edge_family = EdgeFamily::DependsOn;
    added_edge.relation_kind = Some("calls".into());
    world
        .storage
        .apply(ChangeSet {
            scope: world.scope(),
            nodes: Vec::new(),
            edges: vec![added_edge],
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("add new dependency after grounding");
    let added = hylla_enrich::handlers::submit::submit_summary(
        &store,
        &embedder(),
        &world.scope(),
        context.clone(),
        submission(
            target.core.id.clone(),
            "new dependency absent from grounding",
        ),
    )
    .await;
    assert!(
        added.is_err(),
        "new dependency must invalidate old grounding: {added:?}"
    );
    world
        .conn()
        .execute(
            "DELETE FROM edges WHERE from_id=?1 AND to_id=?1 AND edge_family='depends_on'",
            [target.core.id.as_str()],
        )
        .unwrap();
    hylla_enrich::handlers::submit::submit_summary(
        &store,
        &embedder(),
        &world.scope(),
        context,
        submission(target.core.id, "fresh dependency control"),
    )
    .await
    .expect("unchanged dependency accepts same context");
}

#[tokio::test]
async fn pending_replacement_preserves_the_accepted_predecessor() {
    let world = World::new().await;
    let mut unit = world.node("retained", "code.function_item", Some("fn retained() {}"));
    unit.enrichment = Some(submission(unit.core.id.clone(), "accepted predecessor").enrichment);
    let container = world.node("retained-container", "code.mod_item", None);
    let incoming = world.contains(&container.core.id, &unit.core.id);
    world
        .storage
        .apply(ChangeSet {
            scope: world.scope(),
            nodes: vec![unit.clone(), container],
            edges: vec![incoming],
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("seed accepted generation");
    world.seed_content_vector(&unit).await;
    let invalidated_at = Snapshot::committed(2).expect("invalidation snapshot");
    world
        .storage
        .upsert_artifact(
            &world.artifact,
            &hylla_storage::ArtifactMeta {
                display_name: "replacement fixture".into(),
                latest_version: invalidated_at,
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect("record committed head");
    world
        .storage
        .record_snapshot_version(
            &world.artifact,
            &hylla_storage::SnapshotVersion {
                snapshot: invalidated_at,
                version: None,
                label: None,
                git_hash: Some("replacement-source".into()),
            },
        )
        .await
        .expect("record canonical structural source");
    world.conn().execute(
        "INSERT INTO summary_replacements_due \
         (scope_kind, artifact_id, branch, node_id, version_start, generation_uuid, invalidated_at) \
         SELECT scope_kind, artifact_id, branch, node_id, version_start, uuid, ?2 FROM nodes WHERE node_id=?1",
        rusqlite::params![unit.core.id.as_str(), invalidated_at.value()],
    ).expect("seed replacement obligation");
    let mut working_edge = world.contains(&unit.core.id, &unit.core.id);
    working_edge.edge_family = EdgeFamily::DependsOn;
    working_edge.relation_kind = Some("calls".into());
    working_edge.version = SnapshotWindow::open(Snapshot::working(2, 1).unwrap());
    world
        .storage
        .advance_working_set(vec![hylla_storage::WorkingSetOp::EdgeOpen(
            hylla_storage::WorkingEdgeOpen {
                edge: working_edge.clone(),
            },
        )])
        .await
        .expect("open real working incident edge");
    let working_epoch = world
        .storage
        .artifact_mutation_epoch(&world.artifact)
        .await
        .expect("working epoch");
    let working_refusal = submit_summaries(
        &RealStore(world.storage.clone()),
        &policy(),
        &embedder(),
        &world.scope(),
        vec![submission(
            unit.core.id.clone(),
            "must not publish working edge",
        )],
    )
    .await;
    assert!(
        matches!(
            working_refusal.as_slice(),
            [SubmitOutcome::Rejected {
                error: hylla_enrich::HandlerError::Store(hylla_storage::StorageError::CasDrift {
                    cause: hylla_storage::CasDriftCause::FrontierMidEdit { .. },
                    ..
                }),
                ..
            }]
        ),
        "working incident edge must refuse replacement with its remedy: {working_refusal:?}"
    );
    assert_eq!(
        world
            .storage
            .artifact_mutation_epoch(&world.artifact)
            .await
            .expect("unchanged epoch"),
        working_epoch
    );
    assert_eq!(
        world
            .storage
            .get_node(&world.scope(), &unit.core.id)
            .await
            .expect("unchanged target"),
        unit
    );
    let head: i64 = world
        .conn()
        .query_row(
            "SELECT latest_version FROM artifacts WHERE artifact_id=?1 AND branch=?2",
            (
                world.artifact.artifact_id.as_str(),
                world.artifact.branch.as_str(),
            ),
            |row| row.get(0),
        )
        .expect("unchanged head");
    assert_eq!(head, invalidated_at.value());
    let working_rows: i64 = world
        .conn()
        .query_row(
            "SELECT count(*) FROM edges WHERE version_start=?1 AND version_end IS NULL",
            [working_edge.version.version_start.value()],
            |row| row.get(0),
        )
        .expect("working edge retained");
    assert_eq!(working_rows, 1, "refusal preserves the uncommitted edge");
    world
        .conn()
        .execute(
            "DELETE FROM edges WHERE version_start=?1",
            [working_edge.version.version_start.value()],
        )
        .expect("remove owned working-edge fixture");
    let epoch_before = world
        .storage
        .artifact_mutation_epoch(&world.artifact)
        .await
        .expect("epoch");
    world.conn().execute_batch(
        "CREATE TRIGGER refuse_replacement_vector BEFORE INSERT ON node_embeddings \
         WHEN new.facet='summary' BEGIN SELECT RAISE(ABORT, 'fixture replacement vector refusal'); END",
    ).expect("inject late vector refusal");
    let refused = submit_summaries(
        &RealStore(world.storage.clone()),
        &policy(),
        &embedder(),
        &world.scope(),
        vec![submission(unit.core.id.clone(), "replacement summary")],
    )
    .await;
    assert!(
        matches!(refused.as_slice(), [SubmitOutcome::Rejected { .. }]),
        "late vector failure must refuse publication: {refused:?}"
    );
    let unchanged = world
        .storage
        .get_node(&world.scope(), &unit.core.id)
        .await
        .expect("predecessor after rollback");
    assert_eq!(
        unchanged, unit,
        "late refusal rolls back the node close and successor"
    );
    let publication_rows: i64 = world
        .conn()
        .query_row("SELECT count(*) FROM summary_snapshot_sources", [], |row| {
            row.get(0)
        })
        .expect("publication rows");
    assert_eq!(
        publication_rows, 0,
        "source publication rolls back with vector failure"
    );
    assert_eq!(
        world
            .storage
            .artifact_mutation_epoch(&world.artifact)
            .await
            .expect("epoch after refusal"),
        epoch_before
    );
    let head: i64 = world
        .conn()
        .query_row(
            "SELECT latest_version FROM artifacts WHERE artifact_id=?1 AND branch=?2",
            (
                world.artifact.artifact_id.as_str(),
                world.artifact.branch.as_str(),
            ),
            |row| row.get(0),
        )
        .expect("head after refusal");
    assert_eq!(
        head,
        invalidated_at.value(),
        "refusal preserves artifact head"
    );
    assert_eq!(
        world.facets(&unit.core.id),
        ["content".to_owned()].into(),
        "content vector retirement rolls back too"
    );
    world
        .conn()
        .execute_batch("DROP TRIGGER refuse_replacement_vector")
        .expect("remove fixture fault");
    let outcomes = submit_summaries(
        &RealStore(world.storage.clone()),
        &policy(),
        &embedder(),
        &world.scope(),
        vec![submission(unit.core.id.clone(), "replacement summary")],
    )
    .await;
    assert!(
        matches!(outcomes.as_slice(), [SubmitOutcome::Accepted { .. }]),
        "replacement must publish: {outcomes:?}"
    );
    let predecessor: String = world.conn().query_row(
        "SELECT json_extract(enrichment_json, '$.summary') FROM nodes WHERE node_id=?1 AND version_start=?2",
        rusqlite::params![unit.core.id.as_str(), unit.version.version_start.value()],
        |row| row.get(0),
    ).expect("read predecessor");
    assert_eq!(
        predecessor, "accepted predecessor",
        "replacement publication must not rewrite historical accepted prose"
    );
    let current = world
        .storage
        .get_node(&world.scope(), &unit.core.id)
        .await
        .expect("current generation");
    assert!(
        current.version.version_start > invalidated_at,
        "replacement publishes strictly above the structural head"
    );
    assert_eq!(
        current
            .enrichment
            .as_ref()
            .expect("current summary")
            .summary,
        "replacement summary"
    );
    assert_eq!(
        current.core.content, unit.core.content,
        "the successor hydrates canonical content"
    );
    assert_eq!(world.facets(&unit.core.id), both());
    let next_invalidation = Snapshot::committed(current.version.version_start.band() + 1).unwrap();
    world
        .storage
        .upsert_artifact(
            &world.artifact,
            &hylla_storage::ArtifactMeta {
                display_name: "replacement fixture".into(),
                latest_version: next_invalidation,
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect("next structural head");
    world
        .storage
        .record_snapshot_version(
            &world.artifact,
            &hylla_storage::SnapshotVersion {
                snapshot: next_invalidation,
                version: None,
                label: None,
                git_hash: Some("second-source".into()),
            },
        )
        .await
        .expect("next source mapping");
    world.conn().execute("INSERT INTO summary_replacements_due \
        (scope_kind, artifact_id, branch, node_id, version_start, generation_uuid, invalidated_at) \
        SELECT scope_kind, artifact_id, branch, node_id, version_start, uuid, ?2 FROM nodes WHERE node_id=?1 AND version_end IS NULL",
        rusqlite::params![unit.core.id.as_str(), next_invalidation.value()]).expect("second obligation");
    let outcomes = submit_summaries(
        &RealStore(world.storage.clone()),
        &policy(),
        &embedder(),
        &world.scope(),
        vec![submission(unit.core.id.clone(), "second replacement")],
    )
    .await;
    assert!(
        matches!(outcomes.as_slice(), [SubmitOutcome::Accepted { .. }]),
        "repeat replacement: {outcomes:?}"
    );
    let latest = world
        .storage
        .get_node(&world.scope(), &unit.core.id)
        .await
        .expect("second successor");
    assert!(latest.version.version_start > next_invalidation);
    assert_eq!(latest.core.content, unit.core.content);
    let copies: i64 = world
        .conn()
        .query_row(
            "SELECT count(content) FROM nodes WHERE node_id=?1",
            [unit.core.id.as_str()],
            |row| row.get(0),
        )
        .expect("canonical copies");
    assert_eq!(copies, 1, "repeated replacement keeps one canonical owner");
    let connection = world.conn();
    let mut statement = connection.prepare("SELECT version_start, version_end, uuid FROM edges WHERE to_id=?1 ORDER BY version_start").expect("edge history");
    let windows = statement
        .query_map([unit.core.id.as_str()], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .expect("read edge history")
        .collect::<Result<Vec<_>, _>>()
        .expect("edge windows");
    assert_eq!(windows.len(), 3, "incident edge rolls at each successor");
    assert_eq!(windows[0].0, unit.version.version_start.value());
    assert_eq!(windows[0].1, Some(current.version.version_start.value()));
    assert_eq!(windows[1].0, current.version.version_start.value());
    assert_eq!(windows[1].1, Some(latest.version.version_start.value()));
    assert_eq!(windows[2].0, latest.version.version_start.value());
    assert_eq!(windows[2].1, None);
    assert_ne!(windows[0].2, windows[1].2);
    assert_ne!(windows[1].2, windows[2].2);
}

/// A port nothing listens on: the connect is refused, so the declared bound is
/// what makes the refusal FAST, and the test's own completion is what proves
/// the call cannot hang.
fn closed_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("setup: bind loopback");
    let port = listener.local_addr().expect("setup: bound addr").port();
    drop(listener);
    port
}

/// A real openai-compat client at short declared bounds, aimed at nothing.
fn unreachable_embedder() -> SummaryEmbeddingRuntime {
    const MODEL: &str = "fixture/unreachable-embedding-model";
    let embedder = hylla_llm::OpenAiCompat::bounded(
        format!("http://127.0.0.1:{}/v1", closed_port()),
        MODEL,
        None,
        std::time::Duration::from_millis(2_000),
        std::time::Duration::from_millis(250),
        hylla_llm::DeclaredWidth {
            width: hylla_ingest::testing::dimension(),
            request: false,
        },
    )
    .expect("setup: build the bounded client");
    SummaryEmbeddingRuntime::new(
        embedder,
        hylla_llm::GuardConfig {
            max_input_tokens: 8_192,
            margin: 0,
            batch: hylla_llm::BatchLimits {
                max_batch_tokens: std::num::NonZeroUsize::new(8_192).expect("setup: nonzero"),
                max_batch_items: None,
                max_batch_bytes: None,
            },
        },
        hylla_llm::TokenCounter::resolve(hylla_llm::CL100K_BASE).expect("setup: tokenizer"),
        MODEL,
        hylla_ingest::testing::dimension(),
    )
    .expect("setup: the declared route is self-consistent")
}

/// An unreachable declared endpoint stops the submit, typed, with the node
/// exactly as it was. Not a warning, not a summary filed without its vector.
#[tokio::test]
async fn an_unreachable_endpoint_refuses_the_submit_and_writes_nothing() {
    let world = World::new().await;
    let unit = world.node("area_sum", "code.function_item", Some("fn area_sum() {}"));
    world
        .storage
        .apply(ChangeSet {
            scope: world.scope(),
            evict_file_paths: Vec::new(),
            nodes: vec![unit.clone()],
            edges: Vec::new(),
        })
        .await
        .expect("setup: seed the graph");
    world.seed_content_vector(&unit).await;

    let store = RealStore(world.storage.clone());
    let outcomes = submit_summaries(
        &store,
        &policy(),
        &unreachable_embedder(),
        &world.scope(),
        vec![submission(
            unit.core.id.clone(),
            "a summary nobody can embed",
        )],
    )
    .await;
    match outcomes.as_slice() {
        [SubmitOutcome::Rejected { node_id, error }] => {
            assert_eq!(*node_id, unit.core.id);
            assert!(
                matches!(
                    error,
                    hylla_enrich::HandlerError::SummaryEmbed(SummaryEmbedError::Provider { .. })
                ),
                "the provider fault must reach the caller typed, got {error:?}"
            );
        }
        other => panic!("an unreachable endpoint must refuse the submit: {other:?}"),
    }

    let stored = Storage::get_node(&world.storage, &world.scope(), &unit.core.id)
        .await
        .expect("read the target back");
    assert!(
        stored.enrichment.is_none(),
        "a refused embed leaves no summary behind"
    );
    assert_eq!(
        world.facets(&unit.core.id),
        ["content".to_owned()].into(),
        "only the content vector seeded before the submit survives"
    );
}

/// A structural-only node promises no summaries and no vectors (DL-320 item 4,
/// DL-328), so a summary for one is refused and the node stays exactly as the
/// label describes it. Accepting it would leave a labelled node holding a
/// summary vector, which the artifact's label then denies.
#[tokio::test]
async fn a_summary_for_a_structural_only_node_is_refused_and_writes_nothing() {
    let world = World::new().await;
    let mut container = world.node("shapes", "code.mod_item", None);
    container.core.structural_only = true;
    world
        .storage
        .apply(ChangeSet {
            scope: world.scope(),
            evict_file_paths: Vec::new(),
            nodes: vec![container.clone()],
            edges: Vec::new(),
        })
        .await
        .expect("setup: seed the graph");

    let outcomes = submit_summaries(
        &RealStore(world.storage.clone()),
        &policy(),
        &embedder(),
        &world.scope(),
        vec![submission(container.core.id.clone(), "a module summary")],
    )
    .await;
    match outcomes.as_slice() {
        [SubmitOutcome::Rejected { node_id, error }] => {
            assert_eq!(*node_id, container.core.id);
            assert!(
                matches!(
                    error,
                    hylla_enrich::HandlerError::TargetIneligible {
                        reason: hylla_enrich::IneligibleReason::StructuralOnly,
                        ..
                    }
                ),
                "the refusal must name the structural-only label, got {error:?}"
            );
        }
        other => panic!("a structural-only node must refuse a summary: {other:?}"),
    }

    let stored = Storage::get_node(&world.storage, &world.scope(), &container.core.id)
        .await
        .expect("read the target back");
    assert!(stored.enrichment.is_none(), "no summary is written");
    assert!(stored.core.structural_only, "the label is untouched");
    assert!(
        world.facets(&container.core.id).is_empty(),
        "a structural-only node holds no vector"
    );
}

/// The declared cap refuses ahead of the wire, and the refusal is terminal:
/// splitting a summary is structural work, never a silent skip here.
#[tokio::test]
async fn an_over_cap_summary_refuses_the_submit_and_writes_nothing() {
    let world = World::new().await;
    let unit = world.node("area_sum", "code.function_item", Some("fn area_sum() {}"));
    world
        .storage
        .apply(ChangeSet {
            scope: world.scope(),
            evict_file_paths: Vec::new(),
            nodes: vec![unit.clone()],
            edges: Vec::new(),
        })
        .await
        .expect("setup: seed the graph");

    let content = hylla_ingest::testing::content_embedding_runtime();
    let embedder = SummaryEmbeddingRuntime::new(
        content.bounded(),
        hylla_llm::GuardConfig {
            // A margin at the limit declares a cap of zero: every input is over.
            margin: content.guard().max_input_tokens,
            ..*content.guard()
        },
        *content.token_counter(),
        content.model(),
        content.dimension(),
    )
    .expect("setup: a zero cap is a declaration, not a defect");

    let outcomes = submit_summaries(
        &RealStore(world.storage.clone()),
        &policy(),
        &embedder,
        &world.scope(),
        vec![submission(unit.core.id.clone(), "over the declared cap")],
    )
    .await;
    match outcomes.as_slice() {
        [SubmitOutcome::Rejected { error, .. }] => assert!(
            matches!(
                error,
                hylla_enrich::HandlerError::SummaryEmbed(SummaryEmbedError::OverCap { .. })
            ),
            "the declared cap must refuse typed, got {error:?}"
        ),
        other => panic!("an over-cap summary must refuse the submit: {other:?}"),
    }

    let stored = Storage::get_node(&world.storage, &world.scope(), &unit.core.id)
        .await
        .expect("read the target back");
    assert!(stored.enrichment.is_none(), "nothing is written");
    assert!(
        world.facets(&unit.core.id).is_empty(),
        "no vector is filed for a summary that was never embedded"
    );
}
