//! `hylla_board_search` — one orch-only call over the board: columns, states,
//! a group of either, or all, matched by keyword, vector or both — plus the
//! orch-only `hylla_settings_board_search_get` / `hylla_settings_board_search_set`
//! that declare whether board embeddings are on and which model makes them.
//!
//! Board embeddings ship off. While they are off, or no model declarations
//! are wired on this serve, the tool's advertised `mode` is `keyword` alone and
//! a vector or mixed call is refused naming the setting.

use hylla_settings::{BOARD_SEARCH_KEY, BoardSearchChange, BoardSearchSettings};
use hylla_work::{
    BoardSearchAnswer, BoardSearchRefusal, BoardSearchRequest, CardKind, CardState, MatchField,
    MatchVia, SearchMode, WorkError,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;
use crate::tools::card::{BOARD_DATA_FAILED, DRIFT_TO_AN_AGENT, log_raw_cas_refusal};
use crate::tools::settings::SettingsModelToolError;

const TOOL: &str = "hylla_board_search";

/// How a query is matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BoardSearchMode {
    /// Any query word in the text, ranked by relevance.
    Keyword,
    /// Nearest meaning, through board embeddings.
    Vector,
    /// Both rankings, fused by their declared weights.
    Mixed,
}

/// Every mode, in the order the schema lists them.
const ALL_MODES: [BoardSearchMode; 3] = [
    BoardSearchMode::Keyword,
    BoardSearchMode::Vector,
    BoardSearchMode::Mixed,
];

impl BoardSearchMode {
    fn mode(self) -> SearchMode {
        match self {
            Self::Keyword => SearchMode::Keyword,
            Self::Vector => SearchMode::Vector,
            Self::Mixed => SearchMode::Mixed,
        }
    }

    fn of(mode: SearchMode) -> Self {
        match mode {
            SearchMode::Keyword => Self::Keyword,
            SearchMode::Vector => Self::Vector,
            SearchMode::Mixed => Self::Mixed,
        }
    }

    fn as_str(self) -> &'static str {
        self.mode().as_str()
    }
}

/// A state a card is in.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CardStateWire {
    /// Not archived.
    Active,
    /// Archived: off the default board read, still stored.
    Archived,
    /// Carries a question nobody has answered.
    Waiting,
}

impl CardStateWire {
    fn of(state: CardState) -> Self {
        match state {
            CardState::Active => Self::Active,
            CardState::Archived => Self::Archived,
            CardState::Waiting => Self::Waiting,
        }
    }

    fn into_state(self) -> CardState {
        match self {
            Self::Active => CardState::Active,
            Self::Archived => CardState::Archived,
            Self::Waiting => CardState::Waiting,
        }
    }
}

/// `hylla_board_search` input. Every part is optional; together they keep
/// only cards that pass all of them.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardSearchParams {
    /// Words to search for. Omitted: every card the filters keep, in id order.
    pub query: Option<String>,
    /// How `query` matches: `keyword` finds any of its words in a card's
    /// title, text, comments, questions, answers, outcomes or file names,
    /// ranked by relevance; `vector` ranks by nearest meaning; `mixed` fuses
    /// both by the declared keyword and vector weights. Omitted: `keyword`.
    /// Vector and mixed need board
    /// embeddings on.
    pub mode: Option<BoardSearchMode>,
    /// `true`: a keyword match needs every word of `query` somewhere on the
    /// card or its thread. Omitted or `false`: any one word matches.
    pub every_word: Option<bool>,
    /// Keep cards in any of these columns. A run's card is in the column its
    /// body holds. An empty list keeps no card. Omitted: every column.
    pub columns: Option<Vec<String>>,
    /// Keep cards in any of these states: `active`, `archived`, `waiting` (a
    /// question nobody has answered). Omitted: every state, archived included.
    pub states: Option<Vec<CardStateWire>>,
    /// The most cards one page returns; more are reported as `truncated` with
    /// a `next_cursor`. Omitted: every match.
    pub limit: Option<u32>,
    /// The `next_cursor` of the page before. A board changed since refuses it.
    pub cursor: Option<String>,
}

/// Why one card matched.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MatchReasonDto {
    /// `keyword` or `vector`.
    pub via: String,
    /// `title`, `body`, `step_key`, `comment`, `question`, `answer`,
    /// `outcome` or `attachment`.
    pub field: String,
    /// The node holding that text: the card, or a node of its thread.
    pub node_id: String,
    /// bm25 relevance for keyword, cosine similarity for vector.
    pub score: f64,
    /// The query words found there; empty for a vector match.
    pub terms: Vec<String>,
}

/// One card a search returned.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardSearchCardDto {
    /// Card key, as `card_id` in `hylla_board_get`.
    pub card_id: String,
    /// Card node id.
    pub node_id: String,
    /// `board` or `run_step`.
    pub kind: String,
    /// A board card's title.
    pub title: Option<String>,
    /// Its column.
    pub column: Option<String>,
    /// Every state it is in.
    pub states: Vec<CardStateWire>,
    /// Rank score: bm25, similarity, or fused; absent without a query.
    pub score: Option<f64>,
    /// Why it matched, best first.
    pub reasons: Vec<MatchReasonDto>,
}

/// What the search left out, and why. A keyword hit only on a row's stored
/// metadata (such as its author, recipients or ids) is neither returned nor counted here: that
/// metadata can hold what this reader may not see, so a count of it would answer
/// whether a hidden word is on the board.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardSearchReportDto {
    /// Cards on the board an agent may read, archived ones included; the
    /// person's own columns are not counted.
    pub on_board: usize,
    /// Left out by `columns`.
    pub not_in_columns: usize,
    /// Left out by `states`.
    pub not_in_states: usize,
    /// Kept by the filters and matched by no part of the query.
    pub not_matched: usize,
    /// Pieces of text this search embedded before ranking.
    pub embedded_now: usize,
    /// Node ids of text the embedding model's input cap refuses; vector
    /// search cannot reach them.
    pub not_embedded: Vec<String>,
    /// Vector hits on nodes written after this read, left out.
    pub newer_than_view: usize,
    /// Node ids of text that changed while this search embedded it: ranked
    /// by the text this search read, with no vector saved, so the next search
    /// embeds the new text.
    pub changed_while_embedding: Vec<String>,
    /// Cards whose nearest piece is under the model's declared similarity
    /// threshold, so meaning did not return them.
    pub below_threshold: usize,
}

/// `hylla_board_search` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardSearchOutput {
    /// The `work.db` write the board was read at.
    pub at_seq: i64,
    /// This page's cards, best first.
    pub cards: Vec<BoardSearchCardDto>,
    /// Every card that matched, across all pages.
    pub matched: usize,
    /// `true` when `limit` cut matches that follow.
    pub truncated: bool,
    /// Pass as `cursor` for the next page.
    pub next_cursor: Option<String>,
    /// What was left out and why.
    pub filtered: BoardSearchReportDto,
    /// The modes this serve offers now.
    pub modes: Vec<BoardSearchMode>,
}

/// Wire shape of the board search setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardSearchSettingsDto {
    /// Whether board text is embedded, offering vector and mixed search. Off
    /// by default: turning it on sends card text to the named model.
    pub embeddings: bool,
    /// The `models.<id>` row (see `hylla_settings_model_set`) whose model
    /// embeds the board. Required while `embeddings` is true.
    pub embedding_model: Option<String>,
    /// The least cosine similarity, -1.0 to 1.0, a card must reach for a
    /// search by meaning to return it, for `embedding_model`'s scores.
    /// Required while `embeddings` is true.
    #[serde(default)]
    pub similarity_threshold: Option<f64>,
    /// How much the keyword ranking counts in a mixed search, 0.0 to 1.0.
    pub keyword_weight: f64,
    /// How much the meaning ranking counts in a mixed search, 0.0 to 1.0;
    /// not both 0.
    pub vector_weight: f64,
    /// A positive search deadline in milliseconds is required.
    #[serde(default)]
    pub search_deadline_ms: Option<u64>,
    /// Whether comments are embedded for vector and mixed search, sending
    /// their text to the model too. While off only cards, questions, answers
    /// and outcomes are embedded. Keyword search finds comments either way.
    #[serde(default)]
    pub embed_comments: bool,
}

/// `hylla_settings_board_search_set` input: the whole row, except that an
/// omitted `embed_comments` keeps the stored value.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardSearchSettingsSetParams {
    /// Whether board text is embedded, offering vector and mixed search. Off
    /// by default: turning it on sends card text to the named model.
    pub embeddings: bool,
    /// The `models.<id>` row (see `hylla_settings_model_set`) whose model
    /// embeds the board. Required while `embeddings` is true.
    pub embedding_model: Option<String>,
    /// The least cosine similarity, -1.0 to 1.0, a card must reach for a
    /// search by meaning to return it, for `embedding_model`'s scores.
    /// Required while `embeddings` is true.
    #[serde(default)]
    pub similarity_threshold: Option<f64>,
    /// How much the keyword ranking counts in a mixed search, 0.0 to 1.0.
    pub keyword_weight: f64,
    /// How much the meaning ranking counts in a mixed search, 0.0 to 1.0;
    /// not both 0.
    pub vector_weight: f64,
    /// A positive search deadline in milliseconds is required.
    #[serde(default)]
    pub search_deadline_ms: Option<u64>,
    /// Whether comments are embedded for vector and mixed search, sending
    /// their text to the model too. Omitted, it keeps the stored value (off
    /// when none is stored); while off only cards, questions, answers and
    /// outcomes are embedded. Keyword search finds comments either way.
    #[serde(default)]
    pub embed_comments: Option<bool>,
}

impl BoardSearchSettingsSetParams {
    fn into_change(self) -> BoardSearchChange {
        BoardSearchChange {
            embeddings: self.embeddings,
            embedding_model: self.embedding_model,
            similarity_threshold: self.similarity_threshold,
            keyword_weight: self.keyword_weight,
            vector_weight: self.vector_weight,
            search_deadline_ms: self.search_deadline_ms,
            embed_comments: self.embed_comments,
        }
    }
}

/// `hylla_settings_board_search_get` output.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct BoardSearchSettingsGetOutput {
    /// `true` iff the setting is declared.
    pub found: bool,
    /// The declaration when `found`.
    pub settings: Option<BoardSearchSettingsDto>,
}

/// `hylla_settings_board_search_set` output.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct BoardSearchSettingsSetOutput {
    /// The declaration now stored, read back.
    pub settings: BoardSearchSettingsDto,
}

/// Wire params for `hylla_settings_board_search_get`; it takes none.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardSearchSettingsGetParams {}

/// Board search failures; each names what it refused.
#[derive(Debug, thiserror::Error)]
pub(crate) enum BoardSearchToolError {
    /// No work graph is wired.
    #[error("`{TOOL}` unavailable: no work.db configured on this server")]
    WorkNotConfigured,
    /// The serve is pinned to a card; the board is the orchestrator's.
    #[error("`{TOOL}` is orchestrator-only; this serve is pinned to card `{pinned}`")]
    OrchOnly { pinned: String },
    /// This serve's own try, at its start, to make the board's vector index
    /// failed. Nothing on a serve tries again, so this says what does work
    /// rather than "try again".
    #[error(
        "`{TOOL}`: {} board search could not get ready on this serve: {}. Search by keyword (mode \"keyword\") meanwhile, or fix that and restart `hylla serve`, which makes the index as it starts. What failed: {reason}",
        mode.as_str(),
        cause.plain()
    )]
    ServeIndexFailed {
        mode: SearchMode,
        cause: hylla_work::IndexFailCause,
        reason: String,
    },
    /// A storage refusal that lost a race on the board's own write. It holds no id
    /// and no row text; the log has the detail.
    #[error("`{TOOL}` failed: {}", DRIFT_TO_AN_AGENT)]
    LostRace,
    /// A storage refusal no read cures. It holds no id and no row text; the log
    /// has the detail.
    #[error("`{TOOL}` cannot complete: {}", BOARD_DATA_FAILED)]
    ReadCannotComplete,
    /// The shared board search refused or failed.
    #[error("`{TOOL}`: {0}")]
    Search(#[from] BoardSearchRefusal),
    /// settings.db is not wired on this serve.
    #[error(transparent)]
    Settings(#[from] SettingsModelToolError),
}

impl BoardSearchToolError {
    fn code(&self) -> &'static str {
        use BoardSearchRefusal as R;
        match self {
            Self::WorkNotConfigured => "work-not-configured",
            Self::OrchOnly { .. } => "settings-admin-forbidden",
            Self::LostRace => "work-graph-failed",
            Self::ReadCannotComplete => "read-cannot-complete",
            Self::Search(R::EmbeddingsOff { .. }) => "board-embeddings-off",
            Self::Search(R::ModelsNotWired) => "board-models-not-wired",
            Self::Search(R::GettingReady { .. }) => "board-search-getting-ready",
            Self::ServeIndexFailed { .. } | Self::Search(R::IndexFailed { .. }) => {
                "board-search-index-failed"
            }
            Self::Search(R::Model(_)) => "board-embedding-model-invalid",
            Self::Search(R::Weights(_)) => "board-ranking-weights-invalid",
            Self::Search(R::ZeroLimit) => "limit-invalid",
            Self::Search(R::Work(e)) => match **e {
                WorkError::EmptyQuery => "query-empty",
                WorkError::BadSearchCursor { .. } => "cursor-invalid",
                WorkError::SearchCursorStale { .. } => "cursor-stale",
                WorkError::QueryTooLong { .. } => "query-too-long",
                WorkError::Embedding { .. } => "board-embedding-failed",
                WorkError::VectorWidthMismatch { .. } => "board-vector-width-mismatch",
                _ => "work-graph-failed",
            },
            Self::Search(R::Settings(e))
                if matches!(
                    **e,
                    hylla_settings::SettingsError::InvalidBoardSearch { .. }
                ) =>
            {
                "invalid-board-search"
            }
            Self::Search(R::Settings(e))
                if matches!(
                    **e,
                    hylla_settings::SettingsError::UnreadableBoardSearch { .. }
                ) =>
            {
                "board-search-unreadable"
            }
            Self::Search(R::Settings(_)) | Self::Settings(_) => "settings-failed",
        }
    }

    /// The field a refused declaration names, so a caller need not parse prose.
    fn field(&self) -> Option<&'static str> {
        match self {
            Self::Search(BoardSearchRefusal::Settings(e)) => match **e {
                hylla_settings::SettingsError::InvalidBoardSearch { field, .. } => Some(field),
                _ => None,
            },
            _ => None,
        }
    }

    fn is_internal(&self) -> bool {
        match self {
            Self::WorkNotConfigured
            | Self::Settings(_)
            | Self::ServeIndexFailed { .. }
            | Self::LostRace
            | Self::ReadCannotComplete => true,
            Self::Search(refusal) => !refusal.is_caller_error(),
            Self::OrchOnly { .. } => false,
        }
    }
}

impl From<BoardSearchToolError> for rmcp::ErrorData {
    fn from(err: BoardSearchToolError) -> Self {
        let mut data = serde_json::json!({ "hylla_error": err.code() });
        let names_the_setting = match &err {
            BoardSearchToolError::Search(BoardSearchRefusal::EmbeddingsOff { .. }) => true,
            BoardSearchToolError::Search(BoardSearchRefusal::Settings(e)) => matches!(
                **e,
                hylla_settings::SettingsError::UnreadableBoardSearch { .. }
            ),
            _ => false,
        };
        if names_the_setting {
            data["setting"] = serde_json::Value::String(BOARD_SEARCH_KEY.to_owned());
        }
        if let Some(field) = err.field() {
            data["field"] = serde_json::Value::String(field.to_owned());
        }
        if let BoardSearchToolError::ServeIndexFailed { cause, .. }
        | BoardSearchToolError::Search(BoardSearchRefusal::IndexFailed { cause, .. }) = &err
        {
            data["cause"] = serde_json::json!(cause);
        }
        if err.is_internal() {
            rmcp::ErrorData::internal_error(err.to_string(), Some(data))
        } else {
            rmcp::ErrorData::invalid_params(err.to_string(), Some(data))
        }
    }
}

/// A raw storage refusal's text names a row and its detail, so an agent reads fixed
/// words as on every other board tool, and the log keeps the real error.
pub(crate) fn sealing_raw_refusal(err: BoardSearchToolError) -> BoardSearchToolError {
    match err {
        BoardSearchToolError::Search(BoardSearchRefusal::Work(work))
            if work.is_raw_cas_refusal() =>
        {
            log_raw_cas_refusal(TOOL, &work);
            if work.is_raw_cas_fault() {
                BoardSearchToolError::ReadCannotComplete
            } else {
                BoardSearchToolError::LostRace
            }
        }
        other => other,
    }
}

fn settings_dto(s: &BoardSearchSettings) -> BoardSearchSettingsDto {
    BoardSearchSettingsDto {
        embeddings: s.embeddings,
        embedding_model: s.embedding_model.clone(),
        similarity_threshold: s.similarity_threshold,
        keyword_weight: s.keyword_weight,
        vector_weight: s.vector_weight,
        search_deadline_ms: s.search_deadline_ms,
        embed_comments: s.embed_comments,
    }
}

fn field_name(field: MatchField) -> &'static str {
    match field {
        MatchField::Title => "title",
        MatchField::Body => "body",
        MatchField::StepKey => "step_key",
        MatchField::Comment => "comment",
        MatchField::Question => "question",
        MatchField::Answer => "answer",
        MatchField::Outcome => "outcome",
        MatchField::Attachment => "attachment",
    }
}

fn output(page: BoardSearchAnswer) -> BoardSearchOutput {
    BoardSearchOutput {
        at_seq: page.at_seq,
        cards: page
            .cards
            .into_iter()
            .map(|card| BoardSearchCardDto {
                card_id: card.key,
                node_id: card.id.to_string(),
                kind: match card.kind {
                    CardKind::Board => "board",
                    CardKind::RunStep => "run_step",
                }
                .to_owned(),
                title: card.title,
                column: card.column,
                states: card.states.into_iter().map(CardStateWire::of).collect(),
                score: card.score,
                reasons: card
                    .reasons
                    .into_iter()
                    .map(|r| MatchReasonDto {
                        via: match r.via {
                            MatchVia::Keyword => "keyword",
                            MatchVia::Vector => "vector",
                        }
                        .to_owned(),
                        field: field_name(r.field).to_owned(),
                        node_id: r.node.to_string(),
                        score: r.score,
                        terms: r.terms,
                    })
                    .collect(),
            })
            .collect(),
        matched: page.matched,
        truncated: page.truncated,
        next_cursor: page.next_cursor,
        filtered: BoardSearchReportDto {
            on_board: page.filtered.on_board,
            not_in_columns: page.filtered.not_in_columns,
            not_in_states: page.filtered.not_in_states,
            not_matched: page.filtered.not_matched,
            embedded_now: page.filtered.embedded_now,
            not_embedded: page
                .filtered
                .not_embedded
                .iter()
                .map(ToString::to_string)
                .collect(),
            newer_than_view: page.filtered.newer_than_view,
            changed_while_embedding: page
                .filtered
                .changed_while_embedding
                .iter()
                .map(ToString::to_string)
                .collect(),
            below_threshold: page.filtered.below_threshold,
        },
        modes: page.modes.into_iter().map(BoardSearchMode::of).collect(),
    }
}

#[tool_router(router = board_search_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// One search over the board (orch-only).
    #[tool(
        name = "hylla_board_search",
        description = "Orch-only: searches the board in one call. Filters keep cards in any of the given columns and any of the given states (active, archived, waiting); omit both for every card. A query matches by keyword (any word in a card's title, text, comments, questions, answers, outcomes or file names, ranked by relevance; the last word, with nothing after it, also matches words it begins), vector (nearest meaning, only cards at or above the model's declared similarity threshold) or mixed (both, fused by the declared keyword and vector weights). Each card says why it matched. Every match is returned unless limit pages them; filtered counts what was left out, except a keyword hit only on a row's stored metadata (such as its author, recipients or ids), which is neither returned nor counted."
    )]
    async fn hylla_board_search_tool(
        &self,
        Parameters(params): Parameters<BoardSearchParams>,
    ) -> Result<Json<BoardSearchOutput>, rmcp::ErrorData> {
        self.scope().check_tool(TOOL)?;
        self.run_board_search(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reads the board search setting (orch-only).
    #[tool(
        name = "hylla_settings_board_search_get",
        description = "Orch-only: reads whether board embeddings are on, which model makes them, its similarity threshold, mixed search's keyword and vector weights, and whether comments are embedded."
    )]
    async fn hylla_settings_board_search_get_tool(
        &self,
        Parameters(_params): Parameters<BoardSearchSettingsGetParams>,
    ) -> Result<Json<BoardSearchSettingsGetOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_board_search_get")?;
        self.run_board_search_settings_get()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Declares the board search setting (orch-only).
    #[tool(
        name = "hylla_settings_board_search_set",
        description = "Orch-only: turns board embeddings on or off. On needs embedding_model naming a declared models.<id> embedding row and similarity_threshold, the least cosine similarity a card must reach for that model. The model is checked when asked; the board's vector index is made when the person approves, before the setting is applied, and a model gone by then applies nothing. Off by default. embed_comments also embeds comments for vector and mixed search; omitted, it keeps the stored value (off when none is stored). The next such search embeds any comment not embedded yet."
    )]
    async fn hylla_settings_board_search_set_tool(
        &self,
        Parameters(params): Parameters<BoardSearchSettingsSetParams>,
    ) -> Result<Json<BoardSearchSettingsSetOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_board_search_set")?;
        self.run_board_search_settings_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    fn refuse_pinned_board_search(&self) -> Result<(), BoardSearchToolError> {
        match self.card_pin() {
            Some(pin) => Err(BoardSearchToolError::OrchOnly {
                pinned: pin.card_id().to_owned(),
            }),
            None => Ok(()),
        }
    }

    /// The modes this serve offers now, as the shared board search decides
    /// them. A setting that cannot be read offers what needs none.
    async fn offered_board_search_modes(&self) -> Vec<BoardSearchMode> {
        let setting = hylla_work::board_search_setting(self.settings_db().ok())
            .await
            .ok()
            .flatten();
        hylla_work::offered_modes(setting.as_ref(), self.board_cascade())
            .into_iter()
            .map(BoardSearchMode::of)
            .collect()
    }

    /// Runs the shared board search. No settings.db on this serve offers
    /// keyword search alone.
    pub(crate) async fn run_board_search(
        &self,
        params: BoardSearchParams,
    ) -> Result<BoardSearchOutput, BoardSearchToolError> {
        let work = self
            .work_graph()
            .ok_or(BoardSearchToolError::WorkNotConfigured)?;
        self.refuse_pinned_board_search()?;
        let request = BoardSearchRequest {
            query: params.query,
            mode: params.mode.map(BoardSearchMode::mode),
            every_word: params.every_word.unwrap_or(false),
            columns: params.columns,
            states: params
                .states
                .map(|s| s.into_iter().map(CardStateWire::into_state).collect()),
            limit: params.limit,
            cursor: params.cursor,
        };
        // The person's own columns are not an agent's to search: their cards
        // are neither returned nor counted (DL-574 item 3).
        let started = std::time::Instant::now();
        let withheld = match self.settings_db().ok() {
            Some(db) => hylla_work::board_columns(db)
                .await
                .map_err(BoardSearchRefusal::from)?
                .private(),
            None => std::collections::BTreeSet::new(),
        };
        let columns_took = started.elapsed();
        if columns_took >= crate::SLOW_CALL {
            tracing::warn!(took = ?columns_took, "a board search's column read was slow");
        }
        let started = std::time::Instant::now();
        let reads_before = work.reader_timing();
        let retries_before = work.lock_retry_snapshot();
        let page = hylla_work::search_board_withholding(
            work,
            self.settings_db().ok(),
            self.board_cascade(),
            request,
            withheld,
        )
        .await
        .map_err(|e| self.naming_unreadable(e))
        .map_err(|e| self.naming_index_failure(e))
        .map_err(sealing_raw_refusal)?;
        let search_took = started.elapsed();
        if search_took >= crate::SLOW_CALL {
            // The work.db reader's gate, blocking-pool queue and operation
            // time over the search say whether it waited on work.db or on
            // something else.
            let delta = match (reads_before, work.reader_timing()) {
                (Some((g0, q0, o0)), Some((g1, q1, o1))) => {
                    let ns = |a: u64, b: u64| std::time::Duration::from_nanos(b.saturating_sub(a));
                    format!(
                        "gate {:?}, queue {:?}, operation {:?}",
                        ns(g0, g1),
                        ns(q0, q1),
                        ns(o0, o1)
                    )
                }
                other => format!("unobserved: {other:?}"),
            };
            tracing::warn!(
                took = ?search_took,
                work_reader = %delta,
                retries_before = ?retries_before,
                retries_after = ?work.lock_retry_snapshot(),
                "a board search was slow"
            );
        }
        Ok(output(page))
    }

    /// An index not made yet, on a serve whose own try to make it failed, is
    /// that failure: nothing here is getting it ready.
    fn naming_index_failure(&self, refusal: BoardSearchRefusal) -> BoardSearchToolError {
        match (refusal, self.board_index_failure()) {
            (BoardSearchRefusal::GettingReady { mode }, Some((cause, reason))) => {
                BoardSearchToolError::ServeIndexFailed {
                    mode,
                    cause: *cause,
                    reason: reason.clone(),
                }
            }
            (other, _) => other.into(),
        }
    }

    /// A board model refused for a key that lies under a settings.db row this
    /// serve left out as unreadable names that row instead.
    fn naming_unreadable(&self, refusal: BoardSearchRefusal) -> BoardSearchRefusal {
        match refusal {
            BoardSearchRefusal::Model(why) => BoardSearchRefusal::Model(Box::new(
                why.naming_unreadable(self.unreadable_declarations()),
            )),
            other => other,
        }
    }

    async fn run_board_search_settings_get(
        &self,
    ) -> Result<BoardSearchSettingsGetOutput, BoardSearchToolError> {
        let db = self.settings_db()?;
        let settings = hylla_work::board_search_setting(Some(db))
            .await?
            .as_ref()
            .map(settings_dto);
        Ok(BoardSearchSettingsGetOutput {
            found: settings.is_some(),
            settings,
        })
    }

    /// Checks the named model, then writes the row. This call only ever runs
    /// against the copy a settings request tries (DL-631 item 2), so it makes
    /// nothing outside `settings.db`: the board's vector index is made after
    /// the person's yes is recorded, by the host that recorded it.
    async fn run_board_search_settings_set(
        &self,
        params: BoardSearchSettingsSetParams,
    ) -> Result<BoardSearchSettingsSetOutput, BoardSearchToolError> {
        self.work_graph()
            .ok_or(BoardSearchToolError::WorkNotConfigured)?;
        let db = self.settings_db()?;
        let declared = db
            .board_search_over_stored(params.into_change())
            .await
            .map_err(BoardSearchRefusal::from)?;
        let stored = hylla_work::declare_board_search_unready(db, self.board_cascade(), declared)
            .await
            .map_err(|e| self.naming_unreadable(e))?;
        Ok(BoardSearchSettingsSetOutput {
            settings: settings_dto(&stored),
        })
    }

    /// Narrows the advertised `mode` of `hylla_board_search` in `tools` to
    /// what this serve offers now, so an agent is never shown a mode it would
    /// be refused.
    pub(crate) async fn advertise_board_search_modes(&self, tools: &mut [rmcp::model::Tool]) {
        let Some(tool) = tools.iter_mut().find(|t| t.name.as_ref() == TOOL) else {
            return;
        };
        let modes = self.offered_board_search_modes().await;
        narrow_modes(tool, &modes);
    }
}

/// Rewrites `tool`'s `mode` choices to `modes` and says so in its description.
fn narrow_modes(tool: &mut rmcp::model::Tool, modes: &[BoardSearchMode]) {
    let keep = |name: &str| modes.iter().any(|m| m.as_str() == name);
    let mut schema = (*tool.input_schema).clone();
    let mode = schema
        .get_mut("properties")
        .and_then(|properties| properties.get_mut("mode"))
        .expect("board search input schema must declare mode");
    fn narrow(schema: &mut serde_json::Value, keep: &impl Fn(&str) -> bool) -> bool {
        if let Some(names) = schema
            .get_mut("enum")
            .and_then(serde_json::Value::as_array_mut)
        {
            names.retain(|name| name.as_str().is_some_and(keep));
            return true;
        }
        if let Some(arms) = schema
            .get_mut("oneOf")
            .and_then(serde_json::Value::as_array_mut)
        {
            arms.retain(|arm| {
                arm.get("const")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(keep)
            });
            return true;
        }
        let mut found = false;
        for keyword in ["anyOf", "allOf"] {
            if let Some(arms) = schema
                .get_mut(keyword)
                .and_then(serde_json::Value::as_array_mut)
            {
                for arm in arms {
                    found |= narrow(arm, keep);
                }
            }
        }
        found
    }
    assert!(
        narrow(mode, &keep),
        "board search mode schema must declare choices"
    );
    tool.input_schema = std::sync::Arc::new(schema);
    if modes.len() < ALL_MODES.len() {
        let said = tool.description.as_deref().unwrap_or_default();
        tool.description = Some(
            format!(
                "{said} Board embeddings are off here, so only keyword search is offered; hylla_settings_board_search_set turns them on."
            )
            .into(),
        );
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
    use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph};

    use super::*;
    use crate::ScopeBinding;

    fn cascade() -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        cascade
    }

    /// The mode names a `BoardSearchMode` schema allows, in either shape a
    /// schema generator writes a string enum in: `enum`, or `oneOf` of
    /// `const`s.
    fn schema_modes(def: &serde_json::Value) -> Vec<String> {
        let strings = |v: &serde_json::Value| v.as_str().map(str::to_owned);
        if let Some(names) = def.get("enum").and_then(serde_json::Value::as_array) {
            return names.iter().filter_map(strings).collect();
        }
        if let Some(arms) = def.get("anyOf").and_then(serde_json::Value::as_array) {
            return arms.iter().flat_map(schema_modes).collect();
        }
        def.get("oneOf")
            .and_then(serde_json::Value::as_array)
            .map(|arms| {
                arms.iter()
                    .filter_map(|arm| arm.get("const").and_then(strings))
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn server(
        dir: &tempfile::TempDir,
        settings: Option<hylla_settings::SettingsDb>,
    ) -> HyllaServer {
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
        let columns = DeclaredColumns::new(["backlog", "done"]).expect("columns");
        for (key, column, body) in [
            ("a", "backlog", "the heron flies"),
            ("b", "done", "the heron rests"),
        ] {
            work.create_card(
                NewCard {
                    key: key.to_owned(),
                    author: Author::new("orchestrator").expect("author"),
                    title: format!("card {key}"),
                    column: column.to_owned(),
                    body: body.to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        }
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("storage");
        let mut server =
            HyllaServer::new(ScopeBinding::unrestricted(), std::sync::Arc::new(storage))
                .with_work(work)
                .with_board_cascade(cascade());
        if let Some(settings) = settings {
            server = server.with_settings(settings);
        }
        server
    }

    async fn seeded() -> hylla_settings::SettingsDb {
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        db.seed_default_board_search().await.expect("seed");
        db
    }

    #[tokio::test]
    async fn the_declared_deadline_roundtrips_and_invalid_changes_preserve_the_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        let server = server(&dir, Some(db.clone())).await;
        let declaration = serde_json::json!({
            "embeddings": false,
            "embedding_model": null,
            "similarity_threshold": null,
            "keyword_weight": 1.0,
            "vector_weight": 1.0,
            "search_deadline_ms": 250
        });
        let written = server
            .run_board_search_settings_set(
                serde_json::from_value(declaration.clone()).expect("wire declaration"),
            )
            .await
            .expect("set");
        assert_eq!(written.settings.search_deadline_ms, Some(250));
        let read = server.run_board_search_settings_get().await.expect("get");
        assert!(read.found);
        assert_eq!(read.settings, Some(written.settings));
        let before = db.setting_get(BOARD_SEARCH_KEY).await.expect("raw row");
        assert!(before.is_some());
        assert_eq!(
            before.as_ref().expect("row").value["search_deadline_ms"],
            serde_json::json!(250)
        );

        for deadline in [serde_json::json!(0), serde_json::Value::Null] {
            let mut invalid = declaration.clone();
            invalid["search_deadline_ms"] = deadline;
            let err = server
                .run_board_search_settings_set(
                    serde_json::from_value(invalid).expect("wire shape decodes"),
                )
                .await
                .expect_err("invalid deadline");
            let wire = rmcp::ErrorData::from(err);
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            let data = wire.data.expect("data");
            assert_eq!(data["hylla_error"], "invalid-board-search");
            assert_eq!(data["field"], "search_deadline_ms");
            assert_eq!(
                db.setting_get(BOARD_SEARCH_KEY).await.expect("raw row"),
                before
            );
        }
        for deadline in [serde_json::json!("250"), serde_json::json!(-1)] {
            let mut invalid = declaration.clone();
            invalid["search_deadline_ms"] = deadline;
            assert!(serde_json::from_value::<BoardSearchSettingsSetParams>(invalid).is_err());
            assert_eq!(
                db.setting_get(BOARD_SEARCH_KEY).await.expect("raw row"),
                before
            );
        }
    }

    fn keyword_only() -> serde_json::Value {
        serde_json::json!({
            "embeddings": false,
            "keyword_weight": 1.0,
            "vector_weight": 1.0,
            "search_deadline_ms": 250
        })
    }

    /// A set that changes another field and leaves `embed_comments` out keeps
    /// the stored value, so the request the person approves shows no change
    /// for it.
    #[tokio::test]
    async fn an_omitted_embed_comments_keeps_the_stored_value_and_shows_no_change() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        let mut stored = keyword_only();
        stored["embed_comments"] = serde_json::json!(true);
        db.setting_set(BOARD_SEARCH_KEY, &stored)
            .await
            .expect("stored on");
        let copy = db.scratch_copy().await.expect("copy");
        let server = server(&dir, Some(copy.db().clone())).await;
        let mut asked = keyword_only();
        asked["keyword_weight"] = serde_json::json!(0.5);
        let written = server
            .run_board_search_settings_set(serde_json::from_value(asked).expect("wire"))
            .await
            .expect("set");
        assert!(written.settings.embed_comments, "omitted keeps it on");
        let shown = copy.changes().await.expect("changes").shown();
        let fields: Vec<&str> = shown.iter().map(|l| l.field.as_str()).collect();
        assert_eq!(fields, vec!["value.keyword_weight"], "{shown:?}");
    }

    /// An explicit value sets it either way, over a stored row of the other.
    #[tokio::test]
    async fn an_explicit_embed_comments_sets_it_on_and_off() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        let server = server(&dir, Some(db.clone())).await;
        db.setting_set(BOARD_SEARCH_KEY, &keyword_only())
            .await
            .expect("stored off");
        for flag in [true, false, true] {
            let mut asked = keyword_only();
            asked["embed_comments"] = serde_json::json!(flag);
            let written = server
                .run_board_search_settings_set(serde_json::from_value(asked).expect("wire"))
                .await
                .expect("set");
            assert_eq!(written.settings.embed_comments, flag);
            let read = server.run_board_search_settings_get().await.expect("get");
            assert_eq!(read.settings.map(|s| s.embed_comments), Some(flag));
        }
    }

    /// With no stored row, an omitted `embed_comments` is off.
    #[tokio::test]
    async fn an_omitted_embed_comments_with_no_stored_row_is_off() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        let server = server(&dir, Some(db.clone())).await;
        let written = server
            .run_board_search_settings_set(serde_json::from_value(keyword_only()).expect("wire"))
            .await
            .expect("set");
        assert!(!written.settings.embed_comments);
        let row = db
            .setting_get(BOARD_SEARCH_KEY)
            .await
            .expect("row")
            .expect("row");
        assert_eq!(row.value, keyword_only(), "off writes no new key");
    }

    /// `embed_comments` is set and read through the tool; an explicit off
    /// leaves the stored row exactly as a build without it writes.
    #[tokio::test]
    async fn embed_comments_round_trips_and_off_stores_no_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        let server = server(&dir, Some(db.clone())).await;
        let declaration = serde_json::json!({
            "embeddings": false,
            "keyword_weight": 1.0,
            "vector_weight": 1.0,
            "search_deadline_ms": 250
        });
        let mut on = declaration.clone();
        on["embed_comments"] = serde_json::json!(true);
        let written = server
            .run_board_search_settings_set(serde_json::from_value(on).expect("wire"))
            .await
            .expect("set on");
        assert!(written.settings.embed_comments);
        let read = server.run_board_search_settings_get().await.expect("get");
        assert_eq!(read.settings.map(|s| s.embed_comments), Some(true));
        let row = db.setting_get(BOARD_SEARCH_KEY).await.expect("row");
        assert_eq!(
            row.expect("row").value["embed_comments"],
            serde_json::json!(true)
        );

        let mut off = declaration.clone();
        off["embed_comments"] = serde_json::json!(false);
        let written = server
            .run_board_search_settings_set(serde_json::from_value(off).expect("wire"))
            .await
            .expect("set off");
        assert!(!written.settings.embed_comments);
        let row = db
            .setting_get(BOARD_SEARCH_KEY)
            .await
            .expect("row")
            .expect("row");
        assert_eq!(row.value, declaration, "off writes no new key");
        let read = server.run_board_search_settings_get().await.expect("get");
        assert_eq!(read.settings.map(|s| s.embed_comments), Some(false));
    }

    #[tokio::test]
    async fn keyword_search_runs_with_the_shipped_setting_and_filters_by_column() {
        let dir = tempfile::tempdir().expect("tempdir");
        let server = server(&dir, Some(seeded().await)).await;
        let out = server
            .run_board_search(BoardSearchParams {
                query: Some("heron".to_owned()),
                columns: Some(vec!["done".to_owned()]),
                ..BoardSearchParams::default()
            })
            .await
            .expect("search");
        let keys: Vec<&str> = out.cards.iter().map(|c| c.card_id.as_str()).collect();
        assert_eq!(keys, vec!["b"]);
        assert_eq!(out.filtered.not_in_columns, 1);
        assert_eq!(out.cards[0].reasons[0].via, "keyword");
        assert_eq!(out.cards[0].reasons[0].field, "body");
        assert_eq!(out.modes, vec![BoardSearchMode::Keyword]);
    }

    /// With embeddings off, vector and mixed are refused naming the setting,
    /// and the served schema offers keyword alone.
    #[tokio::test]
    async fn embeddings_off_refuses_vector_and_mixed_and_advertises_keyword_only() {
        for settings in [Some(seeded().await), None] {
            let dir = tempfile::tempdir().expect("tempdir");
            let server = server(&dir, settings).await;
            for (mode, query) in [
                (BoardSearchMode::Vector, Some("heron")),
                (BoardSearchMode::Mixed, Some("heron")),
                (BoardSearchMode::Vector, None),
                (BoardSearchMode::Mixed, None),
            ] {
                let err = server
                    .run_board_search(BoardSearchParams {
                        query: query.map(str::to_owned),
                        mode: Some(mode),
                        ..BoardSearchParams::default()
                    })
                    .await
                    .expect_err("refused");
                assert!(
                    matches!(
                        err,
                        BoardSearchToolError::Search(BoardSearchRefusal::EmbeddingsOff { .. })
                    ),
                    "{err:?}"
                );
                let wire = rmcp::ErrorData::from(err);
                let data = wire.data.expect("data");
                assert_eq!(data["hylla_error"], "board-embeddings-off");
                assert_eq!(data["setting"], BOARD_SEARCH_KEY);
            }
            let mut tools = server.visible_router_tools();
            server.advertise_board_search_modes(&mut tools).await;
            let tool = tools
                .iter()
                .find(|t| t.name.as_ref() == TOOL)
                .expect("served");
            let schema = serde_json::to_value(&*tool.input_schema).expect("schema");
            assert_eq!(
                schema_modes(&schema["properties"]["mode"]),
                vec!["keyword"],
                "{schema}"
            );
            assert!(
                tool.description
                    .as_deref()
                    .is_some_and(|d| d.contains("only keyword search")),
                "{:?}",
                tool.description
            );
        }
    }

    /// The unnarrowed schema lists all three modes, so the narrowing above is
    /// a narrowing and not the schema's own shape.
    #[test]
    fn the_served_schema_names_every_mode_before_narrowing() {
        let tools = HyllaServer::combined_tool_router().list_all();
        let tool = tools
            .iter()
            .find(|t| t.name.as_ref() == TOOL)
            .expect("served");
        let schema = serde_json::to_value(&*tool.input_schema).expect("schema");
        assert_eq!(
            schema_modes(&schema["properties"]["mode"]),
            vec!["keyword", "vector", "mixed"],
            "{schema}"
        );
    }

    #[tokio::test]
    async fn enabled_setting_without_a_cascade_advertises_keyword_only() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = seeded().await;
        db.setting_set(
            BOARD_SEARCH_KEY,
            &serde_json::json!({
                "embeddings": true, "embedding_model": "missing",
                "similarity_threshold": 0.3, "keyword_weight": 1.0, "vector_weight": 1.0
            }),
        )
        .await
        .expect("setting");
        let mut server = server(&dir, Some(db)).await;
        server.board_cascade = None;
        let mut tools = server.visible_router_tools();
        server.advertise_board_search_modes(&mut tools).await;
        let tool = tools
            .iter()
            .find(|tool| tool.name.as_ref() == TOOL)
            .expect("served");
        let schema = serde_json::to_value(&*tool.input_schema).expect("schema");
        assert_eq!(schema_modes(&schema["properties"]["mode"]), ["keyword"]);
    }

    #[tokio::test]
    async fn a_card_pinned_serve_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pin = crate::tools::card::CardPin::from_optional_parts(
            Some("a".to_owned()),
            Some("agent".to_owned()),
        )
        .expect("pin")
        .expect("bound");
        let server = server(&dir, None).await.with_card_pin(pin);
        assert!(matches!(
            server.run_board_search(BoardSearchParams::default()).await,
            Err(BoardSearchToolError::OrchOnly { .. })
        ));
    }

    /// The whole on path, through the real declaration resolver and a real
    /// HTTP client: a loopback embeddings endpoint that answers with constant
    /// vectors, so this proves wiring, not meaning.
    #[tokio::test]
    async fn turning_embeddings_on_offers_and_serves_vector_and_mixed() {
        let base = hylla_test_support::fixture_server::spawn_echo_embeddings_server(8);
        let mut declared = cascade();
        declared.push(
            Layer::defaults(hylla_config::EMBED_BATCH_DEFAULTS_TOML).expect("batch definition"),
        );
        declared.push(Layer::defaults(hylla_config::WEIGHTS_DEFAULTS_TOML).expect("weights"));
        declared.push(
            Layer::defaults(&format!(
                "[models.embed_board]\nmodel = \"loopback/fixture-embed\"\nembedding_dim = 8\nmax_input_tokens = 8192\ntokenizer = \"cl100k_base\"\n\n[providers.loopback]\nbase_url = \"{base}/v1\"\nauth_mode = \"none\"\ntimeout_ms = 5000\nconnect_timeout_ms = 2000\n"
            ))
            .expect("model declaration"),
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let db = seeded().await;
        let server = server(&dir, Some(db.clone()))
            .await
            .with_board_cascade(declared.clone());
        let on = server
            .run_board_search_settings_set(BoardSearchSettingsSetParams {
                embeddings: true,
                embedding_model: Some("embed_board".to_owned()),
                similarity_threshold: Some(0.3),
                keyword_weight: 1.0,
                vector_weight: 1.0,
                search_deadline_ms: Some(250),
                embed_comments: Some(false),
            })
            .await
            .expect("on");
        assert!(on.settings.embeddings);
        assert_eq!(on.settings.similarity_threshold, Some(0.3));

        let mut tools = server.visible_router_tools();
        server.advertise_board_search_modes(&mut tools).await;
        let tool = tools
            .iter()
            .find(|t| t.name.as_ref() == TOOL)
            .expect("served");
        let schema = serde_json::to_value(&*tool.input_schema).expect("schema");
        assert_eq!(
            schema_modes(&schema["properties"]["mode"]),
            vec!["keyword", "vector", "mixed"]
        );

        let heron = || BoardSearchParams {
            query: Some("heron".to_owned()),
            mode: Some(BoardSearchMode::Vector),
            ..BoardSearchParams::default()
        };
        // On, with no index made yet: the search says so rather than making
        // one, since making it is the deciding host's.
        let early = server.run_board_search(heron()).await;
        assert!(
            matches!(
                early,
                Err(BoardSearchToolError::Search(
                    BoardSearchRefusal::GettingReady { .. }
                ))
            ),
            "{early:?}"
        );
        let work = server.work_graph().expect("a work graph");
        assert!(
            hylla_work::ready_declared_board_search(work, &db, Some(&declared))
                .await
                .expect("the deciding host makes the index"),
            "made now"
        );
        let vector = server.run_board_search(heron()).await.expect("vector");
        assert_eq!(vector.filtered.embedded_now, 2);
        assert_eq!(vector.cards.len(), 2);
        assert_eq!(vector.modes.len(), 3);
        let mixed = server
            .run_board_search(BoardSearchParams {
                query: Some("flies".to_owned()),
                mode: Some(BoardSearchMode::Mixed),
                ..BoardSearchParams::default()
            })
            .await
            .expect("mixed");
        assert_eq!(mixed.filtered.embedded_now, 0, "already embedded");
        assert_eq!(
            mixed.cards[0].card_id, "a",
            "the keyword match leads the fusion"
        );
    }

    /// A stored setting that cannot be read is the operator's declaration to
    /// fix: vector and mixed search refuse as the caller's error, tagged and
    /// naming the row, never as a server fault. Keyword search still runs.
    #[tokio::test]
    async fn an_unreadable_setting_refuses_vector_and_mixed_as_a_declaration() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = seeded().await;
        db.setting_set(BOARD_SEARCH_KEY, &serde_json::json!({"embeddings": "yes"}))
            .await
            .expect("store a row no settings surface would write");
        let server = server(&dir, Some(db)).await;
        for mode in [BoardSearchMode::Vector, BoardSearchMode::Mixed] {
            let err = server
                .run_board_search(BoardSearchParams {
                    query: Some("heron".to_owned()),
                    mode: Some(mode),
                    ..BoardSearchParams::default()
                })
                .await
                .expect_err("refused");
            let wire = rmcp::ErrorData::from(err);
            assert_eq!(
                wire.code,
                rmcp::model::ErrorCode::INVALID_PARAMS,
                "{wire:?}"
            );
            let data = wire.data.expect("data");
            assert_eq!(data["hylla_error"], "board-search-unreadable");
            assert_eq!(data["setting"], BOARD_SEARCH_KEY);
            assert!(wire.message.contains(BOARD_SEARCH_KEY), "{}", wire.message);
        }
        let keyword = server
            .run_board_search(BoardSearchParams {
                query: Some("heron".to_owned()),
                ..BoardSearchParams::default()
            })
            .await
            .expect("keyword search needs no setting");
        assert_eq!(keyword.cards.len(), 2);
        let mut tools = server.visible_router_tools();
        server.advertise_board_search_modes(&mut tools).await;
        let tool = tools
            .iter()
            .find(|tool| tool.name.as_ref() == TOOL)
            .expect("served");
        let schema = serde_json::to_value(&*tool.input_schema).expect("schema");
        assert_eq!(schema_modes(&schema["properties"]["mode"]), ["keyword"]);
    }

    /// Turning embeddings on checks the named model first; one that does not
    /// resolve writes nothing, and the setting stays off.
    #[tokio::test]
    async fn turning_embeddings_on_with_an_undeclared_model_writes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = seeded().await;
        let server = server(&dir, Some(db.clone())).await;
        let err = server
            .run_board_search_settings_set(BoardSearchSettingsSetParams {
                embeddings: true,
                embedding_model: Some("embed_board".to_owned()),
                similarity_threshold: Some(0.3),
                keyword_weight: 1.0,
                vector_weight: 1.0,
                search_deadline_ms: Some(250),
                embed_comments: Some(false),
            })
            .await
            .expect_err("no models.embed_board declared");
        assert!(
            matches!(
                err,
                BoardSearchToolError::Search(BoardSearchRefusal::Model(_))
            ),
            "{err:?}"
        );
        assert!(
            !db.board_search()
                .await
                .expect("read")
                .expect("row")
                .embeddings
        );

        let off = server
            .run_board_search_settings_set(BoardSearchSettingsSetParams {
                embeddings: false,
                embedding_model: None,
                similarity_threshold: None,
                keyword_weight: 0.5,
                vector_weight: 1.0,
                search_deadline_ms: Some(250),
                embed_comments: Some(false),
            })
            .await
            .expect("off needs no model");
        assert_eq!(off.settings.keyword_weight, 0.5);
        for (embeddings, model, weight, field) in [
            (false, None, 0.0, "keyword_weight"),
            (true, None, 1.0, "embedding_model"),
            (true, Some("embed_board"), 1.0, "similarity_threshold"),
        ] {
            let err = server
                .run_board_search_settings_set(BoardSearchSettingsSetParams {
                    embeddings,
                    embedding_model: model.map(str::to_owned),
                    similarity_threshold: None,
                    keyword_weight: weight,
                    vector_weight: weight,
                    search_deadline_ms: Some(250),
                    embed_comments: Some(false),
                })
                .await
                .expect_err("refused");
            let wire = rmcp::ErrorData::from(err);
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            let data = wire.data.expect("data");
            assert_eq!(data["hylla_error"], "invalid-board-search");
            assert_eq!(data["field"], field);
        }
        let read = server.run_board_search_settings_get().await.expect("get");
        assert_eq!(read.settings.map(|s| s.keyword_weight), Some(0.5));
    }
}
