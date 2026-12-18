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
    ExtractFeedError, JudgeRouteField, PairCard, ScopedPairError, SubmittedVerdict,
    VerdictDecision, VerdictSubmission, VerdictSubmitError, extract_feed, land_recorded_verdicts,
    pending_pairs, refine_concepts, submit_judge_verdict,
};
use hylla_concept::{ConceptSenseId, RefineOp};
use hylla_model::Scope;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::concepts::{ConceptToolError, ServerConceptHost};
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

/// One item of a concept feed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConceptUnitDto {
    /// The one item: a container id, or an analogy pair id.
    pub node_ids: Vec<String>,
}

/// Where the extract feed stands.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExtractTotals {
    /// The containers in the artifact the caller may see.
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
    /// Visible nodes in the artifact still owed a summary;
    /// while non-zero nothing is ready.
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
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubmitConceptVerdictParams {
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
        description = "Lists the containers (modules, packages, files and up) of an artifact that are owed a concept-extract agent: none while a visible node still needs a summary that enrichment can produce at the pin. Work blocked by a dangling dependency does not hold the feed. A completed container is omitted until its grounding changes. It refuses and lists nothing when no concept analogy policy is set, or the policy has no thresholds for the embedding model in use. claim bounds the count; items are not leased."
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
        description = "Lists the analogy pairs the embeddings prefilter queued that still await a verdict, where the artifact expresses either concept, highest score first. claim bounds the count; items are not leased."
    )]
    async fn hylla_concept_verdict_ready_tool(
        &self,
        Parameters(params): Parameters<ConceptFeedParams>,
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
        let frontier = extract_feed(
            &ServerConceptHost(self),
            self.storage(),
            self.eligibility()?,
            &bounded.artifact_ref,
            bounded.at,
            &|kind| super::search::visible(self.scope(), kind, None),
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
        let visible = |kind: &str| super::search::visible(self.scope(), kind, None);
        // Visibility is judged on the pinned row before the row is judged as a
        // target: a hidden node is never offered, and no refusal may say what
        // its kind is.
        // Hidden and missing nodes get the same reply. Filtering after the
        // read does not guarantee equal timing here or in submit's target
        // and source checks (card 39446309-fb7a-4584-a46d-eddd0b36b29d).
        let target = match hylla_enrich::handlers::context::read_node_at(
            &adapter, &scope, &node_id, bounded.at,
        )
        .await
        {
            Ok(target) if visible(target.core.kind.as_str()) => target,
            Ok(_) | Err(hylla_enrich::HandlerError::NotFound { .. }) => {
                return Err(ConceptToolError::NotOffered {
                    item: params.node_id,
                    feed: "hylla_concept_extract_feed",
                });
            }
            Err(err) => return Err(hylla_concept::handlers::ExtractReadyError::from(err).into()),
        };
        let policy = self.eligibility()?;
        // The feed offers containers alone; anything else asked for here was
        // never an item, so its context is never built.
        let is_container = policy
            .is_container(&target.core)
            .map_err(|err| self.undeclared(err))?;
        if !is_container {
            return Err(ConceptToolError::NotOffered {
                item: params.node_id,
                feed: "hylla_concept_extract_feed",
            });
        }
        // Past the target a failure is told in fixed words, as the enrichment
        // context tells it: its raw detail may name rows the caller may not see.
        let ctx = match hylla_enrich::handlers::context::enrichment_context_from_pinned_target(
            &adapter, policy, &scope, target, bounded.at,
        )
        .await
        {
            Ok(ctx) => ctx,
            Err(err @ hylla_enrich::HandlerError::TargetIneligible { .. }) => {
                return Err(super::enrich::EnrichToolError::Handler(err).into());
            }
            Err(hylla_enrich::HandlerError::Eligibility(err)) => {
                return Err(self.undeclared(err).into());
            }
            Err(_) => return Err(super::enrich::EnrichToolError::ContextUnavailable.into()),
        };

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
            .concept_body(&group, EXTRACT_ACTION, "the concept-extract prompt")
            .await?;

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
                action: EXTRACT_ACTION,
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
        params: ConceptFeedParams,
    ) -> Result<VerdictReadyOutput, ConceptToolError> {
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let (max, released) = limit(params.claim.as_ref());
        // Every pair joins two concepts, so a caller that may not see concepts
        // is handed none and counts none.
        if !super::search::visible(self.scope(), CONCEPT_KIND, None) {
            return Ok(VerdictReadyOutput {
                units: Vec::new(),
                released,
                totals: VerdictTotals {
                    pending: 0,
                    judged: 0,
                    stale: 0,
                    landed: 0,
                },
            });
        }
        let queue = pending_pairs(self.storage(), Some(&bounded.artifact_ref)).await?;
        // A verdict whose writer stopped after its record is already decided;
        // its edge is finished here from the record, never re-judged.
        let landed = if queue.unlanded > 0 {
            self.scope()
                .check_write(CONCEPT_KIND)
                .map_err(|e| ConceptToolError::Authority(e.into()))?;
            land_recorded_verdicts(self.storage()).await?
        } else {
            0
        };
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

    /// The concept body at `action`: the stored row, else the shipped body
    /// beneath the store. Neither is the loud `PromptNotFound` that names the
    /// coordinate.
    async fn concept_body(
        &self,
        group: &hylla_settings::ProfileName,
        action: &str,
        purpose: &'static str,
    ) -> Result<String, ConceptToolError> {
        let settings = self
            .settings
            .as_ref()
            .ok_or(ConceptToolError::SettingsNotConfigured { purpose })?;
        crate::prompt_profile::stored_or_shipped_body(settings, group, CONCEPT_NODE_TYPE, action)
            .await?
            .ok_or_else(|| {
                hylla_settings::SettingsError::PromptNotFound {
                    prompt_group: group.clone(),
                    node_type: CONCEPT_NODE_TYPE.to_owned(),
                    action: action.to_owned(),
                }
                .into()
            })
    }

    /// The pair `raw` names, checked pending and in the bound artifact's
    /// scope. An unbound caller may name any pending pair.
    async fn scoped_pair(
        &self,
        raw: &str,
        artifact: &hylla_model::ArtifactRef,
    ) -> Result<hylla_concept::handlers::PairContext, ConceptToolError> {
        Ok(hylla_concept::handlers::scoped_pair(
            self.storage(),
            raw,
            artifact,
            self.scope().authority.is_some(),
        )
        .await?)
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
        if !super::search::visible(self.scope(), CONCEPT_KIND, None) {
            return Err(ConceptToolError::NotOffered {
                item: params.node_id,
                feed: "hylla_concept_verdict_ready",
            });
        }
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
            .concept_body(&group, JUDGE_ACTION, "the concept judge prompt")
            .await?;
        let content = format!("{}\n\n{}", card_text("A", &ctx.a), card_text("B", &ctx.b));
        let prompt =
            hylla_llm::prompts::render::render_node_prompt(&body, &content).map_err(|source| {
                super::enrich::EnrichToolError::UnfencedTemplate {
                    group: group.as_str().to_owned(),
                    node_type: CONCEPT_NODE_TYPE.to_owned(),
                    action: JUDGE_ACTION,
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
        // A `Wm` write funnels the same authority gate every read does, so a
        // judge bound to one artifact cannot write a verdict for another's pair.
        let bounded = self
            .resolve_authority(params.artifact_id, params.branch, Some("@LATEST"), None)
            .await?;
        self.scope()
            .check_write(CONCEPT_KIND)
            .map_err(|e| ConceptToolError::Authority(e.into()))?;
        let SubmittedVerdict {
            recorded,
            judge_threshold,
        } = submit_judge_verdict(
            self.storage(),
            &ServerConceptHost(self),
            &bounded.artifact_ref,
            self.scope().authority.is_some(),
            VerdictSubmission {
                pair: params.node_id,
                agent_type: params.spawn_agent_type,
                model: params.spawn_model,
                analogous: params.analogous,
                confidence: params.confidence,
                rationale: params.rationale,
            },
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
            self.content_embedding().await?;
        }
        let outcome = refine_concepts(self.storage(), &op, at).await?;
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
            .queue_analogy_candidates("hylla_concept_refine".to_owned(), &shrunk)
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

impl From<ScopedPairError> for ConceptToolError {
    fn from(err: ScopedPairError) -> Self {
        match err {
            ScopedPairError::InvalidPair(err) => Self::InvalidPair(err),
            ScopedPairError::Queue(err) => Self::Queue(err),
            ScopedPairError::PairOutOfScope { pair, artifact } => {
                Self::PairOutOfScope { pair, artifact }
            }
        }
    }
}

impl From<ExtractFeedError<ConceptToolError>> for ConceptToolError {
    fn from(err: ExtractFeedError<ConceptToolError>) -> Self {
        match err {
            ExtractFeedError::Declaration(err) => err.into(),
            ExtractFeedError::Extract(err) => err.into(),
        }
    }
}

impl From<VerdictSubmitError<ConceptToolError>> for ConceptToolError {
    fn from(err: VerdictSubmitError<ConceptToolError>) -> Self {
        match err {
            VerdictSubmitError::Pair(err) => err.into(),
            VerdictSubmitError::BlankJudgeRoute { field } => Self::BlankJudgeRoute {
                field: match field {
                    JudgeRouteField::AgentType => "spawn_agent_type",
                    JudgeRouteField::Model => "spawn_model",
                },
            },
            VerdictSubmitError::Queue(err) => Self::Queue(err),
            VerdictSubmitError::Policy(err) => err.into(),
        }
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
    use super::*;
    use crate::ScopeBinding;

    const JUDGE_ROUTE: &str = "concept-judge";
    const JUDGE_MODEL: &str = "judge-model";
    /// A second judging model whose declared threshold is stricter.
    const STRICT_MODEL: &str = "strict-model";

    fn verdict_params(
        a: &ArtifactRef,
        pair: &str,
        model: &str,
        confidence: f64,
    ) -> SubmitConceptVerdictParams {
        SubmitConceptVerdictParams {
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
            position: None,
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
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        }
    }

    /// One summarized file holding one summarized function.
    async fn seed_file(storage: &SqliteStorage, a: &ArtifactRef) {
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(a.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![
                    node(a, "lib.rs", "file.Source"),
                    node(a, "lib.rs/f", "code.Function"),
                ],
                edges: vec![contains(a, "lib.rs", "lib.rs/f")],
            })
            .await
            .expect("seed");
    }

    async fn settings(policy: bool) -> hylla_settings::SettingsDb {
        settings_seeded(policy, true).await
    }

    /// A settings store, holding the shipped rows only when `seeded`.
    async fn settings_seeded(policy: bool, seeded: bool) -> hylla_settings::SettingsDb {
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        if seeded {
            hylla_workflow::seed_shipped_defaults(&db)
                .await
                .expect("shipped defaults");
        }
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
            .run_concept_verdict_ready(feed(&code, Some(5)))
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
            .run_concept_verdict_ready(feed(&code, None))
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
                    .run_concept_verdict_ready(feed(&code, None))
                    .await
                    .unwrap()
                    .units,
            )
            .remove(0);

            let mut blank = verdict_params(&code, &pair, " ", 0.8);
            let err = server
                .run_submit_concept_verdict(blank.clone())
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

    /// A node the caller may not see is refused before anything is written,
    /// in the reply a node missing from the artifact gets, at the same point
    /// of the checks: as the pinned container, as an `expresses` target,
    /// behind a missing target, beside an invalid concept, and when the node
    /// is live only at head.
    #[tokio::test]
    async fn a_hidden_node_is_refused_as_a_missing_one_and_writes_nothing() {
        type Build = fn(&ArtifactRef, &str) -> SubmitConceptsParams;
        let cases: [(&str, &str, bool, &str, &str, &str, Build); 5] = [
            (
                "a hidden target live only at head",
                "code.Function",
                true,
                "lib.rs/h",
                "lib.rs/gone",
                "concept-source-invalid",
                |a, t| submit(a, None, "Bisection", vec![id(a, t).to_string()]),
            ),
            (
                "a hidden pinned container",
                "file.Source",
                false,
                "lib.rs",
                "gone.rs",
                "item-not-offered",
                |a, t| submit(a, Some(t), "Bisection", Vec::new()),
            ),
            (
                "a hidden expresses target",
                "code.Function",
                false,
                "lib.rs/f",
                "lib.rs/gone",
                "concept-source-invalid",
                |a, t| submit(a, None, "Bisection", vec![id(a, t).to_string()]),
            ),
            (
                "a hidden target behind a missing one",
                "code.Function",
                false,
                "lib.rs/f",
                "lib.rs/gone",
                "concept-source-invalid",
                |a, t| {
                    submit(
                        a,
                        None,
                        "Bisection",
                        vec![id(a, "lib.rs/absent").to_string(), id(a, t).to_string()],
                    )
                },
            ),
            (
                "a hidden target of an invalid concept",
                "code.Function",
                false,
                "lib.rs/f",
                "lib.rs/gone",
                "concept-candidate-invalid",
                |a, t| submit(a, None, "", vec![id(a, t).to_string()]),
            ),
        ];
        for (case, hidden_kind, working, hidden, missing, tag, build) in cases {
            let (server, _, paper) = server_with(true, hiding(hidden_kind)).await;
            if working {
                let mut at_head = node(&paper, hidden, hidden_kind);
                at_head.version = SnapshotWindow::open(Snapshot::working(1, 1).unwrap());
                server
                    .storage()
                    .advance_working_set(vec![hylla_storage::WorkingSetOp::Open(
                        hylla_storage::WorkingOpen { node: at_head },
                    )])
                    .await
                    .expect("open the working row");
            }
            let hidden_wire = rmcp::ErrorData::from(
                server
                    .run_submit_concepts(build(&paper, hidden))
                    .await
                    .expect_err(case),
            );
            let missing_wire = rmcp::ErrorData::from(
                server
                    .run_submit_concepts(build(&paper, missing))
                    .await
                    .expect_err(case),
            );

            assert_eq!(hidden_wire.code, missing_wire.code, "{case}");
            assert_eq!(
                hidden_wire.data.clone().expect("tag")["hylla_error"],
                tag,
                "{case}"
            );
            assert_eq!(hidden_wire.data, missing_wire.data, "{case}");
            assert_eq!(
                hidden_wire.message.replace(
                    &id(&paper, hidden).to_string(),
                    &id(&paper, missing).to_string()
                ),
                missing_wire.message,
                "{case}"
            );
            let corpus: Vec<Node> = server
                .storage()
                .nodes(NodeQuery {
                    scope: Some(Scope::Corpus),
                    ..Default::default()
                })
                .try_collect()
                .await
                .expect("corpus nodes");
            assert!(corpus.is_empty(), "{case}: {corpus:?}");
            let expresses: Vec<Edge> = server
                .storage()
                .edges(EdgeQuery {
                    scope: Some(Scope::Artifact(paper.clone())),
                    kinds: vec!["expresses".into()],
                    ..Default::default()
                })
                .try_collect()
                .await
                .expect("expresses edges");
            assert!(expresses.is_empty(), "{case}: {expresses:?}");
        }
    }

    /// A context asked for a node the caller may not see gets the reply a
    /// node missing from the artifact gets.
    #[tokio::test]
    async fn a_hidden_node_s_context_is_refused_as_a_missing_one() {
        let (server, _, paper) = server_with(true, hiding("file.Source")).await;
        let hidden = id(&paper, "lib.rs").to_string();
        let missing = id(&paper, "gone.rs").to_string();

        let hidden_wire = rmcp::ErrorData::from(
            server
                .run_concept_extract_context(context(&paper, &hidden))
                .await
                .expect_err("a hidden node"),
        );
        let missing_wire = rmcp::ErrorData::from(
            server
                .run_concept_extract_context(context(&paper, &missing))
                .await
                .expect_err("a missing node"),
        );

        assert_eq!(hidden_wire.code, missing_wire.code);
        assert_eq!(
            hidden_wire.data.clone().expect("tag")["hylla_error"],
            "item-not-offered"
        );
        assert_eq!(hidden_wire.data, missing_wire.data);
        assert_eq!(
            hidden_wire.message.replace(&hidden, &missing),
            missing_wire.message
        );
    }

    /// A caller that may not see concepts is handed no pair and counts none,
    /// and a pair's prompt is refused it as never offered.
    #[tokio::test]
    async fn a_caller_that_may_not_see_concepts_is_handed_no_pair() {
        let (server, code, paper) = server(true).await;
        server
            .run_submit_concepts(submit(&paper, Some("lib.rs"), "Bisection", Vec::new()))
            .await
            .expect("first extract");
        server
            .run_submit_concepts(submit(&code, Some("lib.rs"), "Binary Search", Vec::new()))
            .await
            .expect("second extract");
        let pair = items(
            &server
                .run_concept_verdict_ready(feed(&code, None))
                .await
                .expect("verdict feed")
                .units,
        )
        .remove(0);
        let hidden = HyllaServer::new(hiding("concept.Concept"), server.storage.clone())
            .with_settings(settings(true).await)
            .with_prompt_profile(hylla_settings::DEFAULT_PROFILE.clone());

        let ready = hidden
            .run_concept_verdict_ready(feed(&code, None))
            .await
            .expect("verdict feed");
        assert!(ready.units.is_empty(), "{:?}", items(&ready.units));
        let VerdictTotals {
            pending,
            judged,
            stale,
            landed,
        } = ready.totals;
        assert_eq!((pending, judged, stale, landed), (0, 0, 0, 0));

        let err = hidden
            .run_concept_verdict_context(context(&code, &pair))
            .await
            .expect_err("a pair of hidden concepts");
        assert!(
            matches!(
                err,
                ConceptToolError::NotOffered {
                    feed: "hylla_concept_verdict_ready",
                    ..
                }
            ),
            "{err:?}"
        );
        assert_eq!(
            rmcp::ErrorData::from(err).data.expect("tag")["hylla_error"],
            "item-not-offered"
        );
    }

    /// A container whose context cannot be built is refused in fixed words
    /// that name nothing the build read.
    #[tokio::test]
    async fn a_context_that_cannot_be_built_is_refused_in_fixed_words() {
        let (server, _, paper) = server(true).await;
        dangle(&server, &paper, "lib.rs").await;

        let err = server
            .run_concept_extract_context(context(&paper, &id(&paper, "lib.rs").to_string()))
            .await
            .expect_err("a dangling child");
        let wire = rmcp::ErrorData::from(err);
        assert_eq!(wire.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
        assert_eq!(wire.message, "enrichment context unavailable");
        assert!(wire.data.is_none(), "{:?}", wire.data);
    }

    /// A node that is not a container is refused as never offered before its
    /// context is built: a build that would fail is never reached.
    #[tokio::test]
    async fn a_non_container_is_refused_before_its_context_is_built() {
        let (server, _, paper) = server(true).await;
        dangle(&server, &paper, "lib.rs/f").await;

        let err = server
            .run_concept_extract_context(context(&paper, &id(&paper, "lib.rs/f").to_string()))
            .await
            .expect_err("a unit");
        assert!(
            matches!(
                err,
                ConceptToolError::NotOffered {
                    feed: "hylla_concept_extract_feed",
                    ..
                }
            ),
            "{err:?}"
        );
        assert_eq!(
            rmcp::ErrorData::from(err).data.expect("tag")["hylla_error"],
            "item-not-offered"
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

    /// With no policy row the extract feed refuses, in the one text every
    /// refusal for an absent policy shares, and hands out no work; with the
    /// row it hands out the ready container.
    #[tokio::test]
    async fn the_extract_feed_refuses_without_a_declared_policy() {
        let (bare, _, paper) = server(false).await;
        let err = bare
            .run_concept_extract_feed(feed(&paper, None))
            .await
            .expect_err("no policy is declared");
        assert!(
            matches!(err, ConceptToolError::AnalogyPolicyUndeclared { .. }),
            "{err:?}"
        );
        let wire = rmcp::ErrorData::from(err);
        assert_eq!(
            wire.data.expect("tag")["hylla_error"],
            "concept-analogy-policy-undeclared"
        );
        assert_eq!(
            wire.message,
            hylla_concept::policy::undeclared_policy_message(
                hylla_config::CONCEPT_ANALOGY_POLICY_KEY
            )
        );

        let (declared, _, paper) = server(true).await;
        let offered = declared
            .run_concept_extract_feed(feed(&paper, None))
            .await
            .expect("a declared policy");
        assert_eq!(
            items(&offered.units),
            vec![id(&paper, "lib.rs").to_string()]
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

    /// A containment edge from `from` to a child no row holds, so building
    /// `from`'s context fails.
    async fn dangle(server: &HyllaServer, a: &ArtifactRef, from: &str) {
        server
            .storage()
            .apply(ChangeSet {
                scope: Scope::Artifact(a.clone()),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![contains(a, from, &format!("{from}/ghost"))],
            })
            .await
            .expect("seed the dangling edge");
    }

    /// A binding that hides a kind.
    fn hiding(kind: &str) -> ScopeBinding {
        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_deny = std::collections::HashSet::from([kind.to_owned()]);
        binding
    }

    /// A container whose kind the caller may not see is neither handed out
    /// nor counted, and its context is refused as never offered.
    #[tokio::test]
    async fn a_hidden_container_is_neither_offered_nor_counted() {
        let (server, _, paper) = server_with(true, hiding("file.Source")).await;
        let offered = server
            .run_concept_extract_feed(feed(&paper, None))
            .await
            .expect("feed");
        assert!(offered.units.is_empty(), "{:?}", items(&offered.units));
        assert_eq!(offered.totals.containers, 0);
        assert_eq!(offered.totals.ready, 0);

        let err = server
            .run_concept_extract_context(context(&paper, &id(&paper, "lib.rs").to_string()))
            .await
            .expect_err("a hidden container");
        assert!(
            matches!(err, ConceptToolError::NotOffered { .. }),
            "{err:?}"
        );
    }

    /// Visibility is judged before the target is: a hidden node that is no
    /// summary target is refused as never offered, never by a refusal that
    /// names why its kind is ineligible.
    #[tokio::test]
    async fn a_hidden_target_is_refused_before_its_kind_is_judged() {
        let anchor_kind = hylla_model::node::SLOT_ANCHOR_KIND;
        let (server, _, paper) = server_with(true, hiding(anchor_kind)).await;
        server
            .storage()
            .apply(ChangeSet {
                scope: Scope::Artifact(paper.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![node(&paper, "anchor", anchor_kind)],
                edges: Vec::new(),
            })
            .await
            .expect("seed the anchor");

        let err = server
            .run_concept_extract_context(context(&paper, &id(&paper, "anchor").to_string()))
            .await
            .expect_err("a hidden anchor");
        assert!(
            matches!(err, ConceptToolError::NotOffered { .. }),
            "{err:?}"
        );
        let wire = rmcp::ErrorData::from(err);
        assert_eq!(wire.data.expect("tag")["hylla_error"], "item-not-offered");
        assert!(!wire.message.contains(anchor_kind), "{}", wire.message);
    }

    /// On a store nothing seeded, both concept contexts serve the shipped body
    /// beneath the empty store, as the summary context does.
    #[tokio::test]
    async fn the_concept_contexts_serve_the_shipped_bodies_on_an_unseeded_store() {
        let code = artifact("github.com/me/code");
        let paper = artifact("github.com/me/paper");
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        seed_file(&storage, &code).await;
        seed_file(&storage, &paper).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_settings(settings_seeded(true, false).await)
            .with_prompt_profile(hylla_settings::DEFAULT_PROFILE.clone());

        let extract = server
            .run_concept_extract_context(context(&paper, &id(&paper, "lib.rs").to_string()))
            .await
            .expect("extract context")
            .prompt
            .expect("the shipped body");
        assert!(
            extract.contains("extract the distinct concepts"),
            "{extract}"
        );

        server
            .run_submit_concepts(submit(&paper, Some("lib.rs"), "Bisection", Vec::new()))
            .await
            .expect("first extract");
        server
            .run_submit_concepts(submit(&code, Some("lib.rs"), "Binary Search", Vec::new()))
            .await
            .expect("second extract");
        let pair = items(
            &server
                .run_concept_verdict_ready(feed(&code, None))
                .await
                .expect("verdict feed")
                .units,
        )
        .remove(0);
        let judge = server
            .run_concept_verdict_context(context(&code, &pair))
            .await
            .expect("judge context")
            .prompt
            .expect("the shipped body");
        assert!(
            judge.contains("judge whether Concept A and Concept B"),
            "{judge}"
        );
    }

    /// A body refused at render names the action it was read for.
    #[test]
    fn an_unfenced_body_refusal_names_its_action() {
        for action in ["summarize", EXTRACT_ACTION, JUDGE_ACTION] {
            let source = hylla_llm::prompts::render::render_node_prompt(
                &format!("read this: {}", hylla_llm::fence::UNTRUSTED_SLOT),
                "grounding",
            )
            .expect_err("an unfenced slot");
            let err = super::super::enrich::EnrichToolError::UnfencedTemplate {
                group: "default".into(),
                node_type: CONCEPT_NODE_TYPE.into(),
                action,
                source,
            };
            let text = err.to_string();
            assert!(text.contains(&format!(", {action})")), "{action}: {text}");
        }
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
                .run_concept_verdict_ready(feed(&code, None))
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
                .run_concept_verdict_ready(feed(&code, None))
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
