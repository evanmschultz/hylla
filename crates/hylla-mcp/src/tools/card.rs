//! Kanban card tools over the work graph: `hylla_card_{get,comment,ask,outcome}`
//! for a card-pinned agent, `hylla_board_get` for the orchestrator.
//!
//! The card and the author are PINNED: lagom injects `card_id` and `agent_id`
//! as fixed arguments, and the serve that hosts the agent carries the same pair
//! as its [`CardPin`]. The server compares every call against its own pin, so an
//! argument that slipped past the proxy still cannot write as another agent or
//! onto another card.

use futures::TryStreamExt;
use hylla_model::{EdgeQuery, NodeId, NodeQuery};
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// The card and agent one serve is pinned to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardPin {
    card_id: String,
    agent_id: String,
}

/// A card pin that cannot be built.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CardPinError {
    /// One half of the pair was supplied without the other; a card with no
    /// author, or an author with no card, pins nothing an agent cannot forge.
    #[error("partial card pin: {missing} is missing; card_id and agent_id pin together")]
    Partial {
        /// The absent half.
        missing: &'static str,
    },
    /// A supplied half was blank.
    #[error("card pin {field} must not be blank")]
    Blank {
        /// The blank half.
        field: &'static str,
    },
}

impl CardPin {
    /// All-or-none: both halves bind, neither leaves the serve unpinned.
    ///
    /// # Errors
    /// [`CardPinError`] on a partial or blank pair.
    pub fn from_optional_parts(
        card_id: Option<String>,
        agent_id: Option<String>,
    ) -> Result<Option<Self>, CardPinError> {
        match (card_id, agent_id) {
            (None, None) => Ok(None),
            (Some(_), None) => Err(CardPinError::Partial {
                missing: "agent_id",
            }),
            (None, Some(_)) => Err(CardPinError::Partial { missing: "card_id" }),
            (Some(card_id), Some(agent_id)) => {
                if card_id.trim().is_empty() {
                    return Err(CardPinError::Blank { field: "card_id" });
                }
                if agent_id.trim().is_empty() {
                    return Err(CardPinError::Blank { field: "agent_id" });
                }
                Ok(Some(Self { card_id, agent_id }))
            }
        }
    }

    /// The pinned card key.
    #[must_use]
    pub fn card_id(&self) -> &str {
        &self.card_id
    }

    /// The pinned author.
    #[must_use]
    pub fn agent_id(&self) -> &str {
        &self.agent_id
    }
}

/// Card-tool failures; each names what it refused.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CardToolError {
    /// No work graph is wired; answering would invent an empty board.
    #[error("`{tool}` unavailable: no work.db configured on this server")]
    WorkNotConfigured { tool: &'static str },
    /// The serve carries no card pin, so no call can prove which card it owns.
    #[error("`{tool}` refused: this serve is not pinned to a card")]
    NotPinned { tool: &'static str },
    /// The call names a card other than the pinned one.
    #[error("`{tool}` refused on card `{card_id}`: this serve is pinned to card `{pinned}`")]
    CardOutsidePin {
        tool: &'static str,
        card_id: String,
        pinned: String,
    },
    /// The call names an author other than the pinned agent.
    #[error("`{tool}` refused for agent `{agent_id}`: this serve is pinned to agent `{pinned}`")]
    AgentOutsidePin {
        tool: &'static str,
        agent_id: String,
        pinned: String,
    },
    /// The pinned id is not a card in work.db.
    #[error("`{tool}` refused: card `{card_id}` does not exist in work.db")]
    CardNotFound { tool: &'static str, card_id: String },
    /// An orchestrator-only tool was called on a card-pinned (agent) serve.
    #[error("`{tool}` is orchestrator-only; this serve is pinned to card `{pinned}`")]
    OrchOnly { tool: &'static str, pinned: String },
    /// The work graph rejected the read or write.
    #[error("`{tool}` failed: {source}")]
    Work {
        tool: &'static str,
        #[source]
        source: Box<WorkError>,
    },
}

impl CardToolError {
    fn work(tool: &'static str, source: WorkError) -> Self {
        Self::Work {
            tool,
            source: Box::new(source),
        }
    }
}

impl CardToolError {
    fn code(&self) -> &'static str {
        match self {
            Self::WorkNotConfigured { .. } => "work-not-configured",
            Self::NotPinned { .. } => "card-not-pinned",
            Self::CardOutsidePin { .. } => "card-outside-pin",
            Self::AgentOutsidePin { .. } => "agent-outside-pin",
            Self::CardNotFound { .. } => "card-not-found",
            Self::OrchOnly { .. } => "settings-admin-forbidden",
            Self::Work { .. } => "work-graph-failed",
        }
    }
}

impl From<CardToolError> for rmcp::ErrorData {
    fn from(err: CardToolError) -> Self {
        let data = Some(serde_json::json!({ "hylla_error": err.code() }));
        match err {
            CardToolError::Work { .. } | CardToolError::WorkNotConfigured { .. } => {
                rmcp::ErrorData::internal_error(err.to_string(), data)
            }
            _ => rmcp::ErrorData::invalid_params(err.to_string(), data),
        }
    }
}

/// `hylla_card_get` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardGetParams {
    /// The card key; pinned by policy.
    pub card_id: String,
}

/// `hylla_card_{comment,ask,outcome}` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardWriteParams {
    /// The card key; pinned by policy.
    pub card_id: String,
    /// The author; pinned by policy.
    pub agent_id: String,
    /// Free text.
    pub body: String,
}

/// `hylla_board_get` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardGetParams {
    /// Explicit card cap; omitted reads every card. A cut is reported as
    /// `truncated`.
    pub limit: Option<u32>,
}

/// A node written by a card tool.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardWriteOutput {
    /// Deterministic node id.
    pub node_id: String,
    /// Key the id was derived from.
    pub key: String,
    /// Work node kind token.
    pub kind: String,
    /// The card it hangs on.
    pub card_id: String,
    /// Who wrote it.
    pub author: String,
}

/// One comment, outcome, or answer.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WorkEntryDto {
    /// Node id.
    pub node_id: String,
    /// Who wrote it.
    pub author: String,
    /// Free text.
    pub body: String,
}

/// One question and its answers.
#[derive(Debug, Serialize, JsonSchema)]
pub struct QuestionDto {
    /// Node id.
    pub node_id: String,
    /// Who asked.
    pub author: String,
    /// The question.
    pub body: String,
    /// `true` while no answer exists.
    pub open: bool,
    /// Answers, in id order.
    pub answers: Vec<WorkEntryDto>,
}

/// A card with everything hanging on it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardDto {
    /// Card key.
    pub card_id: String,
    /// Card node id.
    pub node_id: String,
    /// Who created the card.
    pub author: String,
    /// Card text. A run's card holds its column here.
    pub body: String,
    /// Title of a card tied to no run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Column of a card tied to no run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// Branch the card's work happens on, once linked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Comments, in id order.
    pub comments: Vec<WorkEntryDto>,
    /// Questions, in id order.
    pub questions: Vec<QuestionDto>,
    /// Outcomes, in id order.
    pub outcomes: Vec<WorkEntryDto>,
}

/// `hylla_board_get` output: every card, drained.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardOutput {
    /// Cards, in id order.
    pub cards: Vec<CardDto>,
    /// `true` iff an explicit `limit` cut cards that exist.
    pub truncated: bool,
}

fn entry(node: WorkNode) -> WorkEntryDto {
    WorkEntryDto {
        node_id: node.id.to_string(),
        author: node.author.as_str().to_owned(),
        body: node.body,
    }
}

/// Sources of `relation` edges ending at `to`, sorted so output order is stable.
async fn sources_into(
    work: &WorkGraph,
    to: &NodeId,
    relation: WorkEdgeKind,
) -> Result<Vec<NodeId>, WorkError> {
    let edges: Vec<hylla_model::Edge> = work
        .storage()
        .edges(EdgeQuery {
            to: Some(to.clone()),
            ..EdgeQuery::default()
        })
        .try_collect()
        .await?;
    let mut from: Vec<NodeId> = edges
        .into_iter()
        .filter(|e| e.relation_kind.as_deref() == Some(relation.as_str()))
        .map(|e| e.from)
        .collect();
    from.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    Ok(from)
}

async fn card_view(work: &WorkGraph, card_key: &str, card: WorkNode) -> Result<CardDto, WorkError> {
    let mut comments = Vec::new();
    let mut questions = Vec::new();
    let mut outcomes = Vec::new();
    for id in sources_into(work, &card.id, WorkEdgeKind::On).await? {
        let node = work.node(&id).await?;
        match node.kind {
            WorkNodeKind::Comment => comments.push(entry(node)),
            WorkNodeKind::Outcome => outcomes.push(entry(node)),
            WorkNodeKind::Question => {
                let mut answers = Vec::new();
                for answer in sources_into(work, &node.id, WorkEdgeKind::Answers).await? {
                    answers.push(entry(work.node(&answer).await?));
                }
                questions.push(QuestionDto {
                    node_id: node.id.to_string(),
                    author: node.author.as_str().to_owned(),
                    body: node.body,
                    open: answers.is_empty(),
                    answers,
                });
            }
            // The work graph admits `on` only from the three kinds above.
            other => {
                return Err(WorkError::Corrupt {
                    id: node.id,
                    reason: format!("{other:?} node carries an `on` edge"),
                });
            }
        }
    }
    Ok(CardDto {
        card_id: card_key.to_owned(),
        node_id: card.id.to_string(),
        author: card.author.as_str().to_owned(),
        body: card.body,
        title: card.title,
        column: card.column,
        branch: card.branch,
        comments,
        questions,
        outcomes,
    })
}

impl HyllaServer {
    fn work_for(&self, tool: &'static str) -> Result<&WorkGraph, CardToolError> {
        self.work_graph()
            .ok_or(CardToolError::WorkNotConfigured { tool })
    }

    /// The pinned card, refusing any call that names another card or author.
    fn check_card_pin(
        &self,
        tool: &'static str,
        card_id: &str,
        agent_id: Option<&str>,
    ) -> Result<(), CardToolError> {
        let pin = self.card_pin().ok_or(CardToolError::NotPinned { tool })?;
        if card_id != pin.card_id() {
            return Err(CardToolError::CardOutsidePin {
                tool,
                card_id: card_id.to_owned(),
                pinned: pin.card_id().to_owned(),
            });
        }
        if let Some(agent_id) = agent_id
            && agent_id != pin.agent_id()
        {
            return Err(CardToolError::AgentOutsidePin {
                tool,
                agent_id: agent_id.to_owned(),
                pinned: pin.agent_id().to_owned(),
            });
        }
        Ok(())
    }

    /// The card node for `card_id`, refusing an id that is not a card.
    async fn existing_card(
        work: &WorkGraph,
        tool: &'static str,
        card_id: &str,
    ) -> Result<WorkNode, CardToolError> {
        let not_found = || CardToolError::CardNotFound {
            tool,
            card_id: card_id.to_owned(),
        };
        let id = work
            .id_for(WorkNodeKind::Card, card_id)
            .map_err(|_| not_found())?;
        match work.node(&id).await {
            Ok(node) if node.kind == WorkNodeKind::Card => Ok(node),
            Ok(_) | Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {
                Err(not_found())
            }
            Err(source) => Err(CardToolError::work(tool, source)),
        }
    }

    pub(crate) async fn run_card_get(
        &self,
        params: CardGetParams,
    ) -> Result<CardDto, CardToolError> {
        const TOOL: &str = "hylla_card_get";
        let work = self.work_for(TOOL)?;
        self.check_card_pin(TOOL, &params.card_id, None)?;
        let card = Self::existing_card(work, TOOL, &params.card_id).await?;
        card_view(work, &params.card_id, card)
            .await
            .map_err(|source| CardToolError::work(TOOL, source))
    }

    pub(crate) async fn run_card_write(
        &self,
        tool: &'static str,
        kind: WorkNodeKind,
        params: CardWriteParams,
    ) -> Result<CardWriteOutput, CardToolError> {
        let work = self.work_for(tool)?;
        self.check_card_pin(tool, &params.card_id, Some(&params.agent_id))?;
        let card = Self::existing_card(work, tool, &params.card_id).await?;
        let work_err = |source| CardToolError::work(tool, source);
        let author = Author::new(params.agent_id).map_err(work_err)?;
        let key = uuid::Uuid::new_v4().to_string();
        let node = work
            .create(
                NewWorkNode {
                    kind,
                    key: key.clone(),
                    author,
                    body: params.body,
                },
                &[(WorkEdgeKind::On, card.id)],
            )
            .await
            .map_err(work_err)?;
        Ok(CardWriteOutput {
            node_id: node.id.to_string(),
            key,
            kind: kind.as_str().to_owned(),
            card_id: params.card_id,
            author: node.author.as_str().to_owned(),
        })
    }

    pub(crate) async fn run_board_get(
        &self,
        params: BoardGetParams,
    ) -> Result<BoardOutput, CardToolError> {
        const TOOL: &str = "hylla_board_get";
        let work = self.work_for(TOOL)?;
        if let Some(pin) = self.card_pin() {
            return Err(CardToolError::OrchOnly {
                tool: TOOL,
                pinned: pin.card_id().to_owned(),
            });
        }
        let work_err = |source| CardToolError::work(TOOL, source);
        let mut rows: Vec<hylla_model::Node> = work
            .storage()
            .nodes(NodeQuery {
                kinds: vec![WorkNodeKind::Card.as_str().into()],
                ..NodeQuery::default()
            })
            .try_collect()
            .await
            .map_err(|e| work_err(WorkError::Storage(e)))?;
        rows.sort_by(|a, b| a.core.id.as_str().cmp(b.core.id.as_str()));
        let truncated = match params.limit.map(|l| l as usize) {
            Some(limit) if rows.len() > limit => {
                rows.truncate(limit);
                true
            }
            _ => false,
        };
        let mut cards = Vec::with_capacity(rows.len());
        for row in rows {
            let card = work.node(&row.core.id).await.map_err(work_err)?;
            cards.push(
                card_view(work, row.core.name.as_str(), card)
                    .await
                    .map_err(work_err)?,
            );
        }
        Ok(BoardOutput { cards, truncated })
    }
}

#[tool_router(router = card_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Reads the pinned card with its comments, questions and outcomes.
    #[tool(
        name = "hylla_card_get",
        description = "Reads the pinned kanban card with its comments, questions (and answers) and outcomes."
    )]
    async fn hylla_card_get_tool(
        &self,
        Parameters(params): Parameters<CardGetParams>,
    ) -> Result<Json<CardDto>, rmcp::ErrorData> {
        self.run_card_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Comments on the pinned card as the pinned agent.
    #[tool(
        name = "hylla_card_comment",
        description = "Adds a comment to the pinned kanban card as the pinned agent."
    )]
    async fn hylla_card_comment_tool(
        &self,
        Parameters(params): Parameters<CardWriteParams>,
    ) -> Result<Json<CardWriteOutput>, rmcp::ErrorData> {
        self.run_card_write("hylla_card_comment", WorkNodeKind::Comment, params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Asks a question on the pinned card as the pinned agent.
    #[tool(
        name = "hylla_card_ask",
        description = "Raises a question on the pinned kanban card as the pinned agent."
    )]
    async fn hylla_card_ask_tool(
        &self,
        Parameters(params): Parameters<CardWriteParams>,
    ) -> Result<Json<CardWriteOutput>, rmcp::ErrorData> {
        self.run_card_write("hylla_card_ask", WorkNodeKind::Question, params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Records an outcome on the pinned card as the pinned agent.
    #[tool(
        name = "hylla_card_outcome",
        description = "Records an outcome on the pinned kanban card as the pinned agent."
    )]
    async fn hylla_card_outcome_tool(
        &self,
        Parameters(params): Parameters<CardWriteParams>,
    ) -> Result<Json<CardWriteOutput>, rmcp::ErrorData> {
        self.run_card_write("hylla_card_outcome", WorkNodeKind::Outcome, params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists every card on the board with its comments and questions.
    #[tool(
        name = "hylla_board_get",
        description = "Orch-only: lists every kanban card with its comments, open questions and outcomes."
    )]
    async fn hylla_board_get_tool(
        &self,
        Parameters(params): Parameters<BoardGetParams>,
    ) -> Result<Json<BoardOutput>, rmcp::ErrorData> {
        self.run_board_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};

    use super::*;
    use crate::ScopeBinding;

    const CARD: &str = "card-a";
    const AGENT: &str = "agent-a";

    async fn work_graph(dir: &tempfile::TempDir) -> WorkGraph {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&path, &cascade).await.expect("open");
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: CARD.to_owned(),
                author: Author::new("orchestrator").expect("author"),
                body: "card".to_owned(),
            },
            &[],
        )
        .await
        .expect("card");
        work
    }

    async fn server(work: Option<WorkGraph>, pin: Option<CardPin>) -> HyllaServer {
        let storage = hylla_storage_libsql::LibsqlStorage::open_in_memory()
            .await
            .expect("storage");
        let mut server =
            HyllaServer::new(ScopeBinding::unrestricted(), std::sync::Arc::new(storage));
        if let Some(work) = work {
            server = server.with_work(work);
        }
        if let Some(pin) = pin {
            server = server.with_card_pin(pin);
        }
        server
    }

    fn pin() -> CardPin {
        CardPin::from_optional_parts(Some(CARD.into()), Some(AGENT.into()))
            .expect("pin")
            .expect("bound")
    }

    fn write(card: &str, agent: &str) -> CardWriteParams {
        CardWriteParams {
            card_id: card.into(),
            agent_id: agent.into(),
            body: "b".into(),
        }
    }

    #[test]
    fn a_partial_or_blank_pin_is_refused_by_name() {
        assert_eq!(
            CardPin::from_optional_parts(Some(CARD.into()), None),
            Err(CardPinError::Partial {
                missing: "agent_id"
            })
        );
        assert_eq!(
            CardPin::from_optional_parts(None, Some(AGENT.into())),
            Err(CardPinError::Partial { missing: "card_id" })
        );
        assert_eq!(
            CardPin::from_optional_parts(Some(" ".into()), Some(AGENT.into())),
            Err(CardPinError::Blank { field: "card_id" })
        );
        assert_eq!(CardPin::from_optional_parts(None, None), Ok(None));
    }

    #[tokio::test]
    async fn an_unconfigured_work_graph_refuses_naming_the_tool() {
        let server = server(None, Some(pin())).await;
        let err = server
            .run_card_write(
                "hylla_card_outcome",
                WorkNodeKind::Outcome,
                write(CARD, AGENT),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, CardToolError::WorkNotConfigured { .. }),
            "{err:?}"
        );
        assert!(err.to_string().contains("hylla_card_outcome"), "{err}");
    }

    #[tokio::test]
    async fn another_agent_is_refused_naming_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let server = server(Some(work_graph(&dir).await), Some(pin())).await;
        let err = server
            .run_card_write(
                "hylla_card_comment",
                WorkNodeKind::Comment,
                write(CARD, "forger"),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, CardToolError::AgentOutsidePin { .. }),
            "{err:?}"
        );
        assert!(err.to_string().contains("forger"), "{err}");
    }

    #[tokio::test]
    async fn an_unpinned_serve_refuses_card_writes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let server = server(Some(work_graph(&dir).await), None).await;
        let err = server
            .run_card_write("hylla_card_ask", WorkNodeKind::Question, write(CARD, AGENT))
            .await
            .unwrap_err();
        assert!(matches!(err, CardToolError::NotPinned { .. }), "{err:?}");
    }

    #[tokio::test]
    async fn outcome_and_question_show_on_the_card_and_the_board() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let pinned = server(Some(work), Some(pin())).await;
        pinned
            .run_card_write("hylla_card_ask", WorkNodeKind::Question, write(CARD, AGENT))
            .await
            .expect("ask");
        pinned
            .run_card_write(
                "hylla_card_outcome",
                WorkNodeKind::Outcome,
                write(CARD, AGENT),
            )
            .await
            .expect("outcome");
        let card = pinned
            .run_card_get(CardGetParams {
                card_id: CARD.into(),
            })
            .await
            .expect("get");
        assert_eq!(card.questions.len(), 1);
        assert!(card.questions[0].open);
        assert_eq!(card.outcomes.len(), 1);
        assert_eq!(card.outcomes[0].author, AGENT);

        let refused = pinned
            .run_board_get(BoardGetParams { limit: None })
            .await
            .unwrap_err();
        assert!(
            matches!(refused, CardToolError::OrchOnly { .. }),
            "{refused:?}"
        );

        let orch = server(Some(work_graph_reopen(&dir).await), None).await;
        let board = orch
            .run_board_get(BoardGetParams { limit: None })
            .await
            .expect("board");
        assert_eq!(board.cards.len(), 1);
        assert!(!board.truncated);
        let cut = orch
            .run_board_get(BoardGetParams { limit: Some(0) })
            .await
            .expect("limited board");
        assert!(cut.cards.is_empty() && cut.truncated, "a cut is reported");
        assert_eq!(board.cards[0].card_id, CARD);
        assert_eq!(board.cards[0].questions.len(), 1);
    }

    /// A card tied to no run reads back with its title, column and branch; a
    /// run's card carries none of them.
    #[tokio::test]
    async fn a_board_card_shows_its_title_column_and_branch() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let author = || Author::new("orchestrator").expect("author");
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        let free = work
            .create_card(
                hylla_work::NewCard {
                    key: "free".into(),
                    author: author(),
                    title: "K-a".into(),
                    column: "todo".into(),
                    body: "notes".into(),
                },
                &cols,
            )
            .await
            .expect("free card");
        work.link_branch(&free, author(), "work/ka")
            .await
            .expect("link");
        let board = server(Some(work), None)
            .await
            .run_board_get(BoardGetParams { limit: None })
            .await
            .expect("board");
        let [run_card, free] = board.cards.as_slice() else {
            panic!("two cards: {:?}", board.cards);
        };
        assert_eq!(free.card_id, "free");
        assert_eq!(free.title.as_deref(), Some("K-a"));
        assert_eq!(free.column.as_deref(), Some("todo"));
        assert_eq!(free.branch.as_deref(), Some("work/ka"));
        assert_eq!(free.body, "notes");
        let wire = serde_json::to_value(free).expect("json");
        assert_eq!(wire["column"], "todo");

        assert_eq!(run_card.card_id, CARD);
        let wire = serde_json::to_value(run_card).expect("json");
        for field in ["title", "column", "branch"] {
            assert!(wire.get(field).is_none(), "{field}: {wire}");
        }
    }

    async fn work_graph_reopen(dir: &tempfile::TempDir) -> WorkGraph {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        WorkGraph::open_at(&path, &cascade).await.expect("reopen")
    }
}
