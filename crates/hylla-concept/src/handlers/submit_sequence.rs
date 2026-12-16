//! The concept submit sequences: one extract call's concepts with their
//! prefilter and container marker, and one judge's verdict on a queued pair.
//!
//! The caller owns authority resolution, its write gates and its own refusal
//! texts. It hands in the resolved artifact and ceiling, and a host for the
//! settings rows, the eligibility declaration and the declared embedder. Each
//! sequence ends in a typed outcome or a typed error; the caller maps it onto
//! its own wire.

use hylla_llm::{Embedder, FallbackPolicy, GuardConfig, TokenCounter, Verdict};
use hylla_model::{ArtifactRef, NodeId, Snapshot, SnapshotPredicate};
use hylla_storage::Storage;
use thiserror::Error;

use crate::analogy::{EmbedGuard, thresholds_for};
use crate::handlers::extract_ready::{
    ExtractReadyError, container_grounding, mark_container_extracted,
};
use crate::handlers::submit::{
    SelectedSubmitConceptRequest, SubmitConceptOutcome, SubmitConceptsError,
    submit_visible_concepts,
};
use crate::handlers::verdict::{
    AnalogyPairId, AnalogyPairIdError, AnalogyQueueError, PairContext, PrefilterRun, QueueOutcome,
    RecordedVerdict, pair_context, plan_candidates, record_verdict,
};
use crate::policy::{AnalogyPolicyError, ConceptAnalogyPolicy, SettingRows, analogy_policy};
use crate::{ConceptSenseId, SenseSelection};

/// The declared embedding stage the prefilter runs under.
pub struct PrefilterEmbedding<'a> {
    /// The declared embedder.
    pub embedder: &'a dyn Embedder,
    /// The embedder's model id, the key of its per-model thresholds.
    pub model: &'a str,
    /// The per-model input cap and safety margin.
    pub guard: GuardConfig,
    /// The per-model token counter.
    pub counter: TokenCounter,
    /// What an over-cap summary becomes.
    pub fallback: FallbackPolicy,
}

/// What a concept submit reads from its host besides storage.
pub trait ConceptHost: SettingRows {
    /// The declared eligibility policy the summary frontier is computed with.
    ///
    /// # Errors
    /// The host's error when no declaration is wired.
    fn eligibility(&self) -> Result<&dyn hylla_enrich::EligibilityPolicy, Self::Error>;

    /// The declared embedding stage the prefilter runs under.
    ///
    /// # Errors
    /// The host's error when it cannot embed.
    fn prefilter_embedding(
        &self,
    ) -> impl Future<Output = Result<PrefilterEmbedding<'_>, Self::Error>> + Send;
}

/// Checks the artifact boundary as `<artifact-ref>/...`, including the slash.
///
/// Comparing either the exact artifact root or its delimiter-qualified prefix
/// prevents `main` from accepting `mainline` and rejects corpus ids while
/// preserving the model's valid artifact-root node identity. The domain still
/// performs the authoritative live-source read.
#[must_use]
pub fn source_id_is_within_artifact(node_id: &NodeId, artifact: &ArtifactRef) -> bool {
    let root = artifact.to_string();
    node_id.as_str() == root
        || node_id
            .as_str()
            .strip_prefix(&format!("{root}/"))
            .is_some_and(|relative| !relative.is_empty())
}

/// One concept in a submit batch.
#[derive(Debug)]
pub struct ConceptSubmission<E> {
    /// Display name the concept was extracted under.
    pub name: String,
    /// The grounded summary.
    pub summary: String,
    /// The domain the concept was extracted from.
    pub domain: String,
    /// Artifact nodes that express this concept.
    pub node_ids: Vec<NodeId>,
    /// The caller's parsed sense selection, or its own refusal of it. The
    /// refusal is raised at this concept's place in the batch order.
    pub selection: Result<SenseSelection, E>,
}

/// One submit call's batch, with its resolved authority.
#[derive(Debug)]
pub struct ConceptBatch<E> {
    /// The resolved artifact every concept is expressed in.
    pub artifact: ArtifactRef,
    /// The resolved authority ceiling the container is read at.
    pub ceiling: SnapshotPredicate,
    /// The committed band the `expresses` edges are written at.
    pub edge_snapshot: Snapshot,
    /// The one container this call extracts, when the call names one.
    pub pinned: Option<NodeId>,
    /// The run id the prefilter's fallback events carry.
    pub prefilter_run_id: String,
    /// The concepts, in request order.
    pub concepts: Vec<ConceptSubmission<E>>,
}

/// What one submit batch wrote.
#[derive(Debug)]
pub struct ConceptBatchOutcome {
    /// One outcome per concept, in request order.
    pub outcomes: Vec<SubmitConceptOutcome>,
    /// What the prefilter did over the submitted senses.
    pub prefilter: QueueOutcome,
    /// Whether the container was newly marked extracted; `None` when the call
    /// named no container.
    pub container_marked: Option<bool>,
}

/// Why a concept submit or a prefilter run failed.
#[derive(Debug, Error)]
pub enum ConceptSubmitError<H> {
    /// The host could not supply what the sequence reads from it.
    #[error(transparent)]
    Host(H),
    /// The caller refused a concept's sense selection.
    #[error(transparent)]
    Selection(H),
    /// A source id is not rooted beneath the resolved artifact.
    #[error("source node {node_id} is outside resolved artifact {artifact}")]
    SourceOutsideArtifact {
        /// Rejected source id.
        node_id: NodeId,
        /// Authoritative resolved artifact.
        artifact: ArtifactRef,
    },
    /// A concept names a node other than the one this call is pinned to.
    #[error("concept `{concept}` names node {node_id}; this call may only write on {pinned}")]
    NodeOutOfPin {
        /// The concept's name.
        concept: String,
        /// The node it named.
        node_id: NodeId,
        /// The node the call is pinned to.
        pinned: NodeId,
    },
    /// The container read or its marker write failed.
    #[error(transparent)]
    ExtractReady(#[from] ExtractReadyError),
    /// The selected-sense submit failed.
    #[error(transparent)]
    Submit(#[from] SubmitConceptsError),
    /// The prefilter queue failed.
    #[error(transparent)]
    Queue(#[from] AnalogyQueueError),
    /// The declared analogy policy could not be read.
    #[error(transparent)]
    Policy(#[from] AnalogyPolicyError<H>),
}

/// Writes one extract call's concepts, queues their analogy candidates and,
/// when the call names a container, marks it extracted.
///
/// The container is checked first, then each concept in request order: its
/// selection, its sources, and its pin. A node whose kind `visible` refuses
/// is refused as a missing one, at the point a missing one is. Concepts land
/// before the prefilter runs over them, and the container is marked last, so
/// a container is marked only once its concepts and their candidate pairs are
/// durable.
///
/// # Errors
/// Any [`ConceptSubmitError`]; a failure after the concepts land leaves them
/// written and the container unmarked.
pub async fn submit_concept_batch<H: ConceptHost>(
    store: &dyn Storage,
    host: &H,
    batch: ConceptBatch<H::Error>,
    visible: &(dyn Fn(&str) -> bool + Sync),
) -> Result<ConceptBatchOutcome, ConceptSubmitError<H::Error>> {
    let ConceptBatch {
        artifact,
        ceiling,
        edge_snapshot,
        pinned,
        prefilter_run_id,
        concepts,
    } = batch;
    if let Some(pinned) = &pinned
        && !source_id_is_within_artifact(pinned, &artifact)
    {
        return Err(ConceptSubmitError::SourceOutsideArtifact {
            node_id: pinned.clone(),
            artifact: artifact.clone(),
        });
    }
    // Only a live container is an extract item, so anything else is
    // refused before a concept is written on it.
    let grounding = match &pinned {
        Some(container) => Some(
            container_grounding(
                store,
                host.eligibility().map_err(ConceptSubmitError::Host)?,
                &artifact,
                container,
                ceiling,
                visible,
            )
            .await?,
        ),
        None => None,
    };
    let requests: Vec<SelectedSubmitConceptRequest> = concepts
        .into_iter()
        .map(|c| {
            let selection = c.selection.map_err(ConceptSubmitError::Selection)?;
            let mut node_ids = c.node_ids;
            if let Some(node_id) = node_ids
                .iter()
                .find(|node_id| !source_id_is_within_artifact(node_id, &artifact))
            {
                return Err(ConceptSubmitError::SourceOutsideArtifact {
                    node_id: node_id.clone(),
                    artifact: artifact.clone(),
                });
            }
            if let Some(pinned) = &pinned {
                if let Some(other) = node_ids.iter().find(|id| *id != pinned) {
                    return Err(ConceptSubmitError::NodeOutOfPin {
                        concept: c.name,
                        node_id: other.clone(),
                        pinned: pinned.clone(),
                    });
                }
                node_ids = vec![pinned.clone()];
            }
            Ok(SelectedSubmitConceptRequest {
                name: c.name.into(),
                summary: c.summary.into(),
                domain: c.domain.into(),
                node_ids,
                selection,
            })
        })
        .collect::<Result<_, ConceptSubmitError<H::Error>>>()?;

    let outcomes =
        submit_visible_concepts(store, &artifact, edge_snapshot, requests, visible).await?;

    // The prefilter runs over what just landed, so a sense first minted by
    // this call is compared too. A failure here leaves the senses written
    // and the container unmarked: the drive offers it again, a retry
    // converges on the same senses, and pairs already queued are skipped.
    let focus: Vec<ConceptSenseId> = outcomes.iter().map(|o| o.sense_id.clone()).collect();
    let prefilter = queue_analogy_candidates(store, host, prefilter_run_id, &focus).await?;

    // Last, so a container is marked only once its concepts and their
    // candidate pairs are durable.
    // The cut is recorded on the marker, so the feed's totals — what a
    // drive reports — carry it after this response is gone.
    let container_marked = match &grounding {
        Some(grounding) => Some(
            mark_container_extracted(
                store,
                grounding,
                prefilter.considered as u64 - prefilter.queued.len() as u64,
            )
            .await?,
        ),
        None => None,
    };

    Ok(ConceptBatchOutcome {
        outcomes,
        prefilter,
        container_marked,
    })
}

/// What the prefilter runs under: the declared analogy policy, the host's
/// declared embedder, and the embed threshold declared for that embedder's
/// model.
pub(crate) struct PrefilterDeclaration<'a> {
    /// The declared analogy policy.
    pub(crate) policy: ConceptAnalogyPolicy,
    /// The host's declared embedder.
    pub(crate) embedding: PrefilterEmbedding<'a>,
    /// The embed threshold declared for the embedder's model.
    pub(crate) embed_threshold: f64,
}

/// Reads what the prefilter runs under. A concept submit that queues a pair
/// asks this, and the extract feed asks it before it hands out work, so both
/// refuse the same missing policy, embedder or threshold in the same words.
///
/// # Errors
/// [`ConceptSubmitError::Policy`] when the policy is absent or unreadable;
/// the host's error when it cannot embed; [`ConceptSubmitError::Queue`] when
/// the policy holds no thresholds for the embedder's model.
pub(crate) async fn prefilter_declaration<H: ConceptHost>(
    host: &H,
) -> Result<PrefilterDeclaration<'_>, ConceptSubmitError<H::Error>> {
    let policy = analogy_policy(host).await?;
    let embedding = host
        .prefilter_embedding()
        .await
        .map_err(ConceptSubmitError::Host)?;
    let embed_threshold = thresholds_for(&policy.thresholds, embedding.model)
        .map_err(AnalogyQueueError::from)?
        .embed;
    Ok(PrefilterDeclaration {
        policy,
        embedding,
        embed_threshold,
    })
}

/// Runs the embeddings prefilter for `focus` and queues every kept pair.
///
/// The graph is read first: when no cross-artifact pair exists, nothing is
/// embedded and no policy is needed. Otherwise the declared policy and the
/// host's declared embedder are required — the same embedder every summary
/// is embedded with, so one corpus has one embedding model.
///
/// # Errors
/// [`ConceptSubmitError::Queue`], [`ConceptSubmitError::Policy`], or the
/// host's error when it cannot embed.
pub async fn queue_analogy_candidates<H: ConceptHost>(
    store: &dyn Storage,
    host: &H,
    run_id: String,
    focus: &[ConceptSenseId],
) -> Result<QueueOutcome, ConceptSubmitError<H::Error>> {
    let plan = plan_candidates(store, focus).await?;
    if plan.is_empty() {
        return Ok(QueueOutcome {
            already_queued: plan.already_queued(),
            unexpressed: plan.unexpressed().to_vec(),
            ..QueueOutcome::default()
        });
    }
    let PrefilterDeclaration {
        policy,
        embedding,
        embed_threshold,
    } = prefilter_declaration(host).await?;
    let guard = EmbedGuard {
        config: embedding.guard,
        counter: embedding.counter,
        fallback_policy: embedding.fallback.as_str().into(),
        run_id: run_id.into(),
        resummarize_attempt: 1,
    };
    let outcome = plan
        .queue(
            store,
            &PrefilterRun {
                embedder: embedding.embedder,
                embed_threshold,
                budget: usize::try_from(policy.budget.get()).unwrap_or(usize::MAX),
                guard: &guard,
            },
        )
        .await?;
    Ok(outcome)
}

/// Why a named pair is not one this caller may judge.
#[derive(Debug, Error)]
pub enum ScopedPairError {
    /// A string that is not an analogy pair id.
    #[error(transparent)]
    InvalidPair(AnalogyPairIdError),
    /// The pair is not pending, or the queue read failed.
    #[error(transparent)]
    Queue(#[from] AnalogyQueueError),
    /// Neither end of the pair is expressed in the bound artifact.
    #[error("analogy pair {pair} concerns no sense artifact {artifact} expresses")]
    PairOutOfScope {
        /// The pair.
        pair: String,
        /// The bound artifact.
        artifact: ArtifactRef,
    },
}

/// The pair `raw` names, checked pending and in the bound artifact's scope.
/// An unbound caller (`bound` false) may name any pending pair.
///
/// # Errors
/// Any [`ScopedPairError`].
pub async fn scoped_pair(
    store: &dyn Storage,
    raw: &str,
    artifact: &ArtifactRef,
    bound: bool,
) -> Result<PairContext, ScopedPairError> {
    let pair = AnalogyPairId::parse(raw).map_err(ScopedPairError::InvalidPair)?;
    let ctx = pair_context(store, &pair).await?;
    let in_scope = ctx.a.artifacts.contains(artifact) || ctx.b.artifacts.contains(artifact);
    if bound && !in_scope {
        return Err(ScopedPairError::PairOutOfScope {
            pair: pair.to_string(),
            artifact: artifact.clone(),
        });
    }
    Ok(ctx)
}

/// One judge's verdict on one pair.
#[derive(Debug, Clone)]
pub struct VerdictSubmission {
    /// The pair id, as the judge was handed it.
    pub pair: String,
    /// The route the judge ran under.
    pub agent_type: String,
    /// The model that judged.
    pub model: String,
    /// Whether the judge found the pair analogous.
    pub analogous: bool,
    /// The judge's confidence, checked within `[0, 1]`.
    pub confidence: f64,
    /// The judge's stated rationale.
    pub rationale: String,
}

/// Which half of the judge's route is blank.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JudgeRouteField {
    /// The route the judge ran under.
    AgentType,
    /// The model that judged.
    Model,
}

/// One verdict as written, with the threshold it was held to.
#[derive(Debug, Clone)]
pub struct SubmittedVerdict {
    /// The verdict as written.
    pub recorded: RecordedVerdict,
    /// The judging model's declared threshold.
    pub judge_threshold: f64,
}

/// Why a judge's verdict was refused.
#[derive(Debug, Error)]
pub enum VerdictSubmitError<H> {
    /// The pair is not one this caller may judge.
    #[error(transparent)]
    Pair(#[from] ScopedPairError),
    /// The verdict names a blank route or model.
    #[error("a verdict must name the route and model that judged it; {field:?} is blank")]
    BlankJudgeRoute {
        /// The blank half.
        field: JudgeRouteField,
    },
    /// The threshold lookup, the confidence check or the verdict write failed.
    #[error(transparent)]
    Queue(#[from] AnalogyQueueError),
    /// The declared analogy policy could not be read.
    #[error(transparent)]
    Policy(#[from] AnalogyPolicyError<H>),
}

/// Records a judge's verdict on one pending pair in the caller's scope,
/// held to the judging model's declared threshold.
///
/// # Errors
/// Any [`VerdictSubmitError`].
pub async fn submit_judge_verdict<R: SettingRows + ?Sized>(
    store: &dyn Storage,
    rows: &R,
    artifact: &ArtifactRef,
    bound: bool,
    submission: VerdictSubmission,
) -> Result<SubmittedVerdict, VerdictSubmitError<R::Error>> {
    let ctx = scoped_pair(store, &submission.pair, artifact, bound).await?;

    // The route a judge ran is pinned by its own mint, so the threshold
    // and the provenance name the model that judged, whatever any other
    // declaration says.
    for (field, value) in [
        (JudgeRouteField::AgentType, &submission.agent_type),
        (JudgeRouteField::Model, &submission.model),
    ] {
        if value.trim().is_empty() {
            return Err(VerdictSubmitError::BlankJudgeRoute { field });
        }
    }
    let policy = analogy_policy(rows).await?;
    let judge_threshold = thresholds_for(&policy.thresholds, &submission.model)
        .map_err(AnalogyQueueError::from)?
        .judge;
    // Refused before narrowing to the stored width, so no out-of-range
    // value is rounded into range.
    if !(0.0..=1.0).contains(&submission.confidence) {
        return Err(AnalogyQueueError::InvalidConfidence {
            value: submission.confidence as f32,
        }
        .into());
    }
    let verdict = Verdict {
        analogous: submission.analogous,
        confidence: submission.confidence as f32,
        rationale: submission.rationale,
    };
    let provenance = format!("{}@{}", submission.agent_type, submission.model);
    let recorded = record_verdict(store, &ctx.pair, &verdict, judge_threshold, &provenance).await?;
    Ok(SubmittedVerdict {
        recorded,
        judge_threshold,
    })
}
