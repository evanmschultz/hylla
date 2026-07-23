//! Fast (no-Docker, in-process libsql) integration tier for
//! `hylla-concept`'s storage-backed handlers (`hylla_submit_concepts`,
//! `link_corpus`).
//!
//! `hylla-storage-libsql` has not yet grown its `impl
//! hylla_storage::Storage for LibsqlStorage` block (deferred to its own
//! `search`/`vector` unit — see that crate's `lib.rs` module doc). Until
//! that lands, [`LibsqlAdapter`] below is the real bridge this test file
//! needs: every method it implements delegates verbatim to `LibsqlStorage`'s
//! own already-real, already-unit-tested inherent methods (real libsql, no
//! invented behavior). The handful of capabilities no adapter anywhere in
//! the workspace has built yet (`search`, `vector`, `dep_drift`) are left
//! `unimplemented!()` rather than faked — `hylla-concept`'s handlers never
//! call them, so this is honest incompleteness, not a behavioral mock of
//! `Storage`.

use std::num::NonZeroU32;

use async_trait::async_trait;
use futures::stream::BoxStream;
use hylla_concept::Concept;
use hylla_concept::analogy::EmbedGuard;
use hylla_concept::handlers::{SubmitConceptRequest, link_corpus, submit_concepts};
use hylla_config::ThresholdTable;
use hylla_llm::{
    AnalogyJudge, CL100K_BASE, ConceptCard, Embedder, GuardConfig, LlmError, TokenCounter, Verdict,
};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Cursor, DriftFinding, Edge, EdgeFamily, EdgeQuery,
    Node, NodeCore, NodeId, NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
    SnapshotWindow,
};
use hylla_storage::{ArtifactMeta, Storage, StorageError, VectorIndex};
use hylla_storage_libsql::LibsqlStorage;
use pretty_assertions::assert_eq;
use smol_str::SmolStr;

/// See module doc: a real, delegating bridge from `LibsqlStorage`'s inherent
/// methods to the `hylla_storage::Storage` port trait.
struct LibsqlAdapter(LibsqlStorage);

#[async_trait]
impl Storage for LibsqlAdapter {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.0.ensure_schema().await.map_err(Into::into)
    }

    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
        self.0.upsert_artifact(r, m).await.map_err(Into::into)
    }

    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        self.0.get_artifact(r).await.map_err(Into::into)
    }

    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        self.0.delete_artifact(r).await.map_err(Into::into)
    }

    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        self.0.list_artifacts().await.map_err(Into::into)
    }

    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &hylla_storage::SnapshotVersion,
    ) -> Result<(), StorageError> {
        self.0
            .record_snapshot_version(r, mapping)
            .await
            .map_err(Into::into)
    }

    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<hylla_storage::SnapshotVersion>, StorageError> {
        self.0.snapshot_versions(r).await.map_err(Into::into)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<hylla_model::ApplyReport, StorageError> {
        self.0.apply(cs).await.map_err(Into::into)
    }

    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: hylla_storage::CasExpectation,
    ) -> Result<hylla_model::ApplyReport, StorageError> {
        self.0.apply_cas(cs, expect).await.map_err(Into::into)
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.0.get_node(scope, id).await.map_err(Into::into)
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        use futures::StreamExt;
        Box::pin(self.0.nodes(q).map(|r| r.map_err(Into::into)))
    }

    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        self.0.nodes_page(q, limit, after).await.map_err(Into::into)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        use futures::StreamExt;
        Box::pin(self.0.edges(q).map(|r| r.map_err(Into::into)))
    }

    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        self.0.edges_page(q, limit, after).await.map_err(Into::into)
    }

    async fn dep_drift(&self, _r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        unimplemented!("dep_drift is not exercised by hylla-concept's handler tests")
    }

    async fn search(&self, _q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        unimplemented!("search is not exercised by hylla-concept's handler tests")
    }

    async fn graph_head(
        &self,
        scope: Option<Scope>,
    ) -> Result<hylla_storage::GraphHead, StorageError> {
        // Real delegation to the inherent libsql aggregate; error mapped into
        // the trait's `StorageError` like every other read here.
        self.0.graph_head(scope).await.map_err(Into::into)
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        // Truthful: this bridge backs no vector index (no unit has built
        // LibsqlStorage's FTS5/vector capability yet).
        None
    }
}

async fn store() -> LibsqlAdapter {
    let s = LibsqlStorage::open_in_memory()
        .await
        .expect("open in-memory");
    s.ensure_schema().await.expect("ensure_schema");
    LibsqlAdapter(s)
}

fn artifact(id: &str) -> ArtifactRef {
    ArtifactRef::new(id, "main").unwrap()
}

fn node_id_in(artifact: &ArtifactRef, segment: &str) -> NodeId {
    hylla_model::NodeIdBuilder::new(artifact)
        .segment(segment)
        .build()
}

fn request(name: &str, summary: &str, domain: &str, node_ids: Vec<NodeId>) -> SubmitConceptRequest {
    SubmitConceptRequest {
        name: SmolStr::from(name),
        summary: SmolStr::from(summary),
        domain: SmolStr::from(domain),
        node_ids,
    }
}

/// The acceptance test this unit exists for: two DIFFERENT artifacts submit
/// the same concept slug (different casing even) — storage must converge on
/// ONE physical corpus-scope node (SPEC §1.1.18), and the second submission
/// must be reported as a converge (`created == false`), never a duplicate
/// mint.
#[tokio::test]
async fn submit_from_two_artifacts_converges_on_one_corpus_node() {
    let store = store().await;
    let artifact_a = artifact("github.com/me/a");
    let artifact_b = artifact("github.com/me/b");
    let a_node = node_id_in(&artifact_a, "search.rs");
    let b_node = node_id_in(&artifact_b, "bisect.rs");

    let first = submit_concepts(
        &store,
        &artifact_a,
        Snapshot::new(1),
        vec![request(
            "Binary Search",
            "A search algorithm over sorted collections.",
            "rust-source",
            vec![a_node.clone()],
        )],
    )
    .await
    .expect("first submission");
    assert_eq!(first.len(), 1);
    assert!(first[0].created, "first submission mints a new node");

    let second = submit_concepts(
        &store,
        &artifact_b,
        Snapshot::new(1),
        vec![request(
            "binary search",
            "A different but equivalent grounding.",
            "paper-pdf",
            vec![b_node.clone()],
        )],
    )
    .await
    .expect("second submission");
    assert_eq!(second.len(), 1);
    assert!(
        !second[0].created,
        "second submission from a different artifact must converge, not duplicate"
    );
    assert_eq!(second[0].slug, first[0].slug);

    // Exactly ONE physical concept node exists at corpus scope.
    let concept_nodes: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("concept.Concept")],
        ..Default::default()
    }))
    .await;
    assert_eq!(concept_nodes.len(), 1, "exactly one physical concept node");

    // BC1 (DL-18/DL-25): the concept node lands at a COMMITTED-band
    // `version_start` (`% SCALE == 0`, `is_working() == false`), never a raw
    // band-0 working-looking value a GDD/reconcile residue sweep could destroy.
    let concept_vstart = concept_nodes[0]
        .as_ref()
        .expect("stream item")
        .version
        .version_start;
    assert_eq!(
        concept_vstart.seq(),
        0,
        "concept node version_start must be committed-band"
    );
    assert!(
        !concept_vstart.is_working(),
        "concept node version_start must not look like GDD working residue"
    );

    // Both artifacts' expresses edges point at that same node.
    let concept_id = concept_nodes[0]
        .as_ref()
        .expect("stream item")
        .core
        .id
        .clone();
    let edges_to_concept: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.edges(EdgeQuery {
        to: Some(concept_id),
        kinds: vec![SmolStr::from("expresses")],
        ..Default::default()
    }))
    .await;
    assert_eq!(
        edges_to_concept.len(),
        2,
        "both artifacts' nodes express it"
    );
}

/// Re-submitting the identical concept from the SAME artifact must be
/// idempotent: no error, still exactly one physical node, and the
/// `expresses` edge is not duplicated (same identity-triple upsert).
#[tokio::test]
async fn resubmitting_the_same_concept_is_idempotent() {
    let store = store().await;
    let artifact = artifact("github.com/me/repo");
    let node = node_id_in(&artifact, "search.rs");
    let req = || {
        request(
            "Binary Search",
            "A search algorithm over sorted collections.",
            "rust-source",
            vec![node.clone()],
        )
    };

    submit_concepts(&store, &artifact, Snapshot::new(1), vec![req()])
        .await
        .expect("first submit");
    let second = submit_concepts(&store, &artifact, Snapshot::new(1), vec![req()])
        .await
        .expect("re-submit must not error");
    assert!(!second[0].created, "re-submit converges, never re-mints");

    let concept_nodes: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("concept.Concept")],
        ..Default::default()
    }))
    .await;
    assert_eq!(
        concept_nodes.len(),
        1,
        "re-submit must not create a duplicate node"
    );

    let edges_to_concept: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.edges(EdgeQuery {
        kinds: vec![SmolStr::from("expresses")],
        ..Default::default()
    }))
    .await;
    assert_eq!(
        edges_to_concept.len(),
        1,
        "re-submitting the same (from,to,kind) edge at the same version is an in-place upsert"
    );
}

/// E6/DL-89 durable summary home: a submitted concept persists its grounded
/// summary into the concept node's `NodeCore.content`, and a re-read returns
/// that REAL prose (never `SmolStr::default()`). A second, cross-artifact
/// submission of the same slug with a DIFFERENT summary converges and PRESERVES
/// the first (canonical) summary — first-summary-wins, one node per slug.
#[tokio::test]
async fn submitted_concept_persists_its_summary_and_preserves_it_on_converge() {
    let store = store().await;
    let artifact_a = artifact("github.com/me/a");
    let artifact_b = artifact("github.com/me/b");
    let a_node = node_id_in(&artifact_a, "search.rs");
    let b_node = node_id_in(&artifact_b, "bisect.rs");
    const FIRST_SUMMARY: &str = "A search algorithm over sorted collections in O(log n).";

    submit_concepts(
        &store,
        &artifact_a,
        Snapshot::new(1),
        vec![request(
            "Binary Search",
            FIRST_SUMMARY,
            "rust-source",
            vec![a_node],
        )],
    )
    .await
    .expect("first submission");

    // The concept node carries the real summary in `content`.
    let concept_nodes: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("concept.Concept")],
        ..Default::default()
    }))
    .await;
    assert_eq!(concept_nodes.len(), 1);
    assert_eq!(
        concept_nodes[0].as_ref().unwrap().core.content.as_deref(),
        Some(FIRST_SUMMARY),
        "the submitted summary is the concept node's durable content"
    );

    // Cross-artifact converge with a DIFFERENT summary preserves the first.
    let second = submit_concepts(
        &store,
        &artifact_b,
        Snapshot::new(1),
        vec![request(
            "binary search",
            "A different, later grounding that must NOT clobber the canonical one.",
            "paper-pdf",
            vec![b_node],
        )],
    )
    .await
    .expect("second submission");
    assert!(!second[0].created);

    let after: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("concept.Concept")],
        ..Default::default()
    }))
    .await;
    assert_eq!(after.len(), 1, "still exactly one physical concept node");
    assert_eq!(
        after[0].as_ref().unwrap().core.content.as_deref(),
        Some(FIRST_SUMMARY),
        "a converging submission must not clobber the canonical summary"
    );
}

/// E6 fix-round MAJOR regression: a legacy pre-E6 concept row (durable home
/// `content: None`, reconstructs to an EMPTY summary in `lookup_existing`) must
/// be HEALED — never permanently frozen empty — when the slug is re-submitted
/// with a real grounded summary. Without the `!stored.is_empty()` MISS-filter,
/// the empty stored summary wins forever and every re-submit re-writes
/// `content: Some("")`. Guards acceptance (1) re-read-never-default for any
/// pre-E6 corpus (dogfood dbs).
#[tokio::test]
async fn legacy_empty_content_concept_is_healed_on_resubmit() {
    let store = store().await;
    let artifact_a = artifact("github.com/me/a");
    let a_node = node_id_in(&artifact_a, "search.rs");

    // First submit mints the node; read back its id + committed-band version.
    submit_concepts(
        &store,
        &artifact_a,
        Snapshot::new(1),
        vec![request(
            "Binary Search",
            "placeholder",
            "rust-source",
            vec![a_node.clone()],
        )],
    )
    .await
    .expect("mint");
    let minted: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("concept.Concept")],
        ..Default::default()
    }))
    .await;
    let minted = minted[0].as_ref().unwrap();
    let concept_id = minted.core.id.clone();
    let vstart = minted.version.version_start;

    // Simulate a legacy pre-E6 row: same id, committed band, `content: None`.
    store
        .apply(ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![Node {
                core: NodeCore {
                    id: concept_id.clone(),
                    scope: Scope::Corpus,
                    kind: SmolStr::from("concept.Concept"),
                    name: SmolStr::from("binary-search"),
                    locator: None,
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                },
                version: SnapshotWindow::open(vstart),
                enrichment: None,
            }],
            edges: Vec::new(),
        })
        .await
        .expect("seed legacy content:None row");

    // Re-submit the SAME slug with a REAL grounded summary.
    const REAL_SUMMARY: &str = "A search algorithm over sorted collections in O(log n).";
    submit_concepts(
        &store,
        &artifact_a,
        Snapshot::new(2),
        vec![request(
            "Binary Search",
            REAL_SUMMARY,
            "rust-source",
            vec![a_node],
        )],
    )
    .await
    .expect("re-submit heals");

    let healed: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("concept.Concept")],
        ..Default::default()
    }))
    .await;
    assert_eq!(healed.len(), 1, "still exactly one physical concept node");
    assert_eq!(
        healed[0].as_ref().unwrap().core.content.as_deref(),
        Some(REAL_SUMMARY),
        "legacy content:None must be healed to the real summary, never frozen Some(\"\")"
    );
}

/// C2 (SOL MAJOR): once a concept's grounded summary is canonical, a later
/// submission of the SAME slug carrying a DIFFERENT summary must CONVERGE
/// (`created == false`) onto the existing node and PRESERVE the first grounded
/// summary — never clobber it. This locks the previously-false shape: the
/// first-submission read/apply race let the later write win while both reported
/// `created == true`. The pre-write adopt-existing read + post-apply truth check
/// keep the FIRST grounded summary canonical and the `created` flag honest for
/// the serialized-apply interleave this test exercises.
#[tokio::test]
async fn first_grounded_summary_wins_a_different_second_submit_does_not_clobber() {
    let store = store().await;
    let artifact_a = artifact("github.com/me/a");
    let a_node = node_id_in(&artifact_a, "search.rs");
    let b_node = node_id_in(&artifact_a, "bisect.rs");

    const FIRST: &str = "A search algorithm over sorted collections in O(log n).";
    let first = submit_concepts(
        &store,
        &artifact_a,
        Snapshot::new(1),
        vec![request("Binary Search", FIRST, "rust-source", vec![a_node])],
    )
    .await
    .expect("first submit");
    assert!(first[0].created, "first submission mints the node");

    let second = submit_concepts(
        &store,
        &artifact_a,
        Snapshot::new(2),
        vec![request(
            "binary search",
            "A LATER, different grounding that must not win.",
            "paper-pdf",
            vec![b_node],
        )],
    )
    .await
    .expect("second submit");
    assert!(
        !second[0].created,
        "a second submit onto an existing grounded node converges, never re-creates"
    );
    assert_eq!(second[0].slug, first[0].slug);

    // Canonical content is STILL the FIRST grounded summary — not the divergent
    // second one.
    let nodes: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("concept.Concept")],
        ..Default::default()
    }))
    .await;
    assert_eq!(nodes.len(), 1, "still exactly one physical concept node");
    assert_eq!(
        nodes[0].as_ref().unwrap().core.content.as_deref(),
        Some(FIRST),
        "the first grounded summary must survive a divergent second submit"
    );
}

/// C5 (SOL MINOR): a legacy row whose summary is WHITESPACE-only (`content:
/// Some("   ")`) is "empty" under the candidate gate's trim rule, so it MUST heal
/// on re-submit with a real summary. Locks the previously-false shape: a non-trim
/// `is_empty()` heal filter would preserve the blank summary FOREVER.
#[tokio::test]
async fn legacy_whitespace_only_content_concept_is_healed_on_resubmit() {
    let store = store().await;
    let artifact_a = artifact("github.com/me/a");
    let a_node = node_id_in(&artifact_a, "search.rs");

    submit_concepts(
        &store,
        &artifact_a,
        Snapshot::new(1),
        vec![request(
            "Binary Search",
            "placeholder",
            "rust-source",
            vec![a_node.clone()],
        )],
    )
    .await
    .expect("mint");
    let minted: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("concept.Concept")],
        ..Default::default()
    }))
    .await;
    let minted = minted[0].as_ref().unwrap();
    let concept_id = minted.core.id.clone();
    let vstart = minted.version.version_start;

    // Simulate a legacy WHITESPACE-only summary row: same id, committed band.
    store
        .apply(ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![Node {
                core: NodeCore {
                    id: concept_id,
                    scope: Scope::Corpus,
                    kind: SmolStr::from("concept.Concept"),
                    name: SmolStr::from("binary-search"),
                    locator: None,
                    content: Some("   ".to_string()),
                    veracity: None,
                    embedding_rejected: false,
                },
                version: SnapshotWindow::open(vstart),
                enrichment: None,
            }],
            edges: Vec::new(),
        })
        .await
        .expect("seed legacy whitespace-only content row");

    const REAL_SUMMARY: &str = "A search algorithm over sorted collections in O(log n).";
    submit_concepts(
        &store,
        &artifact_a,
        Snapshot::new(2),
        vec![request(
            "Binary Search",
            REAL_SUMMARY,
            "rust-source",
            vec![a_node],
        )],
    )
    .await
    .expect("re-submit heals");

    let healed: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("concept.Concept")],
        ..Default::default()
    }))
    .await;
    assert_eq!(healed.len(), 1, "still exactly one physical concept node");
    assert_eq!(
        healed[0].as_ref().unwrap().core.content.as_deref(),
        Some(REAL_SUMMARY),
        "a whitespace-only legacy summary must heal to the real summary, never freeze blank"
    );
}

/// A fixed-vector [`Embedder`]: never makes an HTTP call and never "decides"
/// anything about analogy — it deterministically returns the SAME pre-set
/// vector for a given exact-match input string, which lets `link_corpus`'s
/// REAL cosine-similarity prefilter logic run against known, hand-picked
/// geometry. Mirrors the `FixedReply`/`SequencedReplies` transport-level
/// test doubles already established in
/// `hylla_concept::analogy::verdict`'s own fast tier — an observation-only
/// stand-in for the LLM seam, not a behavioral fake of `link_corpus` itself.
struct FixedVectorEmbedder {
    vectors: std::collections::HashMap<&'static str, Vec<f32>>,
    model_id: &'static str,
}

#[async_trait]
impl Embedder for FixedVectorEmbedder {
    async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, LlmError> {
        inputs
            .iter()
            .map(|s| {
                self.vectors
                    .get(*s)
                    .cloned()
                    .ok_or_else(|| LlmError::Decode(format!("no fixed vector for {s:?}")))
            })
            .collect()
    }

    fn model_id(&self) -> &str {
        self.model_id
    }
}

/// A fixed-verdict [`AnalogyJudge`]: always returns the same canned
/// [`Verdict`] for every pair it's asked to judge, regardless of content —
/// the judge-side counterpart to [`FixedVectorEmbedder`] above, letting
/// `link_corpus`'s real storage-persistence/reconciliation logic
/// (`lookup_existing_edge`, `mint_or_resolve`, `Storage::apply`) run end to
/// end against a real libsql store without a live model.
struct FixedJudge {
    verdict: Verdict,
    model_id: &'static str,
    prompt_version: &'static str,
}

#[async_trait]
impl AnalogyJudge for FixedJudge {
    async fn judge(&self, _a: &ConceptCard<'_>, _b: &ConceptCard<'_>) -> Result<Verdict, LlmError> {
        Ok(self.verdict.clone())
    }

    fn model_id(&self) -> &str {
        self.model_id
    }

    fn prompt_version(&self) -> &str {
        self.prompt_version
    }
}

/// A permissive threshold table covering the fixed test embedder/judge model
/// ids used below — `embed = 0.0` / `judge = 0.5` so the fixed 1.0-cosine
/// vectors and 0.9-confidence verdicts in these tests clear both gates
/// deterministically.
fn link_thresholds() -> ThresholdTable {
    ThresholdTable::from_toml(
        r#"
        ["test-embedder"]
        embed = 0.0
        judge = 0.0

        ["test-judge"]
        embed = 0.0
        judge = 0.5
        "#,
    )
    .expect("valid threshold toml")
}

/// Permissive EM1WB guard for the persistence-semantics tests: cap far above
/// any fixture summary + real cl100k counter, so nothing is rejected pre-flight
/// and `link_corpus` exercises its accept/reject/demote paths unchanged. These
/// tests lock persistence (acceptance g), not the NO-SILENT-CAPS guard itself.
fn permissive_guard() -> EmbedGuard {
    EmbedGuard {
        config: GuardConfig {
            max_input_tokens: 1_000_000,
            margin: 0,
        },
        counter: TokenCounter::resolve(CL100K_BASE).expect("cl100k wired"),
        fallback_policy: "resummarize".into(),
        run_id: "handlers-libsql-test".into(),
        resummarize_attempt: 1,
    }
}

fn concept(slug: &str, summary: &str, domain: &str) -> Concept {
    Concept {
        slug: hylla_concept::ConceptSlug::derive(slug),
        summary: SmolStr::from(summary),
        domain: SmolStr::from(domain),
    }
}

/// Same identical-vector trick `rank_pairs`'s own unit tests use: two
/// distinct-domain concepts embedded to the exact same vector score a
/// cosine similarity of `1.0`, clearing any non-negative embed threshold.
fn identical_vector_embedder(summaries: &[&'static str]) -> FixedVectorEmbedder {
    let mut vectors = std::collections::HashMap::new();
    for s in summaries {
        vectors.insert(*s, vec![1.0, 0.0]);
    }
    FixedVectorEmbedder {
        vectors,
        model_id: "test-embedder",
    }
}

/// The acceptance case QA flagged as entirely untested: a fresh pair with no
/// prior edge must persist as a real, storage-backed `analogous-to` edge
/// carrying the judge's provenance/confidence — proving
/// `lookup_existing_edge`'s `EdgeQuery` construction, `mint_or_resolve`'s
/// "no existing edge" branch, and `Storage::apply`'s edge write all actually
/// run against a real libsql store, not just as pure-function assertions.
#[tokio::test]
async fn link_corpus_persists_a_new_analogous_to_edge_with_provenance() {
    let store = store().await;
    let concepts = vec![
        concept(
            "Binary Search",
            "A search algorithm that repeatedly halves a sorted range.",
            "rust-source",
        ),
        concept(
            "Bisection Method",
            "A root-finding method that repeatedly halves a bracketing interval.",
            "paper-pdf",
        ),
    ];
    let embedder = identical_vector_embedder(&[
        "A search algorithm that repeatedly halves a sorted range.",
        "A root-finding method that repeatedly halves a bracketing interval.",
    ]);
    let judge = FixedJudge {
        verdict: Verdict {
            analogous: true,
            confidence: 0.9,
            rationale: "both halve a search space".to_string(),
        },
        model_id: "test-judge",
        prompt_version: "v1-test",
    };

    let outcome = link_corpus(
        &store,
        &embedder,
        &judge,
        &concepts,
        &link_thresholds(),
        10,
        &permissive_guard(),
    )
    .await
    .expect("link_corpus succeeds against a real store");

    assert_eq!(outcome.accepted, 1);
    assert_eq!(outcome.rejected, 0);
    assert_eq!(outcome.demoted, 0);

    let edges: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.edges(EdgeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("analogous-to")],
        ..Default::default()
    }))
    .await;
    assert_eq!(edges.len(), 1, "exactly one canonical edge persisted");
    let edge = edges[0].as_ref().expect("stream item").clone();
    assert_eq!(edge.confidence, 0.9);
    assert_eq!(
        edge.algo_provenance.as_str(),
        "llm-pairwise-analogy@v1-test"
    );
    assert_eq!(edge.confidence_tier, ConfidenceTier::Inferred);

    // BC1 (DL-18/DL-25): the analogy edge lands at a COMMITTED-band
    // `version_start`, never a raw band-0 working-looking value.
    let edge_vstart = edge.version.version_start;
    assert_eq!(
        edge_vstart.seq(),
        0,
        "analogy edge version_start must be committed-band"
    );
    assert!(
        !edge_vstart.is_working(),
        "analogy edge version_start must not look like GDD working residue"
    );

    // No demoted-candidate edge exists — there was nothing to demote.
    let candidates: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.edges(EdgeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("analogous-to-candidate")],
        ..Default::default()
    }))
    .await;
    assert!(candidates.is_empty());
}

/// A judge rejection must persist NOTHING — proves the "rejected" path never
/// touches `Storage::apply` at all, which the accepted-only test above
/// cannot distinguish from "an empty edges_to_write batch happened to be a
/// no-op for other reasons".
#[tokio::test]
async fn link_corpus_writes_no_edge_when_the_judge_rejects_the_pair() {
    let store = store().await;
    let concepts = vec![
        concept("Alpha", "An alpha concept summary.", "rust-source"),
        concept("Beta", "A beta concept summary.", "paper-pdf"),
    ];
    let embedder =
        identical_vector_embedder(&["An alpha concept summary.", "A beta concept summary."]);
    let judge = FixedJudge {
        verdict: Verdict {
            analogous: false,
            confidence: 0.1,
            rationale: "unrelated".to_string(),
        },
        model_id: "test-judge",
        prompt_version: "v1-test",
    };

    let outcome = link_corpus(
        &store,
        &embedder,
        &judge,
        &concepts,
        &link_thresholds(),
        10,
        &permissive_guard(),
    )
    .await
    .expect("link_corpus succeeds even with zero accepted pairs");

    assert_eq!(outcome.accepted, 0);
    assert_eq!(outcome.rejected, 1);
    assert_eq!(outcome.demoted, 0);

    let edges: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.edges(EdgeQuery {
        scope: Some(Scope::Corpus),
        ..Default::default()
    }))
    .await;
    assert!(
        edges.is_empty(),
        "a rejected pair must write no edge at all"
    );
}

/// The human-curated-wins reconciliation QA flagged as untested end to end:
/// an already-persisted human-curated `analogous-to` edge must survive a
/// `link_corpus` re-run unchanged, and the LLM's competing verdict must be
/// persisted as a DEMOTED `analogous-to-candidate` edge (SPEC §7), not
/// discarded and not allowed to overwrite the human-curated canonical edge.
#[tokio::test]
async fn link_corpus_preserves_a_human_curated_edge_and_demotes_the_losing_candidate() {
    let store = store().await;
    let concepts = vec![
        concept(
            "Binary Search",
            "A search algorithm that repeatedly halves a sorted range.",
            "rust-source",
        ),
        concept(
            "Bisection Method",
            "A root-finding method that repeatedly halves a bracketing interval.",
            "paper-pdf",
        ),
    ];

    // Pre-seed a human-curated canonical edge at exactly the node-id pair
    // `link_corpus` itself would derive for this slug pair, using the same
    // `concept_node_id` function it calls internally.
    let a_id = hylla_concept::handlers::submit::concept_node_id(&concepts[0].slug);
    let b_id = hylla_concept::handlers::submit::concept_node_id(&concepts[1].slug);
    let (from, to) = if a_id.as_str() <= b_id.as_str() {
        (a_id, b_id)
    } else {
        (b_id, a_id)
    };
    let human_edge = Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(SmolStr::from("analogous-to")),
        scope: Scope::Corpus,
        algo_provenance: SmolStr::from(hylla_concept::HUMAN_CURATED_PROVENANCE),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(Snapshot::new(1)),
    };
    store
        .apply(ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![human_edge.clone()],
        })
        .await
        .expect("seed the pre-existing human-curated edge");

    let embedder = identical_vector_embedder(&[
        "A search algorithm that repeatedly halves a sorted range.",
        "A root-finding method that repeatedly halves a bracketing interval.",
    ]);
    let judge = FixedJudge {
        verdict: Verdict {
            analogous: true,
            confidence: 0.9,
            rationale: "both halve a search space".to_string(),
        },
        model_id: "test-judge",
        prompt_version: "v1-test",
    };

    let outcome = link_corpus(
        &store,
        &embedder,
        &judge,
        &concepts,
        &link_thresholds(),
        10,
        &permissive_guard(),
    )
    .await
    .expect("link_corpus succeeds against a real store");

    assert_eq!(
        outcome.accepted, 1,
        "the human-curated edge counts as accepted-canonical"
    );
    assert_eq!(outcome.demoted, 1);

    let canonical: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.edges(EdgeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("analogous-to")],
        ..Default::default()
    }))
    .await;
    assert_eq!(
        canonical.len(),
        1,
        "the human-curated edge stays the sole canonical edge"
    );
    let canonical_edge = canonical[0].as_ref().expect("stream item").clone();
    assert_eq!(
        canonical_edge.algo_provenance.as_str(),
        hylla_concept::HUMAN_CURATED_PROVENANCE
    );
    assert_eq!(
        canonical_edge.confidence, 1.0,
        "human-curated edge is untouched by the losing verdict"
    );

    let demoted: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.edges(EdgeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from("analogous-to-candidate")],
        ..Default::default()
    }))
    .await;
    assert_eq!(
        demoted.len(),
        1,
        "the losing LLM verdict is retained as a demoted candidate"
    );
    let demoted_edge = demoted[0].as_ref().expect("stream item").clone();
    assert!(
        demoted_edge.confidence < human_edge.confidence,
        "demoted candidate must be strictly below the human-curated ceiling"
    );
}
