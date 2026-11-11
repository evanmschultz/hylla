//! `hylla_concept_extract_feed` / `hylla_concept_extract_context` /
//! `hylla_concept_verdict_ready` / `hylla_concept_verdict_context` /
//! `hylla_submit_concept_verdict` / `hylla_concept_refine` — the concept
//! workflow: one extract agent per container, then one judge agent per queued
//! pair, plus the corpus refine that commits as one transaction.
//!
//! Each feed answers in the ready-feed shape a declared `for_each` step
//! drives — `units[].node_ids` — so the workflow engine needs no concept
//! vocabulary. Hylla reads the feed and each item's context; the agent only
//! gets its rendered prompt and the one write its ceiling keeps.
//!
//! Concept items are not leased. A `claim` bounds how many items one call
//! returns, and nothing more: two drives may be handed one item, and the
//! second write converges (extract) or is refused `analogy-pair-not-pending`
//! (verdict), so a duplicate costs one agent run and never a second write.

use hylla_concept::handlers::{
    AnalogyPairId, PairCard, VerdictDecision, extract_containers, land_recorded_verdicts,
    pair_context, pending_pairs, record_verdict, refine_concepts,
};
use hylla_concept::{ConceptSenseId, RefineOp};
use hylla_model::Scope;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::concepts::ConceptToolError;
use super::publication_position::PublicationPosition;
use crate::HyllaServer;

/// The coordinates of the declared body an extract prompt renders.
const CONCEPT_NODE_TYPE: &str = "concept";
const EXTRACT_ACTION: &str = "extract";
/// The coordinates of the declared body a judge prompt renders.
const JUDGE_ACTION: &str = "analogy_judge";
/// The kind every concept write is gated on.
const CONCEPT_KIND: &str = "concept.Concept";

/// A bound on one feed call. Unleased; see the module doc.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConceptClaimParam {
    /// Who is asking. Recorded nowhere: concept items are not leased.
    pub caller_id: String,
    /// Most items to return.
    pub max_units: u32,
    /// Items handed back. Nothing is held, so nothing is released.
    #[serde(default)]
    pub release: Vec<String>,
}

/// Wire params for both concept feeds.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConceptFeedParams {
    /// The artifact whose work to list.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// The snapshot the feed is read AS OF (`@LATEST` | `snapshot:<i64>` |
    /// `release:<x.y.z>` | `git_hash:<hash>`). Omit it to read the latest.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Optional fixed diff window (`<lower>..<upper>`).
    #[serde(default)]
    pub version_range: Option<String>,
    /// Absent: the whole feed. Present: at most `max_units` items.
    #[serde(default)]
    pub claim: Option<ConceptClaimParam>,
}

/// Verdict-ready can recover recorded edges across the whole corpus, so it
/// requires corpus provenance even when the requested artifact has no work.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConceptVerdictReadyParams {
    /// Artifact whose queued pairs to list.
    pub artifact_id: String,
    /// Artifact branch.
    pub branch: String,
    /// Snapshot authority pin. Omit for latest.
    pub version_pin: Option<String>,
    /// Optional fixed diff window.
    pub version_range: Option<String>,
    /// Optional feed bound; items are not leased.
    pub claim: Option<ConceptClaimParam>,
    /// Explicit corpus operation clocks for global verdict recovery.
    pub corpus_position: PublicationPosition,
}

/// One item of a concept feed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConceptUnitDto {
    /// The one item: a container id, or an analogy pair id.
    pub node_ids: Vec<String>,
}

/// Where the extract feed stands.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExtractTotals {
    /// Containers in the artifact.
    pub containers: u64,
    /// Containers extracted from the grounding they hold now.
    pub done: u64,
    /// Containers extracted before their grounding changed, owed again.
    pub changed: u64,
    /// Analogy pairs the declared prefilter budget cut from current extracts.
    /// None was queued, so none is judged unless a later submission of either
    /// sense queues it.
    pub pairs_cut: u64,
    /// Containers offered now.
    pub ready: u64,
    /// Summary units the artifact still owes; while non-zero nothing is ready.
    pub summaries_owed: u64,
}

/// `hylla_concept_extract_feed` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExtractFeedOutput {
    /// Containers ready for an extract agent, one per unit.
    pub units: Vec<ConceptUnitDto>,
    /// On a claiming call, always empty: nothing is held.
    pub released: Option<Vec<String>>,
    /// Where the whole feed stands.
    pub totals: ExtractTotals,
}

/// Where the verdict queue stands.
#[derive(Debug, Serialize, JsonSchema)]
pub struct VerdictTotals {
    /// Pairs awaiting a verdict.
    pub pending: u64,
    /// Pairs already judged.
    pub judged: u64,
    /// Queued pairs an end of which was merged or retired since.
    pub stale: u64,
    /// Judged pairs whose verdict edge was missing from its record and was
    /// written by this call. Anything left unwritten is an error, never a
    /// count.
    pub landed: u64,
}

/// `hylla_concept_verdict_ready` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct VerdictReadyOutput {
    /// Pairs awaiting a verdict, highest prefilter score first.
    pub units: Vec<ConceptUnitDto>,
    /// On a claiming call, always empty: nothing is held.
    pub released: Option<Vec<String>>,
    /// Where the whole queue stands.
    pub totals: VerdictTotals,
}

/// Wire params for both concept context tools.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConceptContextParams {
    /// The artifact the item belongs to.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// The snapshot the context is read AS OF. Omit it to read the latest.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Optional fixed diff window (`<lower>..<upper>`).
    #[serde(default)]
    pub version_range: Option<String>,
    /// The item: a container id, or an analogy pair id.
    pub node_id: String,
}

/// A concept context's output: the rendered prompt for one item.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConceptContextOutput {
    /// The item this prompt is for.
    pub node_id: String,
    /// The declared body for this action, followed by the item's grounding
    /// fenced as untrusted data. `None` when the artifact has no prompt
    /// profile, which a drive reports as a missing declaration.
    pub prompt: Option<String>,
}

/// Wire params for `hylla_submit_concept_verdict`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubmitConceptVerdictParams {
    /// Explicit corpus operation clocks. Never the bound artifact's clock.
    pub corpus_position: PublicationPosition,
    /// The artifact the judge is bound to.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// The ONE pair this call judges. A judge's mint pins it.
    pub node_id: String,
    /// The `agent_routes` key the judge ran under. A judge's mint pins it to
    /// its own route; it is recorded on the verdict.
    pub spawn_agent_type: String,
    /// The model the judge ran. A judge's mint pins it to its own route's
    /// model; the verdict is held to that model's declared threshold.
    pub spawn_model: String,
    /// Whether the two concepts are analogous.
    pub analogous: bool,
    /// How sure, from 0 to 1. Kept only at or above the declared per-model
    /// threshold; below it the verdict is recorded as a rejection.
    pub confidence: f64,
    /// Why, in a sentence or two.
    pub rationale: String,
}

/// `hylla_submit_concept_verdict` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SubmitConceptVerdictOutput {
    /// The pair judged.
    pub pair: String,
    /// `accepted` or `rejected`.
    pub decision: String,
    /// On `rejected`: `not_analogous` or `below_threshold`.
    pub reason: Option<String>,
    /// The confidence stored on the verdict edge.
    pub confidence: f32,
    /// The per-model threshold the verdict was held to.
    pub judge_threshold: f64,
}

/// A refine, as the wire names it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum RefineOpParam {
    /// Merge sense `from` into surviving sense `to`.
    Merge {
        /// Exact sense merged away.
        from: String,
        /// Exact surviving sense.
        to: String,
    },
    /// Move members of `source` onto target senses.
    Split {
        /// Exact source sense.
        source: String,
        /// Member → target assignments.
        targets: Vec<SplitTargetParam>,
    },
    /// Move one member between senses.
    Repoint {
        /// The member node.
        member_id: String,
        /// Exact source sense.
        from: String,
        /// Exact target sense.
        to: String,
    },
    /// Retire an exact sense with no members and no aliases.
    Prune {
        /// Exact sense to retire.
        sense_id: String,
    },
}

/// One split assignment.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SplitTargetParam {
    /// The member node.
    pub member: String,
    /// Exact target sense.
    pub target: String,
}

/// Wire params for `hylla_concept_refine`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConceptRefineParams {
    /// Explicit corpus operation clocks. Each affected artifact instead uses
    /// its own authoritative stored published ingest position.
    pub corpus_position: PublicationPosition,
    /// The refine.
    pub refine: RefineOpParam,
    /// Committed band `N` the refine closes and opens rows at, encoded
    /// `N*SCALE`. Must be after every row it closes, or storage refuses the
    /// whole transaction.
    pub at_band: i64,
}

/// `hylla_concept_refine` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConceptRefineOutput {
    /// Member → sense memberships closed.
    pub memberships_closed: u64,
    /// Member → sense memberships opened.
    pub memberships_opened: u64,
    /// Senses retired: merged into an alias, or pruned.
    pub senses_retired: Vec<String>,
    /// Alias rows opened or repointed.
    pub aliases_opened: u64,
    /// Artifact scopes the one transaction wrote.
    pub artifact_scopes: u64,
    /// The prefilter run over the senses that lost members, so the
    /// cross-artifact pairs that opened for them are queued like a
    /// submission's.
    pub prefilter: super::concepts::PrefilterReportDto,
}

fn sense_id(raw: String) -> Result<ConceptSenseId, ConceptToolError> {
    ConceptSenseId::new(super::search::parse_node_id(raw))
        .map_err(ConceptToolError::InvalidExactSelection)
}

fn refine_op(param: RefineOpParam) -> Result<RefineOp, ConceptToolError> {
    Ok(match param {
        RefineOpParam::Merge { from, to } => RefineOp::Merge {
            from: sense_id(from)?,
            to: sense_id(to)?,
        },
        RefineOpParam::Split { source, targets } => RefineOp::Split {
            source: sense_id(source)?,
            targets: targets
                .into_iter()
                .map(|t| Ok((super::search::parse_node_id(t.member), sense_id(t.target)?)))
                .collect::<Result<_, ConceptToolError>>()?,
        },
        RefineOpParam::Repoint {
            member_id,
            from,
            to,
        } => RefineOp::Repoint {
            member_id: super::search::parse_node_id(member_id),
            from: sense_id(from)?,
            to: sense_id(to)?,
        },
        RefineOpParam::Prune { sense_id: id } => RefineOp::Prune {
            sense_id: sense_id(id)?,
        },
    })
}

fn limit(claim: Option<&ConceptClaimParam>) -> (usize, Option<Vec<String>>) {
    match claim {
        Some(c) => (
            usize::try_from(c.max_units).unwrap_or(usize::MAX),
            Some(Vec::new()),
        ),
        None => (usize::MAX, None),
    }
}

fn card_text(label: &str, card: &PairCard) -> String {
    let from: Vec<String> = card.artifacts.iter().map(ToString::to_string).collect();
    format!(
        "Concept {label} (from {}): {}\n{}",
        from.join(", "),
        card.slug,
        card.summary
    )
}

#[tool_router(router = concept_flow_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Lists the containers of an artifact owed a concept-extract agent.
    #[tool(
        name = "hylla_concept_extract_feed",
        description = "Lists the containers (modules, packages, files and up) of an artifact that are owed a concept-extract agent: none until every summary is in, and a container once only. claim bounds the count; items are not leased."
    )]
    async fn hylla_concept_extract_feed_tool(
        &self,
        Parameters(params): Parameters<ConceptFeedParams>,
    ) -> Result<Json<ExtractFeedOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_concept_extract_feed")?;
        self.run_concept_extract_feed(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Renders one container's extract prompt.
    #[tool(
        name = "hylla_concept_extract_context",
        description = "Renders the concept-extract prompt for one container: the declared extract body, then the container's summary and its children's summaries fenced as untrusted data."
    )]
    async fn hylla_concept_extract_context_tool(
        &self,
        Parameters(params): Parameters<ConceptContextParams>,
    ) -> Result<Json<ConceptContextOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_concept_extract_context")?;
        self.run_concept_extract_context(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists the analogy pairs awaiting a verdict.
    #[tool(
        name = "hylla_concept_verdict_ready",
        description = "Lists the analogy pairs the embeddings prefilter queued that still await a verdict, where the artifact expresses either concept, highest score first. Requires explicit corpus_position: recovery may land recorded verdict edges across the whole corpus. claim bounds the count; items are not leased."
    )]
    async fn hylla_concept_verdict_ready_tool(
        &self,
        Parameters(params): Parameters<ConceptVerdictReadyParams>,
    ) -> Result<Json<VerdictReadyOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_concept_verdict_ready")?;
        self.run_concept_verdict_ready(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Renders one pair's judge prompt.
    #[tool(
        name = "hylla_concept_verdict_context",
        description = "Renders the pairwise judge prompt for one queued analogy pair: the declared judge body with both concepts' grounded summaries fenced as untrusted data."
    )]
    async fn hylla_concept_verdict_context_tool(
        &self,
        Parameters(params): Parameters<ConceptContextParams>,
    ) -> Result<Json<ConceptContextOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_concept_verdict_context")?;
        self.run_concept_verdict_context(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Records one judge's verdict on one queued pair.
    #[tool(
        name = "hylla_submit_concept_verdict",
        description = "Records a judge's verdict on ONE queued analogy pair: analogous yes/no plus a 0-1 confidence. Kept as analogous-to only at or above the declared per-model threshold; anything else is recorded as a rejection. One verdict per pair."
    )]
    async fn hylla_submit_concept_verdict_tool(
        &self,
        Parameters(params): Parameters<SubmitConceptVerdictParams>,
    ) -> Result<Json<SubmitConceptVerdictOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_submit_concept_verdict")?;
        self.run_submit_concept_verdict(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Merges, splits, repoints or prunes concept senses in one transaction.
    #[tool(
        name = "hylla_concept_refine",
        description = "Orch-only: merges, splits, repoints or prunes exact concept senses against the live registry, committing the corpus and every artifact scope it touches as ONE transaction or nothing."
    )]
    async fn hylla_concept_refine_tool(
        &self,
        Parameters(params): Parameters<ConceptRefineParams>,
    ) -> Result<Json<ConceptRefineOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_concept_refine")?;
        self.run_concept_refine(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    pub(crate) async fn run_concept_extract_feed(
        &self,
        params: ConceptFeedParams,
    ) -> Result<ExtractFeedOutput, ConceptToolError> {
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let frontier = extract_containers(
            self.storage(),
            self.eligibility()?,
            &bounded.artifact_ref,
            bounded.at,
        )
        .await?;
        let (max, released) = limit(params.claim.as_ref());
        Ok(ExtractFeedOutput {
            totals: ExtractTotals {
                containers: frontier.containers,
                done: frontier.done,
                changed: frontier.changed,
                pairs_cut: frontier.pairs_cut,
                ready: frontier.ready.len() as u64,
                summaries_owed: frontier.summary_frontier_remaining,
            },
            units: frontier
                .ready
                .into_iter()
                .take(max)
                .map(|id| ConceptUnitDto {
                    node_ids: vec![id.to_string()],
                })
                .collect(),
            released,
        })
    }

    pub(crate) async fn run_concept_extract_context(
        &self,
        params: ConceptContextParams,
    ) -> Result<ConceptContextOutput, ConceptToolError> {
        use std::fmt::Write as _;

        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let node_id = super::search::parse_node_id(params.node_id.clone());
        let scope = Scope::Artifact(bounded.artifact_ref.clone());
        let adapter = super::enrich::StorageAdapter(self.storage());
        let ctx = hylla_enrich::handlers::context::enrichment_context(
            &adapter,
            self.eligibility()?,
            &scope,
            &node_id,
            bounded.at,
        )
        .await
        .map_err(hylla_concept::handlers::ExtractReadyError::from)?;
        let visible = |kind: &str| super::search::visible(self.scope(), kind, None);
        // The feed offers containers alone; anything else asked for here was
        // never an item.
        let is_container = self
            .eligibility()?
            .is_container(&ctx.node.core)
            .map_err(hylla_concept::handlers::ExtractReadyError::from)?;
        if !is_container || !visible(ctx.node.core.kind.as_str()) {
            return Err(ConceptToolError::NotOffered {
                item: params.node_id,
                feed: "hylla_concept_extract_feed",
            });
        }

        let Some(group) = self
            .enrichment_prompt_profile(&bounded.artifact_ref)
            .await?
        else {
            return Ok(ConceptContextOutput {
                node_id: node_id.to_string(),
                prompt: None,
            });
        };
        let body = self
            .settings
            .as_ref()
            .ok_or(ConceptToolError::SettingsNotConfigured {
                purpose: "the concept-extract prompt",
            })?
            .prompt_get(&group, CONCEPT_NODE_TYPE, EXTRACT_ACTION)
            .await?
            .template;

        let summary_of = |e: &Option<hylla_model::Enrichment>| {
            e.as_ref()
                .filter(|e| e.status == hylla_model::EnrichmentStatus::Enriched)
                .map_or("(no summary)".to_owned(), |e| e.summary.clone())
        };
        let mut grounding = format!(
            "container: {} ({})\nsummary:\n{}\nchildren:\n",
            ctx.node.core.id,
            ctx.node.core.kind,
            summary_of(&ctx.node.enrichment)
        );
        for child in ctx.children.iter().filter(|c| {
            c.eligibility == hylla_enrich::Eligibility::Summarizable && visible(c.kind.as_str())
        }) {
            // Writing to a `String` cannot fail.
            let _ = writeln!(
                grounding,
                "- {} {} ({}): {}",
                child.kind,
                child.name,
                child.id,
                summary_of(&child.enrichment)
            );
        }
        let prompt = hylla_llm::prompts::render::render_node_prompt(&body, &grounding).map_err(
            |source| super::enrich::EnrichToolError::UnfencedTemplate {
                group: group.as_str().to_owned(),
                node_type: CONCEPT_NODE_TYPE.to_owned(),
                source,
            },
        )?;
        Ok(ConceptContextOutput {
            node_id: node_id.to_string(),
            prompt: Some(prompt),
        })
    }

    pub(crate) async fn run_concept_verdict_ready(
        &self,
        params: ConceptVerdictReadyParams,
    ) -> Result<VerdictReadyOutput, ConceptToolError> {
        let corpus_position = params.corpus_position.resolve()?;
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let queue = pending_pairs(self.storage(), Some(&bounded.artifact_ref)).await?;
        // A verdict whose writer stopped after its record is already decided;
        // its edge is finished here from the record, never re-judged.
        let landed = if queue.unlanded > 0 {
            self.scope()
                .check_write(CONCEPT_KIND)
                .map_err(|e| ConceptToolError::Authority(e.into()))?;
            land_recorded_verdicts(self.storage(), corpus_position).await?
        } else {
            0
        };
        let (max, released) = limit(params.claim.as_ref());
        Ok(VerdictReadyOutput {
            totals: VerdictTotals {
                pending: queue.pending.len() as u64,
                judged: queue.judged as u64,
                stale: queue.stale as u64,
                landed: landed as u64,
            },
            units: queue
                .pending
                .into_iter()
                .take(max)
                .map(|p| ConceptUnitDto {
                    node_ids: vec![p.pair.to_string()],
                })
                .collect(),
            released,
        })
    }

    /// The pair `raw` names, checked pending and in the bound artifact's
    /// scope. An unbound caller may name any pending pair.
    async fn scoped_pair(
        &self,
        raw: &str,
        artifact: &hylla_model::ArtifactRef,
    ) -> Result<hylla_concept::handlers::PairContext, ConceptToolError> {
        let pair = AnalogyPairId::parse(raw).map_err(ConceptToolError::InvalidPair)?;
        let ctx = pair_context(self.storage(), &pair).await?;
        let in_scope = ctx.a.artifacts.contains(artifact) || ctx.b.artifacts.contains(artifact);
        if self.scope().authority.is_some() && !in_scope {
            return Err(ConceptToolError::PairOutOfScope {
                pair: pair.to_string(),
                artifact: artifact.clone(),
            });
        }
        Ok(ctx)
    }

    pub(crate) async fn run_concept_verdict_context(
        &self,
        params: ConceptContextParams,
    ) -> Result<ConceptContextOutput, ConceptToolError> {
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let ctx = self
            .scoped_pair(&params.node_id, &bounded.artifact_ref)
            .await?;
        let Some(group) = self
            .enrichment_prompt_profile(&bounded.artifact_ref)
            .await?
        else {
            return Ok(ConceptContextOutput {
                node_id: ctx.pair.to_string(),
                prompt: None,
            });
        };
        let body = self
            .settings
            .as_ref()
            .ok_or(ConceptToolError::SettingsNotConfigured {
                purpose: "the concept judge prompt",
            })?
            .prompt_get(&group, CONCEPT_NODE_TYPE, JUDGE_ACTION)
            .await?
            .template;
        let content = format!("{}\n\n{}", card_text("A", &ctx.a), card_text("B", &ctx.b));
        let prompt =
            hylla_llm::prompts::render::render_node_prompt(&body, &content).map_err(|source| {
                super::enrich::EnrichToolError::UnfencedTemplate {
                    group: group.as_str().to_owned(),
                    node_type: CONCEPT_NODE_TYPE.to_owned(),
                    source,
                }
            })?;
        Ok(ConceptContextOutput {
            node_id: ctx.pair.to_string(),
            prompt: Some(prompt),
        })
    }

    pub(crate) async fn run_submit_concept_verdict(
        &self,
        params: SubmitConceptVerdictParams,
    ) -> Result<SubmitConceptVerdictOutput, ConceptToolError> {
        let corpus_position = params.corpus_position.resolve()?;
        // A `Wm` write funnels the same authority gate every read does, so a
        // judge bound to one artifact cannot write a verdict for another's pair.
        let bounded = self
            .resolve_authority(params.artifact_id, params.branch, Some("@LATEST"), None)
            .await?;
        self.scope()
            .check_write(CONCEPT_KIND)
            .map_err(|e| ConceptToolError::Authority(e.into()))?;
        let ctx = self
            .scoped_pair(&params.node_id, &bounded.artifact_ref)
            .await?;

        // The route a judge ran is pinned by its own mint, so the threshold
        // and the provenance name the model that judged, whatever any other
        // declaration says.
        for (field, value) in [
            ("spawn_agent_type", &params.spawn_agent_type),
            ("spawn_model", &params.spawn_model),
        ] {
            if value.trim().is_empty() {
                return Err(ConceptToolError::BlankJudgeRoute { field });
            }
        }
        let policy = self.concept_analogy_policy().await?;
        let judge_threshold =
            hylla_concept::analogy::thresholds_for(&policy.thresholds, &params.spawn_model)
                .map_err(hylla_concept::handlers::AnalogyQueueError::from)?
                .judge;
        // Refused before narrowing to the stored width, so no out-of-range
        // value is rounded into range.
        if !(0.0..=1.0).contains(&params.confidence) {
            return Err(
                hylla_concept::handlers::AnalogyQueueError::InvalidConfidence {
                    value: params.confidence as f32,
                }
                .into(),
            );
        }
        let verdict = hylla_llm::Verdict {
            analogous: params.analogous,
            confidence: params.confidence as f32,
            rationale: params.rationale,
        };
        let provenance = format!("{}@{}", params.spawn_agent_type, params.spawn_model);
        let recorded = record_verdict(
            self.storage(),
            &ctx.pair,
            &verdict,
            judge_threshold,
            &provenance,
            corpus_position,
        )
        .await?;
        let (decision, reason) = match recorded.decision {
            VerdictDecision::Accepted => ("accepted", None),
            VerdictDecision::Rejected(hylla_concept::analogy::RejectReason::NotAnalogous) => {
                ("rejected", Some("not_analogous"))
            }
            VerdictDecision::Rejected(hylla_concept::analogy::RejectReason::BelowThreshold) => {
                ("rejected", Some("below_threshold"))
            }
        };
        Ok(SubmitConceptVerdictOutput {
            pair: recorded.pair.to_string(),
            decision: decision.to_owned(),
            reason: reason.map(str::to_owned),
            confidence: recorded.confidence,
            judge_threshold,
        })
    }

    pub(crate) async fn run_concept_refine(
        &self,
        params: ConceptRefineParams,
    ) -> Result<ConceptRefineOutput, ConceptToolError> {
        if self.scope().authority.is_some() {
            return Err(ConceptToolError::RefineForbidden);
        }
        self.scope()
            .check_write(CONCEPT_KIND)
            .map_err(|e| ConceptToolError::Authority(e.into()))?;
        let at = hylla_model::Snapshot::committed(params.at_band)
            .map_err(ConceptToolError::SnapshotDerive)?;
        let op = refine_op(params.refine)?;
        // A split or repoint queues the pairs it opens through the embedding
        // prefilter, so a server that cannot embed refuses it before the
        // refine lands rather than after.
        if matches!(op, RefineOp::Split { .. } | RefineOp::Repoint { .. }) {
            self.content_embedding()?;
        }
        let corpus_position = params.corpus_position.resolve()?;
        // Resolve only scopes the operation can rewrite. A member can occur in
        // several artifact scopes; lowering opens its replacement in each one.
        use futures::TryStreamExt as _;
        let memberships: Vec<hylla_model::Edge> = self
            .storage()
            .edges(hylla_model::EdgeQuery {
                kinds: vec!["expresses".into()],
                ..Default::default()
            })
            .try_collect()
            .await?;
        let members: std::collections::BTreeSet<_> = match &op {
            RefineOp::Merge { from, .. } => memberships
                .iter()
                .filter(|edge| edge.to == *from.as_node_id())
                .map(|edge| edge.from.clone())
                .collect(),
            RefineOp::Split { targets, .. } => {
                targets.iter().map(|(member, _)| member.clone()).collect()
            }
            RefineOp::Repoint { member_id, .. } => [member_id.clone()].into_iter().collect(),
            RefineOp::Prune { .. } => Default::default(),
        };
        let mut positions =
            std::collections::BTreeMap::from([((String::new(), String::new()), corpus_position)]);
        for edge in memberships
            .iter()
            .filter(|edge| members.contains(&edge.from))
        {
            if let Scope::Artifact(artifact) = &edge.scope {
                let key = (
                    artifact.artifact_id.to_string(),
                    artifact.branch.to_string(),
                );
                if let std::collections::btree_map::Entry::Vacant(entry) = positions.entry(key) {
                    entry.insert(self.concept_artifact_position(artifact).await?);
                }
            }
        }
        let outcome = refine_concepts(self.storage(), &op, at, &positions).await?;
        // A pair joins senses no artifact expresses both of. A live sense that
        // LOST members may now be disjoint from senses it overlapped before,
        // and nothing else would ever queue those pairs. A sense that only
        // gained members, or was retired, has no pair it lacked.
        let shrunk: Vec<ConceptSenseId> = match &op {
            RefineOp::Split { source, .. } => vec![source.clone()],
            RefineOp::Repoint { from, .. } => vec![from.clone()],
            RefineOp::Merge { .. } | RefineOp::Prune { .. } => Vec::new(),
        };
        let prefilter = self
            .queue_analogy_candidates("hylla_concept_refine".to_owned(), &shrunk, corpus_position)
            .await
            .map_err(|source| ConceptToolError::RefineRequeueFailed {
                source: Box::new(source),
            })?;
        Ok(ConceptRefineOutput {
            prefilter,
            memberships_closed: outcome.memberships_closed as u64,
            memberships_opened: outcome.memberships_opened as u64,
            senses_retired: outcome
                .senses_retired
                .iter()
                .map(ToString::to_string)
                .collect(),
            aliases_opened: outcome.aliases_opened as u64,
            artifact_scopes: outcome.artifact_scopes as u64,
        })
    }
}

/// The whole concept loop through the tools a workflow drives, over a real
/// SQLite store and a settings store seeded with the SHIPPED rows. The test
/// embedder returns one vector for every input, so every cross-artifact pair
/// scores 1.0; what is under test is which pairs exist, the writes, and the
/// refusals — never the geometry.
#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use futures::TryStreamExt;
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Enrichment,
        EnrichmentStatus, Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery, Snapshot,
        SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::super::concepts::{
        ConceptRequestParam, SenseSelectionParam, SubmitConceptsOutput, SubmitConceptsParams,
    };
    use super::super::concepts::{
        artifact_position_fixture, corpus_position_fixture, publish_concept_artifact_fixture,
    };
    use super::*;
    use crate::ScopeBinding;

    const JUDGE_ROUTE: &str = "concept-judge";
    const JUDGE_MODEL: &str = "judge-model";
    /// A second judging model whose declared threshold is stricter.
    const STRICT_MODEL: &str = "strict-model";

    #[test]
    fn concept_write_wire_requires_each_corpus_coordinate() {
        fn check<T: serde::de::DeserializeOwned>(mut request: serde_json::Value) {
            let position = serde_json::json!({
                "release_value": 1, "release_scheme": "release_draft",
                "draft": true, "git_ordinal": null, "ingest_count": 1
            });
            serde_json::from_value::<PublicationPosition>(position.clone())
                .expect("wire coordinates")
                .resolve()
                .expect("valid corpus release/draft coordinates");
            request["corpus_position"] = position.clone();
            assert!(
                serde_json::from_value::<T>(request.clone()).is_ok(),
                "accepted control: {request}"
            );
            let mut absent = request.clone();
            absent.as_object_mut().unwrap().remove("corpus_position");
            assert!(serde_json::from_value::<T>(absent).is_err());
            for field in [
                "release_value",
                "release_scheme",
                "draft",
                "git_ordinal",
                "ingest_count",
            ] {
                let mut missing = request.clone();
                missing["corpus_position"]
                    .as_object_mut()
                    .unwrap()
                    .remove(field);
                assert!(
                    serde_json::from_value::<T>(missing).is_err(),
                    "missing {field}"
                );
            }
        }
        check::<SubmitConceptsParams>(serde_json::json!({
            "artifact_id": "example/code", "branch": "main", "edge_version": 1,
            "concepts": []
        }));
        check::<super::super::concepts::ConceptExtractMarkDoneParams>(serde_json::json!({
            "artifact_id": "example/code", "branch": "main"
        }));
        check::<super::super::concepts::LinkCorpusParams>(serde_json::json!({
            "concepts": [], "embed_provider": "embed", "embed_model": "embed-model",
            "judge_provider": "judge", "judge_model": "judge-model", "judge_algo_id": "judge",
            "judge_prompt": {"group": "example", "node_type": "concept", "action": "judge"},
            "embed_algo_id": "embed", "run_id": "operation"
        }));
        check::<ConceptVerdictReadyParams>(serde_json::json!({
            "artifact_id": "example/code", "branch": "main"
        }));
        check::<SubmitConceptVerdictParams>(serde_json::json!({
            "artifact_id": "example/code", "branch": "main", "node_id": "pair",
            "spawn_agent_type": "judge", "spawn_model": "judge-model",
            "analogous": true, "confidence": 0.8, "rationale": "grounded"
        }));
        check::<ConceptRefineParams>(serde_json::json!({
            "refine": {"op": "prune", "sense_id": "sense"}, "at_band": 2
        }));
    }

    fn verdict_params(
        a: &ArtifactRef,
        pair: &str,
        model: &str,
        confidence: f64,
    ) -> SubmitConceptVerdictParams {
        SubmitConceptVerdictParams {
            corpus_position: corpus_position_fixture(),
            artifact_id: a.artifact_id.to_string(),
            branch: a.branch.to_string(),
            node_id: pair.to_owned(),
            spawn_agent_type: JUDGE_ROUTE.to_owned(),
            spawn_model: model.to_owned(),
            analogous: true,
            confidence,
            rationale: "both halve a range".into(),
        }
    }

    fn artifact(id: &str) -> ArtifactRef {
        ArtifactRef::new(id, "main").unwrap()
    }

    fn id(a: &ArtifactRef, segment: &str) -> NodeId {
        NodeIdBuilder::new(a).segment(segment).build()
    }

    fn node(a: &ArtifactRef, segment: &str, kind: &str) -> Node {
        Node {
            core: NodeCore {
                id: id(a, segment),
                scope: Scope::Artifact(a.clone()),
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
            axes: hylla_model::AxisWindows::open(artifact_position_fixture()).unwrap(),
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: Some(Enrichment {
                algo_provenance: "summarize@0.1.0".into(),
                algo_version: "v1".into(),
                review_due: false,
                last_reviewed_at: None,
                review_pass: 1,
                status: EnrichmentStatus::Enriched,
                summary: format!("the summary of {segment}"),
            }),
        }
    }

    fn contains(a: &ArtifactRef, from: &str, to: &str) -> Edge {
        Edge {
            from: id(a, from),
            to: id(a, to),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(a.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            axes: hylla_model::AxisWindows::open(artifact_position_fixture()).unwrap(),
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        }
    }

    /// One summarized file holding one summarized function.
    async fn seed_file(storage: &SqliteStorage, a: &ArtifactRef) {
        publish_concept_artifact_fixture(
            storage,
            a,
            ChangeSet {
                position: artifact_position_fixture(),
                scope: Scope::Artifact(a.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![
                    node(a, "lib.rs", "file.Source"),
                    node(a, "lib.rs/f", "code.Function"),
                ],
                edges: vec![contains(a, "lib.rs", "lib.rs/f")],
            },
        )
        .await;
    }

    async fn settings(policy: bool) -> hylla_settings::SettingsDb {
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        hylla_workflow::seed_shipped_defaults(&db)
            .await
            .expect("shipped defaults");
        if policy {
            db.setting_set(
                hylla_config::CONCEPT_ANALOGY_POLICY_KEY,
                &serde_json::json!({
                    "thresholds": {
                        "hylla-mcp-test-embedding-model": {"embed": 0.5, "judge": 0.0},
                        JUDGE_MODEL: {"embed": 0.0, "judge": 0.6},
                        STRICT_MODEL: {"embed": 0.0, "judge": 0.95},
                    },
                    "budget": 10,
                }),
            )
            .await
            .expect("policy");
        }
        db
    }

    async fn server_with(
        policy: bool,
        scope: ScopeBinding,
    ) -> (HyllaServer, ArtifactRef, ArtifactRef) {
        let code = artifact("github.com/me/code");
        let paper = artifact("github.com/me/paper");
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        seed_file(&storage, &code).await;
        seed_file(&storage, &paper).await;
        let server = HyllaServer::new(scope, Arc::new(storage))
            .with_settings(settings(policy).await)
            .with_prompt_profile(hylla_settings::DEFAULT_PROFILE.clone());
        (server, code, paper)
    }

    async fn server(policy: bool) -> (HyllaServer, ArtifactRef, ArtifactRef) {
        server_with(policy, ScopeBinding::unrestricted()).await
    }

    fn submit(
        a: &ArtifactRef,
        container: Option<&str>,
        name: &str,
        node_ids: Vec<String>,
    ) -> SubmitConceptsParams {
        SubmitConceptsParams {
            corpus_position: corpus_position_fixture(),
            artifact_id: a.artifact_id.to_string(),
            branch: a.branch.to_string(),
            edge_version: 1,
            concepts: vec![ConceptRequestParam {
                name: name.into(),
                summary: format!("A grounded account of {name} in this artifact."),
                domain: "test".into(),
                node_ids,
                selection: SenseSelectionParam::Auto {},
            }],
            node_id: container.map(|c| id(a, c).to_string()),
        }
    }

    fn feed(a: &ArtifactRef, claim: Option<u32>) -> ConceptFeedParams {
        ConceptFeedParams {
            artifact_id: a.artifact_id.to_string(),
            branch: a.branch.to_string(),
            version_pin: None,
            version_range: None,
            claim: claim.map(|max_units| ConceptClaimParam {
                caller_id: "drive".into(),
                max_units,
                release: Vec::new(),
            }),
        }
    }

    fn verdict_feed(a: &ArtifactRef, claim: Option<u32>) -> ConceptVerdictReadyParams {
        let feed = feed(a, claim);
        ConceptVerdictReadyParams {
            artifact_id: feed.artifact_id,
            branch: feed.branch,
            version_pin: feed.version_pin,
            version_range: feed.version_range,
            claim: feed.claim,
            corpus_position: corpus_position_fixture(),
        }
    }

    fn context(a: &ArtifactRef, item: &str) -> ConceptContextParams {
        ConceptContextParams {
            artifact_id: a.artifact_id.to_string(),
            branch: a.branch.to_string(),
            version_pin: None,
            version_range: None,
            node_id: item.to_owned(),
        }
    }

    fn items(units: &[ConceptUnitDto]) -> Vec<String> {
        units.iter().flat_map(|u| u.node_ids.clone()).collect()
    }

    async fn corpus_edges(server: &HyllaServer, kind: &str) -> Vec<Edge> {
        server
            .storage()
            .edges(EdgeQuery {
                scope: Some(Scope::Corpus),
                kinds: vec![kind.into()],
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("edges")
    }

    /// Extract on two artifacts' containers, then judge the one pair that
    /// queues — each through the tool a workflow step drives.
    #[tokio::test]
    async fn containers_extract_then_the_queued_pair_is_judged() {
        let (server, code, paper) = server(true).await;

        let offered = server
            .run_concept_extract_feed(feed(&paper, None))
            .await
            .unwrap();
        assert_eq!(
            items(&offered.units),
            vec![id(&paper, "lib.rs").to_string()]
        );
        assert_eq!(offered.totals.containers, 1);

        let prompt = server
            .run_concept_extract_context(context(&paper, &id(&paper, "lib.rs").to_string()))
            .await
            .expect("extract context")
            .prompt
            .expect("a declared body");
        assert!(prompt.contains("extract the distinct concepts"), "{prompt}");
        let fence = prompt.rfind("⟪HYLLA_DATA⟫").expect("fenced");
        assert!(prompt.rfind("the summary of lib.rs/f").expect("child") > fence);

        let first = server
            .run_submit_concepts(submit(&paper, Some("lib.rs"), "Bisection", Vec::new()))
            .await
            .expect("first extract");
        assert_eq!(first.container_marked, Some(true));
        assert_eq!(first.prefilter.queued, 0, "nothing in another artifact yet");
        assert!(
            items(
                &server
                    .run_concept_extract_feed(feed(&paper, None))
                    .await
                    .unwrap()
                    .units
            )
            .is_empty(),
            "an extracted container leaves the feed"
        );

        let second = server
            .run_submit_concepts(submit(&code, Some("lib.rs"), "Binary Search", Vec::new()))
            .await
            .expect("second extract");
        assert_eq!(second.prefilter.queued, 1, "{:?}", second.prefilter);
        assert_eq!(corpus_edges(&server, "analogy-candidate").await.len(), 1);

        let ready = server
            .run_concept_verdict_ready(verdict_feed(&code, Some(5)))
            .await
            .unwrap();
        assert_eq!(ready.totals.pending, 1);
        let pair = items(&ready.units).remove(0);
        let judge_prompt = server
            .run_concept_verdict_context(context(&code, &pair))
            .await
            .expect("judge context")
            .prompt
            .expect("a declared body");
        let fence = judge_prompt.rfind("⟪HYLLA_DATA⟫").expect("fenced");
        for name in ["binary-search", "bisection"] {
            assert!(
                judge_prompt.rfind(name).expect(name) > fence,
                "{judge_prompt}"
            );
        }

        let verdict = server
            .run_submit_concept_verdict(verdict_params(&code, &pair, JUDGE_MODEL, 0.8))
            .await
            .expect("verdict");
        assert_eq!(verdict.decision, "accepted");
        assert_eq!(verdict.judge_threshold, 0.6);
        let accepted = corpus_edges(&server, "analogous-to").await;
        assert_eq!(accepted.len(), 1);
        assert_eq!(
            accepted[0].algo_provenance.as_str(),
            "concept-judge@judge-model"
        );

        let after = server
            .run_concept_verdict_ready(verdict_feed(&code, None))
            .await
            .unwrap();
        assert!(after.units.is_empty());
        assert_eq!(after.totals.judged, 1);
    }

    /// A verdict is held to the threshold of the model that judged it, and its
    /// provenance names that model: the same confidence clears one model's
    /// threshold and not another's. A blank route or an undeclared model is
    /// refused before anything is written.
    #[tokio::test]
    async fn a_verdict_is_held_to_the_model_that_judged_it() {
        for (model, decision, threshold) in [
            (JUDGE_MODEL, "accepted", 0.6),
            (STRICT_MODEL, "rejected", 0.95),
        ] {
            let (server, code, paper) = server(true).await;
            server
                .run_submit_concepts(submit(&paper, Some("lib.rs"), "Bisection", Vec::new()))
                .await
                .unwrap();
            server
                .run_submit_concepts(submit(&code, Some("lib.rs"), "Binary Search", Vec::new()))
                .await
                .unwrap();
            let pair = items(
                &server
                    .run_concept_verdict_ready(verdict_feed(&code, None))
                    .await
                    .unwrap()
                    .units,
            )
            .remove(0);

            let mut blank = verdict_params(&code, &pair, " ", 0.8);
            let err = server
                .run_submit_concept_verdict(verdict_params(&code, &pair, " ", 0.8))
                .await
                .expect_err("blank model");
            assert_eq!(
                rmcp::ErrorData::from(err).data.expect("tag")["hylla_error"],
                "invalid-judge-route"
            );
            blank.spawn_model = "an-undeclared-model".into();
            server
                .run_submit_concept_verdict(blank)
                .await
                .expect_err("no declared threshold");

            let verdict = server
                .run_submit_concept_verdict(verdict_params(&code, &pair, model, 0.8))
                .await
                .expect("verdict");
            assert_eq!(verdict.decision, decision, "{model}");
            assert_eq!(verdict.judge_threshold, threshold);
            let kind = if decision == "accepted" {
                "analogous-to"
            } else {
                "analogy-rejected"
            };
            let written = corpus_edges(&server, kind).await;
            assert_eq!(written.len(), 1, "{model}");
            assert_eq!(
                written[0].algo_provenance.as_str(),
                format!("{JUDGE_ROUTE}@{model}")
            );
        }
    }

    /// A pinned extract may only write on its container; naming another node
    /// is refused before anything is written.
    #[tokio::test]
    async fn a_pinned_extract_naming_another_node_writes_nothing() {
        let (server, code, _) = server(true).await;
        let err = server
            .run_submit_concepts(submit(
                &code,
                Some("lib.rs"),
                "Binary Search",
                vec![id(&code, "lib.rs/f").to_string()],
            ))
            .await
            .expect_err("foreign node");
        assert!(
            matches!(err, ConceptToolError::NodeOutOfPin { .. }),
            "{err:?}"
        );
        let concepts: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(Scope::Corpus),
                kinds: vec!["concept.Concept".into()],
                ..Default::default()
            })
            .try_collect()
            .await
            .unwrap();
        assert!(concepts.is_empty());
        assert_eq!(
            rmcp::ErrorData::from(err).data.expect("tag")["hylla_error"],
            "node-out-of-scope"
        );
    }

    /// An extract bound to a unit is refused before anything is written: only
    /// a container is ever an extract item.
    #[tokio::test]
    async fn an_extract_bound_to_a_unit_writes_nothing() {
        let (server, code, _) = server(true).await;
        let err = server
            .run_submit_concepts(submit(&code, Some("lib.rs/f"), "Binary Search", Vec::new()))
            .await
            .expect_err("a unit");
        assert_eq!(
            rmcp::ErrorData::from(err).data.expect("tag")["hylla_error"],
            "item-not-offered"
        );
        let concepts: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(Scope::Corpus),
                ..Default::default()
            })
            .try_collect()
            .await
            .unwrap();
        assert!(concepts.is_empty(), "{concepts:?}");
    }

    /// With a pair to score and no declared policy, the submission is refused
    /// loudly and names the row to declare; no candidate is written.
    #[tokio::test]
    async fn pairs_to_score_without_a_declared_policy_is_a_loud_refusal() {
        let (server, code, paper) = server(false).await;
        server
            .run_submit_concepts(submit(&paper, Some("lib.rs"), "Bisection", Vec::new()))
            .await
            .expect("nothing to compare yet, so no policy is needed");
        let err = server
            .run_submit_concepts(submit(&code, Some("lib.rs"), "Binary Search", Vec::new()))
            .await
            .expect_err("a pair to score");
        assert!(
            matches!(err, ConceptToolError::AnalogyPolicyUndeclared { .. }),
            "{err:?}"
        );
        assert!(corpus_edges(&server, "analogy-candidate").await.is_empty());
        let wire = rmcp::ErrorData::from(err);
        assert_eq!(
            wire.data.expect("tag")["hylla_error"],
            "concept-analogy-policy-undeclared"
        );
        assert!(
            wire.message.contains("concepts.analogy_policy"),
            "{}",
            wire.message
        );
    }

    /// A unit is never an extract item: its context is refused.
    #[tokio::test]
    async fn a_unit_is_not_an_extract_item() {
        let (server, code, _) = server(true).await;
        let err = server
            .run_concept_extract_context(context(&code, &id(&code, "lib.rs/f").to_string()))
            .await
            .expect_err("a unit");
        assert!(
            matches!(err, ConceptToolError::NotOffered { .. }),
            "{err:?}"
        );
    }

    /// A claim bounds how many items one call returns.
    #[tokio::test]
    async fn a_claim_bounds_the_feed() {
        let (server, code, _) = server(true).await;
        let none = server
            .run_concept_extract_feed(feed(&code, Some(0)))
            .await
            .unwrap();
        assert!(none.units.is_empty());
        assert_eq!(none.totals.ready, 1);
        assert_eq!(none.released, Some(Vec::new()));
    }

    /// A verdict out of [0, 1] and a second verdict are refused; a judge bound
    /// to an artifact that expresses neither end cannot judge the pair.
    #[tokio::test]
    async fn verdict_refusals() {
        use crate::authority::{AuthorityBinding, VersionPin};

        let (server, code, paper) = server(true).await;
        server
            .run_submit_concepts(submit(&paper, Some("lib.rs"), "Bisection", Vec::new()))
            .await
            .unwrap();
        server
            .run_submit_concepts(submit(&code, Some("lib.rs"), "Binary Search", Vec::new()))
            .await
            .unwrap();
        let pair = items(
            &server
                .run_concept_verdict_ready(verdict_feed(&code, None))
                .await
                .unwrap()
                .units,
        )
        .remove(0);
        let verdict = |confidence: f64| verdict_params(&code, &pair, JUDGE_MODEL, confidence);
        let err = server
            .run_submit_concept_verdict(verdict(1.5))
            .await
            .expect_err("out of range");
        assert_eq!(
            rmcp::ErrorData::from(err).data.expect("tag")["hylla_error"],
            "invalid-verdict-confidence"
        );
        server
            .run_submit_concept_verdict(verdict(0.3))
            .await
            .expect("below threshold");
        assert_eq!(corpus_edges(&server, "analogy-rejected").await.len(), 1);
        let err = server
            .run_submit_concept_verdict(verdict(0.9))
            .await
            .expect_err("already judged");
        assert_eq!(
            rmcp::ErrorData::from(err).data.expect("tag")["hylla_error"],
            "analogy-pair-not-pending"
        );

        // A second queued pair, judged by a spawn bound to a third artifact.
        let other = artifact("github.com/me/other");
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        for a in [&code, &paper, &other] {
            seed_file(&storage, a).await;
        }
        let unbound = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_settings(settings(true).await)
            .with_prompt_profile(hylla_settings::DEFAULT_PROFILE.clone());
        unbound
            .run_submit_concepts(submit(&paper, Some("lib.rs"), "Bisection", Vec::new()))
            .await
            .unwrap();
        unbound
            .run_submit_concepts(submit(&code, Some("lib.rs"), "Binary Search", Vec::new()))
            .await
            .unwrap();
        let pair = items(
            &unbound
                .run_concept_verdict_ready(verdict_feed(&code, None))
                .await
                .unwrap()
                .units,
        )
        .remove(0);
        let bound = HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(AuthorityBinding {
                artifact: other.clone(),
                version_pin: VersionPin::Snapshot(Snapshot::committed(1).unwrap()),
                version_range: None,
                identity: None,
            })),
            unbound.storage.clone(),
        )
        .with_settings(settings(true).await);
        let err = bound
            .run_submit_concept_verdict(verdict_params(&other, &pair, JUDGE_MODEL, 0.9))
            .await
            .expect_err("out of scope");
        assert!(
            matches!(err, ConceptToolError::PairOutOfScope { .. }),
            "{err:?}"
        );
        assert!(corpus_edges(&unbound, "analogous-to").await.is_empty());
    }

    /// A repoint takes a member from a sense, so that sense may now share no
    /// artifact with senses it overlapped before; the refine queues the pairs
    /// that opens.
    #[tokio::test]
    async fn a_repoint_queues_the_pairs_it_opens() {
        let (server, code, paper) = server(true).await;
        let sense_of = |out: SubmitConceptsOutput| out.outcomes[0].sense_id.clone();
        let halving = sense_of(
            server
                .run_submit_concepts(submit(
                    &code,
                    None,
                    "Halving",
                    vec![id(&code, "lib.rs").to_string()],
                ))
                .await
                .unwrap(),
        );
        let mut also_paper = submit(
            &paper,
            None,
            "Halving",
            vec![id(&paper, "lib.rs").to_string()],
        );
        also_paper.concepts[0].selection = SenseSelectionParam::Exact {
            sense_id: halving.clone(),
        };
        server.run_submit_concepts(also_paper).await.unwrap();
        server
            .run_submit_concepts(submit(
                &paper,
                None,
                "Bisection",
                vec![id(&paper, "lib.rs/f").to_string()],
            ))
            .await
            .unwrap();
        let target = sense_of(
            server
                .run_submit_concepts(submit(
                    &paper,
                    None,
                    "Target",
                    vec![id(&paper, "lib.rs/f").to_string()],
                ))
                .await
                .unwrap(),
        );
        assert!(
            corpus_edges(&server, "analogy-candidate").await.is_empty(),
            "every sense shares an artifact with every other"
        );

        let out = server
            .run_concept_refine(ConceptRefineParams {
                corpus_position: corpus_position_fixture(),
                refine: RefineOpParam::Repoint {
                    member_id: id(&paper, "lib.rs").to_string(),
                    from: halving,
                    to: target,
                },
                at_band: 2,
            })
            .await
            .expect("repoint");
        assert_eq!(out.prefilter.queued, 2, "{:?}", out.prefilter);
        assert_eq!(corpus_edges(&server, "analogy-candidate").await.len(), 2);
    }

    /// The refine is orch-only; unbound, it merges across artifacts in one
    /// transaction and reports what moved.
    #[tokio::test]
    async fn refine_is_orch_only_and_merges_across_artifacts() {
        use crate::authority::{AuthorityBinding, VersionPin};

        let (server, code, paper) = server(true).await;
        let a = server
            .run_submit_concepts(submit(
                &code,
                None,
                "Halving",
                vec![id(&code, "lib.rs").to_string()],
            ))
            .await
            .unwrap()
            .outcomes
            .remove(0)
            .sense_id;
        let b = server
            .run_submit_concepts(submit(
                &paper,
                None,
                "Bisection",
                vec![id(&paper, "lib.rs").to_string()],
            ))
            .await
            .unwrap()
            .outcomes
            .remove(0)
            .sense_id;
        let params = || ConceptRefineParams {
            corpus_position: corpus_position_fixture(),
            refine: RefineOpParam::Merge {
                from: a.clone(),
                to: b.clone(),
            },
            at_band: 2,
        };

        let bound = HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(AuthorityBinding {
                artifact: code.clone(),
                version_pin: VersionPin::Snapshot(Snapshot::committed(1).unwrap()),
                version_range: None,
                identity: None,
            })),
            server.storage.clone(),
        );
        let err = bound.run_concept_refine(params()).await.expect_err("bound");
        assert!(matches!(err, ConceptToolError::RefineForbidden), "{err:?}");

        let out = server.run_concept_refine(params()).await.expect("merge");
        assert_eq!(out.senses_retired, vec![a.clone()]);
        assert_eq!(out.memberships_closed, 1);
        assert_eq!(out.memberships_opened, 1);
        assert_eq!(out.artifact_scopes, 1);
    }
}
