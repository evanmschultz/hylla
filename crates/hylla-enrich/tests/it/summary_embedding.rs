//! A submitted summary is embedded: a function-level unit ends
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
use hylla_test_support::rows::open_sql;
use tempfile::TempDir;

const ARTIFACT: &str = "hylla-enrich/summary-embedding";

struct RealStore(SqliteStorage);

#[async_trait]
impl EnrichmentStore for RealStore {
    type Error = StorageError;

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

/// Text-dependent, so a stored summary vector can be matched to the text it
/// embeds rather than merely counted.
fn text_embedder() -> SummaryEmbeddingRuntime {
    let content = hylla_ingest::testing::text_embedding_runtime();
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
            position: None,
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
                    expected_snapshot_start: node.version.snapshot_start,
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
                &format!(
                    "SELECT count(node_id) FROM node_embeddings WHERE node_id = ?1 AND {open}",
                    open = open_sql("")
                ),
                [node.as_str()],
                |row| row.get(0),
            )
            .expect("setup: count vector rows")
    }

    fn conn(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.db.as_std_path()).expect("setup: open corpus file")
    }

    /// Every stored row of `node`, open or closed.
    fn node_rows(&self, node: &NodeId) -> i64 {
        self.conn()
            .query_row(
                "SELECT count(node_id) FROM nodes WHERE node_id = ?1",
                [node.as_str()],
                |row| row.get(0),
            )
            .expect("setup: count node rows")
    }

    /// The open summary vector of `node`, as stored bytes.
    fn open_summary_blob(&self, node: &NodeId) -> Vec<u8> {
        self.conn()
            .query_row(
                &format!(
                    "SELECT embedding FROM node_embeddings
                     WHERE node_id = ?1 AND facet = 'summary' AND {open}",
                    open = open_sql("")
                ),
                [node.as_str()],
                |row| row.get(0),
            )
            .expect("setup: read the one open summary vector")
    }

    /// Open vector facets of `node`, read from the file with a raw connection.
    fn facets(&self, node: &NodeId) -> BTreeSet<String> {
        self.conn()
            .prepare(&format!(
                "SELECT facet FROM node_embeddings WHERE node_id = ?1 AND {open}",
                open = open_sql("")
            ))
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
        &text_embedder(),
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

    // A version holds one summary: a second submit is refused, and the first
    // summary, its vector and the node's one row stay exactly as they were.
    let first_vector = world.open_summary_blob(&unit.core.id);
    let rows_before = world.node_rows(&unit.core.id);
    let outcomes = submit_summaries(
        &store,
        &policy,
        &text_embedder(),
        &world.scope(),
        vec![submission(unit.core.id.clone(), "a second, better summary")],
    )
    .await;
    assert!(
        matches!(
            outcomes.as_slice(),
            [SubmitOutcome::Rejected {
                error: hylla_enrich::HandlerError::VersionAlreadySummarized { .. },
                ..
            }]
        ),
        "a second summary must be refused: {outcomes:?}"
    );
    assert_eq!(world.facets(&unit.core.id), both());
    assert_eq!(
        world.open_vector_rows(&unit.core.id),
        2,
        "one open row per facet after a refused second summary"
    );
    assert_eq!(
        world.open_summary_blob(&unit.core.id),
        first_vector,
        "the refused submit left the first summary's vector"
    );
    assert_eq!(
        world.node_rows(&unit.core.id),
        rows_before,
        "the refused submit opened no row"
    );
    let held = Storage::get_node(&world.storage, &world.scope(), &unit.core.id)
        .await
        .expect("the unit");
    assert_eq!(
        held.enrichment.map(|e| (e.summary, e.review_pass)),
        Some(("adds the squares of every side".to_owned(), 1)),
        "the first summary survives"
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

/// A structural-only node promises no summaries and no vectors, so a summary for one is refused and the node stays exactly as the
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
