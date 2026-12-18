//! `IngestReport` — real, non-zero counts of what one
//! `IngestPipeline::ingest` call actually did.
//!
//! The Go MVP's ingest report returned zero counts even on a successful ingest.
//! `hylla_model::ApplyReport` is the storage-layer half of that fix (every
//! count is a real observation, never a placeholder); this type is the
//! ingest-layer half — `nodes_written`/`edges_written`/`windows_closed` are
//! read straight back off the real `ApplyReport` a single `Storage::apply`
//! call returned (never re-derived or guessed), and `blobs_stored` is
//! tallied while actually building each file's output.

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use hylla_llm::fallback::{FallbackAction, FallbackEvent, FallbackField};
use hylla_model::EmbeddingIneligibleReason;
use hylla_storage::{EmbeddingApplyReport, ReconcileReport};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

use crate::embedding::{EmbeddingPreparationReport, IneligibleEmbedding, InvalidUtf8Embedding};
use crate::skiplist::SkipListReport;
use crate::split::SplitUnit;
use crate::surfaces::lockfile::LockfileDependencyReport;

/// A wire-safe, value-only result of one content-embedding pass.
///
/// Unlike the provider-facing preparation and apply carriers, this report owns
/// only caller-safe facts. It never retains source text, embedding vectors,
/// provider internals, or resolved credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EmbeddingRunReport {
    state: EmbeddingRunReportState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum EmbeddingRunReportState {
    Vectorless { nodes_seen: u64 },
    Completed(CompletedEmbeddingRunReport),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CompletedEmbeddingRunReport {
    nodes_seen: u64,
    eligible_count: u64,
    prepared_count: u64,
    ineligible: Vec<EmbeddingOmission>,
    invalid_utf8: Vec<EmbeddingInvalidUtf8>,
    embedded: u64,
    rejected_over_cap: u64,
    fallback_events: Vec<EmbeddingFallback>,
}

impl Default for EmbeddingRunReport {
    fn default() -> Self {
        Self::vectorless(0)
    }
}

impl EmbeddingRunReport {
    /// Construct the honest no-vector-capability result without inspecting a node.
    #[must_use]
    pub const fn vectorless(nodes_seen: u64) -> Self {
        Self {
            state: EmbeddingRunReportState::Vectorless { nodes_seen },
        }
    }

    /// Project completed preparation, fallback, and atomic-apply facts into a
    /// serializable run report.
    ///
    /// Counts are read exclusively from the source reports; callers cannot
    /// supply independent count fields. A completed content pass admits only
    /// terminal `Reject` fallback events; `Split` stays deferred.
    #[cfg(test)]
    pub(crate) fn completed(
        preparation: &EmbeddingPreparationReport,
        fallback_events: &[FallbackEvent],
        applied: EmbeddingApplyReport,
    ) -> Result<Self, EmbeddingRunReportError> {
        EmbeddingReceiptSeed::completed(preparation, fallback_events)?.finish(applied)
    }
}

/// Ingest-owned embedding receipt state captured before storage reports its
/// atomic vector counters. This is serialized only inside the durable
/// checkpoint seed; it deliberately has no `embedded` or
/// `rejected_over_cap` fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum EmbeddingReceiptSeed {
    Vectorless {
        nodes_seen: u64,
    },
    Completed {
        nodes_seen: u64,
        eligible_count: u64,
        prepared_count: u64,
        ineligible: Vec<EmbeddingOmissionWire>,
        invalid_utf8: Vec<EmbeddingInvalidUtf8Wire>,
        fallback_events: Vec<EmbeddingFallbackWire>,
    },
}

impl EmbeddingReceiptSeed {
    #[must_use]
    pub(crate) const fn vectorless(nodes_seen: u64) -> Self {
        Self::Vectorless { nodes_seen }
    }

    pub(crate) fn completed(
        preparation: &EmbeddingPreparationReport,
        fallback_events: &[FallbackEvent],
    ) -> Result<Self, EmbeddingRunReportError> {
        let nodes_seen = checked_usize_to_u64("nodes_seen", preparation.nodes_seen())?;
        let eligible_count = checked_usize_to_u64("eligible_count", preparation.eligible_count())?;
        let prepared_count = checked_usize_to_u64("prepared_count", preparation.prepared_count())?;
        let ineligible = preparation
            .ineligible()
            .iter()
            .map(EmbeddingOmission::from)
            .map(|value| EmbeddingOmissionWire {
                node: value.node,
                reason: match value.reason {
                    EmbeddingOmissionReason::Bookkeeping => {
                        EmbeddingOmissionReasonWire::Bookkeeping
                    }
                    EmbeddingOmissionReason::NoContent => EmbeddingOmissionReasonWire::NoContent,
                    EmbeddingOmissionReason::NonUtf8Source => {
                        EmbeddingOmissionReasonWire::NonUtf8Source
                    }
                    EmbeddingOmissionReason::DeclaredNotUnit => {
                        EmbeddingOmissionReasonWire::DeclaredNotUnit
                    }
                    EmbeddingOmissionReason::LockFile => EmbeddingOmissionReasonWire::LockFile,
                },
            })
            .collect();
        let invalid_utf8 = preparation
            .invalid_utf8()
            .iter()
            .map(EmbeddingInvalidUtf8::try_from)
            .map(|result| {
                result.map(|value| EmbeddingInvalidUtf8Wire {
                    node: value.node,
                    path: value.path,
                    start_byte: value.start_byte,
                    end_byte: value.end_byte,
                    valid_up_to: value.valid_up_to,
                    error_len: value.error_len,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let fallback_events = fallback_events
            .iter()
            .map(EmbeddingFallback::try_from)
            .map(|result| {
                result.map(|value| EmbeddingFallbackWire {
                    node: value.node,
                    field: EmbeddingFallbackFieldWire::Content,
                    model: value.model,
                    tokens: value.tokens,
                    cap: value.cap,
                    policy: value.policy,
                    outcome: match value.outcome {
                        EmbeddingFallbackOutcome::Split => EmbeddingFallbackOutcomeWire::Split,
                        EmbeddingFallbackOutcome::Reject => EmbeddingFallbackOutcomeWire::Reject,
                    },
                    run_id: value.run_id,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self::Completed {
            nodes_seen,
            eligible_count,
            prepared_count,
            ineligible,
            invalid_utf8,
            fallback_events,
        })
    }

    pub(crate) fn finish(
        self,
        applied: EmbeddingApplyReport,
    ) -> Result<EmbeddingRunReport, EmbeddingRunReportError> {
        match self {
            Self::Vectorless { nodes_seen } => {
                if applied != EmbeddingApplyReport::default() {
                    return Err(EmbeddingRunReportError::AppliedOutcomeCountMismatch {
                        prepared_count: 0,
                        embedded: applied.embedded,
                        rejected_over_cap: applied.rejected_over_cap,
                    });
                }
                Ok(EmbeddingRunReport::vectorless(nodes_seen))
            }
            Self::Completed {
                nodes_seen,
                eligible_count,
                prepared_count,
                ineligible,
                invalid_utf8,
                fallback_events,
            } => EmbeddingRunReport::from_wire(EmbeddingRunReportWire::Completed {
                nodes_seen,
                eligible_count,
                prepared_count,
                ineligible,
                invalid_utf8,
                embedded: applied.embedded,
                rejected_over_cap: applied.rejected_over_cap,
                fallback_events,
            }),
        }
    }
}

impl EmbeddingRunReport {
    /// Number of supplied nodes, in either capability state.
    #[must_use]
    pub const fn nodes_seen(&self) -> Option<u64> {
        match &self.state {
            EmbeddingRunReportState::Vectorless { nodes_seen }
            | EmbeddingRunReportState::Completed(CompletedEmbeddingRunReport {
                nodes_seen, ..
            }) => Some(*nodes_seen),
            EmbeddingRunReportState::Unknown => None,
        }
    }

    /// Whether no vector-capable route was configured for this pass.
    #[must_use]
    pub const fn is_vectorless(&self) -> bool {
        matches!(self.state, EmbeddingRunReportState::Vectorless { .. })
    }

    /// Whether a newer wire variant was preserved without being misread as a
    /// completed report.
    #[must_use]
    pub const fn is_unknown(&self) -> bool {
        matches!(self.state, EmbeddingRunReportState::Unknown)
    }

    /// Structurally eligible nodes, when the pass was configured.
    #[must_use]
    pub const fn eligible_count(&self) -> Option<u64> {
        match &self.state {
            EmbeddingRunReportState::Completed(CompletedEmbeddingRunReport {
                eligible_count,
                ..
            }) => Some(*eligible_count),
            EmbeddingRunReportState::Vectorless { .. } | EmbeddingRunReportState::Unknown => None,
        }
    }

    /// Provider-ready nodes, when the pass was configured.
    #[must_use]
    pub const fn prepared_count(&self) -> Option<u64> {
        match &self.state {
            EmbeddingRunReportState::Completed(CompletedEmbeddingRunReport {
                prepared_count,
                ..
            }) => Some(*prepared_count),
            EmbeddingRunReportState::Vectorless { .. } | EmbeddingRunReportState::Unknown => None,
        }
    }

    /// Typed structural omissions, when the pass was configured.
    #[must_use]
    pub fn ineligible(&self) -> Option<&[EmbeddingOmission]> {
        match &self.state {
            EmbeddingRunReportState::Completed(CompletedEmbeddingRunReport {
                ineligible, ..
            }) => Some(ineligible),
            EmbeddingRunReportState::Vectorless { .. } | EmbeddingRunReportState::Unknown => None,
        }
    }

    /// Typed invalid-UTF-8 omissions, when the pass was configured.
    #[must_use]
    pub fn invalid_utf8(&self) -> Option<&[EmbeddingInvalidUtf8]> {
        match &self.state {
            EmbeddingRunReportState::Completed(CompletedEmbeddingRunReport {
                invalid_utf8,
                ..
            }) => Some(invalid_utf8),
            EmbeddingRunReportState::Vectorless { .. } | EmbeddingRunReportState::Unknown => None,
        }
    }

    /// Atomic vector writes, when the pass was configured.
    #[must_use]
    pub const fn embedded(&self) -> Option<u64> {
        match &self.state {
            EmbeddingRunReportState::Completed(CompletedEmbeddingRunReport {
                embedded, ..
            }) => Some(*embedded),
            EmbeddingRunReportState::Vectorless { .. } | EmbeddingRunReportState::Unknown => None,
        }
    }

    /// Atomic terminal over-cap rejects, when the pass was configured.
    #[must_use]
    pub const fn rejected_over_cap(&self) -> Option<u64> {
        match &self.state {
            EmbeddingRunReportState::Completed(CompletedEmbeddingRunReport {
                rejected_over_cap,
                ..
            }) => Some(*rejected_over_cap),
            EmbeddingRunReportState::Vectorless { .. } | EmbeddingRunReportState::Unknown => None,
        }
    }

    /// Reported over-cap fallback projections, when the pass was configured.
    #[must_use]
    pub fn fallback_events(&self) -> Option<&[EmbeddingFallback]> {
        match &self.state {
            EmbeddingRunReportState::Completed(CompletedEmbeddingRunReport {
                fallback_events,
                ..
            }) => Some(fallback_events),
            EmbeddingRunReportState::Vectorless { .. } | EmbeddingRunReportState::Unknown => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn from_completed_parts(
        nodes_seen: u64,
        eligible_count: u64,
        prepared_count: u64,
        ineligible: Vec<EmbeddingOmission>,
        invalid_utf8: Vec<EmbeddingInvalidUtf8>,
        embedded: u64,
        rejected_over_cap: u64,
        fallback_events: Vec<EmbeddingFallback>,
    ) -> Result<Self, EmbeddingRunReportError> {
        // Assemble FIRST, validate the assembled candidate, publish only on Ok:
        // the candidate is inert until `validate_completed` accepts it, so no
        // partially-checked report can escape this constructor.
        let candidate = CompletedEmbeddingRunReport {
            nodes_seen,
            eligible_count,
            prepared_count,
            ineligible,
            invalid_utf8,
            embedded,
            rejected_over_cap,
            fallback_events,
        };
        validate_completed(&candidate)?;
        Ok(Self {
            state: EmbeddingRunReportState::Completed(candidate),
        })
    }
}

/// A report construction input is outside the raw-content fallback matrix.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum EmbeddingRunReportError {
    /// A platform-sized source count cannot fit the stable `u64` wire surface.
    #[error("embedding run report {field} cannot fit in u64")]
    NumericOverflow {
        /// The count or sum which overflowed.
        field: &'static str,
    },
    /// Preparation outcomes did not partition the supplied nodes exactly.
    #[error("embedding preparation counts do not partition nodes_seen")]
    PreparationPartitionMismatch {
        /// Supplied node count.
        nodes_seen: u64,
        /// Provider-ready count.
        prepared_count: u64,
        /// Structural/blank omission count.
        ineligible_count: u64,
        /// Invalid UTF-8 omission count.
        invalid_utf8_count: u64,
    },
    /// Eligible count fell outside the only safe preparation bounds.
    #[error("embedding eligible_count is inconsistent with preparation bounds")]
    EligibleCountOutOfBounds {
        /// Structurally eligible count before locator resolution.
        eligible_count: u64,
        /// Provider-ready count.
        prepared_count: u64,
        /// Invalid UTF-8 omission count.
        invalid_utf8_count: u64,
        /// Supplied node count.
        nodes_seen: u64,
        /// Bookkeeping rows that are necessarily pre-eligibility.
        bookkeeping_count: u64,
    },
    /// Atomic application counts did not cover every provider-ready input once.
    #[error("embedding application counts do not partition prepared_count")]
    AppliedOutcomeCountMismatch {
        /// Provider-ready input count.
        prepared_count: u64,
        /// Persisted vector count.
        embedded: u64,
        /// Persisted terminal reject count.
        rejected_over_cap: u64,
    },
    /// The terminal reject count and reported fallback count diverged.
    #[error("embedding fallback events do not equal rejected_over_cap")]
    FallbackRejectCountMismatch {
        /// Persisted terminal reject count.
        rejected_over_cap: u64,
        /// Reported fallback count.
        fallback_event_count: u64,
    },
    /// Only raw-content fallback events belong in this report.
    #[error("embedding run report received a non-content fallback event")]
    NonContentFallback,
    /// A split defers structural work and therefore cannot be a completed report.
    #[error("embedding run report cannot complete a split fallback")]
    SplitNotCompleted,
    /// The content value surface admitted an action other than split or reject.
    #[error("embedding run report received an unsupported fallback action")]
    UnsupportedFallbackAction,
    /// A completed content fallback must carry the exact canonical `reject` policy.
    #[error("completed embedding fallback policy must be `reject`, got `{policy}`")]
    FallbackPolicyNotReject {
        /// Untrusted/noncanonical wire token.
        policy: String,
    },
    /// Fallback records were not in strict canonical node order.
    #[error("embedding fallback nodes are not strictly increasing: `{previous}` then `{node}`")]
    FallbackNodesNotStrictlyIncreasing {
        /// Previous node identity.
        previous: String,
        /// Current duplicate/out-of-order identity.
        node: String,
    },
    /// A canonical report collection contained a duplicate or out-of-order node.
    #[error("embedding {collection} nodes are not strictly increasing: `{previous}` then `{node}`")]
    NodeListNotStrictlyIncreasing {
        /// Collection whose canonical order was violated.
        collection: &'static str,
        /// Previous node identity.
        previous: String,
        /// Current duplicate/out-of-order identity.
        node: String,
    },
    /// One node appeared in two mutually exclusive terminal/omission collections.
    #[error("embedding node `{node}` appears in both {first} and {second}")]
    NodeOutcomeOverlap {
        /// Overlapping canonical node identity.
        node: String,
        /// First collection containing the node.
        first: &'static str,
        /// Second collection containing the node.
        second: &'static str,
    },
}

/// One owned, typed structural omission from an embedding pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct EmbeddingOmission {
    node: String,
    reason: EmbeddingOmissionReason,
}

impl EmbeddingOmission {
    /// Omitted node's canonical identity.
    #[must_use]
    pub fn node(&self) -> &str {
        &self.node
    }

    /// Typed reason the node never entered the provider batch.
    #[must_use]
    pub const fn reason(&self) -> EmbeddingOmissionReason {
        self.reason
    }
}

impl From<&IneligibleEmbedding> for EmbeddingOmission {
    fn from(value: &IneligibleEmbedding) -> Self {
        Self {
            node: value.node_id().to_string(),
            reason: value.reason().into(),
        }
    }
}

/// The complete structural-omission vocabulary exposed by this content report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingOmissionReason {
    /// A registry bookkeeping anchor, not a semantic content node.
    Bookkeeping,
    /// No non-blank content was available to embed.
    NoContent,
    /// A source file whose bytes did not decode as UTF-8 — it HAS bytes, so
    /// reporting it as `NoContent` would be a falsehood.
    NonUtf8Source,
    /// The language's declaration classes the kind container or graph-only.
    DeclaredNotUnit,
    /// A lock file: navigated as a package graph, never embedded.
    LockFile,
}

impl From<EmbeddingIneligibleReason> for EmbeddingOmissionReason {
    fn from(value: EmbeddingIneligibleReason) -> Self {
        match value {
            EmbeddingIneligibleReason::Bookkeeping => Self::Bookkeeping,
            EmbeddingIneligibleReason::NoContent => Self::NoContent,
            EmbeddingIneligibleReason::NonUtf8Source => Self::NonUtf8Source,
            EmbeddingIneligibleReason::DeclaredNotUnit => Self::DeclaredNotUnit,
            EmbeddingIneligibleReason::LockFile => Self::LockFile,
        }
    }
}

/// One owned locator omission whose exact bytes were not UTF-8.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct EmbeddingInvalidUtf8 {
    node: String,
    path: Utf8PathBuf,
    start_byte: u64,
    end_byte: u64,
    valid_up_to: u64,
    error_len: Option<u64>,
}

impl EmbeddingInvalidUtf8 {
    /// Omitted node's canonical identity.
    #[must_use]
    pub fn node(&self) -> &str {
        &self.node
    }

    /// Source path of the anchored bytes, without retaining those bytes.
    #[must_use]
    pub fn path(&self) -> &camino::Utf8Path {
        &self.path
    }

    /// Inclusive start byte of the exact invalid-UTF-8 range.
    #[must_use]
    pub const fn start_byte(&self) -> u64 {
        self.start_byte
    }

    /// Exclusive end byte of the exact invalid-UTF-8 range.
    #[must_use]
    pub const fn end_byte(&self) -> u64 {
        self.end_byte
    }

    /// First invalid byte offset relative to the anchored range.
    #[must_use]
    pub const fn valid_up_to(&self) -> u64 {
        self.valid_up_to
    }

    /// Invalid sequence length when UTF-8 decoding can determine one.
    #[must_use]
    pub const fn error_len(&self) -> Option<u64> {
        self.error_len
    }
}

impl TryFrom<&InvalidUtf8Embedding> for EmbeddingInvalidUtf8 {
    type Error = EmbeddingRunReportError;

    fn try_from(value: &InvalidUtf8Embedding) -> Result<Self, Self::Error> {
        Ok(Self {
            node: value.target().node_id().to_string(),
            path: value.path().to_owned(),
            start_byte: value.start_byte(),
            end_byte: value.end_byte(),
            valid_up_to: checked_usize_to_u64("invalid_utf8.valid_up_to", value.valid_up_to())?,
            error_len: value
                .error_len()
                .map(|value| checked_usize_to_u64("invalid_utf8.error_len", value))
                .transpose()?,
        })
    }
}

/// One owned fallback record safe to serialize in an embedding run report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct EmbeddingFallback {
    node: String,
    field: EmbeddingFallbackField,
    model: String,
    tokens: Option<u64>,
    cap: u64,
    policy: String,
    outcome: EmbeddingFallbackOutcome,
    run_id: String,
}

impl EmbeddingFallback {
    /// Over-cap node's canonical identity.
    #[must_use]
    pub fn node(&self) -> &str {
        &self.node
    }

    /// The content phase this B1R report represents.
    #[must_use]
    pub const fn field(&self) -> EmbeddingFallbackField {
        self.field
    }

    /// Configured model identity, never provider credentials.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Reported token count, absent when the provider isolated the offender.
    #[must_use]
    pub const fn tokens(&self) -> Option<u64> {
        self.tokens
    }

    /// Effective per-model input cap.
    #[must_use]
    pub const fn cap(&self) -> u64 {
        self.cap
    }

    /// Canonical configured fallback policy token.
    #[must_use]
    pub fn policy(&self) -> &str {
        &self.policy
    }

    /// Resolved split or terminal-reject action.
    #[must_use]
    pub const fn outcome(&self) -> EmbeddingFallbackOutcome {
        self.outcome
    }

    /// Caller-provided run correlation id.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.run_id
    }
}

impl TryFrom<&FallbackEvent> for EmbeddingFallback {
    type Error = EmbeddingRunReportError;

    fn try_from(value: &FallbackEvent) -> Result<Self, Self::Error> {
        if value.field != FallbackField::Content {
            return Err(EmbeddingRunReportError::NonContentFallback);
        }
        if value.policy != "reject" {
            return Err(EmbeddingRunReportError::FallbackPolicyNotReject {
                policy: value.policy.clone(),
            });
        }
        let outcome = match value.outcome {
            FallbackAction::Split => return Err(EmbeddingRunReportError::SplitNotCompleted),
            FallbackAction::Reject => EmbeddingFallbackOutcome::Reject,
            FallbackAction::Resummarize { .. } => {
                return Err(EmbeddingRunReportError::UnsupportedFallbackAction);
            }
        };
        Ok(Self {
            node: value.node.clone(),
            field: EmbeddingFallbackField::Content,
            model: value.model.clone(),
            tokens: value.tokens,
            cap: checked_usize_to_u64("fallback.cap", value.cap)?,
            policy: value.policy.clone(),
            outcome,
            run_id: value.run_id.clone(),
        })
    }
}

/// The only fallback field valid for a raw-content embedding run report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingFallbackField {
    /// Raw content embedding.
    Content,
}

/// The terminal/deferred content fallback actions exposed by this report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingFallbackOutcome {
    /// Structural node splitting is deferred and cannot complete this report.
    Split,
    /// The over-cap condition was terminally persisted as a rejection.
    Reject,
}

fn checked_usize_to_u64(field: &'static str, value: usize) -> Result<u64, EmbeddingRunReportError> {
    u64::try_from(value).map_err(|_| EmbeddingRunReportError::NumericOverflow { field })
}

fn checked_len(field: &'static str, value: usize) -> Result<u64, EmbeddingRunReportError> {
    checked_usize_to_u64(field, value)
}

fn checked_add(field: &'static str, left: u64, right: u64) -> Result<u64, EmbeddingRunReportError> {
    left.checked_add(right)
        .ok_or(EmbeddingRunReportError::NumericOverflow { field })
}

/// Every completed-run invariant, checked over the ASSEMBLED candidate rather
/// than eight loose scalars/slices — the field set travels as one value so a
/// caller cannot silently transpose two same-typed counts at the call site.
fn validate_completed(
    candidate: &CompletedEmbeddingRunReport,
) -> Result<(), EmbeddingRunReportError> {
    let CompletedEmbeddingRunReport {
        nodes_seen,
        eligible_count,
        prepared_count,
        ineligible,
        invalid_utf8,
        embedded,
        rejected_over_cap,
        fallback_events,
    } = candidate;
    let (nodes_seen, eligible_count, prepared_count, embedded, rejected_over_cap) = (
        *nodes_seen,
        *eligible_count,
        *prepared_count,
        *embedded,
        *rejected_over_cap,
    );
    let ineligible_count = checked_len("ineligible_count", ineligible.len())?;
    let invalid_utf8_count = checked_len("invalid_utf8_count", invalid_utf8.len())?;
    let prepared_and_ineligible =
        checked_add("preparation_partition", prepared_count, ineligible_count)?;
    if checked_add(
        "preparation_partition",
        prepared_and_ineligible,
        invalid_utf8_count,
    )? != nodes_seen
    {
        return Err(EmbeddingRunReportError::PreparationPartitionMismatch {
            nodes_seen,
            prepared_count,
            ineligible_count,
            invalid_utf8_count,
        });
    }
    let bookkeeping_count = checked_len(
        "bookkeeping_count",
        ineligible
            .iter()
            .filter(|omission| omission.reason == EmbeddingOmissionReason::Bookkeeping)
            .count(),
    )?;
    let eligible_lower_bound =
        checked_add("eligible_lower_bound", prepared_count, invalid_utf8_count)?;
    let eligible_upper_bound = nodes_seen.checked_sub(bookkeeping_count).ok_or(
        EmbeddingRunReportError::NumericOverflow {
            field: "eligible_upper_bound",
        },
    )?;
    if eligible_count < eligible_lower_bound || eligible_count > eligible_upper_bound {
        return Err(EmbeddingRunReportError::EligibleCountOutOfBounds {
            eligible_count,
            prepared_count,
            invalid_utf8_count,
            nodes_seen,
            bookkeeping_count,
        });
    }
    validate_strict_node_order("ineligible", ineligible.iter().map(|value| value.node()))?;
    validate_strict_node_order(
        "invalid_utf8",
        invalid_utf8.iter().map(|value| value.node()),
    )?;
    if checked_add("applied_outcomes", embedded, rejected_over_cap)? != prepared_count {
        return Err(EmbeddingRunReportError::AppliedOutcomeCountMismatch {
            prepared_count,
            embedded,
            rejected_over_cap,
        });
    }
    let fallback_event_count = checked_len("fallback_event_count", fallback_events.len())?;
    if fallback_event_count != rejected_over_cap {
        return Err(EmbeddingRunReportError::FallbackRejectCountMismatch {
            rejected_over_cap,
            fallback_event_count,
        });
    }
    for event in fallback_events {
        if event.field != EmbeddingFallbackField::Content {
            return Err(EmbeddingRunReportError::NonContentFallback);
        }
        if event.policy != "reject" {
            return Err(EmbeddingRunReportError::FallbackPolicyNotReject {
                policy: event.policy.clone(),
            });
        }
        match event.outcome {
            EmbeddingFallbackOutcome::Reject => {}
            EmbeddingFallbackOutcome::Split => {
                return Err(EmbeddingRunReportError::SplitNotCompleted);
            }
        }
    }
    for pair in fallback_events.windows(2) {
        if pair[0].node >= pair[1].node {
            return Err(
                EmbeddingRunReportError::FallbackNodesNotStrictlyIncreasing {
                    previous: pair[0].node.clone(),
                    node: pair[1].node.clone(),
                },
            );
        }
    }
    let mut outcomes = BTreeMap::new();
    validate_disjoint_nodes(
        &mut outcomes,
        "ineligible",
        ineligible.iter().map(|value| value.node()),
    )?;
    validate_disjoint_nodes(
        &mut outcomes,
        "invalid_utf8",
        invalid_utf8.iter().map(|value| value.node()),
    )?;
    validate_disjoint_nodes(
        &mut outcomes,
        "fallback_events",
        fallback_events.iter().map(|value| value.node()),
    )?;
    Ok(())
}

fn validate_strict_node_order<'a>(
    collection: &'static str,
    nodes: impl IntoIterator<Item = &'a str>,
) -> Result<(), EmbeddingRunReportError> {
    let mut previous: Option<&str> = None;
    for node in nodes {
        if let Some(previous_node) = previous
            && previous_node >= node
        {
            return Err(EmbeddingRunReportError::NodeListNotStrictlyIncreasing {
                collection,
                previous: previous_node.to_owned(),
                node: node.to_owned(),
            });
        }
        previous = Some(node);
    }
    Ok(())
}

fn validate_disjoint_nodes<'a>(
    outcomes: &mut BTreeMap<&'a str, &'static str>,
    collection: &'static str,
    nodes: impl IntoIterator<Item = &'a str>,
) -> Result<(), EmbeddingRunReportError> {
    for node in nodes {
        if let Some(first) = outcomes.insert(node, collection) {
            return Err(EmbeddingRunReportError::NodeOutcomeOverlap {
                node: node.to_owned(),
                first,
                second: collection,
            });
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum EmbeddingRunReportWire {
    Vectorless {
        nodes_seen: u64,
    },
    Completed {
        nodes_seen: u64,
        eligible_count: u64,
        prepared_count: u64,
        ineligible: Vec<EmbeddingOmissionWire>,
        invalid_utf8: Vec<EmbeddingInvalidUtf8Wire>,
        embedded: u64,
        rejected_over_cap: u64,
        fallback_events: Vec<EmbeddingFallbackWire>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct EmbeddingOmissionWire {
    node: String,
    reason: EmbeddingOmissionReasonWire,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EmbeddingOmissionReasonWire {
    Bookkeeping,
    NoContent,
    NonUtf8Source,
    DeclaredNotUnit,
    LockFile,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct EmbeddingInvalidUtf8Wire {
    node: String,
    path: Utf8PathBuf,
    start_byte: u64,
    end_byte: u64,
    valid_up_to: u64,
    error_len: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct EmbeddingFallbackWire {
    node: String,
    field: EmbeddingFallbackFieldWire,
    model: String,
    tokens: Option<u64>,
    cap: u64,
    policy: String,
    outcome: EmbeddingFallbackOutcomeWire,
    run_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EmbeddingFallbackFieldWire {
    Content,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EmbeddingFallbackOutcomeWire {
    Split,
    Reject,
    #[serde(other)]
    Unknown,
}

impl Serialize for EmbeddingRunReport {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.to_wire().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for EmbeddingRunReport {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = EmbeddingRunReportWire::deserialize(deserializer)?;
        Self::from_wire(wire).map_err(serde::de::Error::custom)
    }
}

impl EmbeddingRunReport {
    fn to_wire(&self) -> EmbeddingRunReportWire {
        match &self.state {
            EmbeddingRunReportState::Vectorless { nodes_seen } => {
                EmbeddingRunReportWire::Vectorless {
                    nodes_seen: *nodes_seen,
                }
            }
            EmbeddingRunReportState::Completed(completed) => EmbeddingRunReportWire::Completed {
                nodes_seen: completed.nodes_seen,
                eligible_count: completed.eligible_count,
                prepared_count: completed.prepared_count,
                ineligible: completed
                    .ineligible
                    .iter()
                    .map(|value| EmbeddingOmissionWire {
                        node: value.node.clone(),
                        reason: match value.reason {
                            EmbeddingOmissionReason::Bookkeeping => {
                                EmbeddingOmissionReasonWire::Bookkeeping
                            }
                            EmbeddingOmissionReason::NoContent => {
                                EmbeddingOmissionReasonWire::NoContent
                            }
                            EmbeddingOmissionReason::NonUtf8Source => {
                                EmbeddingOmissionReasonWire::NonUtf8Source
                            }
                            EmbeddingOmissionReason::DeclaredNotUnit => {
                                EmbeddingOmissionReasonWire::DeclaredNotUnit
                            }
                            EmbeddingOmissionReason::LockFile => {
                                EmbeddingOmissionReasonWire::LockFile
                            }
                        },
                    })
                    .collect(),
                invalid_utf8: completed
                    .invalid_utf8
                    .iter()
                    .map(|value| EmbeddingInvalidUtf8Wire {
                        node: value.node.clone(),
                        path: value.path.clone(),
                        start_byte: value.start_byte,
                        end_byte: value.end_byte,
                        valid_up_to: value.valid_up_to,
                        error_len: value.error_len,
                    })
                    .collect(),
                embedded: completed.embedded,
                rejected_over_cap: completed.rejected_over_cap,
                fallback_events: completed
                    .fallback_events
                    .iter()
                    .map(|value| EmbeddingFallbackWire {
                        node: value.node.clone(),
                        field: EmbeddingFallbackFieldWire::Content,
                        model: value.model.clone(),
                        tokens: value.tokens,
                        cap: value.cap,
                        policy: value.policy.clone(),
                        outcome: match value.outcome {
                            EmbeddingFallbackOutcome::Split => EmbeddingFallbackOutcomeWire::Split,
                            EmbeddingFallbackOutcome::Reject => {
                                EmbeddingFallbackOutcomeWire::Reject
                            }
                        },
                        run_id: value.run_id.clone(),
                    })
                    .collect(),
            },
            EmbeddingRunReportState::Unknown => EmbeddingRunReportWire::Unknown,
        }
    }

    fn from_wire(wire: EmbeddingRunReportWire) -> Result<Self, EmbeddingRunReportError> {
        let EmbeddingRunReportWire::Completed {
            nodes_seen,
            eligible_count,
            prepared_count,
            ineligible,
            invalid_utf8,
            embedded,
            rejected_over_cap,
            fallback_events,
        } = wire
        else {
            return Ok(match wire {
                EmbeddingRunReportWire::Vectorless { nodes_seen } => Self::vectorless(nodes_seen),
                EmbeddingRunReportWire::Unknown => Self {
                    state: EmbeddingRunReportState::Unknown,
                },
                EmbeddingRunReportWire::Completed { .. } => unreachable!("completed matched above"),
            });
        };

        let mut projected_omissions = Vec::with_capacity(ineligible.len());
        for value in ineligible {
            let reason = match value.reason {
                EmbeddingOmissionReasonWire::Bookkeeping => EmbeddingOmissionReason::Bookkeeping,
                EmbeddingOmissionReasonWire::NoContent => EmbeddingOmissionReason::NoContent,
                EmbeddingOmissionReasonWire::NonUtf8Source => {
                    EmbeddingOmissionReason::NonUtf8Source
                }
                EmbeddingOmissionReasonWire::DeclaredNotUnit => {
                    EmbeddingOmissionReason::DeclaredNotUnit
                }
                EmbeddingOmissionReasonWire::LockFile => EmbeddingOmissionReason::LockFile,
                EmbeddingOmissionReasonWire::Unknown => return Ok(Self::unknown()),
            };
            projected_omissions.push(EmbeddingOmission {
                node: value.node,
                reason,
            });
        }
        let projected_invalid_utf8 = invalid_utf8
            .into_iter()
            .map(|value| EmbeddingInvalidUtf8 {
                node: value.node,
                path: value.path,
                start_byte: value.start_byte,
                end_byte: value.end_byte,
                valid_up_to: value.valid_up_to,
                error_len: value.error_len,
            })
            .collect();
        let mut projected_fallbacks = Vec::with_capacity(fallback_events.len());
        for value in fallback_events {
            if matches!(value.field, EmbeddingFallbackFieldWire::Unknown)
                || matches!(value.outcome, EmbeddingFallbackOutcomeWire::Unknown)
            {
                return Ok(Self::unknown());
            }
            let outcome = match value.outcome {
                EmbeddingFallbackOutcomeWire::Split => EmbeddingFallbackOutcome::Split,
                EmbeddingFallbackOutcomeWire::Reject => EmbeddingFallbackOutcome::Reject,
                EmbeddingFallbackOutcomeWire::Unknown => unreachable!("returned above"),
            };
            projected_fallbacks.push(EmbeddingFallback {
                node: value.node,
                field: EmbeddingFallbackField::Content,
                model: value.model,
                tokens: value.tokens,
                cap: value.cap,
                policy: value.policy,
                outcome,
                run_id: value.run_id,
            });
        }
        Self::from_completed_parts(
            nodes_seen,
            eligible_count,
            prepared_count,
            projected_omissions,
            projected_invalid_utf8,
            embedded,
            rejected_over_cap,
            projected_fallbacks,
        )
    }

    const fn unknown() -> Self {
        Self {
            state: EmbeddingRunReportState::Unknown,
        }
    }
}

/// Why one walked file was skipped rather than built into the graph.
///
/// A typed enum (never a free-text string) so a caller can branch on the
/// reason instead of string-matching it — the same discipline
/// `hylla_storage::StorageError`'s own doc comment describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkipReason {
    /// A paged document with no reader. No ingest writes this now: such a file
    /// refuses the ingest (`crate::unparseable::Unparseable`). The variant
    /// stays so a stored report still reads.
    NoDocLoaderConfigured,
}

impl std::fmt::Display for SkipReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SkipReason::NoDocLoaderConfigured => {
                write!(f, "no DocLoader configured for this pipeline")
            }
        }
    }
}

/// One skipped file, paired with why it was skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedFile {
    /// The path (as yielded by the walk) that was skipped.
    pub path: Utf8PathBuf,
    /// Why this file was skipped rather than built.
    pub reason: SkipReason,
}

/// One language's declared embedding rule, as THIS ingest read it.
///
/// A declaration nothing reports is indistinguishable from a hardcode, so the
/// kinds are copied out of the declaration the host handed in rather than
/// re-stated: a reader compares these lists against their own settings rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageEmbeddingRule {
    /// The language the declaration covers, as routed from file extension.
    pub language: String,
    /// Kinds declared `unit`: their own content is embedded.
    pub content_embedded_kinds: Vec<String>,
    /// Kinds declared `container`: only their summary is embedded.
    pub summary_only_kinds: Vec<String>,
    /// Kinds declared `graph_only`: never summarized, never embedded.
    pub graph_only_kinds: Vec<String>,
}

/// Which per-language embedding rules governed this ingest.
///
/// `Undeclared` is stated rather than rendered as an empty list: a host that
/// handed in no declaration at all and a host whose declaration happened to
/// cover nothing this walk reached must not read the same.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum EmbeddingRuleProvenance {
    /// No per-language declaration was supplied to this pipeline.
    #[default]
    Undeclared,
    /// One entry per language whose nodes this ingest built.
    Declared {
        /// Ordered by language.
        languages: Vec<LanguageEmbeddingRule>,
    },
}

/// What the declared content split did to this ingest's units.
///
/// Reported because the user declared a size and the system acted on it: a unit
/// that silently became eleven nodes is exactly what NO SILENT CAPS forbids —
/// its id is gone from the graph and a caller holding that id finds nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentSplitReport {
    /// The declared character size that governed this walk; `None` only on a
    /// report that names no size, such as an empty default.
    #[serde(default)]
    pub limit_chars: Option<usize>,
    /// Every unit that became pieces, ordered by path id.
    #[serde(default)]
    pub units: Vec<SplitUnit>,
}

impl ContentSplitReport {
    /// Nothing exceeded the declared size.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.units.is_empty()
    }
}

/// One walked code language that no language server served, and how many files
/// of it the walk yielded. Those files carry nodes and NO cross-file edge.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct UnservedLanguage {
    /// Parser language name, lowercase.
    pub language: String,
    /// Files of this language the walk yielded.
    pub files: u64,
}

/// One language server this ingest queried whose declaration names no ready
/// signal, so nothing but a probe said it had finished loading.
///
/// A server that answers while it is still loading answers empty, and an empty
/// answer reads the same as code that calls nothing. Only the server's own
/// declared signal tells the two apart, so its absence is named.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ServerWithoutReadySignal {
    /// Parser language name, lowercase.
    pub language: String,
    /// Server executable, as declared.
    pub command: String,
}

/// The one wording of what a missing ready signal means, shared by every
/// surface that reports it.
pub const NO_READY_SIGNAL_WARNING: &str = "No ready signal is declared for these language \
     servers. If one answered while it was still loading, calls and other cross-file edges are \
     missing. Declare a signal with `hylla lsp add <language> --ready-signal`.";

/// Why a served language has no `implements` edges that could be read as
/// evidence about its code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImplementsGapReason {
    /// Its server does not advertise `implementationProvider`, so it was never
    /// asked.
    ServerCannotAnswer,
    /// Its declared rules class no declaration as implementable, so there was
    /// nothing to ask about. Go ships this way: its types are declared `unit`.
    NothingDeclaredImplementable,
}

/// One served language whose `implements` edges were never asked for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ImplementsGap {
    /// Parser language name, lowercase.
    pub language: String,
    /// Why nothing was asked.
    pub reason: ImplementsGapReason,
}

/// Why a body-less container declaration has no edge to its body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeclaredBodyGapReason {
    /// The server placed its body nowhere inside the ingested tree.
    ServerPlacedNowhere,
    /// Its name does not occur in its own span, so there was no position to
    /// ask the server at.
    NameAbsentFromSpan,
}

/// One body-less container declaration — Rust's `mod x;` — with no edge to its
/// body. It is offered for a summary with nothing below it, so its summary and
/// every summary above it are grounded in nothing the body says.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DeclaredBodyGap {
    /// The declaration's node id.
    pub node_id: String,
    /// Why no edge was built.
    pub reason: DeclaredBodyGapReason,
}

/// A declaration whose calls may be incomplete. A server that places no
/// callable and one that never answers give different evidence.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CallHierarchyGap {
    /// The declaration's node id.
    pub node_id: String,
    /// Why an answer is missing. Absent when the server placed no callable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Root-relative source file, if recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl CallHierarchyGap {
    /// Older receipts only identify the declaration, not its source file.
    pub(crate) fn location_and_reason(&self) -> (&str, &str) {
        (
            self.path.as_deref().unwrap_or(&self.node_id),
            self.reason.as_deref().unwrap_or("no callable placed"),
        )
    }
}

/// Counts for a single file, or a declaration when an old receipt lacks a path.
#[derive(Debug, Default)]
pub struct GapFile<'a> {
    /// Affected functions or imported uses.
    pub count: usize,
    /// Distinct reasons for this location.
    pub reasons: std::collections::BTreeSet<&'a str>,
}

/// A bounded preview of a full set of call or import gaps.
#[derive(Debug, Default)]
pub struct GapSummary<'a> {
    /// Functions or uses, including those not shown.
    pub total: usize,
    /// Counts across every location.
    pub by_reason: BTreeMap<&'a str, usize>,
    /// First ten locations in lexical order.
    pub files: BTreeMap<&'a str, GapFile<'a>>,
    /// Locations not shown.
    pub more_files: usize,
    /// First ten affected call declarations and their reasons, in receipt order.
    pub examples: Vec<(&'a str, &'a str)>,
}

impl<'a> GapSummary<'a> {
    /// Preview functions whose calls may be incomplete.
    pub fn calls(gaps: &'a [CallHierarchyGap]) -> Self {
        Self::group(gaps.iter().map(|gap| {
            let (path, reason) = gap.location_and_reason();
            (path, reason, Some(gap.node_id.as_str()))
        }))
    }

    /// Preview imported uses whose targets may be incomplete.
    pub fn imports(gaps: &'a [crate::lsp::imports::UnresolvedImport]) -> Self {
        Self::group(gaps.iter().map(|gap| {
            (
                gap.path.as_str(),
                gap.reason.as_deref().unwrap_or("no target found"),
                None,
            )
        }))
    }

    fn group(rows: impl Iterator<Item = (&'a str, &'a str, Option<&'a str>)>) -> Self {
        const LIMIT: usize = 10;
        let mut summary = Self::default();
        for (path, reason, node) in rows {
            summary.total += 1;
            *summary.by_reason.entry(reason).or_default() += 1;
            let file = summary.files.entry(path).or_default();
            file.count += 1;
            file.reasons.insert(reason);
            if let Some(id) = node
                && summary.examples.len() < LIMIT
            {
                summary.examples.push((id, reason));
            }
        }
        summary.more_files = summary.files.len().saturating_sub(LIMIT);
        summary.files = summary.files.into_iter().take(LIMIT).collect();
        summary
    }
}

/// Why a re-exporting statement has no edge to what it exposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReExportGapReason {
    /// The server named no definition, in the tree or outside it, for this
    /// name — an answer on the statement itself names none: tsserver places a
    /// name its module does not export there. Judged per name, so one bad
    /// name beside good ones is still reported. A server refusing
    /// go-to-definition fails the ingest instead: bage sends `definition`
    /// unchecked, so the server's own refusal is the error.
    ServerPlacedNowhere,
    /// The statement holds no node of a declared name kind, so there was no
    /// position to ask at: Rust's `pub use super::*` names only keywords.
    NoNameToPlace,
    /// The server placed the name only at the re-exporting node itself —
    /// `export * from "./index"` inside `index.ts` — so it exposes nothing
    /// that node does not already hold.
    ReExportsItself,
}

/// One exposed name, or a statement with none, left with no edge to what it
/// exposes. The node holding it is summarised without what it forwards, so
/// the gap is named rather than read as "re-exports nothing".
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ReExportGap {
    /// The re-exporting node's id.
    pub node_id: String,
    /// Root-relative path of the file holding the statement.
    pub path: String,
    /// One-based line of the name, or of the statement when it has none.
    pub line: u32,
    /// The name's source text; `None` when the statement has no name.
    #[serde(default)]
    pub name: Option<String>,
    /// Why no edge was built.
    pub reason: ReExportGapReason,
}

/// The result of one `IngestPipeline::ingest` call.
///
/// Every count describes THIS call only, matching the same "no folded-in
/// running totals" contract `hylla_model::ApplyReport` documents, so a
/// caller can verify "this ingest did what I expected" independent of prior
/// ingest history.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct IngestReport {
    /// This call's durable LSP trace destination; absent means tracing was disabled.
    #[serde(default)]
    pub request_trace_path: Option<camino::Utf8PathBuf>,
    /// Total files the repo walk yielded, before routing/skip decisions.
    pub files_walked: u64,
    /// Files actually built into nodes/edges and applied to storage.
    pub files_ingested: u64,
    /// Always `skipped.len() as u64`, and zero from any current ingest: a
    /// walked file that cannot be built refuses the ingest instead.
    pub files_skipped: u64,
    /// Every skipped file with its reason.
    pub skipped: Vec<SkippedFile>,
    /// Nodes written by this ingest's `Storage::apply` call, read straight
    /// off the real `hylla_model::ApplyReport`.
    pub nodes_written: u64,
    /// Edges written — see [`Self::nodes_written`].
    pub edges_written: u64,
    /// Content-addressed blobs stored while building doc-pipeline files
    /// (Layer0 raw bytes + one Layer1 page image per page).
    pub blobs_stored: u64,
    /// Previously-open version windows closed by this ingest's `apply`
    /// call — a positive count on a re-ingest is the caller's proof real
    /// time-travel happened rather than an in-place overwrite.
    pub windows_closed: u64,
    /// Always [`ReconcileReport::empty`]: ingest refuses on GDD working rows
    /// and never sweeps them. Kept so the report's wire shape
    /// does not change.
    pub reconcile: ReconcileReport,
    /// Languages this ingest walked that lost cross-file edges: no server ran
    /// for them, and no declaration says they need none. Their nodes are built;
    /// their CROSS-FILE edges do not exist and were not guessed.
    ///
    /// Reported rather than left silent because a missing edge is invisible in
    /// the graph: a reader who cannot see the gap reads an incomplete dependency
    /// picture as a complete one, and every summary above it inherits that.
    ///
    /// A language whose declaration says it needs no server — json, markdown,
    /// the `text` fallback — is absent: it had no cross-file reference for a
    /// server to resolve, so it lost nothing, and naming it would bury the
    /// language that did.
    #[serde(default)]
    pub unserved_languages: Vec<UnservedLanguage>,
    /// Servers this ingest queried that declare no ready signal, sorted by
    /// language. Their edges rest on a probe alone; see
    /// [`NO_READY_SIGNAL_WARNING`]. Empty means every queried server declared
    /// one, or none was queried.
    #[serde(default)]
    pub servers_without_ready_signal: Vec<ServerWithoutReadySignal>,
    /// Served languages whose `implements` edges were never asked for, and why.
    ///
    /// Zero `implements` edges looks the same whether nothing implements
    /// anything or nobody asked, and a summary built on the graph cannot tell
    /// the two apart — so the second case is named here. Sorted by language.
    #[serde(default)]
    pub implements_gaps: Vec<ImplementsGap>,
    /// Body-less container declarations left with no edge to their body, and
    /// why. Each is offered for a summary grounded in nothing, and every
    /// container above it waits on that summary, so the gap is named here
    /// rather than read as a complete graph. Sorted by node id.
    #[serde(default)]
    pub declared_body_gaps: Vec<DeclaredBodyGap>,
    /// Declarations with incomplete call hierarchy answers, sorted by node id.
    /// Missing edges are not evidence that a declaration calls nothing.
    #[serde(default)]
    pub call_hierarchy_gaps: Vec<CallHierarchyGap>,
    /// Re-exporting statements left with no edge to what they expose, and
    /// why. Sorted by path, then line.
    #[serde(default)]
    pub re_export_gaps: Vec<ReExportGap>,
    /// Per-lockfile within-corpus dependency-graph materialization results —
    /// one entry per discovered lockfile a reader exists for, whose
    /// `deps.Package`/`depends_on` graph was folded into THIS ingest's atomic
    /// apply. Each carries `packages_written`/`edges_written`/`edges_unresolved`
    /// so a caller sees exactly how complete each lockfile's graph is —
    /// unresolved (ambiguous/absent) children are REPORTED here, never silently
    /// dropped (NO SILENT CAPS). A lockfile its reader refused has an entry
    /// naming the reader and its reason, and no graph. Empty on a repo with no
    /// lockfile.
    #[serde(default)]
    pub lockfile_dependencies: Vec<LockfileDependencyReport>,
    /// The declared skip list this ingest applied, each list with its layer.
    /// The files it kept out are named once, in [`Self::not_read`] under
    /// "On the skip list". Older wire reports deserialize as "no list
    /// recorded".
    #[serde(default)]
    pub skip_list: SkipListReport,
    /// Value-only content-embedding result for this ingest call. It never
    /// contains source text, embedding vectors, provider internals, or
    /// credentials. Older wire reports without this field deserialize as the
    /// honest vectorless default.
    #[serde(default)]
    pub embedding: EmbeddingRunReport,
    /// The per-language embedding-rule declarations that governed the nodes
    /// this ingest built — the traceable half of "units are declared, never
    /// compiled". Older wire reports deserialize as `Undeclared`.
    #[serde(default)]
    pub embedding_rules: EmbeddingRuleProvenance,
    /// Every unit the declared content split divided into `_N` pieces. Older
    /// wire reports deserialize as "nothing split", which is what a binary
    /// without the transform did.
    #[serde(default)]
    pub content_splits: ContentSplitReport,
    /// Summary vectors written for summaries this ingest carried forward. Not
    /// part of [`Self::embedding`], which partitions CONTENT inputs; without
    /// it a reader cannot tell a carried summary was re-embedded. Older wire
    /// reports deserialize as zero, which is what they wrote.
    #[serde(default)]
    pub carried_summary_vectors: u64,
    /// Imported names with missing answers, in path and line order. A deadline
    /// can leave one target unknown while other targets still have edges.
    /// Older wire reports deserialize as none.
    #[serde(default)]
    pub unresolved_imports: Vec<crate::lsp::imports::UnresolvedImport>,
    /// The rows this ingest found identical to the open ones it would have
    /// replaced, and so left open instead of writing again. Not counted in
    /// [`Self::nodes_written`] or [`Self::edges_written`]. Older wire reports
    /// deserialize as zero: those binaries rewrote every row.
    #[serde(default)]
    pub unchanged: UnchangedReport,
    /// The Markdown links this ingest wrote no edge for, counted by reason.
    /// Older wire reports deserialize as zero: those binaries read no link.
    #[serde(default)]
    pub doc_links: DocLinkReport,
    /// The ignore patterns this call declared beyond `.gitignore`. A re-ingest
    /// without one refuses again on what it named; a file ignored now that an
    /// earlier ingest built is evicted like any file gone from the walk.
    #[serde(default)]
    pub ignore_patterns: Vec<String>,
    /// Files those patterns removed from this ingest. Not counted in
    /// [`Self::files_walked`].
    #[serde(default)]
    pub files_ignored_by_call: u64,
    /// Files Hylla itself left out before routing — the skip list, dot
    /// paths, build surfaces, `.env` — each named. Not counted in
    /// [`Self::files_walked`].
    #[serde(default)]
    pub not_read: crate::not_read::NotRead,
    /// The plain-text split, when this ingest took it: the default for a text
    /// file with no parser. `None` when no file went that way.
    #[serde(default)]
    pub plain_text: Option<PlainTextReport>,
    /// Present when this ingest was declared structural-only:
    /// what the published graph lacks, in words a reader acts on. `None` on
    /// every embedding ingest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structural_only: Option<StructuralOnlyReport>,
}

/// What a re-ingest kept: files whose every node row was identical to the
/// open row before it, and the node and edge rows of those files and of
/// unchanged nodes outside any file. A kept node whose outbound edges changed
/// still counts: its row and its unchanged edges stay open. Counted work: an unchanged re-ingest keeps every
/// row and writes none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UnchangedReport {
    /// Walked files left whole, their eviction skipped.
    pub files: u64,
    /// Node rows left open, not rewritten.
    pub nodes: u64,
    /// Edge rows left open, not rewritten.
    pub edges: u64,
}

/// The Markdown links an ingest read but wrote no `links-to` edge for, and the
/// links whose heading it could not find. Counts only: each link is in its
/// file's bytes, and a count says how many a reader would miss in the graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DocLinkReport {
    /// Links to a file that is not in the artifact: missing, left out of the
    /// walk, a folder, outside the root, or a reference no definition names.
    pub outside_artifact: u64,
    /// Links with a scheme (`https:`, `mailto:`), an autolink, or a
    /// `//host` link: they name no file of the artifact.
    pub with_scheme: u64,
    /// Links to the very block that holds them: an edge may not loop.
    pub self_links: u64,
    /// Links whose fragment names no heading and no HTML anchor (`<a id>`,
    /// `<a name>`) of the target file. Each still
    /// has its edge, to the file. The fragment itself is not kept: an edge has
    /// no stored field for it, so this count is the only trace of the miss.
    pub anchor_misses: u64,
}

/// What a structural-only ingest owes its reader: the graph
/// has no embeddings and no summaries, and it says so before anyone searches
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuralOnlyReport {
    /// The warning, in words a reader acts on.
    pub warning: String,
}

impl StructuralOnlyReport {
    /// The report every structural-only ingest carries.
    #[must_use]
    pub fn new() -> Self {
        Self {
            warning: STRUCTURAL_ONLY_WARNING.to_owned(),
        }
    }
}

impl Default for StructuralOnlyReport {
    fn default() -> Self {
        Self::new()
    }
}

/// The one wording of the structural-only warning, shared by every surface
/// that reports such an ingest.
pub const STRUCTURAL_ONLY_WARNING: &str = "Structural-only ingest: no embeddings and no \
     summaries were written. Vector search cannot find these nodes by meaning. Every node and \
     the artifact are labelled `structural_only`. Ingest again with embeddings to make them \
     searchable.";

/// What an ingest owes a reader whose files were split as plain text:
/// a loud warning that the result is weaker, the label its nodes
/// carry, the splitter version and the size used, and every file it split.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlainTextReport {
    /// The warning, in words a reader acts on.
    pub warning: String,
    /// The label every such node, and the artifact, carries.
    pub label: String,
    /// Version of the splitting rule that cut them.
    pub splitter_version: u32,
    /// The declared size, in characters, they were cut at.
    pub size_chars: usize,
    /// Every file split this way, in path order.
    pub files: Vec<camino::Utf8PathBuf>,
}

impl PlainTextReport {
    /// The report for `files` split at `size_chars`.
    #[must_use]
    pub fn new(files: Vec<camino::Utf8PathBuf>, size_chars: usize) -> Self {
        let count = files.len();
        let noun = if count == 1 { "file was" } else { "files were" };
        Self {
            warning: format!(
                "WEAKER RESULT: {count} {noun} split as plain text, because Hylla has no parser for them. \
                 Their pieces follow blank lines, lines and spaces up to {size_chars} characters, \
                 not the file's own structure. Help us do better: open an issue with a sample \
                 (CONTRIBUTING.md, \"Formats Hylla can't parse yet\")."
            ),
            label: crate::builder::plain::PLAIN_TEXT_LABEL.to_owned(),
            splitter_version: crate::split::SPLITTER_VERSION,
            size_chars,
            files,
        }
    }

    /// The label this split puts on its nodes and on the artifact.
    #[must_use]
    pub fn split_label(&self) -> hylla_model::SplitLabel {
        hylla_model::SplitLabel {
            label: self.label.as_str().into(),
            splitter_version: self.splitter_version,
            size_chars: u64::try_from(self.size_chars).expect("a declared size fits in u64"),
        }
    }
}

#[cfg(test)]
mod tests {
    use bage::{
        hashing::{XxHasher, raw_hash},
        region::hash_region,
    };
    use hylla_llm::EmbedOutcome;
    use hylla_model::{
        ArtifactRef, HashHex, Locator, Node, NodeCore, NodeIdBuilder, SLOT_ANCHOR_KIND, Scope,
        Snapshot, SnapshotWindow,
    };
    use pretty_assertions::assert_eq;
    use smol_str::SmolStr;

    use super::*;
    use crate::embedding::{
        ContentFallback, EmbeddingCapability, EmbeddingPlan, EmbeddingUnits,
        lower_content_outcomes, plan_content_embeddings, resolve_embedding_inputs,
    };

    fn embedding_scope() -> Scope {
        Scope::Artifact(ArtifactRef::new("example", "main").unwrap())
    }

    fn split_id(name: &str) -> hylla_model::NodeId {
        NodeIdBuilder::new(embedding_scope().artifact().unwrap())
            .segment(name)
            .build()
    }

    fn hash(bytes: &[u8]) -> HashHex {
        HashHex::parse(raw_hash(&XxHasher, bytes)).unwrap()
    }

    fn locator(path: &str, bytes: &[u8], start_byte: u64, end_byte: u64) -> Locator {
        let start = usize::try_from(start_byte).unwrap();
        let end = usize::try_from(end_byte).unwrap();
        Locator {
            file_path: Utf8PathBuf::from(path),
            start_byte,
            end_byte,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 0,
            region_hash: HashHex::parse(hash_region(bytes, start, end)).unwrap(),
            file_raw_hash: hash(bytes),
            file_norm_hash: hash(bytes),
        }
    }

    fn embedding_node(name: &str, content: Option<&str>, locator: Option<Locator>) -> Node {
        let scope = embedding_scope();
        let id = NodeIdBuilder::new(scope.artifact().unwrap())
            .segment(name)
            .build();
        Node {
            core: NodeCore {
                id,
                scope,
                kind: SmolStr::new("doc.Section"),
                name: SmolStr::new(name),
                locator,
                content: content.map(str::to_owned),
                ..Default::default()
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
            position: None,
        }
    }

    fn completed_embedding_report() -> EmbeddingRunReport {
        let source = "SENTINEL_SOURCE_VECTOR_AND_PROVIDER_SECRET";
        let invalid_bytes = b"\xffx";
        let embedded = embedding_node("a", Some(source), None);
        let no_content = embedding_node("b", Some(" \t"), None);
        let mut bookkeeping = embedding_node("c", Some("not embeddable"), None);
        bookkeeping.core.kind = SmolStr::new(SLOT_ANCHOR_KIND);
        let invalid_utf8 = embedding_node(
            "d",
            None,
            Some(locator(
                "source.bin",
                invalid_bytes,
                0,
                invalid_bytes.len() as u64,
            )),
        );
        let over_cap = embedding_node("e", Some("too long"), None);
        let plan = match plan_content_embeddings(
            EmbeddingCapability::Configured {
                dim: std::num::NonZeroU32::new(2).unwrap(),
            },
            &embedding_scope(),
            &EmbeddingUnits::default(),
            [
                &over_cap,
                &invalid_utf8,
                &bookkeeping,
                &no_content,
                &embedded,
            ],
        )
        .unwrap()
        {
            EmbeddingPlan::Ready(plan) => plan,
            EmbeddingPlan::Vectorless { .. } => panic!("configured capability must prepare"),
        };
        let batch = resolve_embedding_inputs(plan, |_| Ok(invalid_bytes.to_vec())).unwrap();
        let apply_plan = lower_content_outcomes(
            batch,
            vec![
                EmbedOutcome::Embedded(vec![13.25, 13.25]),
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
        EmbeddingRunReport::completed(
            apply_plan.preparation_report(),
            apply_plan.fallback_events(),
            EmbeddingApplyReport {
                embedded: 1,
                rejected_over_cap: 1,
            },
        )
        .unwrap()
    }

    #[test]
    fn default_report_is_all_zero_and_no_skips() {
        let r = IngestReport::default();
        assert_eq!(r.files_walked, 0);
        assert_eq!(r.files_ingested, 0);
        assert_eq!(r.files_skipped, 0);
        assert!(r.skipped.is_empty());
        assert_eq!(r.nodes_written, 0);
        assert_eq!(r.edges_written, 0);
        assert_eq!(r.blobs_stored, 0);
        assert_eq!(r.windows_closed, 0);
        assert!(r.reconcile.is_clean());
        assert!(r.unserved_languages.is_empty());
        assert_eq!(r.embedding, EmbeddingRunReport::default());
    }

    #[test]
    fn embedding_run_report_default_and_vectorless_serde_are_stable() {
        let report = EmbeddingRunReport::default();
        assert_eq!(report, EmbeddingRunReport::vectorless(0));
        assert!(report.is_vectorless());
        assert_eq!(report.nodes_seen(), Some(0));
        assert_eq!(report.eligible_count(), None);
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::json!({"type": "vectorless", "nodes_seen": 0})
        );
        let back: EmbeddingRunReport =
            serde_json::from_value(serde_json::to_value(&report).unwrap()).unwrap();
        assert_eq!(back, report);
    }

    #[test]
    fn completed_embedding_run_report_projects_exact_safe_values_and_round_trips() {
        let report = completed_embedding_report();
        assert!(!report.is_vectorless());
        assert_eq!(report.nodes_seen(), Some(5));
        assert_eq!(report.eligible_count(), Some(3));
        assert_eq!(report.prepared_count(), Some(2));
        assert_eq!(report.embedded(), Some(1));
        assert_eq!(report.rejected_over_cap(), Some(1));

        let omissions = report.ineligible().unwrap();
        assert_eq!(omissions.len(), 2);
        assert_eq!(omissions[0].node(), "example@main/b");
        assert_eq!(omissions[0].reason(), EmbeddingOmissionReason::NoContent);
        assert_eq!(omissions[1].node(), "example@main/c");
        assert_eq!(omissions[1].reason(), EmbeddingOmissionReason::Bookkeeping);

        let invalid_utf8 = report.invalid_utf8().unwrap();
        assert_eq!(invalid_utf8.len(), 1);
        assert_eq!(invalid_utf8[0].node(), "example@main/d");
        assert_eq!(invalid_utf8[0].path(), camino::Utf8Path::new("source.bin"));
        assert_eq!(invalid_utf8[0].start_byte(), 0);
        assert_eq!(invalid_utf8[0].end_byte(), 2);
        assert_eq!(invalid_utf8[0].valid_up_to(), 0);
        assert_eq!(invalid_utf8[0].error_len(), Some(1));

        let fallbacks = report.fallback_events().unwrap();
        assert_eq!(fallbacks.len(), 1);
        assert_eq!(fallbacks[0].node(), "example@main/e");
        assert_eq!(fallbacks[0].field(), EmbeddingFallbackField::Content);
        assert_eq!(fallbacks[0].model(), "provider/embed-v1");
        assert_eq!(fallbacks[0].tokens(), Some(99));
        assert_eq!(fallbacks[0].cap(), 80);
        assert_eq!(fallbacks[0].policy(), "reject");
        assert_eq!(fallbacks[0].outcome(), EmbeddingFallbackOutcome::Reject);
        assert_eq!(fallbacks[0].run_id(), "run-7");

        let json = serde_json::to_string(&report).unwrap();
        let back: EmbeddingRunReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back, report);
    }

    #[test]
    fn completed_embedding_run_report_never_serializes_or_debugs_source_vectors_or_secrets() {
        let report = completed_embedding_report();
        let json = serde_json::to_string(&report).unwrap();
        let debug = format!("{report:?}");
        for rendered in [&json, &debug] {
            assert!(!rendered.contains("SENTINEL_SOURCE_VECTOR_AND_PROVIDER_SECRET"));
            assert!(!rendered.contains("13.25"));
        }
    }

    fn completed_parts() -> CompletedEmbeddingRunReport {
        match completed_embedding_report().state {
            EmbeddingRunReportState::Completed(parts) => parts,
            EmbeddingRunReportState::Vectorless { .. } | EmbeddingRunReportState::Unknown => {
                panic!("fixture must complete")
            }
        }
    }

    #[test]
    fn completed_embedding_run_report_rejects_every_constructible_integrity_mismatch() {
        let parts = completed_parts();
        let rebuild = |nodes_seen,
                       prepared_count,
                       embedded,
                       rejected_over_cap,
                       fallback_events: Vec<EmbeddingFallback>| {
            EmbeddingRunReport::from_completed_parts(
                nodes_seen,
                parts.eligible_count,
                prepared_count,
                parts.ineligible.clone(),
                parts.invalid_utf8.clone(),
                embedded,
                rejected_over_cap,
                fallback_events,
            )
        };
        assert!(matches!(
            rebuild(
                parts.nodes_seen + 1,
                parts.prepared_count,
                parts.embedded,
                parts.rejected_over_cap,
                parts.fallback_events.clone(),
            ),
            Err(EmbeddingRunReportError::PreparationPartitionMismatch { .. })
        ));
        assert!(matches!(
            rebuild(
                parts.nodes_seen,
                parts.prepared_count,
                0,
                parts.rejected_over_cap,
                parts.fallback_events.clone(),
            ),
            Err(EmbeddingRunReportError::AppliedOutcomeCountMismatch { .. })
        ));
        assert!(matches!(
            rebuild(
                parts.nodes_seen,
                parts.prepared_count,
                2,
                0,
                parts.fallback_events.clone(),
            ),
            Err(EmbeddingRunReportError::FallbackRejectCountMismatch { .. })
        ));

        let mut policy = parts.fallback_events.clone();
        policy[0].policy = "split".to_owned();
        assert!(matches!(
            rebuild(
                parts.nodes_seen,
                parts.prepared_count,
                parts.embedded,
                parts.rejected_over_cap,
                policy,
            ),
            Err(EmbeddingRunReportError::FallbackPolicyNotReject { .. })
        ));
        let mut split = parts.fallback_events.clone();
        split[0].outcome = EmbeddingFallbackOutcome::Split;
        assert!(matches!(
            rebuild(
                parts.nodes_seen,
                parts.prepared_count,
                parts.embedded,
                parts.rejected_over_cap,
                split,
            ),
            Err(EmbeddingRunReportError::SplitNotCompleted)
        ));

        let mut duplicate = parts.fallback_events.clone();
        duplicate.push(duplicate[0].clone());
        assert!(matches!(
            rebuild(parts.nodes_seen, parts.prepared_count, 0, 2, duplicate,),
            Err(EmbeddingRunReportError::FallbackNodesNotStrictlyIncreasing { .. })
        ));
        let rebuild_eligible = |eligible_count| {
            EmbeddingRunReport::from_completed_parts(
                parts.nodes_seen,
                eligible_count,
                parts.prepared_count,
                parts.ineligible.clone(),
                parts.invalid_utf8.clone(),
                parts.embedded,
                parts.rejected_over_cap,
                parts.fallback_events.clone(),
            )
        };
        assert!(matches!(
            rebuild_eligible(2),
            Err(EmbeddingRunReportError::EligibleCountOutOfBounds { .. })
        ));
        assert!(matches!(
            rebuild_eligible(5),
            Err(EmbeddingRunReportError::EligibleCountOutOfBounds { .. })
        ));
        let mut duplicate_omissions = parts.ineligible.clone();
        duplicate_omissions.push(duplicate_omissions[0].clone());
        assert!(matches!(
            EmbeddingRunReport::from_completed_parts(
                6,
                3,
                parts.prepared_count,
                duplicate_omissions,
                parts.invalid_utf8.clone(),
                parts.embedded,
                parts.rejected_over_cap,
                parts.fallback_events.clone(),
            ),
            Err(EmbeddingRunReportError::NodeListNotStrictlyIncreasing {
                collection: "ineligible",
                ..
            })
        ));
        let mut overlap = parts.fallback_events.clone();
        overlap[0].node = parts.ineligible[0].node.clone();
        assert!(matches!(
            rebuild(
                parts.nodes_seen,
                parts.prepared_count,
                parts.embedded,
                parts.rejected_over_cap,
                overlap,
            ),
            Err(EmbeddingRunReportError::NodeOutcomeOverlap { .. })
        ));
        let overflow_event = parts.fallback_events.clone();
        assert!(matches!(
            EmbeddingRunReport::from_completed_parts(
                u64::MAX,
                u64::MAX,
                u64::MAX,
                Vec::new(),
                Vec::new(),
                u64::MAX,
                1,
                overflow_event,
            ),
            Err(EmbeddingRunReportError::NumericOverflow { .. })
        ));
    }

    #[test]
    fn embedding_run_report_deserialization_revalidates_adversarial_completed_json() {
        let mut json = serde_json::to_value(completed_embedding_report()).unwrap();
        json["nodes_seen"] = serde_json::json!(6);
        assert!(serde_json::from_value::<EmbeddingRunReport>(json).is_err());

        let mut json = serde_json::to_value(completed_embedding_report()).unwrap();
        json["fallback_events"][0]["policy"] = serde_json::json!("anything");
        assert!(serde_json::from_value::<EmbeddingRunReport>(json).is_err());

        let mut json = serde_json::to_value(completed_embedding_report()).unwrap();
        json["fallback_events"][0]["outcome"] = serde_json::json!("split");
        assert!(serde_json::from_value::<EmbeddingRunReport>(json).is_err());

        let mut json = serde_json::to_value(completed_embedding_report()).unwrap();
        let duplicate = json["fallback_events"][0].clone();
        json["fallback_events"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);
        json["embedded"] = serde_json::json!(0);
        json["rejected_over_cap"] = serde_json::json!(2);
        assert!(serde_json::from_value::<EmbeddingRunReport>(json).is_err());

        let mut json = serde_json::to_value(completed_embedding_report()).unwrap();
        json["eligible_count"] = serde_json::json!(2);
        assert!(serde_json::from_value::<EmbeddingRunReport>(json).is_err());

        let mut json = serde_json::to_value(completed_embedding_report()).unwrap();
        json["eligible_count"] = serde_json::json!(5);
        assert!(serde_json::from_value::<EmbeddingRunReport>(json).is_err());

        let mut json = serde_json::to_value(completed_embedding_report()).unwrap();
        let duplicate = json["ineligible"][0].clone();
        json["ineligible"].as_array_mut().unwrap().push(duplicate);
        json["nodes_seen"] = serde_json::json!(6);
        assert!(serde_json::from_value::<EmbeddingRunReport>(json).is_err());

        let mut json = serde_json::to_value(completed_embedding_report()).unwrap();
        json["fallback_events"][0]["node"] = serde_json::json!("example@main/b");
        assert!(serde_json::from_value::<EmbeddingRunReport>(json).is_err());
    }

    #[test]
    fn unknown_embedding_run_report_wire_states_are_preserved_without_completion_claims() {
        let top_level: EmbeddingRunReport = serde_json::from_value(
            serde_json::json!({"type": "future_embedding_pass", "future": true}),
        )
        .unwrap();
        assert!(top_level.is_unknown());
        assert!(!top_level.is_vectorless());
        assert_eq!(top_level.nodes_seen(), None);
        assert_eq!(top_level.prepared_count(), None);
        assert_eq!(
            serde_json::to_value(&top_level).unwrap(),
            serde_json::json!({"type": "unknown"})
        );

        let mut nested = serde_json::to_value(completed_embedding_report()).unwrap();
        nested["ineligible"][0]["reason"] = serde_json::json!("future_omission");
        let nested: EmbeddingRunReport = serde_json::from_value(nested).unwrap();
        assert!(nested.is_unknown());
        assert_eq!(nested.embedded(), None);
        assert_eq!(nested.fallback_events(), None);
    }

    #[test]
    fn skip_reason_displays_a_human_readable_message() {
        assert_eq!(
            SkipReason::NoDocLoaderConfigured.to_string(),
            "no DocLoader configured for this pipeline"
        );
    }

    #[test]
    fn ingest_report_serde_round_trips_with_skips() {
        let report = IngestReport {
            request_trace_path: Some("declared-requests.jsonl".into()),
            files_walked: 3,
            files_ingested: 2,
            files_skipped: 1,
            skipped: vec![SkippedFile {
                path: Utf8PathBuf::from("paper.pdf"),
                reason: SkipReason::NoDocLoaderConfigured,
            }],
            nodes_written: 10,
            edges_written: 5,
            blobs_stored: 0,
            windows_closed: 0,
            reconcile: ReconcileReport::empty(),
            embedding_rules: EmbeddingRuleProvenance::Declared {
                languages: vec![LanguageEmbeddingRule {
                    language: "rust".to_string(),
                    content_embedded_kinds: vec!["function_item".to_string()],
                    summary_only_kinds: vec!["impl_item".to_string()],
                    graph_only_kinds: vec!["let_declaration".to_string()],
                }],
            },
            unserved_languages: vec![UnservedLanguage {
                language: "typescript".to_string(),
                files: 3,
            }],
            servers_without_ready_signal: vec![ServerWithoutReadySignal {
                language: "python".to_string(),
                command: "pyright-langserver".to_string(),
            }],
            implements_gaps: vec![ImplementsGap {
                language: "go".to_string(),
                reason: ImplementsGapReason::NothingDeclaredImplementable,
            }],
            declared_body_gaps: vec![DeclaredBodyGap {
                node_id: "example/foo@main::src/lib.rs/report".to_string(),
                reason: DeclaredBodyGapReason::ServerPlacedNowhere,
            }],
            call_hierarchy_gaps: vec![CallHierarchyGap {
                reason: None,
                path: None,
                node_id: "example/foo@main::src/lib.rs/windows_only".to_string(),
            }],
            re_export_gaps: vec![ReExportGap {
                node_id: "example/foo@main::src/lib.rs".to_string(),
                path: "src/lib.rs".to_string(),
                line: 3,
                name: None,
                reason: ReExportGapReason::NoNameToPlace,
            }],
            lockfile_dependencies: vec![LockfileDependencyReport {
                path: Utf8PathBuf::from("Cargo.lock"),
                ecosystem: "cargo".to_string(),
                graph: hylla_deps::DepGraphReport {
                    packages_written: 3,
                    edges_written: 2,
                    edges_unresolved: 1,
                    edges_self_referential: 1,
                    optional_not_locked: 0,
                },
                not_read: None,
            }],
            skip_list: SkipListReport {
                declared: Some(Box::new(crate::skiplist::SkipList::from_literals(
                    &[],
                    &["vendor"],
                    &["png"],
                ))),
            },
            embedding: completed_embedding_report(),
            content_splits: ContentSplitReport {
                limit_chars: Some(4000),
                units: vec![SplitUnit {
                    original: split_id("wide"),
                    pieces: vec![split_id("wide_0"), split_id("wide_1")],
                    chars: 7000,
                }],
            },
            carried_summary_vectors: 2,
            unresolved_imports: vec![crate::lsp::imports::UnresolvedImport {
                path: Utf8PathBuf::from("web/counter.tsx"),
                line: 1,
                name: "useState".to_string(),
                language: "tsx".to_string(),
                reason: None,
            }],
            unchanged: UnchangedReport {
                files: 1,
                nodes: 4,
                edges: 3,
            },
            doc_links: DocLinkReport {
                outside_artifact: 1,
                with_scheme: 2,
                self_links: 3,
                anchor_misses: 4,
            },
            ignore_patterns: vec!["*.jl".to_owned()],
            files_ignored_by_call: 1,
            not_read: {
                let mut not_read = crate::not_read::NotRead::default();
                not_read.push(
                    crate::not_read::NotReadReason::SkipList,
                    Utf8PathBuf::from("vendor/a.jl"),
                );
                not_read
            },
            plain_text: Some(PlainTextReport::new(
                vec![Utf8PathBuf::from("notes.txt")],
                800,
            )),
            structural_only: Some(StructuralOnlyReport::new()),
        };
        let json = serde_json::to_string(&report).unwrap();
        let back: IngestReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back, report);

        let mut old_wire = serde_json::to_value(&report).unwrap();
        old_wire.as_object_mut().unwrap().remove("embedding");
        old_wire.as_object_mut().unwrap().remove("content_splits");
        old_wire.as_object_mut().unwrap().remove("skip_list");
        old_wire.as_object_mut().unwrap().remove("plain_text");
        old_wire.as_object_mut().unwrap().remove("structural_only");
        old_wire.as_object_mut().unwrap().remove("doc_links");
        old_wire
            .as_object_mut()
            .unwrap()
            .remove("servers_without_ready_signal");
        let old: IngestReport = serde_json::from_value(old_wire).unwrap();
        assert!(
            old.servers_without_ready_signal.is_empty(),
            "an older report named no server"
        );
        assert_eq!(
            old.plain_text, None,
            "an older report took no plain-text split"
        );
        assert_eq!(
            old.structural_only, None,
            "an older report came from an embedding ingest or a refusal"
        );
        assert_eq!(old.skip_list, SkipListReport::default());
        assert_eq!(
            old.doc_links,
            DocLinkReport::default(),
            "an older report read no link"
        );
        assert_eq!(old.embedding, EmbeddingRunReport::default());
        assert!(
            old.content_splits.is_empty() && old.content_splits.limit_chars.is_none(),
            "a report written before the split reads as nothing split"
        );
    }
}
