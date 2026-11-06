//! The queue between the embeddings PREFILTER and the pairwise VERDICT.
//!
//! A verdict is rendered by a spawned agent rather than inside one Hylla call,
//! so the two stages meet through the graph. The prefilter writes one corpus
//! [`ANALOGY_CANDIDATE`] edge per pair it keeps, carrying its cosine score and
//! the embedding model. A judge reads the pairs still owed a verdict and writes
//! one verdict edge per pair. The candidate edge is never closed, so every
//! verdict sits beside the prefilter score that selected it (SPEC INV-122).
//!
//! A pair is compared only ACROSS artifacts: two senses whose expressing
//! artifacts are disjoint. Concept rows carry no domain field, and the
//! artifact is the one domain boundary the graph records. A sense no artifact
//! expresses has nothing grounding it in a domain, so it is left out and
//! counted.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use futures::TryStreamExt;
use hylla_llm::{Embedder, FallbackEvent, Verdict};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Node, NodeCore, NodeId,
    NodeIdBuilder, NodeQuery, Scope, SnapshotWindow, corpus_concept_namespace,
};
use hylla_storage::traits::InitializeContentExpected;
use hylla_storage::{CasDriftCause, CasExpectation, CasIntent, Storage, StorageError};
use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use thiserror::Error;

use crate::analogy::prefilter::{cosine_similarity, embed_guarded};
use crate::analogy::{AnalogyError, EmbedGuard, PrefilterConcept, RejectReason};
use crate::{ConceptSenseId, ConceptSenseIdError, ConceptSenseRef, ConceptSenseRefError};

/// The edge kind minted for an accepted pairwise analogy verdict.
pub const ANALOGOUS_TO: &str = "analogous-to";
/// The edge kind an accepted verdict that lost to a human-curated edge was
/// kept under. Nothing writes it now; rows already stored still hold a pair
/// judged, and readers still read them.
pub const ANALOGOUS_TO_CANDIDATE: &str = "analogous-to-candidate";
/// The edge kind recording one pair the prefilter kept for a verdict.
pub const ANALOGY_CANDIDATE: &str = "analogy-candidate";
/// The edge kind recording a verdict that did not accept its pair.
pub const ANALOGY_REJECTED: &str = "analogy-rejected";
/// The kind of the corpus node that records one pair's verdict. Created at
/// most once per pair, inside the storage gate, so two judges racing on one
/// pair cannot both write.
pub const ANALOGY_VERDICT_KIND: &str = "concept.AnalogyVerdict";

/// The fixed committed band every analogy row is written at, so a re-run is
/// an in-place upsert and never a working-band row a sweep would take.
pub(crate) const ANALOGY_VERSION: hylla_model::Snapshot =
    hylla_model::Snapshot(hylla_model::Snapshot::SCALE);

/// Every edge kind that decides a pair, whoever wrote it. A pair carrying any
/// of them, in either direction, is judged.
const VERDICT_KINDS: [&str; 3] = [ANALOGOUS_TO, ANALOGOUS_TO_CANDIDATE, ANALOGY_REJECTED];
const VERDICT_SEGMENT: &str = "__analogy_verdict__";
const EXPRESSES: &str = "expresses";
const CONCEPT_KIND: &str = "concept.Concept";
const PREFILTER_ALGO: &str = "embedding-prefilter";
const PAIR_SEPARATOR: char = '|';

/// One unordered pair of distinct exact senses, held in exact-id order.
///
/// Order-free identity: the prefilter may meet a pair from either side, and
/// one pair must map to one candidate edge and one verdict.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AnalogyPairId {
    low: ConceptSenseId,
    high: ConceptSenseId,
}

/// Why a string or a pair of ids is not an [`AnalogyPairId`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AnalogyPairIdError {
    /// Both ends name one sense; a sense is not an analogy of itself.
    #[error("an analogy pair needs two distinct senses; got {sense_id} twice")]
    SameSense {
        /// The sense named on both ends.
        sense_id: ConceptSenseId,
    },
    /// The string does not split into two concept-sense ids.
    #[error("`{raw}` is not an analogy pair id: expected `<sense id>|<sense id>`")]
    Malformed {
        /// The rejected string.
        raw: String,
    },
    /// One half is not a concept-sense id.
    #[error("analogy pair id `{raw}` names an invalid sense: {source}")]
    Sense {
        /// The rejected string.
        raw: String,
        /// Why the half was refused.
        #[source]
        source: ConceptSenseIdError,
    },
    /// The halves are valid but out of order, so the string names no stored
    /// pair even though the pair itself exists.
    #[error("analogy pair id `{raw}` is not in canonical order; the pair is `{canonical}`")]
    NotCanonical {
        /// The rejected string.
        raw: String,
        /// The same pair in canonical order.
        canonical: String,
    },
}

impl AnalogyPairId {
    /// The pair of `a` and `b`, in canonical order whichever is given first.
    ///
    /// # Errors
    /// [`AnalogyPairIdError::SameSense`] when both name one sense.
    pub fn new(a: ConceptSenseId, b: ConceptSenseId) -> Result<Self, AnalogyPairIdError> {
        match a.cmp(&b) {
            std::cmp::Ordering::Less => Ok(Self { low: a, high: b }),
            std::cmp::Ordering::Greater => Ok(Self { low: b, high: a }),
            std::cmp::Ordering::Equal => Err(AnalogyPairIdError::SameSense { sense_id: a }),
        }
    }

    /// Parses the `<low>|<high>` spelling [`fmt::Display`] writes.
    ///
    /// The split is unambiguous: the second half starts with the corpus
    /// concept namespace, whose own `/` can never occur inside a legacy
    /// sense's single segment.
    ///
    /// # Errors
    /// Any [`AnalogyPairIdError`] except `SameSense`'s twin through
    /// [`Self::new`].
    pub fn parse(raw: &str) -> Result<Self, AnalogyPairIdError> {
        let marker = format!("{PAIR_SEPARATOR}{}/", corpus_concept_namespace());
        let malformed = || AnalogyPairIdError::Malformed {
            raw: raw.to_owned(),
        };
        let at = raw.find(&marker).ok_or_else(malformed)?;
        let (low, high) = (&raw[..at], &raw[at + PAIR_SEPARATOR.len_utf8()..]);
        let sense = |half: &str| {
            ConceptSenseId::new(node_id(half)).map_err(|source| AnalogyPairIdError::Sense {
                raw: raw.to_owned(),
                source,
            })
        };
        let pair = Self::new(sense(low)?, sense(high)?)?;
        if pair.to_string() != raw {
            return Err(AnalogyPairIdError::NotCanonical {
                raw: raw.to_owned(),
                canonical: pair.to_string(),
            });
        }
        Ok(pair)
    }

    /// The lower sense id.
    #[must_use]
    pub fn low(&self) -> &ConceptSenseId {
        &self.low
    }

    /// The higher sense id.
    #[must_use]
    pub fn high(&self) -> &ConceptSenseId {
        &self.high
    }

    /// The pair an edge joins, whichever way it runs: this module writes low
    /// → high, but a human may write a verdict either way, and it decides the
    /// pair all the same.
    fn from_edge(edge: &Edge) -> Option<Self> {
        let a = ConceptSenseId::new(edge.from.clone()).ok()?;
        let b = ConceptSenseId::new(edge.to.clone()).ok()?;
        Self::new(a, b).ok()
    }

    /// The corpus id of this pair's verdict record.
    fn record_id(&self) -> NodeId {
        NodeIdBuilder::new(&corpus_concept_namespace())
            .segment(VERDICT_SEGMENT)
            .segment(self.to_string())
            .build()
    }

    fn edge(
        &self,
        kind: &str,
        provenance: SmolStr,
        confidence: f32,
        axes: hylla_model::AxisWindows,
    ) -> Edge {
        Edge {
            from: self.low.as_node_id().clone(),
            to: self.high.as_node_id().clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(SmolStr::from(kind)),
            scope: Scope::Corpus,
            algo_provenance: provenance,
            confidence,
            confidence_tier: ConfidenceTier::Inferred,
            veracity: None,
            span: None,
            axes,
            version: SnapshotWindow::open(ANALOGY_VERSION),
        }
    }
}

impl fmt::Display for AnalogyPairId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{PAIR_SEPARATOR}{}", self.low, self.high)
    }
}

/// A validation-free newtype read; `NodeId` accepts any string.
fn node_id(raw: &str) -> NodeId {
    serde_json::from_value(serde_json::Value::String(raw.to_owned()))
        .expect("NodeId deserializes from any string")
}

/// Errors from the prefilter/verdict queue.
#[derive(Debug, Error)]
pub enum AnalogyQueueError {
    /// A storage read or write failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// A live concept row failed exact-sense validation.
    #[error(transparent)]
    SenseRef(#[from] ConceptSenseRefError),
    /// The embeddings stage failed.
    #[error(transparent)]
    Prefilter(#[from] AnalogyError),
    /// A pair id could not be formed or parsed.
    #[error(transparent)]
    Pair(#[from] AnalogyPairIdError),
    /// A sense the caller asked to prefilter has no live canonical row.
    #[error("concept sense {sense_id} is not a live canonical sense")]
    FocusNotLive {
        /// The sense asked about.
        sense_id: ConceptSenseId,
    },
    /// A threshold outside `[0, 1]`: a cosine or a confidence below zero could
    /// not be stored as an edge's confidence, and above one can never clear.
    #[error("the {field} threshold must be within [0, 1], got {value}")]
    InvalidThreshold {
        /// `embed` or `judge`.
        field: &'static str,
        /// The declared value.
        value: f64,
    },
    /// A verdict confidence outside `[0, 1]`.
    #[error("a verdict confidence must be within [0, 1], got {value}")]
    InvalidConfidence {
        /// The submitted value.
        value: f32,
    },
    /// The pair has no candidate edge, or already carries a verdict.
    #[error("analogy pair {pair} is not awaiting a verdict")]
    NotPending {
        /// The pair asked about.
        pair: AnalogyPairId,
    },
    /// One end of a queued pair is no longer a live canonical sense (it was
    /// merged or retired after the prefilter ran).
    #[error("analogy pair {pair} names {sense_id}, which is no longer a live canonical sense")]
    NotLive {
        /// The pair asked about.
        pair: AnalogyPairId,
        /// The end that is gone.
        sense_id: ConceptSenseId,
    },
    /// Two embeddings of different widths: a cosine over them would compare a
    /// common prefix and fabricate a score.
    #[error(
        "embedding width mismatch: {first} has {first_width} values, {other} has {other_width}"
    )]
    EmbeddingWidthMismatch {
        /// The sense every other width is held to.
        first: ConceptSenseId,
        /// Its width.
        first_width: usize,
        /// The first sense found at another width.
        other: ConceptSenseId,
        /// Its width.
        other_width: usize,
    },
    /// A verdict record that does not read back as one.
    #[error("the verdict record for analogy pair {pair} is unreadable: {detail}")]
    CorruptVerdictRecord {
        /// The record's pair spelling, as stored.
        pair: String,
        /// Why it was refused.
        detail: String,
    },
}

/// One live canonical sense as the queue reads it.
#[derive(Debug, Clone)]
struct LiveSense {
    slug: SmolStr,
    summary: SmolStr,
    /// Every artifact scope with an open `expresses` edge to the sense.
    artifacts: BTreeSet<ArtifactRef>,
}

impl LiveSense {
    fn artifact_ids(&self) -> BTreeSet<&str> {
        self.artifacts
            .iter()
            .map(|artifact| artifact.artifact_id.as_str())
            .collect()
    }
}

/// Every live canonical concept and the artifacts expressing it, from one
/// node scan and one membership scan.
async fn live_senses(
    store: &dyn Storage,
) -> Result<BTreeMap<ConceptSenseId, LiveSense>, AnalogyQueueError> {
    let mut senses = BTreeMap::new();
    let mut nodes = store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from(CONCEPT_KIND)],
        ..Default::default()
    });
    while let Some(node) = nodes.try_next().await? {
        let reference = ConceptSenseRef::from_node(&node)?;
        senses.insert(
            reference.sense_id().clone(),
            LiveSense {
                slug: SmolStr::from(reference.slug().as_str()),
                summary: SmolStr::from(node.core.content.as_deref().unwrap_or_default()),
                artifacts: BTreeSet::new(),
            },
        );
    }
    let mut memberships = store.edges(EdgeQuery {
        kinds: vec![SmolStr::from(EXPRESSES)],
        ..Default::default()
    });
    while let Some(edge) = memberships.try_next().await? {
        let (Scope::Artifact(artifact), Ok(sense_id)) =
            (&edge.scope, ConceptSenseId::new(edge.to.clone()))
        else {
            continue;
        };
        if let Some(sense) = senses.get_mut(&sense_id) {
            sense.artifacts.insert(artifact.clone());
        }
    }
    Ok(senses)
}

/// Every open corpus pair edge of `kinds`, by pair.
async fn pair_edges(
    store: &dyn Storage,
    kinds: &[&str],
) -> Result<BTreeMap<AnalogyPairId, Edge>, AnalogyQueueError> {
    let mut out = BTreeMap::new();
    let mut edges = store.edges(EdgeQuery {
        scope: Some(Scope::Corpus),
        kinds: kinds.iter().map(|k| SmolStr::from(*k)).collect(),
        ..Default::default()
    });
    while let Some(edge) = edges.try_next().await? {
        if let Some(pair) = AnalogyPairId::from_edge(&edge) {
            out.insert(pair, edge);
        }
    }
    Ok(out)
}

/// The pairs a prefilter would score for a set of senses, read from the graph
/// without embedding anything — so a caller learns whether an embedding
/// declaration is needed before it resolves one.
#[derive(Debug, Clone)]
pub struct CandidatePlan {
    senses: BTreeMap<ConceptSenseId, LiveSense>,
    pairs: Vec<AnalogyPairId>,
    already_queued: usize,
    unexpressed: Vec<ConceptSenseId>,
}

impl CandidatePlan {
    /// `true` when there is no pair to score, so nothing will be embedded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// The pairs to score, in canonical order.
    #[must_use]
    pub fn pairs(&self) -> &[AnalogyPairId] {
        &self.pairs
    }

    /// Cross-artifact pairs left out because a candidate edge already
    /// records them.
    #[must_use]
    pub fn already_queued(&self) -> usize {
        self.already_queued
    }

    /// Focus senses no artifact expresses, which therefore pair with nothing.
    #[must_use]
    pub fn unexpressed(&self) -> &[ConceptSenseId] {
        &self.unexpressed
    }

    /// Embeds every sense a pair names, scores each pair by cosine, keeps the
    /// ones at or above the threshold up to `budget`, and writes one
    /// [`ANALOGY_CANDIDATE`] edge per kept pair in ONE corpus write.
    ///
    /// A plan with no pairs returns without calling the embedder.
    ///
    /// # Errors
    /// [`AnalogyQueueError::InvalidThreshold`] before any call;
    /// [`AnalogyQueueError::Prefilter`] on an embedder fault;
    /// [`AnalogyQueueError::EmbeddingWidthMismatch`]; a storage failure.
    pub async fn queue(
        self,
        store: &dyn Storage,
        run: &PrefilterRun<'_>,
        position: hylla_model::IngestPosition,
    ) -> Result<QueueOutcome, AnalogyQueueError> {
        let axes = hylla_model::AxisWindows::open(position)
            .map_err(|error| StorageError::from(hylla_model::ChangeSetError::from(error)))?;
        check_threshold("embed", run.embed_threshold)?;
        let mut outcome = QueueOutcome {
            already_queued: self.already_queued,
            unexpressed: self.unexpressed.clone(),
            ..QueueOutcome::default()
        };
        if self.pairs.is_empty() {
            return Ok(outcome);
        }

        let involved: BTreeSet<&ConceptSenseId> = self
            .pairs
            .iter()
            .flat_map(|pair| [&pair.low, &pair.high])
            .collect();
        let concepts: Vec<PrefilterConcept<'_>> = involved
            .iter()
            .map(|id| PrefilterConcept {
                id: id.as_str(),
                domain: "",
                summary: self.senses[*id].summary.as_str(),
            })
            .collect();
        let guarded = embed_guarded(run.embedder, &concepts, run.guard).await?;
        outcome.fallback_events = guarded.fallback_events;

        let mut vectors: BTreeMap<&str, &[f32]> = BTreeMap::new();
        for (concept, vector) in guarded.concepts.iter().zip(&guarded.embeddings) {
            vectors.insert(concept.id, vector.as_slice());
        }
        check_widths(&vectors)?;

        let mut kept = Vec::new();
        for pair in &self.pairs {
            let (Some(a), Some(b)) = (
                vectors.get(pair.low.as_str()),
                vectors.get(pair.high.as_str()),
            ) else {
                outcome.unscored += 1;
                continue;
            };
            let score = cosine_similarity(a, b);
            if score >= run.embed_threshold {
                kept.push(QueuedPair {
                    pair: pair.clone(),
                    score,
                });
            } else {
                outcome.below_threshold += 1;
            }
        }
        kept.sort_by(|x, y| {
            y.score
                .partial_cmp(&x.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| x.pair.cmp(&y.pair))
        });
        outcome.considered = kept.len();
        outcome.truncated = kept.len() > run.budget;
        kept.truncate(run.budget);

        if !kept.is_empty() {
            let provenance = SmolStr::from(format!("{PREFILTER_ALGO}@{}", run.embedder.model_id()));
            let edges = kept
                .iter()
                // The threshold is at least zero, so only float rounding past
                // one is trimmed; nothing below the threshold reaches here.
                .map(|q| {
                    q.pair.edge(
                        ANALOGY_CANDIDATE,
                        provenance.clone(),
                        q.score.min(1.0) as f32,
                        axes,
                    )
                })
                .collect();
            store
                .apply(ChangeSet {
                    position,
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: Vec::new(),
                    edges,
                })
                .await?;
        }
        outcome.queued = kept;
        Ok(outcome)
    }
}

fn check_widths(vectors: &BTreeMap<&str, &[f32]>) -> Result<(), AnalogyQueueError> {
    let mut iter = vectors.iter();
    let Some((first, first_vec)) = iter.next() else {
        return Ok(());
    };
    for (other, other_vec) in iter {
        if other_vec.len() != first_vec.len() {
            return Err(AnalogyQueueError::EmbeddingWidthMismatch {
                first: ConceptSenseId::new(node_id(first)).expect("an id this plan built"),
                first_width: first_vec.len(),
                other: ConceptSenseId::new(node_id(other)).expect("an id this plan built"),
                other_width: other_vec.len(),
            });
        }
    }
    Ok(())
}

fn check_threshold(field: &'static str, value: f64) -> Result<(), AnalogyQueueError> {
    if (0.0..=1.0).contains(&value) {
        Ok(())
    } else {
        Err(AnalogyQueueError::InvalidThreshold { field, value })
    }
}

/// Plans the cross-artifact pairs between each of `focus` and every other live
/// canonical sense, leaving out pairs a candidate edge already records.
///
/// # Errors
/// [`AnalogyQueueError::FocusNotLive`] for a focus sense with no live
/// canonical row; a corrupt concept row; a storage failure.
pub async fn plan_candidates(
    store: &dyn Storage,
    focus: &[ConceptSenseId],
) -> Result<CandidatePlan, AnalogyQueueError> {
    let senses = live_senses(store).await?;
    let queued = pair_edges(store, &[ANALOGY_CANDIDATE]).await?;

    let mut pairs = BTreeSet::new();
    let mut already = BTreeSet::new();
    let mut unexpressed = Vec::new();
    for sense_id in focus.iter().collect::<BTreeSet<_>>() {
        let sense = senses
            .get(sense_id)
            .ok_or_else(|| AnalogyQueueError::FocusNotLive {
                sense_id: sense_id.clone(),
            })?;
        if sense.artifacts.is_empty() {
            unexpressed.push(sense_id.clone());
            continue;
        }
        let own = sense.artifact_ids();
        for (other_id, other) in &senses {
            if other_id == sense_id || other.artifacts.is_empty() {
                continue;
            }
            if !own.is_disjoint(&other.artifact_ids()) {
                continue;
            }
            let pair = AnalogyPairId::new(sense_id.clone(), other_id.clone())?;
            if queued.contains_key(&pair) {
                already.insert(pair);
            } else {
                pairs.insert(pair);
            }
        }
    }
    Ok(CandidatePlan {
        senses,
        pairs: pairs.into_iter().collect(),
        already_queued: already.len(),
        unexpressed,
    })
}

/// The declared embedding stage one [`CandidatePlan::queue`] runs under.
pub struct PrefilterRun<'a> {
    /// The declared embedder; its model id is recorded on every candidate.
    pub embedder: &'a dyn Embedder,
    /// The per-model embed threshold for that embedder.
    pub embed_threshold: f64,
    /// Most pairs one call may queue; a cut is reported, never silent.
    pub budget: usize,
    /// The input-cap guard every summary passes before it is sent.
    pub guard: &'a EmbedGuard,
}

/// One pair the prefilter kept.
#[derive(Debug, Clone, PartialEq)]
pub struct QueuedPair {
    /// The pair.
    pub pair: AnalogyPairId,
    /// Its cosine score.
    pub score: f64,
}

/// What one [`CandidatePlan::queue`] did, every narrowing counted.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QueueOutcome {
    /// Pairs written as candidates, highest score first.
    pub queued: Vec<QueuedPair>,
    /// Pairs at or above the threshold before the budget cut.
    pub considered: usize,
    /// Whether the budget cut pairs that cleared the threshold.
    pub truncated: bool,
    /// Pairs scored below the threshold.
    pub below_threshold: usize,
    /// Pairs not scored because a summary was over the embedding cap.
    pub unscored: usize,
    /// Pairs already recorded as candidates, not scored again.
    pub already_queued: usize,
    /// Focus senses no artifact expresses.
    pub unexpressed: Vec<ConceptSenseId>,
    /// Every over-cap summary, reported.
    pub fallback_events: Vec<FallbackEvent>,
}

/// One pair awaiting a verdict.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingPair {
    /// The pair.
    pub pair: AnalogyPairId,
    /// Its prefilter score.
    pub score: f32,
}

/// The pairs awaiting a verdict, and what the rest of the queue holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PendingPairs {
    /// Awaiting a verdict, highest prefilter score first.
    pub pending: Vec<PendingPair>,
    /// Candidates already carrying a verdict.
    pub judged: usize,
    /// Candidates with an end that is no longer a live canonical sense.
    pub stale: usize,
    /// Judged pairs whose verdict record stands without its edge: the writer
    /// stopped between the two writes. [`land_recorded_verdicts`] writes them.
    pub unlanded: usize,
}

/// Reads the pairs owed a verdict, highest prefilter score first.
///
/// With `within`, only pairs where at least one end is expressed in that
/// artifact scope: every pair an ingest of that artifact queued, and nothing
/// that concerns only other artifacts.
///
/// # Errors
/// A corrupt concept row or verdict record, or a storage failure.
pub async fn pending_pairs(
    store: &dyn Storage,
    within: Option<&ArtifactRef>,
) -> Result<PendingPairs, AnalogyQueueError> {
    let senses = live_senses(store).await?;
    let candidates = pair_edges(store, &[ANALOGY_CANDIDATE]).await?;
    let judged = pair_edges(store, &VERDICT_KINDS).await?;
    let records = verdict_records(store).await?;

    let mut out = PendingPairs::default();
    for (pair, edge) in candidates {
        let (Some(low), Some(high)) = (senses.get(&pair.low), senses.get(&pair.high)) else {
            out.stale += 1;
            continue;
        };
        if let Some(artifact) = within
            && !low.artifacts.contains(artifact)
            && !high.artifacts.contains(artifact)
        {
            continue;
        }
        let has_edge = judged.contains_key(&pair);
        if has_edge || records.contains_key(&pair) {
            out.judged += 1;
            out.unlanded += usize::from(!has_edge);
            continue;
        }
        out.pending.push(PendingPair {
            pair,
            score: edge.confidence,
        });
    }
    out.pending.sort_by(|x, y| {
        y.score
            .partial_cmp(&x.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| x.pair.cmp(&y.pair))
    });
    Ok(out)
}

/// One end of a pair, as a judge reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairCard {
    /// Exact sense id.
    pub sense_id: ConceptSenseId,
    /// Its human label.
    pub slug: SmolStr,
    /// Its grounded summary.
    pub summary: SmolStr,
    /// The artifacts expressing it.
    pub artifacts: Vec<ArtifactRef>,
}

/// Everything a judge is given about one pending pair.
#[derive(Debug, Clone, PartialEq)]
pub struct PairContext {
    /// The pair.
    pub pair: AnalogyPairId,
    /// The prefilter score that queued it.
    pub score: f32,
    /// The prefilter's recorded provenance.
    pub prefilter: SmolStr,
    /// The lower end.
    pub a: PairCard,
    /// The higher end.
    pub b: PairCard,
}

/// The live state of one pair, checked pending.
struct PendingState {
    candidate: Edge,
    senses: BTreeMap<ConceptSenseId, LiveSense>,
}

async fn require_pending(
    store: &dyn Storage,
    pair: &AnalogyPairId,
) -> Result<PendingState, AnalogyQueueError> {
    let senses = live_senses(store).await?;
    let candidate = pair_edges(store, &[ANALOGY_CANDIDATE])
        .await?
        .remove(pair)
        .ok_or_else(|| AnalogyQueueError::NotPending { pair: pair.clone() })?;
    for end in [&pair.low, &pair.high] {
        if !senses.contains_key(end) {
            return Err(AnalogyQueueError::NotLive {
                pair: pair.clone(),
                sense_id: end.clone(),
            });
        }
    }
    if pair_edges(store, &VERDICT_KINDS).await?.contains_key(pair)
        || verdict_record(store, pair).await?.is_some()
    {
        return Err(AnalogyQueueError::NotPending { pair: pair.clone() });
    }
    Ok(PendingState { candidate, senses })
}

/// One pair's verdict as its record stores it: enough to write its edge
/// again, and the judge's own words, which no edge carries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VerdictRecord {
    pair: String,
    analogous: bool,
    confidence: f32,
    rationale: String,
    /// The edge kind the verdict landed as.
    landed_as: String,
    provenance: String,
}

impl VerdictRecord {
    fn edge(&self, pair: &AnalogyPairId, axes: hylla_model::AxisWindows) -> Edge {
        pair.edge(
            &self.landed_as,
            SmolStr::from(self.provenance.as_str()),
            self.confidence,
            axes,
        )
    }

    fn parse(node: &Node) -> Result<(AnalogyPairId, Self), AnalogyQueueError> {
        let corrupt = |detail: String| AnalogyQueueError::CorruptVerdictRecord {
            pair: node.core.name.to_string(),
            detail,
        };
        let record: Self = serde_json::from_str(node.core.content.as_deref().unwrap_or_default())
            .map_err(|e| corrupt(e.to_string()))?;
        let pair = AnalogyPairId::parse(&record.pair).map_err(|e| corrupt(e.to_string()))?;
        if node.core.id != pair.record_id() {
            return Err(corrupt(format!("stored at {}", node.core.id)));
        }
        if ![ANALOGOUS_TO, ANALOGY_REJECTED].contains(&record.landed_as.as_str()) {
            return Err(corrupt(format!("lands as `{}`", record.landed_as)));
        }
        Ok((pair, record))
    }
}

async fn verdict_records(
    store: &dyn Storage,
) -> Result<BTreeMap<AnalogyPairId, VerdictRecord>, AnalogyQueueError> {
    let mut out = BTreeMap::new();
    let mut nodes = store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from(ANALOGY_VERDICT_KIND)],
        ..Default::default()
    });
    while let Some(node) = nodes.try_next().await? {
        let (pair, record) = VerdictRecord::parse(&node)?;
        out.insert(pair, record);
    }
    Ok(out)
}

async fn verdict_record(
    store: &dyn Storage,
    pair: &AnalogyPairId,
) -> Result<Option<VerdictRecord>, AnalogyQueueError> {
    match store.get_node(&Scope::Corpus, &pair.record_id()).await {
        Ok(node) => VerdictRecord::parse(&node).map(|(_, record)| Some(record)),
        Err(StorageError::NodeNotFound { .. }) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Writes the edge of every verdict whose record stands without it, and
/// returns how many it wrote. The edge is rebuilt from the record, so this
/// only ever finishes a verdict already decided.
///
/// # Errors
/// An unreadable verdict record or a storage failure.
pub async fn land_recorded_verdicts(
    store: &dyn Storage,
    position: hylla_model::IngestPosition,
) -> Result<usize, AnalogyQueueError> {
    let axes = hylla_model::AxisWindows::open(position)
        .map_err(|error| StorageError::from(hylla_model::ChangeSetError::from(error)))?;
    let judged = pair_edges(store, &VERDICT_KINDS).await?;
    let edges: Vec<Edge> = verdict_records(store)
        .await?
        .iter()
        .filter(|(pair, _)| !judged.contains_key(*pair))
        .map(|(pair, record)| record.edge(pair, axes))
        .collect();
    let landed = edges.len();
    if landed > 0 {
        store
            .apply(ChangeSet {
                position,
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges,
            })
            .await?;
    }
    Ok(landed)
}

/// Reads the two cards a judge compares, for a pair awaiting a verdict.
///
/// # Errors
/// [`AnalogyQueueError::NotPending`] or [`AnalogyQueueError::NotLive`]; a
/// storage failure.
pub async fn pair_context(
    store: &dyn Storage,
    pair: &AnalogyPairId,
) -> Result<PairContext, AnalogyQueueError> {
    let state = require_pending(store, pair).await?;
    let card = |id: &ConceptSenseId| {
        let sense = &state.senses[id];
        PairCard {
            sense_id: id.clone(),
            slug: sense.slug.clone(),
            summary: sense.summary.clone(),
            artifacts: sense.artifacts.iter().cloned().collect(),
        }
    };
    Ok(PairContext {
        pair: pair.clone(),
        score: state.candidate.confidence,
        prefilter: state.candidate.algo_provenance.clone(),
        a: card(&pair.low),
        b: card(&pair.high),
    })
}

/// How a recorded verdict landed. A pair a human already decided, either way
/// round, is not pending, so no verdict lands beside one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerdictDecision {
    /// Analogous at or above the threshold: an `analogous-to` edge.
    Accepted,
    /// Not accepted: an [`ANALOGY_REJECTED`] edge, never dropped.
    Rejected(RejectReason),
}

/// One verdict as written.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedVerdict {
    /// The pair judged.
    pub pair: AnalogyPairId,
    /// How it landed.
    pub decision: VerdictDecision,
    /// The confidence stored on the verdict edge.
    pub confidence: f32,
}

/// Records a judge's verdict on one pending pair.
///
/// The verdict's record is created first, inside the storage gate, and only
/// if no record for the pair exists: of two judges racing on one pair, one
/// lands and the other is refused [`AnalogyQueueError::NotPending`], so a pair
/// never carries two contradicting verdicts. The edge follows from the record;
/// a writer stopped between the two leaves a record that
/// [`land_recorded_verdicts`] or the next submission on the pair finishes.
///
/// `judge_threshold` is the per-model threshold for the model that judged;
/// `algo_provenance` names that judge and is stored on the verdict edge.
///
/// # Errors
/// [`AnalogyQueueError::InvalidThreshold`] or
/// [`AnalogyQueueError::InvalidConfidence`] before any read;
/// [`AnalogyQueueError::NotPending`] or [`AnalogyQueueError::NotLive`]; a
/// storage failure.
pub async fn record_verdict(
    store: &dyn Storage,
    pair: &AnalogyPairId,
    verdict: &Verdict,
    judge_threshold: f64,
    algo_provenance: &str,
    position: hylla_model::IngestPosition,
) -> Result<RecordedVerdict, AnalogyQueueError> {
    let axes = hylla_model::AxisWindows::open(position)
        .map_err(|error| StorageError::from(hylla_model::ChangeSetError::from(error)))?;
    check_threshold("judge", judge_threshold)?;
    if !(0.0..=1.0).contains(&verdict.confidence) {
        return Err(AnalogyQueueError::InvalidConfidence {
            value: verdict.confidence,
        });
    }
    if let Err(refused) = require_pending(store, pair).await {
        if matches!(refused, AnalogyQueueError::NotPending { .. }) {
            land_recorded_verdicts(store, position).await?;
        }
        return Err(refused);
    }

    let (decision, landed_as) = match crate::analogy::verdict::classify(verdict, judge_threshold) {
        None => (VerdictDecision::Accepted, ANALOGOUS_TO),
        Some(reason) => (VerdictDecision::Rejected(reason), ANALOGY_REJECTED),
    };
    let record = VerdictRecord {
        pair: pair.to_string(),
        analogous: verdict.analogous,
        confidence: verdict.confidence,
        rationale: verdict.rationale.clone(),
        landed_as: landed_as.to_owned(),
        provenance: algo_provenance.to_owned(),
    };
    let record_id = pair.record_id();
    let claimed = store
        .apply_cas(
            ChangeSet {
                position,
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![Node {
                    core: NodeCore {
                        id: record_id.clone(),
                        scope: Scope::Corpus,
                        kind: SmolStr::from(ANALOGY_VERDICT_KIND),
                        name: SmolStr::from(record.pair.as_str()),
                        locator: None,
                        content: Some(
                            serde_json::to_string(&record).expect("a verdict record serializes"),
                        ),
                        veracity: None,
                        embedding_rejected: false,
                        external_calls: Vec::new(),
                        split_label: None,
                        structural_only: false,
                    },
                    axes,
                    version: SnapshotWindow::open(ANALOGY_VERSION),
                    enrichment: None,
                }],
                edges: Vec::new(),
            },
            CasExpectation {
                node_id: record_id.clone(),
                expected_version_start: ANALOGY_VERSION,
                intent: CasIntent::InitializeContent {
                    expected: InitializeContentExpected::Missing,
                },
            },
        )
        .await;
    match claimed {
        Ok(_) => {}
        // Another judge's record landed first: this verdict is the loser.
        Err(StorageError::CasDrift {
            id,
            cause: CasDriftCause::AnchorDrift,
            ..
        }) if id == record_id => {
            land_recorded_verdicts(store, position).await?;
            return Err(AnalogyQueueError::NotPending { pair: pair.clone() });
        }
        Err(other) => return Err(other.into()),
    }
    let edge = record.edge(pair, axes);
    let confidence = edge.confidence;
    store
        .apply(ChangeSet {
            position,
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![edge],
        })
        .await?;
    Ok(RecordedVerdict {
        pair: pair.clone(),
        decision,
        confidence,
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ConceptSlug;

    fn opaque(n: u128) -> ConceptSenseId {
        ConceptSenseId::from_mint_key(uuid::Uuid::from_u128(
            0x4d1c_2b3a_9f8e_4a7b_8c6d_0000_0000_0000 | n,
        ))
        .expect("v4 key")
    }

    #[test]
    fn a_pair_is_the_same_whichever_end_comes_first() {
        let a = ConceptSenseId::legacy(&ConceptSlug::from_raw("binary-search")).expect("legacy");
        let b = opaque(1);
        assert_eq!(
            AnalogyPairId::new(a.clone(), b.clone()).unwrap(),
            AnalogyPairId::new(b, a).unwrap()
        );
    }

    #[test]
    fn a_sense_is_not_paired_with_itself() {
        let a = opaque(1);
        assert_eq!(
            AnalogyPairId::new(a.clone(), a.clone()),
            Err(AnalogyPairIdError::SameSense { sense_id: a })
        );
    }

    /// Both spellings round-trip, including a legacy half whose single segment
    /// sits in front of the separator.
    #[test]
    fn the_written_spelling_parses_back_to_the_same_pair() {
        let legacy = ConceptSenseId::legacy(&ConceptSlug::from_raw("bisection")).expect("legacy");
        for pair in [
            AnalogyPairId::new(opaque(1), opaque(2)).unwrap(),
            AnalogyPairId::new(legacy, opaque(3)).unwrap(),
        ] {
            assert_eq!(AnalogyPairId::parse(&pair.to_string()), Ok(pair));
        }
    }

    #[test]
    fn a_reversed_spelling_is_refused_and_names_the_canonical_one() {
        let pair = AnalogyPairId::new(opaque(1), opaque(2)).unwrap();
        let reversed = format!("{}|{}", pair.high(), pair.low());
        assert_eq!(
            AnalogyPairId::parse(&reversed),
            Err(AnalogyPairIdError::NotCanonical {
                raw: reversed.clone(),
                canonical: pair.to_string(),
            })
        );
    }

    #[test]
    fn a_string_that_is_not_two_sense_ids_is_refused() {
        for raw in [
            "",
            "a|b",
            "__corpus__@concepts/x",
            "x|__corpus__@concepts/y",
        ] {
            assert!(AnalogyPairId::parse(raw).is_err(), "{raw:?} parsed");
        }
    }
}
