//! What a summary agent is handed, over a REAL ingest: exactly the summaries
//! the ready frontier waited on, plus the target's own raw bytes. A container
//! stores no text — every byte lives in one piece — so its own bytes must be
//! reassembled from its pieces or the agent summarises it blind.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::StreamExt;
use futures::stream::BoxStream;
use hylla_enrich::handlers::context::{EnrichmentContext, enrichment_context};
use hylla_enrich::handlers::ready::enrichment_ready;
use hylla_enrich::{
    DeclaredEligibilityPolicy, Eligibility, EnrichmentStore, SubmitOutcome, SummarySubmission,
    submit_summaries,
};
use hylla_ingest::code_only_pipeline;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Enrichment,
    EnrichmentStatus, Node, NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotPredicate,
    SnapshotWindow,
};
use hylla_storage::{Storage, StorageError};
use hylla_storage_sqlite::SqliteStorage;
use pretty_assertions::assert_eq;
use tempfile::TempDir;

struct RealStore(Arc<SqliteStorage>);

#[async_trait]
impl EnrichmentStore for RealStore {
    type Error = StorageError;

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, Self::Error> {
        <SqliteStorage as Storage>::get_node(&self.0, scope, id).await
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, Self::Error>> {
        <SqliteStorage as Storage>::nodes(&self.0, q)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, Self::Error>> {
        <SqliteStorage as Storage>::edges(&self.0, q)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, Self::Error> {
        <SqliteStorage as Storage>::apply(&self.0, cs).await
    }
}

#[async_trait]
impl hylla_enrich::handlers::submit::EnrichmentSubmitStore for RealStore {
    async fn enrichment_position(
        &self,
        scope: &Scope,
    ) -> Result<hylla_model::IngestPosition, hylla_enrich::HandlerError<Self::Error>> {
        let Scope::Artifact(artifact) = scope else {
            return Err(hylla_enrich::HandlerError::MissingPublicationPosition);
        };
        match Storage::ingest_producer_state(&*self.0, artifact)
            .await
            .map_err(hylla_enrich::HandlerError::Store)?
        {
            hylla_storage::IngestProducerState::Published(provenance) => Ok(provenance.position),
            hylla_storage::IngestProducerState::FreshScope => {
                Err(hylla_enrich::HandlerError::MissingPublicationPosition)
            }
        }
    }

    async fn apply_enrichment_cas(
        &self,
        changes: ChangeSet,
        expectation: hylla_storage::CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, Self::Error> {
        <SqliteStorage as Storage>::apply_enrichment_submit(
            &self.0,
            changes,
            expectation,
            summary_embedding,
        )
        .await
    }
}

const LIB_RS: &str = "//! Shapes and their areas.\nuse std::fmt;\n\npub struct Square {\n    pub side: f64,\n}\n\nimpl Square {\n    pub fn area(&self) -> f64 {\n        self.side * self.side\n    }\n\n    pub fn double(&self) -> f64 {\n        self.area() * 2.0\n    }\n}\n\npub fn total(squares: &[Square]) -> f64 {\n    squares.iter().map(Square::area).sum()\n}\n";

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/enrich-container-fixture", "main").expect("artifact ref")
}

fn id(path: &str) -> NodeId {
    let mut builder = NodeIdBuilder::new(&artifact());
    for segment in path.split('/') {
        builder = builder.segment(segment);
    }
    builder.build()
}

fn pin() -> SnapshotPredicate {
    SnapshotPredicate::at(Snapshot::committed(2).expect("committed"))
}

async fn shipped_policy() -> DeclaredEligibilityPolicy {
    let db = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("open settings");
    db.seed_default_unit_rules()
        .await
        .expect("seed shipped unit rules");
    DeclaredEligibilityPolicy::new(
        db.unit_rules_all().await.expect("load declaration"),
        hylla_ingest::router::node_language,
    )
    .expect("one declaration per language")
}

fn embedder() -> hylla_enrich::SummaryEmbeddingRuntime {
    let content = hylla_ingest::testing::content_embedding_runtime();
    hylla_enrich::SummaryEmbeddingRuntime::new(
        content.bounded(),
        *content.guard(),
        *content.token_counter(),
        content.model(),
        content.dimension(),
    )
    .expect("the shared test declaration is self-consistent")
}

/// Real bage parse through the production pipeline, then the one `calls`
/// edge a language server would add (`total` uses `area`) — this ingest runs
/// no server, and the dependency half of the frontier needs a real edge.
async fn ingested() -> (RealStore, TempDir) {
    let (storage, repo) = ingest_source(LIB_RS).await;
    let scope = Scope::Artifact(artifact());
    let hylla_storage::IngestProducerState::Published(provenance) =
        Storage::ingest_producer_state(&*storage, &artifact())
            .await
            .expect("published ingest clocks")
    else {
        panic!("fixture ingest must publish provenance");
    };
    <SqliteStorage as Storage>::apply(
        &storage,
        ChangeSet {
            scope: scope.clone(),
            position: provenance.position,
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![Edge {
                from: id("lib.rs/total"),
                to: id("lib.rs/Square-2/area"),
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some("calls".into()),
                scope,
                algo_provenance: "test.lsp-shaped-call@0".into(),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                span: None,
                axes: hylla_model::AxisWindows::open(provenance.position).expect("published axes"),
                version: SnapshotWindow::open(Snapshot::committed(2).expect("committed")),
            }],
        },
    )
    .await
    .expect("add the call edge");
    (RealStore(storage), repo)
}

/// Real bage parse of `lib_rs` through the production pipeline, alone.
async fn ingest_source(lib_rs: &str) -> (Arc<SqliteStorage>, TempDir) {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage
        .configure_embedding_dim(hylla_ingest::testing::dimension())
        .expect("declare the vector width before schema");
    Storage::ensure_schema(&storage)
        .await
        .expect("ensure_schema");
    let storage = Arc::new(storage);
    let repo = TempDir::new().expect("tempdir");
    std::fs::write(repo.path().join("lib.rs"), lib_rs).expect("write lib.rs");
    let root = Utf8PathBuf::from_path_buf(repo.path().to_path_buf()).expect("utf8");
    code_only_pipeline(
        storage.clone(),
        Some(hylla_ingest::testing::content_embedding_runtime()),
    )
    .with_language_servers(hylla_ingest::testing::serverless_languages())
    .with_embedding_units(hylla_ingest::testing::shipped_embedding_units())
    .ingest(
        &root,
        artifact(),
        Snapshot::committed(1).expect("committed"),
    )
    .await
    .expect("real ingest of the fixture");
    (storage, repo)
}

/// Every byte of `node`'s pinned span, rebuilt from the file: the only
/// oracle for "none of this node's own text went missing".
fn source_slice(node: &Node) -> &'static str {
    let loc = node
        .core
        .locator
        .as_ref()
        .expect("a code node carries a locator");
    &ENUM_RS[usize::try_from(loc.start_byte).unwrap()..usize::try_from(loc.end_byte).unwrap()]
}

const ENUM_RS: &str =
    "pub enum Shape {\n    /// A round one.\n    Circle { r: f64 },\n    Dot,\n}\n";

/// A graph-only piece can itself be a container — an `enum_variant` holding
/// `field_declaration`s stores no text of its own — and nothing summarises
/// it, so its bytes reach the enum's agent only if grounding descends into it.
#[tokio::test]
async fn a_graph_only_container_piece_reaches_its_parent_as_raw_text() {
    let (storage, _repo) = ingest_source(ENUM_RS).await;
    let store = RealStore(storage);
    let enum_id = id("lib.rs/Shape");
    let circle = read_at(&store, &id("lib.rs/Shape/Circle")).await;
    assert_eq!(
        circle.core.content, None,
        "precondition: the struct-shaped variant is itself a container"
    );
    let enum_node = read_at(&store, &enum_id).await;
    let ctx = context(&store, &enum_id).await;
    assert_eq!(
        ctx.own_content.as_deref(),
        Some(source_slice(&enum_node)),
        "the enum's whole text: nothing below it is summarised"
    );
}

async fn read_at(store: &RealStore, target: &NodeId) -> Node {
    hylla_enrich::handlers::context::read_node_at(
        store,
        &Scope::Artifact(artifact()),
        target,
        pin(),
    )
    .await
    .unwrap_or_else(|e| panic!("read {target}: {e}"))
}

async fn context(store: &RealStore, target: &NodeId) -> EnrichmentContext {
    enrichment_context(
        store,
        &shipped_policy().await,
        &Scope::Artifact(artifact()),
        target,
        pin(),
    )
    .await
    .unwrap_or_else(|e| panic!("enrichment context for {target}: {e}"))
}

/// The set the ready frontier gates `target` on: every containment child and
/// every dependency-verb target, read straight off the pinned edges.
async fn frontier_set(store: &RealStore, target: &NodeId) -> BTreeSet<NodeId> {
    let mut edges = store.edges(EdgeQuery {
        scope: Some(Scope::Artifact(artifact())),
        from: Some(target.clone()),
        snapshot: Some(pin()),
        ..Default::default()
    });
    let mut set = BTreeSet::new();
    while let Some(edge) = edges.next().await {
        let edge = edge.expect("edge");
        if edge.edge_family == EdgeFamily::Contains || edge.is_dependency_ordering() {
            set.insert(edge.to);
        }
    }
    set
}

fn submission(node_id: NodeId, summary: String) -> SummarySubmission {
    SummarySubmission {
        node_id,
        enrichment: Enrichment {
            algo_provenance: "human-curated".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 0,
            status: EnrichmentStatus::Enriched,
            summary,
        },
    }
}

/// Before the fix every container read `content: None`; the struct was worse
/// off still, since its only child is a graph-only field, so its agent got no
/// text at all.
#[tokio::test]
async fn a_container_is_grounded_on_its_own_pieces_in_order() {
    let (store, _repo) = ingested().await;

    let file = context(&store, &id("lib.rs")).await;
    assert_eq!(
        file.own_content.as_deref(),
        Some("//! Shapes and their areas.\nuse std::fmt;\n\n\n\n\n\n\n"),
        "the file's module doc and import reach its agent; its units reach it as summaries"
    );

    let impl_block = context(&store, &id("lib.rs/Square-2")).await;
    assert_eq!(
        impl_block.own_content.as_deref(),
        Some("impl Square {\n    \n\n    \n}"),
        "an impl's header is its own text; its methods' bodies are not"
    );

    let strukt = context(&store, &id("lib.rs/Square")).await;
    assert_eq!(
        strukt.own_content.as_deref(),
        Some("pub struct Square {\n    pub side: f64,\n}"),
        "a graph-only field has no summary, so its bytes are the struct's own"
    );

    let function = context(&store, &id("lib.rs/Square-2/area")).await;
    assert_eq!(
        function.own_content.as_deref(),
        Some("pub fn area(&self) -> f64 {\n        self.side * self.side\n    }")
    );
    assert_eq!(function.own_content, function.node.core.content);

    let artifact_node = context(&store, &NodeIdBuilder::new(&artifact()).build()).await;
    assert_eq!(
        artifact_node.own_content, None,
        "a directory-shaped node has no text"
    );

    for ctx in [&file, &impl_block, &strukt] {
        assert_eq!(
            ctx.node.core.content, None,
            "the stored row stays contentless; only the grounding is reassembled"
        );
    }
}

/// Drains the real frontier. Every node it hands out gets a context whose
/// child and dependency ids are exactly what the frontier waited on, and
/// every summarizable one of those arrives carrying its summary.
#[tokio::test]
async fn every_dispatched_context_carries_exactly_what_the_frontier_waited_on() {
    let (store, _repo) = ingested().await;
    let policy = shipped_policy().await;
    let scope = Scope::Artifact(artifact());
    let mut summaries: BTreeMap<NodeId, String> = BTreeMap::new();
    let mut checked_dependency = false;

    loop {
        let ready = enrichment_ready(&store, &policy, &scope, pin())
            .await
            .expect("ready frontier");
        if ready.units.is_empty() {
            break;
        }
        let mut batch = Vec::new();
        for unit in &ready.units {
            for target in &unit.node_ids {
                let ctx = context(&store, target).await;
                let delivered: BTreeSet<NodeId> = ctx
                    .children
                    .iter()
                    .chain(&ctx.dependencies)
                    .map(|c| c.id.clone())
                    .collect();
                assert_eq!(
                    delivered,
                    frontier_set(&store, target).await,
                    "{target}: context ids must equal the frontier's dependency set"
                );
                for dep in ctx.children.iter().chain(&ctx.dependencies) {
                    if dep.eligibility != Eligibility::Summarizable {
                        continue;
                    }
                    assert_eq!(
                        dep.enrichment.as_ref().map(|e| e.summary.as_str()),
                        summaries.get(&dep.id).map(String::as_str),
                        "{target}: the frontier waited on {}, so its summary must arrive",
                        dep.id
                    );
                    assert!(
                        dep.enrichment.is_some(),
                        "{target}: {} unsummarised",
                        dep.id
                    );
                }
                checked_dependency |= !ctx.dependencies.is_empty();
                let text = format!("summary of {target}");
                summaries.insert(target.clone(), text.clone());
                batch.push(submission(target.clone(), text));
            }
        }
        for outcome in submit_summaries(&store, &policy, &embedder(), &scope, batch).await {
            assert!(
                matches!(outcome, SubmitOutcome::Accepted { .. }),
                "{outcome:?}"
            );
        }
    }

    assert!(
        checked_dependency,
        "precondition: a context with a dependency was checked"
    );
    for must in [
        id("lib.rs"),
        id("lib.rs/Square"),
        id("lib.rs/Square-2"),
        id("lib.rs/total"),
        NodeIdBuilder::new(&artifact()).build(),
    ] {
        assert!(summaries.contains_key(&must), "{must} was never dispatched");
    }
}
