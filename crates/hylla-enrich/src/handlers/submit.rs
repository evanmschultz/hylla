//! `hylla_submit_summary` — the ONE gated write path stamping the 6 flat
//! `enrichment_*` predicates onto a node.
//!
//! Batched with independent PER-ITEM results (never abort the whole batch on
//! one item's gate rejection — an agent fleet submitting many nodes at once
//! needs to know exactly which ones landed), and re-running the SAME
//! [`crate::gate::containment_complete`] check `hylla_enrichment_context`'s
//! advisory view uses (`docs/RUST_REWRITE_EVALUATION.md` "ONE gated write
//! path… the v1 gate duplication between enforce.go and containmentReadiness
//! cannot recur") — an agent racing ahead of its siblings gets a
//! deterministic first-offender rejection here, never a silently ungrounded
//! summary.
//!
//! `hylla-enrich` deliberately does not depend on the `time` crate directly
//! (only `hylla_model` does, for [`Enrichment::last_reviewed_at`]); a caller
//! supplies the review timestamp inside an already-built [`Enrichment`]
//! envelope (`SummarySubmission::enrichment`) rather than this crate naming
//! `time::OffsetDateTime` itself. This also draws a clean authority line:
//! the CALLER (the MCP tool layer, in a later unit) owns provenance/timing
//! (`algo_provenance`, `algo_version`, `last_reviewed_at`), while THIS
//! handler is the sole authority over the three fields that encode gate
//! outcome — `status`, `review_due`, `review_pass` — overwriting them itself
//! after gate-checking so a caller can neither forge acceptance nor tamper
//! with the monotonic review-pass counter.

use hylla_model::{ChangeSet, Enrichment, EnrichmentStatus, NodeId, Scope};

use crate::gate::containment_complete;
use crate::handlers::context::{
    EnrichmentStore, HandlerError, containment_children, gate_inputs, resolve_children,
};
use crate::policy::EligibilityPolicy;

/// One summary submission in a `hylla_submit_summary` batch.
#[derive(Debug, Clone)]
pub struct SummarySubmission {
    /// The node being summarized.
    pub node_id: NodeId,
    /// The caller-built enrichment envelope: `algo_provenance`,
    /// `algo_version`, and `last_reviewed_at` are taken as given;
    /// `status`/`review_due`/`review_pass` are overwritten by
    /// [`submit_summaries`] once the gate accepts this item (see module
    /// doc).
    pub enrichment: Enrichment,
}

/// The per-item outcome of a batch submission.
#[derive(Debug)]
pub enum SubmitOutcome<E>
where
    E: std::error::Error + Send + Sync + 'static,
{
    /// The gate accepted this item and the write landed.
    Accepted {
        /// The node that was summarized.
        node_id: NodeId,
    },
    /// The gate (or an underlying store error) rejected this item; the rest
    /// of the batch is unaffected.
    Rejected {
        /// The node whose submission was rejected.
        node_id: NodeId,
        /// Why.
        error: HandlerError<E>,
    },
}

/// Store-backed logic for `hylla_submit_summary`: gate-checks and, once
/// accepted, writes each submission's [`Enrichment`] independently.
///
/// A rejected item never affects its siblings in `items` — each is its own
/// read-gate-write sequence against the store.
pub async fn submit_summaries<S: EnrichmentStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    scope: &Scope,
    items: Vec<SummarySubmission>,
) -> Vec<SubmitOutcome<S::Error>> {
    let mut outcomes = Vec::with_capacity(items.len());
    for item in items {
        let node_id = item.node_id.clone();
        match submit_one(store, policy, scope, &item).await {
            Ok(()) => outcomes.push(SubmitOutcome::Accepted { node_id }),
            Err(error) => outcomes.push(SubmitOutcome::Rejected { node_id, error }),
        }
    }
    outcomes
}

/// The single-item gate-check-then-write sequence [`submit_summaries`]
/// applies independently to every batch member.
async fn submit_one<S: EnrichmentStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    scope: &Scope,
    item: &SummarySubmission,
) -> Result<(), HandlerError<S::Error>> {
    let node = store
        .get_node(scope, &item.node_id)
        .await
        .map_err(HandlerError::Store)?;

    // Re-derive the EXACT gate inputs `hylla_enrichment_context` would show
    // this same agent — the server-side re-check that makes the gate
    // authoritative rather than merely advisory.
    let child_ids = containment_children(store, scope, &item.node_id).await?;
    let children = resolve_children(store, policy, scope, &child_ids).await?;
    let (child_id_list, summaries, ineligible) = gate_inputs(&children);
    containment_complete(&item.node_id, &child_id_list, &summaries, &ineligible)?;

    let review_pass = node.enrichment.as_ref().map_or(0, |e| e.review_pass) + 1;
    let mut enrichment = item.enrichment.clone();
    enrichment.status = EnrichmentStatus::Enriched;
    enrichment.review_due = false;
    enrichment.review_pass = review_pass;

    let mut updated = node;
    updated.enrichment = Some(enrichment);

    let cs = ChangeSet {
        scope: scope.clone(),
        evict_file_paths: Vec::new(),
        nodes: vec![updated],
        edges: Vec::new(),
    };
    store.apply(cs).await.map_err(HandlerError::Store)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder, Snapshot,
        SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use hylla_test_support::fixtures::test_artifact;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::gate::GateError;
    use crate::policy::DefaultEligibilityPolicy;

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str, version: i64) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
            },
            version: SnapshotWindow::open(Snapshot::new(version)),
            enrichment: None,
        }
    }

    fn contains_edge(artifact: &ArtifactRef, from: &str, to: &str, version: i64) -> Edge {
        Edge {
            from: NodeIdBuilder::new(artifact).segment(from).build(),
            to: NodeIdBuilder::new(artifact).segment(to).build(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(version)),
        }
    }

    /// A caller-built enrichment envelope, as an agent/MCP layer (which does
    /// depend on `time`) would supply — `last_reviewed_at: None` here is a
    /// valid, fully-typed `Option<time::OffsetDateTime>` value inferred from
    /// [`Enrichment`]'s own field declaration, so this test fixture needs no
    /// `time` import either (see module doc).
    fn submission(node_id: NodeId) -> SummarySubmission {
        SummarySubmission {
            node_id,
            enrichment: Enrichment {
                algo_provenance: "summarize@0.1.0".into(),
                algo_version: "v1".into(),
                review_due: false,
                last_reviewed_at: None,
                review_pass: 0,
                status: EnrichmentStatus::Enriched,
                summary: "a grounded summary of this node".to_string(),
            },
        }
    }

    /// The acceptance behavior this unit exists for: a parent with an
    /// unsummarized child is REJECTED; once the child is summarized (via the
    /// same gated write path), the parent submission is ACCEPTED.
    #[tokio::test]
    async fn submit_rejected_until_children_summarized_then_accepted() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        let parent = node(&artifact, "parent", "code.File", 1);
        let child = node(&artifact, "child", "code.Function", 1);
        let cs = ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![parent.clone(), child.clone()],
            edges: vec![contains_edge(&artifact, "parent", "child", 1)],
        };
        storage.apply(cs).await.expect("apply fixture");

        // Parent rejected: child has no summary yet.
        let outcomes = submit_summaries(
            &storage,
            &policy,
            &scope,
            vec![submission(parent.core.id.clone())],
        )
        .await;
        assert_eq!(outcomes.len(), 1);
        match &outcomes[0] {
            SubmitOutcome::Rejected { node_id, error } => {
                assert_eq!(*node_id, parent.core.id);
                assert!(matches!(
                    error,
                    HandlerError::Gate(GateError::UnsummarizedChild { .. })
                ));
            }
            SubmitOutcome::Accepted { .. } => panic!("expected rejection"),
        }

        // Summarize the child first.
        let child_outcomes = submit_summaries(
            &storage,
            &policy,
            &scope,
            vec![submission(child.core.id.clone())],
        )
        .await;
        assert!(matches!(child_outcomes[0], SubmitOutcome::Accepted { .. }));

        // Now the parent submission is accepted.
        let outcomes = submit_summaries(
            &storage,
            &policy,
            &scope,
            vec![submission(parent.core.id.clone())],
        )
        .await;
        assert!(matches!(outcomes[0], SubmitOutcome::Accepted { .. }));

        let stored_parent = storage
            .get_node(&scope, &parent.core.id)
            .await
            .expect("get_node");
        let enrichment = stored_parent.enrichment.expect("enrichment written");
        assert_eq!(enrichment.status, EnrichmentStatus::Enriched);
        assert_eq!(enrichment.review_pass, 1);
        assert!(!enrichment.review_due);
        assert_eq!(enrichment.summary, "a grounded summary of this node");
    }

    #[tokio::test]
    async fn leaf_with_no_children_is_accepted_immediately() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        let leaf = node(&artifact, "leaf", "code.Function", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![leaf.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply fixture");

        let outcomes = submit_summaries(
            &storage,
            &policy,
            &scope,
            vec![submission(leaf.core.id.clone())],
        )
        .await;
        assert!(matches!(outcomes[0], SubmitOutcome::Accepted { .. }));
    }

    #[tokio::test]
    async fn re_submission_increments_review_pass() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        let leaf = node(&artifact, "leaf", "code.Function", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![leaf.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply fixture");

        submit_summaries(
            &storage,
            &policy,
            &scope,
            vec![submission(leaf.core.id.clone())],
        )
        .await;
        submit_summaries(
            &storage,
            &policy,
            &scope,
            vec![submission(leaf.core.id.clone())],
        )
        .await;

        let stored = storage
            .get_node(&scope, &leaf.core.id)
            .await
            .expect("get_node");
        assert_eq!(stored.enrichment.expect("enrichment").review_pass, 2);
    }

    #[tokio::test]
    async fn batch_submission_reports_independent_per_item_results() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        let parent = node(&artifact, "parent", "code.File", 1);
        let child = node(&artifact, "child", "code.Function", 1);
        let leaf = node(&artifact, "leaf", "code.Function", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone(), leaf.clone()],
                edges: vec![contains_edge(&artifact, "parent", "child", 1)],
            })
            .await
            .expect("apply fixture");

        // parent has an unsummarized child (rejected); leaf has none (accepted)
        // — one batch call, independent outcomes for each.
        let outcomes = submit_summaries(
            &storage,
            &policy,
            &scope,
            vec![
                submission(parent.core.id.clone()),
                submission(leaf.core.id.clone()),
            ],
        )
        .await;
        assert_eq!(outcomes.len(), 2);
        assert!(matches!(outcomes[0], SubmitOutcome::Rejected { .. }));
        assert!(matches!(outcomes[1], SubmitOutcome::Accepted { .. }));
    }
}
