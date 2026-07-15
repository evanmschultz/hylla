//! Retraction APPLY pipeline (Wt2c2a) — the WRITE side that turns parsed
//! [`RetractionEvent`]s into durable graph state, the counterpart to this
//! module's read side (`mod.rs` clients + parsers).
//!
//! For every event whose normalized DOI resolves to a bound paper node
//! (`doi_bindings`, seeded at `--doi` doc ingest by Wt2c2b), one sync run:
//! - mints an `external.RetractionNotice` node + a `depends_on` verb edge
//!   (`retracts|corrects|concern|reinstates`, [`RetractionKind::verb`]) FROM the
//!   notice TO the paper node — the graph-visible provenance link;
//! - sets the paper node's `veracity` ([`veracity_for`]) via the sole atomic
//!   [`Storage::apply`] primitive, so the write is VERSIONED (window-closed —
//!   a pre-retraction `as_of` read still sees the old value, SPEC §14.4);
//! - records the raw evidence via [`Storage::record_external_facts`] (the
//!   append-only, DOI-keyed poisoning-defense trail, NOT a graph write).
//!
//! # Scope batching (ChangeSet single-scope invariant)
//! [`ChangeSet`] carries ONE `scope` and `apply` rejects any node/edge whose
//! scope differs (`apply.rs:287`), so matched writes are grouped by paper scope
//! and each scope lands in its OWN atomic `apply` — "one ChangeSet per sync run"
//! (orch ruling) collapses to exactly that in the common single-artifact case,
//! and stays atomic PER scope when a run spans artifacts (the invariant makes a
//! cross-scope single batch unrepresentable, never silently coerced).
//!
//! # Idempotency
//! Notice-node id + edge identity are DETERMINISTIC in `(artifact, doi)`, so a
//! re-run upserts the same identity-triple rows (window-close + re-open, never a
//! duplicate at HEAD) — SPEC identity-triple upsert semantics. External-fact
//! rows are append-only BY DESIGN (evidence history), not duplicates.
//!
//! # Unmatched DOIs
//! An event whose DOI has no binding is COUNTED + REPORTED
//! ([`RetractionApplyReport::unmatched`]) with ZERO writes — never silently
//! dropped (SPEC §1.1.22 NO SILENT CAPS).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use hylla_model::{
    ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage::{ExternalFact, Storage, StorageError};
use smol_str::SmolStr;
use thiserror::Error;

use super::{RetractionError, RetractionEvent, RetractionSource, normalize_doi};

/// `<algo-name>@<semver>` provenance stamped on every retraction edge — the
/// authority-sourced weight write, distinct from a tree-sitter/LLM edge.
const RETRACTION_ALGO: &str = "retraction-ingest@0.1.0";

/// The `veracity` a retraction lifecycle state asserts on the paper node
/// (SPEC §14.4 SPEC.md:2489-2491 + orch ruling 2026-07-14).
///
/// - [`RetractionKind::Retracted`] → `Some(0.0)` — withdrawn from the record.
/// - [`RetractionKind::Concern`] → `Some(0.5)` — flagged, not withdrawn.
/// - [`RetractionKind::Corrected`] → `Some(0.5)` — SPEC unlists a distinct
///   correction value; `mod.rs` documents "Correction≈concern-tier", so it maps
///   to the concern midpoint (never a fabricated third constant).
/// - [`RetractionKind::Reinstated`] → `None` — a reversal RESTORES the node to
///   "no external fact asserted" (the only truthful legacy value, DL-33 OQ1),
///   NOT a fabricated `1.0` measurement.
///
/// `f32` in `[0.0, 1.0]` — validated fail-loud by [`NodeCore::validate`] inside
/// `apply`, so a future out-of-band value cannot land silently.
#[must_use]
pub fn veracity_for(kind: super::RetractionKind) -> Option<f32> {
    use super::RetractionKind::{Concern, Corrected, Reinstated, Retracted};
    match kind {
        Retracted => Some(0.0),
        Concern | Corrected => Some(0.5),
        Reinstated => None,
    }
}

/// What one [`apply_retractions`] sync run did — every count is REAL (observed
/// while writing), never a placeholder, so a caller can positively confirm the
/// run's effect and surface unmatched DOIs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RetractionApplyReport {
    /// Events that resolved to at least one bound paper node (a write happened).
    pub events_matched: u64,
    /// `external.RetractionNotice` nodes minted (one per binding match).
    pub notices_minted: u64,
    /// Verb edges minted FROM notice TO paper (one per binding match).
    pub edges_minted: u64,
    /// Paper nodes whose `veracity` was (re)written (one per binding match).
    pub veracity_writes: u64,
    /// Previously-open version windows closed by the veracity writes — the
    /// real-time-travel proof (a re-write closes the prior row, never
    /// overwrites in place).
    pub windows_closed: u64,
    /// External-fact evidence rows appended (one per matched event).
    pub facts_recorded: u64,
    /// Distinct scopes that took an atomic `apply` (see module scope-batching).
    pub scopes_applied: u64,
    /// Normalized DOIs of events with NO binding — reported, never dropped.
    pub unmatched: Vec<String>,
    /// Per-DOI DISAGREEMENTS this run resolved (SPEC §1.1.22 NO SILENT CAPS,
    /// orch ruling 2026-07-14): every matched DOI whose events carried MORE
    /// THAN ONE distinct [`super::RetractionKind`]. The winner was chosen
    /// deterministically ([`select_winner`]) and EVERY event still recorded as
    /// evidence, but the disagreement is surfaced here — count = `.len()`, never
    /// a silent last-write-wins. Deterministic order (ascending by DOI); a
    /// single-kind DOI is NOT a conflict and never appears.
    pub conflicts: Vec<RetractionConflict>,
}

/// One same-DOI retraction DISAGREEMENT resolved in a sync run: >1 distinct
/// lifecycle [`super::RetractionKind`] asserted for the same paper across the
/// three sources (orch ruling 2026-07-14). Recorded so a caller can audit WHY a
/// paper's veracity took a particular value when sources disagreed — the losing
/// assertions are still in `external_facts`, this is the resolved summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetractionConflict {
    /// The normalized DOI the sources disagreed on.
    pub doi: String,
    /// Every DISTINCT kind asserted for this DOI as opaque `fact_kind` tokens
    /// ([`super::RetractionKind::fact_token`]), ascending + deduped — the full
    /// disagreement set (always `len >= 2`), deterministic regardless of input
    /// order.
    pub kinds: Vec<&'static str>,
    /// The winning kind's `fact_token` — the assertion that set the paper's
    /// veracity ([`select_winner`]: latest date, then source priority RW >
    /// Crossref > OpenAlex).
    pub winner: &'static str,
    /// The winning event's source token ([`super::RetractionSource::token`]) —
    /// the authority whose assertion prevailed.
    pub winner_source: &'static str,
}

/// Errors from [`apply_retractions`]. Typed variants (branched, never
/// string-matched): a storage/backend failure, a malformed DOI, or a binding
/// pointing at a corpus scope no paper root can legitimately occupy.
#[derive(Debug, Error)]
pub enum RetractionApplyError {
    /// A storage read/write failed (binding lookup, `get_node`, `apply`, fact
    /// record) — propagated fail-loud, including a binding whose `node_id` has
    /// no row ([`StorageError::NodeNotFound`], a corrupt binding).
    #[error("retraction apply storage: {0}")]
    Storage(#[from] StorageError),
    /// A retraction event carried a DOI that normalizes to empty — a producer
    /// bug surfaced loud rather than joined against an empty key.
    #[error("retraction apply DOI: {0}")]
    Doi(#[from] RetractionError),
    /// A `doi_bindings` row pointed at [`Scope::Corpus`]; paper roots are
    /// artifact-scoped (`--doi` binds a `doc.Doc` root), so a corpus binding is
    /// a corrupt registry entry, not a silently-skippable one.
    #[error("retraction binding for DOI {doi:?} is corpus-scoped; paper roots are artifact-scoped")]
    CorpusScopedBinding {
        /// The offending DOI.
        doi: String,
    },
}

/// Applies `events` against the DOI bindings in `storage`, writing veracity +
/// provenance at `snapshot` (which MUST be strictly forward of every touched
/// paper node's current window — enforced fail-loud by `apply`'s window-close).
///
/// `retrieved_at` = the caller's observation instant (epoch millis) stamped on
/// every [`ExternalFact`]; storage mints no hidden clock, so provenance time is
/// always the fetcher's (SPEC §14.4 evidence axis).
///
/// # Same-DOI conflict resolution (orch ruling 2026-07-14)
/// Events are GROUPED by normalized DOI FIRST, so multiple assertions for one
/// paper (across sources, or a source's own reciprocal arrays) never race to a
/// silent order-dependent last-write-wins. Per DOI: EVERY event is recorded in
/// `external_facts` (provenance complete), but exactly ONE veracity/notice/edge
/// write lands, driven by the deterministic WINNER ([`select_winner`]: latest
/// event date, ties broken by source priority RW > Crossref > OpenAlex, then a
/// final kind-order tiebreak — a total order, so a shuffled input yields the
/// SAME outcome). A DOI whose events carry >1 distinct kind is counted + listed
/// in [`RetractionApplyReport::conflicts`], never silently collapsed.
///
/// Writes are grouped by paper scope and each scope lands in ONE atomic
/// `apply` (module scope-batching); external facts append once per matched
/// event. Unmatched DOIs are collected into the report, never written.
///
/// # Errors
/// [`RetractionApplyError`] — a storage failure, a malformed DOI, or a
/// corpus-scoped binding. On error the run stops; already-applied scopes stay
/// (each scope's `apply` is independently atomic — a later scope's failure
/// never tears an earlier scope's committed batch, matching the per-scope
/// atomicity the single-scope `ChangeSet` invariant forces).
pub async fn apply_retractions<S>(
    storage: &S,
    events: &[RetractionEvent],
    snapshot: Snapshot,
    retrieved_at: i64,
) -> Result<RetractionApplyReport, RetractionApplyError>
where
    S: Storage + ?Sized,
{
    let mut report = RetractionApplyReport::default();
    // Per-scope accumulators: the single-scope ChangeSet invariant forces one
    // batch per distinct paper scope (never a cross-scope batch).
    let mut batches: HashMap<Scope, (Vec<Node>, Vec<Edge>)> = HashMap::new();
    let mut facts: Vec<ExternalFact> = Vec::new();

    // Group events by normalized DOI FIRST so a same-DOI multi-event
    // disagreement is resolved by one deterministic winner — never a silent
    // order-dependent last-write-wins. BTreeMap ⇒ ascending DOI iteration, so
    // `unmatched`/`conflicts`/scope batching are all input-order-independent.
    let mut groups: BTreeMap<String, Vec<&RetractionEvent>> = BTreeMap::new();
    for event in events {
        // Single-sourced normalization on the MATCHING side (mirrors the binding
        // side): re-normalize is idempotent + fails loud on an empty DOI.
        let doi = normalize_doi(&event.doi)?;
        groups.entry(doi).or_default().push(event);
    }

    for (doi, evs) in &groups {
        let bindings = storage.doi_bindings(doi).await?;
        if bindings.is_empty() {
            report.unmatched.push(doi.clone());
            continue;
        }

        // Provenance-complete: record EVERY event as evidence (winner AND
        // losers), so the full disagreement trail replays from external_facts.
        report.events_matched += evs.len() as u64;
        for event in evs {
            facts.push(ExternalFact {
                doi: doi.clone(),
                fact_kind: event.kind.fact_token().to_string(),
                source: event.source.token().to_string(),
                // RetractionEvent is not Serialize; build the opaque payload by
                // hand (storage never parses it — lossless capture is enough).
                payload_json: serde_json::json!({
                    "doi": doi,
                    "kind": event.kind.fact_token(),
                    "source": event.source.token(),
                    "date": event.date,
                })
                .to_string(),
                retrieved_at,
            });
        }

        // Deterministic winner drives the SINGLE veracity/notice/edge write.
        let winner = select_winner(evs);
        // Distinct kinds (ascending, deduped) → >1 is a reported conflict.
        let distinct: BTreeSet<super::RetractionKind> = evs.iter().map(|e| e.kind).collect();
        if distinct.len() > 1 {
            report.conflicts.push(RetractionConflict {
                doi: doi.clone(),
                kinds: distinct.iter().map(|k| k.fact_token()).collect(),
                winner: winner.kind.fact_token(),
                winner_source: winner.source.token(),
            });
        }

        for binding in bindings {
            let artifact = match &binding.scope {
                Scope::Artifact(a) => a.clone(),
                Scope::Corpus => {
                    return Err(RetractionApplyError::CorpusScopedBinding { doi: doi.clone() });
                }
            };
            // Read the paper node's HEAD row so its identity/locator/content/
            // enrichment survive; ONLY veracity + the window change.
            let paper = storage.get_node(&binding.scope, &binding.node_id).await?;
            let mut updated = paper.clone();
            updated.core.veracity = veracity_for(winner.kind);
            updated.version = SnapshotWindow::open(snapshot);

            // Deterministic notice id in (artifact, doi) → idempotent re-runs.
            let notice_id: NodeId = NodeIdBuilder::new(&artifact)
                .segment("_retraction")
                .segment(doi)
                .build();
            let notice = Node {
                core: NodeCore {
                    id: notice_id.clone(),
                    scope: binding.scope.clone(),
                    kind: SmolStr::from("external.RetractionNotice"),
                    name: SmolStr::from(format!("Retraction notice: {doi}")),
                    locator: None,
                    content: None,
                    veracity: None,
                },
                version: SnapshotWindow::open(snapshot),
                enrichment: None,
            };
            let edge = Edge {
                from: notice_id,
                to: binding.node_id.clone(),
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some(SmolStr::from(winner.kind.verb())),
                scope: binding.scope.clone(),
                algo_provenance: SmolStr::from(RETRACTION_ALGO),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                version: SnapshotWindow::open(snapshot),
            };

            let entry = batches.entry(binding.scope.clone()).or_default();
            entry.0.push(notice);
            entry.0.push(updated);
            entry.1.push(edge);
            report.notices_minted += 1;
            report.edges_minted += 1;
            report.veracity_writes += 1;
        }
    }

    // One atomic apply per distinct scope (invariant: ChangeSet is single-scope).
    for (scope, (nodes, edges)) in batches {
        let cs = ChangeSet {
            scope,
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        };
        let applied = storage.apply(cs).await?;
        report.windows_closed += applied.windows_closed;
        report.scopes_applied += 1;
    }

    if !facts.is_empty() {
        storage.record_external_facts(&facts).await?;
        report.facts_recorded = facts.len() as u64;
    }

    Ok(report)
}

/// Picks the WINNING event of a same-DOI group (orch ruling 2026-07-14) by a
/// TOTAL order, so a shuffled input always yields the same winner: (1) latest
/// event date ([`parse_event_date`]; an absent/unparseable date sorts BELOW any
/// real date via `Option`'s `None < Some`), then (2) source priority
/// ([`source_priority`]: RW > Crossref > OpenAlex), then (3) the kind's
/// declaration order as a final deterministic tiebreak for the pathological
/// same-date-same-source-different-kind case.
///
/// `evs` is never empty (a group exists only because ≥1 event created it), so
/// the `max_by` result is always `Some`.
fn select_winner<'a>(evs: &[&'a RetractionEvent]) -> &'a RetractionEvent {
    evs.iter()
        .copied()
        .max_by(|a, b| {
            parse_event_date(a)
                .cmp(&parse_event_date(b))
                .then_with(|| source_priority(a.source).cmp(&source_priority(b.source)))
                .then_with(|| a.kind.cmp(&b.kind))
        })
        .expect("a DOI group is created only by a non-empty event slice")
}

/// Source authority priority for winner tiebreaking (orch ruling): Retraction
/// Watch (broadest, PRIMARY) beats Crossref beats OpenAlex (SECONDARY backfill).
/// Higher = preferred. A distinct value per source, so the priority tiebreak is
/// a strict total order across the three sources (never an ambiguous tie).
fn source_priority(source: RetractionSource) -> u8 {
    match source {
        RetractionSource::RetractionWatch => 2,
        RetractionSource::Crossref => 1,
        RetractionSource::OpenAlex => 0,
    }
}

/// Parses an event's raw source date into a COMPARABLE `(year, month, day)`,
/// tolerant of the three sources' incompatible formats (the read side keeps
/// them raw — [`RetractionEvent::date`]): US `M/D/YYYY[ time]` (Retraction
/// Watch) and ISO `YYYY[-MM[-DD]]` (Crossref renders partial parts; OpenAlex is
/// full ISO). A missing month/day becomes `0` so a partial date orders before a
/// full one in the same year. `None` (absent date OR any parse failure) sorts
/// BELOW every real date in [`select_winner`] — an undatable assertion can never
/// be "latest". Parsing never errors the run: a date is provenance, not a
/// veracity key (mirrors the parsers' best-effort date capture).
fn parse_event_date(ev: &RetractionEvent) -> Option<(i32, u32, u32)> {
    let raw = ev.date.as_deref()?.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.contains('/') {
        // US Retraction-Watch `M/D/YYYY`, optional trailing ` H:MM` time.
        let head = raw.split_whitespace().next()?;
        let mut parts = head.split('/');
        let m: u32 = parts.next()?.parse().ok()?;
        let d: u32 = parts.next()?.parse().ok()?;
        let y: i32 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some((y, m, d))
    } else {
        // ISO `YYYY` / `YYYY-MM` / `YYYY-MM-DD`.
        let mut parts = raw.split('-');
        let y: i32 = parts.next()?.parse().ok()?;
        let m: u32 = match parts.next() {
            Some(p) => p.parse().ok()?,
            None => 0,
        };
        let d: u32 = match parts.next() {
            Some(p) => p.parse().ok()?,
            None => 0,
        };
        if parts.next().is_some() {
            return None;
        }
        Some((y, m, d))
    }
}

#[cfg(test)]
mod tests {
    use futures::TryStreamExt;
    use hylla_model::{
        ArtifactRef, Edge, EdgeQuery, Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope,
        Snapshot, SnapshotPredicate, SnapshotWindow,
    };
    use hylla_storage::Storage;
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;
    use smol_str::SmolStr;

    use super::super::{RetractionEvent, RetractionKind, RetractionSource};
    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/paper", "main").unwrap()
    }

    fn paper_id() -> NodeId {
        NodeIdBuilder::new(&artifact()).segment("paper.pdf").build()
    }

    /// Seeds a `doc.Doc` paper root at `committed(1)` with no veracity, binds
    /// `doi` to it, and returns the store.
    async fn seed(doi: &str) -> LibsqlStorage {
        let store = LibsqlStorage::open_in_memory().await.expect("open");
        store.ensure_schema().await.expect("ensure_schema");
        let scope = Scope::Artifact(artifact());
        let node = Node {
            core: NodeCore {
                id: paper_id(),
                scope: scope.clone(),
                kind: SmolStr::from("doc.Doc"),
                name: SmolStr::from("A Paper"),
                locator: None,
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
        };
        let cs = ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![node],
            edges: Vec::new(),
        };
        Storage::apply(&store, cs).await.expect("seed apply");
        Storage::record_doi_binding(&store, doi, &scope, &paper_id())
            .await
            .expect("bind");
        store
    }

    fn event(doi: &str, kind: RetractionKind) -> RetractionEvent {
        RetractionEvent {
            doi: doi.to_string(),
            kind,
            source: RetractionSource::RetractionWatch,
            date: Some("2024-01-02".to_string()),
        }
    }

    fn ev_full(
        doi: &str,
        kind: RetractionKind,
        source: RetractionSource,
        date: Option<&str>,
    ) -> RetractionEvent {
        RetractionEvent {
            doi: doi.to_string(),
            kind,
            source,
            date: date.map(str::to_string),
        }
    }

    async fn edges_of(store: &LibsqlStorage) -> Vec<Edge> {
        Storage::edges(
            store,
            EdgeQuery {
                scope: Some(Scope::Artifact(artifact())),
                ..Default::default()
            },
        )
        .try_collect()
        .await
        .expect("edges")
    }

    async fn head_paper(store: &LibsqlStorage) -> Node {
        Storage::get_node(store, &Scope::Artifact(artifact()), &paper_id())
            .await
            .expect("head paper")
    }

    async fn nodes_at(store: &LibsqlStorage, pred: Option<SnapshotPredicate>) -> Vec<Node> {
        Storage::nodes(
            store,
            NodeQuery {
                scope: Some(Scope::Artifact(artifact())),
                snapshot: pred,
                ..Default::default()
            },
        )
        .try_collect()
        .await
        .expect("drain nodes")
    }

    #[test]
    fn veracity_and_verb_mapping_is_exact() {
        assert_eq!(veracity_for(RetractionKind::Retracted), Some(0.0));
        assert_eq!(veracity_for(RetractionKind::Concern), Some(0.5));
        assert_eq!(veracity_for(RetractionKind::Corrected), Some(0.5));
        assert_eq!(veracity_for(RetractionKind::Reinstated), None);
        assert_eq!(RetractionKind::Retracted.verb(), "retracts");
        assert_eq!(RetractionKind::Corrected.verb(), "corrects");
        assert_eq!(RetractionKind::Concern.verb(), "concern");
        assert_eq!(RetractionKind::Reinstated.verb(), "reinstates");
    }

    #[tokio::test]
    async fn retracted_event_writes_veracity_notice_edge_and_fact() {
        let store = seed("10.1/x").await;
        let report = apply_retractions(
            &store,
            &[event("https://doi.org/10.1/X", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1_700_000_000_000,
        )
        .await
        .expect("apply");

        assert_eq!(report.events_matched, 1);
        assert_eq!(report.notices_minted, 1);
        assert_eq!(report.edges_minted, 1);
        assert_eq!(report.veracity_writes, 1);
        assert_eq!(
            report.windows_closed, 1,
            "paper's committed(1) window closed"
        );
        assert_eq!(report.facts_recorded, 1);
        assert_eq!(report.scopes_applied, 1);
        assert!(report.unmatched.is_empty());

        // Paper HEAD veracity = 0.0.
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.0));

        // A retracts edge notice->paper exists.
        let edges: Vec<_> = Storage::edges(
            &store,
            EdgeQuery {
                scope: Some(Scope::Artifact(artifact())),
                ..Default::default()
            },
        )
        .try_collect()
        .await
        .expect("edges");
        let retracts = edges
            .iter()
            .find(|e| e.relation_kind.as_deref() == Some("retracts"))
            .expect("retracts edge");
        assert_eq!(retracts.to, paper_id());

        // Raw fact row landed.
        let facts = Storage::list_external_facts(&store, "10.1/x")
            .await
            .expect("facts");
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].fact_kind, "retracted");
        assert_eq!(facts[0].source, "retraction-watch");
    }

    #[tokio::test]
    async fn veracity_write_is_versioned_prior_snapshot_reads_none() {
        let store = seed("10.1/x").await;
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
        )
        .await
        .expect("apply");

        // as_of committed(1): the pre-retraction row, veracity still None.
        let before = nodes_at(
            &store,
            Some(SnapshotPredicate::at(Snapshot::committed(1).unwrap())),
        )
        .await;
        let paper_before = before
            .iter()
            .find(|n| n.core.id == paper_id())
            .expect("paper at snap 1");
        assert_eq!(paper_before.core.veracity, None, "time-travel intact");

        // HEAD: veracity 0.0.
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.0));
    }

    #[tokio::test]
    async fn concern_maps_to_half() {
        let store = seed("10.1/x").await;
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Concern)],
            Snapshot::committed(2).unwrap(),
            1,
        )
        .await
        .expect("apply");
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.5));
    }

    #[tokio::test]
    async fn unbound_doi_is_reported_with_zero_writes() {
        let store = seed("10.1/bound").await;
        let report = apply_retractions(
            &store,
            &[event("10.1/UNBOUND", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
        )
        .await
        .expect("apply");

        assert_eq!(report.events_matched, 0);
        assert_eq!(report.notices_minted, 0);
        assert_eq!(report.scopes_applied, 0);
        assert_eq!(report.facts_recorded, 0);
        assert_eq!(report.unmatched, vec!["10.1/unbound".to_string()]);

        // Zero graph writes: paper untouched (veracity None), no notice node.
        let head = nodes_at(&store, None).await;
        assert_eq!(head.len(), 1, "only the seeded paper, no notice");
        assert_eq!(head[0].core.veracity, None);
        // No fact recorded for the unbound DOI.
        let facts = Storage::list_external_facts(&store, "10.1/unbound")
            .await
            .expect("facts");
        assert!(facts.is_empty());
    }

    #[tokio::test]
    async fn reinstate_after_retract_restores_veracity_and_orders_windows() {
        let store = seed("10.1/x").await;
        // Sync run 1: retract at committed(2).
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
        )
        .await
        .expect("retract");
        // Sync run 2: reinstate at committed(3).
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Reinstated)],
            Snapshot::committed(3).unwrap(),
            2,
        )
        .await
        .expect("reinstate");

        // HEAD restored to None.
        assert_eq!(head_paper(&store).await.core.veracity, None);
        // as_of committed(2): still retracted (0.0) — ordering intact.
        let at2 = nodes_at(
            &store,
            Some(SnapshotPredicate::at(Snapshot::committed(2).unwrap())),
        )
        .await;
        let paper2 = at2
            .iter()
            .find(|n| n.core.id == paper_id())
            .expect("paper@2");
        assert_eq!(paper2.core.veracity, Some(0.0));
        // Both verb edges landed (distinct relation_kind identities).
        let edges: Vec<_> = Storage::edges(
            &store,
            EdgeQuery {
                scope: Some(Scope::Artifact(artifact())),
                ..Default::default()
            },
        )
        .try_collect()
        .await
        .expect("edges");
        assert!(
            edges
                .iter()
                .any(|e| e.relation_kind.as_deref() == Some("retracts"))
        );
        assert!(
            edges
                .iter()
                .any(|e| e.relation_kind.as_deref() == Some("reinstates"))
        );
    }

    #[tokio::test]
    async fn rerun_same_event_mints_no_duplicate_notice_or_edge() {
        let store = seed("10.1/x").await;
        let ev = [event("10.1/x", RetractionKind::Retracted)];
        // Run twice at the SAME snapshot — idempotent identity-triple upsert.
        apply_retractions(&store, &ev, Snapshot::committed(2).unwrap(), 1)
            .await
            .expect("run 1");
        apply_retractions(&store, &ev, Snapshot::committed(2).unwrap(), 2)
            .await
            .expect("run 2");

        // HEAD: exactly one paper + one notice node (no duplicate).
        let head = nodes_at(&store, None).await;
        assert_eq!(head.len(), 2, "one paper + one notice at HEAD");
        let notices = head
            .iter()
            .filter(|n| n.core.kind == "external.RetractionNotice")
            .count();
        assert_eq!(notices, 1);

        // HEAD: exactly one retracts edge.
        let edges: Vec<_> = Storage::edges(
            &store,
            EdgeQuery {
                scope: Some(Scope::Artifact(artifact())),
                ..Default::default()
            },
        )
        .try_collect()
        .await
        .expect("edges");
        let retracts = edges
            .iter()
            .filter(|e| e.relation_kind.as_deref() == Some("retracts"))
            .count();
        assert_eq!(retracts, 1);
    }

    #[test]
    fn parse_event_date_handles_all_source_formats() {
        let d = |s: Option<&str>| {
            parse_event_date(&ev_full(
                "d",
                RetractionKind::Retracted,
                RetractionSource::Crossref,
                s,
            ))
        };
        // ISO (Crossref/OpenAlex): full, partial, year-only.
        assert_eq!(d(Some("2020-06-15")), Some((2020, 6, 15)));
        assert_eq!(d(Some("2020-06")), Some((2020, 6, 0)));
        assert_eq!(d(Some("2020")), Some((2020, 0, 0)));
        // US Retraction-Watch, with + without trailing time.
        assert_eq!(d(Some("2/15/2021")), Some((2021, 2, 15)));
        assert_eq!(d(Some("1/5/2020 0:00")), Some((2020, 1, 5)));
        // Undatable = None (absent, empty, or unparseable) — never errors.
        assert_eq!(d(None), None);
        assert_eq!(d(Some("  ")), None);
        assert_eq!(d(Some("not-a-date")), None);
    }

    #[test]
    fn select_winner_is_total_order_and_order_independent() {
        // Dated beats undated regardless of position.
        let dated = ev_full(
            "d",
            RetractionKind::Retracted,
            RetractionSource::Crossref,
            Some("2020-01-01"),
        );
        let undated = ev_full(
            "d",
            RetractionKind::Concern,
            RetractionSource::OpenAlex,
            None,
        );
        assert_eq!(
            select_winner(&[&dated, &undated]).kind,
            RetractionKind::Retracted
        );
        assert_eq!(
            select_winner(&[&undated, &dated]).kind,
            RetractionKind::Retracted
        );

        // Latest date wins over source priority.
        let old_rw = ev_full(
            "d",
            RetractionKind::Concern,
            RetractionSource::RetractionWatch,
            Some("2019-01-01"),
        );
        let new_oa = ev_full(
            "d",
            RetractionKind::Retracted,
            RetractionSource::OpenAlex,
            Some("2022-01-01"),
        );
        assert_eq!(
            select_winner(&[&old_rw, &new_oa]).kind,
            RetractionKind::Retracted
        );
        assert_eq!(
            select_winner(&[&new_oa, &old_rw]).kind,
            RetractionKind::Retracted
        );

        // Same date → source priority RW > Crossref > OpenAlex.
        let rw = ev_full(
            "d",
            RetractionKind::Corrected,
            RetractionSource::RetractionWatch,
            Some("2020-01-01"),
        );
        let cr = ev_full(
            "d",
            RetractionKind::Retracted,
            RetractionSource::Crossref,
            Some("2020-01-01"),
        );
        assert_eq!(
            select_winner(&[&cr, &rw]).source,
            RetractionSource::RetractionWatch
        );
        assert_eq!(
            select_winner(&[&rw, &cr]).source,
            RetractionSource::RetractionWatch
        );
    }

    /// Three sources DISAGREE on one DOI: latest date wins (RW 2021 Retracted),
    /// every event is recorded as evidence, ONE veracity/edge lands, and the
    /// disagreement is reported — never a silent last-write-wins.
    #[tokio::test]
    async fn same_doi_conflict_resolved_by_winner_and_reported() {
        let store = seed("10.1/x").await;
        let events = [
            ev_full(
                "10.1/x",
                RetractionKind::Concern,
                RetractionSource::OpenAlex,
                Some("2020-01-01"),
            ),
            ev_full(
                "10.1/x",
                RetractionKind::Retracted,
                RetractionSource::RetractionWatch,
                Some("2/15/2021"),
            ),
            ev_full(
                "10.1/x",
                RetractionKind::Corrected,
                RetractionSource::Crossref,
                Some("2020-06"),
            ),
        ];
        let report = apply_retractions(&store, &events, Snapshot::committed(2).unwrap(), 42)
            .await
            .expect("apply");

        // All three matched + recorded; ONE resolved graph write.
        assert_eq!(report.events_matched, 3);
        assert_eq!(report.facts_recorded, 3);
        assert_eq!(report.veracity_writes, 1);
        assert_eq!(report.notices_minted, 1);
        assert_eq!(report.edges_minted, 1);

        // Winner = Retracted (latest 2021) → veracity 0.0.
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.0));

        // Exactly one edge, the winner's `retracts` — no loser edges.
        let edges = edges_of(&store).await;
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].relation_kind.as_deref(), Some("retracts"));

        // Conflict reported: 3 distinct kinds (enum order), winner attributed.
        assert_eq!(report.conflicts.len(), 1);
        let c = &report.conflicts[0];
        assert_eq!(c.doi, "10.1/x");
        assert_eq!(c.kinds, vec!["retracted", "corrected", "concern"]);
        assert_eq!(c.winner, "retracted");
        assert_eq!(c.winner_source, "retraction-watch");

        // All three assertions durable as evidence (provenance complete).
        let facts = Storage::list_external_facts(&store, "10.1/x")
            .await
            .expect("facts");
        assert_eq!(facts.len(), 3);
    }

    /// The SAME event set in TWO orders yields byte-identical reports + head
    /// veracity — the deterministic-resolution guarantee (no input-order
    /// dependence).
    #[tokio::test]
    async fn same_doi_resolution_is_order_independent() {
        let mk = || {
            [
                ev_full(
                    "10.1/x",
                    RetractionKind::Concern,
                    RetractionSource::OpenAlex,
                    Some("2020-01-01"),
                ),
                ev_full(
                    "10.1/x",
                    RetractionKind::Retracted,
                    RetractionSource::RetractionWatch,
                    Some("2/15/2021"),
                ),
                ev_full(
                    "10.1/x",
                    RetractionKind::Corrected,
                    RetractionSource::Crossref,
                    Some("2020-06"),
                ),
            ]
        };
        let forward = mk();
        let mut reversed = mk();
        reversed.reverse();

        let store_a = seed("10.1/x").await;
        let report_a = apply_retractions(&store_a, &forward, Snapshot::committed(2).unwrap(), 1)
            .await
            .expect("a");
        let store_b = seed("10.1/x").await;
        let report_b = apply_retractions(&store_b, &reversed, Snapshot::committed(2).unwrap(), 1)
            .await
            .expect("b");

        assert_eq!(report_a, report_b, "resolution is order-independent");
        assert_eq!(
            head_paper(&store_a).await.core.veracity,
            head_paper(&store_b).await.core.veracity
        );
    }

    /// A same-date disagreement is broken by source priority (RW wins), and a
    /// single-kind DOI is NOT flagged as a conflict.
    #[tokio::test]
    async fn same_date_tie_uses_source_priority_and_single_kind_is_no_conflict() {
        let store = seed("10.1/x").await;
        let events = [
            ev_full(
                "10.1/x",
                RetractionKind::Concern,
                RetractionSource::OpenAlex,
                Some("2020-01-01"),
            ),
            ev_full(
                "10.1/x",
                RetractionKind::Corrected,
                RetractionSource::RetractionWatch,
                Some("2020-01-01"),
            ),
        ];
        let report = apply_retractions(&store, &events, Snapshot::committed(2).unwrap(), 1)
            .await
            .expect("apply");
        // RW Corrected wins → veracity 0.5.
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.5));
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.conflicts[0].winner, "corrected");
        assert_eq!(report.conflicts[0].winner_source, "retraction-watch");

        // Two SAME-kind events on another DOI → resolved, but NOT a conflict.
        let store2 = seed("10.2/y").await;
        let same = [
            ev_full(
                "10.2/y",
                RetractionKind::Retracted,
                RetractionSource::Crossref,
                Some("2020-01-01"),
            ),
            ev_full(
                "10.2/y",
                RetractionKind::Retracted,
                RetractionSource::OpenAlex,
                Some("2021-01-01"),
            ),
        ];
        let report2 = apply_retractions(&store2, &same, Snapshot::committed(2).unwrap(), 1)
            .await
            .expect("apply2");
        assert_eq!(report2.events_matched, 2);
        assert_eq!(report2.veracity_writes, 1);
        assert!(
            report2.conflicts.is_empty(),
            "one distinct kind = no conflict"
        );
    }
}
