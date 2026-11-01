//! Fast integration tier (in-process SQLite, real bage parse, real fixture
//! repo, no Docker) — the load-bearing regression this unit exists to add:
//! `hylla-enrich`'s containment gate exercised over a graph that came out of
//! REAL ingest (`hylla-ingest` + `hylla-blob-fs`), not hand-built
//! `contains`-kind edges. Every other test in this crate constructs its own
//! nodes/edges directly (a legitimate unit-test shortcut for the gate logic
//! itself), which is exactly why this fixed a real bug earlier in this unit's
//! history: a hand-built fixture can silently encode the wrong edge-kind
//! string and every test still passes. Ingesting an actual small repo and
//! asking `containment_children` about a REAL parent node is the only way to
//! prove the gate lines up with what `hylla-ingest`'s code builder actually
//! writes at ingest time.

use std::num::NonZeroU32;
use std::sync::Arc;

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::stream::BoxStream;
use hylla_enrich::handlers::context::containment_children;
use hylla_enrich::{
    DeclaredEligibilityPolicy, Eligibility, EligibilityPolicy, EnrichmentStore, IneligibleReason,
    SummarySubmission, submit_summaries,
};
use hylla_ingest::builder::code::CodeBuilder;
use hylla_ingest::builder::registry::NodeLookup;
use hylla_ingest::parser::FileParser;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Enrichment,
    EnrichmentStatus, Node, NodeId, NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use hylla_storage::{Storage, StorageError};
use hylla_storage_sqlite::SqliteStorage;
use pretty_assertions::assert_eq;
use tempfile::TempDir;

/// A thin `Arc<SqliteStorage>` wrapper implementing `hylla_storage::Storage`
/// by fully-qualified delegation to `SqliteStorage`'s own trait impl.
///
/// This single shared handle plays THREE roles below: the `NodeLookup`
/// `CodeBuilder` reads its slot registry through, the `Storage` the real
/// build output is `apply()`-ed to, and (via [`RealStore`]) the
/// `EnrichmentStore` `hylla-enrich`'s own handlers run against — the same
/// underlying database throughout, so `containment_children`/
/// `submit_summaries` see exactly what the real build wrote.
#[derive(Clone)]
struct SharedSqlite(Arc<SqliteStorage>);

#[async_trait]
impl Storage for SharedSqlite {
    async fn ensure_schema(&self) -> Result<(), hylla_storage::StorageError> {
        <SqliteStorage as Storage>::ensure_schema(&self.0).await
    }

    async fn upsert_artifact(
        &self,
        r: &ArtifactRef,
        m: &hylla_storage::ArtifactMeta,
    ) -> Result<(), hylla_storage::StorageError> {
        <SqliteStorage as Storage>::upsert_artifact(&self.0, r, m).await
    }

    async fn get_artifact(
        &self,
        r: &ArtifactRef,
    ) -> Result<hylla_storage::ArtifactMeta, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::get_artifact(&self.0, r).await
    }

    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), hylla_storage::StorageError> {
        <SqliteStorage as Storage>::delete_artifact(&self.0, r).await
    }

    async fn list_artifacts(
        &self,
    ) -> Result<Vec<(ArtifactRef, hylla_storage::ArtifactMeta)>, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::list_artifacts(&self.0).await
    }

    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &hylla_storage::SnapshotVersion,
    ) -> Result<(), hylla_storage::StorageError> {
        <SqliteStorage as Storage>::record_snapshot_version(&self.0, r, mapping).await
    }

    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<hylla_storage::SnapshotVersion>, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::snapshot_versions(&self.0, r).await
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::apply(&self.0, cs).await
    }

    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: hylla_storage::CasExpectation,
    ) -> Result<ApplyReport, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::apply_cas(&self.0, cs, expect).await
    }

    async fn apply_enrichment_submit(
        &self,
        changes: ChangeSet,
        expect: hylla_storage::CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::apply_enrichment_submit(
            &self.0,
            changes,
            expect,
            summary_embedding,
        )
        .await
    }

    async fn summary_replacement_due(
        &self,
        scope: &Scope,
        id: &NodeId,
        version: hylla_model::Snapshot,
        at: hylla_model::Snapshot,
    ) -> Result<bool, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::summary_replacement_due(&self.0, scope, id, version, at).await
    }

    async fn get_node(
        &self,
        scope: &Scope,
        id: &NodeId,
    ) -> Result<Node, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::get_node(&self.0, scope, id).await
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, hylla_storage::StorageError>> {
        <SqliteStorage as Storage>::nodes(&self.0, q)
    }

    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::nodes_page(&self.0, q, limit, after).await
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, hylla_storage::StorageError>> {
        <SqliteStorage as Storage>::edges(&self.0, q)
    }

    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::edges_page(&self.0, q, limit, after).await
    }

    async fn dep_drift(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<DriftFinding>, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::dep_drift(&self.0, r).await
    }

    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::search(&self.0, q).await
    }

    async fn graph_head(
        &self,
        scope: Option<Scope>,
    ) -> Result<hylla_storage::GraphHead, hylla_storage::StorageError> {
        <SqliteStorage as Storage>::graph_head(&self.0, scope).await
    }

    fn vector(&self) -> Option<&dyn hylla_storage::VectorIndex> {
        <SqliteStorage as Storage>::vector(&self.0)
    }
}

/// Adapts [`SharedSqlite`] to `hylla_ingest`'s narrow slot-registry read port
/// — the same "missing node is `None`, not an error" bridge
/// `hylla_ingest::pipeline`'s private `StorageNodeLookup` provides
/// production callers; this crate builds its own copy here (that type isn't
/// exported) purely to drive `CodeBuilder` directly against a real store
/// without needing `hylla_ingest::IngestPipeline`'s doc-loader generic (which
/// would require `hylla-doc` as a dev-dependency this crate does not carry).
#[async_trait]
impl NodeLookup for SharedSqlite {
    type Error = StorageError;

    async fn lookup(&self, scope: &Scope, id: &NodeId) -> Result<Option<Node>, StorageError> {
        match self.get_node(scope, id).await {
            Ok(node) => Ok(Some(node)),
            Err(StorageError::NodeNotFound { .. }) => Ok(None),
            Err(other) => Err(other),
        }
    }
}

/// Adapts [`SharedSqlite`] to `hylla_enrich::EnrichmentStore` — the narrow
/// port `hylla-enrich`'s handlers depend on, mirroring the identical wrapper
/// `hylla-mcp::tools::enrich::StorageAdapter` uses over its own
/// `&dyn Storage`.
struct RealStore(SharedSqlite);

#[async_trait]
impl hylla_enrich::EnrichmentStore for RealStore {
    type Error = hylla_storage::StorageError;

    async fn summary_replacement_due(
        &self,
        scope: &Scope,
        id: &NodeId,
        version: hylla_model::Snapshot,
        at: hylla_model::Snapshot,
    ) -> Result<bool, Self::Error> {
        self.0.summary_replacement_due(scope, id, version, at).await
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, Self::Error> {
        self.0.get_node(scope, id).await
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, Self::Error>> {
        self.0.nodes(q)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, Self::Error>> {
        self.0.edges(q)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, Self::Error> {
        self.0.apply(cs).await
    }
}

/// Gives the real-ingest regression the same atomic submit authority that
/// production storage adapters expose: the handler's exact `ChangeSet` and
/// `CasExpectation` pass through unchanged to the shared real SQLite store.
#[async_trait]
impl hylla_enrich::handlers::submit::EnrichmentSubmitStore for RealStore {
    async fn apply_enrichment_cas(
        &self,
        changes: ChangeSet,
        expectation: hylla_storage::CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, Self::Error> {
        Ok(self
            .0
            .apply_enrichment_submit(changes, expectation, summary_embedding)
            .await?)
    }
}

/// The declared summary route: the shared test content declaration, so one
/// model identity and one width govern both facets.
fn embedder() -> hylla_enrich::SummaryEmbeddingRuntime {
    let content = hylla_ingest::testing::content_embedding_runtime();
    hylla_enrich::SummaryEmbeddingRuntime::new(
        content.bounded(),
        content.guard().clone(),
        *content.token_counter(),
        content.model(),
        content.dimension(),
    )
    .expect("setup: the shared test declaration is self-consistent")
}

/// A small, real Rust fixture repo: one file, two top-level functions — real
/// bage parsing produces a `file.Source` parent containing two `code.Function`
/// children linked by real `contains` edges, not hand-built ones.
fn fixture_repo() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    std::fs::write(
        dir.path().join("lib.rs"),
        "fn foo() -> i32 {\n    1\n}\n\nfn bar() -> i32 {\n    2\n}\n",
    )
    .expect("write lib.rs");
    dir
}

fn utf8_root(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("temp dir path is valid UTF-8")
}

/// The shipped unit-rule declaration, routed by ingest's own language rule.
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

/// A real Rust fixture repo whose one function opens a file and drops a value —
/// the canonical bage tier-2 emission case: `File::open(..)` mints a
/// `code.ResourceAcquisition` site, `drop(..)` a `code.ResourceRelease` site
/// (see `hylla_ingest`'s `builder_code` S2b acceptance for the identical
/// source). Byte-identical to that upstream fixture so an emitter drift breaks
/// both suites in lockstep.
fn tier2_fixture_repo() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    std::fs::write(
        dir.path().join("work.rs"),
        "use std::fs::File;\nfn work() {\n    File::open(\"x\").ok();\n    drop(0);\n}\n",
    )
    .expect("write work.rs");
    dir
}

/// Analysis sites real ingest mints (`code.<PascalFamily>`) meet the shipped
/// declaration's snake_case `graph_only` rows: never summarized, yet satisfying
/// their parent so a function holding only sites needs zero child summaries.
#[tokio::test]
async fn real_ingested_tier2_substrate_nodes_classify_graph_only() {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    Storage::ensure_schema(&storage)
        .await
        .expect("ensure_schema");
    let shared = SharedSqlite(Arc::new(storage));

    let repo = tier2_fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/hylla-io/enrich-tier2-fixture", "main")
        .expect("well-formed artifact ref");

    // Real bage parse + real code builder — the same path `Route::Bage`
    // dispatches a `.rs` file through; drives `parsed.sites` -> tier-2
    // `code.<Family>` node emission (see `builder::code` tier-2 block).
    let parser = FileParser::new();
    let file_path = root.join("work.rs");
    let parsed = parser
        .parse_file(&file_path)
        .expect("real bage parse of the tier-2 fixture");
    let build = CodeBuilder::new(
        &shared,
        &hylla_settings::shipped_unit_rules()
            .unwrap()
            .into_iter()
            .find(|r| r.language() == "rust")
            .unwrap(),
    )
    .build_file(&artifact, Snapshot::new(1), &parsed)
    .await
    .expect("real CodeBuilder::build_file over the parsed fixture");

    let policy = shipped_policy().await;

    let mut families_seen: Vec<&str> = Vec::new();
    for node in &build.nodes {
        let kind = node.core.kind.as_str();
        let subtype = kind.rsplit('.').next().unwrap_or(kind);
        if !["ResourceAcquisition", "ResourceRelease"].contains(&subtype) {
            continue;
        }
        let e = policy.classify(&node.core).expect("declared site kind");
        assert_eq!(
            e,
            Eligibility::Ineligible(IneligibleReason::GraphOnly),
            "real-ingested site {kind:?} must classify Ineligible(GraphOnly), got {e:?}"
        );
        // Load-bearing: substrate satisfies containment (zero summaries) so a
        // parent of only-substrate children never deadlocks the cascade.
        assert!(
            e.satisfies_containment(),
            "{kind:?} substrate must satisfy containment"
        );
        families_seen.push(subtype);
    }

    // The fixture is chosen so ingest MUST emit both families — proves the
    // loop above actually ran over real substrate nodes, not vacuously.
    assert!(
        families_seen.contains(&"ResourceAcquisition"),
        "File::open must yield a real code.ResourceAcquisition node; saw {families_seen:?}"
    );
    assert!(
        families_seen.contains(&"ResourceRelease"),
        "drop(..) must yield a real code.ResourceRelease node; saw {families_seen:?}"
    );

    // Over-broad-denylist guard: the real tier-1 `work` function decl the same
    // ingest emitted stays Summarizable — the substrate carve-out must not
    // reclassify actual summary targets.
    let func = build
        .nodes
        .iter()
        .find(|n| n.core.name.as_str() == "work" && n.core.kind.as_str().starts_with("code."))
        .expect("real tier-1 code decl for fn work");
    assert_eq!(
        policy.classify(&func.core),
        Ok(Eligibility::Summarizable),
        "the real tier-1 fn decl must stay Summarizable alongside its tier-2 substrate children"
    );
}

#[tokio::test]
async fn containment_children_recalls_real_ingested_children_and_gate_rejects_before_they_are_summarized()
 {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage
        .configure_embedding_dim(hylla_ingest::testing::dimension())
        .expect("declare the vector width before schema");
    Storage::ensure_schema(&storage)
        .await
        .expect("ensure_schema");
    let shared = SharedSqlite(Arc::new(storage));

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/hylla-io/enrich-real-ingest-fixture", "main")
        .expect("well-formed artifact ref");
    let scope = Scope::Artifact(artifact.clone());

    // Real bage parsing (`FileParser::parse_file`) + the real code builder
    // (`CodeBuilder::build_file`), applied through the real storage
    // `apply()` write primitive — the same `Route::Bage` path
    // `hylla_ingest::runner::run_file` dispatches a `.rs` file through, just
    // driven directly rather than via `IngestPipeline` (see
    // [`SharedSqlite`]'s `NodeLookup` impl doc for why).
    let parser = FileParser::new();
    let file_path = root.join("lib.rs");
    let parsed = parser
        .parse_file(&file_path)
        .expect("real bage parse of the fixture file");
    let build = CodeBuilder::new(
        &shared,
        &hylla_settings::shipped_unit_rules()
            .unwrap()
            .into_iter()
            .find(|r| r.language() == "rust")
            .unwrap(),
    )
    .build_file(
        &artifact,
        Snapshot::committed(1).expect("committed fixture snapshot"),
        &parsed,
    )
    .await
    .expect("real CodeBuilder::build_file over the parsed fixture");
    assert!(
        !build.nodes.is_empty() && !build.edges.is_empty(),
        "expected real non-zero node/edge output from the code builder, got {build:?}"
    );

    let cs = ChangeSet {
        scope: scope.clone(),
        evict_file_paths: Vec::new(),
        nodes: build.nodes,
        edges: build.edges,
    };
    shared.apply(cs).await.expect("apply the real build output");
    shared
        .upsert_artifact(
            &artifact,
            &hylla_storage::ArtifactMeta {
                display_name: "real ingest fixture".into(),
                latest_version: Snapshot::committed(1).expect("committed fixture head"),
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect("publish the real build artifact head");

    // `shared` is the SAME store the real build output above just landed
    // in — driving the enrichment handlers over this store means every
    // node/edge `containment_children`/`submit_summaries` sees below is
    // exactly what real ingest wrote, never a hand-built stand-in.
    let store = RealStore(shared);

    // The real `file.Source` parent id `CodeBuilder::build_file` mints —
    // `NodeIdBuilder::new(artifact).segment(parsed.file_path)`, the same
    // convention every builder in this workspace uses (see
    // `hylla_ingest::builder::code::file_node`).
    let parent_id = hylla_model::NodeIdBuilder::new(&artifact)
        .segment(parsed.file_path.as_str())
        .build();

    let children = containment_children(&store, &scope, &parent_id)
        .await
        .expect("containment_children over a real-ingested parent");
    assert!(
        !children.is_empty(),
        "a real file.Source parent must have real containment children from real bage parsing, \
         got none — this is exactly the regression a hand-built fixture cannot catch"
    );

    // Builds a `SummarySubmission` for `node_id`: `status`/`review_due`/
    // `review_pass` are placeholders `submit_summaries` overwrites itself
    // once (if) the gate accepts this item (see `handlers::submit`'s module
    // doc for why the handler, not the caller, owns those three fields).
    fn submission(node_id: NodeId, summary: &str) -> SummarySubmission {
        SummarySubmission {
            node_id,
            enrichment: Enrichment {
                algo_provenance: "human-curated".into(),
                algo_version: "v1".into(),
                review_due: false,
                last_reviewed_at: None,
                review_pass: 0,
                status: EnrichmentStatus::Enriched,
                summary: summary.to_string(),
            },
        }
    }

    // The root-first rejection: submitting a summary for `lib.rs` before any
    // of its real children are summarized must be rejected by the
    // containment-completeness gate, typed, not silently accepted.
    let policy = shipped_policy().await;
    let outcomes = submit_summaries(
        &store,
        &policy,
        &embedder(),
        &scope,
        vec![submission(
            parent_id.clone(),
            "lib.rs defines two arithmetic helper functions.",
        )],
    )
    .await;

    assert_eq!(outcomes.len(), 1);
    assert!(
        matches!(outcomes[0], hylla_enrich::SubmitOutcome::Rejected { .. }),
        "submitting the parent before its real children are summarized must be rejected: {:?}",
        outcomes[0]
    );

    // Submit every real child followed immediately by its parent in ONE ordered
    // batch. `submit_summaries` applies items sequentially, so this proves the
    // real storage CAS sees each preceding child enrichment before grounding
    // the parent against the real emitted `contains` frontier — without
    // constructing replacement edges in the test.
    // Graph-only children (interstitial pieces) are refused a summary and
    // count as satisfied; only summarizable children are submitted.
    let mut child_ids = Vec::new();
    for id in &children {
        let node = store.get_node(&scope, id).await.expect("read child");
        if policy.classify(&node.core).expect("child classifies") == Eligibility::Summarizable {
            child_ids.push(id.clone());
        }
    }
    assert!(
        child_ids.len() < children.len(),
        "precondition: the parent holds graph-only pieces beside its units"
    );
    let mut ordered_submissions: Vec<_> = child_ids
        .iter()
        .map(|child_id| {
            submission(
                child_id.clone(),
                &format!("{child_id} does one arithmetic thing."),
            )
        })
        .collect();
    ordered_submissions.push(submission(
        parent_id.clone(),
        "lib.rs defines two arithmetic helper functions.",
    ));
    let ordered_outcomes =
        submit_summaries(&store, &policy, &embedder(), &scope, ordered_submissions).await;

    assert_eq!(ordered_outcomes.len(), child_ids.len() + 1);
    for (outcome, child_id) in ordered_outcomes.iter().zip(&child_ids) {
        match outcome {
            hylla_enrich::SubmitOutcome::Accepted { node_id } => assert_eq!(node_id, child_id),
            hylla_enrich::SubmitOutcome::Rejected { .. } => {
                panic!("every real child must be accepted before its parent: {ordered_outcomes:?}")
            }
        }
    }
    match ordered_outcomes.last().expect("parent outcome") {
        hylla_enrich::SubmitOutcome::Accepted { node_id } => assert_eq!(node_id, &parent_id),
        hylla_enrich::SubmitOutcome::Rejected { .. } => panic!(
            "the parent must be accepted immediately after every real child in one ordered batch: {ordered_outcomes:?}"
        ),
    }

    let persisted_parent = store
        .get_node(&scope, &parent_id)
        .await
        .expect("read persisted enriched parent");
    assert_eq!(
        persisted_parent
            .enrichment
            .as_ref()
            .map(|e| e.summary.as_str()),
        Some("lib.rs defines two arithmetic helper functions."),
        "the accepted parent summary must persist through real atomic CAS"
    );
}
