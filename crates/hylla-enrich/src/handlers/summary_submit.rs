//! The summary submit sequence: one pinned read, authorization, context and
//! compare-and-set write per item, in request order.
//!
//! The caller owns authority resolution and its own refusal texts. It hands in
//! the resolved artifact and ceiling, a [`SubmitBinding`] for the write and
//! visibility gates, and, when a claim store is wired, [`SummaryClaims`]. Each
//! item ends in one typed [`SummaryItemOutcome`]; the caller maps it onto its
//! own wire.

use async_trait::async_trait;
use hylla_model::{
    ArtifactRef, Enrichment, EnrichmentStatus, NodeId, Scope, Snapshot, SnapshotPredicate,
};

use crate::handlers::context::{HandlerError, enrichment_context_from_pinned_target, read_node_at};
use crate::handlers::submit::{EnrichmentSubmitStore, SummarySubmission, submit_summary};
use crate::policy::{Eligibility, EligibilityError, EligibilityPolicy, IneligibleReason};
use crate::summary_embed::SummaryEmbedder;

/// The caller's write and visibility gates, applied to each pinned target.
pub trait SubmitBinding: Sync {
    /// The caller's own refusal; its text is the caller's to render.
    type Refusal: Send;

    /// Holds the target's committed band at or under the resolved ceiling.
    ///
    /// # Errors
    /// The caller's refusal when the band lies past the ceiling.
    fn check_write_band(
        &self,
        band: Snapshot,
        ceiling: SnapshotPredicate,
    ) -> Result<(), Self::Refusal>;

    /// Whether the binding may write a node of `kind`.
    ///
    /// # Errors
    /// The caller's refusal when it may not.
    fn check_write(&self, kind: &str) -> Result<(), Self::Refusal>;

    /// Whether the binding may see a node of `kind`.
    fn visible(&self, kind: &str) -> bool;
}

/// The claim store a submit checks and releases.
#[async_trait]
pub trait SummaryClaims: Sync {
    /// The claim store's own error.
    type Error: Send;

    /// The caller id holding a live claim on the node at `now_ms`, if any.
    async fn holder(
        &self,
        artifact_id: &str,
        branch: &str,
        node_id: &str,
        now_ms: i64,
    ) -> Result<Option<String>, Self::Error>;

    /// Whether a caller other than the holder may submit; `None` when no
    /// claim policy is declared.
    async fn foreign_submit(&self) -> Result<Option<bool>, Self::Error>;

    /// Releases the node's claim, whoever holds it.
    async fn release(
        &self,
        artifact_id: &str,
        branch: &str,
        node_id: &str,
    ) -> Result<bool, Self::Error>;
}

/// One summary in a batch.
#[derive(Debug, Clone)]
pub struct SummaryItem {
    /// The node being summarized.
    pub node_id: NodeId,
    /// The grounded summary prose.
    pub summary: String,
    /// What produced this summary.
    pub algo_provenance: String,
    /// The prompt or algorithm version used.
    pub algo_version: String,
}

/// One call's batch, with its resolved authority.
#[derive(Debug, Clone)]
pub struct SummaryBatch<'a> {
    /// The resolved artifact every item lives in.
    pub artifact: ArtifactRef,
    /// The resolved authority ceiling every read and write band is held to.
    pub ceiling: SnapshotPredicate,
    /// The one node this call may write, when the call is bound to one.
    pub bound_node: Option<NodeId>,
    /// The caller id the items were claimed under.
    pub caller: Option<&'a str>,
    /// The submissions, in request order.
    pub items: Vec<SummaryItem>,
}

/// How one batch item ended.
#[derive(Debug)]
pub enum SummaryItemOutcome<E, R, C>
where
    E: std::error::Error + Send + Sync + 'static,
{
    /// The summary is written. A failed claim release after the durable write
    /// rides here rather than reading as a refused write.
    Accepted {
        /// The claim store's error, when the release failed.
        release_error: Option<C>,
    },
    /// The item names a node other than the one the call is bound to.
    NodeOutOfScope,
    /// The target did not resolve at the pin, or its context could not be
    /// built. Carries no detail: it could name a hidden child.
    ContextUnavailable,
    /// The target's band lies past the ceiling.
    WriteBandRefused(R),
    /// The binding may not write the target's kind.
    WriteRefused(R),
    /// The binding may not see the target's kind.
    NotVisible {
        /// The target's id.
        id: NodeId,
    },
    /// A node in view has a kind the declaration does not class.
    Undeclared(EligibilityError),
    /// The target itself cannot be summarized.
    TargetIneligible(IneligibleReason),
    /// A containment child of the target is hidden from the binding.
    HiddenChild,
    /// Another caller's live claim holds the node.
    ClaimedByOther,
    /// A foreign claim was found and no claim policy is declared.
    ClaimPolicyUndeclared,
    /// The host clock reads before the Unix epoch, so no lease can be dated.
    ClaimClock,
    /// The claim store failed.
    ClaimStore(C),
    /// The submit handler refused or failed the write.
    Rejected(HandlerError<E>),
}

/// Wall-clock Unix epoch milliseconds: leases must outlive a restart, which a
/// monotonic clock cannot. `None` when the clock reads before the epoch.
#[must_use]
pub fn now_ms() -> Option<i64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
}

/// Why a claim check did not clear the item.
enum ClaimRefusal<C> {
    PolicyUndeclared,
    Clock,
    Store(C),
}

/// Runs the summary submit sequence over every item, in order. `outcomes[i]`
/// always belongs to `items[i]`, including every refusal; the batch itself
/// never fails.
pub async fn submit_summary_batch<S, B, C>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    embedder: &dyn SummaryEmbedder,
    binding: &B,
    claims: Option<&C>,
    batch: SummaryBatch<'_>,
) -> Vec<SummaryItemOutcome<S::Error, B::Refusal, C::Error>>
where
    S: EnrichmentSubmitStore,
    B: SubmitBinding,
    C: SummaryClaims,
{
    let SummaryBatch {
        artifact,
        ceiling,
        bound_node,
        caller,
        items,
    } = batch;
    let claim_key = (
        artifact.artifact_id.to_string(),
        artifact.branch.to_string(),
    );
    let scope = Scope::Artifact(artifact);

    // Each request item is a complete pinned read → authorization →
    // context → CAS write cycle. Do not preflight a whole batch and write
    // later: a parent following its child in one request must see the
    // child's completed write, and a repeated target must see its first
    // position's summary and be refused, since a version holds one summary.
    // `outcomes[i]` always belongs to `items[i]`, including every refusal.
    let mut outcomes = Vec::with_capacity(items.len());
    for item in items {
        let node_id = item.node_id;
        // Before any read: an item for another node is refused without the
        // server learning or revealing anything about it.
        if bound_node.as_ref().is_some_and(|bound| *bound != node_id) {
            outcomes.push(SummaryItemOutcome::NodeOutOfScope);
            continue;
        }

        // `get_node` is a HEAD read and would bypass the resolved authority
        // ceiling. Pin the target before inspecting visibility, kind, or
        // eligibility so every later decision describes this exact row.
        let target = match read_node_at(store, &scope, &node_id, ceiling).await {
            Ok(target) => target,
            Err(err) => {
                let _ = err;
                outcomes.push(SummaryItemOutcome::ContextUnavailable);
                continue;
            }
        };
        // Lagom bounds gate WRITES too: a summary stamps at the target node's
        // OWN committed band, so route the SHARED write-band ceiling gate here
        // too. Keeps the whole `Wm` write-band class closed at one funnel: a
        // band past the pin is a per-item authority refusal (observable
        // alongside the kind gate below), so a future per-item version arg
        // cannot silently reopen it.
        if let Err(err) = binding.check_write_band(target.version.snapshot_start, ceiling) {
            outcomes.push(SummaryItemOutcome::WriteBandRefused(err));
            continue;
        }
        if let Err(err) = binding.check_write(target.core.kind.as_str()) {
            outcomes.push(SummaryItemOutcome::WriteRefused(err));
            continue;
        }
        if !binding.visible(target.core.kind.as_str()) {
            outcomes.push(SummaryItemOutcome::NotVisible { id: node_id });
            continue;
        }

        // Classify the exact visible target before any containment scan.
        // Unlike the advisory context path, summary submission rejects
        // EVERY ineligible target reason with the stable wire tag.
        let eligibility = match policy.classify(&target.core) {
            Ok(eligibility) => eligibility,
            Err(err) => {
                outcomes.push(SummaryItemOutcome::Undeclared(err));
                continue;
            }
        };
        if let Eligibility::Ineligible(reason) = eligibility {
            outcomes.push(SummaryItemOutcome::TargetIneligible(reason));
            continue;
        }

        // Build children from the SAME pinned target after its visibility,
        // eligibility, and write authority all passed. A dangling/context
        // failure is fixed and content-free; a hidden child is fail-closed
        // before the handler's gate can disclose it.
        let ctx =
            match enrichment_context_from_pinned_target(store, policy, &scope, target, ceiling)
                .await
            {
                Ok(ctx) => ctx,
                Err(HandlerError::Eligibility(err)) => {
                    outcomes.push(SummaryItemOutcome::Undeclared(err));
                    continue;
                }
                Err(_) => {
                    outcomes.push(SummaryItemOutcome::ContextUnavailable);
                    continue;
                }
            };
        if ctx
            .children
            .iter()
            .any(|child| !binding.visible(child.kind.as_str()))
        {
            outcomes.push(SummaryItemOutcome::HiddenChild);
            continue;
        }

        let claim_node = node_id.to_string();
        match held_by_another(claims, &claim_key, &claim_node, caller).await {
            Ok(false) => {}
            Ok(true) => {
                outcomes.push(SummaryItemOutcome::ClaimedByOther);
                continue;
            }
            Err(ClaimRefusal::PolicyUndeclared) => {
                outcomes.push(SummaryItemOutcome::ClaimPolicyUndeclared);
                continue;
            }
            Err(ClaimRefusal::Clock) => {
                outcomes.push(SummaryItemOutcome::ClaimClock);
                continue;
            }
            Err(ClaimRefusal::Store(err)) => {
                outcomes.push(SummaryItemOutcome::ClaimStore(err));
                continue;
            }
        }

        let submission = SummarySubmission {
            node_id,
            enrichment: Enrichment {
                algo_provenance: item.algo_provenance.into(),
                algo_version: item.algo_version.into(),
                review_due: false,
                last_reviewed_at: None,
                review_pass: 0,
                status: EnrichmentStatus::Enriched,
                summary: item.summary,
            },
        };
        match submit_summary(store, embedder, &scope, ctx, submission).await {
            Ok(()) => {
                // The summary is durable whatever happens here, so a failed
                // release must not read as a refused write; it rides the
                // accepted outcome instead of vanishing.
                let release_error = match claims {
                    Some(claims) => claims
                        .release(&claim_key.0, &claim_key.1, &claim_node)
                        .await
                        .err(),
                    None => None,
                };
                outcomes.push(SummaryItemOutcome::Accepted { release_error });
            }
            Err(error) => outcomes.push(SummaryItemOutcome::Rejected(error)),
        }
    }
    outcomes
}

/// Whether a live claim by someone other than `caller` forbids this submit.
/// No store wired means no claim can exist; the policy is read only when a
/// foreign claim is found, so an unclaimed submit never needs one.
async fn held_by_another<C: SummaryClaims>(
    claims: Option<&C>,
    (artifact_id, branch): &(String, String),
    node_id: &str,
    caller: Option<&str>,
) -> Result<bool, ClaimRefusal<C::Error>> {
    let Some(claims) = claims else {
        return Ok(false);
    };
    let now = now_ms().ok_or(ClaimRefusal::Clock)?;
    let Some(holder) = claims
        .holder(artifact_id, branch, node_id, now)
        .await
        .map_err(ClaimRefusal::Store)?
    else {
        return Ok(false);
    };
    if caller.is_some_and(|c| c == holder) {
        return Ok(false);
    }
    let foreign_submit = claims
        .foreign_submit()
        .await
        .map_err(ClaimRefusal::Store)?
        .ok_or(ClaimRefusal::PolicyUndeclared)?;
    Ok(!foreign_submit)
}
