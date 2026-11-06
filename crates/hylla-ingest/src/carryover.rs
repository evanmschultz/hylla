//! Summary carry-over across a re-ingest.
//!
//! A node that depends on nothing that changed KEEPS its summary; a node whose
//! own bytes changed, or any of whose dependencies changed, owes a new one all
//! the way up to the artifact (DL-348 item 3). Without this, every re-ingest
//! re-spends the whole corpus's tokens.
//!
//! "Changed" is a node that is new, whose [`hylla_model::content_fingerprint`]
//! drifted (it folds in the file hashes, so any edit to a file drifts every
//! node located in it), or whose own dependencies are not the ones it had: a
//! summary built from a callee that is gone describes a call that is not
//! there. "Depends on" is [`Edge::is_dependency_ordering`] plus containment: a
//! container's summary accumulates from its children, which is what carries
//! staleness up to the artifact node.
//!
//! The same set is what the unchanged-row keep must restate: a dependant owes
//! a new generation, and with it a new row id, whether or not it held a
//! summary (DL-217).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::num::NonZeroU32;

use hylla_llm::EmbedOutcome;
use hylla_llm::fallback::{FallbackAction, FallbackEvent, FallbackField};
use hylla_model::{Edge, EdgeFamily, EnrichmentStatus, HashHex, Node, NodeId, Snapshot};
use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite};

use crate::embedding::{ContentEmbeddingRuntime, ContentFallback, EmbeddingLowerError};

/// What the carry-over decided, for the ingest report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CarryOverReport {
    /// Candidate nodes that kept the previous summary.
    pub summaries_carried: usize,
    /// Candidate nodes the previous ingest had summarised that now owe a new
    /// one.
    pub summaries_invalidated: usize,
}

/// Copies each previous summary onto its candidate node, except where the node
/// or anything it depends on changed.
///
/// `previous` is the node set at the base snapshot and `previous_edges` its
/// edges there; `nodes` are the candidate's nodes, which ingest builds with
/// no enrichment, and `edges` the candidate's.
pub fn carry_summaries(
    previous: &HashMap<NodeId, Node>,
    previous_edges: &[Edge],
    nodes: &mut [Node],
    edges: &[Edge],
) -> CarryOverReport {
    let stale = restated(previous, previous_edges, nodes, edges);
    carry(previous, nodes, &stale)
}

/// Whether `edge` makes its `from` node's summary accumulate its `to` node's.
fn accumulates(edge: &Edge) -> bool {
    edge.edge_family == EdgeFamily::Contains || edge.is_dependency_ordering()
}

/// One dependency of a node: what it depends on, and how.
type Dependency<'a> = (&'a str, &'a str, &'a str);

/// Each node's accumulating dependencies among `edges`.
fn dependencies<'a>(
    edges: impl Iterator<Item = &'a Edge>,
) -> HashMap<&'a NodeId, BTreeSet<Dependency<'a>>> {
    let mut out: HashMap<&NodeId, BTreeSet<Dependency<'_>>> = HashMap::new();
    for edge in edges.filter(|edge| accumulates(edge)) {
        out.entry(&edge.from).or_default().insert((
            edge.to.as_str(),
            edge.edge_family.as_str(),
            edge.relation_kind.as_deref().unwrap_or(""),
        ));
    }
    out
}

/// Every candidate node that owes a new generation: new, changed, depending on
/// other nodes than before, or depending — transitively — on one that is.
#[must_use]
pub fn restated(
    previous: &HashMap<NodeId, Node>,
    previous_edges: &[Edge],
    nodes: &[Node],
    edges: &[Edge],
) -> HashSet<NodeId> {
    let index: HashMap<&NodeId, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (&n.core.id, i))
        .collect();

    // The base graph as read at the base, whatever closed after it: a retry of
    // an applied candidate reads the same rows its first attempt did.
    let before = dependencies(previous_edges.iter());
    let after = dependencies(edges.iter());

    let mut stale: Vec<bool> = nodes
        .iter()
        .map(|n| match previous.get(&n.core.id) {
            None => true,
            Some(prev) => {
                prev.core.content_fingerprint() != n.core.content_fingerprint()
                    || before.get(&n.core.id) != after.get(&n.core.id)
            }
        })
        .collect();

    // dependants[i] = the candidate nodes whose summary accumulates node i.
    let mut dependants: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for edge in edges.iter().filter(|edge| accumulates(edge)) {
        if let (Some(&from), Some(&to)) = (index.get(&edge.from), index.get(&edge.to)) {
            dependants[to].push(from);
        }
    }

    // A cycle (mutual recursion, an SCC of calls) settles because a node is
    // pushed only on the transition to stale.
    let mut frontier: Vec<usize> = stale
        .iter()
        .enumerate()
        .filter_map(|(i, &s)| s.then_some(i))
        .collect();
    while let Some(i) = frontier.pop() {
        for &dependant in &dependants[i] {
            if !stale[dependant] {
                stale[dependant] = true;
                frontier.push(dependant);
            }
        }
    }
    nodes
        .iter()
        .zip(stale)
        .filter(|(_, stale)| *stale)
        .map(|(node, _)| node.core.id.clone())
        .collect()
}

/// Copies each previous summary onto its candidate node, except onto the
/// `restated` ones.
pub(crate) fn carry(
    previous: &HashMap<NodeId, Node>,
    nodes: &mut [Node],
    restated: &HashSet<NodeId>,
) -> CarryOverReport {
    let mut report = CarryOverReport::default();
    for node in nodes.iter_mut() {
        let Some(enrichment) = previous
            .get(&node.core.id)
            .and_then(|prev| prev.enrichment.as_ref())
        else {
            continue;
        };
        if restated.contains(&node.core.id) {
            report.summaries_invalidated += 1;
        } else {
            node.enrichment = Some(enrichment.clone());
            report.summaries_carried += 1;
        }
    }
    report
}

/// One carried summary that owes a vector on its node's new generation.
///
/// The old vector closed with the old generation, and a summary is always
/// embedded (DL-320 item 3), so a carried text without one is unfindable by
/// what it means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedSummary {
    node_id: NodeId,
    version_start: Snapshot,
    content_fingerprint: HashHex,
    summary: String,
}

impl CarriedSummary {
    /// The text to embed, byte-identical to what enrichment embedded.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.summary
    }
}

/// Every candidate node holding an accepted, non-empty summary — after
/// [`carry_summaries`], exactly the carried ones, since ingest builds nodes
/// bare. Mirrors the storage gate so no write it refuses is ever planned.
#[must_use]
pub fn carried_summaries(nodes: &[Node]) -> Vec<CarriedSummary> {
    nodes
        .iter()
        .filter_map(|node| {
            let enrichment = node.enrichment.as_ref()?;
            (enrichment.status == EnrichmentStatus::Enriched && !enrichment.summary.is_empty())
                .then(|| CarriedSummary {
                    node_id: node.core.id.clone(),
                    version_start: node.version.version_start,
                    content_fingerprint: node.core.content_fingerprint(),
                    summary: enrichment.summary.clone(),
                })
        })
        .collect()
}

/// The event names the DECLARED policy, so a reader sees what the user chose;
/// the outcome is the refusal, because no content policy applies to a summary.
fn over_cap_event(
    node_id: &NodeId,
    tokens: Option<usize>,
    cap: usize,
    fallback: ContentFallback,
    model: &str,
    run_id: &str,
) -> FallbackEvent {
    FallbackEvent {
        node: node_id.to_string(),
        field: FallbackField::Summary,
        model: model.to_owned(),
        tokens: tokens.map(|count| u64::try_from(count).expect("usize fits u64")),
        cap,
        policy: fallback.policy_token().to_owned(),
        outcome: FallbackAction::Reject,
        run_id: run_id.to_owned(),
    }
}

/// Over-cap carried summaries found by the local counter before any provider
/// call, so a refusal spends no tokens on the content batch it would discard.
///
/// # Errors
/// [`EmbeddingLowerError::CarriedSummaryOverCap`], one event per offender.
pub fn refuse_carried_over_cap_preflight(
    runtime: &ContentEmbeddingRuntime,
    carried: &[CarriedSummary],
    run_id: &str,
) -> Result<(), EmbeddingLowerError> {
    let cap = runtime.guard().effective_cap();
    let events: Vec<FallbackEvent> = carried
        .iter()
        .filter_map(|target| {
            let tokens = runtime.token_counter().count(target.text());
            (tokens > cap).then(|| {
                over_cap_event(
                    &target.node_id,
                    Some(tokens),
                    cap,
                    runtime.fallback(),
                    runtime.model(),
                    run_id,
                )
            })
        })
        .collect();
    if events.is_empty() {
        Ok(())
    } else {
        Err(EmbeddingLowerError::CarriedSummaryOverCap { events })
    }
}

/// Lowers provider outcomes for [`carried_summaries`] into summary-facet
/// writes, all or nothing.
///
/// # Errors
/// A count or width mismatch, and any over-cap summary: a summary that fitted
/// when accepted but no longer fits the declared model is a capacity failure
/// to surface, never a vector to drop.
pub fn lower_carried_summaries(
    targets: Vec<CarriedSummary>,
    outcomes: Vec<EmbedOutcome>,
    dimension: NonZeroU32,
    fallback: ContentFallback,
    model: &str,
    run_id: &str,
) -> Result<Vec<EmbeddingWrite>, EmbeddingLowerError> {
    if outcomes.len() != targets.len() {
        return Err(EmbeddingLowerError::OutcomeCountMismatch {
            expected: targets.len(),
            actual: outcomes.len(),
        });
    }
    let width = usize::try_from(dimension.get()).expect("configured u32 dimension fits usize");
    let mut writes = Vec::with_capacity(targets.len());
    let mut events = Vec::new();
    for (target, outcome) in targets.into_iter().zip(outcomes) {
        match outcome {
            EmbedOutcome::Embedded(vector) if vector.len() != width => {
                return Err(EmbeddingLowerError::VectorDimensionMismatch {
                    node_id: target.node_id,
                    expected: dimension,
                    actual: vector.len(),
                });
            }
            EmbedOutcome::Embedded(vector) => writes.push(EmbeddingWrite {
                node_id: target.node_id,
                facet: EmbeddingFacet::Summary,
                expected_version_start: target.version_start,
                expected_content_fingerprint: target.content_fingerprint,
                outcome: EmbeddingOutcome::Embedded(vector),
            }),
            EmbedOutcome::TooLong { tokens, cap } => events.push(over_cap_event(
                &target.node_id,
                tokens,
                cap,
                fallback,
                model,
                run_id,
            )),
        }
    }
    if !events.is_empty() {
        return Err(EmbeddingLowerError::CarriedSummaryOverCap { events });
    }
    Ok(writes)
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, Enrichment, NodeCore, NodeIdBuilder, Scope, SnapshotWindow,
    };

    use super::*;

    const PIN: i64 = 1;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("carryover/fixture", "main").expect("artifact ref")
    }

    fn window() -> SnapshotWindow {
        SnapshotWindow::open(Snapshot::committed(PIN).expect("committed pin"))
    }

    fn id(path: &str) -> NodeId {
        NodeIdBuilder::new(&artifact()).segment(path).build()
    }

    fn node(path: &str, content: &str) -> Node {
        Node {
            core: NodeCore {
                id: id(path),
                scope: Scope::Artifact(artifact()),
                kind: "code.Function".into(),
                name: path.into(),
                locator: None,
                content: Some(content.to_owned()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: window(),
            axes: hylla_test_support::fixtures::fixture_axes(),
            enrichment: None,
        }
    }

    fn summarized(path: &str, content: &str) -> Node {
        let mut n = node(path, content);
        n.enrichment = Some(Enrichment {
            algo_provenance: "test".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 0,
            status: EnrichmentStatus::Enriched,
            summary: format!("summary of {path}"),
        });
        n
    }

    fn edge(from: &str, to: &str, family: EdgeFamily, verb: Option<&str>) -> Edge {
        Edge {
            from: id(from),
            to: id(to),
            edge_family: family,
            relation_kind: verb.map(Into::into),
            scope: Scope::Artifact(artifact()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: window(),
            axes: hylla_test_support::fixtures::fixture_axes(),
            span: None,
        }
    }

    fn previous_of(nodes: Vec<Node>) -> HashMap<NodeId, Node> {
        nodes.into_iter().map(|n| (n.core.id.clone(), n)).collect()
    }

    fn summary_of(nodes: &[Node], path: &str) -> Option<String> {
        nodes
            .iter()
            .find(|n| n.core.id == id(path))
            .expect("node in candidate")
            .enrichment
            .as_ref()
            .map(|e| e.summary.clone())
    }

    /// `caller` calls `callee`; `unrelated` calls nothing. Only `callee`'s
    /// bytes change.
    fn world() -> (HashMap<NodeId, Node>, Vec<Node>, Vec<Edge>) {
        let previous = previous_of(vec![
            summarized("artifact", ""),
            summarized("callee", "old"),
            summarized("caller", "caller body"),
            summarized("unrelated", "unrelated body"),
        ]);
        let candidate = vec![
            node("artifact", ""),
            node("callee", "new"),
            node("caller", "caller body"),
            node("unrelated", "unrelated body"),
        ];
        let edges = vec![
            edge("artifact", "callee", EdgeFamily::Contains, None),
            edge("artifact", "caller", EdgeFamily::Contains, None),
            edge("artifact", "unrelated", EdgeFamily::Contains, None),
            edge("caller", "callee", EdgeFamily::DependsOn, Some("calls")),
        ];
        (previous, candidate, edges)
    }

    #[test]
    fn a_node_whose_own_bytes_changed_loses_its_summary() {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        assert_eq!(summary_of(&candidate, "callee"), None);
    }

    #[test]
    fn a_node_whose_dependency_changed_loses_its_summary() {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        assert_eq!(
            summary_of(&candidate, "caller"),
            None,
            "`caller` calls the changed `callee`, so its summary no longer holds"
        );
    }

    #[test]
    fn staleness_reaches_the_artifact_through_containment() {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        assert_eq!(summary_of(&candidate, "artifact"), None);
    }

    #[test]
    fn an_unrelated_node_keeps_its_summary() {
        let (previous, mut candidate, edges) = world();
        let report = carry_summaries(&previous, &edges, &mut candidate, &edges);
        assert_eq!(
            summary_of(&candidate, "unrelated"),
            Some("summary of unrelated".to_owned())
        );
        assert_eq!(
            report,
            CarryOverReport {
                summaries_carried: 1,
                summaries_invalidated: 3,
            }
        );
    }

    /// `cites` shares the family but carries no ordering, so a change on the
    /// cited node must not invalidate the citer.
    #[test]
    fn a_non_ordering_verb_does_not_propagate_staleness() {
        let previous = previous_of(vec![
            summarized("cited", "old"),
            summarized("citer", "citer body"),
        ]);
        let mut candidate = vec![node("cited", "new"), node("citer", "citer body")];
        let edges = vec![edge("citer", "cited", EdgeFamily::DependsOn, Some("cites"))];
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        assert_eq!(
            summary_of(&candidate, "citer"),
            Some("summary of citer".to_owned())
        );
    }

    /// A changed trait re-summarises its implementor, and a changed exposed
    /// name the barrel re-exporting it, though neither dependant's bytes moved
    /// (DL-398 item 3, DL-348 item 3).
    #[test]
    fn a_changed_trait_or_re_exported_name_re_summarises_its_dependant() {
        for verb in ["implements", "re-exports"] {
            let previous = previous_of(vec![
                summarized("used", "old"),
                summarized("user", "user body"),
            ]);
            let mut candidate = vec![node("used", "new"), node("user", "user body")];
            let edges = vec![edge("user", "used", EdgeFamily::DependsOn, Some(verb))];
            carry_summaries(&previous, &edges, &mut candidate, &edges);
            assert_eq!(summary_of(&candidate, "user"), None, "{verb}");
        }
    }

    /// A node whose bytes did not move but whose dependencies did — a call the
    /// server no longer reports — owes a new summary, and so does everything
    /// above it; a node beside it does not.
    #[test]
    fn a_node_whose_dependencies_changed_loses_its_summary() {
        let (previous, mut candidate, edges) = world();
        let mut candidate_edges = edges.clone();
        candidate_edges.retain(|e| e.relation_kind.as_deref() != Some("calls"));
        let mut previous = previous;
        // The callee's bytes as the candidate holds them: only the call moved.
        previous.insert(id("callee"), summarized("callee", "new"));
        let report = carry_summaries(&previous, &edges, &mut candidate, &candidate_edges);
        assert_eq!(summary_of(&candidate, "caller"), None, "its call is gone");
        assert_eq!(summary_of(&candidate, "artifact"), None, "above it");
        assert_eq!(
            summary_of(&candidate, "callee"),
            Some("summary of callee".to_owned()),
            "nothing it depends on changed"
        );
        assert_eq!(report.summaries_invalidated, 2, "{report:?}");
    }

    /// Mutual recursion is a cycle in the dependency graph: it must settle,
    /// and both members must go stale when one of them changes.
    #[test]
    fn a_dependency_cycle_settles_and_both_members_go_stale() {
        let previous = previous_of(vec![summarized("ping", "old"), summarized("pong", "pong")]);
        let mut candidate = vec![node("ping", "new"), node("pong", "pong")];
        let edges = vec![
            edge("ping", "pong", EdgeFamily::DependsOn, Some("calls")),
            edge("pong", "ping", EdgeFamily::DependsOn, Some("calls")),
        ];
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        assert_eq!(summary_of(&candidate, "ping"), None);
        assert_eq!(summary_of(&candidate, "pong"), None);
    }

    const DIM: NonZeroU32 = NonZeroU32::new(2).expect("non-zero");

    fn carried_world() -> Vec<CarriedSummary> {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        carried_summaries(&candidate)
    }

    #[test]
    fn only_carried_summaries_owe_a_vector_anchored_at_the_new_generation() {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &edges, &mut candidate, &edges);
        let unrelated = candidate
            .iter()
            .find(|n| n.core.id == id("unrelated"))
            .expect("node in candidate");
        assert_eq!(
            carried_summaries(&candidate),
            vec![CarriedSummary {
                node_id: id("unrelated"),
                version_start: unrelated.version.version_start,
                content_fingerprint: unrelated.core.content_fingerprint(),
                summary: "summary of unrelated".to_owned(),
            }]
        );
    }

    #[test]
    fn an_ineligible_mark_is_not_a_summary_to_embed() {
        let mut marked = summarized("marked", "body");
        marked.enrichment.as_mut().expect("summarized").status =
            EnrichmentStatus::EnrichmentIneligible;
        assert!(carried_summaries(&[marked]).is_empty());
    }

    /// Storage refuses a summary vector over an empty summary, so planning one
    /// would fail the whole ingest on a write nobody can make.
    #[test]
    fn an_empty_accepted_summary_is_not_a_summary_to_embed() {
        let mut blank = summarized("blank", "body");
        blank.enrichment.as_mut().expect("summarized").summary = String::new();
        assert!(carried_summaries(&[blank]).is_empty());
    }

    #[test]
    fn an_embedded_carried_summary_lowers_to_a_summary_facet_write() {
        let writes = lower_carried_summaries(
            carried_world(),
            vec![EmbedOutcome::Embedded(vec![0.5, 0.5])],
            DIM,
            ContentFallback::Reject,
            "model",
            "run",
        )
        .expect("lowers");
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].node_id, id("unrelated"));
        assert_eq!(writes[0].facet, EmbeddingFacet::Summary);
        assert_eq!(
            writes[0].outcome,
            EmbeddingOutcome::Embedded(vec![0.5, 0.5])
        );
    }

    #[test]
    fn an_over_cap_carried_summary_refuses_the_batch_naming_the_declared_policy() {
        for (declared, token) in [
            (ContentFallback::Reject, "reject"),
            (ContentFallback::Split, "split"),
        ] {
            let error = lower_carried_summaries(
                carried_world(),
                vec![EmbedOutcome::TooLong {
                    tokens: Some(9),
                    cap: 4,
                }],
                DIM,
                declared,
                "model",
                "run",
            )
            .expect_err("an over-cap summary is never dropped");
            let EmbeddingLowerError::CarriedSummaryOverCap { events } = error else {
                panic!("expected a carried-summary capacity refusal: {error:?}");
            };
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].field, FallbackField::Summary);
            assert_eq!(events[0].node, id("unrelated").to_string());
            assert_eq!(events[0].policy, token, "the event names what was declared");
            assert_eq!(events[0].outcome, FallbackAction::Reject);
        }
    }

    fn one_long_summary() -> Vec<CarriedSummary> {
        let mut long = summarized("long", "body");
        long.enrichment.as_mut().expect("summarized").summary = "word ".repeat(64);
        carried_summaries(&[summarized("short", "body"), long])
    }

    #[test]
    fn the_preflight_refuses_an_over_cap_carried_summary_under_the_declared_policy() {
        let runtime =
            crate::testing::capped_text_embedding_runtime(16, hylla_llm::FallbackPolicy::Split);
        let error = refuse_carried_over_cap_preflight(&runtime, &one_long_summary(), "run")
            .expect_err("a summary over the cap is refused before any provider call");
        let EmbeddingLowerError::CarriedSummaryOverCap { events } = error else {
            panic!("expected a carried-summary capacity refusal: {error:?}");
        };
        assert_eq!(events.len(), 1, "only the long summary: {events:?}");
        assert_eq!(events[0].node, id("long").to_string());
        assert_eq!(events[0].policy, "split");
        assert_eq!(events[0].cap, 16);
        assert!(events[0].tokens.is_some_and(|t| t > 16), "{events:?}");
    }

    #[test]
    fn the_preflight_passes_summaries_within_the_cap() {
        let runtime =
            crate::testing::capped_text_embedding_runtime(16, hylla_llm::FallbackPolicy::Reject);
        refuse_carried_over_cap_preflight(
            &runtime,
            &carried_summaries(&[summarized("short", "body")]),
            "run",
        )
        .expect("a summary within the cap passes");
    }

    #[test]
    fn a_wrong_width_or_count_refuses_the_batch() {
        let width = lower_carried_summaries(
            carried_world(),
            vec![EmbedOutcome::Embedded(vec![0.5])],
            DIM,
            ContentFallback::Reject,
            "model",
            "run",
        );
        assert!(
            matches!(
                width,
                Err(EmbeddingLowerError::VectorDimensionMismatch { actual: 1, .. })
            ),
            "{width:?}"
        );
        let count = lower_carried_summaries(
            carried_world(),
            Vec::new(),
            DIM,
            ContentFallback::Reject,
            "model",
            "run",
        );
        assert!(
            matches!(
                count,
                Err(EmbeddingLowerError::OutcomeCountMismatch {
                    expected: 1,
                    actual: 0
                })
            ),
            "{count:?}"
        );
    }

    /// A first ingest has no base: nothing to carry, and no panic.
    #[test]
    fn an_empty_previous_carries_nothing() {
        let (_, mut candidate, edges) = world();
        let report = carry_summaries(&HashMap::new(), &[], &mut candidate, &edges);
        assert_eq!(report, CarryOverReport::default());
        assert!(candidate.iter().all(|n| n.enrichment.is_none()));
    }
}
