//! Shared test-only construction for this crate's server fixtures.
//!
//! `HyllaServer` is built at ~114 `#[cfg(test)]` sites in this crate; each one
//! minting its own runtime would make every declared test value a separate
//! source of truth for what a content-embedding runtime looks like here.

use std::collections::HashMap;
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::{Arc, atomic::Ordering::SeqCst};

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

/// Leave a real candidate applied but unpublished over the fixture's first band.
pub(crate) async fn apply_pending_candidate(
    storage: &hylla_storage_sqlite::SqliteStorage,
    artifact: &ArtifactRef,
    nodes: Vec<Node>,
    evict_file_paths: Vec<camino::Utf8PathBuf>,
) -> IngestCheckpoint {
    use hylla_storage::{INGEST_RECEIPT_PAYLOAD_VERSION, IngestCheckpointState, IngestDigest};
    let outcome = storage
        .apply_ingest_candidate(IngestCandidateApply {
            artifact: artifact.clone(),
            expected_base: Some(Snapshot::committed(1).unwrap()),
            expected_mutation_epoch: storage.artifact_mutation_epoch(artifact).await.unwrap(),
            candidate: Snapshot::committed(2).unwrap(),
            publication_mapping: None,
            request_digest: IngestDigest::new("a".repeat(64)).unwrap(),
            write_digest: IngestDigest::new("b".repeat(64)).unwrap(),
            changes: ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths,
                nodes,
                edges: vec![],
            },
            embeddings: vec![],
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1],
        })
        .await
        .unwrap();
    assert_eq!(outcome.checkpoint.state, IngestCheckpointState::Applied);
    outcome.checkpoint
}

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

/// Embed in memory with the same declaration and replies as the wire fixture.
///
/// # Panics
/// On a failure that can only be a defect in this file's own declared values —
/// an unwired tokenizer, or a model/embedder mismatch.
pub(crate) fn content_embedding_runtime() -> ContentEmbeddingRuntime {
    counted_runtime(MODEL, dimension()).0
}

/// Count batches at the same point where the client would post each request.
pub(crate) fn counted_runtime(
    model: &str,
    width: NonZeroU32,
) -> (ContentEmbeddingRuntime, Arc<std::sync::atomic::AtomicUsize>) {
    counted_declared(model, width, 8_192, FallbackPolicy::Reject)
}

fn counted_declared(
    model: &str,
    width: NonZeroU32,
    max_input_tokens: usize,
    fallback: FallbackPolicy,
) -> (ContentEmbeddingRuntime, Arc<std::sync::atomic::AtomicUsize>) {
    let (embedder, calls) = hylla_ingest::testing::counting_fixed_embedder(
        model,
        vec![LOOPBACK_COMPONENT; width.get() as usize],
    );
    (
        declared_runtime(embedder, model, width, max_input_tokens, fallback),
        calls,
    )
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
    counted_declared(MODEL, dimension(), max_input_tokens, FallbackPolicy::Split).0
}

/// A `reject`-policy runtime capped at `max_input_tokens` that carries no
/// split size of its own, so an ingest cuts at its shipped size and a piece
/// still over this cap meets the refusal.
///
/// # Panics
/// On a failure that can only be a defect in this file's own declared values.
pub(crate) fn rejecting_content_embedding_runtime(
    max_input_tokens: usize,
) -> ContentEmbeddingRuntime {
    counted_declared(MODEL, dimension(), max_input_tokens, FallbackPolicy::Reject).0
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
    let runtime = runtime_at(
        &format!("{base}/v1"),
        model,
        width,
        max_input_tokens,
        fallback,
    );
    (runtime, requests)
}

/// A runtime whose model route is a closed loopback port: every embed fails as
/// a model server that is down.
pub(crate) fn unreachable_runtime() -> ContentEmbeddingRuntime {
    runtime_at(
        "http://127.0.0.1:1/v1",
        "hylla-mcp-unreachable-model",
        dimension(),
        8_192,
        FallbackPolicy::Reject,
    )
}

/// A runtime holding Hylla's own embedding client aimed at `base`.
fn runtime_at(
    base: &str,
    model: &str,
    width: NonZeroU32,
    max_input_tokens: usize,
    fallback: FallbackPolicy,
) -> ContentEmbeddingRuntime {
    let embedder = hylla_llm::OpenAiCompat::bounded(
        base,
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
    declared_runtime(embedder, model, width, max_input_tokens, fallback)
}

fn declared_runtime(
    embedder: hylla_llm::BoundedEmbedder,
    model: &str,
    width: NonZeroU32,
    max_input_tokens: usize,
    fallback: FallbackPolicy,
) -> ContentEmbeddingRuntime {
    ContentEmbeddingRuntime::new(
        embedder,
        GuardConfig {
            max_input_tokens,
            margin: 0,
            batch: one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("wired tokenizer"),
        model,
        width,
        fallback,
    )
    .expect("embedding runtime values are self-consistent")
}

/// Every component of a [`loopback_runtime`] vector, as the loopback model
/// answers it.
pub(crate) const LOOPBACK_COMPONENT: f32 = 0.5;

/// One fault [`Faulty`] injects into a row stream.
pub(crate) enum RowFault {
    /// The read refuses as a read-only view refusing `method`, before the store is read.
    Refuse(&'static str),
    /// Every row arrives twice: a shape the real adapter cannot mint through `apply`.
    Double,
}

/// A REAL store with one injected fault. Every [`hylla_storage::Storage`] method forwards to
/// `inner`; only the call a field names behaves otherwise, so a guard is proven against the
/// adapter's own answers everywhere else. Each test using it names the real-path test of the
/// same code. It is a fault injector, not a stand-in: each fault is one the real adapter
/// cannot be made to produce on demand, and nothing else about the store is replaced.
pub(crate) struct Faulty {
    pub(crate) inner: Arc<dyn Storage>,
    pub(crate) nodes: Option<RowFault>,
    /// Holds an addressed work write after every read of its caller and before the adapter admits
    /// it, the one gap a second writer's change cannot be timed into from outside the process.
    pub(crate) addressed_gate: Option<Arc<AddressedGate>>,
    /// A rival's call, run once at the next `high_water` read, before the caller's pin.
    pub(crate) at_high_water: OneShot,
    /// A rival's call, run once as `high_water` next returns, above the caller's new pin.
    pub(crate) after_high_water: OneShot,
    /// Finalization can race the diagnosis of an unpublished vector index.
    pub(crate) before_ingest_state: OneShot,
    /// A rival's call, run once as a card facts or column order read next returns.
    pub(crate) after_card_facts: OneShot,
    /// A rival's call, run once before the next receipt table stamp reaches the adapter: on a
    /// Compact file that write reads no high-water mark this wrapper could hold it at.
    pub(crate) before_receipt_stamp: OneShot,
    /// While set, every receipt write, a Legacy receipt batch or a Compact table stamp, is
    /// refused as a read-only view refusing it, before the store is written.
    pub(crate) refuse_receipt_writes: std::sync::atomic::AtomicBool,
    /// The refusal the next receipt writes, a Legacy receipt batch or a Compact table stamp,
    /// meet before the store is written; `None` refuses none.
    pub(crate) receipt_refusal: std::sync::Mutex<Option<ReceiptRefusal>>,
    /// Receipt writes that reached this wrapper, refused or not.
    pub(crate) receipt_writes: std::sync::atomic::AtomicUsize,
    /// While set, every read of the rows a write closed after a snapshot is refused as a
    /// read-only view refusing it, before the store is read.
    pub(crate) refuse_closed_reads: std::sync::atomic::AtomicBool,
    /// Reads of closed rows refused while that is set.
    pub(crate) closed_reads_refused: std::sync::atomic::AtomicUsize,
    /// Reads of the whole work graph or every card's body: they cost the whole board.
    pub(crate) bulk_reads: std::sync::atomic::AtomicUsize,
    /// Column order reads (`work_card_orders_in`), each of every card in its columns.
    pub(crate) order_reads: std::sync::atomic::AtomicUsize,
    /// Card facts statements (`work_card_facts_of`), however many cards each names.
    pub(crate) facts_reads: std::sync::atomic::AtomicUsize,
    /// Row-by-id statements (`nodes_by_ids_at`), however many ids each names.
    pub(crate) id_reads: std::sync::atomic::AtomicUsize,
    /// Requests for one selected payload row expose repeated hydration without unrelated reads.
    pub(crate) tracked_node_reads: std::sync::Mutex<Option<(NodeId, usize)>>,
    /// A writer at one selected payload read can change settings between pending batches.
    pub(crate) before_selected_node:
        std::sync::Mutex<Option<(NodeId, futures::future::BoxFuture<'static, ()>)>>,
}

/// A call armed by a test, taken by the first read that reaches it, never by its own reads.
pub(crate) type OneShot = std::sync::Mutex<Option<futures::future::BoxFuture<'static, ()>>>;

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
            addressed_gate: None,
            at_high_water: std::sync::Mutex::new(None),
            after_high_water: std::sync::Mutex::new(None),
            before_ingest_state: std::sync::Mutex::new(None),
            after_card_facts: std::sync::Mutex::new(None),
            before_receipt_stamp: std::sync::Mutex::new(None),
            refuse_receipt_writes: std::sync::atomic::AtomicBool::new(false),
            receipt_refusal: std::sync::Mutex::new(None),
            receipt_writes: std::sync::atomic::AtomicUsize::new(0),
            refuse_closed_reads: std::sync::atomic::AtomicBool::new(false),
            closed_reads_refused: std::sync::atomic::AtomicUsize::new(0),
            bulk_reads: std::sync::atomic::AtomicUsize::new(0),
            order_reads: std::sync::atomic::AtomicUsize::new(0),
            facts_reads: std::sync::atomic::AtomicUsize::new(0),
            id_reads: std::sync::atomic::AtomicUsize::new(0),
            tracked_node_reads: std::sync::Mutex::new(None),
            before_selected_node: std::sync::Mutex::new(None),
        }
    }

    /// The refusal armed for the receipt write reaching this wrapper now, if one is; counts
    /// the write either way.
    fn receipt_refused(&self) -> Option<StorageError> {
        self.receipt_writes.fetch_add(1, SeqCst);
        let mut armed = self
            .receipt_refusal
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let refusal = armed.as_mut()?;
        let error = (refusal.error)();
        let spent = if refusal.left == usize::MAX {
            false
        } else {
            refusal.left = refusal.left.saturating_sub(1);
            refusal.left == 0
        };
        if spent {
            *armed = None;
        }
        Some(error)
    }
}

/// What [`Faulty::receipt_refusal`] refuses receipt writes with.
pub(crate) struct ReceiptRefusal {
    /// How many writes are refused, at least one; `usize::MAX` refuses every one.
    pub(crate) left: usize,
    /// Makes the error each refused write returns.
    pub(crate) error: Box<dyn Fn() -> StorageError + Send>,
}

/// Where [`Faulty`] holds an addressed write. Disarmed it only forwards, so a fixture's writes
/// pass; counted reaches show a route that never came here as a wrong path, not a refused write.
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

    fn board_format(&self) -> Option<hylla_storage::BoardFormat> {
        self.inner.board_format()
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

    async fn ingest_is_applied(&self, r: &ArtifactRef) -> Result<bool, StorageError> {
        run_one_shot(&self.before_ingest_state).await;
        self.inner.ingest_is_applied(r).await
    }

    async fn artifact_mutation_epoch(&self, r: &ArtifactRef) -> Result<u64, StorageError> {
        self.inner.artifact_mutation_epoch(r).await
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

    async fn get_node_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Node, StorageError> {
        self.inner.get_node_at(scope, id, at).await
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
        self.facts_reads.fetch_add(1, SeqCst);
        let facts = self.inner.work_card_facts_of(scope, cards, at).await;
        run_one_shot(&self.after_card_facts).await;
        facts
    }

    async fn work_card_orders_in(
        &self,
        scope: &Scope,
        columns: &[String],
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardOrder>, StorageError> {
        // A column's order read is the facts read a move takes of its column.
        self.order_reads.fetch_add(1, SeqCst);
        let orders = self.inner.work_card_orders_in(scope, columns, at).await;
        run_one_shot(&self.after_card_facts).await;
        orders
    }

    async fn work_card_places(
        &self,
        scope: &Scope,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, StorageError> {
        self.inner.work_card_places(scope, at).await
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
        self.id_reads.fetch_add(1, SeqCst);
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

    fn node_labels_by_ids(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        snapshot: Option<hylla_model::SnapshotPredicate>,
    ) -> BoxStream<'_, Result<hylla_storage::NodeLabelRow, StorageError>> {
        faulted(
            self.inner.node_labels_by_ids(scope, ids, snapshot),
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
        if self.refuse_receipt_writes.load(SeqCst) {
            return Err(StorageError::ReadOnlyView {
                method: "apply_work_receipts_forward",
            });
        }
        if let Some(error) = self.receipt_refused() {
            return Err(error);
        }
        self.inner
            .apply_work_receipts_forward(cs, expect, routes)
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

    async fn stamp_work_receipts(
        &self,
        scope: &Scope,
        stamps: &[hylla_storage::WorkReceiptStamp],
    ) -> Result<hylla_storage::WorkReceiptStamped, StorageError> {
        run_one_shot(&self.before_receipt_stamp).await;
        if self.refuse_receipt_writes.load(SeqCst) {
            return Err(StorageError::ReadOnlyView {
                method: "stamp_work_receipts",
            });
        }
        if let Some(error) = self.receipt_refused() {
            return Err(error);
        }
        self.inner.stamp_work_receipts(scope, stamps).await
    }

    fn work_receipts_of_items(
        &self,
        scope: &Scope,
        items: &[NodeId],
    ) -> BoxStream<'_, Result<hylla_storage::WorkReceiptRow, StorageError>> {
        self.inner.work_receipts_of_items(scope, items)
    }

    fn work_receipts_of_recipients(
        &self,
        scope: &Scope,
        recipients: &[String],
    ) -> BoxStream<'_, Result<hylla_storage::WorkReceiptRow, StorageError>> {
        self.inner.work_receipts_of_recipients(scope, recipients)
    }

    fn work_receipts_changed_since(
        &self,
        scope: &Scope,
        since: Snapshot,
    ) -> BoxStream<'_, Result<hylla_storage::WorkReceiptRow, StorageError>> {
        self.inner.work_receipts_changed_since(scope, since)
    }

    async fn work_changes_since(
        &self,
        scope: &Scope,
        recipients: &[String],
        since: Snapshot,
        limit: std::num::NonZeroU32,
    ) -> Result<hylla_storage::WorkChanges, StorageError> {
        self.inner
            .work_changes_since(scope, recipients, since, limit)
            .await
    }

    async fn lean_board_write(
        &self,
        scope: &Scope,
        write: &hylla_storage::LeanBoardWrite,
    ) -> Result<hylla_storage::LeanBoardWritten, StorageError> {
        self.inner.lean_board_write(scope, write).await
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        if q.kinds.is_empty() || q.kinds.iter().any(|kind| kind == "work.card") {
            self.bulk_reads
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        if self.refuse_closed_reads.load(SeqCst)
            && matches!(
                q.snapshot,
                Some(hylla_model::SnapshotPredicate::ClosedAfter(_))
            )
        {
            self.closed_reads_refused.fetch_add(1, SeqCst);
            return Box::pin(futures::stream::iter([Err(StorageError::ReadOnlyView {
                method: "nodes",
            })]));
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

    fn edges_without_calls(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        if q.from.is_none() && q.to.is_none() {
            self.bulk_reads
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.inner.edges_without_calls(q)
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

    async fn latest_open_snapshot(&self, scope: &Scope) -> Result<i64, StorageError> {
        self.inner.latest_open_snapshot(scope).await
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        self.inner.graph_head(scope).await
    }

    async fn visit_graph(
        &self,
        artifact: &ArtifactRef,
        at: Snapshot,
        visitor: Arc<dyn hylla_storage::GraphVisitor>,
    ) -> Result<(), StorageError> {
        self.inner.visit_graph(artifact, at, visitor).await
    }

    async fn node_counts(
        &self,
        q: NodeQuery,
    ) -> Result<Vec<hylla_storage::NodeKindCount>, StorageError> {
        self.inner.node_counts(q).await
    }

    async fn edge_counts(
        &self,
        q: EdgeQuery,
    ) -> Result<Vec<hylla_storage::EdgeLabelCount>, StorageError> {
        self.inner.edge_counts(q).await
    }

    // The graph reads select the same rows as `nodes`/`edges`, so they meet the
    // same faults, refusals and bulk count: a caller cannot dodge a guard by
    // reading the narrow columns instead.
    fn graph_nodes(
        &self,
        q: NodeQuery,
    ) -> BoxStream<'_, Result<hylla_storage::GraphNodeRow, StorageError>> {
        if q.kinds.is_empty() || q.kinds.iter().any(|kind| kind == "work.card") {
            self.bulk_reads
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        if self.refuse_closed_reads.load(SeqCst)
            && matches!(
                q.snapshot,
                Some(hylla_model::SnapshotPredicate::ClosedAfter(_))
            )
        {
            self.closed_reads_refused.fetch_add(1, SeqCst);
            return Box::pin(futures::stream::iter([Err(StorageError::ReadOnlyView {
                method: "graph_nodes",
            })]));
        }
        faulted(self.inner.graph_nodes(q), self.nodes.as_ref())
    }

    fn graph_edges(
        &self,
        q: EdgeQuery,
    ) -> BoxStream<'_, Result<hylla_storage::GraphEdgeRow, StorageError>> {
        if q.from.is_none() && q.to.is_none() {
            self.bulk_reads
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.inner.graph_edges(q)
    }

    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        run_one_shot(&self.at_high_water).await;
        let pin = self.inner.high_water(scope).await;
        run_one_shot(&self.after_high_water).await;
        pin
    }

    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.inner.search(q).await
    }

    async fn keyword_prefix_ids(
        &self,
        scope: &Scope,
        prefix: &str,
        at: Snapshot,
    ) -> Result<Vec<NodeId>, StorageError> {
        self.inner.keyword_prefix_ids(scope, prefix, at).await
    }

    async fn keyword_terms_at(
        &self,
        scope: &Scope,
        words: &[String],
        prefix: Option<&str>,
        at: Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, StorageError> {
        self.inner.keyword_terms_at(scope, words, prefix, at).await
    }

    async fn keyword_hits_of(
        &self,
        q: SearchQuery,
        rows: &[NodeId],
    ) -> Result<Vec<SearchHit>, StorageError> {
        self.inner.keyword_hits_of(q, rows).await
    }

    async fn keyword_terms_of(
        &self,
        scope: &Scope,
        words: &[String],
        rows: &[NodeId],
        at: Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, StorageError> {
        self.inner.keyword_terms_of(scope, words, rows, at).await
    }

    async fn work_entry_hits(
        &self,
        scope: &Scope,
        whole: &[String],
        prefix: Option<&str>,
        at: Snapshot,
        offered: std::sync::Arc<std::collections::HashSet<hylla_model::NodeId>>,
        want: u32,
        skip: u64,
    ) -> Result<hylla_storage::WorkEntryWalk, StorageError> {
        self.inner
            .work_entry_hits(scope, whole, prefix, at, offered, want, skip)
            .await
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.inner.vector()
    }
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
        position: None,
    };
    store
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact.clone()),
            nodes: vec![node.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .expect("real Work row");
    let declaration = hylla_storage::WorkEmbeddingDeclarationId::parse("b".repeat(64)).unwrap();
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
            expected_snapshot_start: node.version.snapshot_start,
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
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
            hylla_storage_sqlite::StoreRole::Work,
        )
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

    /// The graph reads meet the faults, refusals and bulk count `nodes` and
    /// `edges` meet, so a guard proven with this wrapper holds for them too.
    #[tokio::test]
    async fn the_fault_wrapper_guards_the_graph_reads_as_the_row_reads() {
        use futures::TryStreamExt;
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let mut faulty = Faulty::over(Arc::new(storage));

        let _: Vec<_> = faulty
            .graph_nodes(NodeQuery::default())
            .try_collect()
            .await
            .expect("an empty store answers");
        let _: Vec<_> = faulty
            .graph_edges(EdgeQuery::default())
            .try_collect()
            .await
            .expect("an empty store answers");
        assert_eq!(
            faulty.bulk_reads.load(SeqCst),
            2,
            "both whole-graph reads count"
        );

        faulty.refuse_closed_reads.store(true, SeqCst);
        let closed: Result<Vec<_>, _> = faulty
            .graph_nodes(NodeQuery {
                snapshot: Some(hylla_model::SnapshotPredicate::ClosedAfter(Snapshot::new(
                    1,
                ))),
                ..NodeQuery::default()
            })
            .try_collect()
            .await;
        assert!(
            matches!(
                closed,
                Err(StorageError::ReadOnlyView {
                    method: "graph_nodes"
                })
            ),
            "{closed:?}"
        );
        assert_eq!(faulty.closed_reads_refused.load(SeqCst), 1);

        faulty.nodes = Some(RowFault::Refuse("nodes"));
        let refused: Result<Vec<_>, _> =
            faulty.graph_nodes(NodeQuery::default()).try_collect().await;
        assert!(
            matches!(refused, Err(StorageError::ReadOnlyView { method: "nodes" })),
            "{refused:?}"
        );
    }

    #[test]
    fn counted_embeddings_keep_the_callers_cap_and_fallback() {
        for (runtime, expected) in [
            (
                splitting_content_embedding_runtime(37),
                ContentFallback::Split,
            ),
            (
                rejecting_content_embedding_runtime(37),
                ContentFallback::Reject,
            ),
        ] {
            assert_eq!(runtime.guard().effective_cap(), 37);
            assert_eq!(runtime.fallback(), expected);
        }
    }

    #[tokio::test]
    async fn counted_embeddings_match_the_recorded_mcp_echo_batches() {
        // fixture_server::write_echo_reply sent one row of 0.5 per input.
        // One POST carried the whole batch, not one request per text.
        let (runtime, requests) = counted_runtime("probe", dimension());
        assert_eq!(runtime.model(), "probe");
        assert_eq!(requests.load(SeqCst), 0);
        let mut guard = *runtime.guard();
        guard.batch.max_batch_items = NonZeroUsize::new(2);
        let rows = hylla_llm::guard_embed(
            runtime.embedder().as_ref(),
            &["alpha", "", "β"],
            &guard,
            |text| runtime.token_counter().count(text),
        )
        .await
        .unwrap();
        assert_eq!(
            rows,
            [(); 3].map(|()| hylla_llm::EmbedOutcome::Embedded(vec![0.5; 8]))
        );
        assert_eq!(requests.load(SeqCst), 2);
    }

    #[tokio::test]
    async fn content_embedding_runtime_embeds_over_the_wire_at_the_declared_width() {
        let (runtime, _) = loopback_runtime(MODEL, dimension());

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
        let (runtime, _) = loopback_declared(MODEL, dimension(), 37, FallbackPolicy::Split);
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
