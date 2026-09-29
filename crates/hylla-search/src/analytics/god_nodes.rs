//! [`god_nodes`] — global degree/centrality ranking (graphify parity: see
//! `docs/archive/RUST_REWRITE_LESSONS.md`'s god_nodes / global-hotspots row — v1 only
//! ever computed fan-in inside a single skill run; this promotes it to a
//! standalone, whole-scope ranking).
//!
//! Degree here is simple in-degree + out-degree, tallied by draining
//! [`hylla_storage::Storage::edges`] to completion (cursor-drained by
//! default, SPEC §1.1.22 NO SILENT CAPS) — the RANKING itself always
//! considers every edge in scope; only the RETURNED page is bounded, via an
//! explicit `limit` whose truncation is reported on the result the same way
//! every other bounded storage read reports it.
//!
//! **Kind filter (bake-off fix):** a verified bake-off run against this
//! repo's own history showed the top-10 `god_nodes` results were entirely
//! `graphify-out/*.json` data blobs and a binary `.icns` icon (bage's
//! `Lang::Text` line-per-block fallback on unparseable binary content) — real
//! architecture (a `Storage` trait, `HyllaServer`, ...) never surfaced,
//! because raw degree alone can't distinguish "a struct with 5 real callers"
//! from "one giant JSON object's 5000 key/value pairs". [`god_nodes`]
//! defaults the ranking to [`is_behavior_carrier`] kinds (named code
//! declarations + doc sections) and requires an explicit
//! `include_kinds`/`include_all` override to see anything else — never
//! silently, since the result always reports which [`KindFilter`] it applied
//! ([`GodNodesResult::kind_filter`]).

use std::collections::HashMap;
use std::num::NonZeroU32;

use futures::StreamExt;
use hylla_model::{Cursor, EdgeQuery, NodeId, Page, Scope, SnapshotPredicate};
use hylla_storage::Storage;
use serde::{Deserialize, Serialize};

use crate::{SearchError, analytics::endpoint::open_node_labels};

/// Non-decl container/registry kinds excluded from the default ranking
/// regardless of language — structural bookkeeping shapes, never a named unit
/// of behavior a caller investigating "what's central here" is after.
/// `code.ImportTarget` has no producer but is unevictable, so a corpus may
/// still hold one.
const EXCLUDED_EXACT_KINDS: &[&str] = &[
    hylla_model::node::SOURCE_FILE_KIND,
    "code.ImportTarget",
    "registry.SlotAnchor",
    "doc.Doc",
    "doc.File",
    "doc.Page",
];

/// bage's own documented fallback markers (see `hylla_ingest::parser`'s
/// `ParsedBlock::kind` doc comment) emitted when a language has no
/// fine-grained decl grammar — a binary file routed through bage's
/// `Lang::Text` line-per-block fallback (e.g. the bake-off's `.icns`) never
/// carries a named declaration, only line/byte-range slices.
const FALLBACK_BLOCK_KINDS: &[&str] = &["line", "range"];

/// Structural/data-shape tree-sitter grammar node kinds shared across
/// markup/data-language grammars (JSON/YAML/TOML/...) — these carry nested
/// data shape, never named behavior, and are exactly what let the bake-off's
/// `graphify-out/*.json` blobs dominate the un-filtered ranking.
const DATA_GRAMMAR_BLOCK_KINDS: &[&str] = &[
    "document",
    "object",
    "pair",
    "array",
    "string",
    "number",
    "true",
    "false",
    "null",
    "comment",
    "escape_sequence",
    "block_mapping",
    "block_mapping_pair",
    "flow_mapping",
    "flow_pair",
    "flow_sequence",
    "flow_node",
    "block_sequence",
    "block_sequence_item",
    "table",
    "table_array_element",
    "key",
    "value",
];

/// The kind filter [`god_nodes`] applied to reach its ranking — always
/// present on [`GodNodesResult`] so a caller can tell whether they saw the
/// default behavior-carrier-only view or an explicit override (SPEC
/// §1.1.22 NO SILENT CAPS: a kind-filtered ranking must say so).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum KindFilter {
    /// `include_all` was set: every CANDIDATE was ranked regardless of kind.
    /// Candidacy is still an open node row in the queried scope, so this
    /// widens the kind axis only — never the scope or snapshot one.
    All,
    /// An explicit `include_kinds` allow-list was given: only nodes whose
    /// kind exactly matches one of these were ranked.
    Include {
        /// The caller-supplied allow-list.
        include_kinds: Vec<String>,
    },
    /// No override was given: only [`is_behavior_carrier`] kinds (named code
    /// declarations + doc sections) were ranked — the default.
    BehaviorCarrierDefault,
}

/// True for a structural `kind` worth centrality-ranking by default: a named
/// code declaration (`code.function_item`, `code.struct_item`, ...) or a doc
/// section (`doc.Section`) — never a data-grammar/blob/registry kind (see
/// this module's doc comment for the bake-off bug this excludes).
///
/// `code.*` kinds are suffix-classified against bage's raw tree-sitter
/// grammar node name (everything after the `code.` prefix `hylla-ingest`'s
/// `decl_node` applies) rather than an exhaustive per-language allow-list,
/// since that suffix varies per language grammar; the two deny-lists above
/// cover the fallback and data-grammar shapes actually observed to dominate
/// the un-filtered ranking. Any kind outside `code.*`/`doc.Section` (a
/// `build.*`/`ci.*` manifest node, for instance) is excluded by default too —
/// this is an allow-by-shape filter, not a deny-list alone.
pub fn is_behavior_carrier(kind: &str) -> bool {
    if EXCLUDED_EXACT_KINDS.contains(&kind) {
        return false;
    }
    if kind == "doc.Section" {
        return true;
    }
    match kind.strip_prefix("code.") {
        Some(suffix) => {
            !FALLBACK_BLOCK_KINDS.contains(&suffix) && !DATA_GRAMMAR_BLOCK_KINDS.contains(&suffix)
        }
        None => false,
    }
}

/// One node's position in the global degree ranking.
///
/// Every field is read from a node row OPEN AT THE PIN AND IN THE QUERIED
/// SCOPE — there is no other source, so a ranked entry can never be a
/// synthesized placeholder for an id the store cannot show. A cross-scope
/// endpoint therefore never appears in a scoped ranking even though its edge
/// counts toward the in-scope survivor's degree; see [`god_nodes`] and
/// `god_nodes_scoped_rank_drops_a_cross_scope_endpoint_but_still_counts_its_edge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeRank {
    /// The ranked node.
    pub id: NodeId,
    /// Human-readable display name, read from the node's own open row.
    pub name: String,
    /// Structural kind, read from the node's own open row.
    pub kind: String,
    /// Count of edges terminating at this node.
    pub in_degree: u64,
    /// Count of edges originating at this node.
    pub out_degree: u64,
}

impl NodeRank {
    /// Total degree — the ranking key `god_nodes` sorts by.
    pub fn degree(&self) -> u64 {
        self.in_degree + self.out_degree
    }
}

/// [`god_nodes`]'s result: the ranked page plus which [`KindFilter`] produced
/// it — never a bare `Page<NodeRank>` a caller could mistake for "every
/// touched node", since by default it is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GodNodesResult {
    /// The ranked, kind-filtered page.
    pub page: Page<NodeRank>,
    /// Which kind filter produced `page`.
    pub kind_filter: KindFilter,
}

/// Ranks every node that is OPEN at `at` IN THE QUERIED SCOPE and touched by
/// an edge in that same scope (the whole store when `scope` is `None`) by
/// total degree, descending, returning at most `limit` entries. Candidacy IS
/// membership in that node set, which settles two cases a caller would
/// otherwise have to guess at:
///
/// - an edge outliving its endpoint cannot resurrect it — a pinned query
///   answers with what exists at the pin;
/// - a CROSS-SCOPE endpoint is not a candidate for a scoped query, because a
///   scoped question is answered inside the scope it names. Its edge still
///   counts toward the in-scope survivor's degree, so a scoped rank can show
///   a degree higher than its own visible neighbourhood. This is the shape
///   production mints: `hylla_concept`'s submit handler writes an
///   artifact-scoped `expresses` edge onto a corpus-scoped concept sense node.
///   Ranking that sense needs `scope: None` — NOT [`Scope::Corpus`], which is
///   a disjoint sibling of [`Scope::Artifact`] and matches none of an
///   artifact's edges. `scope: None` is the library-level corpus-wide read,
///   and it has no production wire route today: `hylla_god_nodes`'s params
///   make `artifact_id` and `branch` mandatory, so the MCP surface is always
///   artifact-scoped.
///
/// Both are locked by
/// `god_nodes_scoped_rank_drops_a_cross_scope_endpoint_but_still_counts_its_edge`
/// and `god_nodes_never_ranks_an_endpoint_whose_node_closed_before_the_pin`.
///
/// `at` bounds BOTH inner streams (degree-counting edges AND label nodes) to
/// ONE snapshot (temporal correctness, RISKY): the caller resolves a pin to a
/// concrete [`SnapshotPredicate::At`] and every row this ranking touches is
/// window-filtered by it — a later-band node/edge is invisible at an earlier
/// pin, and a GDD working-band row never surfaces in a committed-pinned rank.
/// Nothing here reads HEAD-unbounded.
///
/// Degree itself is always computed over every edge in scope (never
/// kind-filtered — a data-carrier node's edges still count toward whatever
/// real decl they connect), but the ranked *candidate list* is filtered by
/// kind before the top-`limit` cut, per one of:
///
/// - `include_all: true` — every touched node is a candidate, regardless of
///   kind (`include_kinds` is ignored in this case).
/// - `include_kinds` non-empty — only nodes whose kind exactly matches one
///   of these are candidates.
/// - neither given — the default: only [`is_behavior_carrier`] kinds (named
///   code declarations + doc sections) are candidates.
///
/// Ties break on `id` ascending so the ranking is deterministic across
/// calls, which matters for a bounded top-`limit` result: an unstable tie
/// order would make `truncated` results non-reproducible.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from either the edge or
/// node stream.
pub async fn god_nodes(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: SnapshotPredicate,
    limit: NonZeroU32,
    include_kinds: &[String],
    include_all: bool,
) -> Result<GodNodesResult, SearchError> {
    let mut in_degree: HashMap<NodeId, u64> = HashMap::new();
    let mut out_degree: HashMap<NodeId, u64> = HashMap::new();

    let mut edges = storage.edges(EdgeQuery {
        scope: scope.clone(),
        snapshot: Some(at),
        ..Default::default()
    });
    while let Some(edge) = edges.next().await {
        let edge = edge?;
        *out_degree.entry(edge.from).or_insert(0) += 1;
        *in_degree.entry(edge.to).or_insert(0) += 1;
    }

    let labels = open_node_labels(storage, scope, Some(at)).await?;

    let mut ids: Vec<NodeId> = in_degree.keys().chain(out_degree.keys()).cloned().collect();
    ids.sort();
    ids.dedup();

    // `labels` IS the endpoint module's present-at-pin set — same scope, same
    // snapshot, one drain — so membership in it IS the endpoint-validity test,
    // and an edge that outlived its endpoint cannot resurrect that endpoint into
    // a ranking. Labels come from that same drain rather than a second read:
    // NodeQuery carries no id filter, so a point check would be a full scope
    // scan per id. Degree above is still tallied over EVERY edge in scope, so
    // dropping a vanished endpoint from the candidates leaves every surviving
    // degree untouched.
    let ranked: Vec<NodeRank> = ids
        .into_iter()
        .filter_map(|id| {
            let label = labels.get(&id)?;
            let (name, kind) = (label.name.clone(), label.kind.clone());
            let node_in = in_degree.get(&id).copied().unwrap_or(0);
            let node_out = out_degree.get(&id).copied().unwrap_or(0);
            Some(NodeRank {
                id,
                name,
                kind,
                in_degree: node_in,
                out_degree: node_out,
            })
        })
        .collect();

    let kind_filter = if include_all {
        KindFilter::All
    } else if include_kinds.is_empty() {
        KindFilter::BehaviorCarrierDefault
    } else {
        KindFilter::Include {
            include_kinds: include_kinds.to_vec(),
        }
    };

    let mut ranked: Vec<NodeRank> = match &kind_filter {
        KindFilter::All => ranked,
        KindFilter::Include { include_kinds } => ranked
            .into_iter()
            .filter(|rank| include_kinds.iter().any(|k| k.as_str() == rank.kind))
            .collect(),
        KindFilter::BehaviorCarrierDefault => ranked
            .into_iter()
            .filter(|rank| is_behavior_carrier(&rank.kind))
            .collect(),
    };

    ranked.sort_by(|a, b| {
        b.degree()
            .cmp(&a.degree())
            .then_with(|| a.id.as_str().cmp(b.id.as_str()))
    });

    let limit = limit.get() as usize;
    let page = if ranked.len() > limit {
        let cursor = Cursor::new(format!("rank:{limit}"));
        ranked.truncate(limit);
        Page::truncated(ranked, cursor)
    } else {
        Page::complete(ranked)
    };
    Ok(GodNodesResult { page, kind_filter })
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        Snapshot, SnapshotPredicate, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    /// The pin every non-temporal test reads at: the committed band-1 window
    /// all fixture rows open at, so `At(committed(1))` contains them.
    fn at1() -> SnapshotPredicate {
        SnapshotPredicate::at(Snapshot::committed(1).unwrap())
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/god-nodes-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str, name: &str) -> Node {
        node_at(artifact, segment, name, Snapshot::committed(1).unwrap())
    }

    fn node_at(artifact: &ArtifactRef, segment: &str, name: &str, snap: Snapshot) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: name.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(snap),
            enrichment: None,
        }
    }

    /// A corpus-scoped node shaped like `hylla-concept`'s sense node: id under
    /// the corpus concept namespace (AF8 id↔scope coherence rejects any other
    /// prefix at `Scope::Corpus`) and the concept kind, which is not a
    /// behavior carrier — so only an opt-in filter can rank it.
    fn corpus_node(segment: &str, name: &str) -> Node {
        let namespace = hylla_model::corpus_concept_namespace();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&namespace).segment(segment).build(),
                scope: Scope::Corpus,
                kind: "concept.Concept".into(),
                name: name.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
        }
    }

    fn edge(scope: Scope, from: &Node, to: &Node) -> Edge {
        edge_at(scope, from, to, Snapshot::committed(1).unwrap())
    }

    fn edge_at(scope: Scope, from: &Node, to: &Node, snap: Snapshot) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope,
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(snap),
        }
    }

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    #[tokio::test]
    async fn god_nodes_ranks_a_hub_above_its_leaves_by_total_degree() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let hub = node(&artifact, "hub.rs", "hub");
        let leaf_a = node(&artifact, "leaf_a.rs", "leaf_a");
        let leaf_b = node(&artifact, "leaf_b.rs", "leaf_b");
        let leaf_c = node(&artifact, "leaf_c.rs", "leaf_c");

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![hub.clone(), leaf_a.clone(), leaf_b.clone(), leaf_c.clone()],
                edges: vec![
                    edge(scope.clone(), &hub, &leaf_a),
                    edge(scope.clone(), &hub, &leaf_b),
                    edge(scope.clone(), &leaf_c, &hub),
                ],
            })
            .await
            .expect("apply");

        let limit = NonZeroU32::new(10).unwrap();
        let result = god_nodes(&storage, Some(scope), at1(), limit, &[], false)
            .await
            .expect("god_nodes");
        assert!(!result.page.truncated);
        assert_eq!(result.page.items[0].id, hub.core.id, "the hub has degree 3");
        assert_eq!(result.page.items[0].degree(), 3);
        assert_eq!(result.page.items[0].name, "hub");
        assert_eq!(result.kind_filter, KindFilter::BehaviorCarrierDefault);
    }

    #[tokio::test]
    async fn god_nodes_honors_an_explicit_limit_and_reports_truncation() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // Three independent hub/leaf pairs so there are 3 distinct degree-1
        // nodes contending for a limit of 2.
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for i in 0..3 {
            let a = node(&artifact, &format!("a{i}.rs"), &format!("a{i}"));
            let b = node(&artifact, &format!("b{i}.rs"), &format!("b{i}"));
            edges.push(edge(scope.clone(), &a, &b));
            nodes.push(a);
            nodes.push(b);
        }

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await
            .expect("apply");

        let limit = NonZeroU32::new(2).unwrap();
        let result = god_nodes(&storage, Some(scope), at1(), limit, &[], false)
            .await
            .expect("god_nodes");
        assert!(
            result.page.truncated,
            "6 ranked nodes over a limit of 2 must truncate"
        );
        assert_eq!(result.page.items.len(), 2);
        assert!(result.page.next_cursor.is_some());
    }

    #[test]
    fn is_behavior_carrier_allows_named_decls_and_doc_sections_but_not_data_grammar_kinds() {
        assert!(is_behavior_carrier("code.function_item"));
        assert!(is_behavior_carrier("code.struct_item"));
        assert!(is_behavior_carrier("doc.Section"));

        // The bake-off bug: JSON data-grammar shapes and bage's binary
        // line/range fallback must never read as behavior-carrying.
        assert!(!is_behavior_carrier("code.object"));
        assert!(!is_behavior_carrier("code.pair"));
        assert!(!is_behavior_carrier("code.array"));
        assert!(!is_behavior_carrier("code.line"));
        assert!(!is_behavior_carrier("code.range"));

        // Structural/registry/container kinds are never a "central" unit of
        // behavior either.
        assert!(!is_behavior_carrier("file.Source"));
        assert!(!is_behavior_carrier("code.ImportTarget"));
        assert!(!is_behavior_carrier("registry.SlotAnchor"));
        assert!(!is_behavior_carrier("doc.Doc"));
        assert!(!is_behavior_carrier("doc.File"));
        assert!(!is_behavior_carrier("doc.Page"));
    }

    /// The bake-off's exact repro shape: a real code declaration and a fat
    /// JSON blob's data-grammar nodes compete for the same ranking — by
    /// default only the code decl surfaces; `include_all` recovers the blob
    /// too.
    #[tokio::test]
    async fn god_nodes_ranks_the_code_decl_first_by_default_and_only_surfaces_the_json_blob_with_include_all()
     {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let mut decl = node(&artifact, "real.rs", "RealFunction");
        decl.core.kind = "code.function_item".into();
        let mut blob_object = node(&artifact, "blob.json#object", "blob.json");
        blob_object.core.kind = "code.object".into();
        let mut blob_pair_a = node(&artifact, "blob.json#pair-a", "a");
        blob_pair_a.core.kind = "code.pair".into();
        let mut blob_pair_b = node(&artifact, "blob.json#pair-b", "b");
        blob_pair_b.core.kind = "code.pair".into();

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![
                    decl.clone(),
                    blob_object.clone(),
                    blob_pair_a.clone(),
                    blob_pair_b.clone(),
                ],
                edges: vec![
                    // The JSON blob's distinct containment fan-out (3 incident
                    // edges) out-degrees the single-edge code decl under raw
                    // degree alone — the whole point of the kind filter.
                    edge(scope.clone(), &blob_object, &blob_pair_a),
                    edge(scope.clone(), &blob_object, &blob_pair_b),
                    edge(scope.clone(), &blob_object, &decl),
                ],
            })
            .await
            .expect("apply");

        let limit = NonZeroU32::new(10).unwrap();

        let default_result = god_nodes(&storage, Some(scope.clone()), at1(), limit, &[], false)
            .await
            .expect("god_nodes default");
        assert_eq!(
            default_result.kind_filter,
            KindFilter::BehaviorCarrierDefault
        );
        assert_eq!(
            default_result.page.items.len(),
            1,
            "only the real code decl is behavior-carrier by default"
        );
        assert_eq!(default_result.page.items[0].id, decl.core.id);

        let all_result = god_nodes(&storage, Some(scope), at1(), limit, &[], true)
            .await
            .expect("god_nodes include_all");
        assert_eq!(all_result.kind_filter, KindFilter::All);
        assert!(
            all_result
                .page
                .items
                .iter()
                .any(|r| r.id == blob_object.core.id),
            "include_all must surface the JSON blob's data-grammar node too"
        );
        assert_eq!(
            all_result.page.items[0].id, blob_object.core.id,
            "with every kind ranked, the blob's raw fan-out degree outranks the decl"
        );
    }

    /// Temporal correctness: a band-2 node/edge is invisible when the ranking
    /// is pinned at band 1 — the `at` predicate bounds BOTH inner streams, so
    /// `At(committed(1))` never counts an edge minted at band 2.
    #[tokio::test]
    async fn god_nodes_at_pin_n_never_ranks_a_node_minted_at_n_plus_1() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // Band 1: a -> b.
        let a = node(&artifact, "a.rs", "a");
        let b = node(&artifact, "b.rs", "b");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone()],
                edges: vec![edge(scope.clone(), &a, &b)],
            })
            .await
            .expect("apply band 1");
        // Band 2: a -> c (c and its edge only exist at band 2).
        let two = Snapshot::committed(2).unwrap();
        let c = node_at(&artifact, "c.rs", "c", two);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![c.clone()],
                edges: vec![edge_at(scope.clone(), &a, &c, two)],
            })
            .await
            .expect("apply band 2");

        let limit = NonZeroU32::new(10).unwrap();
        let at1 = god_nodes(&storage, Some(scope.clone()), at1(), limit, &[], false)
            .await
            .expect("god_nodes at band 1");
        assert!(
            at1.page.items.iter().all(|r| r.id != c.core.id),
            "band-1 pin must never rank the band-2-only node c"
        );

        let at2 = god_nodes(
            &storage,
            Some(scope),
            SnapshotPredicate::at(two),
            limit,
            &[],
            false,
        )
        .await
        .expect("god_nodes at band 2");
        assert!(
            at2.page.items.iter().any(|r| r.id == c.core.id),
            "band-2 pin sees c once its edge is in-window"
        );
    }

    /// Endpoint validity: an edge outliving its endpoint must not resurrect
    /// that endpoint into a ranking. Both OPT-IN entrances are exercised from
    /// ONE fixture, because they are two doors into the same candidate list —
    /// `include_all`, and an `include_kinds` list carrying the EMPTY STRING,
    /// which an equality compare matches against a kind-less placeholder.
    #[tokio::test]
    async fn god_nodes_never_ranks_an_endpoint_whose_node_closed_before_the_pin() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let alive = node(&artifact, "alive.rs", "alive");
        let gone = node(&artifact, "gone.rs", "gone");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![alive.clone(), gone.clone()],
                edges: vec![edge(scope.clone(), &alive, &gone)],
            })
            .await
            .expect("apply band 1");

        // Close `gone`'s node window at band 2 while leaving the edge open: a
        // same-`version_start` restatement carrying a `version_end` transitions
        // the row open→closed, which eviction cannot model here because it
        // closes the incident edges too.
        let mut retired = gone.clone();
        retired.version = SnapshotWindow::open(Snapshot::committed(1).unwrap())
            .close(Snapshot::committed(2).unwrap())
            .expect("forward close");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![retired],
                edges: Vec::new(),
            })
            .await
            .expect("close gone at band 2");

        let at2 = SnapshotPredicate::at(Snapshot::committed(2).unwrap());
        let limit = NonZeroU32::new(10).unwrap();

        let all = god_nodes(&storage, Some(scope.clone()), at2, limit, &[], true)
            .await
            .expect("god_nodes include_all");
        assert!(
            all.page.items.iter().all(|r| r.id != gone.core.id),
            "include_all must not rank an id with no open node row at the pin"
        );
        assert!(
            all.page.items.iter().any(|r| r.id == alive.core.id),
            "the surviving endpoint still ranks, degree intact"
        );

        // The empty string is the kind the absent-node placeholder carried, so
        // a caller listing it reaches the same candidate list `include_all`
        // does; the real kind alongside it keeps the assertion non-vacuous.
        let kinds = vec![String::new(), "code.Function".to_string()];
        let by_kind = god_nodes(&storage, Some(scope), at2, limit, &kinds, false)
            .await
            .expect("god_nodes include_kinds");
        assert!(
            by_kind.page.items.iter().all(|r| r.id != gone.core.id),
            "an include_kinds list carrying the empty string must not rank it either"
        );
        assert!(
            by_kind.page.items.iter().any(|r| r.id == alive.core.id),
            "the surviving endpoint still ranks under the same filter"
        );
    }

    /// Scope-bounded candidacy, on the shape production actually mints: an
    /// ARTIFACT-scoped `expresses` edge whose target is a CORPUS-scoped
    /// concept sense node. A scoped rank answers inside the scope it was
    /// asked about, so the corpus endpoint is not a candidate there — but its
    /// edge is still tallied, which is why the survivor's degree is asserted
    /// as an equality rather than by presence. Widening the scope is the
    /// caller's way to rank the sense.
    #[tokio::test]
    async fn god_nodes_scoped_rank_drops_a_cross_scope_endpoint_but_still_counts_its_edge() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let decl = node(&artifact, "expresser.rs", "expresser");
        let neighbor = node(&artifact, "neighbor.rs", "neighbor");
        let sense = corpus_node("parsing", "parsing");

        // Two applies because a ChangeSet routes on ONE scope, exactly as the
        // concept submit handler writes the sense and its edges separately.
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![sense.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply corpus sense");

        let mut expresses = edge(scope.clone(), &decl, &sense);
        expresses.relation_kind = Some("expresses".into());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![decl.clone(), neighbor.clone()],
                edges: vec![edge(scope.clone(), &decl, &neighbor), expresses],
            })
            .await
            .expect("apply artifact side");

        let limit = NonZeroU32::new(10).unwrap();

        let scoped = god_nodes(&storage, Some(scope), at1(), limit, &[], true)
            .await
            .expect("god_nodes scoped");
        assert!(
            scoped.page.items.iter().all(|r| r.id != sense.core.id),
            "a corpus-scoped endpoint is not a candidate for an artifact-scoped rank"
        );
        let ranked_decl = scoped
            .page
            .items
            .iter()
            .find(|r| r.id == decl.core.id)
            .expect("the in-scope endpoint ranks");
        assert_eq!(
            ranked_decl.degree(),
            2,
            "the cross-scope edge still counts toward the in-scope survivor's degree"
        );
        assert_eq!(ranked_decl.out_degree, 2);
        assert_eq!(ranked_decl.in_degree, 0);

        // The widest scope the API offers: no scope filter at all.
        let wide = god_nodes(&storage, None, at1(), limit, &[], true)
            .await
            .expect("god_nodes unscoped");
        let ranked_sense = wide
            .page
            .items
            .iter()
            .find(|r| r.id == sense.core.id)
            .expect("the corpus-scoped sense ranks once the scope is widened");
        assert_eq!(ranked_sense.kind, "concept.Concept");
        assert_eq!(ranked_sense.degree(), 1);
    }
}
