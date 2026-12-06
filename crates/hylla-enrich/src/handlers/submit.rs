//! `hylla_submit_summary` — the ONE gated write path stamping the 6 flat
//! `enrichment_*` predicates onto a node, and the summary's own vector with
//! them: a summary is ALWAYS embedded, so the embedding route
//! is a parameter of this path rather than a later caller's option.
//!
//! Batched with independent PER-ITEM results (never abort the whole batch on
//! one item's gate rejection — an agent fleet submitting many nodes at once
//! needs to know exactly which ones landed), and re-running the SAME
//! [`crate::gate::containment_complete`] check `hylla_enrichment_context`'s
//! advisory view uses (ONE gated write path, so two copies of the gate
//! cannot drift apart) — an agent racing ahead of its siblings gets a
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
//! outcome — `status`, `review_due`, `review_pass` — setting them itself
//! after gate-checking so a caller can neither forge acceptance nor tamper
//! with the review-pass counter.
//!
//! A version holds one summary: a submit for a node whose open row already
//! holds a summary written for that version is refused
//! ([`HandlerError::VersionAlreadySummarized`]). A summary carried onto the
//! version and marked `review_due` is a placeholder: exactly one submit
//! replaces it and clears the flag. So the prior is none, an ineligible record
//! or a carried summary, and a written `review_pass` is 1, or one past that
//! record's pass.

use std::collections::BTreeMap;

use async_trait::async_trait;
use hylla_model::{ApplyReport, ChangeSet, Enrichment, EnrichmentStatus, NodeId, Scope};
use hylla_storage::traits::EnrichmentChildAnchor;
use hylla_storage::{CasExpectation, CasIntent};

use crate::gate::containment_complete;
use crate::handlers::context::{
    EnrichmentContext, EnrichmentStore, HandlerError, containment_children, gate_inputs,
    resolve_children,
};
use crate::policy::{Eligibility, EligibilityPolicy};
use crate::summary_embed::SummaryEmbedder;

/// The enrichment-submit extension of [`EnrichmentStore`].
///
/// A summary is grounded in an exact pinned target and containment frontier,
/// so its sole write must atomically re-check those anchors with
/// [`CasIntent::EnrichmentSubmit`]. This deliberately does not expose plain
/// [`EnrichmentStore::apply`]: a read-gate-plain-write sequence would reopen
/// the target/child/frontier race this port closes.
#[async_trait]
pub trait EnrichmentSubmitStore: EnrichmentStore {
    /// Applies one atomic enrichment-submit compare-and-set together with the
    /// summary's own vector.
    ///
    /// The vector is a PARAMETER, not a follow-up call: a summary is always
    /// embedded, and two calls could land the text and lose the
    /// vector, leaving a node permanently unsearchable by its summary with
    /// nothing left to retry.
    async fn apply_enrichment_cas(
        &self,
        changes: ChangeSet,
        expectation: CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, Self::Error>;
}

/// One summary submission in a `hylla_submit_summary` batch.
#[derive(Debug, Clone)]
pub struct SummarySubmission {
    /// The node being summarized.
    pub node_id: NodeId,
    /// The caller-built enrichment envelope: `algo_provenance`,
    /// `algo_version`, and `last_reviewed_at` are taken as given;
    /// `status`/`review_due`/`review_pass` are set by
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
pub async fn submit_summaries<S: EnrichmentSubmitStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    embedder: &dyn SummaryEmbedder,
    scope: &Scope,
    items: Vec<SummarySubmission>,
) -> Vec<SubmitOutcome<S::Error>> {
    let mut outcomes = Vec::with_capacity(items.len());
    for item in items {
        let node_id = item.node_id.clone();
        match submit_one(store, policy, embedder, scope, item).await {
            Ok(()) => outcomes.push(SubmitOutcome::Accepted { node_id }),
            Err(error) => outcomes.push(SubmitOutcome::Rejected { node_id, error }),
        }
    }
    outcomes
}

/// Builds and applies one atomic summary write from an already-authorized
/// [`EnrichmentContext`] and its pinned target. Every target ineligibility is
/// rejected before the containment gate; accepted writes use only
/// [`EnrichmentSubmitStore::apply_enrichment_cas`], never plain `apply`.
pub async fn submit_summary<S: EnrichmentSubmitStore>(
    store: &S,
    embedder: &dyn SummaryEmbedder,
    scope: &Scope,
    context: EnrichmentContext,
    item: SummarySubmission,
) -> Result<(), HandlerError<S::Error>> {
    // The context carries the exact pinned target classification. Check it
    // before touching the child gate: grounding cannot turn a bookkeeping,
    // stub, or substrate row into a legitimate summary target.
    if let Eligibility::Ineligible(reason) = context.target_eligibility {
        return Err(HandlerError::TargetIneligible {
            id: item.node_id.clone(),
            reason,
        });
    }

    // A version holds one summary: a new summary comes only with a new
    // version. A summary carried onto this version is marked `review_due` and
    // is a placeholder, so it takes one submit; the submit clears the flag, and
    // a further one is refused here. Checked ahead of the child gate, so a
    // permanent refusal never reads as a gate answer.
    if context
        .node
        .enrichment
        .as_ref()
        .is_some_and(|prior| prior.status == EnrichmentStatus::Enriched && !prior.review_due)
    {
        return Err(HandlerError::VersionAlreadySummarized { id: item.node_id });
    }

    let (child_id_list, summaries, ineligible) = gate_inputs(&context.children);
    containment_complete(&item.node_id, &child_id_list, &summaries, &ineligible)?;
    let review_pass = context
        .node
        .enrichment
        .as_ref()
        .map_or(Some(1), |e| e.review_pass.checked_add(1))
        .ok_or_else(|| HandlerError::ReviewPassOverflow {
            id: item.node_id.clone(),
        })?;
    let mut enrichment = item.enrichment.clone();
    enrichment.status = EnrichmentStatus::Enriched;
    enrichment.review_due = false;
    enrichment.review_pass = review_pass;

    let children = context
        .children
        .into_iter()
        .map(|child| {
            (
                child.id,
                EnrichmentChildAnchor {
                    expected_snapshot_start: child.snapshot_start,
                    expected_content_hash: child.content_fingerprint,
                    expected_prior_enrichment: child.enrichment,
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    // A dependency whose generation moved has changed since the summary was
    // grounded, and the target's own row need not move with it: a re-ingest
    // writes a new row only where a summary is at stake.
    let dependencies = context
        .dependencies
        .iter()
        .map(|dependency| (dependency.id.clone(), dependency.snapshot_start))
        .collect::<BTreeMap<_, _>>();
    let expected_content_fingerprint = context.node.core.content_fingerprint();
    let expected_prior_enrichment = context.node.enrichment.clone();
    let expected_snapshot_start = context.node.version.snapshot_start;
    let mut updated = context.node;
    updated.enrichment = Some(enrichment);

    // Ahead of the write: a provider fault here must leave the node exactly as
    // it was, not a summary nobody can search for.
    let summary_embedding = embedder
        .embed_summary(&item.node_id, &item.enrichment.summary)
        .await
        .map_err(HandlerError::SummaryEmbed)?;

    let cs = ChangeSet {
        scope: scope.clone(),
        evict_file_paths: Vec::new(),
        nodes: vec![updated],
        edges: Vec::new(),
    };
    store
        .apply_enrichment_cas(
            cs,
            CasExpectation {
                node_id: item.node_id,
                expected_snapshot_start,
                intent: CasIntent::EnrichmentSubmit {
                    expected_content_fingerprint,
                    expected_prior_enrichment,
                    children,
                    dependencies,
                },
            },
            summary_embedding,
        )
        .await
        .map_err(HandlerError::Store)?;
    Ok(())
}

/// The single-item read-gate-CAS sequence [`submit_summaries`] applies
/// independently and sequentially to every batch member.
async fn submit_one<S: EnrichmentSubmitStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    embedder: &dyn SummaryEmbedder,
    scope: &Scope,
    item: SummarySubmission,
) -> Result<(), HandlerError<S::Error>> {
    let node = store
        .get_node(scope, &item.node_id)
        .await
        .map_err(HandlerError::Store)?;

    // Keep target eligibility ahead of every containment read. The context
    // constructor intentionally permits non-bookkeeping ineligible targets so
    // this write authority, not an advisory read, rejects every reason.
    let target_eligibility = policy.classify(&node.core)?;
    if let Eligibility::Ineligible(reason) = target_eligibility {
        return Err(HandlerError::TargetIneligible {
            id: item.node_id,
            reason,
        });
    }

    let child_ids = containment_children(store, scope, &node.core.id).await?;
    let children = resolve_children(store, policy, scope, &child_ids).await?;
    submit_summary(
        store,
        embedder,
        scope,
        EnrichmentContext {
            node,
            target_eligibility,
            children,
            // The write gate's acceptance is containment-completeness only,
            // and this path reads at HEAD, so no earlier grounding read exists
            // for a dependency anchor to hold: it anchors none.
            dependencies: Vec::new(),
            // Grounding text is for the agent writing a summary; the write
            // path reads none of it.
            own_content: None,
        },
        item,
    )
    .await
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder, Snapshot,
        SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_test_support::fixtures::test_artifact;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::gate::GateError;
    use crate::policy::fixture_policy;

    #[async_trait]
    impl EnrichmentSubmitStore for SqliteStorage {
        async fn apply_enrichment_cas(
            &self,
            changes: ChangeSet,
            expectation: CasExpectation,
            summary_embedding: Vec<f32>,
        ) -> Result<ApplyReport, Self::Error> {
            SqliteStorage::apply_enrichment_submit(self, changes, expectation, summary_embedding)
                .await
        }
    }

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(hylla_ingest::testing::dimension())
            .expect("declare the vector width before schema");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    /// The declared summary route these fixtures submit through: the shared
    /// test content declaration, reused so one model identity governs both
    /// facets exactly as a real corpus's single declaration does.
    fn embedder() -> crate::summary_embed::SummaryEmbeddingRuntime {
        let content = hylla_ingest::testing::content_embedding_runtime();
        crate::summary_embed::SummaryEmbeddingRuntime::new(
            content.bounded(),
            *content.guard(),
            *content.token_counter(),
            content.model(),
            content.dimension(),
        )
        .expect("the shared test declaration is self-consistent")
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
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(version)),
            enrichment: None,
            position: None,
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
            span: None,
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
        let policy = fixture_policy();

        let parent = node(&artifact, "parent", "file.Source", 1);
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
            &embedder(),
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
            &embedder(),
            &scope,
            vec![submission(child.core.id.clone())],
        )
        .await;
        assert!(matches!(child_outcomes[0], SubmitOutcome::Accepted { .. }));

        // Now the parent submission is accepted.
        let outcomes = submit_summaries(
            &storage,
            &policy,
            &embedder(),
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
        let policy = fixture_policy();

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
            &embedder(),
            &scope,
            vec![submission(leaf.core.id.clone())],
        )
        .await;
        assert!(matches!(outcomes[0], SubmitOutcome::Accepted { .. }));
    }

    /// The developer's rule: a version holds one summary. A second submit for
    /// the same open row is refused before it is embedded or written, and the
    /// first summary stays as it was.
    #[tokio::test]
    async fn a_second_summary_on_one_version_is_refused_and_the_first_survives() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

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
            &embedder(),
            &scope,
            vec![submission(leaf.core.id.clone()), {
                let mut second = submission(leaf.core.id.clone());
                second.enrichment.summary = "a second summary of the same version".to_string();
                second
            }],
        )
        .await;
        assert!(matches!(outcomes[0], SubmitOutcome::Accepted { .. }));
        match &outcomes[1] {
            SubmitOutcome::Rejected { node_id, error } => {
                assert_eq!(*node_id, leaf.core.id);
                assert!(
                    matches!(
                        error,
                        HandlerError::VersionAlreadySummarized { id } if *id == leaf.core.id
                    ),
                    "expected VersionAlreadySummarized, got {error:?}"
                );
            }
            SubmitOutcome::Accepted { .. } => panic!("a second summary must be refused"),
        }

        let stored = storage
            .get_node(&scope, &leaf.core.id)
            .await
            .expect("get_node");
        assert_eq!(
            stored.version.snapshot_start, leaf.version.snapshot_start,
            "the refusal opened no new version"
        );
        let enrichment = stored.enrichment.expect("the first summary survives");
        assert_eq!(enrichment.summary, "a grounded summary of this node");
        assert_eq!(enrichment.review_pass, 1);
    }

    /// The developer's ruling: a summary carried onto a new version is a
    /// placeholder. The new version takes exactly one new summary, which
    /// replaces the carried one and clears "review due"; a second is refused,
    /// and the old version keeps the summary written for it.
    #[tokio::test]
    async fn a_carried_summary_takes_one_new_summary_and_the_old_version_keeps_its_own() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

        let mut old = node(&artifact, "leaf", "code.Function", 1);
        old.enrichment = Some(Enrichment {
            review_pass: 1,
            summary: "the old version's summary".to_string(),
            ..submission(old.core.id.clone()).enrichment
        });
        let mut carried = node(&artifact, "leaf", "code.Function", 2);
        carried.enrichment = Some(Enrichment {
            review_due: true,
            ..old.enrichment.clone().expect("old enrichment")
        });
        for version in [old.clone(), carried.clone()] {
            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![version],
                    edges: Vec::new(),
                })
                .await
                .expect("apply fixture");
        }

        let outcomes = submit_summaries(
            &storage,
            &policy,
            &embedder(),
            &scope,
            vec![
                {
                    let mut new = submission(carried.core.id.clone());
                    new.enrichment.summary = "the new version's summary".to_string();
                    new
                },
                {
                    let mut second = submission(carried.core.id.clone());
                    second.enrichment.summary = "a second summary of the new version".to_string();
                    second
                },
            ],
        )
        .await;
        assert!(
            matches!(outcomes[0], SubmitOutcome::Accepted { .. }),
            "a carried summary takes one new summary: {outcomes:?}"
        );
        match &outcomes[1] {
            SubmitOutcome::Rejected { error, .. } => assert!(
                matches!(
                    error,
                    HandlerError::VersionAlreadySummarized { id } if *id == carried.core.id
                ),
                "expected VersionAlreadySummarized, got {error:?}"
            ),
            SubmitOutcome::Accepted { .. } => panic!("a second summary must be refused"),
        }

        let head = storage
            .get_node(&scope, &carried.core.id)
            .await
            .expect("get_node");
        assert_eq!(
            head.version.snapshot_start, carried.version.snapshot_start,
            "the new summary lands in place on the new version"
        );
        let enrichment = head.enrichment.expect("the new summary");
        assert_eq!(enrichment.summary, "the new version's summary");
        assert!(!enrichment.review_due, "the new summary is not due");
        assert_eq!(enrichment.review_pass, 2);

        let old_row =
            hylla_storage::Storage::get_node_at(&storage, &scope, &old.core.id, Snapshot::new(1))
                .await
                .expect("the old version");
        assert_eq!(
            old_row.enrichment, old.enrichment,
            "the old version keeps its own summary"
        );
    }

    /// A summarized target is refused for what it is, even when a child no
    /// longer passes the containment gate: the refusal is permanent, so it must
    /// not hide behind a gate answer that invites a retry.
    #[tokio::test]
    async fn a_summarized_target_is_refused_before_the_child_gate() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

        let mut parent = node(&artifact, "parent", "file.Source", 1);
        parent.enrichment = Some(Enrichment {
            review_pass: 1,
            ..submission(parent.core.id.clone()).enrichment
        });
        let child = node(&artifact, "child", "code.Function", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child],
                edges: vec![contains_edge(&artifact, "parent", "child", 1)],
            })
            .await
            .expect("apply fixture");

        let outcomes = submit_summaries(
            &storage,
            &policy,
            &embedder(),
            &scope,
            vec![submission(parent.core.id.clone())],
        )
        .await;
        match &outcomes[0] {
            SubmitOutcome::Rejected { error, .. } => assert!(
                matches!(
                    error,
                    HandlerError::VersionAlreadySummarized { id } if *id == parent.core.id
                ),
                "expected VersionAlreadySummarized, got {error:?}"
            ),
            SubmitOutcome::Accepted { .. } => panic!("a second summary must be refused"),
        }
    }

    /// The developer's rule: no summary and no summary vector lands on a lock
    /// file or a package it pins, whatever text the node carries.
    #[tokio::test]
    async fn a_lock_file_or_package_summary_is_refused_and_writes_nothing() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let nodes: Vec<Node> = [
            ("Cargo.lock", "build.Lockfile.Cargo"),
            ("deps-package/cargo/serde@1.0.0", "deps.Package.cargo"),
        ]
        .into_iter()
        .map(|(segment, kind)| {
            let mut node = node(&artifact, segment, kind, 1);
            node.core.content = Some("name = \"serde\"".into());
            node
        })
        .collect();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: nodes.clone(),
                edges: Vec::new(),
            })
            .await
            .expect("apply fixture");

        let outcomes = submit_summaries(
            &storage,
            &fixture_policy(),
            &embedder(),
            &scope,
            nodes
                .iter()
                .map(|n| submission(n.core.id.clone()))
                .collect(),
        )
        .await;

        let ids: Vec<NodeId> = nodes.iter().map(|n| n.core.id.clone()).collect();
        for (outcome, node) in outcomes.iter().zip(&nodes) {
            let kind = node.core.kind.as_str();
            assert!(
                matches!(
                    outcome,
                    SubmitOutcome::Rejected {
                        error: HandlerError::TargetIneligible {
                            reason: crate::policy::IneligibleReason::GraphOnly,
                            ..
                        },
                        ..
                    }
                ),
                "{kind}: {outcome:?}"
            );
            let stored = storage
                .get_node(&scope, &node.core.id)
                .await
                .expect("get_node");
            assert!(stored.enrichment.is_none(), "{kind}: no summary is written");
        }
        assert_eq!(outcomes.len(), nodes.len());
        let vectors = hylla_storage::Storage::vector(&storage)
            .expect("vector capability")
            .vectors_open_at(&scope, &ids, Snapshot::new(1))
            .await
            .expect("open vectors");
        assert!(vectors.is_empty(), "no vector is written: {vectors:?}");
    }

    /// One batch, one real SQLite store: an ineligible TARGET is a
    /// typed refusal that writes nothing, while a legitimate contentless
    /// `doc.Doc` sibling in the SAME batch is accepted.
    #[tokio::test]
    async fn ineligible_targets_are_refused_typed_while_contentless_doc_root_is_accepted() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

        // (segment, kind, expected reason — `None` = must be accepted).
        let cases: [(&str, &str, Option<crate::policy::IneligibleReason>); 5] = [
            (
                "anchor",
                hylla_model::node::SLOT_ANCHOR_KIND,
                Some(crate::policy::IneligibleReason::Bookkeeping),
            ),
            (
                "stub",
                "code.ImportTarget",
                Some(crate::policy::IneligibleReason::ExternalStub),
            ),
            (
                "lock",
                "code.LockAcquire",
                Some(crate::policy::IneligibleReason::GraphOnly),
            ),
            ("book.pdf", "doc.Doc", None),
            ("near", "code.SlotAnchor", None),
        ];

        let nodes: Vec<Node> = cases
            .iter()
            .map(|(seg, kind, _)| node(&artifact, seg, kind, 1))
            .collect();
        let dangling_child = NodeIdBuilder::new(&artifact).segment("missing").build();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: nodes.clone(),
                edges: vec![Edge {
                    to: dangling_child,
                    ..contains_edge(&artifact, "anchor", "ignored", 1)
                }],
            })
            .await
            .expect("apply fixture");

        let outcomes = submit_summaries(
            &storage,
            &policy,
            &embedder(),
            &scope,
            nodes
                .iter()
                .map(|n| submission(n.core.id.clone()))
                .collect(),
        )
        .await;

        for (i, ((seg, _, expected), n)) in cases.iter().zip(nodes.iter()).enumerate() {
            let stored = storage
                .get_node(&scope, &n.core.id)
                .await
                .expect("get_node")
                .enrichment;
            match expected {
                Some(reason) => {
                    match &outcomes[i] {
                        SubmitOutcome::Rejected { node_id, error } => {
                            assert_eq!(*node_id, n.core.id);
                            assert!(
                                matches!(
                                    error,
                                    HandlerError::TargetIneligible { reason: got, .. } if got == reason
                                ),
                                "{seg}: expected TargetIneligible({reason}), got {error:?}"
                            );
                            // Stable typed tag reaches the caller-facing text.
                            assert!(error.to_string().contains(reason.tag()));
                        }
                        SubmitOutcome::Accepted { .. } => panic!("{seg} must be refused"),
                    }
                    assert!(stored.is_none(), "{seg}: no enrichment may be written");
                }
                None => {
                    assert!(
                        matches!(outcomes[i], SubmitOutcome::Accepted { .. }),
                        "{seg} is a legitimate target: {:?}",
                        outcomes[i]
                    );
                    assert!(stored.is_some(), "{seg}: enrichment must be written");
                }
            }
        }
    }

    #[tokio::test]
    async fn batch_submission_reports_independent_per_item_results() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

        let parent = node(&artifact, "parent", "file.Source", 1);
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
            &embedder(),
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

    /// A re-ingest keeps the row of a caller that holds no summary when only
    /// its callee changed, so the caller's own anchor cannot see the change.
    /// A summary grounded in the callee's old generation is refused; one
    /// submitted before the callee moved lands.
    #[tokio::test]
    async fn a_summary_grounded_in_a_dependency_that_moved_is_refused() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();
        let first = Snapshot::committed(1).expect("committed fixture snapshot");
        let calls = |from: &str| Edge {
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            ..contains_edge(&artifact, from, "callee", first.value())
        };
        let callee = node(&artifact, "callee", "code.Function", first.value());
        let early = node(&artifact, "early", "code.Function", first.value());
        let late = node(&artifact, "late", "code.Function", first.value());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![callee.clone(), early.clone(), late.clone()],
                edges: vec![calls("early"), calls("late")],
            })
            .await
            .expect("seed the callee and its callers");
        let outcomes = submit_summaries(
            &storage,
            &policy,
            &embedder(),
            &scope,
            vec![submission(callee.core.id.clone())],
        )
        .await;
        assert!(matches!(outcomes[0], SubmitOutcome::Accepted { .. }));
        let mut contexts = Vec::new();
        for caller in [&early, &late] {
            let context = crate::handlers::context::enrichment_context(
                &storage,
                &policy,
                &scope,
                &caller.core.id,
                hylla_model::SnapshotPredicate::at(first),
            )
            .await
            .expect("caller context");
            let grounded: Vec<&NodeId> = context.dependencies.iter().map(|d| &d.id).collect();
            assert_eq!(
                grounded,
                [&callee.core.id],
                "the context grounds the caller in its callee"
            );
            contexts.push(context);
        }
        let late_context = contexts.pop().expect("late");
        let early_context = contexts.pop().expect("early");

        submit_summary(
            &storage,
            &embedder(),
            &scope,
            early_context,
            submission(early.core.id.clone()),
        )
        .await
        .expect("the callee has not moved: the summary lands");

        // The callee written again at a new generation, as a re-ingest of a
        // body edit writes it; neither caller's row moves.
        let second = Snapshot::committed(2).expect("committed fixture snapshot");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![node(&artifact, "callee", "code.Function", second.value())],
                edges: Vec::new(),
            })
            .await
            .expect("re-ingest the callee");
        let err = submit_summary(
            &storage,
            &embedder(),
            &scope,
            late_context,
            submission(late.core.id.clone()),
        )
        .await
        .expect_err("a summary grounded in the old callee must drift");
        assert!(
            matches!(
                &err,
                HandlerError::Store(hylla_storage_sqlite::SqliteError::CasDrift {
                    id,
                    cause: hylla_storage::CasDriftCause::AnchorDrift,
                    ..
                }) if *id == callee.core.id
            ),
            "{err:?}"
        );
        let late_row = storage.get_node(&scope, &late.core.id).await.expect("late");
        assert_eq!(
            (late_row.version.snapshot_start, late_row.enrichment),
            (first, None),
            "the refused summary wrote nothing"
        );
    }

    #[tokio::test]
    async fn atomic_submit_rejects_stale_target_child_and_frontier_without_target_write() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();
        let committed = Snapshot::committed(1).expect("committed fixture snapshot");
        let version = committed.value();

        // Target drift: the first atomic submit consumes the exact `None`
        // prior-enrichment anchor; replaying its old context must not clobber it.
        let target = node(&artifact, "target", "code.Function", version);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![target.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("seed target");
        let target_context = crate::handlers::context::enrichment_context(
            &storage,
            &policy,
            &scope,
            &target.core.id,
            hylla_model::SnapshotPredicate::at(committed),
        )
        .await
        .expect("target context");
        submit_summary(
            &storage,
            &embedder(),
            &scope,
            target_context.clone(),
            submission(target.core.id.clone()),
        )
        .await
        .expect("first target submit");
        let err = submit_summary(
            &storage,
            &embedder(),
            &scope,
            target_context,
            submission(target.core.id.clone()),
        )
        .await
        .expect_err("stale target must drift");
        assert!(matches!(
            err,
            HandlerError::Store(hylla_storage_sqlite::SqliteError::CasDrift {
                cause: hylla_storage::CasDriftCause::AnchorDrift,
                ..
            })
        ));
        let saved = storage
            .get_node(&scope, &target.core.id)
            .await
            .expect("target");
        assert_eq!(saved.enrichment.expect("first enrichment").review_pass, 1);

        // Child drift: the parent context quoted the child's row; an in-place
        // content rewrite of that child invalidates the context and leaves the
        // parent unwritten.
        let parent = node(&artifact, "parent", "file.Source", version);
        let child = node(&artifact, "child", "code.Function", version);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone()],
                edges: vec![contains_edge(&artifact, "parent", "child", version)],
            })
            .await
            .expect("seed parent and child");
        let child_context = crate::handlers::context::enrichment_context(
            &storage,
            &policy,
            &scope,
            &child.core.id,
            hylla_model::SnapshotPredicate::at(committed),
        )
        .await
        .expect("child context");
        submit_summary(
            &storage,
            &embedder(),
            &scope,
            child_context,
            submission(child.core.id.clone()),
        )
        .await
        .expect("child pass one");
        let parent_context = crate::handlers::context::enrichment_context(
            &storage,
            &policy,
            &scope,
            &parent.core.id,
            hylla_model::SnapshotPredicate::at(committed),
        )
        .await
        .expect("parent context");
        let mut rewritten = storage
            .get_node(&scope, &child.core.id)
            .await
            .expect("summarized child");
        rewritten.core.content = Some("child body, rewritten in place".to_string());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![rewritten],
                edges: Vec::new(),
            })
            .await
            .expect("same-version in-place child content re-apply");
        assert!(
            submit_summary(
                &storage,
                &embedder(),
                &scope,
                parent_context,
                submission(parent.core.id.clone())
            )
            .await
            .is_err()
        );
        assert!(
            storage
                .get_node(&scope, &parent.core.id)
                .await
                .expect("parent")
                .enrichment
                .is_none()
        );

        // Frontier drift: a child added after the context pin invalidates the
        // set-equal contains anchor and leaves the target unwritten.
        let frontier = node(&artifact, "frontier", "file.Source", version);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![frontier.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("seed frontier");
        let frontier_context = crate::handlers::context::enrichment_context(
            &storage,
            &policy,
            &scope,
            &frontier.core.id,
            hylla_model::SnapshotPredicate::at(committed),
        )
        .await
        .expect("frontier context");
        let added = node(&artifact, "added", "code.Function", version);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![added],
                edges: vec![contains_edge(&artifact, "frontier", "added", version)],
            })
            .await
            .expect("add child");
        assert!(
            submit_summary(
                &storage,
                &embedder(),
                &scope,
                frontier_context,
                submission(frontier.core.id.clone())
            )
            .await
            .is_err()
        );
        assert!(
            storage
                .get_node(&scope, &frontier.core.id)
                .await
                .expect("frontier")
                .enrichment
                .is_none()
        );
    }
}
