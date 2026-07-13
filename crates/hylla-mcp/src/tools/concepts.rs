//! `hylla_submit_concepts` / `hylla_link_corpus` — the storage-backed halves
//! of the cross-domain concept-group killer feature (SPEC §1.1.18/§1.1.21,
//! §4.10, §7).
//!
//! `hylla_submit_concepts` is a thin wrapper over
//! [`hylla_concept::handlers::submit_concepts`] — that function's signature
//! already takes `&dyn hylla_storage::Storage` directly, so this tool does
//! only wire-shape translation, no adapter glue.
//!
//! `hylla_link_corpus` wraps [`hylla_concept::handlers::link_corpus`], which
//! needs a live [`hylla_llm::Embedder`]/[`hylla_llm::AnalogyJudge`] pair and
//! a [`hylla_config::ThresholdTable`]. `HyllaServer` holds neither (this
//! build unit's file scope is this module plus `lib.rs` module
//! declarations, not `HyllaServer`'s own field set), so the wire params
//! carry the OpenAI-compatible endpoint/model to build a fresh
//! [`hylla_llm::OpenAiCompat`] pair and the threshold table as a TOML
//! fragment per call — no server-side LLM state, no hidden defaults, and
//! per-model thresholds are still sourced from data the caller supplies
//! rather than a hardcoded constant (SPEC §1.1.25).
use hylla_llm::OpenAiCompat;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Every tool method in this module ultimately fails with one of these — see
/// `tools::enrich::EnrichToolError`'s doc for why this is a local type
/// rather than a shared one.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ConceptToolError {
    /// A storage read/write failed.
    #[error(transparent)]
    Storage(#[from] hylla_storage::StorageError),
    /// `hylla_submit_concepts`'s handler failed (a mint/gate rejection or a
    /// storage error).
    #[error(transparent)]
    Submit(#[from] hylla_concept::handlers::SubmitConceptsError),
    /// `hylla_link_corpus`'s handler failed (prefilter, judge, or storage).
    #[error(transparent)]
    Link(#[from] hylla_concept::handlers::LinkCorpusError),
    /// The caller-supplied `thresholds_toml` failed to parse.
    #[error(transparent)]
    Config(#[from] hylla_config::ConfigError),
    /// `ArtifactRef::new` rejected an empty `artifact_id`/`branch`.
    #[error(transparent)]
    InvalidArtifactRef(#[from] hylla_model::ModelError),
    /// Deriving the committed edge snapshot from `edge_version` failed — a
    /// negative band or an astronomically large one overflowing `band*SCALE`
    /// (BC1: `expresses` edges land committed-band `N*SCALE`, never a raw
    /// band-0 value a GDD edit / reconcile sweep would treat as working
    /// residue). Typed via the domain model, never a silent `i64` wrap.
    #[error(transparent)]
    SnapshotDerive(hylla_model::ModelError),
    /// A caller-supplied bound (`edge_version`, `budget`) was invalid —
    /// every such bound in this crate's tools is required and explicit
    /// (SPEC §1.1.22 NO SILENT CAPS).
    #[error("`{field}` must be greater than zero")]
    ZeroBound {
        /// Which param was zero.
        field: &'static str,
    },
}

impl From<ConceptToolError> for rmcp::ErrorData {
    fn from(err: ConceptToolError) -> Self {
        rmcp::ErrorData::internal_error(err.to_string(), None)
    }
}

/// One caller-submitted concept candidate, wire-shaped.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConceptRequestParam {
    /// Display name this candidate was extracted under.
    pub name: String,
    /// The grounded summary — required (a label-only summary is rejected by
    /// [`hylla_concept::candidate::gate`]).
    pub summary: String,
    /// The domain this candidate was extracted from (e.g. `"rust-source"`).
    pub domain: String,
    /// Node ids, within the submitting artifact, that express this concept.
    pub node_ids: Vec<String>,
}

/// Wire params for `hylla_submit_concepts`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SubmitConceptsParams {
    /// The artifact submitting these concepts.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// Committed ingest-count BAND `N` the `expresses` edges are written at
    /// (BC1: encoded `N*SCALE` via [`Snapshot::committed`], never a raw
    /// band-0 value). Must be a non-negative band; overflow/negative =
    /// typed [`ConceptToolError::SnapshotDerive`].
    pub edge_version: i64,
    /// The candidates to submit.
    pub concepts: Vec<ConceptRequestParam>,
}

/// One concept's submission outcome, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SubmitConceptOutcomeDto {
    /// The concept's stable slug.
    pub slug: String,
    /// `true` if this submission minted a brand-new physical concept node.
    pub created: bool,
    /// How many `expresses` edges this submission wrote.
    pub expresses_written: u64,
}

/// `hylla_submit_concepts` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SubmitConceptsOutput {
    /// Per-concept outcomes, in request order.
    pub outcomes: Vec<SubmitConceptOutcomeDto>,
}

/// One concept card to run the analogy pipeline over, wire-shaped.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConceptCardParam {
    /// The concept's stable slug (typically already minted via a prior
    /// `hylla_submit_concepts` call).
    pub slug: String,
    /// The grounded summary the embedder/judge reason over.
    pub summary: String,
    /// The domain this concept instance belongs to.
    pub domain: String,
}

/// Wire params for `hylla_link_corpus`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct LinkCorpusParams {
    /// The concepts to run prefilter + judge over.
    pub concepts: Vec<ConceptCardParam>,
    /// OpenAI-compatible embeddings endpoint base URL, e.g.
    /// `http://localhost:11434/v1`.
    pub embed_base_url: String,
    /// The embedding model id — also the per-model threshold lookup key.
    pub embed_model: String,
    /// OpenAI-compatible chat-completions endpoint base URL for the
    /// pairwise judge.
    pub judge_base_url: String,
    /// The chat model id backing the judge — also the per-model threshold
    /// lookup key.
    pub judge_model: String,
    // NOTE: no `judge_prompt_version` param — the analogy-judge prompt version
    // is single-sourced from the prompt registry inside `ChatAnalogyJudge`
    // (E1 F1); a caller knob here would silently diverge from the rendered
    // template's actual version.
    /// A [`hylla_config::ThresholdTable`] TOML fragment; must contain
    /// entries for both `embed_model` and `judge_model` (SPEC §1.1.25 — a
    /// missing entry is a loud error, never a fallback constant).
    pub thresholds_toml: String,
    /// Max candidate pairs the embeddings prefilter may keep before the
    /// judge stage runs; required, no default (SPEC §1.1.22).
    pub budget: u32,
}

/// `hylla_link_corpus` output — counts, never the edges themselves (a caller
/// wanting the minted edges follows up with `hylla_graph_nav`/`hylla_search`,
/// same pattern as every other mutating tool in this crate).
#[derive(Debug, Serialize, JsonSchema)]
pub struct LinkCorpusOutput {
    /// Pairs accepted and persisted as canonical or demoted-candidate edges.
    pub accepted: u64,
    /// Pairs the judge rejected.
    pub rejected: u64,
    /// Accepted pairs that lost to an existing human-curated edge.
    pub demoted: u64,
    /// How many pairs cleared the embed threshold before `budget` truncation.
    pub prefilter_considered: u64,
    /// Whether `budget` cut candidates the embed threshold kept.
    pub prefilter_truncated: bool,
}

#[tool_router(router = concepts_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Converges/mints the corpus-scope concept node for each candidate and
    /// writes artifact-scoped `expresses` edges (SPEC §1.1.18).
    #[tool(
        name = "hylla_submit_concepts",
        description = "Submits LLM-judged cross-domain concept links for a node."
    )]
    async fn hylla_submit_concepts_tool(
        &self,
        Parameters(params): Parameters<SubmitConceptsParams>,
    ) -> Result<Json<SubmitConceptsOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_submit_concepts")?;
        self.run_submit_concepts(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Runs the embeddings-prefilter + LLM-pairwise-verdict analogy pipeline
    /// over a caller-supplied concept batch and mints `analogous-to` edges
    /// (SPEC §4.3.2).
    #[tool(
        name = "hylla_link_corpus",
        description = "Runs the embeddings-prefilter + LLM-pairwise-verdict analogy pipeline and mints analogous-to edges."
    )]
    async fn hylla_link_corpus_tool(
        &self,
        Parameters(params): Parameters<LinkCorpusParams>,
    ) -> Result<Json<LinkCorpusOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_link_corpus")?;
        self.run_link_corpus(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    async fn run_submit_concepts(
        &self,
        params: SubmitConceptsParams,
    ) -> Result<SubmitConceptsOutput, ConceptToolError> {
        let artifact = hylla_model::ArtifactRef::new(&params.artifact_id, &params.branch)?;
        let requests: Vec<hylla_concept::handlers::SubmitConceptRequest> = params
            .concepts
            .into_iter()
            .map(|c| hylla_concept::handlers::SubmitConceptRequest {
                name: c.name.into(),
                summary: c.summary.into(),
                domain: c.domain.into(),
                node_ids: c
                    .node_ids
                    .into_iter()
                    .map(super::search::parse_node_id)
                    .collect(),
            })
            .collect();

        // BC1: `edge_version` is a committed ingest-count BAND `N`, encoded as
        // `N*SCALE` — NOT a raw snapshot value. A raw band-0 `Snapshot::new`
        // would sit at a working-looking sub-`SCALE` value a later GDD edit /
        // reconcile sweep would destroy as residue (DL-18/DL-25). Fail-loud on
        // a negative or overflowing band, never a coerced snapshot.
        let edge_snapshot = hylla_model::Snapshot::committed(params.edge_version)
            .map_err(ConceptToolError::SnapshotDerive)?;
        let outcomes = hylla_concept::handlers::submit_concepts(
            self.storage(),
            &artifact,
            edge_snapshot,
            requests,
        )
        .await?;

        Ok(SubmitConceptsOutput {
            outcomes: outcomes
                .into_iter()
                .map(|o| SubmitConceptOutcomeDto {
                    slug: o.slug.to_string(),
                    created: o.created,
                    expresses_written: o.expresses_written,
                })
                .collect(),
        })
    }

    async fn run_link_corpus(
        &self,
        params: LinkCorpusParams,
    ) -> Result<LinkCorpusOutput, ConceptToolError> {
        if params.budget == 0 {
            return Err(ConceptToolError::ZeroBound { field: "budget" });
        }
        let budget = params.budget as usize;

        let concepts: Vec<hylla_concept::Concept> = params
            .concepts
            .into_iter()
            .map(|c| hylla_concept::Concept {
                slug: hylla_concept::ConceptSlug::from_raw(c.slug),
                summary: c.summary.into(),
                domain: c.domain.into(),
            })
            .collect();

        let embedder = OpenAiCompat::new(params.embed_base_url, params.embed_model.clone());
        let chat = OpenAiCompat::new(params.judge_base_url, params.judge_model.clone());
        let judge = hylla_concept::analogy::ChatAnalogyJudge::new(chat, params.judge_model);
        let thresholds = hylla_config::ThresholdTable::from_toml(&params.thresholds_toml)?;

        let outcome = hylla_concept::handlers::link_corpus(
            self.storage(),
            &embedder,
            &judge,
            &concepts,
            &thresholds,
            budget,
        )
        .await?;

        Ok(LinkCorpusOutput {
            accepted: outcome.accepted,
            rejected: outcome.rejected,
            demoted: outcome.demoted,
            prefilter_considered: outcome.prefilter_considered as u64,
            prefilter_truncated: outcome.prefilter_truncated,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::ArtifactRef;
    use hylla_model::NodeIdBuilder;
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-concepts-fixture", "main").unwrap()
    }

    async fn server() -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
    }

    #[tokio::test]
    async fn hylla_submit_concepts_mints_a_new_concept_and_writes_expresses_edges() {
        let artifact = artifact();
        let server = server().await;
        let expressing_node = NodeIdBuilder::new(&artifact).segment("bsearch.rs").build();

        let out = server
            .run_submit_concepts(SubmitConceptsParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                edge_version: 1,
                concepts: vec![ConceptRequestParam {
                    name: "Binary Search".into(),
                    summary: "A search algorithm over sorted collections.".into(),
                    domain: "rust-source".into(),
                    node_ids: vec![expressing_node.to_string()],
                }],
            })
            .await
            .expect("submit_concepts");

        assert_eq!(out.outcomes.len(), 1);
        assert_eq!(out.outcomes[0].slug, "binary-search");
        assert!(out.outcomes[0].created);
        assert_eq!(out.outcomes[0].expresses_written, 1);
    }

    #[tokio::test]
    async fn hylla_submit_concepts_writes_expresses_edges_at_a_committed_band() {
        // BC1 acceptance: `edge_version = 1` derives `committed(1)` (= SCALE),
        // so every stored `expresses` edge sits on a committed band boundary
        // (`value() % SCALE == 0`), NOT a raw band-0 value a GDD edit /
        // reconcile sweep would destroy as working residue (DL-18/DL-25).
        use futures::StreamExt;
        use hylla_model::{EdgeQuery, Scope, Snapshot};

        let artifact = artifact();
        let server = server().await;
        let expressing_node = NodeIdBuilder::new(&artifact).segment("bsearch.rs").build();

        server
            .run_submit_concepts(SubmitConceptsParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                edge_version: 1,
                concepts: vec![ConceptRequestParam {
                    name: "Binary Search".into(),
                    summary: "A search algorithm over sorted collections.".into(),
                    domain: "rust-source".into(),
                    node_ids: vec![expressing_node.to_string()],
                }],
            })
            .await
            .expect("submit_concepts");

        let mut edges = server.storage().edges(EdgeQuery {
            scope: Some(Scope::Artifact(artifact.clone())),
            kinds: Vec::new(),
            from: None,
            to: None,
            snapshot: None,
        });
        let mut seen = 0u64;
        while let Some(edge) = edges.next().await {
            let edge = edge.expect("edge read");
            let start = edge.version.version_start;
            assert_eq!(
                start.value() % Snapshot::SCALE,
                0,
                "expresses edge must land committed-band, got {start:?}"
            );
            assert_eq!(start, Snapshot::committed(1).unwrap());
            seen += 1;
        }
        assert_eq!(seen, 1, "exactly one expresses edge expected");
    }

    #[tokio::test]
    async fn hylla_submit_concepts_rejects_a_negative_edge_version_as_a_typed_snapshot_error() {
        // Fail-loud: a negative band cannot encode a committed snapshot; the
        // tool surfaces `SnapshotDerive`, never a coerced/silent value.
        let artifact = artifact();
        let server = server().await;
        let node = NodeIdBuilder::new(&artifact).segment("x.rs").build();

        let err = server
            .run_submit_concepts(SubmitConceptsParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                edge_version: -1,
                concepts: vec![ConceptRequestParam {
                    name: "Binary Search".into(),
                    summary: "A search algorithm over sorted collections.".into(),
                    domain: "rust-source".into(),
                    node_ids: vec![node.to_string()],
                }],
            })
            .await
            .expect_err("negative edge_version must be rejected");
        assert!(matches!(err, ConceptToolError::SnapshotDerive(_)));
    }

    #[tokio::test]
    async fn hylla_submit_concepts_converges_a_second_submission_onto_the_same_slug() {
        let artifact = artifact();
        let server = server().await;
        let node_a = NodeIdBuilder::new(&artifact).segment("a.rs").build();
        let node_b = NodeIdBuilder::new(&artifact).segment("b.rs").build();

        let request = |name: &str, node_id: String| SubmitConceptsParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            edge_version: 1,
            concepts: vec![ConceptRequestParam {
                name: name.into(),
                summary: "A search algorithm over sorted collections.".into(),
                domain: "rust-source".into(),
                node_ids: vec![node_id],
            }],
        };

        let first = server
            .run_submit_concepts(request("Binary Search", node_a.to_string()))
            .await
            .expect("first submit");
        assert!(first.outcomes[0].created);

        let second = server
            .run_submit_concepts(request("binary search", node_b.to_string()))
            .await
            .expect("second submit");
        assert!(
            !second.outcomes[0].created,
            "a casing-only variant must converge onto the same physical node"
        );
        assert_eq!(second.outcomes[0].slug, first.outcomes[0].slug);
    }

    #[tokio::test]
    async fn hylla_link_corpus_rejects_a_zero_budget() {
        let server = server().await;
        let err = server
            .run_link_corpus(LinkCorpusParams {
                concepts: Vec::new(),
                embed_base_url: "http://127.0.0.1:0".into(),
                embed_model: "embed-model".into(),
                judge_base_url: "http://127.0.0.1:0".into(),
                judge_model: "judge-model".into(),
                thresholds_toml: String::new(),
                budget: 0,
            })
            .await
            .expect_err("budget=0 must be rejected");
        assert!(matches!(
            err,
            ConceptToolError::ZeroBound { field: "budget" }
        ));
    }

    #[tokio::test]
    async fn hylla_link_corpus_surfaces_a_missing_threshold_entry_as_a_typed_config_error() {
        let server = server().await;
        let err = server
            .run_link_corpus(LinkCorpusParams {
                concepts: vec![
                    ConceptCardParam {
                        slug: "a".into(),
                        summary: "summary a".into(),
                        domain: "domain-a".into(),
                    },
                    ConceptCardParam {
                        slug: "b".into(),
                        summary: "summary b".into(),
                        domain: "domain-b".into(),
                    },
                ],
                embed_base_url: "http://127.0.0.1:0".into(),
                embed_model: "embed-model".into(),
                judge_base_url: "http://127.0.0.1:0".into(),
                judge_model: "judge-model".into(),
                // No threshold entries at all: the embed-model lookup fails
                // loudly before any network call is attempted.
                thresholds_toml: String::new(),
                budget: 10,
            })
            .await
            .expect_err("a missing threshold entry must be a typed error");
        assert!(matches!(err, ConceptToolError::Link(_)));
    }
}
