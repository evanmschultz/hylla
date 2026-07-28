//! Deterministic, provider-free preparation for content embeddings.
//!
//! B1R deliberately stops before provider outcome lowering or persistence. The
//! planner applies the model-owned structural eligibility predicate, and the
//! resolver turns only exact locator spans into UTF-8 inputs after rechecking
//! the bage raw/region anchors. This keeps a later provider/persistence stage
//! unable to fabricate text or silently vectorize drifted source bytes.

use std::{collections::BTreeMap, fmt, io, num::NonZeroU32};

use bage::{
    hashing::{XxHasher, raw_hash},
    region::hash_region,
};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    EmbeddingEligibility, EmbeddingIneligibleReason, HashHex, Locator, Node, NodeId, Scope,
    Snapshot,
};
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
/// scaled committed bands; every configured node identity is unique.
pub fn plan_content_embeddings<'a>(
    capability: EmbeddingCapability,
    scope: &Scope,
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
        match node.core.embedding_eligibility() {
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
            eligible_count,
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
    use std::{cell::Cell, collections::BTreeMap, io};

    use super::*;
    use hylla_model::{ArtifactRef, NodeCore, NodeIdBuilder, SnapshotWindow};
    use smol_str::SmolStr;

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

    #[test]
    fn vectorless_returns_before_reader_or_requests() {
        let nodes = [node("a", Some("text"), None, Snapshot::new(1))];
        let plan =
            plan_content_embeddings(EmbeddingCapability::Vectorless, &scope(), &nodes).unwrap();
        assert_eq!(plan, EmbeddingPlan::Vectorless { nodes_seen: 1 });
    }

    #[test]
    fn vectorless_bypasses_hostile_configured_input() {
        let mut hostile = node("hostile", Some("text"), None, Snapshot::new(-1));
        hostile.core.scope = Scope::Corpus;
        let plan =
            plan_content_embeddings(EmbeddingCapability::Vectorless, &scope(), [&hostile]).unwrap();
        assert_eq!(plan, EmbeddingPlan::Vectorless { nodes_seen: 1 });
    }

    #[test]
    fn shuffled_nodes_have_canonical_retry_equal_targets() {
        let a = node("a", Some("alpha"), None, Snapshot::new(3));
        let z = node("z", Some("zeta"), None, Snapshot::new(3));
        let first = ready(plan_content_embeddings(configured(), &scope(), [&z, &a]).unwrap());
        let retry = ready(plan_content_embeddings(configured(), &scope(), [&a, &z]).unwrap());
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
        let plan = ready(plan_content_embeddings(configured(), &scope(), &nodes).unwrap());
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
            ready(plan_content_embeddings(configured_dim(8), &scope(), [&original]).unwrap()),
            |_| unreachable!("direct content needs no read"),
        )
        .unwrap();
        let retry = resolve_embedding_inputs(
            ready(plan_content_embeddings(configured_dim(8), &scope(), [&original]).unwrap()),
            |_| unreachable!("direct content needs no read"),
        )
        .unwrap();
        assert_eq!(first, retry);
        assert_eq!(first.scope(), &scope());
        assert_eq!(first.dimension(), NonZeroU32::new(8).unwrap());

        let wide = resolve_embedding_inputs(
            ready(plan_content_embeddings(configured_dim(16), &scope(), [&original]).unwrap()),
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
                plan_content_embeddings(configured_dim(8), &alternate_scope, [&alternate]).unwrap(),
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
        let plan = ready(plan_content_embeddings(configured(), &scope(), [&source]).unwrap());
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
        let plan = ready(plan_content_embeddings(configured(), &scope(), [&b, &a]).unwrap());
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
        let plan = ready(plan_content_embeddings(configured(), &scope(), [&a, &b]).unwrap());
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
                    [&valid, &structural_blank, &blank],
                )
                .unwrap(),
            ),
            |_| Ok(bytes.to_vec()),
        )
        .unwrap();
        assert_eq!(batch.inputs().len(), 1);
        assert_eq!(batch.inputs()[0].text(), "valid");
        assert_eq!(batch.report().eligible_count(), 2);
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
            plan_content_embeddings(configured(), &scope(), [&negative]),
            Err(EmbeddingPlanError::InvalidLineage { .. })
        ));
        let working = node("a", Some("x"), None, Snapshot::working(1, 1).unwrap());
        assert!(matches!(
            plan_content_embeddings(configured(), &scope(), [&working]),
            Err(EmbeddingPlanError::InvalidLineage { .. })
        ));
        let legacy = node("a", Some("x"), None, Snapshot::new(42));
        assert!(matches!(
            plan_content_embeddings(configured(), &scope(), [&legacy]),
            Ok(EmbeddingPlan::Ready(_))
        ));
        let committed = node("a", Some("x"), None, Snapshot::committed(1).unwrap());
        assert!(matches!(
            plan_content_embeddings(configured(), &scope(), [&committed]),
            Ok(EmbeddingPlan::Ready(_))
        ));
    }

    #[test]
    fn duplicate_eligible_id_and_scope_mismatch_reject() {
        let a = node("a", Some("x"), None, Snapshot::new(1));
        let duplicate = a.clone();
        assert!(matches!(
            plan_content_embeddings(configured(), &scope(), [&a, &duplicate]),
            Err(EmbeddingPlanError::DuplicateNodeId { .. })
        ));
        let mut wrong_scope = node("b", Some("x"), None, Snapshot::new(1));
        wrong_scope.core.scope = Scope::Corpus;
        assert!(matches!(
            plan_content_embeddings(configured(), &scope(), [&wrong_scope]),
            Err(EmbeddingPlanError::ScopeMismatch { .. })
        ));
    }

    #[test]
    fn duplicate_node_ids_reject_mixed_and_ineligible_batches_independent_of_shuffle() {
        let eligible = node("same", Some("content"), None, Snapshot::new(1));
        let mut blank = eligible.clone();
        blank.core.content = Some(" \t".to_owned());
        let forward = plan_content_embeddings(configured(), &scope(), [&eligible, &blank]);
        let reverse = plan_content_embeddings(configured(), &scope(), [&blank, &eligible]);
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
            plan_content_embeddings(configured(), &scope(), [&bookkeeping, &no_content]),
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
            plan_content_embeddings(configured(), &scope(), [&z, &a_duplicate, &z_duplicate, &a],),
            expected
        );
        assert_eq!(
            plan_content_embeddings(configured(), &scope(), [&a_duplicate, &z_duplicate, &a, &z],),
            expected
        );
    }

    #[test]
    fn ineligible_items_are_typed_and_counted() {
        let mut bookkeeping = node("slot", Some("unexpected"), None, Snapshot::new(1));
        bookkeeping.core.kind = SmolStr::new(hylla_model::SLOT_ANCHOR_KIND);
        let blank = node("blank", Some("  \t"), None, Snapshot::new(1));
        let plan =
            ready(plan_content_embeddings(configured(), &scope(), [&bookkeeping, &blank]).unwrap());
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
        let plan = ready(plan_content_embeddings(configured(), &scope(), [&z, &a]).unwrap());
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
}
