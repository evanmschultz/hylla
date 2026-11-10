//! Shared test-only construction for this crate's server fixtures.
//!
//! `HyllaServer` is built at ~114 `#[cfg(test)]` sites in this crate; each one
//! minting its own runtime would make every declared test value a separate
//! source of truth for what a content-embedding runtime looks like here.

use std::collections::HashMap;
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;

use futures::stream::BoxStream;
use hylla_ingest::embedding::ContentEmbeddingRuntime;
use hylla_llm::{BatchLimits, CL100K_BASE, FallbackPolicy, GuardConfig, TokenCounter};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use hylla_storage::{
    AbandonReport, Activation, ArtifactMeta, CasExpectation, ConceptRefineWrite, DoiBinding,
    ExternalFact, GraphHead, IngestCandidateApply, IngestCandidateOutcome, IngestCheckpoint,
    IngestFinalize, IngestFinalizeOutcome, PromoteReport, PromoteWorking, ReconcileReport,
    SnapshotVersion, Storage, StorageError, VectorIndex, WorkingAdvance, WorkingAdvanceReport,
    WorkingBandState, WorkingSetOp,
};

/// Declared aggregate budget wide enough that a fixture's inputs ride ONE
/// request — these fixtures assert server wiring, never the partition.
pub(crate) fn one_request_limits() -> BatchLimits {
    BatchLimits {
        max_batch_tokens: NonZeroUsize::new(usize::MAX).expect("non-zero"),
        max_batch_items: None,
        max_batch_bytes: None,
    }
}

/// Test model identity. [`ContentEmbeddingRuntime::new`] demands byte-identity
/// with `Embedder::model_id`, so the same constant feeds both.
const MODEL: &str = "hylla-mcp-test-embedding-model";

/// Declared test vector width.
const DIMENSION: u32 = 8;

/// Declared width in the form the SQLite vector index is configured with. A
/// store built at any other width rejects on the runtime/storage dimension
/// match before an embed is ever attempted.
pub(crate) fn dimension() -> NonZeroU32 {
    NonZeroU32::new(DIMENSION).expect("nonzero test dimension")
}

/// Exact vector [`content_embedding_runtime`] produces, for probes that query
/// or assert on persisted rows: one repeated component makes a persisted row
/// exactly predictable, so a probe can assert identity rather than proximity.
pub(crate) fn expected_vector() -> Vec<f32> {
    vec![LOOPBACK_COMPONENT; DIMENSION as usize]
}

/// A resolved [`ContentEmbeddingRuntime`] carrying declared TEST values that
/// also EMBEDS, through Hylla's own client against a loopback model: an ingest
/// executes the embedder, so a runtime that only constructs is not a usable
/// fixture, and the client is Hylla's code, so it is never stood in for.
///
/// # Panics
/// On a failure that can only be a defect in this file's own declared values —
/// an unwired tokenizer, or a model/embedder mismatch.
pub(crate) fn content_embedding_runtime() -> ContentEmbeddingRuntime {
    loopback_declared(MODEL, dimension(), 8_192, FallbackPolicy::Reject).0
}

/// A `split`-policy runtime capped at `max_input_tokens`, for the per-ingest
/// split-size surface.
///
/// The cap is the caller's so a fixture can sit ABOVE it unsplit: a pass that
/// came from a cap nothing reaches would prove nothing about splitting.
///
/// # Panics
/// On a failure that can only be a defect in this file's own declared values.
pub(crate) fn splitting_content_embedding_runtime(
    max_input_tokens: usize,
) -> ContentEmbeddingRuntime {
    loopback_declared(MODEL, dimension(), max_input_tokens, FallbackPolicy::Split).0
}

/// A declaration for hand-built fixtures: every node routes to language
/// `fixture`, whose kinds are spelled as the fixtures store them.
pub(crate) fn eligibility_policy() -> hylla_enrich::DeclaredEligibilityPolicy {
    use hylla_model::{UnitClass, UnitRules};
    let unit = ["function", "method", "struct", "secret_child"];
    let pairs = unit
        .into_iter()
        .map(|k| (k.to_string(), UnitClass::Unit))
        .chain(
            ["block", "lock_acquire"]
                .into_iter()
                .map(|k| (k.to_string(), UnitClass::GraphOnly)),
        );
    let rules = UnitRules::new("fixture", pairs).expect("fixture kinds are distinct");
    hylla_enrich::DeclaredEligibilityPolicy::new([rules], |_| Some("fixture"))
        .expect("one language")
}

/// A settings.db holding the shipped unit declaration, artifact types and
/// prompt sets, for a server whose ingest embeds real parser output. Every
/// language is then declared as NOT requiring a language server and no server
/// row is seeded, so a fixture ingest never depends on a server installed on
/// the test host.
pub(crate) async fn unit_declared_settings() -> hylla_settings::SettingsDb {
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("in-memory settings.db");
    settings
        .seed_default_unit_rules()
        .await
        .expect("shipped unit-rule seed");
    settings
        .seed_default_artifact_types()
        .await
        .expect("shipped artifact types");
    hylla_workflow::seed_shipped_defaults(&settings)
        .await
        .expect("shipped prompt sets");
    let languages = settings
        .unit_language_requirements()
        .await
        .expect("read the seeded server requirements");
    for language in languages.keys() {
        settings
            .unit_language_set_requires_server(language, false)
            .await
            .expect("declare the language serverless");
    }
    settings
}

/// The shipped unit declaration in the ingest crate's own type, for a fixture
/// that drives the pipeline directly rather than through the ingest tool.
pub(crate) fn shipped_embedding_units() -> hylla_ingest::EmbeddingUnits {
    hylla_ingest::EmbeddingUnits::new(
        hylla_settings::shipped_unit_rules().expect("shipped unit-rule seed parses"),
    )
    .expect("the shipped seed declares each language once")
}

/// The shipped language set with every language declared as needing no
/// server, for a fixture that drives the pipeline directly on a host with no
/// server installed: an empty declaration refuses every code file.
pub(crate) fn serverless_languages() -> hylla_ingest::LanguageServers {
    hylla_ingest::LanguageServers::default().with_language_requirements(
        hylla_settings::shipped_language_requirements()
            .expect("shipped unit-rule seed parses")
            .into_keys()
            .map(|language| (language, false)),
    )
}

/// The pairing declaration for hand-built fixtures: every node routes to
/// language `fixture`, whose tier-2 sites sit under a `function_item` unit.
pub(crate) fn pairing_units() -> hylla_checks::DeclaredUnits {
    use hylla_model::{UnitClass, UnitRules};
    let rules = UnitRules::new("fixture", [("function_item".to_string(), UnitClass::Unit)])
        .expect("fixture kinds are distinct");
    hylla_checks::DeclaredUnits::new([rules], |_| Some("fixture")).expect("one language")
}

/// The `hylla-storage` bytes that DEFINE the trait, bound at COMPILE time.
///
/// WHY A SOURCE SCAN IS THE INSTRUMENT: Rust exposes no reflection over a
/// trait's item set — a `dyn Storage` vtable is not introspectable, and no
/// macro in THIS crate can enumerate a FOREIGN crate's trait items. The
/// defining bytes are the only thing holding the whole set, and
/// `include_str!` makes them a BUILD input, so a method added over there
/// rebuilds every guard reading them rather than waiting for a reader to
/// notice a count went stale.
pub(crate) const STORAGE_TRAIT_SRC: &str = include_str!("../../hylla-storage/src/traits.rs");

/// Names declared at the TOP level of the block whose header line starts
/// with `header`. Indentation is the block test: a trait item and an impl
/// item both sit one level in, anything deeper belongs to a default body,
/// and a column-0 `}` closes the block. A header that matches nothing
/// returns the empty set, which every guard's set equality then fails on.
pub(crate) fn method_names_in_block(src: &str, header: &str) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    let mut inside = false;
    for line in src.lines() {
        if !inside {
            inside = line.starts_with(header);
            continue;
        }
        if line == "}" {
            break;
        }
        let Some(item) = line.strip_prefix("    ") else {
            continue;
        };
        let item = item.strip_prefix("async ").unwrap_or(item);
        let Some(sig) = item.strip_prefix("fn ") else {
            continue;
        };
        let name: String = sig
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() {
            names.insert(name);
        }
    }
    names
}

/// The [`hylla_storage::Storage`] methods, scanned from the trait's bytes.
pub(crate) fn storage_trait_methods() -> std::collections::BTreeSet<String> {
    method_names_in_block(STORAGE_TRAIT_SRC, "pub trait Storage")
}

/// A runtime holding Hylla's own embedding client, aimed at a loopback
/// OpenAI-compatible model that answers every input with a `width`-wide vector
/// of [`LOOPBACK_COMPONENT`] and counts every request it is sent.
///
/// The model is the boundary: what a fixture asserts about embedding calls is
/// read where the spend would land, through the client the server really holds.
pub(crate) fn loopback_runtime(
    model: &str,
    width: NonZeroU32,
) -> (ContentEmbeddingRuntime, Arc<std::sync::atomic::AtomicUsize>) {
    loopback_declared(model, width, 8_192, FallbackPolicy::Reject)
}

/// [`loopback_runtime`] with the guard's cap and fallback declared by the
/// caller.
fn loopback_declared(
    model: &str,
    width: NonZeroU32,
    max_input_tokens: usize,
    fallback: FallbackPolicy,
) -> (ContentEmbeddingRuntime, Arc<std::sync::atomic::AtomicUsize>) {
    let (base, requests) =
        hylla_test_support::fixture_server::spawn_counting_echo_embeddings_server(
            width.get() as usize
        );
    let embedder = hylla_llm::OpenAiCompat::bounded(
        format!("{base}/v1"),
        model,
        None,
        std::time::Duration::from_secs(5),
        std::time::Duration::from_secs(5),
        hylla_llm::DeclaredWidth {
            width,
            request: false,
        },
    )
    .expect("a loopback client builds");
    let runtime = ContentEmbeddingRuntime::new(
        embedder,
        GuardConfig {
            max_input_tokens,
            margin: 0,
            batch: one_request_limits(),
            flow: hylla_ingest::testing::shipped_flow(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("wired tokenizer"),
        model,
        width,
        fallback,
    )
    .expect("loopback runtime values are self-consistent");
    (runtime, requests)
}

/// Every component of a [`loopback_runtime`] vector, as the loopback model
/// answers it.
pub(crate) const LOOPBACK_COMPONENT: f32 = 0.5;

/// One fault [`Faulty`] injects into a row stream.
pub(crate) enum RowFault {
    /// The read refuses as a read-only view refusing `method`, before the
    /// store is read.
    Refuse(&'static str),
    /// Every row the store yields arrives twice: a shape the real adapter
    /// cannot mint through `apply`.
    Double,
}

/// A REAL store with one injected fault. Every [`hylla_storage::Storage`]
/// method forwards to `inner`; only the call a field names behaves otherwise,
/// so a guard is proven against the adapter's own answers everywhere else.
/// Each test using it names the real-path test of the same code. It is a fault
/// injector, not a stand-in: each fault is one the real adapter cannot be made
/// to produce on demand, and nothing else about the store is replaced.
pub(crate) struct Faulty {
    pub(crate) inner: Arc<dyn Storage>,
    pub(crate) nodes: Option<RowFault>,
    /// A second writer's batch, landed on `inner` the first time `high_water`
    /// is read: the gap a real concurrent caller can hit.
    pub(crate) rival_at_high_water: std::sync::Mutex<Option<ChangeSet>>,
    /// Holds an addressed work write after every read of its caller and before
    /// the adapter admits it, the one gap a second writer's change cannot be
    /// timed into from outside the process.
    pub(crate) addressed_gate: Option<Arc<AddressedGate>>,
    /// A second writer's call, run once when `high_water` is next read: a write
    /// landing after what the caller read so far and before its pin.
    pub(crate) at_high_water: OneShot,
    /// A second writer's call, run once when `high_water` next returns: a write
    /// landing above the pin the caller just took, before it reads anything at it.
    pub(crate) after_high_water: OneShot,
    /// A second writer's call, run once when a card facts read next returns: a
    /// write landing after the caller took its pin and read its facts.
    pub(crate) after_card_facts: OneShot,
    /// Reads that take the whole work graph or every card's body. Their cost
    /// grows with the whole board whatever the caller asked for.
    pub(crate) bulk_reads: std::sync::atomic::AtomicUsize,
    /// Requests for one selected payload row expose repeated hydration without unrelated reads.
    pub(crate) tracked_node_reads: std::sync::Mutex<Option<(NodeId, usize)>>,
    /// A writer at one selected payload read can change settings between pending batches.
    pub(crate) before_selected_node:
        std::sync::Mutex<Option<(NodeId, futures::future::BoxFuture<'static, ()>)>>,
    /// Missing metadata at an unchanged pin must remain a loud adapter failure.
    pub(crate) missing_metadata_capture: std::sync::Mutex<Option<usize>>,
    /// One selected atomic capture can wait for a second connection's commit.
    pub(crate) before_metadata_capture: MetadataCaptureGate,
}

/// A call armed by a test and taken by the first read that reaches it, so the
/// call's own reads never run it again.
pub(crate) type OneShot = std::sync::Mutex<Option<futures::future::BoxFuture<'static, ()>>>;

type MetadataCaptureGate = std::sync::Mutex<
    Option<(
        usize,
        futures::future::BoxFuture<'static, Result<(), StorageError>>,
    )>,
>;

async fn run_one_shot(armed: &OneShot) {
    let call = armed
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(call) = call {
        call.await;
    }
}

impl Faulty {
    /// `inner` with no fault armed.
    pub(crate) fn over(inner: Arc<dyn Storage>) -> Self {
        Self {
            inner,
            nodes: None,
            rival_at_high_water: std::sync::Mutex::new(None),
            addressed_gate: None,
            at_high_water: std::sync::Mutex::new(None),
            after_high_water: std::sync::Mutex::new(None),
            after_card_facts: std::sync::Mutex::new(None),
            bulk_reads: std::sync::atomic::AtomicUsize::new(0),
            tracked_node_reads: std::sync::Mutex::new(None),
            before_selected_node: std::sync::Mutex::new(None),
            before_metadata_capture: std::sync::Mutex::new(None),
            missing_metadata_capture: std::sync::Mutex::new(None),
        }
    }
}

/// Where [`Faulty`] holds an addressed write. Disarmed it only forwards, so a
/// fixture's own writes pass; reaches are counted so a route that never came
/// here reads as a wrong path, not as a write that was refused.
pub(crate) struct AddressedGate {
    armed: std::sync::atomic::AtomicBool,
    reaches: std::sync::atomic::AtomicUsize,
    reached: tokio::sync::Notify,
    release: tokio::sync::Semaphore,
}

impl Default for AddressedGate {
    fn default() -> Self {
        Self {
            armed: std::sync::atomic::AtomicBool::new(false),
            reaches: std::sync::atomic::AtomicUsize::new(0),
            reached: tokio::sync::Notify::new(),
            release: tokio::sync::Semaphore::new(0),
        }
    }
}

impl AddressedGate {
    /// Every addressed write from now on waits for [`Self::release`].
    pub(crate) fn arm(&self) {
        self.armed.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// How many armed writes came here.
    pub(crate) fn reaches(&self) -> usize {
        self.reaches.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Resolves once a write is held here.
    pub(crate) async fn reached(&self) {
        self.reached.notified().await;
    }

    /// Lets one held write go on to the adapter.
    pub(crate) fn release(&self) {
        self.release.add_permits(1);
    }

    async fn pass(&self) {
        use std::sync::atomic::Ordering::SeqCst;
        if !self.armed.load(SeqCst) {
            return;
        }
        self.reaches.fetch_add(1, SeqCst);
        self.reached.notify_one();
        self.release
            .acquire()
            .await
            .expect("the gate never closes its semaphore")
            .forget();
    }
}

fn faulted<'a, T: Clone + Send + 'static>(
    rows: BoxStream<'a, Result<T, StorageError>>,
    fault: Option<&RowFault>,
) -> BoxStream<'a, Result<T, StorageError>> {
    use futures::StreamExt;
    match fault {
        None => rows,
        Some(RowFault::Refuse(method)) => {
            Box::pin(futures::stream::iter([Err(StorageError::ReadOnlyView {
                method,
            })]))
        }
        Some(RowFault::Double) => Box::pin(rows.flat_map(|row| {
            futures::stream::iter(match row {
                Ok(row) => vec![Ok(row.clone()), Ok(row)],
                Err(e) => vec![Err(e)],
            })
        })),
    }
}

#[async_trait::async_trait]
impl Storage for Faulty {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_schema().await
    }

    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
        self.inner.upsert_artifact(r, m).await
    }

    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        self.inner.get_artifact(r).await
    }

    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        self.inner.delete_artifact(r).await
    }

    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        self.inner.list_artifacts().await
    }

    async fn ingest_checkpoint(
        &self,
        r: &ArtifactRef,
    ) -> Result<Option<IngestCheckpoint>, StorageError> {
        self.inner.ingest_checkpoint(r).await
    }

    async fn artifact_mutation_epoch(&self, r: &ArtifactRef) -> Result<u64, StorageError> {
        self.inner.artifact_mutation_epoch(r).await
    }

    async fn candidate_placement(
        &self,
        artifact: &ArtifactRef,
        guard: &hylla_storage::CandidateGenerationGuard,
    ) -> Result<Option<hylla_storage::StoredPlacement>, StorageError> {
        self.inner.candidate_placement(artifact, guard).await
    }

    async fn apply_ingest_candidate(
        &self,
        request: IngestCandidateApply,
    ) -> Result<IngestCandidateOutcome, StorageError> {
        self.inner.apply_ingest_candidate(request).await
    }

    async fn finalize_ingest_candidate(
        &self,
        request: IngestFinalize,
    ) -> Result<IngestFinalizeOutcome, StorageError> {
        self.inner.finalize_ingest_candidate(request).await
    }

    async fn abandon_ingest_candidate(
        &self,
        r: &ArtifactRef,
        candidate: Snapshot,
    ) -> Result<IngestCheckpoint, StorageError> {
        self.inner.abandon_ingest_candidate(r, candidate).await
    }

    async fn advance_artifact_latest_version(
        &self,
        r: &ArtifactRef,
        candidate: Snapshot,
    ) -> Result<ArtifactMeta, StorageError> {
        self.inner
            .advance_artifact_latest_version(r, candidate)
            .await
    }

    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), StorageError> {
        self.inner.record_snapshot_version(r, mapping).await
    }

    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, StorageError> {
        self.inner.snapshot_versions(r).await
    }

    async fn summary_replacement_due(
        &self,
        scope: &Scope,
        id: &NodeId,
        version: Snapshot,
        at: Snapshot,
    ) -> Result<bool, StorageError> {
        self.inner
            .summary_replacement_due(scope, id, version, at)
            .await
    }

    async fn summary_snapshot_sources(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<hylla_storage::SummarySnapshotSource>, StorageError> {
        self.inner.summary_snapshot_sources(r).await
    }

    async fn snapshot_source_git_hash(
        &self,
        r: &ArtifactRef,
        snapshot: Snapshot,
    ) -> Result<Option<String>, StorageError> {
        self.inner.snapshot_source_git_hash(r, snapshot).await
    }

    async fn snapshot_time(
        &self,
        scope: &Scope,
        snapshot: Snapshot,
    ) -> Result<Option<hylla_storage::SnapshotTime>, StorageError> {
        self.inner.snapshot_time(scope, snapshot).await
    }

    async fn row_window_times(
        &self,
        uuid: &str,
    ) -> Result<Option<hylla_storage::RowWindowTimes>, StorageError> {
        self.inner.row_window_times(uuid).await
    }

    async fn node_windows(
        &self,
        scope: &Scope,
        id: &NodeId,
    ) -> Result<Vec<hylla_storage::RowWindowTimes>, StorageError> {
        self.inner.node_windows(scope, id).await
    }

    async fn record_external_facts(&self, facts: &[ExternalFact]) -> Result<(), StorageError> {
        self.inner.record_external_facts(facts).await
    }

    async fn list_external_facts(&self, doi: &str) -> Result<Vec<ExternalFact>, StorageError> {
        self.inner.list_external_facts(doi).await
    }

    async fn record_doi_binding(
        &self,
        doi: &str,
        scope: &Scope,
        node_id: &NodeId,
    ) -> Result<(), StorageError> {
        self.inner.record_doi_binding(doi, scope, node_id).await
    }

    async fn doi_bindings(&self, doi: &str) -> Result<Vec<DoiBinding>, StorageError> {
        self.inner.doi_bindings(doi).await
    }

    async fn record_activation(
        &self,
        ids: &[NodeId],
        snapshot: Snapshot,
    ) -> Result<(), StorageError> {
        self.inner.record_activation(ids, snapshot).await
    }

    async fn activations(
        &self,
        ids: &[NodeId],
    ) -> Result<HashMap<NodeId, Activation>, StorageError> {
        self.inner.activations(ids).await
    }

    async fn total_retrievals(&self) -> Result<u64, StorageError> {
        self.inner.total_retrievals().await
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.inner.apply(cs).await
    }

    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_cas(cs, expect).await
    }

    async fn apply_enrichment_submit(
        &self,
        changes: ChangeSet,
        expect: CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, StorageError> {
        self.inner
            .apply_enrichment_submit(changes, expect, summary_embedding)
            .await
    }

    async fn apply_concept_refine(
        &self,
        write: ConceptRefineWrite,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_concept_refine(write).await
    }

    async fn apply_cas_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_cas_forward(cs, expect).await
    }

    async fn apply_forward(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.inner.apply_forward(cs).await
    }

    async fn apply_forward_at_epoch(
        &self,
        cs: ChangeSet,
        expected_mutation_epoch: u64,
    ) -> Result<ApplyReport, StorageError> {
        self.inner
            .apply_forward_at_epoch(cs, expected_mutation_epoch)
            .await
    }

    async fn advance_working(
        &self,
        req: WorkingAdvance,
    ) -> Result<WorkingAdvanceReport, StorageError> {
        self.inner.advance_working(req).await
    }

    async fn advance_working_set(
        &self,
        ops: Vec<WorkingSetOp>,
    ) -> Result<Vec<WorkingAdvanceReport>, StorageError> {
        self.inner.advance_working_set(ops).await
    }

    async fn max_working_seq_in_band(
        &self,
        scope: &Scope,
        id: &NodeId,
        band: i64,
    ) -> Result<Option<i64>, StorageError> {
        self.inner.max_working_seq_in_band(scope, id, band).await
    }

    async fn promote_working(&self, req: PromoteWorking) -> Result<PromoteReport, StorageError> {
        self.inner.promote_working(req).await
    }

    async fn reconcile_working_band(
        &self,
        r: &ArtifactRef,
        head_band: i64,
    ) -> Result<ReconcileReport, StorageError> {
        self.inner.reconcile_working_band(r, head_band).await
    }

    async fn abandon_working_band(&self, r: &ArtifactRef) -> Result<AbandonReport, StorageError> {
        self.inner.abandon_working_band(r).await
    }

    async fn working_band_state(
        &self,
        r: &ArtifactRef,
    ) -> Result<Option<WorkingBandState>, StorageError> {
        self.inner.working_band_state(r).await
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.inner.get_node(scope, id).await
    }

    async fn get_mutation_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.inner.get_mutation_node(scope, id).await
    }

    async fn get_node_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Node, StorageError> {
        self.inner.get_node_at(scope, id, at).await
    }

    async fn first_opened_node_at(
        &self,
        scope: &Scope,
        kind: &str,
        at: Snapshot,
    ) -> Result<Option<Node>, StorageError> {
        self.inner.first_opened_node_at(scope, kind, at).await
    }

    async fn get_node_pairs(
        &self,
        scope: &Scope,
        pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<Result<Node, StorageError>>, StorageError> {
        self.inner.get_node_pairs(scope, pairs).await
    }

    async fn work_recipient_removals(
        &self,
        scope: &Scope,
        card: &NodeId,
        at: Snapshot,
    ) -> Result<Vec<Vec<String>>, StorageError> {
        self.inner.work_recipient_removals(scope, card, at).await
    }

    async fn work_card_facts_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, StorageError> {
        let facts = self.inner.work_card_facts_of(scope, cards, at).await;
        run_one_shot(&self.after_card_facts).await;
        facts
    }

    async fn work_card_places_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, StorageError> {
        self.inner.work_card_places_of(scope, cards, at).await
    }

    async fn work_cards_files_latest(
        &self,
        scope: &Scope,
        cards: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<(NodeId, Option<Snapshot>)>, StorageError> {
        self.inner.work_cards_files_latest(scope, cards, at).await
    }

    fn work_addressed_ids(
        &self,
        scope: Scope,
        at: Snapshot,
        recipients: Vec<String>,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.work_addressed_ids(scope, at, recipients)
    }

    fn work_pending_request_ids(
        &self,
        scope: Scope,
        at: Snapshot,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.work_pending_request_ids(scope, at)
    }

    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        if let Some((tracked, reads)) = self
            .tracked_node_reads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
        {
            *reads += ids.iter().filter(|id| *id == &*tracked).count();
        }
        let call = {
            let mut armed = self
                .before_selected_node
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if armed.as_ref().is_some_and(|(id, _)| ids.contains(id)) {
                armed.take().map(|(_, call)| call)
            } else {
                None
            }
        };
        let rows = faulted(
            self.inner.nodes_by_ids_at(scope, ids, at),
            self.nodes.as_ref(),
        );
        Box::pin(futures::StreamExt::flatten(futures::stream::once(
            async move {
                if let Some(call) = call {
                    call.await;
                }
                rows
            },
        )))
    }

    fn node_versions_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        faulted(
            self.inner.node_versions_by_ids_at(scope, ids, at),
            self.nodes.as_ref(),
        )
    }

    fn work_validation_nodes_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        faulted(
            self.inner.work_validation_nodes_at(scope, ids, at),
            self.nodes.as_ref(),
        )
    }

    fn edges_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.inner.edges_by_ids_at(scope, ids, incoming, kinds, at)
    }

    async fn admit_work_embedding_job(
        &self,
        scope: &ArtifactRef,
        declaration: &hylla_storage::WorkEmbeddingDeclarationId,
    ) -> Result<hylla_storage::WorkEmbeddingJob, StorageError> {
        self.inner
            .admit_work_embedding_job(scope, declaration)
            .await
    }

    async fn claim_work_embedding_job(
        &self,
        job_uuid: &str,
        owner_uuid: &str,
        lease: hylla_storage::WorkEmbeddingJobLease,
    ) -> Result<hylla_storage::WorkEmbeddingJobFence, StorageError> {
        self.inner
            .claim_work_embedding_job(job_uuid, owner_uuid, lease)
            .await
    }

    async fn renew_work_embedding_job(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        lease: hylla_storage::WorkEmbeddingJobLease,
    ) -> Result<hylla_storage::WorkEmbeddingJobFence, StorageError> {
        self.inner.renew_work_embedding_job(fence, lease).await
    }

    async fn validate_work_embedding_job_fence(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        self.inner
            .validate_work_embedding_job_fence(fence, now_ms)
            .await
    }

    async fn checkpoint_work_embedding_result(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        batch: hylla_storage::WorkEmbeddingAcceptedBatch,
        now_ms: i64,
    ) -> Result<hylla_storage::WorkEmbeddingJobResult, StorageError> {
        self.inner
            .checkpoint_work_embedding_result(fence, batch, now_ms)
            .await
    }

    async fn publish_work_embedding_accepted_attempt(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        attempt_uuid: &str,
        scope: &ArtifactRef,
        declaration: &hylla_storage::WorkEmbeddingDeclarationId,
        now_ms: i64,
    ) -> Result<hylla_storage::WorkEmbeddingJobResult, StorageError> {
        self.inner
            .publish_work_embedding_accepted_attempt(
                fence,
                attempt_uuid,
                scope,
                declaration,
                now_ms,
            )
            .await
    }

    async fn work_embedding_result(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        attempt_uuid: &str,
        now_ms: i64,
    ) -> Result<Option<hylla_storage::WorkEmbeddingJobResult>, StorageError> {
        self.inner
            .work_embedding_result(fence, attempt_uuid, now_ms)
            .await
    }

    async fn ensure_work_receipt_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_work_receipt_schema().await
    }

    async fn work_receipts_metadata_at_current_pin(
        &self,
        scope: &Scope,
        at: Option<Snapshot>,
        items: Option<&[NodeId]>,
        recipients: &[String],
    ) -> Result<(Snapshot, Option<hylla_storage::WorkCurrentMetadata>), StorageError> {
        let hook = {
            let mut armed = self.before_metadata_capture.lock().unwrap();
            match armed.as_mut() {
                Some((remaining, _)) if *remaining > 1 => {
                    *remaining -= 1;
                    None
                }
                Some(_) => armed.take().map(|(_, hook)| hook),
                None => None,
            }
        };
        if let Some(hook) = hook {
            hook.await?;
        }
        let (current, metadata) = self
            .inner
            .work_receipts_metadata_at_current_pin(scope, at, items, recipients)
            .await?;
        let missing = {
            let mut armed = self.missing_metadata_capture.lock().unwrap();
            match armed.as_mut() {
                Some(remaining) if *remaining > 1 => {
                    *remaining -= 1;
                    false
                }
                Some(_) => {
                    armed.take();
                    true
                }
                None => false,
            }
        };
        Ok((current, if missing { None } else { metadata }))
    }

    async fn work_receipts_metadata(
        &self,
        scope: &Scope,
        items: &[NodeId],
        recipients: &[String],
    ) -> Result<Vec<hylla_storage::WorkReceiptMetadata>, StorageError> {
        self.inner
            .work_receipts_metadata(scope, items, recipients)
            .await
    }

    async fn work_notices_metadata(
        &self,
        scope: &Scope,
    ) -> Result<Vec<hylla_storage::WorkNoticeMetadata>, StorageError> {
        self.inner.work_notices_metadata(scope).await
    }

    async fn work_metadata_revision(&self, scope: &Scope) -> Result<i64, StorageError> {
        self.inner.work_metadata_revision(scope).await
    }

    async fn work_current_metadata(
        &self,
        scope: &Scope,
    ) -> Result<hylla_storage::WorkCurrentMetadata, StorageError> {
        self.inner.work_current_metadata(scope).await
    }

    async fn write_work_receipt_metadata(
        &self,
        scope: &Scope,
        rows: &[hylla_storage::WorkReceiptMetadata],
    ) -> Result<Vec<hylla_storage::WorkReceiptMetadataWrite>, StorageError> {
        self.inner.write_work_receipt_metadata(scope, rows).await
    }

    async fn write_work_viewed_receipts(
        &self,
        scope: &Scope,
        card: &NodeId,
        rows: &[hylla_storage::WorkReceiptMetadata],
        accepted: &[String],
    ) -> Result<Vec<hylla_storage::WorkReceiptMetadataWrite>, StorageError> {
        self.inner
            .write_work_viewed_receipts(scope, card, rows, accepted)
            .await
    }

    async fn mutate_work_notice_metadata(
        &self,
        scope: &Scope,
        mutation: hylla_storage::WorkNoticeMutation,
    ) -> Result<usize, StorageError> {
        self.inner
            .mutate_work_notice_metadata(scope, mutation)
            .await
    }

    async fn work_receipt_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<hylla_storage::WorkReceiptProjectionState, StorageError> {
        self.inner.work_receipt_projection_state(scope).await
    }

    async fn work_addressed_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<hylla_storage::WorkReceiptProjectionState, StorageError> {
        self.inner.work_addressed_projection_state(scope).await
    }
    async fn publish_work_addressed_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[hylla_storage::WorkAddressedRoute],
    ) -> Result<bool, StorageError> {
        self.inner
            .publish_work_addressed_routes(scope, generation, routes)
            .await
    }
    async fn apply_work_addressed_forward(
        &self,
        cs: ChangeSet,
        expect: hylla_storage::CasExpectation,
        routes: &[hylla_storage::WorkAddressedRoute],
    ) -> Result<hylla_model::ApplyReport, StorageError> {
        if let Some(gate) = &self.addressed_gate {
            gate.pass().await;
        }
        self.inner
            .apply_work_addressed_forward(cs, expect, routes)
            .await
    }

    async fn apply_work_embedding_forward(
        &self,
        cs: ChangeSet,
        expect: hylla_storage::CasExpectation,
        routes: &[hylla_storage::WorkAddressedRoute],
        declaration: &hylla_storage::WorkEmbeddingDeclarationId,
    ) -> Result<hylla_model::ApplyReport, StorageError> {
        self.inner
            .apply_work_embedding_forward(cs, expect, routes, declaration)
            .await
    }

    async fn publish_work_receipt_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[hylla_storage::WorkReceiptRoute],
    ) -> Result<bool, StorageError> {
        self.inner
            .publish_work_receipt_routes(scope, generation, routes)
            .await
    }

    async fn apply_work_receipts_forward(
        &self,
        cs: ChangeSet,
        expect: hylla_storage::CasExpectation,
        routes: &[hylla_storage::WorkReceiptRoute],
    ) -> Result<hylla_model::ApplyReport, StorageError> {
        self.inner
            .apply_work_receipts_forward(cs, expect, routes)
            .await
    }

    async fn work_board_receipt_members_at(
        &self,
        scope: &Scope,
        cards: &[NodeId],
        held: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<(NodeId, NodeId)>, StorageError> {
        self.inner
            .work_board_receipt_members_at(scope, cards, held, at)
            .await
    }

    fn work_receipt_edges_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        recipients: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.inner.work_receipt_edges_at(scope, ids, recipients, at)
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        if q.kinds.is_empty() || q.kinds.iter().any(|kind| kind == "work.card") {
            self.bulk_reads
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        faulted(self.inner.nodes(q), self.nodes.as_ref())
    }

    fn node_ids(&self, q: NodeQuery) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.node_ids(q)
    }

    fn open_nodes_with_id_prefix(
        &self,
        scope: &Scope,
        prefix: &str,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.open_nodes_with_id_prefix(scope, prefix)
    }

    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        self.inner.nodes_page(q, limit, after).await
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        if q.from.is_none() && q.to.is_none() {
            self.bulk_reads
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.inner.edges(q)
    }

    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        self.inner.edges_page(q, limit, after).await
    }

    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        self.inner.dep_drift(r).await
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        self.inner.graph_head(scope).await
    }

    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        let rival = self
            .rival_at_high_water
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(rival) = rival {
            self.inner.apply(rival).await.expect("the rival lands");
        }
        run_one_shot(&self.at_high_water).await;
        let pin = self.inner.high_water(scope).await;
        run_one_shot(&self.after_high_water).await;
        pin
    }

    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.inner.search(q).await
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.inner.vector()
    }
}

/// Membership reads must preserve the caller's scope, selection and graph pin.
pub(crate) async fn assert_work_board_receipt_members_forwarded(store: &dyn Storage) {
    let artifact = ArtifactRef::new("hylla.work", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let mut cards = Vec::new();
    for (key, band) in [("membership-early", 1), ("membership-late", 2)] {
        let node = Node {
            core: hylla_model::NodeCore {
                id: hylla_model::NodeIdBuilder::new(&artifact)
                    .segment(key)
                    .build(),
                scope: scope.clone(),
                kind: "work.card".into(),
                name: key.into(),
                ..Default::default()
            },
            version: hylla_model::SnapshotWindow::open(Snapshot::committed(band).unwrap()),
            enrichment: None,
        };
        cards.push(node.core.id.clone());
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![node],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("real membership card");
    }
    for (band, expected) in [
        (1, vec![(cards[0].clone(), cards[0].clone())]),
        (2, cards.iter().map(|id| (id.clone(), id.clone())).collect()),
    ] {
        assert_eq!(
            store
                .work_board_receipt_members_at(
                    &scope,
                    &cards,
                    &cards,
                    Snapshot::committed(band).unwrap(),
                )
                .await
                .expect("membership at the requested pin"),
            expected,
        );
    }
    let at = Snapshot::committed(2).unwrap();
    assert!(
        store
            .work_board_receipt_members_at(&scope, &[], &cards, at)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .work_board_receipt_members_at(&scope, &cards, &[], at)
            .await
            .unwrap()
            .is_empty()
    );
    let other = Scope::Artifact(ArtifactRef::new("hylla.work", "other").unwrap());
    assert!(
        store
            .work_board_receipt_members_at(&other, &cards, &cards, at)
            .await
            .unwrap()
            .is_empty()
    );
}

/// Exercises durable job forwarding against a caller-owned real Work adapter.
pub(crate) async fn assert_work_embedding_job_round_trip(store: &dyn Storage) {
    let artifact = ArtifactRef::new("hylla.work", "main").unwrap();
    let node = Node {
        core: hylla_model::NodeCore {
            id: hylla_model::NodeIdBuilder::new(&artifact)
                .segment("card")
                .build(),
            scope: Scope::Artifact(artifact.clone()),
            kind: "work.Card".into(),
            name: "card".into(),
            content: Some("durable job forwarding control".into()),
            ..Default::default()
        },
        version: hylla_model::SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        enrichment: None,
    };
    let declaration = hylla_storage::WorkEmbeddingDeclarationId::parse("b".repeat(64)).unwrap();
    store
        .apply_work_embedding_forward(
            ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                nodes: vec![node.clone()],
                edges: vec![],
                evict_file_paths: vec![],
            },
            hylla_storage::CasExpectation {
                node_id: node.core.id.clone(),
                expected_version_start: node.version.version_start,
                intent: hylla_storage::CasIntent::InitializeContent {
                    expected: hylla_storage::traits::InitializeContentExpected::Missing,
                },
            },
            &[],
            &declaration,
        )
        .await
        .expect("atomic Work row and embedding intent");
    assert_eq!(
        store
            .get_node(&Scope::Artifact(artifact.clone()), &node.core.id)
            .await
            .expect("saved row")
            .core
            .content,
        node.core.content,
    );
    let job = store
        .admit_work_embedding_job(&artifact, &declaration)
        .await
        .expect("admit");
    let fence = store
        .claim_work_embedding_job(
            &job.uuid,
            "11111111-1111-4111-8111-111111111111",
            hylla_storage::WorkEmbeddingJobLease {
                now_ms: 10,
                lease_until_ms: 100,
            },
        )
        .await
        .expect("claim");
    let fence = store
        .renew_work_embedding_job(
            &fence,
            hylla_storage::WorkEmbeddingJobLease {
                now_ms: 11,
                lease_until_ms: 200,
            },
        )
        .await
        .expect("renew");
    store
        .validate_work_embedding_job_fence(&fence, 12)
        .await
        .expect("live fence");
    let batch = hylla_storage::WorkEmbeddingAcceptedBatch {
        job_uuid: job.uuid,
        attempt_uuid: "33333333-3333-4333-8333-333333333333".into(),
        writes: vec![hylla_storage::EmbeddingWrite {
            node_id: node.core.id.clone(),
            facet: hylla_storage::EmbeddingFacet::Content,
            expected_version_start: node.version.version_start,
            expected_content_fingerprint: node.core.content_fingerprint(),
            outcome: hylla_storage::EmbeddingOutcome::Embedded(vec![0.25, 0.0, 0.75]),
        }],
    };
    let accepted = store
        .checkpoint_work_embedding_result(&fence, batch.clone(), 12)
        .await
        .expect("checkpoint");
    assert_eq!(
        accepted.state,
        hylla_storage::WorkEmbeddingResultState::Accepted
    );
    assert!(
        store
            .work_embedding_result(&fence, &batch.attempt_uuid, 12)
            .await
            .expect("recover")
            .is_some_and(|result| result == accepted)
    );
    let published = store
        .publish_work_embedding_accepted_attempt(
            &fence,
            &batch.attempt_uuid,
            &artifact,
            &declaration,
            13,
        )
        .await
        .expect("publish");
    assert_eq!(
        published.state,
        hylla_storage::WorkEmbeddingResultState::Published
    );
    assert!(
        store
            .work_embedding_result(&fence, &batch.attempt_uuid, 13)
            .await
            .expect("recover published")
            .is_some_and(|result| result == published)
    );
}

#[cfg(test)]
mod tests {
    use hylla_ingest::embedding::ContentFallback;

    use super::*;

    #[tokio::test]
    async fn the_fault_wrapper_forwards_durable_embedding_jobs_with_a_row_fault_armed() {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        storage.ensure_vector_schema().await.unwrap();
        storage.ensure_work_receipt_schema().await.unwrap();
        let mut faulty = Faulty::over(Arc::new(storage));
        faulty.nodes = Some(RowFault::Refuse("nodes"));
        assert_work_embedding_job_round_trip(&faulty).await;
        let rows: Result<Vec<_>, _> =
            futures::TryStreamExt::try_collect(faulty.nodes(NodeQuery::default())).await;
        assert!(matches!(
            rows,
            Err(StorageError::ReadOnlyView { method: "nodes" })
        ));
    }

    #[tokio::test]
    async fn the_fault_wrapper_forwards_receipt_membership_with_a_row_fault_armed() {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let mut faulty = Faulty::over(Arc::new(storage));
        faulty.nodes = Some(RowFault::Refuse("nodes"));
        assert_work_board_receipt_members_forwarded(&faulty).await;
        let rows: Result<Vec<_>, _> =
            futures::TryStreamExt::try_collect(faulty.nodes(NodeQuery::default())).await;
        assert!(matches!(
            rows,
            Err(StorageError::ReadOnlyView { method: "nodes" })
        ));
    }

    #[tokio::test]
    async fn the_fault_wrapper_forwards_current_metadata_with_a_row_fault_armed() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).unwrap();
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML).unwrap(),
        );
        let storage = hylla_work::open_sqlite_at(&path, &cascade).await.unwrap();
        let faulty = Arc::new(Faulty::over(Arc::new(storage)));
        let work = hylla_work::WorkGraph::from_storage(Arc::clone(&faulty) as Arc<dyn Storage>)
            .await
            .unwrap();
        let item = work
            .create(
                hylla_work::NewWorkNode {
                    kind: hylla_work::WorkNodeKind::Card,
                    key: "metadata-forwarding".into(),
                    author: hylla_work::Author::new("writer").unwrap(),
                    body: "real metadata forwarding".into(),
                    to: vec!["reader".into()],
                },
                &[],
            )
            .await
            .unwrap();
        work.record_receipt(
            &item.id,
            &hylla_work::Author::new("reader").unwrap(),
            hylla_work::ReceiptStage::Received,
        )
        .await
        .unwrap();
        drop(work);
        let mut faulty = Arc::try_unwrap(faulty).ok().expect("owned wrapper");
        faulty.nodes = Some(RowFault::Refuse("nodes"));
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
        let revision = faulty.work_metadata_revision(&scope).await.unwrap();
        let rows = faulty
            .work_receipts_metadata(&scope, std::slice::from_ref(&item.id), &["reader".into()])
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        let current = faulty.work_current_metadata(&scope).await.unwrap();
        assert_eq!(current.revision, revision);
        assert_eq!(current.receipts, rows);
        assert!(
            faulty
                .work_notices_metadata(&scope)
                .await
                .unwrap()
                .is_empty()
        );
        let writes = faulty
            .write_work_receipt_metadata(&scope, &rows)
            .await
            .unwrap();
        assert_eq!(writes.len(), 1);
        assert!(!writes[0].written);
        assert_eq!(writes[0].receipt, rows[0]);
        assert_eq!(
            faulty
                .mutate_work_notice_metadata(
                    &scope,
                    hylla_storage::WorkNoticeMutation::Clear(vec![
                        "11111111-1111-4111-8111-111111111111".into()
                    ])
                )
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            faulty.work_metadata_revision(&scope).await.unwrap(),
            revision
        );
        let read: Result<Vec<_>, _> =
            futures::TryStreamExt::try_collect(faulty.nodes(NodeQuery::default())).await;
        assert!(matches!(
            read,
            Err(StorageError::ReadOnlyView { method: "nodes" })
        ));
    }

    #[tokio::test]
    async fn content_embedding_runtime_embeds_over_the_wire_at_the_declared_width() {
        let runtime = content_embedding_runtime();

        let vectors = runtime
            .embedder()
            .embed(&["alpha", "beta"])
            .await
            .expect("the loopback model answers");

        assert_eq!(vectors, vec![expected_vector(), expected_vector()]);
        assert_eq!(vectors[0].len(), runtime.dimension().get() as usize);
        assert_eq!(runtime.dimension(), dimension());
        assert_eq!(runtime.guard().effective_cap(), 8_192);
        assert_eq!(runtime.fallback(), ContentFallback::Reject);
    }

    /// The splitting fixture carries the caller's cap and the split policy, so
    /// a split-size test is never green on a cap nothing reaches.
    #[test]
    fn the_splitting_runtime_holds_the_callers_cap_and_splits() {
        let runtime = splitting_content_embedding_runtime(37);
        assert_eq!(
            (runtime.guard().effective_cap(), runtime.fallback()),
            (37, ContentFallback::Split)
        );
    }

    /// GUARD: [`Faulty`] forwards EVERY [`Storage`] method, so outside the one
    /// injected call the answers are the real adapter's, never a trait default.
    #[test]
    fn the_fault_wrapper_forwards_every_storage_method() {
        let trait_methods = storage_trait_methods();
        assert!(
            !trait_methods.is_empty(),
            "the trait scan found no methods, so it read the wrong bytes"
        );
        let forwarded =
            method_names_in_block(include_str!("testing.rs"), "impl Storage for Faulty");
        assert_eq!(
            trait_methods
                .symmetric_difference(&forwarded)
                .collect::<Vec<_>>(),
            Vec::<&String>::new(),
            "Faulty and the trait disagree on the method set"
        );
    }

    #[tokio::test]
    async fn fault_wrapper_preserves_candidate_generation_and_scope_guards() {
        let storage = Arc::new(
            hylla_storage_sqlite::SqliteStorage::open_in_memory()
                .await
                .expect("open real storage"),
        );
        Storage::ensure_schema(storage.as_ref())
            .await
            .expect("schema");
        let artifact = ArtifactRef::new("candidate-forwarding", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let node = hylla_test_support::fixtures::make_located_node(
            &artifact,
            "unit.rs",
            Snapshot::committed(1).unwrap().value(),
            "0123456789abcdef",
        );
        Storage::apply(
            storage.as_ref(),
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![node.clone()],
                edges: Vec::new(),
            },
        )
        .await
        .expect("publish real generation");
        let windows = Storage::node_windows(storage.as_ref(), &scope, &node.core.id)
            .await
            .expect("generation windows");
        let guard = hylla_storage::CandidateGenerationGuard {
            node_id: node.core.id,
            expected_uuid: windows[0].uuid.clone(),
            expected_version_start: node.version.version_start,
        };
        let wrapper = Faulty::over(storage);
        assert!(
            wrapper
                .candidate_placement(&artifact, &guard)
                .await
                .unwrap()
                .is_none()
        );
        let stale = hylla_storage::CandidateGenerationGuard {
            expected_version_start: Snapshot::committed(2).unwrap(),
            ..guard.clone()
        };
        assert!(matches!(
            wrapper.candidate_placement(&artifact, &stale).await,
            Err(StorageError::Backend(_))
        ));
        let foreign = ArtifactRef::new("candidate-forwarding", "other").unwrap();
        assert!(matches!(
            wrapper.candidate_placement(&foreign, &guard).await,
            Err(StorageError::Backend(_))
        ));
    }

    /// The loopback runtime embeds through Hylla's own client: one request per
    /// call reaches the model, at the declared width.
    #[tokio::test]
    async fn the_loopback_runtime_embeds_over_the_wire() {
        let (runtime, requests) = loopback_runtime("loopback-probe", dimension());
        let vectors = runtime
            .embedder()
            .embed(&["alpha", "beta"])
            .await
            .expect("the loopback model answers");
        assert_eq!(
            (vectors, requests.load(std::sync::atomic::Ordering::SeqCst)),
            (vec![vec![LOOPBACK_COMPONENT; DIMENSION as usize]; 2], 1)
        );
    }
}
