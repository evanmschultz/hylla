//! The `hylla-fusion` retriever: Hylla's own composable query (`hylla_search::hybrid`)
//! run over the declared corpus, so its fusion weights are measured against judged
//! queries rather than asserted (DL-374 item 4).
//!
//! Each corpus file becomes one node in a fresh in-memory store, its path the node
//! name and its bytes the content; a declared, hash-verified links file becomes the
//! edges. Every weight and graph bound is DECLARED in the benchmark — nothing here is
//! defaulted — and the rank blend's own parameters are Hylla's shipped defaults,
//! recorded in the manifest as the declaration that ran.
//!
//! **A BOUNDED HARNESS, NOT A TUNING RESULT.** It runs the keyword and graph parts. The
//! vector part needs a declared embedding route and a recorded model, and is refused
//! here until that is wired; a weight measured without it is not a tuned hybrid weight.

use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use hylla_model::weights::UnitWeight;
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId,
    NodeIdBuilder, Scope, SearchQuery, Snapshot, SnapshotPredicate, SnapshotWindow,
};
use serde::{Deserialize, Serialize};

use crate::judgments::Query;
use crate::retriever::Hit;
use crate::{BenchError, sha256_hex};

/// What the `hylla-fusion` retriever runs. Every field is the benchmark's own
/// declaration; `deny_unknown_fields` keeps a misspelt weight from silently not applying.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FusionDecl {
    /// Keyword part's weight, 0 to 1.
    pub keyword_weight: f64,
    /// Graph part's weight, 0 to 1. Ignored when `graph` is absent.
    pub graph_weight: f64,
    /// Share of a seed's graph score each hop keeps, 0 to 1.
    pub graph_hop_decay: f64,
    /// The graph part; absent = keyword only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<GraphDecl>,
    /// `from_doc<TAB>to_doc<TAB>kind` per line: the corpus's edges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<PathBuf>,
    /// SHA-256 of `links`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links_sha256: Option<String>,
}

/// The graph part's declared walk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphDecl {
    /// `out`, `in` or `both`.
    pub direction: String,
    /// Hops from a seed.
    pub max_hops: u32,
    /// Most nodes walked.
    pub max_nodes: u32,
    /// Top keyword hits that seed the walk.
    pub seed_count: u32,
}

/// A fusion retriever with its links read and verified.
#[derive(Debug, Clone)]
pub(crate) struct Fusion {
    decl: FusionDecl,
    links: Vec<(String, String, String)>,
}

fn invalid(reason: impl Into<String>) -> BenchError {
    BenchError::Fusion {
        reason: reason.into(),
    }
}

impl Fusion {
    /// `links` is the declared links file resolved against the declaration's directory.
    pub(crate) fn from_decl(decl: &FusionDecl, links: Option<&Path>) -> Result<Self, BenchError> {
        for (name, value) in [
            ("keyword_weight", decl.keyword_weight),
            ("graph_weight", decl.graph_weight),
            ("graph_hop_decay", decl.graph_hop_decay),
        ] {
            UnitWeight::new(value)
                .map_err(|_| invalid(format!("{name} = {value} is outside 0.0..=1.0")))?;
        }
        if let Some(graph) = &decl.graph {
            parse_direction(&graph.direction)?;
            for (name, value) in [
                ("max_hops", graph.max_hops),
                ("max_nodes", graph.max_nodes),
                ("seed_count", graph.seed_count),
            ] {
                if value == 0 {
                    return Err(invalid(format!("graph.{name} must be greater than zero")));
                }
            }
        }
        let links = match (links, decl.links_sha256.as_deref()) {
            (None, None) => Vec::new(),
            (Some(path), Some(declared)) => {
                let bytes = std::fs::read(path).map_err(|source| BenchError::Io {
                    path: path.to_path_buf(),
                    source,
                })?;
                let actual = sha256_hex(&bytes);
                if !actual.eq_ignore_ascii_case(declared) {
                    return Err(BenchError::RunHashMismatch {
                        path: path.to_path_buf(),
                        declared: declared.to_string(),
                        actual,
                    });
                }
                parse_links(path, &String::from_utf8_lossy(&bytes))?
            }
            _ => return Err(invalid("`links` and `links_sha256` come together")),
        };
        if decl.graph.is_none() && !links.is_empty() {
            return Err(invalid("links are declared but no graph part reads them"));
        }
        Ok(Self {
            decl: decl.clone(),
            links,
        })
    }

    /// A link naming a document outside the corpus was written for another corpus.
    pub(crate) fn check(&self, docs: &BTreeMap<String, Vec<u8>>) -> Result<(), BenchError> {
        for (from, to, _) in &self.links {
            for doc in [from, to] {
                if !docs.contains_key(doc) {
                    return Err(invalid(format!(
                        "link names {doc:?}, which the corpus lacks"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Runs every query through the composable query and returns the ranked documents.
    pub(crate) fn run(
        &self,
        queries: &[Query],
        docs: &BTreeMap<String, Vec<u8>>,
        depth: usize,
    ) -> Result<HashMap<String, Vec<Hit>>, BenchError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| invalid(format!("start the query runtime: {e}")))?;
        runtime.block_on(self.run_async(queries, docs, depth))
    }

    async fn run_async(
        &self,
        queries: &[Query],
        docs: &BTreeMap<String, Vec<u8>>,
        depth: usize,
    ) -> Result<HashMap<String, Vec<Hit>>, BenchError> {
        let artifact = ArtifactRef::new("bench.hylla.local/corpus", "main")
            .map_err(|e| invalid(e.to_string()))?;
        let scope = Scope::Artifact(artifact.clone());
        let snapshot = Snapshot::committed(1).map_err(|e| invalid(e.to_string()))?;
        let storage = hylla_storage_libsql::LibsqlStorage::open_in_memory()
            .await
            .map_err(|e| invalid(e.to_string()))?;
        storage
            .ensure_schema()
            .await
            .map_err(|e| invalid(e.to_string()))?;
        storage
            .ensure_search_schema()
            .await
            .map_err(|e| invalid(e.to_string()))?;

        let mut doc_of: HashMap<NodeId, String> = HashMap::new();
        let mut id_of: HashMap<&str, NodeId> = HashMap::new();
        let nodes: Vec<Node> = docs
            .iter()
            .map(|(path, bytes)| {
                let id = NodeIdBuilder::new(&artifact).segment(path).build();
                doc_of.insert(id.clone(), path.clone());
                id_of.insert(path.as_str(), id.clone());
                Node {
                    core: NodeCore {
                        id,
                        scope: scope.clone(),
                        kind: "doc.File".into(),
                        name: path.as_str().into(),
                        locator: None,
                        content: Some(String::from_utf8_lossy(bytes).into_owned()),
                        veracity: None,
                        embedding_rejected: false,
                        external_calls: Vec::new(),
                        split_label: None,
                        structural_only: false,
                    },
                    version: SnapshotWindow::open(snapshot),
                    enrichment: None,
                }
            })
            .collect();
        let edges: Vec<Edge> = self
            .links
            .iter()
            .map(|(from, to, kind)| Edge {
                from: id_of[from.as_str()].clone(),
                to: id_of[to.as_str()].clone(),
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some(kind.as_str().into()),
                scope: scope.clone(),
                algo_provenance: "hylla-bench-links".into(),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                span: None,
                version: SnapshotWindow::open(snapshot),
            })
            .collect();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await
            .map_err(|e| invalid(e.to_string()))?;

        let blend = shipped_blend_weights()?;
        let unit = |v: f64| UnitWeight::new(v).expect("checked in from_decl");
        let k = u32::try_from(depth)
            .ok()
            .and_then(NonZeroU32::new)
            .ok_or_else(|| invalid("depth must fit a positive u32"))?;
        let mut out = HashMap::new();
        for query in queries {
            let graph = self.decl.graph.as_ref().map(|g| hylla_search::GraphLeg {
                seeds: hylla_search::GraphSeeds::TopHits(
                    NonZeroU32::new(g.seed_count).expect("checked in from_decl"),
                ),
                bounds: hylla_search::analytics::TraversalBounds {
                    direction: parse_direction(&g.direction).expect("checked in from_decl"),
                    edge_kinds: Vec::new(),
                    max_hops: NonZeroU32::new(g.max_hops).expect("checked in from_decl"),
                    max_nodes: NonZeroU32::new(g.max_nodes).expect("checked in from_decl"),
                },
            });
            let result = hylla_search::hybrid(
                &storage,
                hylla_search::HybridQuery {
                    scope: scope.clone(),
                    at: SnapshotPredicate::At(snapshot),
                    now: snapshot,
                    keyword: Some(hylla_search::KeywordLeg {
                        query: SearchQuery {
                            query: query.text.clone(),
                            ..Default::default()
                        },
                    }),
                    vector: None,
                    graph,
                    fusion: hylla_search::FusionWeights {
                        keyword: unit(self.decl.keyword_weight),
                        vector: unit(0.0),
                        graph: unit(self.decl.graph_weight),
                        graph_hop_decay: unit(self.decl.graph_hop_decay),
                    },
                    k,
                    min_score: None,
                },
                &blend,
                |_| true,
            )
            .await
            .map_err(|e| invalid(format!("query {}: {e}", query.id)))?;
            let hits = result
                .hits
                .iter()
                .enumerate()
                .map(|(i, fused)| Hit {
                    doc: doc_of[&fused.hit.id].clone(),
                    rank: i + 1,
                    score: f64::from(fused.hit.score),
                })
                .collect();
            out.insert(query.id.clone(), hits);
        }
        Ok(out)
    }
}

fn parse_direction(s: &str) -> Result<hylla_search::analytics::Direction, BenchError> {
    use hylla_search::analytics::Direction;
    match s {
        "out" => Ok(Direction::Out),
        "in" => Ok(Direction::In),
        "both" => Ok(Direction::Both),
        other => Err(invalid(format!(
            "graph.direction {other:?}; expected out, in or both"
        ))),
    }
}

fn parse_links(path: &Path, text: &str) -> Result<Vec<(String, String, String)>, BenchError> {
    text.lines()
        .enumerate()
        .map(|(i, raw)| {
            let fields: Vec<&str> = raw.split('\t').collect();
            match fields[..] {
                [from, to, kind] if !from.is_empty() && !to.is_empty() && !kind.is_empty() => {
                    Ok((from.to_string(), to.to_string(), kind.to_string()))
                }
                _ => Err(invalid(format!(
                    "{}:{}: expected `from_doc<TAB>to_doc<TAB>kind`",
                    path.display(),
                    i + 1
                ))),
            }
        })
        .collect()
}

/// Hylla's shipped rank-blend parameters: the values a host resolves when it declares
/// none, so a benchmark measures what an undeclared install runs.
fn shipped_blend_weights() -> Result<hylla_search::BlendWeights, BenchError> {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::WEIGHTS_DEFAULTS_TOML)
            .map_err(|e| invalid(e.to_string()))?,
    );
    let w = hylla_config::resolve_weights_config(&cascade).map_err(|e| invalid(e.to_string()))?;
    Ok(hylla_search::BlendWeights {
        veracity_weight: w.veracity_weight.value,
        activation_weight: w.activation_weight.value,
        ucb_c: w.ucb_c.value,
        decay_half_life_snapshots: w.decay_half_life_snapshots.value,
        decay_floor: w.decay_floor.value,
        base_scale: w.base_scale.value,
        relevance_half_saturation: w.relevance_half_saturation.value,
        explore_tail_fraction: w.explore_tail_fraction.value,
        retrieve_depth: w.retrieve_depth.value,
    })
}
