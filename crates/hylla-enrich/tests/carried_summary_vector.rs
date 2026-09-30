//! A summary carried across a re-ingest stays searchable by its summary: the
//! carried node holds an OPEN summary vector at HEAD, bound to its new
//! generation. A summary is always embedded (DL-320 item 3), so a carried text
//! with no live vector is a node nobody can find by what it means.
//!
//! Real ingest (`code_only_pipeline`), real enrichment submits, real on-disk
//! libsql; vector rows read back through a raw connection by enumeration, never
//! `count(*)`, which the external planner misreads on this table (DL-192).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::StreamExt;
use futures::stream::BoxStream;
use hylla_enrich::handlers::submit::EnrichmentSubmitStore;
use hylla_enrich::{
    DeclaredEligibilityPolicy, Eligibility, EligibilityPolicy, EnrichmentStore, SubmitOutcome,
    SummaryEmbeddingRuntime, SummarySubmission, submit_summaries,
};
use hylla_ingest::embedding::EmbeddingLowerError;
use hylla_ingest::pipeline::EmbeddingExecutionError;
use hylla_ingest::{CodeOnlyDocLoadError, IngestError, IngestReport};
use hylla_llm::FallbackPolicy;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Edge, EdgeQuery, Enrichment, EnrichmentStatus, Node,
    NodeId, NodeQuery, Scope, Snapshot,
};
use hylla_storage::{CasExpectation, Storage, StorageError};
use hylla_storage_libsql::LibsqlStorage;
use tempfile::TempDir;

const ARTIFACT: &str = "hylla-enrich/carried-summary-vector";

struct RealStore(LibsqlStorage);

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
            LibsqlStorage::apply_enrichment_submit(
                &self.0,
                changes,
                expectation,
                summary_embedding,
            )
            .await?,
        )
    }
}

/// Text-dependent on both routes, so a row can be matched to the text it
/// embeds rather than merely counted.
fn embedder() -> SummaryEmbeddingRuntime {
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

async fn shipped_policy() -> DeclaredEligibilityPolicy {
    let db = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("setup: open settings");
    db.seed_default_unit_rules()
        .await
        .expect("setup: seed shipped unit rules");
    DeclaredEligibilityPolicy::new(
        db.unit_rules_all().await.expect("setup: load declaration"),
        hylla_ingest::router::node_language,
    )
    .expect("setup: one declaration per language")
}

struct World {
    _dir: TempDir,
    repo: TempDir,
    db: Utf8PathBuf,
    storage: LibsqlStorage,
    artifact: ArtifactRef,
}

impl World {
    async fn new() -> Self {
        let dir = TempDir::new().expect("setup: tempdir");
        let db = Utf8PathBuf::from_path_buf(dir.path().join("corpus.db")).expect("setup: utf8 db");
        let storage = LibsqlStorage::open_local(db.as_std_path())
            .await
            .expect("setup: open on-disk corpus");
        storage
            .configure_embedding_dim(hylla_ingest::testing::dimension())
            .expect("setup: declare the vector width before schema");
        storage.ensure_schema().await.expect("setup: ensure schema");
        let repo = TempDir::new().expect("setup: repo tempdir");
        Self {
            _dir: dir,
            repo,
            db,
            storage,
            artifact: ArtifactRef::new(ARTIFACT, "main").expect("setup: artifact"),
        }
    }

    fn scope(&self) -> Scope {
        Scope::Artifact(self.artifact.clone())
    }

    fn write(&self, file: &str, body: &str) {
        std::fs::write(self.repo.path().join(file), body).expect("setup: write fixture file");
    }

    async fn ingest(&self, snapshot: i64) -> IngestReport {
        self.try_ingest(
            snapshot,
            Some(hylla_ingest::testing::text_embedding_runtime()),
        )
        .await
        .expect("the ingest succeeds")
    }

    async fn try_ingest(
        &self,
        snapshot: i64,
        runtime: Option<hylla_ingest::embedding::ContentEmbeddingRuntime>,
    ) -> Result<IngestReport, Box<IngestError<CodeOnlyDocLoadError>>> {
        let root = Utf8PathBuf::from_path_buf(self.repo.path().to_path_buf())
            .expect("setup: utf8 repo root");
        let shared: Arc<dyn Storage> = Arc::new(self.storage.clone());
        hylla_ingest::code_only_pipeline(shared, runtime)
            .with_language_servers(hylla_ingest::testing::serverless_languages())
            .with_embedding_units(hylla_ingest::testing::shipped_embedding_units())
            .ingest(
                &root,
                self.artifact.clone(),
                Snapshot::committed(snapshot).expect("setup: committed snapshot"),
            )
            .await
            .map_err(Box::new)
    }

    async fn head(&self) -> Vec<Node> {
        Storage::nodes(
            &self.storage,
            NodeQuery {
                scope: Some(self.scope()),
                ..NodeQuery::default()
            },
        )
        .map(|n| n.expect("read a HEAD node"))
        .collect()
        .await
    }

    async fn node_named(&self, name: &str) -> Node {
        let mut hits: Vec<Node> = self
            .head()
            .await
            .into_iter()
            .filter(|n| n.core.name.as_str() == name && n.core.kind.starts_with("code."))
            .collect();
        assert_eq!(
            hits.len(),
            1,
            "exactly one HEAD node named `{name}`: {hits:?}"
        );
        hits.remove(0)
    }

    async fn file_node(&self, file: &str) -> Node {
        let id = hylla_model::NodeIdBuilder::new(&self.artifact)
            .segment(file)
            .build();
        Storage::get_node(&self.storage, &self.scope(), &id)
            .await
            .expect("the file node is open at HEAD")
    }

    /// Enriches every summarizable node, children before parents, until no
    /// submit is accepted.
    async fn enrich_everything(&self) {
        self.enrich_everything_with(|id| format!("summary of {id}"))
            .await;
    }

    async fn enrich_everything_with(&self, text: impl Fn(&NodeId) -> String) {
        let policy = shipped_policy().await;
        let store = RealStore(self.storage.clone());
        loop {
            let pending: Vec<NodeId> = self
                .head()
                .await
                .into_iter()
                .filter(|n| n.enrichment.is_none())
                .filter(|n| policy.classify(&n.core) == Ok(Eligibility::Summarizable))
                .map(|n| n.core.id)
                .collect();
            let mut accepted = 0;
            for id in pending {
                let outcomes = submit_summaries(
                    &store,
                    &policy,
                    &embedder(),
                    &self.scope(),
                    vec![SummarySubmission {
                        node_id: id.clone(),
                        enrichment: Enrichment {
                            algo_provenance: "hylla-enrich-test".into(),
                            algo_version: "v1".into(),
                            review_due: false,
                            last_reviewed_at: None,
                            review_pass: 0,
                            status: EnrichmentStatus::Enriched,
                            summary: text(&id),
                        },
                    }],
                )
                .await;
                if matches!(outcomes.as_slice(), [SubmitOutcome::Accepted { .. }]) {
                    accepted += 1;
                }
            }
            if accepted == 0 {
                break;
            }
        }
    }

    /// `version_start` of every OPEN summary-facet row of `node`, enumerated.
    async fn open_summary_vectors(&self, node: &NodeId) -> Vec<i64> {
        let conn = libsql::Builder::new_local(self.db.as_str())
            .build()
            .await
            .expect("setup: open corpus file")
            .connect()
            .expect("setup: connect corpus");
        let mut rows = conn
            .query(
                "SELECT version_start FROM node_embeddings
                 WHERE node_id = ?1 AND facet = 'summary' AND version_end IS NULL",
                [node.as_str()],
            )
            .await
            .expect("setup: read summary vector rows");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("setup: summary row") {
            out.push(row.get::<i64>(0).expect("setup: version_start"));
        }
        out
    }

    /// Components of every OPEN summary-facet row of `node`, enumerated.
    async fn open_summary_components(&self, node: &NodeId) -> Vec<Vec<f32>> {
        let conn = libsql::Builder::new_local(self.db.as_str())
            .build()
            .await
            .expect("setup: open corpus file")
            .connect()
            .expect("setup: connect corpus");
        let mut rows = conn
            .query(
                "SELECT embedding FROM node_embeddings
                 WHERE node_id = ?1 AND facet = 'summary' AND version_end IS NULL",
                [node.as_str()],
            )
            .await
            .expect("setup: read summary vector blobs");
        let width = hylla_ingest::testing::DIMENSION as usize;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("setup: summary row") {
            let blob = row.get::<Vec<u8>>(0).expect("setup: embedding blob");
            assert_eq!(
                blob.len(),
                width * 4,
                "setup: an f32 blob of the declared width"
            );
            out.push(
                blob.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect(),
            );
        }
        out
    }
}

fn summary(node: &Node) -> Option<&str> {
    node.enrichment.as_ref().map(|e| e.summary.as_str())
}

#[tokio::test]
async fn a_carried_summary_keeps_an_open_summary_vector_and_a_dependant_resummarises() {
    let world = World::new().await;
    world.write("alpha.rs", "pub fn alpha() -> u32 {\n    1\n}\n");
    world.write("beta.rs", "pub fn beta() -> u32 {\n    2\n}\n");
    world.ingest(1).await;
    world.enrich_everything().await;

    let alpha = world.node_named("alpha").await;
    assert!(
        summary(&alpha).is_some(),
        "precondition: `alpha` was summarised"
    );
    assert_eq!(
        world.open_summary_vectors(&alpha.core.id).await,
        vec![alpha.version.version_start.value()],
        "precondition: `alpha` holds one open summary vector"
    );
    let alpha_summary = summary(&alpha)
        .expect("precondition: summarised")
        .to_owned();
    let summary_vector = hylla_ingest::testing::text_vector(&alpha_summary);
    assert_eq!(
        world.open_summary_components(&alpha.core.id).await,
        vec![summary_vector.clone()],
        "precondition: enrichment embedded the summary text itself"
    );
    let beta_file = world.file_node("beta.rs").await;
    assert!(
        summary(&beta_file).is_some(),
        "precondition: `beta.rs` was summarised"
    );

    world.write("beta.rs", "pub fn beta() -> u32 {\n    3\n}\n");
    let report = world.ingest(2).await;

    let carried = world.node_named("alpha").await;
    assert_eq!(
        summary(&carried),
        summary(&alpha),
        "`alpha` depends on nothing that changed, so it keeps its summary"
    );
    assert_ne!(
        carried.version.version_start, alpha.version.version_start,
        "precondition: the re-ingest opened a new generation of `alpha`"
    );
    assert_eq!(
        world.open_summary_vectors(&carried.core.id).await,
        vec![carried.version.version_start.value()],
        "the carried summary must keep exactly one open summary vector, on its live generation"
    );
    assert_eq!(
        world.open_summary_components(&carried.core.id).await,
        vec![summary_vector],
        "the carried vector is the embedding of the carried summary, identical to the one \
         enrichment wrote"
    );
    let carried_count = u64::try_from(
        world
            .head()
            .await
            .iter()
            .filter(|n| n.enrichment.is_some())
            .count(),
    )
    .expect("count fits u64");
    assert!(carried_count > 0, "precondition: summaries were carried");
    assert_eq!(
        report.carried_summary_vectors, carried_count,
        "the report counts one vector per carried summary"
    );

    let beta = world.node_named("beta").await;
    assert_eq!(summary(&beta), None, "`beta`'s own bytes changed");
    assert!(
        world.open_summary_vectors(&beta.core.id).await.is_empty(),
        "a dropped summary leaves no open summary vector"
    );
    let beta_file = world.file_node("beta.rs").await;
    assert_eq!(
        summary(&beta_file),
        None,
        "`beta.rs` contains the changed `beta`, so it re-summarises"
    );
    assert!(
        world
            .open_summary_vectors(&beta_file.core.id)
            .await
            .is_empty(),
        "the dependant's old summary vector does not outlive its summary"
    );
}

/// A carried summary the declared model can no longer take refuses the ingest
/// before any provider call, so the content batch it would discard is never
/// paid for, and the event names the policy the user declared.
#[tokio::test]
async fn an_over_cap_carried_summary_refuses_before_any_content_is_embedded() {
    let world = World::new().await;
    world.write("alpha.rs", "pub fn alpha() -> u32 {\n    1\n}\n");
    world.ingest(1).await;
    world.enrich_everything_with(|_| "word ".repeat(200)).await;
    let alpha = world.node_named("alpha").await;
    assert!(summary(&alpha).is_some(), "precondition: summarised");

    let (runtime, calls) =
        hylla_ingest::testing::counting_text_embedding_runtime(64, FallbackPolicy::Split);
    let error = world
        .try_ingest(2, Some(runtime))
        .await
        .expect_err("a summary over the declared cap is never published vectorless");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "no provider call is spent on a batch the refusal discards: {error:?}"
    );
    let IngestError::EmbeddingAfterReconcile { source, .. } = error.as_ref() else {
        panic!("expected an embedding-stage refusal: {error:?}");
    };
    let EmbeddingExecutionError::Preflight(stage) = source else {
        panic!("expected the provider-free preflight to refuse: {error:?}");
    };
    let EmbeddingLowerError::CarriedSummaryOverCap { events } = stage.as_ref() else {
        panic!("expected a carried-summary capacity refusal: {error:?}");
    };
    assert!(
        events
            .iter()
            .any(|e| e.node == alpha.core.id.to_string() && e.policy == "split"),
        "the event names the node and the DECLARED policy: {events:?}"
    );
}

/// A tree with no embeddable content still carries summaries, and each owes a
/// vector: without a declaration the re-ingest refuses rather than publish a
/// summary nothing can find.
#[tokio::test]
async fn carried_summaries_without_an_embedding_declaration_refuse_the_ingest() {
    const TREE: (&str, &str) = ("lib.rs", "");
    let control = World::new().await;
    control.write(TREE.0, TREE.1);
    control
        .try_ingest(1, None)
        .await
        .expect("precondition: the tree alone owes no vector, so no declaration is needed");

    let world = World::new().await;
    world.write(TREE.0, TREE.1);
    world.ingest(1).await;
    world.enrich_everything().await;
    let summarised = world
        .head()
        .await
        .into_iter()
        .filter(|n| summary(n).is_some())
        .count();
    assert!(summarised > 0, "precondition: something was summarised");

    let error = world
        .try_ingest(2, None)
        .await
        .expect_err("a carried summary with no declaration is never published vectorless");
    assert!(
        matches!(
            *error,
            IngestError::MissingEmbeddingDeclaration { eligible_nodes } if eligible_nodes == summarised
        ),
        "{error:?}"
    );
}
