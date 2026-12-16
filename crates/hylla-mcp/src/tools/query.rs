//! `hylla_query` — one query mixing keyword, vector and graph neighbourhood —
//! and the orch-only `hylla_settings_query_get` / `hylla_settings_query_set`
//! that declare its defaults.
//!
//! `hylla_query` is one round trip: each part is optional and declared
//! in the request, every asked part is returned, and the caller weights the parts
//! to rank. Weights, `k` and the graph bounds default to DECLARED values —
//! shipped definitions a settings.db row overrides — and the answer lists every
//! value it ran with and where it came from. They are declared defaults, not
//! tuned ones: no golden query set has measured them yet.
//!
//! The pipeline is [`hylla_search::hybrid`], through [`hylla_search::mixed_search`]
//! when a vector part is asked: a vector part that cannot run is dropped and the
//! answer is marked limited, never failed whole. This module resolves authority
//! and declarations, and projects the answer through
//! the caller's scope binding — hidden nodes are refused BEFORE ranking, so a
//! hidden hit never takes a served position, and every cut is counted. It reads
//! only: unlike `hylla_search`, it records no activation.

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::link::{NavDirection, SubgraphDto, project_subgraph, read_at};
use super::search::{LimitedDto, ToolError, VectorRefusal, parse_node_id, visible};
use crate::HyllaServer;
use crate::query_settings::{self, DeclaredValue, Resolved};

/// The keyword part: full-text match over names and content.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeywordPart {
    /// Free text. A qualified reference (`pkg.Foo`) matches the identifier `Foo`.
    pub text: String,
    /// Indexed fields to match; empty = the index's default fields.
    #[serde(default)]
    pub fields: Vec<String>,
    /// Keep only this node kind (exact match). Without it, a search leaves out the background
    /// kinds (lock file and package nodes); name their kind to find them.
    #[serde(default)]
    pub kind: Option<String>,
    /// Keep only this language.
    #[serde(default)]
    pub language: Option<String>,
}

/// The vector part: nearest neighbours by meaning.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VectorPart {
    /// Text to embed. Omit to reuse `keyword.text`.
    #[serde(default)]
    pub text: Option<String>,
}

/// The graph part: the neighbourhood of seed nodes, scored by hop distance.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphPart {
    /// Start from these node ids. Omit to start from the top text hits.
    #[serde(default)]
    pub seeds: Vec<String>,
    /// How many top text hits seed the walk when `seeds` is empty. Omit for the
    /// declared `query.graph.seed_count`.
    #[serde(default)]
    pub seed_count: Option<u32>,
    /// `out` (default), `in` or `both`.
    #[serde(default)]
    pub direction: NavDirection,
    /// Follow only these edge kinds; empty follows every edge.
    #[serde(default)]
    pub edge_kinds: Vec<String>,
    /// Hops from a seed. Omit for the declared `query.graph.max_hops`.
    #[serde(default)]
    pub max_hops: Option<u32>,
    /// Most nodes walked. Omit for the declared `query.graph.max_nodes`.
    #[serde(default)]
    pub max_nodes: Option<u32>,
    /// Walk the background kinds (package and lock file nodes) too. Off by
    /// default: the walk leaves them out, spends no limit on them, runs no
    /// path through them, and counts them in `cuts.packages_left_out`. A
    /// keyword `kind` that names their kind, or a seed that is one, keeps
    /// them for the whole walk, from every seed.
    #[serde(default)]
    pub include_packages: bool,
}

/// Per-query weights, each from 0 to 1. Omitted = the declared value.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeightsPart {
    /// Keyword part's weight.
    #[serde(default)]
    pub keyword: Option<f64>,
    /// Vector part's weight.
    #[serde(default)]
    pub vector: Option<f64>,
    /// Graph part's weight.
    #[serde(default)]
    pub graph: Option<f64>,
    /// Share of graph score each hop keeps.
    #[serde(default)]
    pub graph_hop_decay: Option<f64>,
}

/// Wire params for `hylla_query`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryParams {
    /// The artifact every part reads.
    pub artifact_id: String,
    /// Its branch.
    pub branch: String,
    /// The snapshot every part reads AS OF. Omit for the latest this caller may
    /// read. A vector part needs the latest: the vector index is HEAD-only.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Keyword part.
    #[serde(default)]
    pub keyword: Option<KeywordPart>,
    /// Vector part.
    #[serde(default)]
    pub vector: Option<VectorPart>,
    /// Graph part.
    #[serde(default)]
    pub graph: Option<GraphPart>,
    /// Part weights.
    #[serde(default)]
    pub weights: Option<WeightsPart>,
    /// Hits served. Omit for the declared `query.k`.
    #[serde(default)]
    pub k: Option<u32>,
    /// Drop hits scoring below this; the count is reported.
    #[serde(default)]
    pub min_score: Option<f32>,
}

/// What each part scored a hit before fusion, on the shared range. Absent = that
/// part did not return it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PartScoresDto {
    /// Keyword part.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyword: Option<f32>,
    /// Vector part.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vector: Option<f32>,
    /// Graph part.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph: Option<f32>,
}

/// One served hit.
#[derive(Debug, Serialize, JsonSchema)]
pub struct QueryHitDto {
    /// Node id.
    pub id: String,
    /// Structural kind.
    pub kind: String,
    /// Display name.
    pub name: String,
    /// Language, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Final ranked score.
    pub score: f32,
    /// Each part's score before fusion, for re-weighting on the caller's side.
    pub parts: PartScoresDto,
    /// True when the name IS the keyword text (or its last qualified segment):
    /// ranked above every scored hit.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exact_match: bool,
    /// Hops from the nearest graph seed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph_depth: Option<u32>,
    /// True when exploration placed this hit rather than its score.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explored: Option<bool>,
}

/// What one retrieval part saw.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PartReportDto {
    /// Candidates retrieved.
    pub retrieved: usize,
    /// The depth retrieved to.
    pub depth: usize,
    /// More candidates may exist past `depth`.
    pub truncated: bool,
}

/// Every cut between the parts' candidates and the served hits.
#[derive(Debug, Serialize, JsonSchema)]
pub struct QueryCutsDto {
    /// Candidates the scope binding hides.
    pub hidden_by_scope: usize,
    /// Candidates below `min_score`.
    pub below_min_score: usize,
    /// Candidates past `k`.
    pub past_k: usize,
    /// Background nodes (package and lock file nodes) the graph part's walk
    /// met and left out, because nothing asked for them
    /// (`graph.include_packages`, a keyword `kind` that names their kind, or
    /// a seed that is one). At least this many: a capped hub's unread edges are
    /// not counted.
    pub packages_left_out: usize,
}

/// `hylla_query` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct QueryOutput {
    /// Served hits, best first.
    pub items: Vec<QueryHitDto>,
    /// The graph part's whole walk — nodes AND edges — when asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph: Option<SubgraphDto>,
    /// Where the graph walk started (visible seeds only).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub seeds: Vec<String>,
    /// The keyword part, when asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyword: Option<PartReportDto>,
    /// The vector part, when asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vector: Option<PartReportDto>,
    /// What was cut, and why.
    pub cuts: QueryCutsDto,
    /// True when the declared approximate vector index answered: its hits may
    /// miss true neighbours.
    pub approximate: bool,
    /// The snapshot every part read.
    pub read_at: i64,
    /// Set when the vector part could not run: the query ran without it, and
    /// this says why. Omitted otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limited: Option<LimitedDto>,
    /// Every weight and bound this query ran with, and where each came from.
    pub declared: Vec<DeclaredValue>,
}

/// Wire params for `hylla_settings_query_get`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuerySettingsGetParams {}

/// Wire params for `hylla_settings_query_set`.
///
/// Set and reset share ONE required field so every schema-valid call has a
/// meaning: two optional fields admit "neither" and "both", which only the
/// handler could refuse, and the top-level `oneOf` that would forbid them is
/// rejected by Claude's tool-schema check.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(transform = require_value)]
pub struct QuerySettingsSetParams {
    /// A `query.*` key, as `hylla_settings_query_get` lists them.
    pub key: String,
    /// The new value, or `null` to reset to the shipped default. Required.
    #[serde(deserialize_with = "Option::deserialize")]
    pub value: Option<serde_json::Number>,
}

/// Lists `value` as required while keeping `null` in its type: `null` is the
/// reset, and an omitted key is refused rather than read as one.
fn require_value(schema: &mut schemars::Schema) {
    let value = Value::from("value");
    if let Some(Value::Array(required)) = schema.get_mut("required") {
        required.push(value);
    } else {
        schema.insert("required".to_owned(), Value::Array(vec![value]));
    }
}

/// `hylla_settings_query_{get,set}` output: every query setting, its value, and
/// whether it is the default or changed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct QuerySettingsOutput {
    /// Every key, in declaration order.
    pub values: Vec<DeclaredValue>,
}

#[tool_router(router = query_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// One composable keyword + vector + graph query.
    #[tool(
        name = "hylla_query",
        description = "One query mixing keyword, vector and graph parts; ask for any of them. \
                       Every asked part is returned: ranked items, plus the graph part's nodes \
                       AND edges. weights (0..1 per part) rank the fused result; each item also \
                       carries every part's own score so you can re-weight. Omitted weights, k \
                       and graph bounds use declared settings, listed in `declared` — defaults, \
                       not tuned values. No version_pin = latest; a vector part needs the \
                       latest, and is refused over an artifact ingested structural-only (no \
                       embeddings, no summaries). When the vector part cannot run (the model \
                       server is down, no usable embedding declaration, or the store holds no \
                       embeddings), the query runs without it and sets `limited` with its \
                       `kind` and cause; with no keyword part, its text runs as one. Vector search is exact unless the operator \
                       declared the approximate index. Every cut is counted in `cuts` and in each part's \
                       `truncated`. The graph part seeds from the top text hits unless `seeds` \
                       is given; direction defaults to out. The graph part leaves the background \
                       kinds (package and lock file nodes) out unless graph.include_packages \
                       is true, and counts them in cuts.packages_left_out. Records no activation."
    )]
    async fn hylla_query_tool(
        &self,
        Parameters(params): Parameters<QueryParams>,
    ) -> Result<Json<QueryOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_query")?;
        self.run_query(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists every query setting with its value and source (orch-only).
    #[tool(
        name = "hylla_settings_query_get",
        description = "Orch-only: lists every hylla_query setting (weights, k, graph bounds) \
                       with its value and whether it is the shipped default or changed."
    )]
    async fn hylla_settings_query_get_tool(
        &self,
        Parameters(QuerySettingsGetParams {}): Parameters<QuerySettingsGetParams>,
    ) -> Result<Json<QuerySettingsOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_query_get")?;
        let db = self.settings_db().map_err(rmcp::ErrorData::from)?;
        let values = query_settings::resolve(Some(db))
            .await
            .map_err(|e| rmcp::ErrorData::from(ToolError::from(e)))?;
        Ok(Json(QuerySettingsOutput { values }))
    }

    /// Declares, or resets, one query setting (orch-only).
    #[tool(
        name = "hylla_settings_query_set",
        description = "Orch-only: sets one hylla_query setting (a `query.*` key) to a value in \
                       its domain; `value: null` resets it to the shipped default. Refuses an unknown key \
                       or an out-of-domain value before writing."
    )]
    async fn hylla_settings_query_set_tool(
        &self,
        Parameters(params): Parameters<QuerySettingsSetParams>,
    ) -> Result<Json<QuerySettingsOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_query_set")?;
        let db = self.settings_db().map_err(rmcp::ErrorData::from)?;
        self.set_query_setting(db, params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    async fn set_query_setting(
        &self,
        db: &hylla_settings::SettingsDb,
        params: QuerySettingsSetParams,
    ) -> Result<QuerySettingsOutput, ToolError> {
        match params.value {
            Some(number) => {
                let value = Value::Number(number);
                query_settings::validate(&params.key, &value)?;
                db.setting_set(&params.key, &value)
                    .await
                    .map_err(query_settings::QuerySettingError::from)?;
            }
            None => {
                query_settings::known(&params.key)?;
                db.setting_delete(&params.key)
                    .await
                    .map_err(query_settings::QuerySettingError::from)?;
            }
        }
        Ok(QuerySettingsOutput {
            values: query_settings::resolve(Some(db)).await?,
        })
    }

    pub(crate) async fn run_query(&self, params: QueryParams) -> Result<QueryOutput, ToolError> {
        if params.keyword.is_none() && params.vector.is_none() && params.graph.is_none() {
            return Err(ToolError::QueryInvalid {
                reason: "ask for at least one of `keyword`, `vector` or `graph`",
            });
        }
        let mut declared = Resolved::new(query_settings::resolve(self.settings.as_ref()).await?);
        apply_overrides(&mut declared, &params)?;

        let artifact_id = params.artifact_id.clone();
        let branch = params.branch.clone();
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                None,
            )
            .await?;
        let now = match bounded.at {
            hylla_model::SnapshotPredicate::At(snap) => snap,
            other => unreachable!("resolve_bounded_read always yields At(_): {other:?}"),
        };
        let scope = hylla_model::Scope::Artifact(bounded.artifact_ref.clone());

        // The vector part's text and checks; its embed runs in the core, which
        // drops the part and marks the answer when it cannot run.
        let meaning = match &params.vector {
            Some(part) => {
                if !self.reads_head(artifact_id, branch, &bounded).await? {
                    return Err(ToolError::VectorModeUnsupported {
                        refusal: VectorRefusal::VersionPin,
                    });
                }
                let text = part
                    .text
                    .as_deref()
                    .or(params.keyword.as_ref().map(|k| k.text.as_str()))
                    .ok_or(ToolError::QueryInvalid {
                        reason: "the vector part needs `vector.text` or a keyword part to reuse",
                    })?
                    .to_owned();
                // Before the query embed, which the caller pays for.
                self.refuse_structural_only(&bounded.artifact_ref).await?;
                Some(hylla_search::MeaningHalf {
                    text,
                    mode: self.vector_search(),
                })
            }
            None => None,
        };

        let keyword = params.keyword.map(|part| hylla_search::KeywordLeg {
            query: hylla_model::SearchQuery {
                query: part.text,
                fields: part.fields.into_iter().map(Into::into).collect(),
                kind: part.kind.map(Into::into),
                language: part.language.map(Into::into),
                ..Default::default()
            },
        });

        let graph = match params.graph {
            Some(part) => {
                let seeds = if part.seeds.is_empty() {
                    hylla_search::GraphSeeds::TopHits(declared.count("query.graph.seed_count"))
                } else {
                    hylla_search::GraphSeeds::Nodes(
                        part.seeds.into_iter().map(parse_node_id).collect(),
                    )
                };
                Some(hylla_search::GraphLeg {
                    seeds,
                    bounds: hylla_search::analytics::TraversalBounds {
                        direction: part.direction.into(),
                        edge_kinds: part.edge_kinds,
                        max_hops: declared.count("query.graph.max_hops"),
                        max_nodes: declared.count("query.graph.max_nodes"),
                        max_edges_per_node: hylla_search::analytics::WIDE_EDGE_CAP,
                    },
                    include_packages: part.include_packages,
                })
            }
            None => None,
        };

        let fusion = hylla_search::FusionWeights {
            keyword: declared.unit("query.weights.keyword"),
            vector: declared.unit("query.weights.vector"),
            graph: declared.unit("query.weights.graph"),
            graph_hop_decay: declared.unit("query.weights.graph_hop_decay"),
        };
        let k = declared.count("query.k");
        let blend = self.blend_weights();
        let scope_binding = self.scope();
        let query = hylla_search::HybridQuery {
            scope,
            at: bounded.at,
            now,
            keyword,
            vector: None,
            graph,
            fusion,
            k,
            min_score: params.min_score,
        };
        let admit = |hit: &hylla_model::SearchHit| {
            visible(scope_binding, hit.kind.as_str(), hit.language.as_deref())
        };
        let (result, limited) = match meaning {
            Some(meaning) => {
                let answer = hylla_search::mixed_search(
                    self.storage(),
                    &self.query_embedder(),
                    query,
                    meaning,
                    &blend,
                    admit,
                )
                .await?;
                self.ensure_same_publication(&bounded).await?;
                (answer.result, answer.limited)
            }
            None => (
                hylla_search::hybrid(self.storage(), query, &blend, admit).await?,
                None,
            ),
        };

        let graph = result
            .graph
            .as_ref()
            .map(|walk| project_subgraph(scope_binding, walk))
            .transpose()?;
        let seeds = result
            .graph
            .as_ref()
            .map(|walk| {
                walk.nodes
                    .iter()
                    .filter(|n| {
                        result.seeds.contains(&n.id) && visible(scope_binding, &n.kind, None)
                    })
                    .map(|n| n.id.to_string())
                    .collect()
            })
            .unwrap_or_default();
        let items = result
            .hits
            .into_iter()
            .map(|fused| QueryHitDto {
                id: fused.hit.id.to_string(),
                kind: fused.hit.kind.to_string(),
                name: fused.hit.name.to_string(),
                language: fused.hit.language.map(|l| l.to_string()),
                score: fused.hit.score,
                parts: PartScoresDto {
                    keyword: fused.legs.keyword,
                    vector: fused.legs.vector,
                    graph: fused.legs.graph,
                },
                exact_match: !fused.hit.match_tier.is_blended(),
                graph_depth: fused.graph_depth,
                explored: fused.hit.explored,
            })
            .collect();
        let part = |r: hylla_search::LegReport| PartReportDto {
            retrieved: r.retrieved,
            depth: r.depth,
            truncated: r.truncated,
        };
        Ok(QueryOutput {
            items,
            graph,
            seeds,
            keyword: result.keyword.map(part),
            vector: result.vector.map(part),
            cuts: QueryCutsDto {
                hidden_by_scope: result.filtered,
                below_min_score: result.below_min_score,
                past_k: result.elided,
                packages_left_out: result
                    .graph
                    .as_ref()
                    .map_or(0, |walk| walk.truncation.left_out),
            },
            approximate: result.approximate,
            read_at: read_at(bounded.at),
            declared: declared.report(),
            limited: limited.map(LimitedDto::from),
        })
    }
}

/// Folds the query's own values over the declared ones, each checked against the
/// same domain a stored row is.
fn apply_overrides(declared: &mut Resolved, params: &QueryParams) -> Result<(), ToolError> {
    let mut set = |key: &str, value: Option<Value>| match value {
        Some(v) => declared.override_with(key, v),
        None => Ok(()),
    };
    set("query.k", params.k.map(Value::from))?;
    if let Some(w) = &params.weights {
        set("query.weights.keyword", w.keyword.map(Value::from))?;
        set("query.weights.vector", w.vector.map(Value::from))?;
        set("query.weights.graph", w.graph.map(Value::from))?;
        set(
            "query.weights.graph_hop_decay",
            w.graph_hop_decay.map(Value::from),
        )?;
    }
    if let Some(g) = &params.graph {
        set("query.graph.seed_count", g.seed_count.map(Value::from))?;
        set("query.graph.max_hops", g.max_hops.map(Value::from))?;
        set("query.graph.max_nodes", g.max_nodes.map(Value::from))?;
    }
    Ok(())
}

impl HyllaServer {
    /// The rank blend's resolved tuning, as `hylla_search` takes it.
    pub(crate) fn blend_weights(&self) -> hylla_search::BlendWeights {
        let w = self.weights();
        hylla_search::BlendWeights {
            veracity_weight: w.veracity_weight.value,
            activation_weight: w.activation_weight.value,
            ucb_c: w.ucb_c.value,
            decay_half_life_snapshots: w.decay_half_life_snapshots.value,
            decay_floor: w.decay_floor.value,
            base_scale: w.base_scale.value,
            relevance_half_saturation: w.relevance_half_saturation.value,
            explore_tail_fraction: w.explore_tail_fraction.value,
            retrieve_depth: w.retrieve_depth.value,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        Scope, Snapshot, SnapshotWindow,
    };
    use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite};
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;
    use crate::ScopeBinding;
    use crate::query_settings::ValueSource;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-query-fixture", "main").unwrap()
    }

    fn node(segment: &str, kind: &str, name: &str, snap: i64) -> Node {
        let a = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&a).segment(segment).build(),
                scope: Scope::Artifact(a),
                kind: kind.into(),
                name: name.into(),
                locator: None,
                content: Some(format!("{name} body")),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(snap).unwrap()),
            enrichment: None,
        }
    }

    fn calls(from: &Node, to: &Node) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope: Scope::Artifact(artifact()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: from.version,
        }
    }

    /// `parse_tokens` matches the text and calls `next_char` through a hidden
    /// `code.Class` helper; `run` calls `parse_tokens`; `meaning` shares no text
    /// but carries the embedding the test embedder returns for every query.
    struct Fixture {
        storage: SqliteStorage,
        parser: Node,
        caller: Node,
        helper: Node,
    }

    async fn fixture() -> Fixture {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .expect("dim");
        storage.ensure_schema().await.expect("schema");
        storage.ensure_search_schema().await.expect("search schema");
        let parser = node("parser.rs", "code.Function", "parse_tokens", 1);
        let helper = node("helper.rs", "code.Class", "Helper", 1);
        let lexer = node("lexer.rs", "code.Function", "next_char", 1);
        let caller = node("main.rs", "code.Function", "run", 1);
        let meaning = node("meaning.rs", "code.Function", "tokenize_input", 1);
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: Vec::new(),
                edges: vec![
                    calls(&parser, &helper),
                    calls(&helper, &lexer),
                    calls(&caller, &parser),
                ],
                nodes: vec![
                    parser.clone(),
                    helper.clone(),
                    lexer,
                    caller.clone(),
                    meaning.clone(),
                ],
            })
            .await
            .expect("apply");
        hylla_search::vector::apply_embedding_outcomes(
            &storage,
            &Scope::Artifact(artifact()),
            vec![EmbeddingWrite {
                node_id: meaning.core.id.clone(),
                facet: EmbeddingFacet::Content,
                expected_snapshot_start: meaning.version.snapshot_start,
                expected_content_fingerprint: meaning.core.content_fingerprint(),
                outcome: EmbeddingOutcome::Embedded(crate::testing::expected_vector()),
            }],
        )
        .await
        .expect("embed");
        Fixture {
            storage,
            parser,
            caller,
            helper,
        }
    }

    fn server(f: &Fixture, binding: ScopeBinding) -> HyllaServer {
        HyllaServer::new(binding, Arc::new(f.storage.clone()))
    }

    fn params(value: serde_json::Value) -> QueryParams {
        let mut base = json!({
            "artifact_id": artifact().artifact_id.to_string(),
            "branch": "main",
        });
        base.as_object_mut()
            .unwrap()
            .extend(value.as_object().unwrap().clone());
        serde_json::from_value(base).expect("wire params")
    }

    fn names(out: &QueryOutput) -> Vec<String> {
        out.items.iter().map(|i| i.name.clone()).collect()
    }

    /// A vector part over an artifact labelled structural-only
    /// is refused rather than answered empty; the keyword part alone still
    /// answers over the same artifact.
    #[tokio::test]
    async fn a_vector_part_over_a_structural_only_artifact_is_refused() {
        let f = fixture().await;
        hylla_storage::Storage::upsert_artifact(
            &f.storage,
            &artifact(),
            &hylla_storage::ArtifactMeta {
                display_name: "structural".into(),
                latest_version: Snapshot::committed(1).unwrap(),
                split_label: None,
                structural_only: true,
            },
        )
        .await
        .expect("label the artifact");
        let s = server(&f, ScopeBinding::unrestricted());

        let err = s
            .run_query(params(json!({
                "keyword": {"text": "parse_tokens"},
                "vector": {},
            })))
            .await
            .expect_err("a vector part over a structural-only artifact refuses");
        assert!(
            matches!(err, ToolError::StructuralOnlyArtifact { .. }),
            "{err:?}"
        );
        let out = s
            .run_query(params(json!({"keyword": {"text": "parse_tokens"}})))
            .await
            .expect("the keyword part alone answers");
        assert_eq!(names(&out)[0], "parse_tokens");
    }

    /// A model that is down drops the vector part, never the whole query: the
    /// other parts answer and `limited` names the kind and cause. With no
    /// keyword part, the vector part's text runs as one.
    #[tokio::test]
    async fn a_vector_part_the_model_cannot_embed_is_dropped_and_marked_limited() {
        let f = fixture().await;
        let s = HyllaServer::with_ephemeral_gdd_wal(
            ScopeBinding::unrestricted(),
            Arc::new(f.storage.clone()),
            Ok(crate::testing::unreachable_runtime()),
        );
        for (case, request) in [
            (
                "keyword and vector",
                json!({"keyword": {"text": "parse_tokens"}, "vector": {}}),
            ),
            ("vector alone", json!({"vector": {"text": "parse_tokens"}})),
        ] {
            let out = s
                .run_query(params(request))
                .await
                .unwrap_or_else(|err| panic!("{case}: never failed whole: {err:?}"));
            assert_eq!(names(&out)[0], "parse_tokens", "{case}");
            assert!(out.vector.is_none(), "{case}: the vector part did not run");
            let limited = out.limited.as_ref().expect("limited");
            assert_eq!(limited.kind, "model-unreachable", "{case}");
            assert!(!limited.cause.is_empty(), "{case}");
        }
        let out = server(&f, ScopeBinding::unrestricted())
            .run_query(params(
                json!({"keyword": {"text": "parse_tokens"}, "vector": {}}),
            ))
            .await
            .expect("control: a working model");
        assert!(out.limited.is_none(), "control: {:?}", out.limited);
        assert!(out.vector.is_some(), "control: the vector part ran");
    }

    /// Keyword, vector and graph in ONE call. The text match, the
    /// meaning-only match and the graph neighbours all come back, each hit
    /// carrying every part's own score.
    #[tokio::test]
    async fn one_call_mixes_keyword_vector_and_graph() {
        let f = fixture().await;
        let out = server(&f, ScopeBinding::unrestricted())
            .run_query(params(json!({
                "keyword": {"text": "parse_tokens"},
                "vector": {},
                "graph": {"direction": "both", "seed_count": 1},
            })))
            .await
            .expect("query");

        let got = names(&out);
        assert_eq!(got[0], "parse_tokens", "the exact text match ranks first");
        for want in ["tokenize_input", "run", "Helper"] {
            assert!(
                got.contains(&want.to_string()),
                "{want} missing from {got:?}"
            );
        }
        let top = &out.items[0];
        assert!(top.exact_match);
        assert!(top.parts.keyword.is_some() && top.parts.graph.is_some());
        let meaning = out
            .items
            .iter()
            .find(|i| i.name == "tokenize_input")
            .unwrap();
        assert!(meaning.parts.vector.is_some() && meaning.parts.keyword.is_none());

        let graph = out.graph.as_ref().expect("graph part returned");
        assert_eq!(graph.edges.len(), 2, "both edges touching the seed");
        assert_eq!(out.seeds, vec![f.parser.core.id.to_string()]);
        assert!(!out.approximate, "exact is the absent-declaration default");
        assert!(
            out.declared
                .iter()
                .all(|d| d.source == ValueSource::Default || d.key == "query.graph.seed_count"),
            "{:?}",
            out.declared
        );
    }

    /// A hidden kind never takes a served position and never reaches the wire,
    /// and the count of what the scope hid is reported.
    #[tokio::test]
    async fn the_scope_binding_hides_before_ranking_and_counts_it() {
        let f = fixture().await;
        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_allow = Some(std::collections::HashSet::from([String::from(
            "code.Function",
        )]));
        let out = server(&f, binding)
            .run_query(params(json!({
                "keyword": {"text": "parse_tokens"},
                "graph": {"direction": "both", "seed_count": 1, "max_hops": 2},
            })))
            .await
            .expect("query");
        assert!(!names(&out).contains(&"Helper".to_string()));
        assert_eq!(out.cuts.hidden_by_scope, 1);
        let wire = serde_json::to_string(&out).expect("serialize");
        assert!(
            !wire.contains(f.helper.core.id.as_str()),
            "the hidden node's id must not reach the wire: {wire}"
        );
        let graph = out.graph.expect("graph");
        assert_eq!(
            graph.tunnels.len(),
            1,
            "next_char is reached through Helper"
        );
    }

    /// Weights and bounds come from settings.db when declared there, the query
    /// may override them, and every value says where it came from.
    #[tokio::test]
    async fn declared_settings_rank_the_query_and_are_reported() {
        let f = fixture().await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .setting_set("query.k", &json!(2))
            .await
            .expect("declare k");
        let server = server(&f, ScopeBinding::unrestricted()).with_settings(settings);

        let out = server
            .run_query(params(json!({
                "keyword": {"text": "parse_tokens"},
                "graph": {"direction": "both", "seed_count": 1},
                "weights": {"graph": 0.0},
            })))
            .await
            .expect("query");
        assert_eq!(out.items.len(), 2);
        assert_eq!(
            out.cuts.past_k, 1,
            "the third candidate was cut by k and said so"
        );
        let source = |key: &str| {
            out.declared
                .iter()
                .find(|d| d.key == key)
                .map(|d| d.source)
                .unwrap()
        };
        assert_eq!(source("query.k"), ValueSource::Changed);
        assert_eq!(source("query.weights.graph"), ValueSource::Query);
        assert_eq!(source("query.weights.keyword"), ValueSource::Default);
        assert_eq!(out.items[1].score, 0.0, "a zero-weight part ranks nothing");

        let refused = server
            .run_query(params(json!({
                "keyword": {"text": "parse_tokens"},
                "weights": {"keyword": 1.5},
            })))
            .await
            .expect_err("a weight above 1 is out of domain");
        assert!(matches!(refused, ToolError::QuerySetting(_)));
    }

    /// The vector index is HEAD-only: a vector part pinned behind HEAD is
    /// refused, never answered from HEAD; the keyword and graph parts honour the
    /// same pin.
    #[tokio::test]
    async fn a_vector_part_behind_head_is_refused_and_other_parts_honour_the_pin() {
        let f = fixture().await;
        let later = node("later.rs", "code.Function", "parse_tokens_v2", 2);
        let mut late_edge = calls(&later, &f.parser);
        late_edge.version = later.version;
        f.storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: Vec::new(),
                nodes: vec![later],
                edges: vec![late_edge],
            })
            .await
            .expect("band 2");
        let server = server(&f, ScopeBinding::unrestricted());

        let refused = server
            .run_query(params(json!({
                "version_pin": "snapshot:1000000",
                "keyword": {"text": "parse_tokens"},
                "vector": {},
            })))
            .await
            .expect_err("vector cannot honour a pin behind HEAD");
        assert!(matches!(
            refused,
            ToolError::VectorModeUnsupported {
                refusal: VectorRefusal::VersionPin
            }
        ));

        let pinned = server
            .run_query(params(json!({
                "version_pin": "snapshot:1000000",
                "keyword": {"text": "parse_tokens"},
                "graph": {"direction": "both", "seed_count": 1},
            })))
            .await
            .expect("keyword + graph at band 1");
        assert!(!names(&pinned).contains(&"parse_tokens_v2".to_string()));
        assert_eq!(pinned.read_at, Snapshot::committed(1).unwrap().value());

        let latest = server
            .run_query(params(json!({
                "keyword": {"text": "parse_tokens"},
                "graph": {"direction": "both", "seed_count": 1},
            })))
            .await
            .expect("no pin = latest");
        assert!(names(&latest).contains(&"parse_tokens_v2".to_string()));
        assert!(names(&latest).contains(&f.caller.core.name.to_string()));
    }

    async fn advance_graph(storage: &SqliteStorage) {
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: Vec::new(),
                nodes: vec![node("later.rs", "code.Function", "parse_tokens_v2", 2)],
                edges: Vec::new(),
            })
            .await
            .expect("store band 2 without publishing it");
    }

    async fn publish(storage: &SqliteStorage, latest_version: Snapshot) {
        hylla_storage::Storage::upsert_artifact(
            storage,
            &artifact(),
            &hylla_storage::ArtifactMeta {
                display_name: "query fixture".into(),
                latest_version,
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect("publish");
    }

    fn published_binding(launch: Snapshot) -> ScopeBinding {
        let mut binding =
            ScopeBinding::unrestricted().with_authority(Some(crate::authority::AuthorityBinding {
                artifact: artifact(),
                version_pin: crate::authority::VersionPin::Snapshot(launch),
                version_range: None,
                identity: None,
            }));
        binding.published_graph = true;
        binding
    }

    #[tokio::test]
    async fn unpublished_graph_refuses_vectors_before_embedding_but_not_keywords() {
        let f = fixture().await;
        let launch = Snapshot::committed(1).unwrap();
        publish(&f.storage, launch).await;
        let (runtime, requests) =
            crate::testing::loopback_runtime("query", crate::testing::dimension());
        let server = HyllaServer::with_ephemeral_gdd_wal(
            published_binding(launch),
            Arc::new(f.storage.clone()),
            Ok(runtime),
        );
        let request = || {
            params(json!({
                "version_pin": format!("snapshot:{}", launch.value()),
                "keyword": {"text": "parse_tokens"},
                "vector": {},
            }))
        };
        let answer = server
            .run_query(request())
            .await
            .expect("stable publication");
        assert!(answer.vector.is_some());
        assert_eq!(answer.read_at, launch.value());
        publish(&f.storage, Snapshot::committed(2).unwrap()).await;
        let ahead = server
            .run_query(request())
            .await
            .expect_err("the publication is ahead of the vector index");
        assert!(
            ahead.to_string().contains("an ingest is being stored"),
            "{ahead}"
        );
        publish(&f.storage, launch).await;
        advance_graph(&f.storage).await;
        let err = server
            .run_query(request())
            .await
            .expect_err("the vector index is ahead of the publication");
        assert!(
            err.to_string().contains("an ingest is being stored"),
            "{err}"
        );
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 1);
        let mut keyword = request();
        keyword.vector = None;
        let answer = server.run_query(keyword).await.expect("published keyword");
        assert_eq!(answer.read_at, launch.value());
        assert_eq!(names(&answer), vec!["parse_tokens"]);
    }

    #[tokio::test]
    async fn a_vector_query_refuses_a_graph_that_advances_during_embedding() {
        use hylla_test_support::fixture_server::{EmbeddingsReply, spawn_embeddings_server};

        for publish_during_embed in [false, true] {
            let f = fixture().await;
            let launch = Snapshot::committed(1).unwrap();
            publish(&f.storage, launch).await;
            let handle = tokio::runtime::Handle::current();
            let writer = f.storage.clone();
            // The model must not hold the store or runtime after the request returns.
            let write = std::sync::Mutex::new(Some((handle, writer)));
            let (base, requests) = spawn_embeddings_server(move |_| {
                let (handle, writer) = write.lock().unwrap().take().expect("one query embed");
                handle.block_on(async {
                    advance_graph(&writer).await;
                    if publish_during_embed {
                        publish(&writer, Snapshot::committed(2).unwrap()).await;
                    }
                });
                EmbeddingsReply::Vectors(vec![crate::testing::expected_vector()])
            });
            let width = crate::testing::dimension();
            let timeout = std::time::Duration::from_secs(5);
            let embedder = hylla_llm::OpenAiCompat::bounded(
                format!("{base}/v1"),
                "query",
                None,
                timeout,
                timeout,
                hylla_llm::DeclaredWidth {
                    width,
                    request: false,
                },
            )
            .expect("loopback client");
            let runtime = hylla_ingest::embedding::ContentEmbeddingRuntime::new(
                embedder,
                hylla_llm::GuardConfig {
                    max_input_tokens: 8_192,
                    margin: 0,
                    batch: crate::testing::one_request_limits(),
                },
                hylla_llm::TokenCounter::resolve(hylla_llm::CL100K_BASE).unwrap(),
                "query",
                width,
                hylla_llm::FallbackPolicy::Reject,
            )
            .expect("query runtime");
            let server = HyllaServer::with_ephemeral_gdd_wal(
                published_binding(launch),
                Arc::new(f.storage.clone()),
                Ok(runtime),
            );
            let err = server
                .run_query(params(json!({
                    "version_pin": format!("snapshot:{}", launch.value()),
                    "vector": {"text": "tokenize"}
                })))
                .await
                .expect_err("the graph advanced while embedding the query");
            assert_eq!(requests.lock().unwrap().len(), 1);
            if publish_during_embed {
                assert!(matches!(err, ToolError::StalePublication), "{err}");
            } else {
                assert!(
                    err.to_string().contains("an ingest is being stored"),
                    "{err}"
                );
            }
        }
    }

    /// `reads_head` must ask for `@LATEST` explicitly: an absent pin resolves to
    /// a bound spawn's own ceiling, which would always "read HEAD" and let a
    /// spawn bound behind HEAD reach the HEAD-only vector index.
    #[tokio::test]
    async fn a_vector_part_from_a_spawn_bound_behind_head_with_no_pin_is_refused() {
        let f = fixture().await;
        f.storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: Vec::new(),
                nodes: vec![node("later.rs", "code.Function", "parse_tokens_v2", 2)],
                edges: Vec::new(),
            })
            .await
            .expect("band 2");
        let binding =
            ScopeBinding::unrestricted().with_authority(Some(crate::authority::AuthorityBinding {
                artifact: artifact(),
                version_pin: crate::authority::VersionPin::Snapshot(
                    Snapshot::committed(1).unwrap(),
                ),
                version_range: None,
                identity: None,
            }));

        let refused = server(&f, binding)
            .run_query(params(json!({"vector": {"text": "tokenize"}})))
            .await
            .expect_err("a spawn bound behind HEAD must never reach the HEAD vector index");
        assert!(
            matches!(
                refused,
                ToolError::VectorModeUnsupported {
                    refusal: VectorRefusal::VersionPin
                }
            ),
            "expected the version-pin refusal, got {refused:?}"
        );
    }

    #[tokio::test]
    async fn a_query_with_no_part_is_refused() {
        let f = fixture().await;
        let err = server(&f, ScopeBinding::unrestricted())
            .run_query(params(json!({})))
            .await
            .expect_err("nothing asked");
        assert!(matches!(err, ToolError::QueryInvalid { .. }));
        let wire: rmcp::ErrorData = err.into();
        assert_eq!(
            wire.data.unwrap()["hylla_error"],
            json!("invalid-query"),
            "a caller branches on the tag, not the sentence"
        );
    }

    #[test]
    fn the_set_schema_requires_one_nullable_value_and_no_top_level_union() {
        let schema = serde_json::to_value(schemars::schema_for!(QuerySettingsSetParams))
            .expect("schema json");
        let required: Vec<&str> = schema["required"]
            .as_array()
            .expect("required")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(required, ["key", "value"]);
        assert_eq!(
            schema["properties"]["value"]["type"],
            json!(["number", "null"])
        );
        assert_eq!(schema["additionalProperties"], json!(false));
        for union in ["oneOf", "anyOf", "allOf"] {
            assert!(schema.get(union).is_none(), "top-level {union}: {schema}");
        }
    }

    #[tokio::test]
    async fn the_settings_tools_declare_reset_and_refuse() {
        let f = fixture().await;
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        let server = server(&f, ScopeBinding::unrestricted()).with_settings(db.clone());
        let wire = |value: Value| -> QuerySettingsSetParams {
            serde_json::from_value(value).expect("schema-valid params")
        };

        let set = server
            .set_query_setting(
                &db,
                wire(json!({"key": "query.weights.graph", "value": 0.8})),
            )
            .await
            .expect("set");
        let graph = set
            .values
            .iter()
            .find(|v| v.key == "query.weights.graph")
            .unwrap();
        assert_eq!((graph.value, graph.source), (0.8, ValueSource::Changed));

        let reset = server
            .set_query_setting(
                &db,
                wire(json!({"key": "query.weights.graph", "value": null})),
            )
            .await
            .expect("reset");
        assert!(
            reset
                .values
                .iter()
                .all(|v| v.source == ValueSource::Default)
        );

        for bad in [
            json!({"key": "query.k", "value": 0}),
            json!({"key": "query.nope", "value": 1}),
            json!({"key": "query.nope", "value": null}),
        ] {
            let err = server
                .set_query_setting(&db, wire(bad))
                .await
                .expect_err("out of domain or unknown");
            let data = rmcp::ErrorData::from(err).data.expect("tagged");
            assert_eq!(data["hylla_error"], json!("invalid-query-setting"));
            assert!(
                data["key"]
                    .as_str()
                    .is_some_and(|k| k.starts_with("query."))
            );
        }
        for shape in [
            json!({"key": "query.k"}),
            json!({"key": "query.k", "value": "3"}),
            json!({"key": "query.k", "value": 3, "reset": true}),
        ] {
            assert!(
                serde_json::from_value::<QuerySettingsSetParams>(shape.clone()).is_err(),
                "no second way to say set or reset: {shape}"
            );
        }
        assert!(
            db.setting_list(None).await.expect("list").items.is_empty(),
            "a refusal writes nothing"
        );
    }

    /// The graph part leaves packages out of its walk and counts them in
    /// `cuts`; `graph.include_packages` brings them back.
    #[tokio::test]
    async fn the_graph_part_counts_left_out_packages_and_includes_them_when_asked() {
        let f = fixture().await;
        let serde = node("deps/serde", "deps.Package.cargo", "serde", 1);
        f.storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: Vec::new(),
                edges: vec![calls(&f.parser, &serde)],
                nodes: vec![serde.clone()],
            })
            .await
            .expect("apply the package");
        let server = server(&f, ScopeBinding::unrestricted());
        let seeds = [f.parser.core.id.to_string()];

        for (case, include_packages, walked, left_out) in
            [("default", false, false, 1), ("asked for", true, true, 0)]
        {
            let out = server
                .run_query(params(json!({
                    "graph": {"seeds": seeds, "include_packages": include_packages},
                })))
                .await
                .expect(case);
            let graph = out.graph.as_ref().expect("graph part returned");
            assert_eq!(
                graph
                    .nodes
                    .iter()
                    .any(|n| n.id == serde.core.id.to_string()),
                walked,
                "{case}"
            );
            assert_eq!(out.cuts.packages_left_out, left_out, "{case}");
        }
    }
}
