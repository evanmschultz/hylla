//! Kanban card tools over the work graph: `hylla_card_{get,comment,ask,outcome}`
//! for a card-pinned agent; `hylla_board_get`, `hylla_card_create`,
//! `hylla_card_move`, `hylla_card_{archive,unarchive}`, `hylla_card_attach`
//! and `hylla_question_{ask,answer}` for the orchestrator.
//!
//! Archive is the one way a card leaves the board: it hides the card from the
//! default board read and deletes nothing. There is no delete tool, because a
//! deleted node would take its questions and answers with it.
//!
//! The orchestrator-only tools name their target `card_key`, never `card_id`:
//! the lagom gate treats any tool declaring `card_id` as one needing a card
//! pin, which an orchestrator ceiling never carries.
//!
//! The card and the author are PINNED: lagom injects `card_id` and `agent_id`
//! as fixed arguments, and the serve that hosts the agent carries the same pair
//! as its [`CardPin`]. The server compares every call against its own pin, so an
//! argument that slipped past the proxy still cannot write as another agent or
//! onto another card.

use futures::TryStreamExt;
use hylla_model::{EdgeQuery, NodeId, NodeQuery};
use hylla_work::{
    Author, CorpusRef, CorpusTarget, NewCard, NewQuestion, NewWorkNode, WorkEdgeKind, WorkError,
    WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};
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
    /// The id is not a question in work.db.
    #[error("`{tool}` refused: question `{question_id}` does not exist in work.db")]
    QuestionNotFound {
        tool: &'static str,
        question_id: String,
    },
    /// No size limits are wired, so nothing bounds what would be written.
    #[error("`{tool}` unavailable: no work.limits declaration is wired on this server")]
    LimitsNotConfigured { tool: &'static str },
    /// No notify declaration is wired, so a question could not say whether it
    /// reached the developer.
    #[error("`{tool}` unavailable: no notify declaration is wired on this server")]
    NotifyNotConfigured { tool: &'static str },
    /// No settings.db is wired, so no column is declared.
    #[error("`{tool}` unavailable: no settings.db configured, so no column is declared")]
    SettingsNotConfigured { tool: &'static str },
    /// The declared columns could not be read.
    #[error("`{tool}` failed reading declared columns: {source}")]
    Settings {
        tool: &'static str,
        #[source]
        source: Box<hylla_settings::SettingsError>,
    },
    /// No attachment size limit is declared, so no file's size can be checked
    /// before it is read.
    #[error(
        "`{tool}` unavailable: settings.db declares no `{}`, so no file size can be checked; declare one with hylla_settings_attachment_limits_set, or \"Largest attachment\" in Settings",
        hylla_settings::ATTACHMENT_LIMITS_KEY
    )]
    AttachmentLimitsUndeclared { tool: &'static str },
    /// An attachment target that is neither the card nor something on it.
    #[error(
        "`{tool}` refused: `{target_id}` is not card `{card_id}` or a comment, question, answer or outcome on it"
    )]
    TargetNotOnCard {
        tool: &'static str,
        target_id: String,
        card_id: String,
    },
    /// Input the caller can fix: the work graph refused it by name.
    #[error("`{tool}` refused: {source}")]
    Refused {
        tool: &'static str,
        code: &'static str,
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

    /// Splits a work-graph error into a caller refusal or a server failure.
    fn refused_or_work(tool: &'static str, source: WorkError) -> Self {
        let code = match &source {
            WorkError::UndeclaredColumn { .. } => "column-undeclared",
            WorkError::InvalidRef { .. } | WorkError::DuplicateRef { .. } => "ref-invalid",
            WorkError::UnknownRef { .. } => "ref-not-found",
            WorkError::UnknownParent { .. } => "parent-not-found",
            WorkError::EmptyTitle | WorkError::BadTitle { .. } => "title-invalid",
            WorkError::EmptyBody { .. } => "body-empty",
            WorkError::TooLong { .. } => "too-long",
            WorkError::AlreadyAnswered { .. } => "already-answered",
            WorkError::AlreadyExists { .. } => "already-exists",
            WorkError::NotABoardCard { .. } => "not-a-board-card",
            WorkError::WrongKind { .. } => "wrong-kind",
            WorkError::Drift { .. } => "drift",
            WorkError::EmptyAuthor
            | WorkError::InvalidKey { .. }
            | WorkError::PaddedName { .. } => "name-invalid",
            WorkError::AttachmentPath { .. } | WorkError::AttachmentMediaType { .. } => {
                "attachment-invalid"
            }
            WorkError::AttachmentTooLarge { .. } => "attachment-too-large",
            WorkError::IllegalEdge { .. } => "attachment-target-invalid",
            _ => return Self::work(tool, source),
        };
        Self::Refused {
            tool,
            code,
            source: Box::new(source),
        }
    }
}

/// Refusal code for an agent reaching a board-state write.
pub(crate) const BOARD_WRITE_FORBIDDEN: &str = "board-write-forbidden";

/// Board-state writes: no agent reaches one, its own card included.
const BOARD_STATE_WRITES: [&str; 3] = [
    "hylla_card_move",
    "hylla_card_archive",
    "hylla_card_unarchive",
];

pub(crate) fn is_board_state_write(tool: &str) -> bool {
    BOARD_STATE_WRITES.contains(&tool)
}

impl CardToolError {
    fn code(&self) -> &'static str {
        match self {
            Self::WorkNotConfigured { .. } => "work-not-configured",
            Self::NotPinned { .. } => "card-not-pinned",
            Self::CardOutsidePin { .. } => "card-outside-pin",
            Self::AgentOutsidePin { .. } => "agent-outside-pin",
            Self::CardNotFound { .. } => "card-not-found",
            Self::OrchOnly { tool, .. } if is_board_state_write(tool) => BOARD_WRITE_FORBIDDEN,
            Self::OrchOnly { .. } => "settings-admin-forbidden",
            Self::Work { .. } => "work-graph-failed",
            Self::QuestionNotFound { .. } => "question-not-found",
            Self::SettingsNotConfigured { .. } => "settings-not-configured",
            Self::Settings { .. } => "settings-failed",
            Self::LimitsNotConfigured { .. } => "limits-not-configured",
            Self::NotifyNotConfigured { .. } => "notify-not-configured",
            Self::TargetNotOnCard { .. } => "attachment-target-invalid",
            Self::AttachmentLimitsUndeclared { .. } => "attachment-limits-undeclared",
            Self::Refused { code, .. } => code,
        }
    }

    /// The refused value, keyed by its field, so a caller need not parse prose.
    fn refused_value(&self) -> Option<(&'static str, String)> {
        match self {
            Self::CardNotFound { card_id, .. } => Some(("card_id", card_id.clone())),
            Self::QuestionNotFound { question_id, .. } => {
                Some(("question_id", question_id.clone()))
            }
            Self::TargetNotOnCard { target_id, .. } => Some(("target_id", target_id.clone())),
            Self::Refused { source, .. } => match source.as_ref() {
                WorkError::UndeclaredColumn { column, .. } => Some(("column", column.clone())),
                WorkError::UnknownRef { id } => Some(("work_ref", id.to_string())),
                WorkError::UnknownParent { id } => Some(("parent", id.to_string())),
                WorkError::TooLong { field, .. } | WorkError::EmptyBody { field } => {
                    Some(("field", (*field).to_owned()))
                }
                WorkError::AttachmentPath { path, .. }
                | WorkError::AttachmentTooLarge { path, .. } => Some(("path", path.clone())),
                _ => None,
            },
            _ => None,
        }
    }
}

impl From<CardToolError> for rmcp::ErrorData {
    fn from(err: CardToolError) -> Self {
        let mut data = serde_json::json!({ "hylla_error": err.code() });
        if let Some((field, value)) = err.refused_value() {
            data[field] = serde_json::Value::String(value);
        }
        let data = Some(data);
        match err {
            CardToolError::Work { .. }
            | CardToolError::WorkNotConfigured { .. }
            | CardToolError::SettingsNotConfigured { .. }
            | CardToolError::LimitsNotConfigured { .. }
            | CardToolError::NotifyNotConfigured { .. }
            | CardToolError::AttachmentLimitsUndeclared { .. }
            | CardToolError::Settings { .. } => {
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
    /// `true` also returns archived cards, each marked `archived`.
    #[serde(default)]
    pub include_archived: bool,
}

/// `hylla_card_move` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardMoveParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
    /// Who moves it.
    pub author: String,
    /// A declared board column.
    pub column: String,
}

/// `hylla_card_archive` and `hylla_card_unarchive` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardArchiveParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
    /// Who archives or restores it.
    pub author: String,
}

/// A card's board state after a move, archive or unarchive.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardStateOutput {
    /// Card key.
    pub card_id: String,
    /// Card node id.
    pub node_id: String,
    /// Its column now.
    pub column: String,
    /// Whether the default board read hides it.
    pub archived: bool,
    /// Who wrote this version.
    pub author: String,
}

/// A pointer to one corpus node. Give `path_id` or `uuid`, never both.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CorpusRefWire {
    /// Artifact the node lives in.
    pub artifact_id: String,
    /// Branch it lives on.
    pub branch: String,
    /// Path id shared by every version, rooted at `<artifact_id>@<branch>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_id: Option<String>,
    /// Uuid of one version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
}

impl CorpusRefWire {
    fn parse(self) -> Result<CorpusRef, WorkError> {
        let bad = |reason: String| WorkError::InvalidRef { reason };
        let target = match (self.path_id, self.uuid) {
            (Some(p), None) => CorpusTarget::PathId(p),
            (None, Some(u)) => CorpusTarget::Uuid(
                uuid::Uuid::parse_str(&u).map_err(|_| bad(format!("uuid {u:?} is not a uuid")))?,
            ),
            (Some(_), Some(_)) => return Err(bad("give path_id or uuid, not both".to_owned())),
            (None, None) => return Err(bad("give path_id or uuid".to_owned())),
        };
        CorpusRef::new(self.artifact_id, self.branch, target)
    }

    fn of(r: &CorpusRef) -> Self {
        let (path_id, uuid) = match r.target() {
            CorpusTarget::PathId(p) => (Some(p), None),
            CorpusTarget::Uuid(u) => (None, Some(u.to_string())),
        };
        Self {
            artifact_id: r.artifact_id().to_owned(),
            branch: r.branch().to_owned(),
            path_id,
            uuid,
        }
    }
}

/// `hylla_card_create` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardCreateParams {
    /// Card key; a retry with the same key is refused, not duplicated.
    /// Omitted mints a fresh one.
    pub card_id: Option<String>,
    /// Who is posting it.
    pub author: String,
    /// A declared board column.
    pub column: String,
    /// Short title.
    pub title: String,
    /// Full text.
    pub body: String,
    /// Corpus nodes it concerns.
    #[serde(default)]
    pub refs: Vec<CorpusRefWire>,
    /// Work node ids it concerns.
    #[serde(default)]
    pub work_refs: Vec<String>,
    /// Key of the board card this one belongs to, e.g. the decision a lane's
    /// card carries out. Fixed at creation.
    pub parent_card_id: Option<String>,
    /// Absolute paths of files on this machine to attach. Each is recorded by
    /// path, size and hash, never copied; a path that is not a readable file
    /// refuses the whole call before anything is written.
    #[serde(default)]
    pub attachments: Vec<String>,
}

/// `hylla_card_attach` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardAttachParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
    /// Node id of a comment, question, answer or outcome on the card to
    /// attach to; omitted attaches to the card itself.
    pub target_id: Option<String>,
    /// Who attaches them.
    pub author: String,
    /// Absolute paths of files on this machine. Recorded by path, size and
    /// hash, never copied.
    pub paths: Vec<String>,
}

/// One attached file: a reference, never a copy.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AttachmentDto {
    /// Node id of the attachment; the only handle that reads its bytes.
    pub attachment_id: String,
    /// Last path segment.
    pub file_name: String,
    /// Absolute path on the machine that attached it.
    pub path: String,
    /// Size in bytes when attached.
    pub size: u64,
    /// Lowercase hex SHA-256 when attached.
    pub sha256: String,
    /// Media type, e.g. `image/png`.
    pub media_type: String,
    /// Who attached it.
    pub author: String,
}

/// `hylla_card_attach` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardAttachOutput {
    /// Card key.
    pub card_id: String,
    /// Node the files hang on.
    pub target_id: String,
    /// The attachments written.
    pub attachments: Vec<AttachmentDto>,
}

/// `hylla_question_ask` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuestionAskParams {
    /// Card key the question hangs on.
    pub card_id: String,
    /// Who asks.
    pub author: String,
    /// One line: what a notification shows.
    pub title: String,
    /// The full explanation.
    pub body: String,
    /// Corpus nodes it concerns.
    #[serde(default)]
    pub refs: Vec<CorpusRefWire>,
    /// Work node ids it concerns.
    #[serde(default)]
    pub work_refs: Vec<String>,
    /// Absolute paths of files on this machine to attach to the question.
    /// Recorded by path, size and hash, never copied; a path that is not a
    /// readable file refuses the whole call before anything is written.
    #[serde(default)]
    pub attachments: Vec<String>,
}

/// A reply that is itself a question.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FollowUpParams {
    /// One line: what a notification shows.
    pub title: String,
    /// Corpus nodes it concerns.
    #[serde(default)]
    pub refs: Vec<CorpusRefWire>,
    /// Work node ids it concerns.
    #[serde(default)]
    pub work_refs: Vec<String>,
}

/// `hylla_question_answer` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuestionAnswerParams {
    /// Node id of the question.
    pub question_id: String,
    /// Who replies.
    pub author: String,
    /// The answer, or the follow-up question's full text.
    pub body: String,
    /// Present: record the reply as a new question linked to this one, which
    /// stays open. Absent: answer it; a question takes one answer.
    pub follow_up: Option<FollowUpParams>,
}

/// A reply written by `hylla_question_answer`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReplyOutput {
    /// Node id of the reply.
    pub node_id: String,
    /// `work.answer` or `work.question`.
    pub kind: String,
    /// The question replied to.
    pub question_id: String,
    /// Who replied.
    pub author: String,
    /// The push for a follow-up question; absent for an answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify: Option<NotifyOutcome>,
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
    /// The push for a question to the developer; absent for other writes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify: Option<NotifyOutcome>,
}

/// What the push did. A failed push never fails the call: the question is
/// already on the board.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NotifyOutcome {
    /// `sent`, `disabled` or `failed`.
    pub status: NotifyStatus,
    /// Why it failed; present only for `failed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Push result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NotifyStatus {
    /// The sink accepted it.
    Sent,
    /// The declaration turns pushes off; nothing was sent.
    Disabled,
    /// The push failed; `error` says why.
    Failed,
}

/// Pushes a written question's one-line title to the declared sink, with a tap
/// target opening that question when this root declares a phone app.
async fn push_question(
    config: &hylla_config::NotifyConfig,
    link: Option<&hylla_settings::QuestionLink>,
    question: &WorkNode,
) -> NotifyOutcome {
    let failed = |e: crate::notify::NotifyError| NotifyOutcome {
        status: NotifyStatus::Failed,
        error: Some(e.to_string()),
    };
    let url = match link
        .map(|link| crate::notify::question_url(link, question.id.as_str()))
        .transpose()
    {
        Ok(url) => url,
        Err(e) => return failed(e),
    };
    let title = question.title.as_deref().unwrap_or_default();
    let summary = match crate::notify::QuestionSummary::new(title, url) {
        Ok(s) => s,
        Err(e) => return failed(e),
    };
    match crate::notify::notify_question(config, &summary).await {
        Ok(crate::notify::NotifyReceipt::Sent { .. }) => NotifyOutcome {
            status: NotifyStatus::Sent,
            error: None,
        },
        Ok(crate::notify::NotifyReceipt::Disabled) => NotifyOutcome {
            status: NotifyStatus::Disabled,
            error: None,
        },
        Err(e) => failed(e),
    }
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
    /// Files attached to it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentDto>,
}

/// One question and its answers.
#[derive(Debug, Serialize, JsonSchema)]
pub struct QuestionDto {
    /// Node id.
    pub node_id: String,
    /// Who asked.
    pub author: String,
    /// One-line title, when the asker gave one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The question.
    pub body: String,
    /// `true` while no answer exists.
    pub open: bool,
    /// Answers, in id order.
    pub answers: Vec<WorkEntryDto>,
    /// Nodes this question replies to or arose from (`caused_by`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub caused_by: Vec<String>,
    /// Questions raised in reply to this one, in id order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub follow_ups: Vec<String>,
    /// Corpus nodes it concerns.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<CorpusRefWire>,
    /// Work nodes it concerns (`refers_to`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub work_refs: Vec<String>,
    /// Files attached to it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentDto>,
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
    /// Key of the card this one belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_card_id: Option<String>,
    /// Hidden from the default board read; nothing on it is deleted.
    pub archived: bool,
    /// Corpus nodes it concerns.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<CorpusRefWire>,
    /// Work nodes it concerns (`refers_to`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub work_refs: Vec<String>,
    /// Files attached to the card itself.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentDto>,
    /// Comments, in id order.
    pub comments: Vec<WorkEntryDto>,
    /// Questions, in the order they were asked.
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

fn attachment_dto(node: &WorkNode) -> Option<AttachmentDto> {
    let file = node.attachment.as_ref()?;
    Some(AttachmentDto {
        attachment_id: node.id.to_string(),
        file_name: file.file_name().to_owned(),
        path: file.path().to_owned(),
        size: file.size(),
        sha256: file.sha256().to_owned(),
        media_type: file.media_type().to_owned(),
        author: node.author.as_str().to_owned(),
    })
}

async fn attachments_on(work: &WorkGraph, id: &NodeId) -> Result<Vec<AttachmentDto>, WorkError> {
    Ok(work
        .attachments_of(id)
        .await?
        .iter()
        .filter_map(attachment_dto)
        .collect())
}

async fn entry(work: &WorkGraph, node: WorkNode) -> Result<WorkEntryDto, WorkError> {
    Ok(WorkEntryDto {
        attachments: attachments_on(work, &node.id).await?,
        node_id: node.id.to_string(),
        author: node.author.as_str().to_owned(),
        body: node.body,
    })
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

/// Targets of `relation` edges leaving `from`, sorted so output order is stable.
async fn targets_from(
    work: &WorkGraph,
    from: &NodeId,
    relation: WorkEdgeKind,
) -> Result<Vec<String>, WorkError> {
    let mut to: Vec<String> = work
        .edges_from(from)
        .await?
        .into_iter()
        .filter(|e| e.kind == relation)
        .map(|e| e.to.to_string())
        .collect();
    to.sort();
    Ok(to)
}

async fn card_view(work: &WorkGraph, card_key: &str, card: WorkNode) -> Result<CardDto, WorkError> {
    let mut comments = Vec::new();
    let mut questions = Vec::new();
    let mut outcomes = Vec::new();
    for id in sources_into(work, &card.id, WorkEdgeKind::On).await? {
        let node = work.node(&id).await?;
        match node.kind {
            WorkNodeKind::Comment => comments.push(entry(work, node).await?),
            WorkNodeKind::Outcome => outcomes.push(entry(work, node).await?),
            WorkNodeKind::Question => {
                let mut answers = Vec::new();
                for answer in sources_into(work, &node.id, WorkEdgeKind::Answers).await? {
                    answers.push(entry(work, work.node(&answer).await?).await?);
                }
                let mut follow_ups = Vec::new();
                for source in sources_into(work, &node.id, WorkEdgeKind::CausedBy).await? {
                    if work.node(&source).await?.kind == WorkNodeKind::Question {
                        follow_ups.push(source.to_string());
                    }
                }
                // A question is written once, so the window it opened is when
                // it was asked; the id breaks ties within one band.
                let asked = work.node_version(&node.id).await?.window.version_start;
                questions.push((
                    asked,
                    QuestionDto {
                        follow_ups,
                        caused_by: targets_from(work, &node.id, WorkEdgeKind::CausedBy).await?,
                        work_refs: targets_from(work, &node.id, WorkEdgeKind::RefersTo).await?,
                        refs: node.refs.iter().map(CorpusRefWire::of).collect(),
                        attachments: attachments_on(work, &node.id).await?,
                        node_id: node.id.to_string(),
                        author: node.author.as_str().to_owned(),
                        title: node.title,
                        body: node.body,
                        open: answers.is_empty(),
                        answers,
                    },
                ));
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
    questions.sort_by(|(a, qa), (b, qb)| a.cmp(b).then_with(|| qa.node_id.cmp(&qb.node_id)));
    let questions = questions.into_iter().map(|(_, q)| q).collect();
    let parent_card_id = match work.parent_of(&card.id).await? {
        Some(parent) => Some(work.key_of(&parent).await?),
        None => None,
    };
    Ok(CardDto {
        parent_card_id,
        archived: card.archived,
        work_refs: targets_from(work, &card.id, WorkEdgeKind::RefersTo).await?,
        refs: card.refs.iter().map(CorpusRefWire::of).collect(),
        attachments: attachments_on(work, &card.id).await?,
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
        if params.body.trim().is_empty() {
            return Err(CardToolError::refused_or_work(
                tool,
                WorkError::EmptyBody { field: "body" },
            ));
        }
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
            notify: None,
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
        let mut shown = Vec::with_capacity(rows.len());
        for row in rows {
            let card = work.node(&row.core.id).await.map_err(work_err)?;
            if params.include_archived || !card.archived {
                shown.push((row.core.name.to_string(), card));
            }
        }
        // The cap applies to what the caller asked to see, so an archived card
        // never spends it.
        let truncated = match params.limit.map(|l| l as usize) {
            Some(limit) if shown.len() > limit => {
                shown.truncate(limit);
                true
            }
            _ => false,
        };
        let mut cards = Vec::with_capacity(shown.len());
        for (key, card) in shown {
            cards.push(card_view(work, &key, card).await.map_err(work_err)?);
        }
        Ok(BoardOutput { cards, truncated })
    }

    /// Refuses on a card-pinned serve. The dispatcher already closes the
    /// orch-only family; this holds when a handler is reached another way.
    fn refuse_pinned(&self, tool: &'static str) -> Result<(), CardToolError> {
        match self.card_pin() {
            Some(pin) => Err(CardToolError::OrchOnly {
                tool,
                pinned: pin.card_id().to_owned(),
            }),
            None => Ok(()),
        }
    }

    fn limits_for(&self, tool: &'static str) -> Result<&WorkLimits, CardToolError> {
        self.work_limits()
            .ok_or(CardToolError::LimitsNotConfigured { tool })
    }

    async fn declared_columns(
        &self,
        tool: &'static str,
    ) -> Result<hylla_work::DeclaredColumns, CardToolError> {
        let db = self
            .settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool })?;
        let listing =
            db.vocab_column_list(None)
                .await
                .map_err(|source| CardToolError::Settings {
                    tool,
                    source: Box::new(source),
                })?;
        hylla_work::DeclaredColumns::new(listing.items.into_iter().map(|c| c.name))
            .map_err(|source| CardToolError::work(tool, source))
    }

    pub(crate) async fn run_card_create(
        &self,
        params: CardCreateParams,
    ) -> Result<CardWriteOutput, CardToolError> {
        const TOOL: &str = "hylla_card_create";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let author = Author::new(params.author).map_err(refuse)?;
        let refs = parse_refs(params.refs).map_err(refuse)?;
        let related = parse_work_refs(params.work_refs);
        let parent = params
            .parent_card_id
            .as_deref()
            .map(|key| work.id_for(WorkNodeKind::Card, key))
            .transpose()
            .map_err(refuse)?;
        let columns = self.declared_columns(TOOL).await?;
        let limits = self.limits_for(TOOL)?;
        let files = self.probe_files(TOOL, params.attachments).await?;
        // The limit governs keys a caller chooses; a minted key is ours.
        let key = match params.card_id {
            Some(chosen) => {
                limits.check_key(&chosen).map_err(refuse)?;
                chosen
            }
            None => uuid::Uuid::new_v4().to_string(),
        };
        let card = work
            .create_card_referencing(
                NewCard {
                    key: key.clone(),
                    author: author.clone(),
                    title: params.title,
                    column: params.column,
                    body: params.body,
                },
                &columns,
                limits,
                refs,
                &related,
                parent.as_ref(),
            )
            .await
            .map_err(refuse)?;
        attach_files(work, TOOL, &card.id, &author, files).await?;
        Ok(CardWriteOutput {
            node_id: card.id.to_string(),
            key: key.clone(),
            kind: WorkNodeKind::Card.as_str().to_owned(),
            card_id: key,
            author: card.author.as_str().to_owned(),
            notify: None,
        })
    }

    pub(crate) async fn run_card_move(
        &self,
        params: CardMoveParams,
    ) -> Result<CardStateOutput, CardToolError> {
        const TOOL: &str = "hylla_card_move";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let author = Author::new(params.author).map_err(refuse)?;
        let card = Self::existing_card(work, TOOL, &params.card_key).await?;
        let columns = self.declared_columns(TOOL).await?;
        let moved = work
            .move_card(&card, author, params.column, &columns)
            .await
            .map_err(refuse)?;
        Ok(card_state(params.card_key, moved))
    }

    pub(crate) async fn run_card_archive(
        &self,
        tool: &'static str,
        archived: bool,
        params: CardArchiveParams,
    ) -> Result<CardStateOutput, CardToolError> {
        self.refuse_pinned(tool)?;
        let work = self.work_for(tool)?;
        let refuse = |source| CardToolError::refused_or_work(tool, source);
        let author = Author::new(params.author).map_err(refuse)?;
        let card = Self::existing_card(work, tool, &params.card_key).await?;
        let written = if archived {
            work.archive_card(&card, author).await
        } else {
            work.unarchive_card(&card, author).await
        }
        .map_err(refuse)?;
        Ok(card_state(params.card_key, written))
    }

    pub(crate) async fn run_card_attach(
        &self,
        params: CardAttachParams,
    ) -> Result<CardAttachOutput, CardToolError> {
        const TOOL: &str = "hylla_card_attach";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let author = Author::new(params.author).map_err(refuse)?;
        let card = Self::existing_card(work, TOOL, &params.card_key).await?;
        let target = match params.target_id {
            None => card.clone(),
            Some(raw) => {
                let not_on_card = || CardToolError::TargetNotOnCard {
                    tool: TOOL,
                    target_id: raw.clone(),
                    card_id: params.card_key.clone(),
                };
                let id = super::search::parse_node_id(raw.clone());
                let node = match work.node(&id).await {
                    Ok(node) => node,
                    Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound {
                        ..
                    })) => return Err(not_on_card()),
                    Err(source) => return Err(CardToolError::work(TOOL, source)),
                };
                if !hangs_on(work, &node, &card.id)
                    .await
                    .map_err(|source| CardToolError::work(TOOL, source))?
                {
                    return Err(not_on_card());
                }
                node
            }
        };
        if params.paths.is_empty() {
            return Err(refuse(WorkError::EmptyBody { field: "paths" }));
        }
        let files = self.probe_files(TOOL, params.paths).await?;
        let attachments = attach_files(work, TOOL, &target.id, &author, files).await?;
        Ok(CardAttachOutput {
            card_id: params.card_key,
            target_id: target.id.to_string(),
            attachments,
        })
    }

    fn notify_for(&self, tool: &'static str) -> Result<&hylla_config::NotifyConfig, CardToolError> {
        self.notify()
            .ok_or(CardToolError::NotifyNotConfigured { tool })
    }

    pub(crate) async fn run_question_ask(
        &self,
        params: QuestionAskParams,
    ) -> Result<CardWriteOutput, CardToolError> {
        const TOOL: &str = "hylla_question_ask";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let author = Author::new(params.author).map_err(refuse)?;
        let refs = parse_refs(params.refs).map_err(refuse)?;
        let related = parse_work_refs(params.work_refs);
        let card = Self::existing_card(work, TOOL, &params.card_id).await?;
        let limits = self.limits_for(TOOL)?;
        let notify = self.notify_for(TOOL)?;
        let files = self.probe_files(TOOL, params.attachments).await?;
        let key = uuid::Uuid::new_v4().to_string();
        let question = work
            .ask(
                &card.id,
                NewQuestion {
                    key: key.clone(),
                    author: author.clone(),
                    title: params.title,
                    body: params.body,
                    refs,
                },
                limits,
                &related,
            )
            .await
            .map_err(refuse)?;
        // Attached before the push, so the question a tap opens already shows them.
        attach_files(work, TOOL, &question.id, &author, files).await?;
        let pushed = push_question(notify, self.question_link(), &question).await;
        Ok(CardWriteOutput {
            node_id: question.id.to_string(),
            key,
            kind: WorkNodeKind::Question.as_str().to_owned(),
            card_id: params.card_id,
            author: question.author.as_str().to_owned(),
            notify: Some(pushed),
        })
    }

    pub(crate) async fn run_question_answer(
        &self,
        params: QuestionAnswerParams,
    ) -> Result<ReplyOutput, CardToolError> {
        const TOOL: &str = "hylla_question_answer";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let author = Author::new(params.author).map_err(refuse)?;
        let not_found = || CardToolError::QuestionNotFound {
            tool: TOOL,
            question_id: params.question_id.clone(),
        };
        let id = super::search::parse_node_id(params.question_id.clone());
        let question = match work.node(&id).await {
            Ok(node) if node.kind == WorkNodeKind::Question => node,
            Ok(_) | Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {
                return Err(not_found());
            }
            Err(source) => return Err(CardToolError::work(TOOL, source)),
        };
        let limits = self.limits_for(TOOL)?;
        let (reply, pushed) = match params.follow_up {
            None => {
                limits.check_body("answer", &params.body).map_err(refuse)?;
                let answer = work
                    .answer(&question, author, params.body)
                    .await
                    .map_err(refuse)?;
                (answer, None)
            }
            Some(follow_up) => {
                let notify = self.notify_for(TOOL)?;
                let refs = parse_refs(follow_up.refs).map_err(refuse)?;
                let related = parse_work_refs(follow_up.work_refs);
                let asked = work
                    .follow_up(
                        &question.id,
                        NewQuestion {
                            key: uuid::Uuid::new_v4().to_string(),
                            author,
                            title: follow_up.title,
                            body: params.body,
                            refs,
                        },
                        limits,
                        &related,
                    )
                    .await
                    .map_err(refuse)?;
                let pushed = push_question(notify, self.question_link(), &asked).await;
                (asked, Some(pushed))
            }
        };
        Ok(ReplyOutput {
            node_id: reply.id.to_string(),
            kind: reply.kind.as_str().to_owned(),
            question_id: params.question_id,
            author: reply.author.as_str().to_owned(),
            notify: pushed,
        })
    }
}

/// Only a board card reaches here: the work graph refuses a run's card, the
/// one kind with no column of its own.
fn card_state(card_id: String, card: WorkNode) -> CardStateOutput {
    CardStateOutput {
        card_id,
        node_id: card.id.to_string(),
        column: card.column.unwrap_or_default(),
        archived: card.archived,
        author: card.author.as_str().to_owned(),
    }
}

impl HyllaServer {
    /// Every named file, sized against the declared limit, then hashed, before
    /// any write, so a bad path refuses the call with nothing written. No
    /// paths needs no limit.
    async fn probe_files(
        &self,
        tool: &'static str,
        paths: Vec<String>,
    ) -> Result<Vec<hylla_work::AttachmentFile>, CardToolError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let db = self
            .settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool })?;
        let limits = db
            .attachment_limits()
            .await
            .map_err(|source| CardToolError::Settings {
                tool,
                source: Box::new(source),
            })?
            .ok_or(CardToolError::AttachmentLimitsUndeclared { tool })?;
        hylla_work::probe_all(
            paths.into_iter().map(std::path::PathBuf::from).collect(),
            hylla_work::AttachPolicy::new(limits.max_bytes),
        )
        .await
        .map_err(|source| CardToolError::refused_or_work(tool, source))
    }
}

async fn attach_files(
    work: &WorkGraph,
    tool: &'static str,
    target: &NodeId,
    author: &Author,
    files: Vec<hylla_work::AttachmentFile>,
) -> Result<Vec<AttachmentDto>, CardToolError> {
    let mut written = Vec::with_capacity(files.len());
    for file in files {
        let node = work
            .attach(target, author.clone(), file)
            .await
            .map_err(|source| CardToolError::refused_or_work(tool, source))?;
        written.extend(attachment_dto(&node));
    }
    Ok(written)
}

/// Whether `node` is `card` or hangs on it: a comment, question or outcome by
/// its `on` edge, an answer through its question's.
async fn hangs_on(work: &WorkGraph, node: &WorkNode, card: &NodeId) -> Result<bool, WorkError> {
    let edge_to = |kind: WorkEdgeKind, id: &NodeId| {
        let id = id.clone();
        async move {
            Ok::<_, WorkError>(
                work.edges_from(&id)
                    .await?
                    .into_iter()
                    .find(|e| e.kind == kind)
                    .map(|e| e.to),
            )
        }
    };
    Ok(match node.kind {
        WorkNodeKind::Card => node.id == *card,
        WorkNodeKind::Comment | WorkNodeKind::Question | WorkNodeKind::Outcome => {
            edge_to(WorkEdgeKind::On, &node.id).await?.as_ref() == Some(card)
        }
        WorkNodeKind::Answer => match edge_to(WorkEdgeKind::Answers, &node.id).await? {
            Some(question) => edge_to(WorkEdgeKind::On, &question).await?.as_ref() == Some(card),
            None => false,
        },
        _ => false,
    })
}

fn parse_refs(refs: Vec<CorpusRefWire>) -> Result<Vec<CorpusRef>, WorkError> {
    refs.into_iter().map(CorpusRefWire::parse).collect()
}

fn parse_work_refs(ids: Vec<String>) -> Vec<NodeId> {
    ids.into_iter().map(super::search::parse_node_id).collect()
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
        description = "Orch-only: lists every kanban card with its comments, open questions and outcomes. Archived cards are left out unless include_archived is true."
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

    /// Posts a card to a declared column.
    #[tool(
        name = "hylla_card_create",
        description = "Orch-only: posts a kanban card to a declared column, with a title, full text, optional refs to corpus nodes and work nodes, and an optional parent card."
    )]
    async fn hylla_card_create_tool(
        &self,
        Parameters(params): Parameters<CardCreateParams>,
    ) -> Result<Json<CardWriteOutput>, rmcp::ErrorData> {
        self.run_card_create(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Moves a board card to a declared column.
    #[tool(
        name = "hylla_card_move",
        description = "Orch-only: moves a board card to a declared column. Refuses an undeclared column."
    )]
    async fn hylla_card_move_tool(
        &self,
        Parameters(params): Parameters<CardMoveParams>,
    ) -> Result<Json<CardStateOutput>, rmcp::ErrorData> {
        self.run_card_move(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Hides a board card from the default board read.
    #[tool(
        name = "hylla_card_archive",
        description = "Orch-only: archives a board card. It leaves the default board read; the card, its history and its thread stay stored and readable with include_archived."
    )]
    async fn hylla_card_archive_tool(
        &self,
        Parameters(params): Parameters<CardArchiveParams>,
    ) -> Result<Json<CardStateOutput>, rmcp::ErrorData> {
        self.run_card_archive("hylla_card_archive", true, params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Returns an archived card to the board.
    #[tool(
        name = "hylla_card_unarchive",
        description = "Orch-only: returns an archived board card to the default board read."
    )]
    async fn hylla_card_unarchive_tool(
        &self,
        Parameters(params): Parameters<CardArchiveParams>,
    ) -> Result<Json<CardStateOutput>, rmcp::ErrorData> {
        self.run_card_archive("hylla_card_unarchive", false, params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Attaches files on this machine to a card or to something on it.
    #[tool(
        name = "hylla_card_attach",
        description = "Orch-only: attaches files on this machine to a board card, or to a comment, question, answer or outcome on it. Each file is recorded by absolute path, size, SHA-256 and media type, never copied; a missing or unreadable file refuses the call before anything is written."
    )]
    async fn hylla_card_attach_tool(
        &self,
        Parameters(params): Parameters<CardAttachParams>,
    ) -> Result<Json<CardAttachOutput>, rmcp::ErrorData> {
        self.run_card_attach(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Asks the developer a question on a card.
    #[tool(
        name = "hylla_question_ask",
        description = "Orch-only: asks a question on a card, with a one-line title for notifications, a full explanation, and optional refs to corpus nodes and work nodes."
    )]
    async fn hylla_question_ask_tool(
        &self,
        Parameters(params): Parameters<QuestionAskParams>,
    ) -> Result<Json<CardWriteOutput>, rmcp::ErrorData> {
        self.run_question_ask(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Answers a question, or records a clarifying question as its reply.
    #[tool(
        name = "hylla_question_answer",
        description = "Orch-only: answers a question (one answer each), or with follow_up records a clarifying question linked to it by caused_by; the original stays open."
    )]
    async fn hylla_question_answer_tool(
        &self,
        Parameters(params): Parameters<QuestionAnswerParams>,
    ) -> Result<Json<ReplyOutput>, rmcp::ErrorData> {
        self.run_question_answer(params)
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
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
            })
            .await
            .unwrap_err();
        assert!(
            matches!(refused, CardToolError::OrchOnly { .. }),
            "{refused:?}"
        );

        let orch = server(Some(work_graph_reopen(&dir).await), None).await;
        let board = orch
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
            })
            .await
            .expect("board");
        assert_eq!(board.cards.len(), 1);
        assert!(!board.truncated);
        let cut = orch
            .run_board_get(BoardGetParams {
                limit: Some(0),
                include_archived: false,
            })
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
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
            })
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

    /// The default board read leaves an archived card out, including from the
    /// cap; `include_archived` returns it marked. A child names its parent.
    #[tokio::test]
    async fn the_board_hides_archived_cards_unless_asked_and_names_a_parent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let author = || Author::new("orchestrator").expect("author");
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        let new = |key: &str| hylla_work::NewCard {
            key: key.into(),
            author: author(),
            title: key.into(),
            column: "todo".into(),
            body: "b".into(),
        };
        let parent = work.create_card(new("a-parent"), &cols).await.expect("a");
        let limits = hylla_work::WorkLimits::resolve(&{
            let mut c = Cascade::new();
            c.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
            c
        })
        .expect("limits");
        work.create_card_referencing(
            new("b-child"),
            &cols,
            &limits,
            Vec::new(),
            &[],
            Some(&parent.id),
        )
        .await
        .expect("child");
        work.archive_card(&parent, author()).await.expect("archive");
        let orch = server(Some(work), None).await;
        let read = |limit, include_archived| {
            orch.run_board_get(BoardGetParams {
                limit,
                include_archived,
            })
        };

        let board = read(None, false).await.expect("board");
        let keys: Vec<&str> = board.cards.iter().map(|c| c.card_id.as_str()).collect();
        assert_eq!(keys, ["b-child", CARD], "archived parent hidden");
        assert_eq!(board.cards[0].parent_card_id.as_deref(), Some("a-parent"));
        assert!(board.cards.iter().all(|c| !c.archived));

        let all = read(None, true).await.expect("all");
        let keys: Vec<&str> = all.cards.iter().map(|c| c.card_id.as_str()).collect();
        assert_eq!(keys, ["a-parent", "b-child", CARD]);
        assert!(all.cards[0].archived);

        let capped = read(Some(2), false).await.expect("capped");
        assert_eq!(capped.cards.len(), 2);
        assert!(!capped.truncated, "an archived card does not spend the cap");
    }

    /// The handler refuses a pinned serve on its own, with no dispatcher in
    /// front of it.
    #[tokio::test]
    async fn orchestrator_board_writes_refuse_a_pinned_serve_in_the_handler() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pinned = server(Some(work_graph(&dir).await), Some(pin())).await;
        let create = pinned
            .run_card_create(CardCreateParams {
                card_id: None,
                author: "orchestrator".into(),
                column: "backlog".into(),
                title: "t".into(),
                body: "b".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                parent_card_id: None,
                attachments: Vec::new(),
            })
            .await
            .unwrap_err();
        let own_card = || CardArchiveParams {
            card_key: CARD.into(),
            author: AGENT.into(),
        };
        let moved = pinned
            .run_card_move(CardMoveParams {
                card_key: CARD.into(),
                author: AGENT.into(),
                column: "backlog".into(),
            })
            .await
            .unwrap_err();
        let archived = pinned
            .run_card_archive("hylla_card_archive", true, own_card())
            .await
            .unwrap_err();
        let unarchived = pinned
            .run_card_archive("hylla_card_unarchive", false, own_card())
            .await
            .unwrap_err();
        let ask = pinned
            .run_question_ask(QuestionAskParams {
                card_id: CARD.into(),
                author: "orchestrator".into(),
                title: "q".into(),
                body: "b".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                attachments: Vec::new(),
            })
            .await
            .unwrap_err();
        let answer = pinned
            .run_question_answer(QuestionAnswerParams {
                question_id: "hylla.work@main/question/x".into(),
                author: "orchestrator".into(),
                body: "b".into(),
                follow_up: None,
            })
            .await
            .unwrap_err();
        // Even its own card: an agent never archives or moves a card.
        for (err, code) in [
            (create, "settings-admin-forbidden"),
            (moved, BOARD_WRITE_FORBIDDEN),
            (archived, BOARD_WRITE_FORBIDDEN),
            (unarchived, BOARD_WRITE_FORBIDDEN),
            (ask, "settings-admin-forbidden"),
            (answer, "settings-admin-forbidden"),
        ] {
            assert!(matches!(err, CardToolError::OrchOnly { .. }), "{err:?}");
            assert_eq!(err.code(), code, "{err:?}");
        }
    }

    /// Files attach to a card and to a comment on it, show on the board read,
    /// and never to a node on another card; a missing file writes nothing.
    #[tokio::test]
    async fn attach_writes_references_the_board_shows_and_refuses_off_card_targets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        let author = || Author::new("orchestrator").expect("author");
        for key in ["shots", "other"] {
            work.create_card(
                hylla_work::NewCard {
                    key: key.into(),
                    author: author(),
                    title: key.into(),
                    column: "todo".into(),
                    body: "b".into(),
                },
                &cols,
            )
            .await
            .expect("card");
        }
        let comment_on = |card: &str, key: &str| {
            let card = work.id_for(WorkNodeKind::Card, card).expect("id");
            let key = key.to_owned();
            let work = &work;
            async move {
                work.create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key,
                        author: author(),
                        body: "c".into(),
                    },
                    &[(WorkEdgeKind::On, card)],
                )
                .await
                .expect("comment")
            }
        };
        let mine = comment_on("shots", "mine").await;
        let theirs = comment_on("other", "theirs").await;
        let files = tempfile::tempdir().expect("files");
        let png = files.path().join("shot.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nbody").expect("png");
        let png = png.to_str().expect("utf8").to_owned();
        let attach = |target_id: Option<String>, paths: Vec<String>| CardAttachParams {
            card_key: "shots".into(),
            target_id,
            author: "orchestrator".into(),
            paths,
        };
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");

        // No declared limit: nothing can size a file before reading it.
        let undeclared = server(Some(work_graph_reopen(&dir).await), None)
            .await
            .with_settings(settings.clone())
            .run_card_attach(attach(None, vec![png.clone()]))
            .await
            .unwrap_err();
        assert_eq!(
            undeclared.code(),
            "attachment-limits-undeclared",
            "{undeclared:?}"
        );

        settings
            .seed_default_attachment_limits()
            .await
            .expect("seed limits");
        let orch = server(Some(work), None)
            .await
            .with_settings(settings.clone());

        let on_card = orch
            .run_card_attach(attach(None, vec![png.clone()]))
            .await
            .expect("attach to card");
        assert_eq!(on_card.attachments[0].media_type, "image/png");
        orch.run_card_attach(attach(Some(mine.id.to_string()), vec![png.clone()]))
            .await
            .expect("attach to comment");

        let off = orch
            .run_card_attach(attach(Some(theirs.id.to_string()), vec![png.clone()]))
            .await
            .unwrap_err();
        assert_eq!(off.code(), "attachment-target-invalid", "{off:?}");

        let missing = files.path().join("gone.png");
        let bad = orch
            .run_card_attach(attach(
                None,
                vec![png.clone(), missing.to_str().expect("utf8").into()],
            ))
            .await
            .unwrap_err();
        assert_eq!(bad.code(), "attachment-invalid", "{bad:?}");
        assert!(bad.to_string().contains("gone.png"), "{bad}");

        let board = orch
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
            })
            .await
            .expect("board");
        let shots = board
            .cards
            .iter()
            .find(|c| c.card_id == "shots")
            .expect("card");
        assert_eq!(
            shots.attachments.len(),
            1,
            "the refused call wrote nothing: {:?}",
            shots.attachments
        );
        assert_eq!(shots.comments[0].attachments.len(), 1);
        assert_eq!(shots.attachments[0].path, on_card.attachments[0].path);

        let env = files.path().join(".env");
        std::fs::write(&env, "KEY=secret").expect("env");
        let secret = orch
            .run_card_attach(attach(None, vec![env.to_str().expect("utf8").into()]))
            .await
            .unwrap_err();
        assert_eq!(secret.code(), "attachment-invalid", "{secret:?}");
        assert!(secret.to_string().contains(".env file"), "{secret}");

        settings
            .attachment_limits_set(&hylla_settings::AttachmentLimits {
                max_bytes: std::num::NonZeroU64::new(4).expect("non-zero"),
            })
            .await
            .expect("lower the limit");
        let big = orch
            .run_card_attach(attach(None, vec![png.clone()]))
            .await
            .unwrap_err();
        assert_eq!(big.code(), "attachment-too-large", "{big:?}");

        let pinned = server(Some(work_graph_reopen(&dir).await), Some(pin())).await;
        let refused = pinned
            .run_card_attach(attach(None, vec![png]))
            .await
            .unwrap_err();
        assert!(
            matches!(refused, CardToolError::OrchOnly { .. }),
            "{refused:?}"
        );
    }

    async fn work_graph_reopen(dir: &tempfile::TempDir) -> WorkGraph {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        WorkGraph::open_at(&path, &cascade).await.expect("reopen")
    }
}
