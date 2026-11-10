//! `hylla_board_search` — one orch-only call over the board: columns, states,
//! a group of either, or all, matched by keyword, vector or both — plus the
//! orch-only `hylla_settings_board_search_get` / `hylla_settings_board_search_set`
//! that declare whether board embeddings are on and which model makes them.
//!
//! Board embeddings ship off. While they are off, or no model declarations
//! are wired on this serve, the tool's advertised `mode` is `keyword` alone and
//! a vector or mixed call is refused naming the setting.

use hylla_settings::{BOARD_SEARCH_KEY, BoardSearchSettings};
use hylla_work::{
    BoardSearchAnswer, BoardSearchRefusal, BoardSearchRequest, CardHit, CardKind, CardState,
    MatchField, MatchVia, SearchMode, WorkError,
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
    /// The `next_cursor` of the page before, with the same query and filters.
    /// A listing's goes on working while the board changes; a query's is
    /// refused once the board changes, since its ranking cannot be read again.
    pub cursor: Option<String>,
    /// The fields each card returns, exactly these. Omitted: `card_id`,
    /// `title`, `column`, `updated_seq`, and `score` with a query. `reasons`
    /// come only when named. A name not listed here is refused.
    #[schemars(with = "Option<Vec<BoardSearchField>>")]
    pub fields: Option<Vec<String>>,
    /// `listing.token` from an answer with no query: reads that same listing,
    /// by card id, at the write it pins, however the board changed since.
    /// Several agents can split one listing with `offset` and `limit`. A change
    /// to the person's private columns refuses it.
    pub listing: Option<String>,
    /// Where in `listing` a range starts, counted from 0; `listing.positions`
    /// says how many there are.
    pub offset: Option<usize>,
    /// `true`: return `counts` per column and per state after the filters and
    /// any query, and no cards. A card is in every state that holds for it, so
    /// state counts overlap. Takes no `limit`, `offset`, `cursor` or `fields`.
    pub count_only: Option<bool>,
}

/// A field one card of a search can return.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BoardSearchField {
    /// Card key.
    CardId,
    /// Card node id.
    NodeId,
    /// `board` or `run_step`.
    Kind,
    /// A board card's title.
    Title,
    /// Its column.
    Column,
    /// Every state it is in.
    States,
    /// Rank score; null without a query.
    Score,
    /// Why it matched, best first.
    Reasons,
    /// The latest write to the card or its thread.
    UpdatedSeq,
}

/// Why a search's `fields` were refused.
#[derive(Debug, thiserror::Error)]
pub enum BoardSearchFieldsError {
    /// A name that is not a field.
    #[error("`{field}` is not a board search field")]
    Unknown {
        /// The name given.
        field: String,
    },
    /// `fields` shape rows, and a count returns none.
    #[error("count_only returns no cards, so it takes no fields")]
    WithCountOnly,
    /// A row of no fields says nothing about a card.
    #[error("fields names no field; leave it out for the default row")]
    Empty,
}

/// The fields a search returns: those named, each checked, or the compact row
/// a listing needs.
///
/// # Errors
/// [`BoardSearchFieldsError`] naming what is wrong.
pub fn board_search_fields(
    named: Option<&[String]>,
    has_query: bool,
    count_only: bool,
) -> Result<Vec<BoardSearchField>, BoardSearchFieldsError> {
    let Some(named) = named else {
        let mut row = vec![
            BoardSearchField::CardId,
            BoardSearchField::Title,
            BoardSearchField::Column,
            BoardSearchField::UpdatedSeq,
        ];
        if has_query {
            row.push(BoardSearchField::Score);
        }
        return Ok(row);
    };
    if count_only {
        return Err(BoardSearchFieldsError::WithCountOnly);
    }
    if named.is_empty() {
        return Err(BoardSearchFieldsError::Empty);
    }
    named
        .iter()
        .map(|field| {
            serde_json::from_value(serde_json::Value::String(field.clone())).map_err(|_| {
                BoardSearchFieldsError::Unknown {
                    field: field.clone(),
                }
            })
        })
        .collect()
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

/// One card a search returned: the fields asked for. A key is absent when its
/// field was not asked for, and null when it was and the card has no value.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardSearchCardDto {
    /// Card key, as `card_id` in `hylla_board_get`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_id: Option<String>,
    /// Card node id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// `board` or `run_step`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// A board card's title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<Option<String>>,
    /// Its column.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<Option<String>>,
    /// Every state it is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub states: Option<Vec<CardStateWire>>,
    /// Rank score: bm25, similarity, or fused; null without a query.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<Option<f64>>,
    /// Why it matched, best first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasons: Option<Vec<MatchReasonDto>>,
    /// The latest write to the card or its thread, comparable with `at_seq`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_seq: Option<i64>,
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
    /// Visible, filter-kept items without a current meaning-search vector, even on empty pages.
    /// `None` means readiness is unavailable because the declaration cannot be read.
    pub not_yet_embedded: Option<usize>,
    /// Meaning-search pending or failed status, without hidden identities.
    pub embedding_status: Option<String>,
    /// Vector hits on nodes written after this read, left out.
    pub newer_than_view: usize,
    /// Node ids of text that changed while this search embedded it: ranked
    /// by the text this search read, with no vector saved, so the next search
    /// embeds the new text.
    pub changed_while_embedding: Vec<String>,
    /// Cards whose nearest piece is under the model's declared similarity
    /// threshold, so meaning did not return them.
    pub below_threshold: usize,
    /// Cards a listing held at its pin that are in a private column now: on
    /// this page, or in the whole listing for `count_only`. Each keeps its
    /// position, so no other card moves.
    pub withheld: usize,
    /// Cards this listing holds, and you see, with a settings decision the
    /// board does not hold yet. A paged listing shows them as the board holds
    /// them. A card outside the filters or gone private is not counted here.
    pub decisions_ahead: usize,
}

/// A listing others can read by range while the board changes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardListingDto {
    /// Pass as `listing`.
    pub token: String,
    /// The positions a range can read, withheld cards included.
    pub positions: usize,
}

/// Totals after the filters and any query, before paging.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardSearchCountsDto {
    /// Cards per column; a card on no column is under the empty name.
    pub columns: std::collections::BTreeMap<String, usize>,
    /// Cards per state. A card is in every state that holds for it, so these
    /// overlap and need not add up to `matched`.
    pub states: std::collections::BTreeMap<String, usize>,
}

/// `hylla_board_search` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardSearchOutput {
    /// The `work.db` write the board was read at.
    pub at_seq: i64,
    /// This page's cards, best first.
    pub cards: Vec<BoardSearchCardDto>,
    /// Every card that matched, across all pages, leaving out any `withheld`.
    pub matched: usize,
    /// The listing an answer with no query belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listing: Option<BoardListingDto>,
    /// Totals, for `count_only`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<BoardSearchCountsDto>,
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
}

impl BoardSearchSettingsDto {
    fn into_settings(self) -> BoardSearchSettings {
        BoardSearchSettings {
            embeddings: self.embeddings,
            embedding_model: self.embedding_model,
            similarity_threshold: self.similarity_threshold,
            keyword_weight: self.keyword_weight,
            vector_weight: self.vector_weight,
            search_deadline_ms: self.search_deadline_ms,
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
    /// A row of board data failed. The reply says nothing of which, because the row can
    /// be a private card's, and a whole listing fails on any card's row.
    #[error("`{TOOL}` cannot complete: {BOARD_DATA_FAILED}")]
    BoardDataFailed,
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
    /// The fields asked for were refused.
    #[error("`{TOOL}`: {0}")]
    Fields(#[from] BoardSearchFieldsError),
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
            Self::BoardDataFailed | Self::ReadCannotComplete => "read-cannot-complete",
            Self::LostRace => "work-graph-failed",
            Self::Fields(
                BoardSearchFieldsError::Unknown { .. } | BoardSearchFieldsError::Empty,
            ) => "field-invalid",
            Self::Fields(BoardSearchFieldsError::WithCountOnly) => "listing-request-invalid",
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
                WorkError::BoardListingRequest { .. } => "listing-request-invalid",
                WorkError::ListingPrivacyChanged => "listing-privacy-changed",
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
            | Self::BoardDataFailed
            | Self::LostRace
            | Self::ReadCannotComplete => true,
            Self::Search(refusal) => !refusal.is_caller_error(),
            Self::OrchOnly { .. } | Self::Fields(_) => false,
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

/// A row failure holds the row's id or text, and an agent may not read that card. The
/// log keeps it, for the person to find the row; their own screens keep it too.
fn sealing_a_row_failure(error: BoardSearchToolError) -> BoardSearchToolError {
    match &error {
        BoardSearchToolError::Search(BoardSearchRefusal::Work(source))
            if source.is_row_failure() =>
        {
            tracing::error!(tool = TOOL, error = %source, "{BOARD_DATA_FAILED}");
            BoardSearchToolError::BoardDataFailed
        }
        _ => error,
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
    }
}

fn state_name(state: CardState) -> &'static str {
    match state {
        CardState::Active => "active",
        CardState::Archived => "archived",
        CardState::Waiting => "waiting",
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

/// One card as `fields` asks for it.
fn card_row(card: CardHit, fields: &[BoardSearchField]) -> BoardSearchCardDto {
    let asked = |field| fields.contains(&field);
    BoardSearchCardDto {
        card_id: asked(BoardSearchField::CardId).then_some(card.key),
        node_id: asked(BoardSearchField::NodeId).then(|| card.id.to_string()),
        kind: asked(BoardSearchField::Kind).then(|| {
            match card.kind {
                CardKind::Board => "board",
                CardKind::RunStep => "run_step",
            }
            .to_owned()
        }),
        title: asked(BoardSearchField::Title).then_some(card.title),
        column: asked(BoardSearchField::Column).then_some(card.column),
        states: asked(BoardSearchField::States)
            .then(|| card.states.into_iter().map(CardStateWire::of).collect()),
        score: asked(BoardSearchField::Score).then_some(card.score),
        reasons: asked(BoardSearchField::Reasons).then(|| {
            card.reasons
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
                .collect()
        }),
        updated_seq: asked(BoardSearchField::UpdatedSeq).then_some(card.updated_seq),
    }
}

/// A board search's answer as agents read it, on every agent surface.
#[must_use]
pub fn board_search_output(
    page: BoardSearchAnswer,
    fields: &[BoardSearchField],
) -> BoardSearchOutput {
    BoardSearchOutput {
        at_seq: page.at_seq,
        cards: page
            .cards
            .into_iter()
            .map(|card| card_row(card, fields))
            .collect(),
        listing: page.listing.map(|listing| BoardListingDto {
            token: listing.token,
            positions: listing.positions,
        }),
        counts: page.counts.map(|counts| BoardSearchCountsDto {
            columns: counts.columns,
            states: counts
                .states
                .into_iter()
                .map(|(state, n)| (state_name(state).to_owned(), n))
                .collect(),
        }),
        matched: page.matched,
        truncated: page.truncated,
        next_cursor: page.next_cursor,
        filtered: BoardSearchReportDto {
            on_board: page.filtered.on_board,
            not_in_columns: page.filtered.not_in_columns,
            not_in_states: page.filtered.not_in_states,
            not_matched: page.filtered.not_matched,
            embedded_now: page.filtered.embedded_now,
            not_yet_embedded: page.filtered.not_yet_embedded,
            embedding_status: page.filtered.embedding_status,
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
            withheld: page.filtered.withheld,
            decisions_ahead: page.filtered.decisions_ahead,
        },
        modes: page.modes.into_iter().map(BoardSearchMode::of).collect(),
    }
}

#[tool_router(router = board_search_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// One search over the board (orch-only).
    #[tool(
        name = "hylla_board_search",
        description = "Orch-only: searches the board in one call. Filters keep cards in any of the given columns and any of the given states (active, archived, waiting); omit both for every card. A query matches by keyword (any word in a card's title, text, comments, questions, answers, outcomes or file names, ranked by relevance; the last word, with nothing after it, also matches words it begins), vector (nearest meaning, only cards at or above the model's declared similarity threshold) or mixed (both, fused by the declared keyword and vector weights). Each card returns card_id, title, column and updated_seq, and score with a query, unless fields names others; reasons says why it matched, only when named. Every match is returned unless limit pages them, and a whole board is pages: pass limit and read on with next_cursor, or with listing and offset. A page's size follows its titles: 200 default rows with 90-character titles are about 38,000 characters, longer titles need a smaller limit, and 500 default rows are about 95,000, which a client may refuse. filtered counts what was left out, except a keyword hit only on a row's stored metadata (such as its author, recipients or ids), which is neither returned nor counted. count_only returns counts per column and per state and no cards; state counts overlap. An answer with no query carries listing, unless it shows a settings decision not yet written (limit starts one then): pass its token with offset and limit to read the same cards by id at the same write, however the board changes, so several agents can split one listing; a cursor from a query is refused once the board changes."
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
        description = "Orch-only: reads whether board embeddings are on, which model makes them, its similarity threshold, and mixed search's keyword and vector weights."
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
        description = "Orch-only: turns board embeddings on or off. On needs embedding_model naming a declared models.<id> embedding row and similarity_threshold, the least cosine similarity a card must reach for that model. The model is checked when asked; the board's vector index is made when the person approves, before the setting is applied, and a model gone by then applies nothing. Off by default."
    )]
    async fn hylla_settings_board_search_set_tool(
        &self,
        Parameters(params): Parameters<BoardSearchSettingsDto>,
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
        let count_only = params.count_only.unwrap_or(false);
        let fields =
            board_search_fields(params.fields.as_deref(), params.query.is_some(), count_only)?;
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
            listing: params.listing,
            offset: params.offset,
            count_only,
        };
        // The person's own columns are not an agent's to search: their cards
        // are neither returned nor counted (DL-574 item 3).
        let withheld = match self.settings_db().ok() {
            Some(db) => hylla_work::board_columns(db)
                .await
                .map_err(BoardSearchRefusal::from)?
                .private(),
            None => std::collections::BTreeSet::new(),
        };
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
        .map_err(sealing_raw_refusal)
        .map_err(sealing_a_row_failure)?;
        for card in &page.cards {
            hylla_work::check_stored_card_key(&card.id, &card.key)
                .map_err(BoardSearchRefusal::from)
                .map_err(BoardSearchToolError::from)
                .map_err(sealing_a_row_failure)?;
        }
        Ok(board_search_output(page, &fields))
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
        params: BoardSearchSettingsDto,
    ) -> Result<BoardSearchSettingsSetOutput, BoardSearchToolError> {
        self.work_graph()
            .ok_or(BoardSearchToolError::WorkNotConfigured)?;
        let db = self.settings_db()?;
        let stored = hylla_work::declare_board_search_unready(
            db,
            self.board_cascade(),
            params.into_settings(),
        )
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
#[path = "board_listing_cost_tests.rs"]
mod listing_cost_tests;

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
        cascade.push(
            Layer::defaults(hylla_config::EMBED_FLOW_DEFAULTS_TOML).expect("flow definition"),
        );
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
            assert!(serde_json::from_value::<BoardSearchSettingsDto>(invalid).is_err());
            assert_eq!(
                db.setting_get(BOARD_SEARCH_KEY).await.expect("raw row"),
                before
            );
        }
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
        let keys: Vec<&str> = out
            .cards
            .iter()
            .filter_map(|c| c.card_id.as_deref())
            .collect();
        assert_eq!(keys, vec!["b"]);
        assert_eq!(out.filtered.not_in_columns, 1);
        assert!(out.cards[0].reasons.is_none(), "reasons only when named");
        assert_eq!(out.modes, vec![BoardSearchMode::Keyword]);

        let reasoned = server
            .run_board_search(BoardSearchParams {
                query: Some("heron".to_owned()),
                columns: Some(vec!["done".to_owned()]),
                fields: Some(vec!["reasons".to_owned()]),
                ..BoardSearchParams::default()
            })
            .await
            .expect("search");
        let reasons = reasoned.cards[0].reasons.as_ref().expect("named");
        assert_eq!(reasons[0].via, "keyword");
        assert_eq!(reasons[0].field, "body");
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

    /// A client checks an answer against the advertised output schema, so no
    /// row key is required, or a compact row would be refused.
    #[test]
    fn the_output_schema_lets_a_row_leave_out_what_was_not_asked() {
        let tools = HyllaServer::combined_tool_router().list_all();
        let tool = tools
            .iter()
            .find(|t| t.name.as_ref() == TOOL)
            .expect("served");
        let schema = serde_json::to_value(tool.output_schema.as_deref().expect("output schema"))
            .expect("schema");
        let row = &schema["$defs"]["BoardSearchCardDto"];
        assert!(row["properties"]["card_id"].is_object(), "{schema}");
        assert!(
            row.get("required")
                .is_none_or(|required| required.as_array().is_some_and(Vec::is_empty)),
            "{schema}"
        );
        for optional in ["listing", "counts"] {
            assert!(
                !schema["required"]
                    .as_array()
                    .expect("required")
                    .iter()
                    .any(|name| name == optional),
                "{optional}: {schema}"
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
        hylla_config::push_shipped_defaults(&mut declared).expect("defaults");
        declared.push(
            Layer::defaults("[board.write_embeddings]\nretry_interval_ms = 60000\n")
                .expect("explicit-drain fixture"),
        );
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
            .run_board_search_settings_set(BoardSearchSettingsDto {
                embeddings: true,
                embedding_model: Some("embed_board".to_owned()),
                similarity_threshold: Some(0.3),
                keyword_weight: 1.0,
                vector_weight: 1.0,
                search_deadline_ms: Some(250),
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
        db.setting_set(
            "models.embed_board",
            &serde_json::json!({
                "model": "loopback/fixture-embed", "embedding_dim": 8,
                "max_input_tokens": 8192, "tokenizer": "cl100k_base"
            }),
        )
        .await
        .expect("persist model declaration");
        db.setting_set(
            "providers.loopback",
            &serde_json::json!({
                "base_url": format!("{base}/v1"), "auth_mode": "none",
                "timeout_ms": 5000, "connect_timeout_ms": 2000
            }),
        )
        .await
        .expect("persist provider declaration");
        let work = server
            .work_graph()
            .expect("a work graph")
            .clone()
            .with_board_write_embeddings(db.clone(), declared.clone())
            .expect("durable embedding worker");
        assert!(
            hylla_work::ready_declared_board_search(&work, &db, Some(&declared))
                .await
                .expect("the deciding host makes the index"),
            "made now"
        );
        let server = server.with_work(work.clone());
        let pending = server
            .run_board_search(heron())
            .await
            .expect("pending vector search");
        assert!(
            pending.cards.is_empty(),
            "search cannot invent unpublished vectors"
        );
        assert_eq!(pending.filtered.embedded_now, 0);
        assert_eq!(pending.filtered.not_yet_embedded, Some(2));
        assert!(
            pending.filtered.embedding_status.is_some(),
            "pending work stays visible"
        );
        work.prepare_board_embeddings()
            .await
            .expect("durable publication");
        let vector = server.run_board_search(heron()).await.expect("vector");
        assert_eq!(
            vector.filtered.embedded_now, 0,
            "search never embeds saved items"
        );
        assert_eq!(
            vector.filtered.not_yet_embedded,
            Some(0),
            "durable worker covered both cards"
        );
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
            mixed.cards[0].card_id.as_deref(),
            Some("a"),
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
            .run_board_search_settings_set(BoardSearchSettingsDto {
                embeddings: true,
                embedding_model: Some("embed_board".to_owned()),
                similarity_threshold: Some(0.3),
                keyword_weight: 1.0,
                vector_weight: 1.0,
                search_deadline_ms: Some(250),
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
            .run_board_search_settings_set(BoardSearchSettingsDto {
                embeddings: false,
                embedding_model: None,
                similarity_threshold: None,
                keyword_weight: 0.5,
                vector_weight: 1.0,
                search_deadline_ms: Some(250),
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
                .run_board_search_settings_set(BoardSearchSettingsDto {
                    embeddings,
                    embedding_model: model.map(str::to_owned),
                    similarity_threshold: None,
                    keyword_weight: weight,
                    vector_weight: weight,
                    search_deadline_ms: Some(250),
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
