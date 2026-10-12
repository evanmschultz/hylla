//! Deterministic preparation, guarded outcome lowering, and runtime binding for
//! structural content embeddings.
//!
//! The planner applies the model-owned structural eligibility predicate, and
//! the resolver turns only exact locator spans into UTF-8 inputs after
//! rechecking bage raw/region anchors. Guarded provider outcomes then lower
//! all-or-nothing into exact CAS-anchored storage writes and value-only fallback
//! evidence. The pipeline owns execution and persistence ordering; this module
//! keeps each intermediate value unable to fabricate text, silently truncate,
//! or file a vector under drifted source bytes.

use std::{
    collections::BTreeMap,
    fmt, io,
    num::{NonZeroU32, NonZeroUsize},
    sync::Arc,
};

use bage::{
    hashing::{XxHasher, raw_hash},
    region::hash_region,
};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_llm::{
    BoundedEmbedder, EmbedOutcome, Embedder, GuardConfig, TokenCounter,
    fallback::{
        FallbackAction, FallbackEvent, FallbackField, FallbackMatrixError, FallbackPolicy,
        resolve_fallback,
    },
};
use hylla_model::node::SOURCE_FILE_KIND;
use hylla_model::{
    EmbeddingEligibility, EmbeddingIneligibleReason, HashHex, Locator, Node, NodeCore, NodeId,
    Scope, Snapshot, UnitClass, UnitRuleError, UnitRules, declared_spelling,
};
use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite};

use crate::report::LanguageEmbeddingRule;
use crate::split::{SplitSize, SplitSizeError};
use smol_str::SmolStr;
use thiserror::Error;

/// Whether the selected storage/model route can accept vectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbeddingCapability {
    /// No vector capability is configured. Planning intentionally inspects no
    /// node payload and emits no filesystem request.
    Vectorless,
    /// Vectors are configured at this non-zero width.
    Configured {
        /// The configured vector width.
        dim: NonZeroU32,
    },
}

/// The immutable identity supplied to a later provider/persistence lowering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddingTarget {
    node_id: NodeId,
    version_start: Snapshot,
    content_fingerprint: HashHex,
}

impl EmbeddingTarget {
    /// Exact graph-node identity, never a display-name substitute.
    #[must_use]
    pub fn node_id(&self) -> &NodeId {
        &self.node_id
    }

    /// Exact lineage start used by the later write guard.
    #[must_use]
    pub fn version_start(&self) -> Snapshot {
        self.version_start
    }

    /// Content-defining CAS fingerprint from the planned node.
    #[must_use]
    pub fn content_fingerprint(&self) -> &HashHex {
        &self.content_fingerprint
    }
}

/// An exact source-span request needed for a locator-only eligible node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddingReadRequest {
    target: EmbeddingTarget,
    path: Utf8PathBuf,
    start_byte: u64,
    end_byte: u64,
    expected_raw_hash: HashHex,
    expected_region_hash: HashHex,
}

impl EmbeddingReadRequest {
    /// Target which will receive this exact source span.
    #[must_use]
    pub fn target(&self) -> &EmbeddingTarget {
        &self.target
    }

    /// Source path to read once for all requests sharing it.
    #[must_use]
    pub fn path(&self) -> &Utf8Path {
        &self.path
    }

    /// Inclusive source byte offset.
    #[must_use]
    pub fn start_byte(&self) -> u64 {
        self.start_byte
    }

    /// Exclusive source byte offset.
    #[must_use]
    pub fn end_byte(&self) -> u64 {
        self.end_byte
    }

    /// Expected bage raw hash for the complete file.
    #[must_use]
    pub fn expected_raw_hash(&self) -> &HashHex {
        &self.expected_raw_hash
    }

    /// Expected bage region hash for this exact span.
    #[must_use]
    pub fn expected_region_hash(&self) -> &HashHex {
        &self.expected_region_hash
    }
}

/// A structural omission that never enters a provider batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IneligibleEmbedding {
    node_id: NodeId,
    reason: EmbeddingIneligibleReason,
}

impl IneligibleEmbedding {
    /// Omitted node identity.
    #[must_use]
    pub fn node_id(&self) -> &NodeId {
        &self.node_id
    }

    /// Model-owned structural reason for the omission.
    #[must_use]
    pub fn reason(&self) -> EmbeddingIneligibleReason {
        self.reason
    }
}

/// A locator span that was validly anchored but was not UTF-8 text.
#[derive(Clone, PartialEq, Eq)]
pub struct InvalidUtf8Embedding {
    target: EmbeddingTarget,
    path: Utf8PathBuf,
    start_byte: u64,
    end_byte: u64,
    valid_up_to: usize,
    error_len: Option<usize>,
}

impl InvalidUtf8Embedding {
    /// Target omitted from the provider batch without lossy decoding.
    #[must_use]
    pub fn target(&self) -> &EmbeddingTarget {
        &self.target
    }

    /// Source path whose exact anchored range failed UTF-8 decoding.
    #[must_use]
    pub fn path(&self) -> &Utf8Path {
        &self.path
    }

    /// Inclusive source byte offset of the invalid span.
    #[must_use]
    pub fn start_byte(&self) -> u64 {
        self.start_byte
    }

    /// Exclusive source byte offset of the invalid span.
    #[must_use]
    pub fn end_byte(&self) -> u64 {
        self.end_byte
    }

    /// Number of valid UTF-8 bytes at the start of the exact span.
    #[must_use]
    pub fn valid_up_to(&self) -> usize {
        self.valid_up_to
    }

    /// Length of the malformed byte sequence when it is known.
    #[must_use]
    pub fn error_len(&self) -> Option<usize> {
        self.error_len
    }
}

impl fmt::Debug for InvalidUtf8Embedding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InvalidUtf8Embedding")
            .field("target", &self.target)
            .field("path", &self.path)
            .field("start_byte", &self.start_byte)
            .field("end_byte", &self.end_byte)
            .field("valid_up_to", &self.valid_up_to)
            .field("error_len", &self.error_len)
            .finish()
    }
}

/// Stable plan output before any filesystem access.
#[derive(Clone, PartialEq, Eq)]
pub enum EmbeddingPlan {
    /// Capability is absent: no eligibility scan, payload clone, or read plan.
    Vectorless {
        /// Number of supplied nodes, reported without inspecting their payload.
        nodes_seen: usize,
    },
    /// Capability is configured and an exact read/prepare plan is ready.
    Ready(EmbeddingReadPlan),
}

impl fmt::Debug for EmbeddingPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vectorless { nodes_seen } => f
                .debug_struct("EmbeddingPlan::Vectorless")
                .field("nodes_seen", nodes_seen)
                .finish(),
            Self::Ready(plan) => f.debug_tuple("EmbeddingPlan::Ready").field(plan).finish(),
        }
    }
}

/// Configured-capability plan containing direct content and exact reads.
#[derive(Clone, PartialEq, Eq)]
pub struct EmbeddingReadPlan {
    dimension: NonZeroU32,
    scope: Scope,
    nodes_seen: usize,
    eligible_count: usize,
    ineligible: Vec<IneligibleEmbedding>,
    entries: Vec<PlannedEmbedding>,
}

impl EmbeddingReadPlan {
    /// Configured vector width.
    #[must_use]
    pub fn dimension(&self) -> NonZeroU32 {
        self.dimension
    }

    /// Required scope shared by every planned node.
    #[must_use]
    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    /// Number of supplied nodes, including structural omissions.
    #[must_use]
    pub fn nodes_seen(&self) -> usize {
        self.nodes_seen
    }

    /// Number of structurally eligible nodes before UTF-8 resolution.
    #[must_use]
    pub fn eligible_count(&self) -> usize {
        self.eligible_count
    }

    /// Typed structural omissions in canonical `NodeId` order.
    #[must_use]
    pub fn ineligible(&self) -> &[IneligibleEmbedding] {
        &self.ineligible
    }

    /// Locator-only requests in canonical target order.
    pub fn read_requests(&self) -> impl Iterator<Item = &EmbeddingReadRequest> {
        self.entries.iter().filter_map(|entry| match entry {
            PlannedEmbedding::Locator(request) => Some(request),
            PlannedEmbedding::Direct { .. } => None,
        })
    }
}

impl fmt::Debug for EmbeddingReadPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let direct_count = self
            .entries
            .iter()
            .filter(|entry| matches!(entry, PlannedEmbedding::Direct { .. }))
            .count();
        let read_requests: Vec<&EmbeddingReadRequest> = self.read_requests().collect();
        f.debug_struct("EmbeddingReadPlan")
            .field("dimension", &self.dimension)
            .field("scope", &self.scope)
            .field("nodes_seen", &self.nodes_seen)
            .field("eligible_count", &self.eligible_count)
            .field("ineligible_count", &self.ineligible.len())
            .field("direct_count", &direct_count)
            .field("read_requests", &read_requests)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PlannedEmbedding {
    Direct {
        target: EmbeddingTarget,
        text: String,
    },
    Locator(EmbeddingReadRequest),
}

impl PlannedEmbedding {
    fn target(&self) -> &EmbeddingTarget {
        match self {
            Self::Direct { target, .. } | Self::Locator(EmbeddingReadRequest { target, .. }) => {
                target
            }
        }
    }
}

/// Provider-ready UTF-8 input. Its source bytes are intentionally private.
#[derive(Clone, PartialEq, Eq)]
pub struct PreparedEmbeddingInput {
    target: EmbeddingTarget,
    text: String,
}

impl PreparedEmbeddingInput {
    /// Exact target for a later provider outcome.
    #[must_use]
    pub fn target(&self) -> &EmbeddingTarget {
        &self.target
    }

    /// Exact UTF-8 text; no trimming, normalization, or fallback occurred.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }
}

impl fmt::Debug for PreparedEmbeddingInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreparedEmbeddingInput")
            .field("target", &self.target)
            .field("text_len", &self.text.len())
            .finish()
    }
}

/// Counts and typed non-provider outcomes derived from a completed preparation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddingPreparationReport {
    nodes_seen: usize,
    eligible_count: usize,
    ineligible: Vec<IneligibleEmbedding>,
    invalid_utf8: Vec<InvalidUtf8Embedding>,
}

impl EmbeddingPreparationReport {
    /// Supplied-node count, including structural omissions.
    #[must_use]
    pub fn nodes_seen(&self) -> usize {
        self.nodes_seen
    }

    /// Structurally eligible count before UTF-8 resolution.
    #[must_use]
    pub fn eligible_count(&self) -> usize {
        self.eligible_count
    }

    /// Number omitted before provider dispatch, including resolved blank spans.
    #[must_use]
    pub fn ineligible_count(&self) -> usize {
        self.ineligible.len()
    }

    /// Number whose exact locator bytes were not valid UTF-8.
    #[must_use]
    pub fn invalid_utf8_count(&self) -> usize {
        self.invalid_utf8.len()
    }

    /// Number actually ready for a provider, derived from all reported omissions.
    #[must_use]
    pub fn prepared_count(&self) -> usize {
        self.nodes_seen
            .checked_sub(self.ineligible.len() + self.invalid_utf8.len())
            .expect("preparation outcomes partition supplied nodes")
    }

    /// Typed structural omissions in canonical `NodeId` order.
    #[must_use]
    pub fn ineligible(&self) -> &[IneligibleEmbedding] {
        &self.ineligible
    }

    /// Typed UTF-8 omissions in canonical `NodeId` order.
    #[must_use]
    pub fn invalid_utf8(&self) -> &[InvalidUtf8Embedding] {
        &self.invalid_utf8
    }
}

/// Inputs and report produced without contacting a provider or storage.
#[derive(Clone, PartialEq, Eq)]
pub struct PreparedEmbeddingBatch {
    scope: Scope,
    dimension: NonZeroU32,
    inputs: Vec<PreparedEmbeddingInput>,
    report: EmbeddingPreparationReport,
}

impl PreparedEmbeddingBatch {
    /// Scope inherited unchanged from the consumed configured plan.
    #[must_use]
    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    /// Vector width inherited unchanged from the consumed configured plan.
    #[must_use]
    pub fn dimension(&self) -> NonZeroU32 {
        self.dimension
    }

    /// Provider-ready inputs in canonical `NodeId` order.
    #[must_use]
    pub fn inputs(&self) -> &[PreparedEmbeddingInput] {
        &self.inputs
    }

    /// Derived preparation counts and typed omissions.
    #[must_use]
    pub fn report(&self) -> &EmbeddingPreparationReport {
        &self.report
    }
}

impl fmt::Debug for PreparedEmbeddingBatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreparedEmbeddingBatch")
            .field("scope", &self.scope)
            .field("dimension", &self.dimension)
            .field("inputs", &self.inputs)
            .field("report", &self.report)
            .finish()
    }
}

/// Content-phase fallback actions that survived the §6.3.2.3 policy matrix.
///
/// Raw content may be split or terminally rejected; `resummarize` is rejected
/// at policy validation rather than silently coerced during lowering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentFallback {
    /// Defer the complete batch to the structural node-split operation.
    Split,
    /// Persist terminal over-cap rejections with embedded siblings.
    Reject,
}

impl ContentFallback {
    pub(crate) fn policy_token(self) -> &'static str {
        match self {
            Self::Split => FallbackPolicy::Split.as_str(),
            Self::Reject => FallbackPolicy::Reject.as_str(),
        }
    }

    pub(crate) fn action(self) -> FallbackAction {
        match self {
            Self::Split => FallbackAction::Split,
            Self::Reject => FallbackAction::Reject,
        }
    }
}

/// Validate a configured fallback specifically for raw content embeddings.
///
/// This intentionally delegates phase validity to the shared matrix, so a
/// content `resummarize` policy remains a typed error before lowering begins.
pub fn validate_content_fallback(
    policy: FallbackPolicy,
) -> Result<ContentFallback, FallbackMatrixError> {
    match resolve_fallback(FallbackField::Content, policy.as_str(), 1)? {
        FallbackAction::Split => Ok(ContentFallback::Split),
        FallbackAction::Reject => Ok(ContentFallback::Reject),
        FallbackAction::Resummarize { .. } => {
            unreachable!("the content fallback matrix excludes resummarize")
        }
    }
}

/// Immutable, validated dependencies for a content-embedding execution stage.
///
/// Construction binds one configured model string to the injected embedder's
/// exact model identity, validates the content-only fallback matrix, and keeps
/// the configured vector width available before any provider or storage work.
/// This carrier deliberately performs no embedding, I/O, configuration lookup,
/// or persistence; a later execution unit consumes these already-validated
/// dependencies.
///
/// TIMEOUT BOUNDING IS TYPE-LEVEL, NOT GREP-LEVEL: the field is a
/// [`BoundedEmbedder`], whose ctor is crate-private to `hylla-llm`, so an
/// unbounded `Arc<dyn Embedder>` has NO path into this carrier (HYLLA §8 —
/// outbound HTTP always sets `timeout` + `connect_timeout`). An allowlist scan
/// is one-shot and evadable; the compiler is neither.
///
/// `Clone` because one resolved runtime is handed to several ingest call sites
/// (server state, per-request pipelines) — cloning shares the same `Arc`'d
/// embedder, so it can never mean a SECOND, differently-declared provider.
#[derive(Clone)]
pub struct ContentEmbeddingRuntime {
    embedder: BoundedEmbedder,
    guard: GuardConfig,
    token_counter: TokenCounter,
    model: String,
    dimension: NonZeroU32,
    fallback: ContentFallback,
    split_size: Option<SplitSize>,
}

/// Content-embedding runtime construction failures.
///
/// Model and fallback failures stay typed so callers never infer authority from
/// a display string or silently replace an invalid content policy.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum EmbeddingRuntimeError {
    /// The configured content-embedding model identity was absent.
    #[error("content embedding model id must not be blank")]
    BlankModel,
    /// The configured model was not the exact model exposed by the injected
    /// embedder, so an independently selected threshold/model cannot proceed.
    #[error(
        "content embedding model id `{configured_model}` does not match injected embedder model `{embedder_model}`"
    )]
    ModelMismatch {
        /// Configured model string supplied to [`ContentEmbeddingRuntime::new`].
        configured_model: String,
        /// Exact model identity returned by [`Embedder::model_id`].
        embedder_model: String,
    },
    /// The shared fallback matrix rejected the configured content policy.
    #[error("invalid content embedding fallback: {0}")]
    Fallback(#[from] FallbackMatrixError),
}

impl ContentEmbeddingRuntime {
    /// Bind validated, immutable content-embedding dependencies.
    ///
    /// The model must be nonblank and byte-identical to `embedder.model_id()`.
    /// Content `resummarize` is rejected by [`validate_content_fallback`] and
    /// retained as its original [`FallbackMatrixError`] source. No provider,
    /// configuration, filesystem, network, or storage operation occurs here.
    ///
    /// The [`BoundedEmbedder`] parameter is the enforcement point: callers
    /// CANNOT pass a raw `Arc<dyn Embedder>` — it does not coerce, and the
    /// wrapper is unforgeable outside `hylla-llm`'s timeout-setting ctors.
    pub fn new(
        embedder: BoundedEmbedder,
        guard: GuardConfig,
        token_counter: TokenCounter,
        model: impl Into<String>,
        dimension: NonZeroU32,
        fallback: FallbackPolicy,
    ) -> Result<Self, EmbeddingRuntimeError> {
        let model = model.into();
        if model.trim().is_empty() {
            return Err(EmbeddingRuntimeError::BlankModel);
        }
        let embedder_model = embedder.as_arc().model_id().to_owned();
        if model != embedder_model {
            return Err(EmbeddingRuntimeError::ModelMismatch {
                configured_model: model,
                embedder_model,
            });
        }
        let fallback = validate_content_fallback(fallback)?;
        Ok(Self {
            embedder,
            guard,
            token_counter,
            model,
            dimension,
            fallback,
            split_size: None,
        })
    }

    /// Binds the declared content-split size every ingest through this runtime
    /// splits at, checked against THIS model's cap so a size no piece could
    /// ever be embedded at fails here, before any walk or write.
    ///
    /// Carried on the runtime because every ingest host already resolves one,
    /// and the cap it must fit belongs to the same declaration.
    ///
    /// # Errors
    /// [`SplitSizeError::AboveModelCap`] when the size exceeds the guard's
    /// effective token cap.
    pub fn with_split_size(mut self, chars: NonZeroUsize) -> Result<Self, SplitSizeError> {
        let cap = u64::try_from(self.guard.effective_cap()).unwrap_or(u64::MAX);
        self.split_size = Some(SplitSize::checked_against_cap(chars, cap)?);
        Ok(self)
    }

    /// The declared split size this runtime carries; `None` when none was
    /// bound, which leaves an over-cap unit to the declared fallback.
    #[must_use]
    pub fn split_size(&self) -> Option<SplitSize> {
        self.split_size
    }

    /// The exact injected embedder; callers cannot replace it after validation.
    ///
    /// Still `&Arc<dyn Embedder>`: reading the port out is harmless, since the
    /// control is that CONSTRUCTION takes the bounded wrapper.
    #[must_use]
    pub fn embedder(&self) -> &Arc<dyn Embedder> {
        self.embedder.as_arc()
    }

    /// The bounded embedder itself, so a SIBLING route — summary embedding —
    /// inherits this exact declared provider instead of resolving a second one
    /// that could drift in model, width or timeout.
    #[must_use]
    pub fn bounded(&self) -> BoundedEmbedder {
        self.embedder.clone()
    }

    /// Per-model input guard bound to the injected embedder identity.
    #[must_use]
    pub fn guard(&self) -> &GuardConfig {
        &self.guard
    }

    /// The real tokenizer counter bound to the same runtime dependencies.
    #[must_use]
    pub fn token_counter(&self) -> &TokenCounter {
        &self.token_counter
    }

    /// Exact configured model identity, already matched to [`Self::embedder`].
    #[must_use]
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Configured non-zero vector width for the later storage compatibility check.
    #[must_use]
    pub fn dimension(&self) -> NonZeroU32 {
        self.dimension
    }

    /// Validated content-only fallback; `resummarize` cannot reach this carrier.
    #[must_use]
    pub fn fallback(&self) -> ContentFallback {
        self.fallback
    }
}

impl fmt::Debug for ContentEmbeddingRuntime {
    /// Redact provider internals, content, vectors, and secrets from diagnostics.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContentEmbeddingRuntime")
            .field("model", &self.model)
            .field("dimension", &self.dimension)
            .field("guard", &self.guard)
            .field("tokenizer", &self.token_counter.tokenizer_name())
            .field("fallback", &self.fallback)
            .field("split_size", &self.split_size)
            .finish()
    }
}

/// Fully preflighted terminal outcomes ready for one atomic storage application.
///
/// This is only a value plan: constructing or inspecting it performs neither
/// provider work nor storage mutation. Its debug form deliberately reports
/// counts instead of vectors or prepared source text.
#[derive(Clone, PartialEq)]
pub struct EmbeddingApplyPlan {
    scope: Scope,
    writes: Vec<EmbeddingWrite>,
    fallback_events: Vec<FallbackEvent>,
    preparation_report: EmbeddingPreparationReport,
}

impl EmbeddingApplyPlan {
    /// Consume this plan into the exact values required by the later atomic
    /// application and its value-only run report.
    ///
    /// This deliberately moves every carrier instead of cloning provider
    /// vectors, fallback provenance, or preparation omissions. Callers must
    /// retain the returned preparation report and fallback events until the
    /// atomic storage result is available for report construction.
    #[must_use]
    pub fn into_parts(
        self,
    ) -> (
        Scope,
        Vec<EmbeddingWrite>,
        Vec<FallbackEvent>,
        EmbeddingPreparationReport,
    ) {
        let Self {
            scope,
            writes,
            fallback_events,
            preparation_report,
        } = self;
        (scope, writes, fallback_events, preparation_report)
    }

    /// Exact common scope required by the later atomic application.
    #[must_use]
    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    /// Preflighted terminal writes in prepared canonical target order.
    #[must_use]
    pub fn writes(&self) -> &[EmbeddingWrite] {
        &self.writes
    }

    /// One reported event for every over-cap content input.
    #[must_use]
    pub fn fallback_events(&self) -> &[FallbackEvent] {
        &self.fallback_events
    }

    /// Preparation omissions and counts carried unchanged to application.
    #[must_use]
    pub fn preparation_report(&self) -> &EmbeddingPreparationReport {
        &self.preparation_report
    }
}

impl fmt::Debug for EmbeddingApplyPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmbeddingApplyPlan")
            .field("scope", &self.scope)
            .field("write_count", &self.writes.len())
            .field("fallback_events", &self.fallback_events)
            .field("preparation_report", &self.preparation_report)
            .finish()
    }
}

/// Lowering failure before a storage application plan exists.
#[derive(Debug, Error, PartialEq)]
pub enum EmbeddingLowerError {
    /// The provider broke the index-preserving prepared-input contract.
    #[error("embedding outcome count mismatch: expected {expected}, got {actual}")]
    OutcomeCountMismatch {
        /// Number of prepared provider inputs.
        expected: usize,
        /// Number of provider outcome slots supplied by the caller.
        actual: usize,
    },
    /// A provider vector cannot fit the configured storage index width.
    #[error(
        "embedding vector dimension mismatch for node {node_id}: expected {expected}, got {actual}"
    )]
    VectorDimensionMismatch {
        /// Exact prepared target with the malformed vector.
        node_id: NodeId,
        /// Configured non-zero vector width.
        expected: NonZeroU32,
        /// Actual provider vector width.
        actual: usize,
    },
    /// The caller supplied no usable model identifier for report provenance.
    #[error("content embedding model id must not be blank")]
    BlankModel,
    /// The caller supplied no usable run identifier for report provenance.
    #[error("content embedding run id must not be blank")]
    BlankRunId,
    /// Under `split`, content still over the token cap after the declared
    /// split: a character size is not a token count, so a dense piece can
    /// overflow, and the only honest answer is a smaller declared size.
    ///
    /// Both routes to that size are named, per-ingest first, because the
    /// per-ingest one OVERRIDES the global: an operator sent only to the TOML
    /// would edit a value this run never read. The per-ingest knob is named as
    /// the DECLARATION spells it — a CLI flag sends an MCP caller to a switch
    /// its route has no way to set.
    #[error(
        "content embedding under fallback `split` still over cap; declare a smaller size — `split_max_chars` for this ingest, or `ingest.split.max_chars` globally: {}",
        over_cap_summary(.events)
    )]
    SplitDeferred {
        /// Reported over-cap inputs that require the structural split operation.
        events: Vec<FallbackEvent>,
    },
    /// Declared `reject` refuses the whole ingest: a graph missing an eligible
    /// node's vector is invalid, so a parked over-cap row is never a success.
    #[error("content embedding refused under fallback `reject`: {}", over_cap_summary(.events))]
    OverCapRefused {
        /// Every over-cap input, named by node.
        events: Vec<FallbackEvent>,
    },
    /// A carried summary no longer fits the declared model. No content
    /// fallback applies: an accepted summary is neither split nor parked
    /// vectorless, so the ingest stops whatever policy was declared.
    #[error(
        "carried summary over the embedding model's cap; declare a model with a larger input cap: {}",
        over_cap_summary(.events)
    )]
    CarriedSummaryOverCap {
        /// Every over-cap carried summary, named by node, under the declared
        /// policy.
        events: Vec<FallbackEvent>,
    },
}

/// Counts, the largest known size, and every offending node — the operator
/// needs all of them to decide whether to raise the cap or split the content.
fn over_cap_summary(events: &[FallbackEvent]) -> String {
    let cap = events.first().map_or(0, |event| event.cap);
    let largest = events.iter().filter_map(|event| event.tokens).max();
    let nodes = events
        .iter()
        .map(|event| match event.tokens {
            Some(tokens) => format!("{} ({tokens} tokens)", event.node),
            None => format!("{} (provider-reported)", event.node),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let largest = largest.map_or_else(|| "unknown".to_owned(), |tokens| tokens.to_string());
    format!(
        "{} input(s) over the model's {cap}-token cap (largest {largest} tokens): {nodes}",
        events.len()
    )
}

/// Over-cap inputs found by the local counter before any provider call.
///
/// Both content policies end in a refusal when any input is over cap, so
/// detecting it here spends nothing on the siblings a refusal would discard.
///
/// # Errors
/// [`EmbeddingLowerError::OverCapRefused`] under `reject`,
/// [`EmbeddingLowerError::SplitDeferred`] under `split`, each carrying one
/// event per offender in prepared order.
pub fn refuse_over_cap_preflight(
    runtime: &ContentEmbeddingRuntime,
    prepared: &PreparedEmbeddingBatch,
    run_id: &str,
) -> Result<(), EmbeddingLowerError> {
    let cap = runtime.guard().effective_cap();
    let fallback = runtime.fallback();
    let events: Vec<FallbackEvent> = prepared
        .inputs()
        .iter()
        .filter_map(|input| {
            let tokens = runtime.token_counter().count(input.text());
            (tokens > cap).then(|| FallbackEvent {
                node: input.target().node_id.to_string(),
                field: FallbackField::Content,
                model: runtime.model().to_owned(),
                tokens: Some(u64::try_from(tokens).expect("usize token counts fit in u64")),
                cap,
                policy: fallback.policy_token().to_owned(),
                outcome: fallback.action(),
                run_id: run_id.to_owned(),
            })
        })
        .collect();
    if events.is_empty() {
        return Ok(());
    }
    Err(match fallback {
        ContentFallback::Reject => EmbeddingLowerError::OverCapRefused { events },
        ContentFallback::Split => EmbeddingLowerError::SplitDeferred { events },
    })
}

impl EmbeddingLowerError {
    /// Reported over-cap events when lowering deferred or refused the batch.
    #[must_use]
    pub fn fallback_events(&self) -> Option<&[FallbackEvent]> {
        match self {
            Self::SplitDeferred { events }
            | Self::OverCapRefused { events }
            | Self::CarriedSummaryOverCap { events } => Some(events),
            Self::OutcomeCountMismatch { .. }
            | Self::VectorDimensionMismatch { .. }
            | Self::BlankModel
            | Self::BlankRunId => None,
        }
    }
}

/// Lower provider slots into a pure, all-or-nothing content application plan.
///
/// Outcome count and every embedded vector width are checked before any plan is
/// built. A `Split` over-cap outcome defers the whole batch, including embedded
/// siblings, while `Reject` makes only the over-cap slots terminal rejections.
pub fn lower_content_outcomes(
    batch: PreparedEmbeddingBatch,
    outcomes: Vec<EmbedOutcome>,
    fallback: ContentFallback,
    model: impl Into<String>,
    run_id: impl Into<String>,
) -> Result<EmbeddingApplyPlan, EmbeddingLowerError> {
    let PreparedEmbeddingBatch {
        scope,
        dimension,
        inputs,
        report,
    } = batch;
    if outcomes.len() != inputs.len() {
        return Err(EmbeddingLowerError::OutcomeCountMismatch {
            expected: inputs.len(),
            actual: outcomes.len(),
        });
    }
    for (input, outcome) in inputs.iter().zip(&outcomes) {
        if let EmbedOutcome::Embedded(vector) = outcome
            && vector.len()
                != usize::try_from(dimension.get()).expect("configured u32 dimension fits usize")
        {
            return Err(EmbeddingLowerError::VectorDimensionMismatch {
                node_id: input.target.node_id.clone(),
                expected: dimension,
                actual: vector.len(),
            });
        }
    }

    let model = model.into();
    if model.trim().is_empty() {
        return Err(EmbeddingLowerError::BlankModel);
    }
    let run_id = run_id.into();
    if run_id.trim().is_empty() {
        return Err(EmbeddingLowerError::BlankRunId);
    }
    let mut writes = Vec::with_capacity(inputs.len());
    let mut fallback_events = Vec::new();
    for (input, outcome) in inputs.into_iter().zip(outcomes) {
        let target = input.target;
        match outcome {
            EmbedOutcome::Embedded(vector) => writes.push(EmbeddingWrite {
                node_id: target.node_id,
                facet: EmbeddingFacet::Content,
                expected_version_start: target.version_start,
                expected_content_fingerprint: target.content_fingerprint,
                outcome: EmbeddingOutcome::Embedded(vector),
            }),
            EmbedOutcome::TooLong { tokens, cap } => {
                fallback_events.push(FallbackEvent {
                    node: target.node_id.to_string(),
                    field: FallbackField::Content,
                    model: model.clone(),
                    tokens: tokens
                        .map(|count| u64::try_from(count).expect("usize token counts fit in u64")),
                    cap,
                    policy: fallback.policy_token().to_owned(),
                    outcome: fallback.action(),
                    run_id: run_id.clone(),
                });
                if matches!(fallback, ContentFallback::Reject) {
                    writes.push(EmbeddingWrite {
                        node_id: target.node_id,
                        facet: EmbeddingFacet::Content,
                        expected_version_start: target.version_start,
                        expected_content_fingerprint: target.content_fingerprint,
                        outcome: EmbeddingOutcome::RejectedOverCap,
                    });
                }
            }
        }
    }
    if matches!(fallback, ContentFallback::Split) && !fallback_events.is_empty() {
        return Err(EmbeddingLowerError::SplitDeferred {
            events: fallback_events,
        });
    }
    Ok(EmbeddingApplyPlan {
        scope,
        writes,
        fallback_events,
        preparation_report: report,
    })
}

/// Planning failure before any filesystem access.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum EmbeddingPlanError {
    /// A caller mixed node scopes in one requested embedding batch.
    #[error("node {node_id} scope {actual:?} does not match requested scope {expected:?}")]
    ScopeMismatch {
        /// Requested common scope.
        expected: Scope,
        /// Node's actual scope.
        actual: Scope,
        /// Mismatched node.
        node_id: NodeId,
    },
    /// The node's lineage is not safe to embed.
    #[error("node {node_id} has non-committed embedding lineage {version_start}")]
    InvalidLineage {
        /// Rejected node.
        node_id: NodeId,
        /// Raw snapshot value.
        version_start: i64,
    },
    /// Two nodes share one identity, regardless of structural eligibility.
    #[error("duplicate embedding node id {node_id} in configured batch")]
    DuplicateNodeId {
        /// Duplicate identity.
        node_id: NodeId,
    },
    /// The node's language declares no class for its parser kind, so nothing
    /// says whether its content is an embedding unit.
    #[error("node {node_id} (kind `{kind}`): {source}")]
    UndeclaredUnitKind {
        /// Unclassifiable node.
        node_id: NodeId,
        /// Its stored kind.
        kind: SmolStr,
        /// The declaration miss, naming language and kind as declared.
        #[source]
        source: UnitRuleError,
    },
    /// A parser-kind node carries no source file to route a language from.
    #[error("node {node_id} (kind `{kind}`) has no source file to route a language from")]
    UnroutableUnitKind {
        /// Unclassifiable node.
        node_id: NodeId,
        /// Its stored kind.
        kind: SmolStr,
    },
}

/// Refusal to hold a per-language unit declaration.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum EmbeddingUnitsError {
    /// Two declarations name one language; which governs would be an accident
    /// of order.
    #[error("unit rules for language `{language}` were supplied twice")]
    DuplicateLanguage {
        /// The repeated language.
        language: String,
    },
}

/// Nodes of a language the supplied declaration never names.
#[derive(Debug, Error, PartialEq, Eq)]
#[error(
    "no embedding-rule declaration for language `{language}`: this ingest built nodes whose embedding no declared rule governs"
)]
pub struct UndeclaredLanguageRule {
    /// The language whose rule is missing.
    pub language: String,
}

/// The per-language declaration deciding which parser kinds carry a content
/// vector: only a kind declared `unit` does. Ingest reads no settings, so the
/// host loads the declaration and hands it in; an empty set declares nothing,
/// and a parser node it cannot classify fails the plan rather than being
/// guessed into or out of the index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbeddingUnits {
    rules: BTreeMap<String, UnitRules>,
}

impl EmbeddingUnits {
    /// Holds one declaration per language.
    ///
    /// # Errors
    /// [`EmbeddingUnitsError::DuplicateLanguage`] when two declarations name
    /// one language.
    pub fn new(
        declarations: impl IntoIterator<Item = UnitRules>,
    ) -> Result<Self, EmbeddingUnitsError> {
        let mut rules = BTreeMap::new();
        for declared in declarations {
            let language = declared.language().to_string();
            if rules.insert(language.clone(), declared).is_some() {
                return Err(EmbeddingUnitsError::DuplicateLanguage { language });
            }
        }
        Ok(Self { rules })
    }

    /// Whether any language is declared at all.
    pub(crate) fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// The declaration for `language`, if one is held.
    pub(crate) fn language(&self, language: &str) -> Option<&UnitRules> {
        self.rules.get(language)
    }

    /// Where `language` re-exports, as declared; `None` asks nothing.
    pub fn re_export_rule(&self, language: &str) -> Option<&hylla_model::ReExportRule> {
        self.rules.get(language).and_then(UnitRules::re_exports)
    }

    /// The declared rule for every language in `languages`, for the report.
    ///
    /// # Errors
    /// [`UndeclaredLanguageRule`] naming the first language this declaration
    /// does not cover: nodes were built whose embedding no declared rule
    /// governs, which a count or an omitted entry would hide.
    pub(crate) fn rule_provenance<'a>(
        &self,
        languages: impl IntoIterator<Item = &'a str>,
    ) -> Result<Vec<LanguageEmbeddingRule>, UndeclaredLanguageRule> {
        let mut out = BTreeMap::new();
        for language in languages {
            let rules = self
                .rules
                .get(language)
                .ok_or_else(|| UndeclaredLanguageRule {
                    language: language.to_string(),
                })?;
            let kinds = |want: UnitClass| -> Vec<String> {
                rules
                    .iter()
                    .filter(|(_, class)| *class == want)
                    .map(|(kind, _)| kind.to_string())
                    .collect()
            };
            out.insert(
                language.to_string(),
                LanguageEmbeddingRule {
                    language: language.to_string(),
                    content_embedded_kinds: kinds(UnitClass::Unit),
                    summary_only_kinds: kinds(UnitClass::Container),
                    graph_only_kinds: kinds(UnitClass::GraphOnly),
                },
            );
        }
        Ok(out.into_values().collect())
    }

    /// Whether `node`'s kind is declared a function-level `unit`.
    ///
    /// # Errors
    /// The refusals of [`Self::class_of`]: a parser kind its language does not
    /// classify, or a parser node with no file to route a language from.
    pub(crate) fn is_unit(&self, node: &NodeCore) -> Result<bool, EmbeddingPlanError> {
        Ok(self.class_of(node)? == Some(UnitClass::Unit))
    }

    /// Whether `node` embeds its own content or region, answered exactly as
    /// the embedding plan answers it: a declared class decides a parser kind,
    /// and a kind no language declares — a document section — embeds when it
    /// is structurally eligible. A kind the declaration refuses answers
    /// `false`; the plan names that refusal.
    pub(crate) fn embeds_content(&self, node: &NodeCore) -> bool {
        match self.class_of(node) {
            Ok(Some(class)) => class.embeds_content(),
            Ok(None) => matches!(node.embedding_eligibility(), EmbeddingEligibility::Eligible),
            Err(_) => false,
        }
    }

    /// Whether `node` is a declaration a language server can name: one the
    /// language classes a `unit` or a `container`, excluding the per-file
    /// holder, which is a file rather than a symbol. What a server's answer
    /// can resolve back to.
    ///
    /// # Errors
    /// The refusals of [`Self::class_of`].
    pub(crate) fn is_named_declaration(&self, node: &NodeCore) -> Result<bool, EmbeddingPlanError> {
        if node.kind.as_str() == SOURCE_FILE_KIND {
            return Ok(false);
        }
        Ok(matches!(
            self.class_of(node)?,
            Some(UnitClass::Unit | UnitClass::Container)
        ))
    }

    /// Whether `node` is a declaration something can IMPLEMENT: one the
    /// language classes a `container`, excluding the per-file holder.
    ///
    /// A container declares members an implementor must supply — a trait, an
    /// interface, a class — which is what makes it askable. A function-level
    /// `unit` is not implemented by anything, and asking a server about one
    /// draws a per-symbol refusal (measured: gopls on a plain function), so
    /// `is_unit` cannot serve this pass and neither can its union.
    ///
    /// # Errors
    /// The refusals of [`Self::class_of`].
    pub(crate) fn is_implementable(&self, node: &NodeCore) -> Result<bool, EmbeddingPlanError> {
        if node.kind.as_str() == SOURCE_FILE_KIND {
            return Ok(false);
        }
        Ok(self.class_of(node)? == Some(UnitClass::Container))
    }

    /// The declared class of a node the declaration can speak for; `None` for
    /// kinds no language declares, whose embedding follows structure alone.
    ///
    /// The per-file holder is one of them: it is the language's own file, so
    /// the language declares its class under the [`SOURCE_FILE_KIND`] spelling.
    /// Whether a file's bytes are embedded beside its summary is then a row a
    /// user edits — prose languages declare their file a `unit`, languages
    /// whose units live inside the file declare it a `container` — never a
    /// class compiled here.
    fn class_of(&self, node: &NodeCore) -> Result<Option<UnitClass>, EmbeddingPlanError> {
        let Some((spelling, language)) = declared_name(node)? else {
            return Ok(None);
        };
        let found = match self.rules.get(language) {
            Some(rules) => rules.classify(&spelling),
            None => Err(UnitRuleError::UndeclaredKind {
                language: language.to_string(),
                kind: spelling,
            }),
        };
        found
            .map(Some)
            .map_err(|source| EmbeddingPlanError::UndeclaredUnitKind {
                node_id: node.id.clone(),
                kind: node.kind.clone(),
                source,
            })
    }

    /// Whether `node` is a `unit` of a kind its language declares a language
    /// server's call hierarchy is asked about.
    ///
    /// # Errors
    /// The refusals of [`Self::class_of`].
    pub(crate) fn asks_call_hierarchy(&self, node: &NodeCore) -> Result<bool, EmbeddingPlanError> {
        if !self.is_unit(node)? {
            return Ok(false);
        }
        Ok(declared_name(node)?.is_some_and(|(spelling, language)| {
            self.rules
                .get(language)
                .is_some_and(|rules| rules.asks_call_hierarchy(&spelling))
        }))
    }

    /// Whether `language` declares any kind its call hierarchy is asked about.
    pub(crate) fn declares_call_hierarchy(&self, language: &str) -> bool {
        self.rules
            .get(language)
            .is_some_and(|rules| rules.call_hierarchy_kinds().next().is_some())
    }
}

/// The spelling a declaration names `node`'s kind by, and the language whose
/// declaration speaks for it; `None` for a kind no language declares.
fn declared_name(node: &NodeCore) -> Result<Option<(String, &'static str)>, EmbeddingPlanError> {
    let kind = node.kind.as_str();
    let unroutable = || EmbeddingPlanError::UnroutableUnitKind {
        node_id: node.id.clone(),
        kind: node.kind.clone(),
    };
    if kind == SOURCE_FILE_KIND {
        let language = file_holder_language(node).ok_or_else(unroutable)?;
        return Ok(Some((SOURCE_FILE_KIND.to_string(), language)));
    }
    let Some(parser_kind) = kind.strip_prefix("code.") else {
        return Ok(None);
    };
    let language = crate::router::node_language(node).ok_or_else(unroutable)?;
    Ok(Some((declared_spelling(parser_kind), language)))
}

/// The parser language a file holder was ingested as. The holder carries no
/// locator — it IS the file — so its path is its name, routed exactly as the
/// walker routed it.
fn file_holder_language(node: &NodeCore) -> Option<&'static str> {
    match crate::router::route(camino::Utf8Path::new(node.name.as_str()))? {
        crate::router::Route::Bage(lang) => Some(lang.name()),
        crate::router::Route::Doc
        | crate::router::Route::PlainText
        | crate::router::Route::Jsonl
        | crate::router::Route::EnvTemplate => None,
    }
}

/// Batch-fatal failure while resolving locator-only inputs.
#[derive(Debug, Error)]
pub enum EmbeddingResolveError {
    /// One path was planned with incompatible whole-file raw expectations.
    #[error("conflicting raw hash expectations for {path}: {first:?} vs {second:?}")]
    ConflictingRawHash {
        /// Shared path whose requests disagree.
        path: Utf8PathBuf,
        /// First encountered expected hash.
        first: HashHex,
        /// Conflicting expected hash.
        second: HashHex,
    },
    /// Reading a source file failed.
    #[error("failed to read embedding source {path}: {source}")]
    Read {
        /// Source path.
        path: Utf8PathBuf,
        /// Reader failure, with no source bytes retained.
        #[source]
        source: io::Error,
    },
    /// The file changed after its locator was minted.
    #[error("raw hash drift for {path}: expected {expected:?}, got {actual:?}")]
    RawHashMismatch {
        /// Source path.
        path: Utf8PathBuf,
        /// Locator's expected raw hash.
        expected: HashHex,
        /// Hash computed from the re-read bytes.
        actual: HashHex,
    },
    /// A resolver defense caught an inverted locator range.
    #[error("embedding locator for {node_id} is inverted: start={start} end={end}")]
    RangeInverted {
        /// Target node.
        node_id: NodeId,
        /// Raw start offset.
        start: u64,
        /// Raw end offset.
        end: u64,
    },
    /// A u64 locator offset cannot be represented by this platform.
    #[error("embedding locator {bound} offset {offset} for {node_id} exceeds usize")]
    OffsetOverflow {
        /// Target node.
        node_id: NodeId,
        /// Which offset failed conversion.
        bound: &'static str,
        /// Raw offset.
        offset: u64,
    },
    /// The exact locator range is outside the re-read file.
    #[error("embedding locator for {node_id} is outside file: [{start}, {end}) > {file_len}")]
    RangeOutOfBounds {
        /// Target node.
        node_id: NodeId,
        /// Converted start offset.
        start: usize,
        /// Converted end offset.
        end: usize,
        /// Re-read file length.
        file_len: usize,
    },
    /// The re-read exact span no longer matches its bage anchor.
    #[error("region hash drift for {node_id}: expected {expected:?}, got {actual:?}")]
    RegionHashMismatch {
        /// Target node.
        node_id: NodeId,
        /// Locator's expected region hash.
        expected: HashHex,
        /// Hash computed from the exact slice.
        actual: HashHex,
    },
}

/// Plans exact content-embedding inputs without I/O, provider calls, or writes.
///
/// `Vectorless` returns before inspecting payload/locator data. Configured plans
/// require one scope and a lineage compatible with both legacy raw snapshots and
/// scaled committed bands; every configured node identity is unique. A parser
/// node enters only when `units` declares its kind a `unit`.
pub fn plan_content_embeddings<'a>(
    capability: EmbeddingCapability,
    scope: &Scope,
    units: &EmbeddingUnits,
    nodes: impl IntoIterator<Item = &'a Node>,
) -> Result<EmbeddingPlan, EmbeddingPlanError> {
    let mut nodes: Vec<&Node> = nodes.into_iter().collect();
    if matches!(capability, EmbeddingCapability::Vectorless) {
        return Ok(EmbeddingPlan::Vectorless {
            nodes_seen: nodes.len(),
        });
    }
    let EmbeddingCapability::Configured { dim } = capability else {
        unreachable!("vectorless returns above");
    };

    let mut node_id_counts = BTreeMap::new();
    for node in &nodes {
        *node_id_counts
            .entry(node.core.id.clone())
            .or_insert(0_usize) += 1;
    }
    if let Some((node_id, _)) = node_id_counts.iter().find(|(_, count)| **count > 1) {
        return Err(EmbeddingPlanError::DuplicateNodeId {
            node_id: node_id.clone(),
        });
    }
    nodes.sort_by(|left, right| left.core.id.cmp(&right.core.id));

    for node in &nodes {
        if &node.core.scope != scope {
            return Err(EmbeddingPlanError::ScopeMismatch {
                expected: scope.clone(),
                actual: node.core.scope.clone(),
                node_id: node.core.id.clone(),
            });
        }
        let version_start = node.version.version_start;
        if !embedding_committed_compatible(version_start) {
            return Err(EmbeddingPlanError::InvalidLineage {
                node_id: node.core.id.clone(),
                version_start: version_start.value(),
            });
        }
    }

    let mut entries = Vec::new();
    let mut ineligible = Vec::new();
    for node in nodes {
        let version_start = node.version.version_start;
        let declared_not_unit = units
            .class_of(&node.core)?
            .is_some_and(|class| !class.embeds_content());
        let eligibility = match node.core.embedding_eligibility() {
            // Bookkeeping and absent bytes stay the structural answer: a
            // declaration cannot give a node text it does not have.
            EmbeddingEligibility::Eligible if declared_not_unit => {
                EmbeddingEligibility::Ineligible(EmbeddingIneligibleReason::DeclaredNotUnit)
            }
            structural => structural,
        };
        match eligibility {
            EmbeddingEligibility::Ineligible(reason) => ineligible.push(IneligibleEmbedding {
                node_id: node.core.id.clone(),
                reason,
            }),
            EmbeddingEligibility::Eligible => {
                let target = EmbeddingTarget {
                    node_id: node.core.id.clone(),
                    version_start,
                    content_fingerprint: node.core.content_fingerprint(),
                };
                match node.core.content.as_ref() {
                    Some(text) => entries.push(PlannedEmbedding::Direct {
                        target,
                        text: text.clone(),
                    }),
                    None => entries.push(PlannedEmbedding::Locator(locator_request(
                        target,
                        node.core
                            .locator
                            .as_ref()
                            .expect("eligible locator-only node has a locator"),
                    ))),
                }
            }
        }
    }

    entries.sort_by(|left, right| left.target().node_id.cmp(&right.target().node_id));
    ineligible.sort_by(|left, right| left.node_id.cmp(&right.node_id));
    Ok(EmbeddingPlan::Ready(EmbeddingReadPlan {
        dimension: dim,
        scope: scope.clone(),
        nodes_seen: entries.len() + ineligible.len(),
        eligible_count: entries.len(),
        ineligible,
        entries,
    }))
}

/// Count of nodes structurally eligible for content embedding.
///
/// [`plan_content_embeddings`] answers this only on the `Configured` arm — its
/// `Vectorless` arm returns before inspecting any payload — yet the
/// publication guard must decide with no runtime, dimension, or I/O in hand.
/// Delegates to [`hylla_model::NodeCore::embedding_eligibility`], the sole
/// eligibility oracle; a second content/locator rule here would drift from it.
///
/// Zero is a legitimate answer, never an error: an empty or wholly contentless
/// slice carries nothing embeddable. Rejecting is the caller's decision.
pub(crate) fn eligible_content_count<'a>(nodes: impl IntoIterator<Item = &'a Node>) -> usize {
    nodes
        .into_iter()
        .filter(|node| {
            matches!(
                node.core.embedding_eligibility(),
                EmbeddingEligibility::Eligible
            )
        })
        .count()
}

/// Resolves a configured plan through one deterministic read per source path.
///
/// All file/raw/range/region faults are batch-fatal. Invalid UTF-8 is the one
/// per-item outcome: it is reported and omitted while anchored siblings proceed.
pub fn resolve_embedding_inputs(
    plan: EmbeddingReadPlan,
    mut read_file: impl FnMut(&Utf8Path) -> io::Result<Vec<u8>>,
) -> Result<PreparedEmbeddingBatch, EmbeddingResolveError> {
    let EmbeddingReadPlan {
        dimension,
        scope,
        nodes_seen,
        eligible_count,
        mut ineligible,
        entries,
    } = plan;
    let expected_by_path = expected_raw_hashes(&entries)?;
    let mut bytes_by_path = BTreeMap::new();
    for (path, expected) in expected_by_path {
        let bytes = read_file(&path).map_err(|source| EmbeddingResolveError::Read {
            path: path.clone(),
            source,
        })?;
        let actual = bage_hash(raw_hash(&XxHasher, &bytes));
        if actual != expected {
            return Err(EmbeddingResolveError::RawHashMismatch {
                path,
                expected,
                actual,
            });
        }
        bytes_by_path.insert(path, bytes);
    }

    let mut inputs = Vec::with_capacity(entries.len());
    let mut invalid_utf8 = Vec::new();
    // A span the plan counted eligible before its bytes were read, which
    // reads as whitespace: as ineligible as blank direct content, so the
    // count stays exactly what was prepared or reported invalid.
    let mut blank_spans = 0usize;
    for entry in entries {
        match entry {
            PlannedEmbedding::Direct { target, text } => {
                inputs.push(PreparedEmbeddingInput { target, text });
            }
            PlannedEmbedding::Locator(request) => {
                let bytes = bytes_by_path
                    .get(&request.path)
                    .expect("every locator path was read after preflight");
                match resolve_locator_text(&request, bytes)? {
                    ResolvedLocatorText::Text(text) if text.trim().is_empty() => {
                        blank_spans += 1;
                        ineligible.push(IneligibleEmbedding {
                            node_id: request.target.node_id.clone(),
                            reason: EmbeddingIneligibleReason::NoContent,
                        });
                    }
                    ResolvedLocatorText::Text(text) => inputs.push(PreparedEmbeddingInput {
                        target: request.target,
                        text,
                    }),
                    ResolvedLocatorText::InvalidUtf8 {
                        valid_up_to,
                        error_len,
                    } => invalid_utf8.push(InvalidUtf8Embedding {
                        target: request.target,
                        path: request.path,
                        start_byte: request.start_byte,
                        end_byte: request.end_byte,
                        valid_up_to,
                        error_len,
                    }),
                }
            }
        }
    }
    ineligible.sort_by(|left, right| left.node_id.cmp(&right.node_id));
    invalid_utf8.sort_by(|left, right| left.target.node_id.cmp(&right.target.node_id));

    Ok(PreparedEmbeddingBatch {
        scope,
        dimension,
        inputs,
        report: EmbeddingPreparationReport {
            nodes_seen,
            eligible_count: eligible_count - blank_spans,
            ineligible,
            invalid_utf8,
        },
    })
}

fn embedding_committed_compatible(version_start: Snapshot) -> bool {
    let value = version_start.value();
    value >= 0 && (value < Snapshot::SCALE || version_start.is_committed())
}

fn locator_request(target: EmbeddingTarget, locator: &Locator) -> EmbeddingReadRequest {
    EmbeddingReadRequest {
        target,
        path: locator.file_path.clone(),
        start_byte: locator.start_byte,
        end_byte: locator.end_byte,
        expected_raw_hash: locator.file_raw_hash.clone(),
        expected_region_hash: locator.region_hash.clone(),
    }
}

fn expected_raw_hashes(
    entries: &[PlannedEmbedding],
) -> Result<BTreeMap<Utf8PathBuf, HashHex>, EmbeddingResolveError> {
    let mut expected_by_path: BTreeMap<Utf8PathBuf, HashHex> = BTreeMap::new();
    for request in entries.iter().filter_map(|entry| match entry {
        PlannedEmbedding::Locator(request) => Some(request),
        PlannedEmbedding::Direct { .. } => None,
    }) {
        if let Some(first) = expected_by_path.get(&request.path) {
            if first != &request.expected_raw_hash {
                return Err(EmbeddingResolveError::ConflictingRawHash {
                    path: request.path.clone(),
                    first: first.clone(),
                    second: request.expected_raw_hash.clone(),
                });
            }
        } else {
            expected_by_path.insert(request.path.clone(), request.expected_raw_hash.clone());
        }
    }
    Ok(expected_by_path)
}

enum ResolvedLocatorText {
    Text(String),
    InvalidUtf8 {
        valid_up_to: usize,
        error_len: Option<usize>,
    },
}

fn resolve_locator_text(
    request: &EmbeddingReadRequest,
    bytes: &[u8],
) -> Result<ResolvedLocatorText, EmbeddingResolveError> {
    if request.start_byte >= request.end_byte {
        return Err(EmbeddingResolveError::RangeInverted {
            node_id: request.target.node_id.clone(),
            start: request.start_byte,
            end: request.end_byte,
        });
    }
    let start =
        usize::try_from(request.start_byte).map_err(|_| EmbeddingResolveError::OffsetOverflow {
            node_id: request.target.node_id.clone(),
            bound: "start",
            offset: request.start_byte,
        })?;
    let end =
        usize::try_from(request.end_byte).map_err(|_| EmbeddingResolveError::OffsetOverflow {
            node_id: request.target.node_id.clone(),
            bound: "end",
            offset: request.end_byte,
        })?;
    if end > bytes.len() {
        return Err(EmbeddingResolveError::RangeOutOfBounds {
            node_id: request.target.node_id.clone(),
            start,
            end,
            file_len: bytes.len(),
        });
    }
    let slice = &bytes[start..end];
    let actual = bage_hash(hash_region(bytes, start, end));
    if actual != request.expected_region_hash {
        return Err(EmbeddingResolveError::RegionHashMismatch {
            node_id: request.target.node_id.clone(),
            expected: request.expected_region_hash.clone(),
            actual,
        });
    }
    match std::str::from_utf8(slice) {
        Ok(text) => Ok(ResolvedLocatorText::Text(text.to_owned())),
        Err(error) => Ok(ResolvedLocatorText::InvalidUtf8 {
            valid_up_to: error.valid_up_to(),
            error_len: error.error_len(),
        }),
    }
}

fn bage_hash(value: String) -> HashHex {
    HashHex::parse(value).expect("bage always emits canonical xxHash64 hex")
}

#[cfg(test)]
mod tests {
    use std::{
        cell::Cell,
        collections::BTreeMap,
        io,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use super::*;
    use hylla_model::{ArtifactRef, NodeCore, NodeIdBuilder, SLOT_ANCHOR_KIND, SnapshotWindow};
    use smol_str::SmolStr;

    struct FakeEmbedder {
        model: String,
        _secret: &'static str,
        _input: &'static str,
    }

    #[async_trait::async_trait]
    impl Embedder for FakeEmbedder {
        async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, hylla_llm::LlmError> {
            Ok(vec![vec![0.0; 3]; inputs.len()])
        }

        fn model_id(&self) -> &str {
            &self.model
        }
    }

    fn fake_embedder(model: &str) -> Arc<dyn Embedder> {
        Arc::new(FakeEmbedder {
            model: model.to_owned(),
            _secret: "SENTINEL_RUNTIME_PROVIDER_SECRET",
            _input: "SENTINEL_RUNTIME_PROVIDER_INPUT",
        })
    }

    struct FirstModelOnlyEmbedder {
        model_id_calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl Embedder for FirstModelOnlyEmbedder {
        async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, hylla_llm::LlmError> {
            Ok(vec![vec![0.0; 3]; inputs.len()])
        }

        fn model_id(&self) -> &str {
            if self.model_id_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                "provider/first-model"
            } else {
                "provider/second-model"
            }
        }
    }

    fn runtime_counter() -> TokenCounter {
        TokenCounter::resolve(hylla_llm::CL100K_BASE).expect("wired test tokenizer")
    }

    fn runtime_guard() -> GuardConfig {
        GuardConfig {
            max_input_tokens: 8192,
            margin: 32,
            batch: crate::testing::one_request_limits(),
        }
    }

    #[test]
    fn content_embedding_runtime_keeps_exact_validated_dependencies() {
        let guard = runtime_guard();
        let bounded = BoundedEmbedder::from_double_for_tests(
            fake_embedder("provider/embed-v1"),
            Duration::from_secs(5),
        );
        let same_embedder = Arc::clone(bounded.as_arc());
        let runtime = ContentEmbeddingRuntime::new(
            bounded,
            guard,
            runtime_counter(),
            "provider/embed-v1",
            NonZeroU32::new(384).unwrap(),
            FallbackPolicy::Split,
        )
        .unwrap();

        assert!(Arc::ptr_eq(runtime.embedder(), &same_embedder));
        assert_eq!(runtime.guard(), &guard);
        assert_eq!(
            runtime.token_counter().tokenizer_name(),
            hylla_llm::CL100K_BASE
        );
        assert_eq!(runtime.model(), "provider/embed-v1");
        assert_eq!(runtime.dimension(), NonZeroU32::new(384).unwrap());
        assert_eq!(runtime.fallback(), ContentFallback::Split);
    }

    /// Clone must carry the SAME declaration — a clone that renegotiated model
    /// or embedder would let two surfaces embed under different providers.
    #[test]
    fn content_embedding_runtime_clone_keeps_the_exact_declaration() {
        let bounded = BoundedEmbedder::from_double_for_tests(
            fake_embedder("provider/embed-v1"),
            Duration::from_secs(5),
        );
        let same_embedder = Arc::clone(bounded.as_arc());
        let runtime = ContentEmbeddingRuntime::new(
            bounded,
            runtime_guard(),
            runtime_counter(),
            "provider/embed-v1",
            NonZeroU32::new(384).unwrap(),
            FallbackPolicy::Split,
        )
        .unwrap();

        let cloned = runtime.clone();

        assert_eq!(cloned.model().as_bytes(), runtime.model().as_bytes());
        assert!(Arc::ptr_eq(cloned.embedder(), &same_embedder));
        assert_eq!(cloned.dimension(), runtime.dimension());
        assert_eq!(cloned.fallback(), runtime.fallback());
    }

    #[test]
    fn content_embedding_runtime_rejects_blank_and_mismatched_models() {
        for model in ["", " \t\n"] {
            let error = ContentEmbeddingRuntime::new(
                BoundedEmbedder::from_double_for_tests(
                    fake_embedder("provider/embed-v1"),
                    Duration::from_secs(5),
                ),
                runtime_guard(),
                runtime_counter(),
                model,
                NonZeroU32::new(8).unwrap(),
                FallbackPolicy::Reject,
            )
            .unwrap_err();
            assert_eq!(
                error,
                EmbeddingRuntimeError::BlankModel,
                "blank model {model:?} must be rejected"
            );
        }

        let error = ContentEmbeddingRuntime::new(
            BoundedEmbedder::from_double_for_tests(
                fake_embedder("provider/embed-v1"),
                Duration::from_secs(5),
            ),
            runtime_guard(),
            runtime_counter(),
            "provider/other-v1",
            NonZeroU32::new(8).unwrap(),
            FallbackPolicy::Reject,
        )
        .unwrap_err();
        assert_eq!(
            error,
            EmbeddingRuntimeError::ModelMismatch {
                configured_model: "provider/other-v1".to_owned(),
                embedder_model: "provider/embed-v1".to_owned(),
            }
        );
    }

    #[test]
    fn content_embedding_runtime_snapshots_embedder_model_once_for_mismatch() {
        let fake = Arc::new(FirstModelOnlyEmbedder {
            model_id_calls: AtomicUsize::new(0),
        });
        let embedder: Arc<dyn Embedder> = fake.clone();
        let error = ContentEmbeddingRuntime::new(
            BoundedEmbedder::from_double_for_tests(embedder, Duration::from_secs(5)),
            runtime_guard(),
            runtime_counter(),
            "provider/configured-model",
            NonZeroU32::new(8).unwrap(),
            FallbackPolicy::Reject,
        )
        .unwrap_err();

        assert_eq!(fake.model_id_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            error,
            EmbeddingRuntimeError::ModelMismatch {
                configured_model: "provider/configured-model".to_owned(),
                embedder_model: "provider/first-model".to_owned(),
            }
        );
    }

    #[test]
    fn content_embedding_runtime_accepts_split_and_reject_only() {
        for (policy, expected) in [
            (FallbackPolicy::Split, ContentFallback::Split),
            (FallbackPolicy::Reject, ContentFallback::Reject),
        ] {
            let runtime = ContentEmbeddingRuntime::new(
                BoundedEmbedder::from_double_for_tests(
                    fake_embedder("provider/embed-v1"),
                    Duration::from_secs(5),
                ),
                runtime_guard(),
                runtime_counter(),
                "provider/embed-v1",
                NonZeroU32::new(8).unwrap(),
                policy,
            )
            .unwrap();
            assert_eq!(runtime.fallback(), expected);
        }
    }

    #[test]
    fn content_embedding_runtime_preserves_the_exact_fallback_matrix_source() {
        let error = ContentEmbeddingRuntime::new(
            BoundedEmbedder::from_double_for_tests(
                fake_embedder("provider/embed-v1"),
                Duration::from_secs(5),
            ),
            runtime_guard(),
            runtime_counter(),
            "provider/embed-v1",
            NonZeroU32::new(8).unwrap(),
            FallbackPolicy::Resummarize,
        )
        .unwrap_err();
        assert_eq!(
            error,
            EmbeddingRuntimeError::Fallback(FallbackMatrixError::ResummarizeInvalidForContent)
        );
    }

    #[test]
    fn content_embedding_runtime_debug_redacts_provider_internals_and_input() {
        let runtime = ContentEmbeddingRuntime::new(
            BoundedEmbedder::from_double_for_tests(
                fake_embedder("provider/embed-v1"),
                Duration::from_secs(5),
            ),
            runtime_guard(),
            runtime_counter(),
            "provider/embed-v1",
            NonZeroU32::new(8).unwrap(),
            FallbackPolicy::Reject,
        )
        .unwrap();

        let debug = format!("{runtime:?}");
        assert!(debug.contains("provider/embed-v1"));
        assert!(debug.contains("dimension"));
        assert!(debug.contains(hylla_llm::CL100K_BASE));
        assert!(debug.contains("Reject"));
        assert!(!debug.contains("SENTINEL_RUNTIME_PROVIDER_SECRET"));
        assert!(!debug.contains("SENTINEL_RUNTIME_PROVIDER_INPUT"));
        assert!(!debug.contains("0.0"));
    }

    /// Locks the type-level bound: `new` takes a [`BoundedEmbedder`] ONLY.
    ///
    /// The negative half is a COMPILE-TIME guarantee, unexpressible as an
    /// assertion — `Arc<dyn Embedder>` has no coercion to `BoundedEmbedder`,
    /// and the wrapper's field + `new` are private to `hylla-llm`, so the sole
    /// non-test mint is a timeout-setting ctor. What IS runtime-checkable is
    /// asserted here: the real production mint (`OpenAiCompat::bounded`) is
    /// accepted, and the wrapper round-trips the SAME `Arc` back out — no
    /// re-wrap, no substitution between construction and use.
    #[test]
    fn content_embedding_runtime_takes_only_a_bounded_embedder_and_round_trips_it() {
        let bounded = BoundedEmbedder::from_double_for_tests(
            fake_embedder("provider/embed-v1"),
            Duration::from_secs(5),
        );
        let embedder = Arc::clone(bounded.as_arc());
        let runtime = ContentEmbeddingRuntime::new(
            bounded,
            runtime_guard(),
            runtime_counter(),
            "provider/embed-v1",
            NonZeroU32::new(8).unwrap(),
            FallbackPolicy::Reject,
        )
        .unwrap();
        assert!(Arc::ptr_eq(runtime.embedder(), &embedder));

        // The production ctor is the only non-test source of the wrapper, so
        // prove it actually satisfies this parameter (no network occurs).
        let bounded = hylla_llm::OpenAiCompat::bounded(
            "http://127.0.0.1:1/v1",
            "provider/embed-v1",
            None,
            Duration::from_millis(30_000),
            Duration::from_millis(5_000),
            hylla_llm::DeclaredWidth {
                width: NonZeroU32::new(8).unwrap(),
                request: false,
            },
        )
        .unwrap();
        let from_production = ContentEmbeddingRuntime::new(
            bounded,
            runtime_guard(),
            runtime_counter(),
            "provider/embed-v1",
            NonZeroU32::new(8).unwrap(),
            FallbackPolicy::Reject,
        )
        .unwrap();
        assert_eq!(from_production.embedder().model_id(), "provider/embed-v1");
    }

    fn scope() -> Scope {
        Scope::Artifact(ArtifactRef::new("example", "main").unwrap())
    }

    fn configured() -> EmbeddingCapability {
        configured_dim(8)
    }

    fn configured_dim(dim: u32) -> EmbeddingCapability {
        EmbeddingCapability::Configured {
            dim: NonZeroU32::new(dim).unwrap(),
        }
    }

    fn node(
        name: &str,
        content: Option<&str>,
        locator: Option<Locator>,
        version_start: Snapshot,
    ) -> Node {
        node_in_scope(scope(), name, content, locator, version_start)
    }

    fn node_in_scope(
        scope: Scope,
        name: &str,
        content: Option<&str>,
        locator: Option<Locator>,
        version_start: Snapshot,
    ) -> Node {
        let artifact = scope.artifact().unwrap();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(name).build(),
                scope,
                kind: SmolStr::new("doc.Section"),
                name: SmolStr::new(name),
                locator,
                content: content.map(str::to_owned),
                ..Default::default()
            },
            version: SnapshotWindow::open(version_start),
            enrichment: None,
        }
    }

    fn hash_raw(bytes: &[u8]) -> HashHex {
        bage_hash(raw_hash(&XxHasher, bytes))
    }

    fn hash_region_for(bytes: &[u8], start: usize, end: usize) -> HashHex {
        bage_hash(hash_region(bytes, start, end))
    }

    fn locator(path: &str, bytes: &[u8], start: u64, end: u64) -> Locator {
        let start_usize = usize::try_from(start).unwrap_or(0);
        let end_usize = usize::try_from(end).unwrap_or(0);
        Locator {
            file_path: Utf8PathBuf::from(path),
            start_byte: start,
            end_byte: end,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 0,
            region_hash: hash_region_for(bytes, start_usize, end_usize),
            file_raw_hash: hash_raw(bytes),
            file_norm_hash: hash_raw(bytes),
        }
    }

    fn ready(plan: EmbeddingPlan) -> EmbeddingReadPlan {
        match plan {
            EmbeddingPlan::Ready(plan) => plan,
            EmbeddingPlan::Vectorless { .. } => panic!("expected configured plan"),
        }
    }

    fn kinded(kind: &str, name: &str, content: Option<&str>, locator: Option<Locator>) -> Node {
        let mut node = node(name, content, locator, Snapshot::new(1));
        node.core.kind = SmolStr::new(kind);
        node
    }

    fn text_units(line: UnitClass) -> EmbeddingUnits {
        text_units_with(line, UnitClass::Unit)
    }

    fn text_units_with(line: UnitClass, file: UnitClass) -> EmbeddingUnits {
        EmbeddingUnits::new([UnitRules::new(
            "toml",
            [
                ("line".to_string(), line),
                (SOURCE_FILE_KIND.to_string(), file),
            ],
        )
        .unwrap()])
        .unwrap()
    }

    fn text_line(name: &str, content: &str) -> Node {
        let bytes = content.as_bytes();
        kinded(
            "code.line",
            name,
            Some(content),
            Some(locator("notes.toml", bytes, 0, bytes.len() as u64)),
        )
    }

    fn planned_ids(plan: &EmbeddingReadPlan) -> Vec<String> {
        plan.entries
            .iter()
            .map(|e| e.target().node_id.to_string())
            .collect()
    }

    #[test]
    fn declared_graph_only_kind_is_omitted_and_reported() {
        let file = kinded(SOURCE_FILE_KIND, "notes.toml", Some("a line\n"), None);
        let line = text_line("line", "a line");
        let plan = ready(
            plan_content_embeddings(
                configured(),
                &scope(),
                &text_units(UnitClass::GraphOnly),
                [&file, &line],
            )
            .unwrap(),
        );
        assert_eq!(planned_ids(&plan), vec![file.core.id.to_string()]);
        assert_eq!(
            plan.ineligible,
            vec![IneligibleEmbedding {
                node_id: line.core.id.clone(),
                reason: EmbeddingIneligibleReason::DeclaredNotUnit,
            }]
        );
    }

    /// The file holder's class is the language's row, not a rule compiled
    /// here: declared a container it keeps its bytes out of the index, and the
    /// same node declared a unit embeds them.
    #[test]
    fn file_holder_follows_its_language_declaration_both_ways() {
        let file = kinded(SOURCE_FILE_KIND, "notes.toml", Some("a line\n"), None);
        let as_container = ready(
            plan_content_embeddings(
                configured(),
                &scope(),
                &text_units_with(UnitClass::GraphOnly, UnitClass::Container),
                [&file],
            )
            .unwrap(),
        );
        assert!(planned_ids(&as_container).is_empty());
        assert_eq!(
            as_container.ineligible,
            vec![IneligibleEmbedding {
                node_id: file.core.id.clone(),
                reason: EmbeddingIneligibleReason::DeclaredNotUnit,
            }]
        );
        let as_unit = ready(
            plan_content_embeddings(
                configured(),
                &scope(),
                &text_units_with(UnitClass::GraphOnly, UnitClass::Unit),
                [&file],
            )
            .unwrap(),
        );
        assert_eq!(planned_ids(&as_unit), vec![file.core.id.to_string()]);
    }

    /// A file holder no declaration classes is refused, never embedded on a
    /// guess.
    #[test]
    fn undeclared_file_holder_fails_the_plan() {
        let file = kinded(SOURCE_FILE_KIND, "notes.toml", Some("a line\n"), None);
        let err =
            plan_content_embeddings(configured(), &scope(), &EmbeddingUnits::default(), [&file])
                .unwrap_err();
        assert_eq!(
            err,
            EmbeddingPlanError::UndeclaredUnitKind {
                node_id: file.core.id.clone(),
                kind: SOURCE_FILE_KIND.into(),
                source: UnitRuleError::UndeclaredKind {
                    language: "toml".into(),
                    kind: SOURCE_FILE_KIND.into(),
                },
            }
        );
    }

    #[test]
    fn declared_container_kind_embeds_no_content() {
        let line = text_line("line", "a line");
        let plan = ready(
            plan_content_embeddings(
                configured(),
                &scope(),
                &text_units(UnitClass::Container),
                [&line],
            )
            .unwrap(),
        );
        assert!(planned_ids(&plan).is_empty());
    }

    #[test]
    fn declared_unit_kind_is_embedded() {
        let line = text_line("line", "a line");
        let plan = ready(
            plan_content_embeddings(
                configured(),
                &scope(),
                &text_units(UnitClass::Unit),
                [&line],
            )
            .unwrap(),
        );
        assert_eq!(planned_ids(&plan), vec![line.core.id.to_string()]);
    }

    #[test]
    fn undeclared_parser_kind_fails_the_plan_naming_language_and_kind() {
        let line = text_line("line", "a line");
        let err =
            plan_content_embeddings(configured(), &scope(), &EmbeddingUnits::default(), [&line])
                .unwrap_err();
        assert_eq!(
            err,
            EmbeddingPlanError::UndeclaredUnitKind {
                node_id: line.core.id.clone(),
                kind: "code.line".into(),
                source: UnitRuleError::UndeclaredKind {
                    language: "toml".into(),
                    kind: "line".into(),
                },
            }
        );
    }

    #[test]
    fn parser_kind_without_a_source_file_is_unroutable() {
        let orphan = kinded("code.line", "orphan", Some("a line"), None);
        assert!(matches!(
            plan_content_embeddings(
                configured(),
                &scope(),
                &text_units(UnitClass::Unit),
                [&orphan],
            ),
            Err(EmbeddingPlanError::UnroutableUnitKind { .. })
        ));
    }

    #[test]
    fn a_language_declared_twice_is_refused() {
        let rules = UnitRules::new("text", []).unwrap();
        assert_eq!(
            EmbeddingUnits::new([rules.clone(), rules]),
            Err(EmbeddingUnitsError::DuplicateLanguage {
                language: "text".into()
            })
        );
    }

    /// Anchors the helper to every arm of the model oracle's precedence table.
    #[test]
    fn eligible_count_locks_the_four_precedence_arms() {
        let bytes = b"abcdefghij";
        let span = locator("a.rs", bytes, 0, 10);
        let degenerate = locator("a.rs", bytes, 3, 3);
        let cases: [(Node, bool, &str); 8] = [
            (
                kinded(SLOT_ANCHOR_KIND, "anchor", Some("text"), Some(span.clone())),
                false,
                "exact anchor kind wins over content and locator",
            ),
            (
                kinded("registry.SlotAnchorish", "prefixed", Some("text"), None),
                true,
                "anchor arm is exact equality, never a prefix",
            ),
            (
                node("direct", Some("text"), None, Snapshot::new(1)),
                true,
                "non-whitespace content",
            ),
            (
                node("empty", Some(""), Some(span.clone()), Snapshot::new(1)),
                false,
                "empty content asserts no text, shadowing the locator",
            ),
            (
                node("blank", Some(" \n\t"), Some(span.clone()), Snapshot::new(1)),
                false,
                "whitespace-only content shadows the locator",
            ),
            (
                node("located", None, Some(span), Snapshot::new(1)),
                true,
                "content None with start_byte < end_byte",
            ),
            (
                node("degenerate", None, Some(degenerate), Snapshot::new(1)),
                false,
                "empty byte range",
            ),
            (
                node("bare", None, None, Snapshot::new(1)),
                false,
                "no content, no locator",
            ),
        ];

        for (node, expected, why) in &cases {
            assert_eq!(
                eligible_content_count([node]),
                usize::from(*expected),
                "{why}"
            );
        }
        assert_eq!(
            eligible_content_count(cases.iter().map(|(node, _, _)| node)),
            cases.iter().filter(|(_, expected, _)| *expected).count(),
        );
    }

    #[test]
    fn eligible_count_is_zero_for_ineligible_and_empty_slices() {
        let ineligible = [
            kinded(SLOT_ANCHOR_KIND, "anchor", Some("text"), None),
            node("blank", Some("   "), None, Snapshot::new(1)),
            node("bare", None, None, Snapshot::new(1)),
        ];
        assert_eq!(eligible_content_count(&ineligible), 0);

        let empty: [Node; 0] = [];
        assert_eq!(eligible_content_count(&empty), 0);
    }

    #[test]
    fn vectorless_returns_before_reader_or_requests() {
        let nodes = [node("a", Some("text"), None, Snapshot::new(1))];
        let plan = plan_content_embeddings(
            EmbeddingCapability::Vectorless,
            &scope(),
            &EmbeddingUnits::default(),
            &nodes,
        )
        .unwrap();
        assert_eq!(plan, EmbeddingPlan::Vectorless { nodes_seen: 1 });
    }

    #[test]
    fn vectorless_bypasses_hostile_configured_input() {
        let mut hostile = node("hostile", Some("text"), None, Snapshot::new(-1));
        hostile.core.scope = Scope::Corpus;
        let plan = plan_content_embeddings(
            EmbeddingCapability::Vectorless,
            &scope(),
            &EmbeddingUnits::default(),
            [&hostile],
        )
        .unwrap();
        assert_eq!(plan, EmbeddingPlan::Vectorless { nodes_seen: 1 });
    }

    #[test]
    fn shuffled_nodes_have_canonical_retry_equal_targets() {
        let a = node("a", Some("alpha"), None, Snapshot::new(3));
        let z = node("z", Some("zeta"), None, Snapshot::new(3));
        let first = ready(
            plan_content_embeddings(configured(), &scope(), &EmbeddingUnits::default(), [&z, &a])
                .unwrap(),
        );
        let retry = ready(
            plan_content_embeddings(configured(), &scope(), &EmbeddingUnits::default(), [&a, &z])
                .unwrap(),
        );
        let first =
            resolve_embedding_inputs(first, |_| unreachable!("direct content needs no read"))
                .unwrap();
        let retry =
            resolve_embedding_inputs(retry, |_| unreachable!("direct content needs no read"))
                .unwrap();
        assert_eq!(first.inputs(), retry.inputs());
        assert_eq!(
            first.inputs()[0].target().node_id().as_str(),
            "example@main/a"
        );
        assert_eq!(
            first.inputs()[1].target().node_id().as_str(),
            "example@main/z"
        );
    }

    #[test]
    fn direct_content_preserves_exact_whitespace_without_read() {
        let nodes = [node("a", Some("  exact\n "), None, Snapshot::new(7))];
        let plan = ready(
            plan_content_embeddings(configured(), &scope(), &EmbeddingUnits::default(), &nodes)
                .unwrap(),
        );
        assert_eq!(plan.read_requests().count(), 0);
        let batch =
            resolve_embedding_inputs(plan, |_| unreachable!("direct content needs no read"))
                .unwrap();
        assert_eq!(batch.inputs()[0].text(), "  exact\n ");
    }

    #[test]
    fn batch_preserves_plan_scope_dimension_and_retry_identity() {
        let original = node("a", Some("alpha"), None, Snapshot::new(7));
        let first = resolve_embedding_inputs(
            ready(
                plan_content_embeddings(
                    configured_dim(8),
                    &scope(),
                    &EmbeddingUnits::default(),
                    [&original],
                )
                .unwrap(),
            ),
            |_| unreachable!("direct content needs no read"),
        )
        .unwrap();
        let retry = resolve_embedding_inputs(
            ready(
                plan_content_embeddings(
                    configured_dim(8),
                    &scope(),
                    &EmbeddingUnits::default(),
                    [&original],
                )
                .unwrap(),
            ),
            |_| unreachable!("direct content needs no read"),
        )
        .unwrap();
        assert_eq!(first, retry);
        assert_eq!(first.scope(), &scope());
        assert_eq!(first.dimension(), NonZeroU32::new(8).unwrap());

        let wide = resolve_embedding_inputs(
            ready(
                plan_content_embeddings(
                    configured_dim(16),
                    &scope(),
                    &EmbeddingUnits::default(),
                    [&original],
                )
                .unwrap(),
            ),
            |_| unreachable!("direct content needs no read"),
        )
        .unwrap();
        assert_eq!(wide.scope(), &scope());
        assert_eq!(wide.dimension(), NonZeroU32::new(16).unwrap());
        assert_ne!(first, wide);

        let alternate_scope = Scope::Artifact(ArtifactRef::new("alternate", "main").unwrap());
        let alternate = node_in_scope(
            alternate_scope.clone(),
            "a",
            Some("alpha"),
            None,
            Snapshot::new(7),
        );
        let alternate = resolve_embedding_inputs(
            ready(
                plan_content_embeddings(
                    configured_dim(8),
                    &alternate_scope,
                    &EmbeddingUnits::default(),
                    [&alternate],
                )
                .unwrap(),
            ),
            |_| unreachable!("direct content needs no read"),
        )
        .unwrap();
        assert_eq!(alternate.scope(), &alternate_scope);
        assert_ne!(first, alternate);
    }

    #[test]
    fn public_debug_redacts_source_text() {
        let sentinel = "SENTINEL_EMBEDDING_SOURCE_TEXT";
        let source = node("a", Some(sentinel), None, Snapshot::new(1));
        let plan = ready(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&source],
            )
            .unwrap(),
        );
        let plan_debug = format!("{plan:?}");
        assert!(!plan_debug.contains(sentinel));
        assert!(plan_debug.contains("direct_count"));

        let batch =
            resolve_embedding_inputs(plan, |_| unreachable!("direct content needs no read"))
                .unwrap();
        let batch_debug = format!("{batch:?}");
        assert!(!batch_debug.contains(sentinel));
        assert!(batch_debug.contains("text_len"));
    }

    #[test]
    fn shared_locator_reads_once_and_preserves_unicode_slice() {
        let bytes = "before\nhéllo🌎\nafter".as_bytes();
        let start = bytes.iter().position(|b| *b == b'h').unwrap();
        let end = start + "héllo🌎".len();
        let loc = locator("doc.md", bytes, start as u64, end as u64);
        let a = node("a", None, Some(loc.clone()), Snapshot::new(1));
        let b = node("b", None, Some(loc), Snapshot::new(1));
        let plan = ready(
            plan_content_embeddings(configured(), &scope(), &EmbeddingUnits::default(), [&b, &a])
                .unwrap(),
        );
        let calls = Cell::new(0);
        let batch = resolve_embedding_inputs(plan, |path| {
            calls.set(calls.get() + 1);
            assert_eq!(path, Utf8Path::new("doc.md"));
            Ok(bytes.to_vec())
        })
        .unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(batch.inputs().len(), 2);
        assert!(batch.inputs().iter().all(|input| input.text() == "héllo🌎"));
    }

    #[test]
    fn conflicting_raw_expectations_fail_before_read() {
        let bytes = b"text";
        let a = node(
            "a",
            None,
            Some(locator("same", bytes, 0, 4)),
            Snapshot::new(1),
        );
        let mut conflicting = locator("same", bytes, 0, 4);
        conflicting.file_raw_hash = HashHex::parse("0000000000000000").unwrap();
        let b = node("b", None, Some(conflicting), Snapshot::new(1));
        let plan = ready(
            plan_content_embeddings(configured(), &scope(), &EmbeddingUnits::default(), [&a, &b])
                .unwrap(),
        );
        let calls = Cell::new(0);
        let error = resolve_embedding_inputs(plan, |_| {
            calls.set(calls.get() + 1);
            Ok(bytes.to_vec())
        })
        .unwrap_err();
        assert!(matches!(
            error,
            EmbeddingResolveError::ConflictingRawHash { .. }
        ));
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn read_error_and_raw_drift_are_batch_fatal() {
        let bytes = b"text";
        let loc = locator("doc", bytes, 0, 4);
        let plan = ready(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&node("a", None, Some(loc.clone()), Snapshot::new(1))],
            )
            .unwrap(),
        );
        let error = resolve_embedding_inputs(plan, |_| Err(io::Error::other("nope"))).unwrap_err();
        assert!(matches!(error, EmbeddingResolveError::Read { .. }));

        let plan = ready(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&node("a", None, Some(loc), Snapshot::new(1))],
            )
            .unwrap(),
        );
        let error = resolve_embedding_inputs(plan, |_| Ok(b"drift".to_vec())).unwrap_err();
        assert!(matches!(
            error,
            EmbeddingResolveError::RawHashMismatch { .. }
        ));
    }

    fn private_read_plan(request: EmbeddingReadRequest) -> EmbeddingReadPlan {
        EmbeddingReadPlan {
            dimension: NonZeroU32::new(8).unwrap(),
            scope: scope(),
            nodes_seen: 1,
            eligible_count: 1,
            ineligible: Vec::new(),
            entries: vec![PlannedEmbedding::Locator(request)],
        }
    }

    fn private_request(bytes: &[u8], start: u64, end: u64) -> EmbeddingReadRequest {
        let node = node("fault", None, None, Snapshot::new(1));
        let target = EmbeddingTarget {
            node_id: node.core.id.clone(),
            version_start: Snapshot::new(1),
            content_fingerprint: node.core.content_fingerprint(),
        };
        EmbeddingReadRequest {
            target,
            path: Utf8PathBuf::from("fault"),
            start_byte: start,
            end_byte: end,
            expected_raw_hash: hash_raw(bytes),
            expected_region_hash: hash_region_for(bytes, 0, 0),
        }
    }

    #[test]
    fn resolver_rejects_inverted_overflow_and_out_of_bounds_ranges() {
        let bytes = b"text";
        let error =
            resolve_embedding_inputs(private_read_plan(private_request(bytes, 3, 1)), |_| {
                Ok(bytes.to_vec())
            })
            .unwrap_err();
        assert!(matches!(error, EmbeddingResolveError::RangeInverted { .. }));

        let error = resolve_embedding_inputs(
            private_read_plan(private_request(bytes, 0, u64::MAX)),
            |_| Ok(bytes.to_vec()),
        )
        .unwrap_err();
        if usize::BITS < u64::BITS {
            assert!(matches!(
                error,
                EmbeddingResolveError::OffsetOverflow { .. }
            ));
        } else {
            assert!(matches!(
                error,
                EmbeddingResolveError::RangeOutOfBounds { .. }
            ));
        }

        let error =
            resolve_embedding_inputs(private_read_plan(private_request(bytes, 0, 99)), |_| {
                Ok(bytes.to_vec())
            })
            .unwrap_err();
        assert!(matches!(
            error,
            EmbeddingResolveError::RangeOutOfBounds { .. }
        ));
    }

    #[test]
    fn region_mismatch_is_batch_fatal() {
        let bytes = b"text";
        let mut request = private_request(bytes, 0, 4);
        request.expected_region_hash = HashHex::parse("0000000000000000").unwrap();
        let error = resolve_embedding_inputs(private_read_plan(request), |_| Ok(bytes.to_vec()))
            .unwrap_err();
        assert!(matches!(
            error,
            EmbeddingResolveError::RegionHashMismatch { .. }
        ));
    }

    #[test]
    fn invalid_utf8_is_typed_and_valid_sibling_continues() {
        let bytes = b"valid\xff";
        let valid = node(
            "a",
            None,
            Some(locator("doc", bytes, 0, 5)),
            Snapshot::new(1),
        );
        let invalid = node(
            "b",
            None,
            Some(locator("doc", bytes, 5, 6)),
            Snapshot::new(1),
        );
        let structural_blank = node("c", Some(" \t"), None, Snapshot::new(1));
        let plan = ready(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&invalid, &structural_blank, &valid],
            )
            .unwrap(),
        );
        let batch = resolve_embedding_inputs(plan, |_| Ok(bytes.to_vec())).unwrap();
        assert_eq!(batch.inputs().len(), 1);
        assert_eq!(batch.inputs()[0].text(), "valid");
        assert_eq!(batch.report().nodes_seen(), 3);
        assert_eq!(batch.report().ineligible_count(), 1);
        assert_eq!(batch.report().invalid_utf8_count(), 1);
        assert_eq!(batch.report().prepared_count(), 1);
        let invalid = &batch.report().invalid_utf8()[0];
        assert_eq!(invalid.target().node_id().as_str(), "example@main/b");
        assert_eq!(invalid.path(), Utf8Path::new("doc"));
        assert_eq!(invalid.start_byte(), 5);
        assert_eq!(invalid.end_byte(), 6);
        assert_eq!(invalid.valid_up_to(), 0);
        assert_eq!(invalid.error_len(), Some(1));
    }

    #[test]
    fn locator_whitespace_is_typed_omission_while_sibling_prepares() {
        let bytes = b" \t\nvalid";
        let blank = node(
            "a",
            None,
            Some(locator("doc", bytes, 0, 3)),
            Snapshot::new(1),
        );
        let valid = node(
            "b",
            None,
            Some(locator("doc", bytes, 3, 8)),
            Snapshot::new(1),
        );
        let structural_blank = node("z", Some(" \t"), None, Snapshot::new(1));
        let batch = resolve_embedding_inputs(
            ready(
                plan_content_embeddings(
                    configured(),
                    &scope(),
                    &EmbeddingUnits::default(),
                    [&valid, &structural_blank, &blank],
                )
                .unwrap(),
            ),
            |_| Ok(bytes.to_vec()),
        )
        .unwrap();
        assert_eq!(batch.inputs().len(), 1);
        assert_eq!(batch.inputs()[0].text(), "valid");
        assert_eq!(
            batch.report().eligible_count(),
            1,
            "a blank span is no more eligible than blank direct content"
        );
        assert_eq!(batch.report().ineligible_count(), 2);
        assert_eq!(batch.report().invalid_utf8_count(), 0);
        assert_eq!(batch.report().prepared_count(), 1);
        assert_eq!(
            batch.report().ineligible()[0].node_id().as_str(),
            "example@main/a"
        );
        assert_eq!(
            batch.report().ineligible()[0].reason(),
            EmbeddingIneligibleReason::NoContent
        );
        assert_eq!(
            batch.report().ineligible()[1].node_id().as_str(),
            "example@main/z"
        );
    }

    #[test]
    fn negative_and_working_lineage_reject_but_raw_legacy_is_accepted() {
        let negative = node("a", Some("x"), None, Snapshot::new(-1));
        assert!(matches!(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&negative]
            ),
            Err(EmbeddingPlanError::InvalidLineage { .. })
        ));
        let working = node("a", Some("x"), None, Snapshot::working(1, 1).unwrap());
        assert!(matches!(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&working]
            ),
            Err(EmbeddingPlanError::InvalidLineage { .. })
        ));
        let legacy = node("a", Some("x"), None, Snapshot::new(42));
        assert!(matches!(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&legacy]
            ),
            Ok(EmbeddingPlan::Ready(_))
        ));
        let committed = node("a", Some("x"), None, Snapshot::committed(1).unwrap());
        assert!(matches!(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&committed]
            ),
            Ok(EmbeddingPlan::Ready(_))
        ));
    }

    #[test]
    fn duplicate_eligible_id_and_scope_mismatch_reject() {
        let a = node("a", Some("x"), None, Snapshot::new(1));
        let duplicate = a.clone();
        assert!(matches!(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&a, &duplicate]
            ),
            Err(EmbeddingPlanError::DuplicateNodeId { .. })
        ));
        let mut wrong_scope = node("b", Some("x"), None, Snapshot::new(1));
        wrong_scope.core.scope = Scope::Corpus;
        assert!(matches!(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&wrong_scope]
            ),
            Err(EmbeddingPlanError::ScopeMismatch { .. })
        ));
    }

    #[test]
    fn duplicate_node_ids_reject_mixed_and_ineligible_batches_independent_of_shuffle() {
        let eligible = node("same", Some("content"), None, Snapshot::new(1));
        let mut blank = eligible.clone();
        blank.core.content = Some(" \t".to_owned());
        let forward = plan_content_embeddings(
            configured(),
            &scope(),
            &EmbeddingUnits::default(),
            [&eligible, &blank],
        );
        let reverse = plan_content_embeddings(
            configured(),
            &scope(),
            &EmbeddingUnits::default(),
            [&blank, &eligible],
        );
        assert_eq!(forward, reverse);
        assert!(matches!(
            forward,
            Err(EmbeddingPlanError::DuplicateNodeId { .. })
        ));

        let mut bookkeeping = node("same", Some("content"), None, Snapshot::new(1));
        bookkeeping.core.kind = SmolStr::new(hylla_model::SLOT_ANCHOR_KIND);
        let mut no_content = bookkeeping.clone();
        no_content.core.content = None;
        assert!(matches!(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&bookkeeping, &no_content]
            ),
            Err(EmbeddingPlanError::DuplicateNodeId { .. })
        ));
    }

    #[test]
    fn multiple_duplicate_groups_return_lexically_first_id_independent_of_shuffle() {
        let a = node("a", Some("a"), None, Snapshot::new(1));
        let a_duplicate = a.clone();
        let z = node("z", Some("z"), None, Snapshot::new(1));
        let z_duplicate = z.clone();
        let expected = Err(EmbeddingPlanError::DuplicateNodeId {
            node_id: a.core.id.clone(),
        });

        assert_eq!(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&z, &a_duplicate, &z_duplicate, &a],
            ),
            expected
        );
        assert_eq!(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&a_duplicate, &z_duplicate, &a, &z],
            ),
            expected
        );
    }

    #[test]
    fn ineligible_items_are_typed_and_counted() {
        let mut bookkeeping = node("slot", Some("unexpected"), None, Snapshot::new(1));
        bookkeeping.core.kind = SmolStr::new(hylla_model::SLOT_ANCHOR_KIND);
        let blank = node("blank", Some("  \t"), None, Snapshot::new(1));
        let plan = ready(
            plan_content_embeddings(
                configured(),
                &scope(),
                &EmbeddingUnits::default(),
                [&bookkeeping, &blank],
            )
            .unwrap(),
        );
        assert_eq!(plan.eligible_count(), 0);
        assert_eq!(plan.ineligible().len(), 2);
        assert_eq!(
            plan.ineligible()[0].reason(),
            EmbeddingIneligibleReason::NoContent
        );
        assert_eq!(
            plan.ineligible()[1].reason(),
            EmbeddingIneligibleReason::Bookkeeping
        );
    }

    #[test]
    fn reader_paths_are_deterministic_btree_order() {
        let a_bytes = b"a";
        let z_bytes = b"z";
        let a = node(
            "a",
            None,
            Some(locator("a", a_bytes, 0, 1)),
            Snapshot::new(1),
        );
        let z = node(
            "z",
            None,
            Some(locator("z", z_bytes, 0, 1)),
            Snapshot::new(1),
        );
        let plan = ready(
            plan_content_embeddings(configured(), &scope(), &EmbeddingUnits::default(), [&z, &a])
                .unwrap(),
        );
        let files = BTreeMap::from([
            (Utf8PathBuf::from("a"), a_bytes.to_vec()),
            (Utf8PathBuf::from("z"), z_bytes.to_vec()),
        ]);
        let mut read_order = Vec::new();
        resolve_embedding_inputs(plan, |path| {
            read_order.push(path.to_owned());
            Ok(files[path].clone())
        })
        .unwrap();
        assert_eq!(
            read_order,
            vec![Utf8PathBuf::from("a"), Utf8PathBuf::from("z")]
        );
    }

    fn prepared_direct(nodes: &[Node], dimension: u32) -> PreparedEmbeddingBatch {
        resolve_embedding_inputs(
            ready(
                plan_content_embeddings(
                    configured_dim(dimension),
                    &scope(),
                    &EmbeddingUnits::default(),
                    nodes,
                )
                .unwrap(),
            ),
            |_| unreachable!("direct content needs no read"),
        )
        .unwrap()
    }

    #[test]
    fn content_resummarize_is_typed_invalid_before_lowering() {
        assert_eq!(
            validate_content_fallback(FallbackPolicy::Resummarize),
            Err(FallbackMatrixError::ResummarizeInvalidForContent)
        );
    }

    #[test]
    fn reject_lowers_only_over_cap_slots_and_reports_every_event_field() {
        let a = node("a", Some("alpha"), None, Snapshot::new(1));
        let z = node("z", Some("zeta"), None, Snapshot::new(1));
        let plan = lower_content_outcomes(
            prepared_direct(&[z, a], 8),
            vec![
                EmbedOutcome::Embedded(vec![1.0; 8]),
                EmbedOutcome::TooLong {
                    tokens: Some(99),
                    cap: 80,
                },
            ],
            ContentFallback::Reject,
            "provider/embed-v1",
            "run-7",
        )
        .unwrap();

        assert_eq!(plan.writes().len(), 2);
        assert!(matches!(
            plan.writes()[0].outcome,
            EmbeddingOutcome::Embedded(_)
        ));
        assert_eq!(plan.writes()[1].outcome, EmbeddingOutcome::RejectedOverCap);
        let event = &plan.fallback_events()[0];
        assert_eq!(event.node, "example@main/z");
        assert_eq!(event.field, FallbackField::Content);
        assert_eq!(event.model, "provider/embed-v1");
        assert_eq!(event.tokens, Some(99));
        assert_eq!(event.cap, 80);
        assert_eq!(event.policy, "reject");
        assert_eq!(event.outcome, FallbackAction::Reject);
        assert_eq!(event.run_id, "run-7");
    }

    #[test]
    fn split_over_cap_defers_all_siblings_without_a_rejected_write() {
        let a = node("a", Some("alpha"), None, Snapshot::new(1));
        let z = node("z", Some("zeta"), None, Snapshot::new(1));
        let error = lower_content_outcomes(
            prepared_direct(&[a, z], 8),
            vec![
                EmbedOutcome::Embedded(vec![1.0; 8]),
                EmbedOutcome::TooLong {
                    tokens: None,
                    cap: 80,
                },
            ],
            ContentFallback::Split,
            "provider/embed-v1",
            "run-8",
        )
        .unwrap_err();

        let events = error.fallback_events().unwrap();
        assert_eq!(
            events,
            &[FallbackEvent {
                node: "example@main/z".to_owned(),
                field: FallbackField::Content,
                model: "provider/embed-v1".to_owned(),
                tokens: None,
                cap: 80,
                policy: "split".to_owned(),
                outcome: FallbackAction::Split,
                run_id: "run-8".to_owned(),
            }]
        );
        assert!(matches!(error, EmbeddingLowerError::SplitDeferred { .. }));
        // The refusal must name the knob the operator would actually change,
        // per-ingest first because it OVERRIDES the global one.
        let message = error.to_string();
        let flag = message
            .find("split_max_chars")
            .expect("the per-ingest route is named");
        assert!(
            !message.contains("--split-max-chars"),
            "a CLI flag names a knob the MCP route cannot set: {message}"
        );
        let key = message
            .find("ingest.split.max_chars")
            .expect("the global route is named");
        assert!(flag < key, "per-ingest is named first: {message}");
    }

    #[test]
    fn split_with_all_embedded_inputs_produces_an_apply_plan() {
        let a = node("a", Some("alpha"), None, Snapshot::new(1));
        let z = node("z", Some("zeta"), None, Snapshot::new(1));
        let plan = lower_content_outcomes(
            prepared_direct(&[z, a], 8),
            vec![
                EmbedOutcome::Embedded(vec![1.0; 8]),
                EmbedOutcome::Embedded(vec![2.0; 8]),
            ],
            ContentFallback::Split,
            "provider/embed-v1",
            "run-9",
        )
        .unwrap();
        assert_eq!(plan.writes().len(), 2);
        assert!(plan.fallback_events().is_empty());
        assert_eq!(plan.writes()[0].node_id.as_str(), "example@main/a");
        assert_eq!(plan.writes()[1].node_id.as_str(), "example@main/z");
    }

    #[test]
    fn lowering_rejects_outcome_count_mismatch_before_any_write_plan() {
        let a = node("a", Some("alpha"), None, Snapshot::new(1));
        let error = lower_content_outcomes(
            prepared_direct(&[a], 8),
            Vec::new(),
            ContentFallback::Reject,
            "provider/embed-v1",
            "run-10",
        )
        .unwrap_err();
        assert_eq!(
            error,
            EmbeddingLowerError::OutcomeCountMismatch {
                expected: 1,
                actual: 0,
            }
        );
    }

    #[test]
    fn blank_model_and_run_id_fail_before_split_or_reject_can_lower_anything() {
        let a = node("a", Some("alpha"), None, Snapshot::new(1));
        for fallback in [ContentFallback::Split, ContentFallback::Reject] {
            for (model, expected) in [
                ("", EmbeddingLowerError::BlankModel),
                (" \t\n", EmbeddingLowerError::BlankModel),
            ] {
                let error = lower_content_outcomes(
                    prepared_direct(std::slice::from_ref(&a), 8),
                    vec![EmbedOutcome::TooLong {
                        tokens: Some(81),
                        cap: 80,
                    }],
                    fallback,
                    model,
                    "run-blank-check",
                )
                .unwrap_err();
                assert_eq!(error, expected);
            }
            for (run_id, expected) in [
                ("", EmbeddingLowerError::BlankRunId),
                (" \t\n", EmbeddingLowerError::BlankRunId),
            ] {
                let error = lower_content_outcomes(
                    prepared_direct(std::slice::from_ref(&a), 8),
                    vec![EmbedOutcome::TooLong {
                        tokens: Some(81),
                        cap: 80,
                    }],
                    fallback,
                    "provider/embed-v1",
                    run_id,
                )
                .unwrap_err();
                assert_eq!(error, expected);
            }
        }
    }

    #[test]
    fn vector_dimension_mismatch_is_all_or_none_with_the_exact_node() {
        let a = node("a", Some("alpha"), None, Snapshot::new(1));
        let z = node("z", Some("zeta"), None, Snapshot::new(1));
        let error = lower_content_outcomes(
            prepared_direct(&[a, z], 8),
            vec![
                EmbedOutcome::Embedded(vec![1.0; 8]),
                EmbedOutcome::Embedded(vec![2.0; 7]),
            ],
            ContentFallback::Reject,
            "provider/embed-v1",
            "run-11",
        )
        .unwrap_err();
        assert_eq!(
            error,
            EmbeddingLowerError::VectorDimensionMismatch {
                node_id: NodeIdBuilder::new(scope().artifact().unwrap())
                    .segment("z")
                    .build(),
                expected: NonZeroU32::new(8).unwrap(),
                actual: 7,
            }
        );
    }

    #[test]
    fn invalid_utf8_and_no_content_omissions_cannot_receive_outcomes_or_writes() {
        let bytes = b"ok\xff";
        let valid = node("a", Some("alpha"), None, Snapshot::new(1));
        let invalid = node(
            "b",
            None,
            Some(locator("doc", bytes, 2, 3)),
            Snapshot::new(1),
        );
        let blank = node("c", Some(" \t"), None, Snapshot::new(1));
        let make_batch = || {
            resolve_embedding_inputs(
                ready(
                    plan_content_embeddings(
                        configured(),
                        &scope(),
                        &EmbeddingUnits::default(),
                        [&invalid, &blank, &valid],
                    )
                    .unwrap(),
                ),
                |_| Ok(bytes.to_vec()),
            )
            .unwrap()
        };
        let error = lower_content_outcomes(
            make_batch(),
            vec![
                EmbedOutcome::Embedded(vec![1.0; 8]),
                EmbedOutcome::Embedded(vec![2.0; 8]),
            ],
            ContentFallback::Reject,
            "provider/embed-v1",
            "run-12",
        )
        .unwrap_err();
        assert!(matches!(
            error,
            EmbeddingLowerError::OutcomeCountMismatch {
                expected: 1,
                actual: 2,
            }
        ));

        let plan = lower_content_outcomes(
            make_batch(),
            vec![EmbedOutcome::Embedded(vec![1.0; 8])],
            ContentFallback::Reject,
            "provider/embed-v1",
            "run-12",
        )
        .unwrap();
        assert_eq!(plan.writes().len(), 1);
        assert_eq!(plan.writes()[0].node_id.as_str(), "example@main/a");
        assert_eq!(plan.preparation_report().invalid_utf8_count(), 1);
        assert_eq!(plan.preparation_report().ineligible_count(), 1);
    }

    #[test]
    fn retry_same_batch_outcomes_model_and_run_id_is_equal_and_canonical() {
        let a = node("a", Some("alpha"), None, Snapshot::new(1));
        let z = node("z", Some("zeta"), None, Snapshot::new(1));
        let outcomes = vec![
            EmbedOutcome::Embedded(vec![1.0; 8]),
            EmbedOutcome::TooLong {
                tokens: Some(81),
                cap: 80,
            },
        ];
        let first = lower_content_outcomes(
            prepared_direct(&[z.clone(), a.clone()], 8),
            outcomes.clone(),
            ContentFallback::Reject,
            "provider/embed-v1",
            "run-13",
        )
        .unwrap();
        let retry = lower_content_outcomes(
            prepared_direct(&[a, z], 8),
            outcomes,
            ContentFallback::Reject,
            "provider/embed-v1",
            "run-13",
        )
        .unwrap();
        assert_eq!(first, retry);
        assert_eq!(first.writes()[0].node_id.as_str(), "example@main/a");
        assert_eq!(first.writes()[1].node_id.as_str(), "example@main/z");
        assert_eq!(first.fallback_events()[0].node, "example@main/z");
    }

    #[test]
    fn mixed_multi_over_cap_outcomes_are_canonical_for_split_and_reject() {
        let a = node("a", Some("alpha"), None, Snapshot::new(1));
        let b = node("b", Some("bravo"), None, Snapshot::new(1));
        let m = node("m", Some("middle"), None, Snapshot::new(1));
        let z = node("z", Some("zeta"), None, Snapshot::new(1));
        let outcomes = vec![
            EmbedOutcome::TooLong {
                tokens: Some(81),
                cap: 80,
            },
            EmbedOutcome::Embedded(vec![2.0; 8]),
            EmbedOutcome::TooLong {
                tokens: None,
                cap: 80,
            },
            EmbedOutcome::Embedded(vec![4.0; 8]),
        ];
        let split_error = lower_content_outcomes(
            prepared_direct(&[z.clone(), a.clone(), m.clone(), b.clone()], 8),
            outcomes.clone(),
            ContentFallback::Split,
            "provider/embed-v1",
            "run-15",
        )
        .unwrap_err();
        assert_eq!(
            split_error.fallback_events(),
            Some(
                [
                    FallbackEvent {
                        node: "example@main/a".to_owned(),
                        field: FallbackField::Content,
                        model: "provider/embed-v1".to_owned(),
                        tokens: Some(81),
                        cap: 80,
                        policy: "split".to_owned(),
                        outcome: FallbackAction::Split,
                        run_id: "run-15".to_owned(),
                    },
                    FallbackEvent {
                        node: "example@main/m".to_owned(),
                        field: FallbackField::Content,
                        model: "provider/embed-v1".to_owned(),
                        tokens: None,
                        cap: 80,
                        policy: "split".to_owned(),
                        outcome: FallbackAction::Split,
                        run_id: "run-15".to_owned(),
                    },
                ]
                .as_slice()
            )
        );
        assert!(matches!(
            split_error,
            EmbeddingLowerError::SplitDeferred { .. }
        ));

        let reject_plan = lower_content_outcomes(
            prepared_direct(&[m, b, z, a], 8),
            outcomes,
            ContentFallback::Reject,
            "provider/embed-v1",
            "run-15",
        )
        .unwrap();
        assert_eq!(
            reject_plan
                .writes()
                .iter()
                .map(|write| (write.node_id.as_str(), &write.outcome))
                .collect::<Vec<_>>(),
            vec![
                ("example@main/a", &EmbeddingOutcome::RejectedOverCap),
                ("example@main/b", &EmbeddingOutcome::Embedded(vec![2.0; 8])),
                ("example@main/m", &EmbeddingOutcome::RejectedOverCap),
                ("example@main/z", &EmbeddingOutcome::Embedded(vec![4.0; 8])),
            ]
        );
        assert_eq!(
            reject_plan
                .fallback_events()
                .iter()
                .map(|event| event.node.as_str())
                .collect::<Vec<_>>(),
            vec!["example@main/a", "example@main/m"]
        );
    }

    #[test]
    fn apply_plan_debug_redacts_vectors_and_prepared_source_text() {
        let source = "SENTINEL_EMBEDDING_SOURCE_TEXT";
        let a = node("a", Some(source), None, Snapshot::new(1));
        let plan = lower_content_outcomes(
            prepared_direct(&[a], 8),
            vec![EmbedOutcome::Embedded(vec![13.25; 8])],
            ContentFallback::Reject,
            "provider/embed-v1",
            "run-14",
        )
        .unwrap();
        let debug = format!("{plan:?}");
        assert!(!debug.contains(source));
        assert!(!debug.contains("13.25"));
        assert!(debug.contains("write_count"));
    }

    #[test]
    fn apply_plan_into_parts_moves_exact_application_and_report_values() {
        let a = node("a", Some("alpha"), None, Snapshot::new(1));
        let plan = lower_content_outcomes(
            prepared_direct(&[a], 8),
            vec![EmbedOutcome::TooLong {
                tokens: Some(81),
                cap: 80,
            }],
            ContentFallback::Reject,
            "provider/embed-v1",
            "run-into-parts",
        )
        .unwrap();

        let (plan_scope, writes, fallback_events, preparation_report) = plan.into_parts();
        assert_eq!(plan_scope, scope());
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].outcome, EmbeddingOutcome::RejectedOverCap);
        assert_eq!(fallback_events.len(), 1);
        assert_eq!(fallback_events[0].node, "example@main/a");
        assert_eq!(preparation_report.nodes_seen(), 1);
        assert_eq!(preparation_report.prepared_count(), 1);
    }
}
