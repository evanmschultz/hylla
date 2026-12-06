//! [`hybrid`] — ONE query that mixes keyword, vector and graph neighbourhood.
//!
//! Each leg is optional and declared by the caller; nothing about which legs run
//! is compiled in. The pipeline runs in this order, one stage per step:
//!
//! 1. each asked leg retrieves at its own declared depth — keyword and vector at
//!    `k · retrieve_depth`, graph within its [`TraversalBounds`];
//! 2. each leg normalises onto `[0, base_scale]` against a DECLARED bound
//!    ([`Normalized`]);
//! 3. [`rank::fuse`] takes the declared-weight mean once;
//! 4. [`rank::blend`] applies veracity and activation to the fused score;
//! 5. [`rank::explore`] runs as its own stage;
//! 6. the caller's `min_score`, then `k`, cut LAST — both reported.
//!
//! Every per-leg normalised score rides out on the hit, so a caller can re-weight
//! or filter on its own side without a second call.

use std::collections::HashMap;
use std::num::NonZeroU32;

use hylla_model::weights::UnitWeight;
use hylla_model::{
    MatchTier, NodeId, Scope, SearchHit, SearchQuery, Snapshot, SnapshotPredicate,
    VectorSearchMode, is_lock_graph_kind,
};
use hylla_storage::Storage;

use crate::analytics::endpoint::open_node_labels_by_ids;
use crate::analytics::neighbourhood::{Subgraph, TraversalBounds, neighbourhood_kept};
use crate::rank::{self, BlendWeights, Normalized};
use crate::vector::retrieval_depth;
use crate::{SearchError, keyword};

/// How much each leg counts in the fused score, and how fast graph relevance
/// falls off per hop. Declared by the caller; nothing here is a compiled value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FusionWeights {
    /// Weight of the keyword leg.
    pub keyword: UnitWeight,
    /// Weight of the vector leg.
    pub vector: UnitWeight,
    /// Weight of the graph leg.
    pub graph: UnitWeight,
    /// Share of a seed's graph score each hop keeps.
    pub graph_hop_decay: UnitWeight,
}

/// The keyword leg: an FTS query. `scope` and `snapshot` are overwritten with the
/// query's own, so one query cannot read two pins.
#[derive(Debug, Clone)]
pub struct KeywordLeg {
    /// Text, fields, kind and language filters. `imports` and `after` are refused:
    /// the imports facet is not a relevance leg, and a leg drained to its declared
    /// depth has no page to resume.
    pub query: SearchQuery,
}

/// The vector leg: a query embedding matched against persisted embeddings.
///
/// The vector index answers at HEAD only; the caller must refuse a pin behind
/// HEAD before building one, because this leg cannot honour it.
#[derive(Debug, Clone)]
pub struct VectorLeg {
    /// The query text's embedding.
    pub embedding: Vec<f32>,
    /// Exact unless the operator declared the approximate index.
    pub mode: VectorSearchMode,
}

/// Where the graph leg starts walking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphSeeds {
    /// These nodes.
    Nodes(Vec<NodeId>),
    /// The top `n` hits of the keyword and vector legs, fused.
    TopHits(NonZeroU32),
}

/// The graph leg: a neighbourhood walk whose nodes score by hop distance.
#[derive(Debug, Clone)]
pub struct GraphLeg {
    /// Where the walk starts.
    pub seeds: GraphSeeds,
    /// Direction, edge kinds, hops and node limit.
    pub bounds: TraversalBounds,
    /// Whether the walk keeps the background kinds, package and lock file nodes
    /// ([`hylla_model::LOCK_GRAPH_KIND_PREFIXES`]). Off, the walk never enters
    /// one, as the graph view leaves them out: they take none of its node
    /// limit, no path runs through them, and they are not in its hits or its
    /// truncation report, save the count in
    /// [`crate::analytics::Truncation::left_out`]. A keyword leg that names
    /// their kind, or a named seed that is one, asks for them too, and then the
    /// whole walk keeps them, from every seed.
    pub include_packages: bool,
}

/// One composable query.
#[derive(Debug, Clone)]
pub struct HybridQuery {
    /// The one artifact+branch every leg reads.
    pub scope: Scope,
    /// The one pin every leg reads at.
    pub at: SnapshotPredicate,
    /// Recency origin for the activation decay — the read's resolved snapshot.
    pub now: Snapshot,
    /// Keyword leg, when asked.
    pub keyword: Option<KeywordLeg>,
    /// Vector leg, when asked.
    pub vector: Option<VectorLeg>,
    /// Graph leg, when asked.
    pub graph: Option<GraphLeg>,
    /// Leg weights.
    pub fusion: FusionWeights,
    /// Hits served.
    pub k: NonZeroU32,
    /// Hits whose final score is below this are dropped, and counted.
    pub min_score: Option<f32>,
}

/// A leg's normalised score for one hit, `None` where that leg did not return it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LegScores {
    /// Keyword leg, on `[0, base_scale]`.
    pub keyword: Option<f32>,
    /// Vector leg, on `[0, base_scale]`.
    pub vector: Option<f32>,
    /// Graph leg, on `[0, base_scale]`.
    pub graph: Option<f32>,
}

/// One served hit. `hit.score` is the final ranked score.
#[derive(Debug, Clone, PartialEq)]
pub struct FusedHit {
    /// The ranked hit.
    pub hit: SearchHit,
    /// What each leg scored it before fusion.
    pub legs: LegScores,
    /// Hops from the nearest graph seed, when the graph leg reached it.
    pub graph_depth: Option<u32>,
}

/// What one retrieval leg saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegReport {
    /// Candidates the leg retrieved.
    pub retrieved: usize,
    /// The depth it retrieved to.
    pub depth: usize,
    /// More candidates may exist past `depth`. Keyword knows it (the index said
    /// so); vector cannot know, so a leg that filled its depth reports `true`.
    pub truncated: bool,
}

/// The answer.
#[derive(Debug, Clone, PartialEq)]
pub struct HybridResult {
    /// Served hits, best first.
    pub hits: Vec<FusedHit>,
    /// The keyword leg, when asked.
    pub keyword: Option<LegReport>,
    /// The vector leg, when asked.
    pub vector: Option<LegReport>,
    /// The graph leg's full walk, when asked — nodes AND edges, whatever ranked.
    pub graph: Option<Subgraph>,
    /// Where the graph walk started.
    pub seeds: Vec<NodeId>,
    /// Candidates the caller's filter refused.
    pub filtered: usize,
    /// Candidates below `min_score`.
    pub below_min_score: usize,
    /// Candidates past `k`.
    pub elided: usize,
    /// True when the declared approximate vector index answered.
    pub approximate: bool,
}

/// Runs `query`. `admit` is the caller's visibility filter, applied to candidates
/// BEFORE ranking so a hidden hit never takes a served position.
///
/// # Errors
/// - [`SearchError::EmptyQuery`] when no leg is asked.
/// - [`SearchError::GraphSeedsNeedTextLeg`] when the graph leg seeds from top hits
///   and neither text leg is asked.
/// - [`SearchError::NoWeightedLeg`] when every asked leg weighs zero.
/// - [`SearchError::UnsupportedKeywordInput`] for an `imports` or `after` keyword
///   input.
/// - Storage and vector-capability failures, unchanged.
pub async fn hybrid(
    storage: &dyn Storage,
    query: HybridQuery,
    blend: &BlendWeights,
    admit: impl Fn(&SearchHit) -> bool,
) -> Result<HybridResult, SearchError> {
    if query.keyword.is_none() && query.vector.is_none() && query.graph.is_none() {
        return Err(SearchError::EmptyQuery);
    }
    if let Some(GraphLeg {
        seeds: GraphSeeds::TopHits(_),
        ..
    }) = &query.graph
        && query.keyword.is_none()
        && query.vector.is_none()
    {
        return Err(SearchError::GraphSeedsNeedTextLeg);
    }
    let asked_weight = [
        query.keyword.as_ref().map(|_| query.fusion.keyword),
        query.vector.as_ref().map(|_| query.fusion.vector),
        query.graph.as_ref().map(|_| query.fusion.graph),
    ];
    if asked_weight.iter().flatten().all(|w| w.get() <= 0.0) {
        return Err(SearchError::NoWeightedLeg);
    }

    let depth = retrieval_depth(query.k, blend).get() as usize;
    let mut legs = HashMap::<NodeId, LegScores>::new();

    let keyword = match &query.keyword {
        Some(leg) => {
            let (hits, truncated) =
                keyword_candidates(storage, leg, &query.scope, query.at, depth).await?;
            let staged =
                Normalized::from_relevance(hits, blend.relevance_half_saturation, blend.base_scale);
            record(&mut legs, &staged, |s, v| s.keyword = Some(v));
            let report = LegReport {
                retrieved: staged.len(),
                depth,
                truncated,
            };
            Some((staged, report))
        }
        None => None,
    };

    let vector = match &query.vector {
        Some(leg) => {
            let hits = crate::vector::vector_search(
                storage,
                &leg.embedding,
                retrieval_depth(query.k, blend),
                Some(&query.scope),
                leg.mode,
            )
            .await?;
            let staged = Normalized::from_cosine(hits, blend.base_scale);
            record(&mut legs, &staged, |s, v| s.vector = Some(v));
            let report = LegReport {
                retrieved: staged.len(),
                depth,
                truncated: staged.len() >= depth,
            };
            Some((staged, report))
        }
        None => None,
    };

    let mut seeds = Vec::new();
    let mut graph_depth = HashMap::<NodeId, u32>::new();
    let graph = match &query.graph {
        Some(leg) => {
            seeds = match &leg.seeds {
                GraphSeeds::Nodes(ids) => ids.clone(),
                GraphSeeds::TopHits(n) => top_text_hits(
                    keyword.as_ref(),
                    vector.as_ref(),
                    &query.fusion,
                    n.get(),
                    &admit,
                ),
            };
            let named_kind = query
                .keyword
                .as_ref()
                .and_then(|keyword| keyword.query.kind.as_deref())
                .is_some_and(is_lock_graph_kind);
            let with_packages = leg.include_packages
                || named_kind
                || match &leg.seeds {
                    GraphSeeds::Nodes(ids) => {
                        open_node_labels_by_ids(storage, &query.scope, ids, Some(query.at))
                            .await?
                            .values()
                            .any(|label| is_lock_graph_kind(&label.kind))
                    }
                    GraphSeeds::TopHits(_) => false,
                };
            let keep = move |kind: &str| with_packages || !is_lock_graph_kind(kind);
            let walk =
                neighbourhood_kept(storage, &query.scope, query.at, &seeds, &leg.bounds, &keep)
                    .await?;
            let hits = walk
                .nodes
                .iter()
                .map(|node| {
                    graph_depth.insert(node.id.clone(), node.depth);
                    (graph_hit(node), node.depth)
                })
                .collect();
            let staged =
                Normalized::from_hop_depth(hits, query.fusion.graph_hop_decay, blend.base_scale);
            record(&mut legs, &staged, |s, v| s.graph = Some(v));
            Some((staged, walk))
        }
        None => None,
    };

    let keyword_report = keyword.as_ref().map(|(_, r)| *r);
    let vector_report = vector.as_ref().map(|(_, r)| *r);
    let mut fused_legs = Vec::new();
    if let Some((staged, _)) = keyword {
        fused_legs.push((staged, query.fusion.keyword));
    }
    if let Some((staged, _)) = vector {
        fused_legs.push((staged, query.fusion.vector));
    }
    let subgraph = match graph {
        Some((staged, walk)) => {
            fused_legs.push((staged, query.fusion.graph));
            Some(walk)
        }
        None => None,
    };
    let fused = rank::fuse(fused_legs).ok_or(SearchError::NoWeightedLeg)?;

    let (visible, filtered) = fused.retain(&admit);
    let ids: Vec<NodeId> = visible.as_slice().iter().map(|h| h.id.clone()).collect();
    let (activations, total_retrievals) = if ids.is_empty() {
        (HashMap::new(), 0)
    } else {
        (
            storage.activations(&ids).await?,
            storage.total_retrievals().await?,
        )
    };
    let k = query.k.get() as usize;
    let ranked = rank::blend(visible, &activations, blend, query.now);
    let mut explored = rank::explore(ranked, k, &activations, total_retrievals, blend);
    let before = explored.len();
    if let Some(min) = query.min_score {
        explored.retain(|hit| hit.score >= min);
    }
    let below_min_score = before - explored.len();
    let cut = rank::truncate(explored, k);

    let approximate = query
        .vector
        .as_ref()
        .is_some_and(|leg| leg.mode.is_approximate());
    let hits = cut
        .items
        .into_iter()
        .map(|hit| FusedHit {
            legs: legs.get(&hit.id).copied().unwrap_or_default(),
            graph_depth: graph_depth.get(&hit.id).copied(),
            hit,
        })
        .collect();
    Ok(HybridResult {
        hits,
        keyword: keyword_report,
        vector: vector_report,
        graph: subgraph,
        seeds,
        filtered,
        below_min_score,
        elided: cut.elided,
        approximate,
    })
}

/// Drains the keyword index to `depth` candidates, then ranks them as one list.
///
/// The index pages; one page is not the leg's declared depth, so the leg follows
/// the index's own cursor until it has `depth` candidates or the index runs dry.
/// Ranking happens over the whole drained set, so a tier match on page two is not
/// left under a blended hit from page one.
async fn keyword_candidates(
    storage: &dyn Storage,
    leg: &KeywordLeg,
    scope: &Scope,
    at: SnapshotPredicate,
    depth: usize,
) -> Result<(Vec<SearchHit>, bool), SearchError> {
    if leg.query.imports.is_some() {
        return Err(SearchError::UnsupportedKeywordInput { input: "imports" });
    }
    if leg.query.after.is_some() {
        return Err(SearchError::UnsupportedKeywordInput { input: "after" });
    }
    let mut request = SearchQuery {
        scope: Some(scope.clone()),
        snapshot: Some(at),
        ..leg.query.clone()
    };
    let original = request.query.clone();
    request = keyword::narrowed(&request);

    let mut hits = Vec::new();
    let more = loop {
        let page = storage.search(request.clone()).await?;
        hits.extend(page.items);
        match page.next_cursor {
            Some(cursor) if page.truncated && hits.len() < depth => request.after = Some(cursor),
            _ => break page.truncated,
        }
    };
    let mut ranked = rank::rerank(hits, &original);
    let cut = ranked.len() > depth;
    ranked.truncate(depth);
    Ok((ranked, more || cut))
}

/// Seeds for a graph leg that starts from the best VISIBLE text matches: the
/// keyword and vector legs fused at their declared weights, ordered tier first.
/// `admit` runs before the cut, so a hidden hit can neither take a seed slot nor
/// pull in neighbours the caller has no visible reason to see.
fn top_text_hits(
    keyword: Option<&(Normalized, LegReport)>,
    vector: Option<&(Normalized, LegReport)>,
    fusion: &FusionWeights,
    n: u32,
    admit: impl Fn(&SearchHit) -> bool,
) -> Vec<NodeId> {
    let mut legs = Vec::new();
    if let Some((staged, _)) = keyword {
        legs.push((staged.clone(), fusion.keyword));
    }
    if let Some((staged, _)) = vector {
        legs.push((staged.clone(), fusion.vector));
    }
    let Some(fused) = rank::fuse(legs) else {
        return Vec::new();
    };
    let mut hits = fused.as_slice().to_vec();
    hits.retain(|hit| admit(hit));
    hits.sort_by(|a, b| {
        b.match_tier.cmp(&a.match_tier).then_with(|| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    hits.into_iter().take(n as usize).map(|h| h.id).collect()
}

fn record(
    legs: &mut HashMap<NodeId, LegScores>,
    staged: &Normalized,
    set: impl Fn(&mut LegScores, f32),
) {
    for hit in staged.as_slice() {
        let scores = legs.entry(hit.id.clone()).or_default();
        set(scores, hit.score);
    }
}

fn graph_hit(node: &crate::analytics::neighbourhood::SubgraphNode) -> SearchHit {
    SearchHit {
        id: node.id.clone(),
        kind: node.kind.as_str().into(),
        name: node.name.as_str().into(),
        language: None,
        score: 0.0,
        veracity: node.veracity,
        matched_facet: None,
        approximate: None,
        match_tier: MatchTier::Blended,
        explored: None,
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::analytics::neighbourhood::Direction;
    use crate::rank::shipped_default_weights;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/hybrid-fixture", "main").unwrap()
    }

    fn scope() -> Scope {
        Scope::Artifact(artifact())
    }

    fn node(segment: &str, name: &str, content: &str) -> Node {
        let a = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&a).segment(segment).build(),
                scope: Scope::Artifact(a),
                kind: "code.Function".into(),
                name: name.into(),
                locator: None,
                content: Some(content.into()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
            position: None,
        }
    }

    fn calls(from: &Node, to: &Node) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope: scope(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        }
    }

    /// `parser` matches the text; `lexer` (which it calls) and `caller` (which
    /// calls it) share no text with the query — only the graph can surface them.
    async fn fixture() -> (SqliteStorage, Vec<Node>) {
        let parser = node("parser.rs", "parse_tokens", "parse the token stream");
        let lexer = node("lexer.rs", "next_char", "advance one character");
        let caller = node("main.rs", "run", "entry point");
        let noise = node("noise.rs", "unrelated", "nothing to see");
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        storage.ensure_search_schema().await.expect("search schema");
        let nodes = vec![parser, lexer, caller, noise];
        storage
            .apply(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                edges: vec![calls(&nodes[0], &nodes[1]), calls(&nodes[2], &nodes[0])],
                nodes: nodes.clone(),
            })
            .await
            .expect("apply");
        (storage, nodes)
    }

    fn fusion(keyword: f64, graph: f64) -> FusionWeights {
        FusionWeights {
            keyword: UnitWeight::new(keyword).unwrap(),
            vector: UnitWeight::new(1.0).unwrap(),
            graph: UnitWeight::new(graph).unwrap(),
            graph_hop_decay: UnitWeight::new(0.5).unwrap(),
        }
    }

    fn query(
        keyword: Option<&str>,
        graph: Option<GraphSeeds>,
        fusion: FusionWeights,
    ) -> HybridQuery {
        HybridQuery {
            scope: scope(),
            at: SnapshotPredicate::At(Snapshot::committed(1).unwrap()),
            now: Snapshot::committed(1).unwrap(),
            keyword: keyword.map(|text| KeywordLeg {
                query: SearchQuery {
                    query: text.into(),
                    ..Default::default()
                },
            }),
            vector: None,
            graph: graph.map(|seeds| GraphLeg {
                seeds,
                bounds: TraversalBounds {
                    direction: Direction::Both,
                    edge_kinds: Vec::new(),
                    max_hops: NonZeroU32::new(1).unwrap(),
                    max_nodes: NonZeroU32::new(50).unwrap(),
                    max_edges_per_node: NonZeroU32::new(1_000).unwrap(),
                },
                include_packages: false,
            }),
            fusion,
            k: NonZeroU32::new(10).unwrap(),
            min_score: None,
        }
    }

    fn names(result: &HybridResult) -> Vec<String> {
        result.hits.iter().map(|h| h.hit.name.to_string()).collect()
    }

    /// One call answers a question no single leg can: the text match plus the
    /// code around it, with the edges that connect them.
    #[tokio::test]
    async fn keyword_plus_graph_returns_the_match_and_its_neighbourhood_in_one_call() {
        let (storage, _) = fixture().await;
        let result = hybrid(
            &storage,
            query(
                Some("parse_tokens"),
                Some(GraphSeeds::TopHits(NonZeroU32::new(1).unwrap())),
                fusion(1.0, 0.5),
            ),
            &shipped_default_weights(),
            |_| true,
        )
        .await
        .expect("hybrid");

        assert_eq!(names(&result)[0], "parse_tokens");
        let mut rest = names(&result)[1..].to_vec();
        rest.sort();
        assert_eq!(rest, vec!["next_char", "run"]);
        let top = &result.hits[0];
        assert!(top.legs.keyword.is_some() && top.legs.graph.is_some());
        assert_eq!(top.graph_depth, Some(0));
        let neighbour = &result.hits[1];
        assert_eq!(neighbour.legs.keyword, None, "no text match");
        assert_eq!(neighbour.graph_depth, Some(1));
        let walk = result.graph.as_ref().expect("graph leg ran");
        assert_eq!(walk.edges.len(), 2, "both edges touching the seed");
        assert_eq!(result.keyword.expect("keyword leg").retrieved, 1);
    }

    /// The weight is the caller's: at zero the graph leg still RETURNS its nodes
    /// (every asked part is returned by default), and they score nothing.
    #[tokio::test]
    async fn a_zero_weight_leg_is_returned_but_does_not_rank() {
        let (storage, _) = fixture().await;
        let result = hybrid(
            &storage,
            query(
                Some("parse_tokens"),
                Some(GraphSeeds::TopHits(NonZeroU32::new(1).unwrap())),
                fusion(1.0, 0.0),
            ),
            &shipped_default_weights(),
            |_| true,
        )
        .await
        .expect("hybrid");
        assert_eq!(result.hits.len(), 3);
        assert!(result.hits[1..].iter().all(|h| h.hit.score == 0.0));
        assert!(result.hits[0].hit.score > 0.0);
    }

    #[tokio::test]
    async fn graph_only_from_named_seeds_scores_by_hop_distance() {
        let (storage, nodes) = fixture().await;
        let result = hybrid(
            &storage,
            query(
                None,
                Some(GraphSeeds::Nodes(vec![nodes[1].core.id.clone()])),
                fusion(1.0, 1.0),
            ),
            &shipped_default_weights(),
            |_| true,
        )
        .await
        .expect("hybrid");
        assert_eq!(names(&result), vec!["next_char", "parse_tokens"]);
        assert_eq!(result.hits[0].legs.graph, Some(10.0));
        assert_eq!(result.hits[1].legs.graph, Some(5.0));
    }

    /// `k` cuts LAST and says so; `min_score` cuts and says so.
    #[tokio::test]
    async fn every_cut_is_reported() {
        let (storage, _) = fixture().await;
        let mut q = query(
            Some("parse_tokens"),
            Some(GraphSeeds::TopHits(NonZeroU32::new(1).unwrap())),
            fusion(1.0, 0.5),
        );
        q.k = NonZeroU32::new(1).unwrap();
        let result = hybrid(&storage, q, &shipped_default_weights(), |_| true)
            .await
            .expect("hybrid");
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.elided, 2);
        let top = result.hits[0].hit.score;

        let mut q = query(
            Some("parse_tokens"),
            Some(GraphSeeds::TopHits(NonZeroU32::new(1).unwrap())),
            fusion(1.0, 0.5),
        );
        q.min_score = Some(top);
        let result = hybrid(&storage, q, &shipped_default_weights(), |_| true)
            .await
            .expect("hybrid");
        assert_eq!(names(&result), vec!["parse_tokens"]);
        assert_eq!(result.below_min_score, 2);
    }

    /// The caller's filter runs BEFORE ranking, so a hidden hit never takes a
    /// served position, and the count says how many it refused.
    #[tokio::test]
    async fn a_refused_candidate_is_counted_not_served() {
        let (storage, _) = fixture().await;
        let result = hybrid(
            &storage,
            query(
                Some("parse_tokens"),
                Some(GraphSeeds::TopHits(NonZeroU32::new(1).unwrap())),
                fusion(1.0, 0.5),
            ),
            &shipped_default_weights(),
            |hit| hit.name != "run",
        )
        .await
        .expect("hybrid");
        assert!(!names(&result).contains(&"run".to_string()));
        assert_eq!(result.filtered, 1);
    }

    /// A hidden exact match must not take the only seed slot: if it did, its
    /// neighbour — no text match, reachable only through it — would rank first
    /// and the visible match's own neighbourhood would never be walked.
    #[tokio::test]
    async fn a_hidden_top_hit_takes_no_graph_seed_slot() {
        let (storage, nodes) = fixture().await;
        let mut hidden = node("hidden.rs", "parse", "parse");
        hidden.core.kind = "code.Class".into();
        let orphan = node("orphan.rs", "orphan_neighbour", "unrelated body");
        storage
            .apply(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                edges: vec![calls(&hidden, &orphan)],
                nodes: vec![hidden.clone(), orphan],
            })
            .await
            .expect("apply");

        let result = hybrid(
            &storage,
            query(
                Some("parse"),
                Some(GraphSeeds::TopHits(NonZeroU32::new(1).unwrap())),
                fusion(1.0, 0.5),
            ),
            &shipped_default_weights(),
            |hit| hit.kind != "code.Class",
        )
        .await
        .expect("hybrid");

        assert_eq!(result.seeds, vec![nodes[0].core.id.clone()]);
        let served = names(&result);
        assert!(
            !served.contains(&"orphan_neighbour".to_string()),
            "{served:?}"
        );
        assert!(!served.contains(&"parse".to_string()), "{served:?}");
        assert_eq!(served[0], "parse_tokens");
        let mut rest = served[1..].to_vec();
        rest.sort();
        assert_eq!(rest, vec!["next_char", "run"]);
        assert_eq!(result.filtered, 1, "the hidden text hit is counted");
    }

    #[tokio::test]
    async fn a_query_that_asks_nothing_or_weighs_nothing_is_refused() {
        let (storage, _) = fixture().await;
        let empty = hybrid(
            &storage,
            query(None, None, fusion(1.0, 1.0)),
            &shipped_default_weights(),
            |_| true,
        )
        .await;
        assert!(matches!(empty, Err(SearchError::EmptyQuery)));

        let weightless = hybrid(
            &storage,
            query(Some("parse_tokens"), None, fusion(0.0, 1.0)),
            &shipped_default_weights(),
            |_| true,
        )
        .await;
        assert!(matches!(weightless, Err(SearchError::NoWeightedLeg)));

        let unseeded = hybrid(
            &storage,
            query(
                None,
                Some(GraphSeeds::TopHits(NonZeroU32::new(1).unwrap())),
                fusion(1.0, 1.0),
            ),
            &shipped_default_weights(),
            |_| true,
        )
        .await;
        assert!(matches!(unseeded, Err(SearchError::GraphSeedsNeedTextLeg)));
    }

    /// The keyword leg drains past the index's page to its declared depth, and
    /// reports when matches remain beyond it.
    #[tokio::test]
    async fn the_keyword_leg_reads_past_one_index_page_to_its_depth() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        storage.ensure_search_schema().await.expect("search schema");
        let many: Vec<Node> = (0..45)
            .map(|i| node(&format!("f{i}.rs"), &format!("widget_{i}"), "widget"))
            .collect();
        storage
            .apply(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                edges: Vec::new(),
                nodes: many,
            })
            .await
            .expect("apply");
        let mut q = query(Some("widget"), None, fusion(1.0, 1.0));
        q.k = NonZeroU32::new(10).unwrap();
        let result = hybrid(&storage, q, &shipped_default_weights(), |_| true)
            .await
            .expect("hybrid");
        let report = result.keyword.expect("keyword leg");
        assert_eq!(report.depth, 30, "k 10 x declared retrieve_depth 3");
        assert_eq!(report.retrieved, 30, "more than one 20-row index page");
        assert!(report.truncated, "15 matches lie past the declared depth");
        assert_eq!(result.hits.len(), 10);
        assert_eq!(result.elided, 20);
    }

    /// Nodes named `serde`: a code symbol and two background kinds, a package
    /// and a lock file whose text names it. Each holds a vector; the package
    /// and lock file vectors stand for what an older build's store may hold, so
    /// they are planted while the rows read as code and the rows are then put
    /// back.
    async fn lock_graph_fixture() -> SqliteStorage {
        use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite};

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(4).unwrap())
            .expect("vector width");
        storage.ensure_schema().await.expect("schema");
        storage.ensure_search_schema().await.expect("search schema");
        let symbol = node("serde.rs", "serde", "serde derive helpers");
        let package = node("deps-package/cargo/serde@1.0.0", "serde", "serde");
        let lock_file = node("Cargo.lock", "Cargo.lock", "name = \"serde\"");
        let apply = |nodes: Vec<Node>| ChangeSet {
            scope: scope(),
            evict_file_paths: Vec::new(),
            nodes,
            edges: Vec::new(),
        };
        let as_code = vec![symbol.clone(), package.clone(), lock_file.clone()];
        storage.apply(apply(as_code.clone())).await.expect("apply");
        let writes = as_code
            .iter()
            .zip([
                vec![1.0, 0.2, 0.0, 0.0],
                vec![1.0, 0.0, 0.0, 0.0],
                vec![1.0, 0.0, 0.0, 0.0],
            ])
            .map(|(node, embedding)| EmbeddingWrite {
                node_id: node.core.id.clone(),
                facet: EmbeddingFacet::Content,
                expected_snapshot_start: node.version.snapshot_start,
                expected_content_fingerprint: node.core.content_fingerprint(),
                outcome: EmbeddingOutcome::Embedded(embedding),
            })
            .collect();
        crate::vector::apply_embedding_outcomes(&storage, &scope(), writes)
            .await
            .expect("plant the vectors");
        let mut package = package;
        package.core.kind = "deps.Package.cargo".into();
        let mut lock_file = lock_file;
        lock_file.core.kind = "build.Lockfile.Cargo".into();
        storage
            .apply(apply(vec![package, lock_file]))
            .await
            .expect("the rows back");
        storage
    }

    fn kinds(result: &HybridResult) -> Vec<String> {
        result.hits.iter().map(|h| h.hit.kind.to_string()).collect()
    }

    /// A mixed query that names no kind leaves out the background kinds, lock
    /// files and packages, on its keyword and vector legs alike, and still
    /// finds the code symbol that shares the package's name. A keyword leg that
    /// names a package kind finds the package: they hold no vector of their
    /// own, so only keyword finds them.
    #[tokio::test]
    async fn a_mixed_query_leaves_out_lock_files_and_packages_unless_its_kind_names_them() {
        let storage = lock_graph_fixture().await;
        let keyword = |kind: Option<&str>| KeywordLeg {
            query: SearchQuery {
                query: "serde".into(),
                kind: kind.map(Into::into),
                ..Default::default()
            },
        };
        let vector = || VectorLeg {
            embedding: vec![1.0, 0.0, 0.0, 0.0],
            mode: VectorSearchMode::Exact,
        };
        type Case = (
            &'static str,
            Option<KeywordLeg>,
            Option<VectorLeg>,
            &'static [&'static str],
        );
        let cases: [Case; 4] = [
            ("keyword", Some(keyword(None)), None, &["code.Function"]),
            ("vector", None, Some(vector()), &["code.Function"]),
            (
                "both",
                Some(keyword(None)),
                Some(vector()),
                &["code.Function"],
            ),
            (
                "keyword naming the package kind",
                Some(keyword(Some("deps.Package.cargo"))),
                None,
                &["deps.Package.cargo"],
            ),
        ];
        for (why, keyword, vector, expected) in cases {
            let mut asked = query(None, None, fusion(1.0, 1.0));
            asked.keyword = keyword;
            asked.vector = vector;
            asked.k = NonZeroU32::new(1).unwrap();
            let result = hybrid(&storage, asked, &shipped_default_weights(), |_| true)
                .await
                .expect("hybrid");
            assert_eq!(kinds(&result), expected, "{why}");
            assert_eq!(names(&result), vec!["serde".to_owned()], "{why}");
        }
    }

    /// The graph leg leaves the background kinds (package and lock file nodes)
    /// out of its walk and its hits by default, with every node it reached
    /// only through one; the flag, a keyword leg that names the kind, or a
    /// named seed that is one brings them back.
    #[tokio::test]
    async fn the_graph_leg_leaves_packages_out_unless_asked() {
        let (storage, nodes) = fixture().await;
        let mut serde = node("pkg/serde", "serde", "serde package");
        serde.core.kind = "deps.Package.cargo".into();
        let mut lock = node("Cargo.lock", "Cargo_lock", "lock file");
        lock.core.kind = "build.Lockfile.cargo".into();
        let beyond = node("beyond.rs", "beyond", "reached only through the package");
        storage
            .apply(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                edges: vec![
                    calls(&nodes[0], &serde),
                    calls(&lock, &serde),
                    calls(&serde, &beyond),
                ],
                nodes: vec![serde.clone(), lock, beyond],
            })
            .await
            .expect("apply");

        let walked = |q: HybridQuery| {
            let storage = &storage;
            async move {
                let result = hybrid(storage, q, &shipped_default_weights(), |_| true)
                    .await
                    .expect("hybrid");
                let mut served = names(&result);
                served.sort();
                let walk = result.graph.expect("graph leg ran");
                let mut walk_names: Vec<String> =
                    walk.nodes.iter().map(|n| n.name.clone()).collect();
                walk_names.sort();
                (served, walk_names, walk.edges.len())
            }
        };
        let two_hops = |mut q: HybridQuery, include_packages: bool| {
            let leg = q.graph.as_mut().expect("graph leg");
            leg.bounds.max_hops = NonZeroU32::new(2).unwrap();
            leg.include_packages = include_packages;
            q
        };
        let top = || Some(GraphSeeds::TopHits(NonZeroU32::new(1).unwrap()));

        let (served, walk, edges) = walked(two_hops(
            query(Some("parse_tokens"), top(), fusion(1.0, 0.5)),
            false,
        ))
        .await;
        assert_eq!(
            served,
            vec!["next_char", "parse_tokens", "run"],
            "default hits"
        );
        assert_eq!(
            walk,
            vec!["next_char", "parse_tokens", "run"],
            "default walk"
        );
        assert_eq!(edges, 2, "no edge touches a left-out node");

        let (served, walk, _) = walked(two_hops(
            query(Some("parse_tokens"), top(), fusion(1.0, 0.5)),
            true,
        ))
        .await;
        let all = vec![
            "Cargo_lock",
            "beyond",
            "next_char",
            "parse_tokens",
            "run",
            "serde",
        ];
        assert_eq!(served, all, "asked-for hits");
        assert_eq!(walk, all, "asked-for walk");

        let mut named = two_hops(query(Some("serde"), top(), fusion(1.0, 0.5)), false);
        if let Some(keyword) = named.keyword.as_mut() {
            keyword.query.kind = Some("deps.Package.cargo".into());
        }
        let (served, _, _) = walked(named).await;
        assert!(
            served.contains(&"serde".to_string()),
            "named kind: {served:?}"
        );
        assert!(
            served.contains(&"beyond".to_string()),
            "named kind: {served:?}"
        );

        let seeded = two_hops(
            query(
                None,
                Some(GraphSeeds::Nodes(vec![serde.core.id.clone()])),
                fusion(1.0, 1.0),
            ),
            false,
        );
        let (served, _, _) = walked(seeded).await;
        assert!(
            served.contains(&"serde".to_string()),
            "named seed: {served:?}"
        );
    }
    /// Packages left out spend none of the walk's node limit, and a node that a
    /// package and a code node both reach stays, reached through the code node.
    /// Out edges are read before in edges, so the packages come first in each
    /// case: a walk that admitted them would have cut `run` and judged
    /// `sibling` reached through `serde`.
    #[tokio::test]
    async fn left_out_packages_spend_no_limit_and_carry_no_path() {
        let (storage, nodes) = fixture().await;
        let package = |segment: &str| {
            let mut package = node(segment, segment, "a package");
            package.core.kind = "deps.Package.cargo".into();
            package
        };
        let (serde, tokio, anyhow) = (package("serde"), package("tokio"), package("anyhow"));
        let sibling = node("sibling.rs", "sibling", "imports serde and is run's callee");
        storage
            .apply(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                edges: vec![
                    calls(&nodes[0], &serde),
                    calls(&nodes[0], &tokio),
                    calls(&nodes[0], &anyhow),
                    calls(&sibling, &serde),
                    calls(&nodes[2], &sibling),
                ],
                nodes: vec![serde, tokio, anyhow, sibling],
            })
            .await
            .expect("apply");

        let cases = [
            (
                "packages fill max_nodes",
                1,
                3,
                vec![("next_char", 1), ("parse_tokens", 0), ("run", 1)],
            ),
            (
                "a package and a code node both reach sibling",
                2,
                50,
                vec![
                    ("next_char", 1),
                    ("parse_tokens", 0),
                    ("run", 1),
                    ("sibling", 2),
                ],
            ),
        ];
        for (why, hops, max_nodes, want) in cases {
            let mut q = query(
                None,
                Some(GraphSeeds::Nodes(vec![nodes[0].core.id.clone()])),
                fusion(1.0, 1.0),
            );
            let leg = q.graph.as_mut().expect("graph leg");
            leg.bounds.max_hops = NonZeroU32::new(hops).unwrap();
            leg.bounds.max_nodes = NonZeroU32::new(max_nodes).unwrap();
            let result = hybrid(&storage, q, &shipped_default_weights(), |_| true)
                .await
                .expect("hybrid");
            let walk = result.graph.expect("graph leg ran");
            let mut got: Vec<(String, u32)> = walk
                .nodes
                .iter()
                .map(|n| (n.name.clone(), n.depth))
                .collect();
            got.sort();
            let want: Vec<(String, u32)> = want
                .into_iter()
                .map(|(name, depth)| (name.to_owned(), depth))
                .collect();
            assert_eq!(got, want, "{why}");
            assert_eq!(walk.truncation.nodes_cut, 0, "{why}");
            assert_eq!(walk.truncation.edges_cut, 0, "{why}");
            assert!(
                walk.edges
                    .iter()
                    .all(|edge| walk.nodes.iter().any(|n| n.id == edge.from)
                        && walk.nodes.iter().any(|n| n.id == edge.to)),
                "{why}: an edge touches a left-out node"
            );
        }
    }

    /// With packages already asked for, the walk reads its named seeds once,
    /// itself: no second label read asks whether a seed is a package.
    #[tokio::test]
    async fn named_seeds_are_read_once_when_packages_are_asked_for() {
        use std::sync::atomic::Ordering;

        use crate::analytics::counting_storage::CountingNodeRows;

        let (storage, nodes) = fixture().await;
        let storage = CountingNodeRows::new(storage);
        let mut q = query(
            None,
            Some(GraphSeeds::Nodes(vec![nodes[3].core.id.clone()])),
            fusion(1.0, 1.0),
        );
        q.graph.as_mut().expect("graph leg").include_packages = true;

        // Nothing is admitted, so no activation is read: this store has none.
        let result = hybrid(&storage, q, &shipped_default_weights(), |_| false)
            .await
            .expect("hybrid");

        let walk = result.graph.expect("graph leg ran");
        assert_eq!(walk.nodes.len(), 1, "the seed, which has no edges");
        assert_eq!(
            storage.node_rows.load(Ordering::SeqCst),
            1,
            "the walk's own read of its one seed"
        );
    }
}
