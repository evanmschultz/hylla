//! `hylla_board_search` — one orch-only call over the board: columns, states,
//! a group of either, or all, matched by keyword, vector or both — plus the
//! orch-only `hylla_settings_board_search_get` / `hylla_settings_board_search_set`
//! that declare whether board embeddings are on and which model makes them.
//!
//! Board embeddings ship off. While they are off, or no model declarations
//! are wired on this serve, the tool's advertised `mode` is `keyword` alone and
//! a vector or mixed call is refused naming the setting.

use std::collections::BTreeSet;
use std::num::NonZeroUsize;

use hylla_settings::{BOARD_SEARCH_KEY, BoardSearchSettings};
use hylla_work::{
    BoardEmbedder, BoardEmbedderError, BoardQuery, BoardSearch, BoardSearchPage, BoardVectors,
    CardKind, CardState, MatchField, MatchVia, SearchMode, WorkError,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;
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
    /// Both rankings, fused by reciprocal rank.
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
    /// both by reciprocal rank. Omitted: `keyword`. Vector and mixed need board
    /// embeddings on.
    pub mode: Option<BoardSearchMode>,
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

/// What the search left out, and why.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardSearchReportDto {
    /// Cards on the board, archived ones included.
    pub on_board: usize,
    /// Left out by `columns`.
    pub not_in_columns: usize,
    /// Left out by `states`.
    pub not_in_states: usize,
    /// Kept by the filters and matched by no part of the query.
    pub not_matched: usize,
    /// Keyword index hits whose words were only in stored metadata (author,
    /// ids), never returned.
    pub metadata_only_hits: usize,
    /// Pieces of text this search embedded before ranking.
    pub embedded_now: usize,
    /// Node ids of text the embedding model's input cap refuses; vector
    /// search cannot reach them.
    pub not_embedded: Vec<String>,
    /// Vector hits on nodes written after this read, left out.
    pub newer_than_view: usize,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardSearchSettingsDto {
    /// Whether board text is embedded, offering vector and mixed search. Off
    /// by default: turning it on sends card text to the named model.
    pub embeddings: bool,
    /// The `models.<id>` row (see `hylla_settings_model_set`) whose model
    /// embeds the board. Required while `embeddings` is true.
    pub embedding_model: Option<String>,
    /// Mixed search's reciprocal-rank-fusion constant (> 0): a card at rank
    /// `r` in one list scores `1 / (rrf_k + r)` from it.
    pub rrf_k: u32,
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
    /// Vector or mixed asked while board embeddings are off or undeclared.
    #[error(
        "`{mode}` board search needs board embeddings, which are off; turn them on with hylla_settings_board_search_set (setting `{BOARD_SEARCH_KEY}`), or search by keyword"
    )]
    EmbeddingsOff { mode: &'static str },
    /// Embeddings are on, but this serve holds no model declarations.
    #[error(
        "board embeddings are on, but this serve was started without its model declarations; restart it"
    )]
    ModelsNotWired,
    /// The named model does not resolve.
    #[error("board embedding model refused: {0}")]
    Model(#[from] BoardEmbedderError),
    /// A limit of zero.
    #[error("`{TOOL}` refused: limit must be greater than zero")]
    ZeroLimit,
    /// The work graph refused or failed.
    #[error("`{TOOL}`: {0}")]
    Work(#[from] WorkError),
    /// settings.db refused or failed.
    #[error(transparent)]
    Settings(#[from] SettingsModelToolError),
}

impl BoardSearchToolError {
    fn code(&self) -> &'static str {
        match self {
            Self::WorkNotConfigured => "work-not-configured",
            Self::OrchOnly { .. } => "settings-admin-forbidden",
            Self::EmbeddingsOff { .. } => "board-embeddings-off",
            Self::ModelsNotWired => "board-models-not-wired",
            Self::Model(_) => "board-embedding-model-invalid",
            Self::ZeroLimit => "limit-invalid",
            Self::Work(e) => match e {
                WorkError::EmptyQuery => "query-empty",
                WorkError::BadSearchCursor { .. } => "cursor-invalid",
                WorkError::SearchCursorStale { .. } => "cursor-stale",
                WorkError::QueryTooLong { .. } => "query-too-long",
                WorkError::Embedding { .. } => "board-embedding-failed",
                WorkError::VectorWidthMismatch { .. } => "board-vector-width-mismatch",
                _ => "work-graph-failed",
            },
            Self::Settings(SettingsModelToolError::Settings(
                hylla_settings::SettingsError::InvalidBoardSearch { .. },
            )) => "invalid-board-search",
            Self::Settings(_) => "settings-failed",
        }
    }

    /// The field a refused declaration names, so a caller need not parse prose.
    fn field(&self) -> Option<&'static str> {
        match self {
            Self::Settings(SettingsModelToolError::Settings(
                hylla_settings::SettingsError::InvalidBoardSearch { field, .. },
            )) => Some(field),
            _ => None,
        }
    }

    fn is_internal(&self) -> bool {
        match self {
            Self::WorkNotConfigured | Self::ModelsNotWired => true,
            Self::Work(e) => !matches!(
                e,
                WorkError::EmptyQuery
                    | WorkError::BadSearchCursor { .. }
                    | WorkError::SearchCursorStale { .. }
                    | WorkError::QueryTooLong { .. }
            ),
            Self::Settings(SettingsModelToolError::Settings(inner)) => {
                !inner.is_declaration_refusal()
            }
            Self::Settings(_) => true,
            Self::OrchOnly { .. }
            | Self::EmbeddingsOff { .. }
            | Self::Model(_)
            | Self::ZeroLimit => false,
        }
    }
}

impl From<BoardSearchToolError> for rmcp::ErrorData {
    fn from(err: BoardSearchToolError) -> Self {
        let mut data = serde_json::json!({ "hylla_error": err.code() });
        if matches!(err, BoardSearchToolError::EmbeddingsOff { .. }) {
            data["setting"] = serde_json::Value::String(BOARD_SEARCH_KEY.to_owned());
        }
        if let Some(field) = err.field() {
            data["field"] = serde_json::Value::String(field.to_owned());
        }
        if err.is_internal() {
            rmcp::ErrorData::internal_error(err.to_string(), Some(data))
        } else {
            rmcp::ErrorData::invalid_params(err.to_string(), Some(data))
        }
    }
}

fn settings_dto(s: &BoardSearchSettings) -> BoardSearchSettingsDto {
    BoardSearchSettingsDto {
        embeddings: s.embeddings,
        embedding_model: s.embedding_model.clone(),
        rrf_k: s.rrf_k.get(),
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

fn output(page: BoardSearchPage, modes: Vec<BoardSearchMode>) -> BoardSearchOutput {
    BoardSearchOutput {
        at_seq: page.at.value() / hylla_model::Snapshot::SCALE,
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
            on_board: page.report.on_board,
            not_in_columns: page.report.not_in_columns,
            not_in_states: page.report.not_in_states,
            not_matched: page.report.not_matched,
            metadata_only_hits: page.report.metadata_only_hits,
            embedded_now: page.report.embedded_now,
            not_embedded: page
                .report
                .not_embedded
                .iter()
                .map(ToString::to_string)
                .collect(),
            newer_than_view: page.report.newer_than_view,
        },
        modes,
    }
}

#[tool_router(router = board_search_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// One search over the board (orch-only).
    #[tool(
        name = "hylla_board_search",
        description = "Orch-only: searches the board in one call. Filters keep cards in any of the given columns and any of the given states (active, archived, waiting); omit both for every card. A query matches by keyword (any word in a card's title, text, comments, questions, answers, outcomes or file names, ranked by relevance), vector (nearest meaning) or mixed (both, fused by reciprocal rank). Each card says why it matched. Every match is returned unless limit pages them; filtered counts what was left out."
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
        description = "Orch-only: reads whether board embeddings are on, which model makes them, and mixed search's fusion constant."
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
        description = "Orch-only: turns board embeddings on or off. On needs embedding_model naming a declared models.<id> embedding row; the model is checked, and the board's vector index made, before anything is written. Off by default."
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

    /// The board search setting, `None` when undeclared or no settings.db is
    /// wired: either way only keyword search is offered.
    async fn board_search_setting(
        &self,
    ) -> Result<Option<BoardSearchSettings>, BoardSearchToolError> {
        let Ok(db) = self.settings_db() else {
            return Ok(None);
        };
        Ok(db
            .board_search()
            .await
            .map_err(SettingsModelToolError::from)?)
    }

    /// The modes `setting` lets this serve offer.
    fn offered_modes(&self, setting: Option<&BoardSearchSettings>) -> Vec<BoardSearchMode> {
        let vectors = setting
            .and_then(BoardSearchSettings::embedding_algo)
            .is_some()
            && self.board_cascade().is_some();
        if vectors {
            ALL_MODES.to_vec()
        } else {
            vec![BoardSearchMode::Keyword]
        }
    }

    /// The vector side the setting names, opened on this serve's work.db.
    async fn board_vectors(&self, algo: &str) -> Result<BoardVectors, BoardSearchToolError> {
        let work = self
            .work_graph()
            .ok_or(BoardSearchToolError::WorkNotConfigured)?;
        let cascade = self
            .board_cascade()
            .ok_or(BoardSearchToolError::ModelsNotWired)?;
        let embedder = BoardEmbedder::resolve(cascade, algo)?;
        Ok(BoardVectors::open(work, cascade, embedder).await?)
    }

    pub(crate) async fn run_board_search(
        &self,
        params: BoardSearchParams,
    ) -> Result<BoardSearchOutput, BoardSearchToolError> {
        let work = self
            .work_graph()
            .ok_or(BoardSearchToolError::WorkNotConfigured)?;
        self.refuse_pinned_board_search()?;
        let setting = self.board_search_setting().await?;
        let modes = self.offered_modes(setting.as_ref());
        let limit = match params.limit {
            Some(0) => return Err(BoardSearchToolError::ZeroLimit),
            Some(n) => NonZeroUsize::new(n as usize),
            None => None,
        };
        let mode = params.mode.unwrap_or(BoardSearchMode::Keyword).mode();
        let algo = setting
            .as_ref()
            .and_then(BoardSearchSettings::embedding_algo);
        let off = || BoardSearchToolError::EmbeddingsOff {
            mode: mode.as_str(),
        };
        let query: Option<BoardQuery> = match params.query {
            Some(_) if mode.needs_vectors() && algo.is_none() => return Err(off()),
            Some(text) => Some(
                mode.query(text, setting.as_ref().map(|s| s.rrf_k))
                    .ok_or_else(off)?,
            ),
            None => None,
        };
        let vectors = match (&query, algo) {
            (Some(q), Some(algo)) if q.needs_vectors() => Some(self.board_vectors(algo).await?),
            _ => None,
        };
        let request = BoardSearch {
            columns: params
                .columns
                .map(|c| c.into_iter().collect::<BTreeSet<String>>()),
            states: params.states.map(|s| {
                s.into_iter()
                    .map(CardStateWire::into_state)
                    .collect::<BTreeSet<CardState>>()
            }),
            query,
            limit,
            after: params.cursor,
        };
        let page = work.search_board(&request, vectors.as_ref()).await?;
        Ok(output(page, modes))
    }

    async fn run_board_search_settings_get(
        &self,
    ) -> Result<BoardSearchSettingsGetOutput, BoardSearchToolError> {
        let db = self.settings_db()?;
        let settings = db
            .board_search()
            .await
            .map_err(SettingsModelToolError::from)?
            .as_ref()
            .map(settings_dto);
        Ok(BoardSearchSettingsGetOutput {
            found: settings.is_some(),
            settings,
        })
    }

    /// Checks the named model and makes the board's vector index before the
    /// row is written, so a setting that is on is one a search can use.
    async fn run_board_search_settings_set(
        &self,
        params: BoardSearchSettingsDto,
    ) -> Result<BoardSearchSettingsSetOutput, BoardSearchToolError> {
        let db = self.settings_db()?;
        let declared =
            BoardSearchSettings::declare(params.embeddings, params.embedding_model, params.rrf_k)
                .map_err(SettingsModelToolError::from)?;
        if let Some(algo) = declared.embedding_algo() {
            self.board_vectors(algo).await?;
        }
        db.board_search_set(&declared)
            .await
            .map_err(SettingsModelToolError::from)?;
        let stored = db
            .board_search()
            .await
            .map_err(SettingsModelToolError::from)?
            .ok_or_else(|| {
                SettingsModelToolError::from(hylla_settings::SettingsError::CorruptRow(format!(
                    "settings `{BOARD_SEARCH_KEY}` absent after a successful write"
                )))
            })?;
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
        // A setting that cannot be read offers what needs none.
        let setting = self.board_search_setting().await.ok().flatten();
        let modes = self.offered_modes(setting.as_ref());
        narrow_modes(tool, &modes);
    }
}

/// Rewrites `tool`'s `mode` choices to `modes` and says so in its description.
fn narrow_modes(tool: &mut rmcp::model::Tool, modes: &[BoardSearchMode]) {
    let keep = |name: &str| modes.iter().any(|m| m.as_str() == name);
    let mut schema = (*tool.input_schema).clone();
    for defs in ["$defs", "definitions"] {
        let Some(def) = schema
            .get_mut(defs)
            .and_then(|d| d.get_mut("BoardSearchMode"))
            .and_then(serde_json::Value::as_object_mut)
        else {
            continue;
        };
        if let Some(names) = def
            .get_mut("enum")
            .and_then(serde_json::Value::as_array_mut)
        {
            names.retain(|n| n.as_str().is_some_and(keep));
        }
        if let Some(arms) = def
            .get_mut("oneOf")
            .and_then(serde_json::Value::as_array_mut)
        {
            arms.retain(|arm| {
                arm.get("const")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(keep)
            });
        }
    }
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
            for mode in [BoardSearchMode::Vector, BoardSearchMode::Mixed] {
                let err = server
                    .run_board_search(BoardSearchParams {
                        query: Some("heron".to_owned()),
                        mode: Some(mode),
                        ..BoardSearchParams::default()
                    })
                    .await
                    .expect_err("refused");
                assert!(
                    matches!(err, BoardSearchToolError::EmbeddingsOff { .. }),
                    "{err:?}"
                );
                let wire = rmcp::ErrorData::from(err);
                let data = wire.data.expect("data");
                assert_eq!(data["hylla_error"], "board-embeddings-off");
                assert_eq!(data["setting"], BOARD_SEARCH_KEY);
            }
            let mut tools = HyllaServer::combined_tool_router().list_all();
            server.advertise_board_search_modes(&mut tools).await;
            let tool = tools
                .iter()
                .find(|t| t.name.as_ref() == TOOL)
                .expect("served");
            let schema = serde_json::to_value(&*tool.input_schema).expect("schema");
            assert_eq!(
                schema_modes(&schema["$defs"]["BoardSearchMode"]),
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
            schema_modes(&schema["$defs"]["BoardSearchMode"]),
            vec!["keyword", "vector", "mixed"],
            "{schema}"
        );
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
            .with_board_cascade(declared);
        let on = server
            .run_board_search_settings_set(BoardSearchSettingsDto {
                embeddings: true,
                embedding_model: Some("embed_board".to_owned()),
                rrf_k: 60,
            })
            .await
            .expect("on");
        assert!(on.settings.embeddings);

        let mut tools = HyllaServer::combined_tool_router().list_all();
        server.advertise_board_search_modes(&mut tools).await;
        let tool = tools
            .iter()
            .find(|t| t.name.as_ref() == TOOL)
            .expect("served");
        let schema = serde_json::to_value(&*tool.input_schema).expect("schema");
        assert_eq!(
            schema_modes(&schema["$defs"]["BoardSearchMode"]),
            vec!["keyword", "vector", "mixed"]
        );

        let vector = server
            .run_board_search(BoardSearchParams {
                query: Some("heron".to_owned()),
                mode: Some(BoardSearchMode::Vector),
                ..BoardSearchParams::default()
            })
            .await
            .expect("vector");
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
                rrf_k: 60,
            })
            .await
            .expect_err("no models.embed_board declared");
        assert!(matches!(err, BoardSearchToolError::Model(_)), "{err:?}");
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
                rrf_k: 30,
            })
            .await
            .expect("off needs no model");
        assert_eq!(off.settings.rrf_k, 30);
        for (embeddings, rrf_k, field) in [(false, 0, "rrf_k"), (true, 60, "embedding_model")] {
            let err = server
                .run_board_search_settings_set(BoardSearchSettingsDto {
                    embeddings,
                    embedding_model: None,
                    rrf_k,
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
        assert_eq!(read.settings.map(|s| s.rrf_k), Some(30));
    }
}
