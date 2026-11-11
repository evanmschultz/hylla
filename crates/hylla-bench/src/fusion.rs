//! The `hylla-fusion` retriever: Hylla's own composable query (`hylla_search::hybrid`)
//! over a corpus Hylla's REAL ingest built, so its fusion weights are measured against
//! judged queries rather than asserted (DL-374 item 4).
//!
//! The declared corpus files become a throwaway git repository, which `hylla ingest
//! repo` reads exactly as it reads a user's: language servers for cross-file edges,
//! dependency levels, root-relative ids, one declared branch. The vector part embeds
//! each query through the SAME declared route the ingest embedded content through, as
//! `hylla_query` does. A hit is a node; its document is the corpus file its locator
//! names, ranked at that document's best node.
//!
//! Every weight, bound and route is DECLARED in the benchmark; the rank blend's own
//! parameters are Hylla's shipped defaults, recorded by hash in the manifest.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::weights::UnitWeight;
use hylla_model::{
    ArtifactRef, NodeId, Scope, SearchQuery, Snapshot, SnapshotPredicate, VectorSearchMode,
};
use hylla_storage_sqlite::SqliteStorage;
use serde::{Deserialize, Serialize};

use crate::judgments::Query;
use crate::retriever::Hit;
use crate::{BenchError, InputRecord, ModelId, sha256_hex};

/// The branch the throwaway repository commits to and the ingest reads.
const BRANCH: &str = "main";

/// The role a declaration's `models` entry names for the embedding route.
pub const EMBEDDING_ROLE: &str = "embedding";

/// What the `hylla-fusion` retriever runs. Every field is the benchmark's own
/// declaration; `deny_unknown_fields` keeps a misspelt weight from silently not applying.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FusionDecl {
    /// Keyword part's weight, 0 to 1.
    pub keyword_weight: f64,
    /// Vector part's weight, 0 to 1. Ignored when `vector` is absent.
    pub vector_weight: f64,
    /// Graph part's weight, 0 to 1. Ignored when `graph` is absent.
    pub graph_weight: f64,
    /// Share of a seed's graph score each hop keeps, 0 to 1.
    pub graph_hop_decay: f64,
    /// Nodes each query asks for. Documents are pooled from them, so a `k` below the
    /// run's depth could never fill it and is refused.
    pub k: u32,
    /// The graph part; absent = no graph part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<GraphDecl>,
    /// The vector part; absent = no vector part. Needs an `embeddings` ingest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector: Option<VectorDecl>,
    /// How the corpus is ingested.
    pub ingest: IngestDecl,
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
    /// Top text hits that seed the walk.
    pub seed_count: u32,
}

/// The vector part. Its search mode is the route file's own `[search.vector]`
/// declaration, read as `hylla serve` reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VectorDecl {}

/// `hylla ingest repo`'s inputs, as the user would pass them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IngestDecl {
    /// `--artifact-id`.
    pub artifact_id: String,
    /// `--type`.
    pub artifact_type: String,
    /// Explicit `--release-scheme`, independent of the artifact type.
    pub release_scheme: String,
    /// `--prompt-profile`.
    pub prompt_set: String,
    /// `structural` (no vectors) or `embeddings`.
    pub mode: IngestModeDecl,
    /// `--ignore` patterns.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignore: Vec<String>,
    /// JSON settings rows declaring `models.embed_content` and its provider; required by, and
    /// only allowed with, an `embeddings` ingest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<PathBuf>,
    /// SHA-256 of `route`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IngestModeDecl {
    Structural,
    Embeddings,
}

/// One weight setting: the declaration's own, or one point of a sweep grid.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Weights {
    pub keyword_weight: f64,
    pub vector_weight: f64,
    pub graph_weight: f64,
    pub graph_hop_decay: f64,
}

impl Weights {
    fn check(&self) -> Result<(), BenchError> {
        for (name, value) in [
            ("keyword_weight", self.keyword_weight),
            ("vector_weight", self.vector_weight),
            ("graph_weight", self.graph_weight),
            ("graph_hop_decay", self.graph_hop_decay),
        ] {
            UnitWeight::new(value)
                .map_err(|_| invalid(format!("{name} = {value} is outside 0.0..=1.0")))?;
        }
        Ok(())
    }

    fn fusion(&self) -> hylla_search::FusionWeights {
        let unit = |v: f64| UnitWeight::new(v).expect("checked before any query ran");
        hylla_search::FusionWeights {
            keyword: unit(self.keyword_weight),
            vector: unit(self.vector_weight),
            graph: unit(self.graph_weight),
            graph_hop_decay: unit(self.graph_hop_decay),
        }
    }
}

impl FusionDecl {
    pub fn weights(&self) -> Weights {
        Weights {
            keyword_weight: self.keyword_weight,
            vector_weight: self.vector_weight,
            graph_weight: self.graph_weight,
            graph_hop_decay: self.graph_hop_decay,
        }
    }

    /// The same declaration ranking with `weights`.
    pub fn with_weights(&self, weights: Weights) -> Self {
        Self {
            keyword_weight: weights.keyword_weight,
            vector_weight: weights.vector_weight,
            graph_weight: weights.graph_weight,
            graph_hop_decay: weights.graph_hop_decay,
            ..self.clone()
        }
    }
}

/// What the fusion retriever did, recorded in the manifest beside the numbers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FusionReport {
    /// Commit of the throwaway repository the ingest read.
    pub corpus_commit: String,
    /// `hylla ingest repo`'s own report: files, nodes, edges, embeddings, and the
    /// languages that lost cross-file edges.
    pub ingest: serde_json::Value,
    /// The embedding route, when one was declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<RouteRecord>,
    /// SHA-256 of the shipped rank-blend defaults the query ran with.
    pub blend_defaults_sha256: String,
    /// The sweep grid these weights came from, when not the declaration's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<InputRecord>,
    /// What each query's parts returned, and every cut between them and the run.
    pub queries: BTreeMap<String, QueryReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteRecord {
    pub path: PathBuf,
    pub sha256: String,
    pub model: String,
    pub embedding_dimension: u32,
    /// `exact`, or `approximate` with its candidate count.
    pub vector_search: String,
}

/// One query's trip through the hybrid query and the pooling to documents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryReport {
    /// Candidates the keyword part retrieved.
    pub keyword_retrieved: Option<usize>,
    /// Candidates the vector part retrieved.
    pub vector_retrieved: Option<usize>,
    /// Nodes the graph walk reached.
    pub graph_nodes: Option<usize>,
    /// Nodes served, after the cut to `k`.
    pub nodes: usize,
    /// Fused candidates cut by `k`.
    pub past_k: usize,
    /// Served nodes whose locator names no corpus file (directories, the artifact).
    pub nodes_without_document: usize,
    /// Documents ranked, each at its best node, cut to the run's depth.
    pub documents: usize,
    /// Every served node in rank order: which node carried each document, and what
    /// each part scored it before fusion.
    pub served: Vec<ServedNode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServedNode {
    pub id: String,
    /// The corpus file holding it; `None` for a node no file holds.
    pub document: Option<String>,
    pub score: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyword: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<f32>,
}

fn invalid(reason: impl Into<String>) -> BenchError {
    BenchError::Fusion {
        reason: reason.into(),
    }
}

/// The declared embedding route, read and hash-verified: a JSON object of settings rows,
/// key to row, stored into the run's own settings.db before the ingest.
#[derive(Debug, Clone)]
struct Route {
    record: InputRecord,
    rows: Vec<(String, serde_json::Value)>,
    model: String,
    dimension: u32,
}

impl Route {
    fn read(path: &Path, declared: &str) -> Result<Self, BenchError> {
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
        let rows: Vec<(String, serde_json::Value)> =
            serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&bytes)
                .map_err(|e| {
                    invalid(format!(
                        "route {} is not a JSON object of settings rows: {e}",
                        path.display()
                    ))
                })?
                .into_iter()
                .collect();
        let layer = hylla_config::settings_row_layer(rows.clone())
            .map_err(|e| invalid(format!("route {}: {e}", path.display())))?;
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(layer);
        let model = cascade
            .resolve_optional::<String>("models.embed_content.model")
            .map_err(|e| invalid(format!("route {}: {e}", path.display())))?
            .ok_or_else(|| {
                invalid(format!(
                    "route {} declares no models.embed_content.model",
                    path.display()
                ))
            })?
            .value;
        let dimension = hylla_config::models::resolve_optional_embedding_dim(
            &cascade,
            hylla_ingest::EMBED_CONTENT_ALGO,
        )
        .map_err(|e| invalid(format!("route {}: {e}", path.display())))?
        .ok_or_else(|| {
            invalid(format!(
                "route {} declares no models.embed_content.embedding_dim",
                path.display()
            ))
        })?
        .value
        .get();
        Ok(Self {
            record: InputRecord {
                path: path.to_path_buf(),
                sha256: actual,
            },
            rows,
            model,
            dimension,
        })
    }
}

/// A fusion retriever with its declaration checked and its route read.
#[derive(Debug, Clone)]
pub(crate) struct Fusion {
    decl: FusionDecl,
    route: Option<Route>,
}

impl Fusion {
    /// `route` is the declared route file resolved against the declaration's directory.
    pub(crate) fn from_decl(decl: &FusionDecl, route: Option<&Path>) -> Result<Self, BenchError> {
        refuse_ambient_config(hylla_config::hylla_env_names())?;
        decl.weights().check()?;
        if decl.k == 0 {
            return Err(invalid("k must be greater than zero"));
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
        let ingest = &decl.ingest;
        ArtifactRef::new(ingest.artifact_id.as_str(), BRANCH)
            .map_err(|e| invalid(format!("ingest.artifact_id: {e}")))?;
        let route = match (ingest.mode, route, ingest.route_sha256.as_deref()) {
            (IngestModeDecl::Structural, None, None) => None,
            (IngestModeDecl::Structural, _, _) => {
                return Err(invalid(
                    "a structural ingest embeds nothing; `route` would be ignored",
                ));
            }
            (IngestModeDecl::Embeddings, Some(path), Some(declared)) => {
                Some(Route::read(path, declared)?)
            }
            (IngestModeDecl::Embeddings, _, _) => {
                return Err(invalid(
                    "an embeddings ingest needs `route` and `route_sha256`",
                ));
            }
        };
        if decl.vector.is_some() && route.is_none() {
            return Err(invalid(
                "the vector part needs an embeddings ingest: a structural corpus holds no vectors",
            ));
        }
        Ok(Self {
            decl: decl.clone(),
            route,
        })
    }

    /// The manifest's `models` and `embedding_dimension` must name the route that ran:
    /// a number published under the wrong model is worse than none.
    pub(crate) fn check_declaration(
        &self,
        models: &[ModelId],
        embedding_dimension: Option<u32>,
        depth: usize,
    ) -> Result<(), BenchError> {
        if (self.decl.k as usize) < depth {
            return Err(invalid(format!(
                "k = {} is below depth {depth}; the run could never rank that many documents",
                self.decl.k
            )));
        }
        let declared: Vec<&ModelId> = models.iter().filter(|m| m.role == EMBEDDING_ROLE).collect();
        match &self.route {
            None if declared.is_empty() && embedding_dimension.is_none() => Ok(()),
            None => Err(invalid(
                "the declaration names an embedding model or dimension, but no route runs",
            )),
            Some(route) => match declared[..] {
                [one] if one.id == route.model && embedding_dimension == Some(route.dimension) => {
                    Ok(())
                }
                _ => Err(invalid(format!(
                    "the declaration must name exactly one `{EMBEDDING_ROLE}` model {:?} and \
                     embedding_dimension {}, the route's own",
                    route.model, route.dimension
                ))),
            },
        }
    }

    /// Ingests the corpus, ranks every query once under the declared weights.
    pub(crate) fn run(
        &self,
        queries: &[Query],
        docs: &BTreeMap<String, Vec<u8>>,
        depth: usize,
    ) -> Result<(HashMap<String, Vec<Hit>>, FusionReport), BenchError> {
        runtime()?.block_on(async {
            let mut corpus = self.ingest(docs).await?;
            let vectors = corpus.embed(queries).await?;
            let (hits, queries) = corpus
                .rank(queries, &vectors, &self.decl.weights(), depth)
                .await?;
            Ok((hits, corpus.report(queries, None)))
        })
    }

    pub(crate) fn decl(&self) -> &FusionDecl {
        &self.decl
    }

    /// Materializes `docs` as a git repository and ingests it into a fresh data dir.
    pub(crate) async fn ingest(
        &self,
        docs: &BTreeMap<String, Vec<u8>>,
    ) -> Result<IngestedCorpus, BenchError> {
        let scratch = Scratch::new()?;
        let repo = scratch.path.join("repo");
        for (path, bytes) in docs {
            let target = repo.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(werr(parent.as_std_path()))?;
            }
            std::fs::write(&target, bytes).map_err(werr(target.as_std_path()))?;
        }
        let corpus_commit = commit_all(&repo)?;

        // Only the root is named from outside the rows, so the route file the manifest
        // records is every declaration the run resolves.
        let config = hylla_cli::cmd::common::HostEnv::with_data_dir(&scratch.path.join("data"));
        if let Some(route) = &self.route {
            let settings = hylla_cli::cmd::common::open_settings_db(&config)
                .await
                .map_err(|e| invalid(format!("open the run's settings.db: {e:#}")))?;
            for (key, row) in &route.rows {
                settings
                    .setting_set(key, row)
                    .await
                    .map_err(|e| invalid(format!("route row {key}: {e}")))?;
            }
        }
        confine(&config, &scratch.path).await?;

        let ingest = &self.decl.ingest;
        let report = hylla_cli::cmd::ingest::run(
            &config,
            hylla_cli::cmd::ingest::IngestArgs {
                repo: repo.clone(),
                mode: match ingest.mode {
                    IngestModeDecl::Structural => hylla_cli::cmd::ingest::IngestMode::Structural,
                    IngestModeDecl::Embeddings => hylla_cli::cmd::ingest::IngestMode::Embeddings,
                },
                artifact_id: ingest.artifact_id.clone(),
                branch: BRANCH.to_owned(),
                release_scheme: ingest
                    .release_scheme
                    .parse()
                    .map_err(|error| invalid(format!("ingest release scheme: {error}")))?,
                release_version: None,
                release_label: None,
                allow_dirty: false,
                doi: None,
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
                artifact_type: ingest.artifact_type.clone(),
                prompt_profile: ingest.prompt_set.clone(),
                ignore: ingest.ignore.clone(),
                plain_text: false,
            },
        )
        .await
        .map_err(|e| invalid(format!("hylla ingest: {e:#}")))?;
        if let Some(bind) = &report.doi_bind_error {
            return Err(invalid(format!("hylla ingest: {bind}")));
        }
        let ingest_report = serde_json::to_value(&report.ingest)
            .map_err(|e| invalid(format!("record the ingest report: {e}")))?;

        let (storage, cascade, dim) = hylla_cli::cmd::common::open_corpus_with_cascade(&config)
            .await
            .map_err(|e| invalid(format!("open the ingested corpus: {e:#}")))?;
        let artifact = ArtifactRef::new(ingest.artifact_id.as_str(), BRANCH)
            .map_err(|e| invalid(e.to_string()))?;
        let now = storage
            .get_artifact(&artifact)
            .await
            .map_err(|e| invalid(format!("read the ingested artifact: {e}")))?
            .latest_version;
        let vector = match (&self.decl.vector, &self.route) {
            (Some(_), Some(route)) => {
                let dim =
                    dim.ok_or_else(|| invalid("the ingested corpus holds no vector width"))?;
                let runtime = hylla_ingest::resolve_content_embedding_runtime(&cascade, &dim)
                    .map_err(|e| invalid(format!("resolve the embedding route: {e}")))?;
                let declared = hylla_config::resolve_vector_search(&cascade)
                    .map_err(|e| invalid(format!("search.vector: {e}")))?;
                let mode = match declared.mode {
                    hylla_config::VectorSearchDeclaration::Exact => VectorSearchMode::Exact,
                    hylla_config::VectorSearchDeclaration::Approximate { candidates, .. } => {
                        VectorSearchMode::Approximate { candidates }
                    }
                };
                Some(VectorRoute {
                    runtime,
                    mode,
                    record: RouteRecord {
                        path: route.record.path.clone(),
                        sha256: route.record.sha256.clone(),
                        model: route.model.clone(),
                        embedding_dimension: route.dimension,
                        vector_search: match mode {
                            VectorSearchMode::Exact => "exact".to_owned(),
                            VectorSearchMode::Approximate { candidates } => {
                                format!("approximate, {candidates} candidates")
                            }
                        },
                    },
                })
            }
            _ => None,
        };
        let route = self.route.as_ref().map(|r| RouteRecord {
            path: r.record.path.clone(),
            sha256: r.record.sha256.clone(),
            model: r.model.clone(),
            embedding_dimension: r.dimension,
            vector_search: vector.as_ref().map_or_else(
                || "not asked".to_owned(),
                |v| v.record.vector_search.clone(),
            ),
        });
        Ok(IngestedCorpus {
            _scratch: scratch,
            decl: self.decl.clone(),
            storage,
            scope: Scope::Artifact(artifact),
            now,
            vector,
            route,
            blend: shipped_blend_weights()?,
            corpus_commit,
            ingest: ingest_report,
            docs: docs.keys().cloned().collect(),
            document_of: HashMap::new(),
        })
    }
}

/// The route the vector part embeds queries through, and the search mode it declares.
struct VectorRoute {
    runtime: hylla_ingest::embedding::ContentEmbeddingRuntime,
    mode: VectorSearchMode,
    record: RouteRecord,
}

/// A corpus Hylla's ingest built, ready to rank queries under any weights.
pub(crate) struct IngestedCorpus {
    _scratch: Scratch,
    decl: FusionDecl,
    storage: SqliteStorage,
    scope: Scope,
    now: Snapshot,
    vector: Option<VectorRoute>,
    route: Option<RouteRecord>,
    blend: hylla_search::BlendWeights,
    corpus_commit: String,
    ingest: serde_json::Value,
    docs: HashSet<String>,
    document_of: HashMap<NodeId, Option<String>>,
}

impl IngestedCorpus {
    /// Each query's embedding, when the vector part is asked: computed once, so every
    /// weight setting ranks the same inputs.
    pub(crate) async fn embed(
        &self,
        queries: &[Query],
    ) -> Result<HashMap<String, Vec<f32>>, BenchError> {
        let Some(vector) = &self.vector else {
            return Ok(HashMap::new());
        };
        let embedder = vector.runtime.embedder();
        embed_each(queries, |texts| async move {
            embedder
                .embed(&texts)
                .await
                .map_err(|e| invalid(format!("embed the queries: {e}")))
        })
        .await
    }

    /// Ranks every query's documents under `weights`.
    pub(crate) async fn rank(
        &mut self,
        queries: &[Query],
        vectors: &HashMap<String, Vec<f32>>,
        weights: &Weights,
        depth: usize,
    ) -> Result<(HashMap<String, Vec<Hit>>, BTreeMap<String, QueryReport>), BenchError> {
        weights.check()?;
        let k = NonZeroU32::new(self.decl.k).expect("checked in from_decl");
        let mut out = HashMap::new();
        let mut reports = BTreeMap::new();
        for query in queries {
            let vector = match &self.vector {
                Some(route) => Some(hylla_search::VectorLeg {
                    embedding: vectors
                        .get(&query.id)
                        .ok_or_else(|| invalid(format!("no embedding for query {}", query.id)))?
                        .clone(),
                    mode: route.mode,
                }),
                None => None,
            };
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
                &self.storage,
                hylla_search::HybridQuery {
                    scope: self.scope.clone(),
                    at: SnapshotPredicate::At(self.now),
                    now: self.now,
                    keyword: Some(hylla_search::KeywordLeg {
                        query: SearchQuery {
                            query: query.text.clone(),
                            ..Default::default()
                        },
                    }),
                    vector,
                    graph,
                    fusion: weights.fusion(),
                    k,
                    min_score: None,
                },
                &self.blend,
                |_| true,
            )
            .await
            .map_err(|e| invalid(format!("query {}: {e}", query.id)))?;

            let mut hits: Vec<Hit> = Vec::new();
            let mut seen = HashSet::new();
            let mut served = Vec::with_capacity(result.hits.len());
            for fused in &result.hits {
                let document = self.document(&fused.hit.id).await?;
                if let Some(doc) = &document
                    && hits.len() < depth
                    && seen.insert(doc.clone())
                {
                    hits.push(Hit {
                        doc: doc.clone(),
                        rank: hits.len() + 1,
                        score: f64::from(fused.hit.score),
                    });
                }
                served.push(ServedNode {
                    id: fused.hit.id.to_string(),
                    document,
                    score: fused.hit.score,
                    keyword: fused.legs.keyword,
                    vector: fused.legs.vector,
                    graph: fused.legs.graph,
                });
            }
            let without = served.iter().filter(|s| s.document.is_none()).count();
            reports.insert(
                query.id.clone(),
                QueryReport {
                    keyword_retrieved: result.keyword.map(|r| r.retrieved),
                    vector_retrieved: result.vector.map(|r| r.retrieved),
                    graph_nodes: result.graph.as_ref().map(|g| g.nodes.len()),
                    nodes: result.hits.len(),
                    past_k: result.elided,
                    nodes_without_document: without,
                    documents: hits.len(),
                    served,
                },
            );
            out.insert(query.id.clone(), hits);
        }
        Ok((out, reports))
    }

    /// The corpus file `id` sits in, or `None` for a node no file holds.
    async fn document(&mut self, id: &NodeId) -> Result<Option<String>, BenchError> {
        if let Some(found) = self.document_of.get(id) {
            return Ok(found.clone());
        }
        let node = self
            .storage
            .get_node(&self.scope, id)
            .await
            .map_err(|e| invalid(format!("read node {id}: {e}")))?;
        let doc = node
            .core
            .locator
            .map(|l| l.file_path.into_string())
            .filter(|p| self.docs.contains(p));
        self.document_of.insert(id.clone(), doc.clone());
        Ok(doc)
    }

    pub(crate) fn report(
        &self,
        queries: BTreeMap<String, QueryReport>,
        grid: Option<InputRecord>,
    ) -> FusionReport {
        FusionReport {
            corpus_commit: self.corpus_commit.clone(),
            ingest: self.ingest.clone(),
            route: self.route.clone(),
            blend_defaults_sha256: sha256_hex(hylla_config::WEIGHTS_DEFAULTS_TOML.as_bytes()),
            grid,
            queries,
        }
    }
}

/// Embeds every query's text in one call and keys each vector by its own query's id.
/// A vector handed to the wrong query would still rank — against the wrong question.
async fn embed_each<'q, F, Fut>(
    queries: &'q [Query],
    embed: F,
) -> Result<HashMap<String, Vec<f32>>, BenchError>
where
    F: FnOnce(Vec<&'q str>) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<Vec<f32>>, BenchError>>,
{
    let embedded = embed(queries.iter().map(|q| q.text.as_str()).collect()).await?;
    if embedded.len() != queries.len() {
        return Err(invalid(format!(
            "the route returned {} vectors for {} queries",
            embedded.len(),
            queries.len()
        )));
    }
    Ok(queries.iter().map(|q| q.id.clone()).zip(embedded).collect())
}

pub(crate) fn runtime() -> Result<tokio::runtime::Runtime, BenchError> {
    // Multi-threaded: the ingest drives language servers and embedding requests
    // concurrently, as it does under `hylla`.
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| invalid(format!("start the query runtime: {e}")))
}

fn werr(path: &Path) -> impl FnOnce(std::io::Error) -> BenchError + '_ {
    move |source| BenchError::Write {
        path: path.to_path_buf(),
        source,
    }
}

/// A directory this run owns, removed when the run ends however it ends.
struct Scratch {
    path: Utf8PathBuf,
}

impl Scratch {
    fn new() -> Result<Self, BenchError> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("hylla-bench-fusion-{}-{nanos}", std::process::id()));
        // create_dir, not create_dir_all: an existing directory is someone else's.
        std::fs::create_dir(&dir).map_err(werr(&dir))?;
        let path = Utf8PathBuf::from_path_buf(dir)
            .map_err(|p| invalid(format!("scratch dir {} is not UTF-8", p.display())))?;
        Ok(Self { path })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Nothing can be reported from a destructor; a leftover temp dir is the
        // operating system's to reclaim.
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Refuses a run while any `HYLLA_`-prefixed variable is set. The manifest records the
/// route file as the run's whole declaration, so a variable a reader would expect to
/// apply must not be present to cast doubt on it. `set` is the prefixed names only, so
/// no value ever reaches the message.
fn refuse_ambient_config(set: Vec<String>) -> Result<(), BenchError> {
    if set.is_empty() {
        return Ok(());
    }
    Err(invalid(format!(
        "the environment sets {}, which would override the declared route; unset {} \
         and declare the setting in the route file",
        set.join(", "),
        if set.len() == 1 { "it" } else { "them" }
    )))
}

/// Refuses a run whose resolved state could land outside its scratch dir — a route's
/// `storage` row would otherwise send the benchmark's writes into a real install.
async fn confine(
    config: &hylla_cli::cmd::common::HostEnv,
    scratch: &Utf8Path,
) -> Result<(), BenchError> {
    let dirs = hylla_cli::cmd::common::resolve_dirs(config)
        .await
        .map_err(|e| invalid(format!("resolve data dirs: {e:#}")))?;
    for (what, path) in [
        ("data dir", &dirs.root.path),
        ("corpus db", &dirs.corpus_db.path),
        ("settings db", &dirs.settings_db.path),
    ] {
        if !path.starts_with(scratch) {
            return Err(invalid(format!(
                "the {what} resolves to {path}, outside the run's scratch dir {scratch}"
            )));
        }
    }
    Ok(())
}

/// `git init` + one commit of everything, under a fixed identity and date so the
/// commit id depends on the corpus bytes alone. The user's git config is not read.
fn commit_all(repo: &Utf8Path) -> Result<String, BenchError> {
    let git = |args: &[&str]| -> Result<String, BenchError> {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo.as_std_path())
            .args([
                "-c",
                "init.defaultBranch=main",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "hylla-bench")
            .env("GIT_AUTHOR_EMAIL", "bench@hylla.invalid")
            .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
            .env("GIT_COMMITTER_NAME", "hylla-bench")
            .env("GIT_COMMITTER_EMAIL", "bench@hylla.invalid")
            .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
            .output()
            .map_err(|e| invalid(format!("spawn git: {e}")))?;
        if !out.status.success() {
            return Err(invalid(format!(
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    git(&["init", "-q"])?;
    git(&["add", "-A"])?;
    git(&["commit", "-q", "-m", "benchmark corpus"])?;
    git(&["rev-parse", "HEAD"])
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

#[cfg(test)]
mod tests {
    use super::*;

    fn query(id: &str, text: &str) -> Query {
        Query {
            id: id.to_owned(),
            text: text.to_owned(),
        }
    }

    /// A stand-in route whose vector names the text it was asked for, so a vector
    /// keyed to another query's id shows.
    fn by_text(text: &str) -> Vec<f32> {
        text.bytes().map(f32::from).collect()
    }

    #[test]
    fn each_query_is_keyed_to_the_vector_of_its_own_text() {
        let queries = [
            query("q1", "alpha"),
            query("q2", "beta"),
            query("q3", "gamma"),
        ];
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        let vectors = rt
            .block_on(embed_each(&queries, |texts| async move {
                Ok(texts.iter().map(|t| by_text(t)).collect())
            }))
            .expect("embedded");
        assert_eq!(vectors.len(), 3);
        for q in &queries {
            assert_eq!(vectors[&q.id], by_text(&q.text), "{}", q.id);
        }

        let short = rt.block_on(embed_each(&queries, |_| async move {
            Ok(vec![by_text("alpha")])
        }));
        assert!(
            matches!(&short, Err(BenchError::Fusion { reason }) if reason.contains("1 vectors for 3 queries")),
            "{short:?}"
        );
    }

    #[test]
    fn an_ambient_hylla_variable_is_refused_by_name() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        refuse_ambient_config(Vec::new()).expect("no HYLLA_ variable");
        let err = refuse_ambient_config(names(&["HYLLA_DATA_DIR", "HYLLA_SPLIT__MAX_CHARS"]))
            .unwrap_err();
        assert!(
            matches!(&err, BenchError::Fusion { reason }
                if reason.contains("HYLLA_DATA_DIR, HYLLA_SPLIT__MAX_CHARS") && reason.contains("unset them")),
            "{err:?}"
        );
        let err = refuse_ambient_config(names(&["HYLLA_DATA_DIR"])).unwrap_err();
        assert!(
            matches!(&err, BenchError::Fusion { reason } if reason.contains("unset it")),
            "{err:?}"
        );
    }
}
