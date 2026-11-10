//! The one board search every surface calls: the MCP tool, the devserver
//! route, and the desktop and phone app through the Tauri command. Each reads
//! the declared `board.search` setting and asks this module; none decides a
//! mode on its own.
//!
//! Board embeddings ship off. While they are off, or this host holds no model
//! declarations, only keyword search is offered, and a vector or mixed request
//! is refused naming the setting.

use std::collections::BTreeSet;
use std::num::{NonZeroU32, NonZeroUsize};

use hylla_config::{Cascade, ConfigError, resolve_weights_config};
use hylla_settings::{BOARD_SEARCH_KEY, BoardSearchSettings, SettingsDb, SettingsError};
use serde::{Deserialize, Serialize};

use hylla_ingest::ContentRuntimeError;

use crate::embed::{BoardEmbedder, BoardVectors};
use crate::search::{
    BoardListing, BoardQuery, BoardSearch, BoardSearchCounts, BoardSearchReport, CardHit,
    CardState, MixedWeights, SearchMode,
};
use crate::{WorkError, WorkGraph};

/// One board search as a caller asks it. Every part is optional; together
/// they keep only cards that pass all of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSearchRequest {
    /// Words to search for; absent keeps every card the filters keep, in id
    /// order.
    #[serde(default)]
    pub query: Option<String>,
    /// `keyword` (absent), `vector` or `mixed`.
    #[serde(default)]
    pub mode: Option<SearchMode>,
    /// A keyword match needs every word somewhere on the card or its thread;
    /// absent or false, any one word matches.
    #[serde(default)]
    pub every_word: bool,
    /// Keep cards in any of these columns; absent keeps every column.
    #[serde(default)]
    pub columns: Option<Vec<String>>,
    /// Keep cards in any of these states; absent keeps every state.
    #[serde(default)]
    pub states: Option<Vec<CardState>>,
    /// The most cards one page returns; absent returns every match.
    #[serde(default)]
    pub limit: Option<u32>,
    /// The `next_cursor` of the page before.
    #[serde(default)]
    pub cursor: Option<String>,
    /// The `listing.token` of a queryless answer: reads that listing, at the
    /// write it pins, whatever was written since.
    #[serde(default)]
    pub listing: Option<String>,
    /// Where in `listing` a range starts.
    #[serde(default)]
    pub offset: Option<usize>,
    /// Totals per column and per state, with no rows.
    #[serde(default)]
    pub count_only: bool,
}

/// One page of a board search, with what this host offers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardSearchAnswer {
    /// The `work.db` write the board was read at, as a write count.
    pub at_seq: i64,
    /// This page's cards, best first.
    pub cards: Vec<CardHit>,
    /// Every card that matched, across all pages.
    pub matched: usize,
    /// `true` when more matches follow this page.
    pub truncated: bool,
    /// Pass as `cursor` for the next page.
    pub next_cursor: Option<String>,
    /// What was left out and why.
    pub filtered: BoardSearchReport,
    /// The modes this host offers now; `keyword` alone while board
    /// embeddings are off.
    pub modes: Vec<SearchMode>,
    /// The listing a queryless answer belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing: Option<BoardListing>,
    /// Totals, for a `count_only` request alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counts: Option<BoardSearchCounts>,
}

/// Why a board search or a change to its setting was refused.
#[derive(Debug, thiserror::Error)]
pub enum BoardSearchRefusal {
    /// Vector or mixed asked while board embeddings are off or undeclared.
    #[error(
        "{} board search needs board embeddings, which are off. Turn them on in the `{BOARD_SEARCH_KEY}` setting, or search by keyword.",
        mode.as_str()
    )]
    EmbeddingsOff {
        /// The refused mode.
        mode: SearchMode,
    },
    /// Embeddings are on, but this host holds no model declarations.
    #[error(
        "board embeddings are on, but this host was started without its model declarations; restart it"
    )]
    ModelsNotWired,
    /// The named model does not resolve through the one embedding route. The
    /// message carries every cause, so it names the key or variable at fault.
    #[error("the board embedding model can't be used: {}", .0.explain())]
    Model(Box<ContentRuntimeError>),
    /// The ranking weights mixed search fuses under do not resolve.
    #[error("mixed board search needs the declared ranking weights: {0}")]
    Weights(#[source] Box<ConfigError>),
    /// Meaning search is on, and the board's vector index is still being
    /// made: the approval that turned it on is recorded, and the index comes
    /// after, never in the person's wait.
    #[error(
        "{} board search is getting ready: the board's vector index is still being made. Search by keyword until it is ready.",
        mode.as_str()
    )]
    GettingReady {
        /// The refused mode.
        mode: SearchMode,
    },
    /// Meaning search is on, and the host's last try to make the board's
    /// vector index failed for a reason other than another writer's lock.
    /// Nothing is trying again until asked.
    #[error(
        "{} board search could not get ready: the board's vector index could not be made: {reason}. Try again, or search by keyword.",
        mode.as_str()
    )]
    IndexFailed {
        /// The refused mode.
        mode: SearchMode,
        /// What kind of failure it was, read from the typed error.
        cause: IndexFailCause,
        /// Why the index could not be made, in the failure's own words.
        reason: String,
    },
    /// A limit of zero.
    #[error("limit must be greater than zero")]
    ZeroLimit,
    /// The work graph refused or failed.
    #[error(transparent)]
    Work(Box<WorkError>),
    /// settings.db refused or failed.
    #[error(transparent)]
    Settings(Box<SettingsError>),
}

// Boxed, so every surface's `Result` stays small however large the errors
// it can carry.
impl From<ContentRuntimeError> for BoardSearchRefusal {
    fn from(e: ContentRuntimeError) -> Self {
        Self::Model(Box::new(e))
    }
}

impl From<WorkError> for BoardSearchRefusal {
    fn from(e: WorkError) -> Self {
        Self::Work(Box::new(e))
    }
}

impl From<hylla_config::BoardSearchError> for BoardSearchRefusal {
    fn from(error: hylla_config::BoardSearchError) -> Self {
        Self::from(SettingsError::from(error))
    }
}

impl From<SettingsError> for BoardSearchRefusal {
    fn from(e: SettingsError) -> Self {
        Self::Settings(Box::new(e))
    }
}

/// What kind of failure stopped the board's vector index for meaning search
/// being made, so a screen can say it in plain words without reading the
/// failure's message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexFailCause {
    /// `work.db`, or its folder, cannot be written.
    ReadOnly,
    /// The disk holding `work.db` is full.
    DiskFull,
    /// `work.db` cannot be opened.
    CannotOpen,
    /// `work.db` is damaged.
    Damaged,
    /// Reading or writing the disk failed.
    Disk,
    /// The embedding model could not be used or did not answer.
    Model,
    /// Anything else; the reason says what.
    Other,
}

impl IndexFailCause {
    /// The kind of failure `refusal` is, read from its type.
    #[must_use]
    pub fn of(refusal: &BoardSearchRefusal) -> Self {
        use hylla_storage_sqlite::StoreFault;
        match refusal {
            BoardSearchRefusal::Model(_) | BoardSearchRefusal::ModelsNotWired => Self::Model,
            BoardSearchRefusal::Work(e) => match e.store_fault() {
                Some(StoreFault::ReadOnly) => Self::ReadOnly,
                Some(StoreFault::Full) => Self::DiskFull,
                Some(StoreFault::CannotOpen) => Self::CannotOpen,
                Some(StoreFault::Damaged) => Self::Damaged,
                Some(StoreFault::Disk) => Self::Disk,
                None if matches!(**e, WorkError::Embedding { .. }) => Self::Model,
                None => Self::Other,
            },
            BoardSearchRefusal::IndexFailed { cause, .. } => *cause,
            _ => Self::Other,
        }
    }

    /// What is wrong, in plain words, for a reader who should not have to
    /// read the storage's own message to know what to fix.
    #[must_use]
    pub fn plain(self) -> &'static str {
        match self {
            Self::ReadOnly => "Hylla is not allowed to change the board's file, work.db",
            Self::DiskFull => "the disk is full",
            Self::CannotOpen => "Hylla could not open the board's file, work.db",
            Self::Damaged => "the board's file, work.db, is damaged",
            Self::Disk => "reading or writing the disk failed",
            Self::Model => "the meaning model could not be used",
            Self::Other => "something went wrong while making it",
        }
    }
}

impl BoardSearchRefusal {
    /// Whether the caller's request, not the host, is at fault.
    #[must_use]
    pub fn is_caller_error(&self) -> bool {
        match self {
            // A meaning search before its index is made is answered with
            // what to do instead, as one while embeddings are off is; the
            // host is not failing.
            Self::EmbeddingsOff { .. }
            | Self::GettingReady { .. }
            | Self::Model(_)
            | Self::ZeroLimit => true,
            Self::Work(e) => matches!(
                **e,
                WorkError::EmptyQuery
                    | WorkError::BadSearchCursor { .. }
                    | WorkError::SearchCursorStale { .. }
                    | WorkError::BoardListingRequest { .. }
                    | WorkError::ListingPrivacyChanged
                    | WorkError::QueryTooLong { .. }
            ),
            // An unreadable stored setting is the declaration's to fix, as an
            // unusable board model is, never a host fault.
            Self::Settings(e) => {
                e.is_declaration_refusal()
                    || matches!(**e, SettingsError::UnreadableBoardSearch { .. })
            }
            Self::ModelsNotWired | Self::Weights(_) | Self::IndexFailed { .. } => false,
        }
    }
}

/// The modes `setting` lets a host holding `cascade` offer: every mode while
/// embeddings are on and the host holds model declarations, keyword alone
/// otherwise.
#[must_use]
pub fn offered_modes(
    setting: Option<&BoardSearchSettings>,
    cascade: Option<&Cascade>,
) -> Vec<SearchMode> {
    if setting
        .and_then(BoardSearchSettings::embedding_algo)
        .is_some()
        && cascade.is_some()
    {
        SearchMode::ALL.to_vec()
    } else {
        vec![SearchMode::Keyword]
    }
}

/// The declared setting; `None` when undeclared or this host has no
/// settings.db, which offers keyword search alone.
///
/// # Errors
/// A settings.db failure or a corrupt row.
pub async fn board_search_setting(
    settings: Option<&SettingsDb>,
) -> Result<Option<BoardSearchSettings>, BoardSearchRefusal> {
    match settings {
        Some(db) => Ok(db.board_search().await?),
        None => Ok(None),
    }
}

/// The modes a search would offer now, read from settings.db alone: a screen
/// asks this to draw its mode picker, and must not pay a whole board read for
/// it. Equal to a search's own `modes`, because both come from
/// [`offered_modes`] over the same setting.
///
/// # Errors
/// A settings.db failure. An unreadable `board.search` row is not one: it
/// offers keyword alone, as a keyword search reads past it (DL-627).
pub async fn board_search_offer(
    settings: Option<&SettingsDb>,
    cascade: Option<&Cascade>,
) -> Result<Vec<SearchMode>, BoardSearchRefusal> {
    let setting = match board_search_setting(settings).await {
        Ok(setting) => setting,
        Err(BoardSearchRefusal::Settings(e))
            if matches!(*e, SettingsError::UnreadableBoardSearch { .. }) =>
        {
            None
        }
        Err(e) => return Err(e),
    };
    Ok(offered_modes(setting.as_ref(), cascade))
}

/// The board's vector side for a `mode` search. The declaration is checked
/// first, so a model that cannot be used is named as such; then an index
/// not made yet is said plainly and never made here: a search is a read,
/// and the host that applied the setting makes the index.
async fn vectors(
    work: &WorkGraph,
    cascade: Option<&Cascade>,
    (algo, min_similarity): (&str, f64),
    mode: SearchMode,
) -> Result<BoardVectors, BoardSearchRefusal> {
    let cascade = cascade.ok_or(BoardSearchRefusal::ModelsNotWired)?;
    let embedder = BoardEmbedder::resolve(cascade, algo)?;
    crate::embed::cosine(min_similarity)?;
    if work.vector_index_width().await?.is_none() {
        return Err(BoardSearchRefusal::GettingReady { mode });
    }
    Ok(BoardVectors::reading(work, cascade, embedder, min_similarity).await?)
}

/// Mixed search's weights: the setting's leg weights on the corpus's
/// declared range.
fn mixed_weights(
    setting: &BoardSearchSettings,
    cascade: Option<&Cascade>,
) -> Result<MixedWeights, BoardSearchRefusal> {
    let cascade = cascade.ok_or(BoardSearchRefusal::ModelsNotWired)?;
    let (keyword, vector) = setting.mixed_weights()?;
    let range =
        resolve_weights_config(cascade).map_err(|e| BoardSearchRefusal::Weights(Box::new(e)))?;
    Ok(MixedWeights {
        keyword,
        vector,
        base_scale: range.base_scale.value,
        relevance_half_saturation: range.relevance_half_saturation.value,
    })
}

/// Runs one board search under the declared setting, on the board every read
/// shows: each settings decision `settings` holds laid over its request, so a
/// decided request's card is found in the column and state its answer will
/// leave it in ([`WorkGraph::search_board_deciding`]).
///
/// # Errors
/// [`BoardSearchRefusal`] naming what refused.
pub async fn search_board_as_declared(
    work: &WorkGraph,
    settings: Option<&SettingsDb>,
    cascade: Option<&Cascade>,
    req: BoardSearchRequest,
) -> Result<BoardSearchAnswer, BoardSearchRefusal> {
    search_board_reading(
        work,
        settings,
        cascade,
        req,
        BTreeSet::new(),
        false,
        DeclarationRead::Current,
    )
    .await
}

/// [`search_board_as_declared`] reading none of the cards in `withheld`'s
/// columns: what an agent searches, since the person's own columns are not
/// theirs to see (DL-574 item 3). It also never reads an automatic question's
/// stored words ([`BoardSearch::agent`]).
///
/// # Errors
/// As [`search_board_as_declared`].
pub async fn search_board_withholding(
    work: &WorkGraph,
    settings: Option<&SettingsDb>,
    cascade: Option<&Cascade>,
    req: BoardSearchRequest,
    withheld: BTreeSet<String>,
) -> Result<BoardSearchAnswer, BoardSearchRefusal> {
    search_board_reading(
        work,
        settings,
        cascade,
        req,
        withheld,
        true,
        DeclarationRead::Current,
    )
    .await
}

#[derive(Clone, Copy)]
enum DeclarationRead {
    Current,
    #[cfg(test)]
    Frozen,
}

impl DeclarationRead {
    fn refresh(self) -> bool {
        match self {
            Self::Current => true,
            #[cfg(test)]
            Self::Frozen => false,
        }
    }
}

async fn search_board_reading(
    work: &WorkGraph,
    settings: Option<&SettingsDb>,
    cascade: Option<&Cascade>,
    req: BoardSearchRequest,
    withheld: BTreeSet<String>,
    agent: bool,
    declarations: DeclarationRead,
) -> Result<BoardSearchAnswer, BoardSearchRefusal> {
    let started = std::time::Instant::now();
    let mode = req.mode.unwrap_or(SearchMode::Keyword);
    // A row that cannot be read is the board embedding declaration's fault,
    // so keyword search, which needs none, reads past it as undeclared, and
    // every other mode refuses naming it (DL-627).
    let setting = match board_search_setting(settings).await {
        Ok(setting) => setting,
        Err(BoardSearchRefusal::Settings(e))
            if mode == SearchMode::Keyword
                && matches!(*e, SettingsError::UnreadableBoardSearch { .. }) =>
        {
            None
        }
        Err(e) => return Err(e),
    };
    let deadline = setting
        .as_ref()
        .and_then(|s| s.search_deadline_ms)
        .map(|budget| crate::search::SearchDeadline::new(started, budget))
        .transpose()?;
    let setup = async {
        let current = if mode != SearchMode::Keyword && declarations.refresh() {
            match (settings, cascade) {
                (Some(settings), Some(cascade)) => {
                    Some(settings.current_cascade(cascade).await.map_err(|error| {
                        // Strict refresh reports only its first unreadable row. An
                        // unrelated earlier row must keep its settings refusal.
                        if let SettingsError::UnreadableDeclaration { source } = &error
                            && let ConfigError::InvalidSettingsRow { key, detail } = source.as_ref()
                            && setting
                                .as_ref()
                                .and_then(BoardSearchSettings::embedding_algo)
                                .is_some_and(|algo| key == &format!("models.{algo}"))
                        {
                            return BoardSearchRefusal::from(
                                ContentRuntimeError::DeclarationRowUnreadable {
                                    key: key.clone(),
                                    reason: detail.clone(),
                                },
                            );
                        }
                        BoardSearchRefusal::from(error)
                    })?)
                }
                _ => None,
            }
        } else {
            None
        };
        let cascade = current.as_ref().or(cascade);
        let modes = offered_modes(setting.as_ref(), cascade);
        let limit = match req.limit {
            Some(0) => return Err(BoardSearchRefusal::ZeroLimit),
            Some(n) => usize::try_from(n).ok().and_then(NonZeroUsize::new),
            None => None,
        };
        let off = || BoardSearchRefusal::EmbeddingsOff { mode };
        let embedding = match &setting {
            Some(setting) => setting.embedding()?,
            None => None,
        };
        // A mode this host does not offer is refused whether or not words came
        // with it, so no caller reads an unfiltered board as a search by meaning.
        if !modes.contains(&mode) {
            return Err(match embedding {
                None => off(),
                Some(_) => BoardSearchRefusal::ModelsNotWired,
            });
        }
        let query: Option<BoardQuery> = match (req.query, &setting) {
            (None, _) => None,
            (Some(text), Some(setting)) if mode == SearchMode::Mixed => Some(
                mode.query(text, Some(mixed_weights(setting, cascade)?))
                    .ok_or_else(off)?,
            ),
            (Some(text), _) => Some(mode.query(text, None).ok_or_else(off)?),
        };
        let vectors = match (&query, embedding) {
            (Some(q), Some(embedding)) if q.needs_vectors() => {
                Some(vectors(work, cascade, embedding, mode).await?)
            }
            _ => None,
        };
        let search = BoardSearch {
            columns: req.columns.map(|c| c.into_iter().collect::<BTreeSet<_>>()),
            states: req.states.map(|s| s.into_iter().collect::<BTreeSet<_>>()),
            query,
            every_word: req.every_word,
            limit,
            after: req.cursor,
            listing: req.listing,
            offset: req.offset,
            count_only: req.count_only,
            withheld,
            agent,
        };
        Ok::<_, BoardSearchRefusal>((search, vectors, modes))
    };
    let (search, vectors, modes) = match deadline {
        Some(deadline) => deadline.run(setup).await?,
        None => setup.await?,
    };
    let page = work
        .search_board_before(&search, vectors.as_ref(), settings, deadline)
        .await?;
    Ok(BoardSearchAnswer {
        at_seq: page.at.value() / hylla_model::Snapshot::SCALE,
        cards: page.cards,
        matched: page.matched,
        truncated: page.truncated,
        next_cursor: page.next_cursor,
        filtered: page.report,
        modes,
        listing: page.listing,
        counts: page.counts,
    })
}

/// Declares the setting. Turning embeddings on resolves the named model and
/// makes the board's vector index first, so an unusable model writes
/// nothing. Returns the declaration as stored, read back.
///
/// # Errors
/// [`BoardSearchRefusal`] naming what refused; nothing is written then.
pub async fn declare_board_search(
    work: &WorkGraph,
    settings: &SettingsDb,
    cascade: Option<&Cascade>,
    declared: BoardSearchSettings,
) -> Result<BoardSearchSettings, BoardSearchRefusal> {
    if let Some((algo, min_similarity)) = declared.embedding()? {
        let cascade = cascade.ok_or(BoardSearchRefusal::ModelsNotWired)?;
        let current = settings.current_cascade(cascade).await?;
        let embedder = BoardEmbedder::resolve(&current, algo)?;
        BoardVectors::open(work, &current, embedder, min_similarity).await?;
    }
    write_board_search(settings, declared).await
}

/// Declares the setting after every check that touches nothing outside
/// `settings`: the named model resolves and its threshold is a cosine. The
/// board's vector index is not made; [`ready_board_search`] makes it before
/// the declaration is applied for real, so a declaration only tried, or
/// waiting for the person's yes, writes nothing to `work.db` and calls no
/// model.
///
/// # Errors
/// [`BoardSearchRefusal`] naming what refused; nothing is written then.
pub async fn declare_board_search_unready(
    settings: &SettingsDb,
    cascade: Option<&Cascade>,
    declared: BoardSearchSettings,
) -> Result<BoardSearchSettings, BoardSearchRefusal> {
    if let Some((algo, min_similarity)) = declared.embedding()? {
        let cascade = cascade.ok_or(BoardSearchRefusal::ModelsNotWired)?;
        let current = settings.current_cascade(cascade).await?;
        BoardEmbedder::resolve(&current, algo)?;
        crate::embed::cosine(min_similarity)?;
    }
    write_board_search(settings, declared).await
}

/// The width the board's vector index must have for `declared`, `None` when
/// embeddings are off. Only the declaration is read, never a provider's key:
/// the host applying a request need not hold the key the serve that searches
/// uses, and a search refuses a key it lacks, naming the variable.
fn declared_width(
    cascade: Option<&Cascade>,
    declared: &BoardSearchSettings,
) -> Result<Option<NonZeroU32>, BoardSearchRefusal> {
    let Some((algo, min_similarity)) = declared.embedding()? else {
        return Ok(None);
    };
    let cascade = cascade.ok_or(BoardSearchRefusal::ModelsNotWired)?;
    crate::embed::cosine(min_similarity)?;
    match hylla_config::models::resolve_optional_embedding_dim(cascade, algo) {
        Ok(Some(dim)) => Ok(Some(dim.value)),
        Ok(None) => Err(ContentRuntimeError::MissingEmbeddingDim {
            algo: algo.to_owned(),
        }
        .into()),
        Err(source) => Err(ContentRuntimeError::ProviderRouteUnresolved {
            algo: algo.to_owned(),
            source: Box::new(source),
        }
        .into()),
    }
}

/// Checks, before `declared` is applied, that the board's vector index it
/// needs can be made: the named model resolves with a declared width, its
/// threshold is a cosine, and any index `work.db` already holds has that
/// width. It only reads, so another writer's lock on `work.db` never holds
/// it up; [`ready_board_search`] makes the index after. Nothing when
/// embeddings are off.
///
/// # Errors
/// [`BoardSearchRefusal`] naming what refused: no model declarations, a
/// model or width that is not declared, a threshold no cosine can be, or an
/// index of another width.
pub async fn check_board_search(
    work: &WorkGraph,
    cascade: Option<&Cascade>,
    declared: &BoardSearchSettings,
) -> Result<(), BoardSearchRefusal> {
    let Some(model) = declared_width(cascade, declared)? else {
        return Ok(());
    };
    match work.vector_index_width().await? {
        Some(index) if index != model => {
            Err(WorkError::VectorWidthMismatch { index, model }.into())
        }
        _ => Ok(()),
    }
}

/// Makes what `declared` needs in `work.db`: with embeddings on, the board's
/// vector index at the named model's declared width. Making it writes
/// `work.db`, so it waits on another writer's lock as the declared policy
/// says. Nothing when embeddings are off.
///
/// # Errors
/// As [`check_board_search`], or a write to `work.db` that failed.
pub async fn ready_board_search(
    work: &WorkGraph,
    cascade: Option<&Cascade>,
    declared: &BoardSearchSettings,
) -> Result<(), BoardSearchRefusal> {
    let (Some(dim), Some(cascade)) = (declared_width(cascade, declared)?, cascade) else {
        return Ok(());
    };
    work.with_vectors(cascade, dim).await?;
    Ok(())
}

/// Makes the board's vector index the `board.search` setting now in
/// `settings` needs, when it is on and `work.db` holds none yet: the work an
/// approval leaves for after it is recorded. Returns whether it made one.
///
/// # Errors
/// As [`ready_board_search`], or a settings.db failure.
pub async fn ready_declared_board_search(
    work: &WorkGraph,
    settings: &SettingsDb,
    cascade: Option<&Cascade>,
) -> Result<bool, BoardSearchRefusal> {
    let Some(declared) = settings.board_search().await? else {
        return Ok(false);
    };
    if declared.embedding()?.is_none() || work.vector_index_width().await?.is_some() {
        return Ok(false);
    }
    let current = match cascade {
        Some(cascade) => Some(settings.current_cascade(cascade).await?),
        None => None,
    };
    ready_board_search(work, current.as_ref(), &declared).await?;
    Ok(true)
}

async fn write_board_search(
    settings: &SettingsDb,
    declared: BoardSearchSettings,
) -> Result<BoardSearchSettings, BoardSearchRefusal> {
    settings.board_search_set(&declared).await?;
    settings.board_search().await?.ok_or_else(|| {
        SettingsError::CorruptRow(format!(
            "settings `{BOARD_SEARCH_KEY}` absent after a successful write"
        ))
        .into()
    })
}

#[cfg(test)]
mod cascade_search_cost {
    use super::*;
    use crate::{Author, DeclaredColumns, NewCard};
    use hylla_test_support::fixture_server::{
        EmbeddingsReply, bag_of_words_vector, spawn_embeddings_server,
    };
    use std::time::Instant;

    const SAMPLES: usize = 40;
    const WARMUPS: usize = 4;
    const CARDS: usize = 30;

    fn host() -> Cascade {
        let mut host = Cascade::new();
        hylla_config::push_shipped_defaults(&mut host).expect("shipped definitions");
        host
    }

    fn request(mode: SearchMode) -> BoardSearchRequest {
        BoardSearchRequest {
            query: Some("plover".into()),
            mode: Some(mode),
            ..BoardSearchRequest::default()
        }
    }

    fn report(label: &str, mode: SearchMode, ns: &[f64], sql: &[u64]) {
        let mut sorted = ns.to_vec();
        sorted.sort_by(f64::total_cmp);
        let n = sorted.len();
        eprintln!(
            "cascade-cost label={label} mode={mode:?} n={n} mean_ms={} p50_ms={} p95_ms={} max_ms={} raw_ns={ns:?} settings_query_dispatches={sql:?}",
            ns.iter().sum::<f64>() / n as f64 / 1_000_000.0,
            sorted[(50 * n).div_ceil(100) - 1] / 1_000_000.0,
            sorted[(95 * n).div_ceil(100) - 1] / 1_000_000.0,
            sorted[n - 1] / 1_000_000.0,
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "explicit settings recomposition measurement; parent runs through lanes.py run"]
    async fn board_search_current_cascade_added_cost() {
        // Historical status load is independent of the 30 open cards being queried.
        // These are synthetic typed rows, not observations of a private database.
        for statuses in [150_usize, 15_000] {
            let dir = tempfile::tempdir().expect("fresh disposable fixture");
            let settings_path = camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db"))
                .expect("UTF-8 settings path");
            let work_path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db"))
                .expect("UTF-8 work path");
            let db = SettingsDb::open(&settings_path)
                .await
                .expect("real settings adapter");
            let base = host();
            let work = WorkGraph::open_at(&work_path, &base)
                .await
                .expect("real work adapter");
            let columns = DeclaredColumns::new(["backlog"]).expect("declared column");
            for i in 0..CARDS {
                work.create_card(
                    NewCard {
                        key: format!("cost-card-{i:04}"),
                        author: Author::new("cost-fixture").expect("author"),
                        title: format!("plover {i}"),
                        body: format!("varied fixture body {}", "content ".repeat(1 + i % 9)),
                        column: "backlog".into(),
                        to: Vec::new(),
                    },
                    &columns,
                )
                .await
                .expect("real card");
            }
            let (url, calls) = spawn_embeddings_server(|call| {
                EmbeddingsReply::Vectors(
                    call.inputs
                        .iter()
                        .map(|text| bag_of_words_vector(text, 16))
                        .collect(),
                )
            });
            let mut rows = Vec::new();
            for component in hylla_config::COMPONENTS {
                if let Some(shipped) = component.shipped {
                    rows.push((
                        component.key.to_owned(),
                        serde_json::from_str(shipped).expect("shipped component JSON"),
                    ));
                }
            }
            for i in 0..3 {
                rows.push((
                    format!("providers.cost{i}"),
                    serde_json::json!({
                        "base_url": format!("{url}/v1"), "auth_mode": "none",
                        "timeout_ms": 5000 + i, "connect_timeout_ms": 2000,
                    }),
                ));
            }
            for i in 0..12 {
                let algo = if i == 0 {
                    "embed_board".to_owned()
                } else {
                    format!("cost_model_{i}")
                };
                rows.push((
                    format!("models.{algo}"),
                    serde_json::json!({
                        "model": format!("cost{}/fixture-{i}", i % 3), "embedding_dim": 16,
                        "max_input_tokens": 8192, "tokenizer": "cl100k_base",
                        "max_batch_tokens": 100000, "max_batch_items": 64,
                    }),
                ));
            }
            db.setting_set_all(&rows)
                .await
                .expect("shipped and varied declaration rows");
            db.board_search_set(&BoardSearchSettings {
                embeddings: true,
                embedding_model: Some("embed_board".into()),
                similarity_threshold: Some(-1.0),
                keyword_weight: 1.0,
                vector_weight: 1.0,
                search_deadline_ms: hylla_settings::shipped_board_search()
                    .expect("shipped board search declaration")
                    .search_deadline_ms,
            })
            .await
            .expect("measurement uses the shipped search deadline");
            let declared = db
                .current_cascade(&base)
                .await
                .expect("initial composition");
            let work = work
                .with_board_write_embeddings(db.clone(), declared.clone())
                .expect("real preparation consumer");
            work.prepare_board_embeddings()
                .await
                .expect("publish before timed searches");
            work.stop_board_write_embeddings()
                .await
                .expect("no competing settings writer");
            let mut historical = Vec::with_capacity(statuses);
            for i in 0..statuses {
                let id = work
                    .id_for(crate::WorkNodeKind::Card, &format!("historical-{i:05}"))
                    .expect("valid synthetic historical identity");
                let failure = match i % 4 {
                    0 => None,
                    1 => Some(crate::BoardWriteEmbedFailure::Pending),
                    2 => Some(crate::BoardWriteEmbedFailure::OverCap),
                    _ => Some(crate::BoardWriteEmbedFailure::Failed {
                        reason: format!(
                            "synthetic provider refusal {}",
                            "detail ".repeat(1 + i % 17)
                        ),
                    }),
                };
                let status = crate::BoardWriteEmbedding {
                    node_id: id,
                    version: Some(1 + (i % 11) as i64),
                    failure,
                };
                historical.push((
                    format!("board.write_embedding.{}", uuid::Uuid::new_v4()),
                    serde_json::to_value(status).expect("production status serialization"),
                ));
            }
            db.setting_set_all(&historical)
                .await
                .expect("bounded historical status load");
            let frozen = db
                .current_cascade(&declared)
                .await
                .expect("identical frozen declarations");
            let listing = db.setting_list(None).await.expect("actual drained volume");
            assert!(!listing.truncated);
            let payload_bytes: usize = listing
                .items
                .iter()
                .map(|row| {
                    row.key.len() + serde_json::to_vec(&row.value).expect("JSON bytes").len()
                })
                .sum();
            let status_rows = listing
                .items
                .iter()
                .filter(|row| row.key.starts_with("board.write_embedding."))
                .count();
            assert_eq!(status_rows, statuses + CARDS);
            eprintln!(
                "cascade-cost fixture synthetic_historical_statuses={statuses} actual_status_rows={status_rows} actual_settings_rows={} key_plus_compact_json_bytes={payload_bytes} db_file_bytes={} wal_file_bytes={} cards={CARDS} warmups={WARMUPS} paired_samples={SAMPLES}",
                listing.items.len(),
                std::fs::metadata(&settings_path)
                    .expect("owned DB file")
                    .len(),
                std::fs::metadata(format!("{settings_path}-wal"))
                    .map(|m| m.len())
                    .unwrap_or(0)
            );

            // Direct measurement isolates the operation from loopback query latency.
            let mut direct_ns = Vec::new();
            let mut direct_sql = Vec::new();
            for i in 0..(WARMUPS + SAMPLES) {
                let before = db.connection_query_count();
                let start = Instant::now();
                let current = db
                    .current_cascade(&declared)
                    .await
                    .expect("compose current rows");
                let elapsed = start.elapsed().as_nanos() as f64;
                let queries = db.connection_query_count() - before;
                assert_eq!(
                    queries, 1,
                    "one drained SELECT; no retries in owned fixture"
                );
                assert_eq!(
                    current
                        .resolve::<String>("models.embed_board.model")
                        .unwrap()
                        .value,
                    frozen
                        .resolve::<String>("models.embed_board.model")
                        .unwrap()
                        .value
                );
                if i >= WARMUPS {
                    direct_ns.push(elapsed);
                    direct_sql.push(queries);
                }
            }
            report(
                "direct-current-cascade",
                SearchMode::Vector,
                &direct_ns,
                &direct_sql,
            );
            for mode in [SearchMode::Keyword, SearchMode::Vector, SearchMode::Mixed] {
                let mut current_ns = Vec::new();
                let mut frozen_ns = Vec::new();
                let mut current_sql = Vec::new();
                let mut frozen_sql = Vec::new();
                let mut deltas = Vec::new();
                for i in 0..(WARMUPS + SAMPLES) {
                    let mut pair = Vec::new();
                    for refresh in if i % 2 == 0 {
                        [true, false]
                    } else {
                        [false, true]
                    } {
                        let req = request(mode);
                        let before_http = calls.lock().expect("loopback calls").len();
                        let before = db.connection_query_count();
                        let start = Instant::now();
                        let answer = search_board_reading(
                            &work,
                            Some(&db),
                            Some(&frozen),
                            req,
                            BTreeSet::new(),
                            false,
                            if refresh {
                                DeclarationRead::Current
                            } else {
                                DeclarationRead::Frozen
                            },
                        )
                        .await
                        .expect("same production query pipeline");
                        let elapsed = start.elapsed().as_nanos() as f64;
                        let queries = db.connection_query_count() - before;
                        let http = calls.lock().expect("loopback calls").len() - before_http;
                        assert_eq!(http, usize::from(mode != SearchMode::Keyword));
                        assert_eq!(answer.matched, CARDS);
                        assert!(!answer.truncated);
                        assert!(answer.next_cursor.is_none());
                        assert_eq!(answer.filtered.embedded_now, 0);
                        pair.push((refresh, elapsed, queries, answer));
                    }
                    pair.sort_by_key(|sample| !sample.0);
                    assert_eq!(
                        pair[0].3, pair[1].3,
                        "composition is the only changed decision"
                    );
                    assert_eq!(
                        pair[0].2 - pair[1].2,
                        u64::from(mode != SearchMode::Keyword),
                        "keyword adds no composition query; vector/mixed add exactly one"
                    );
                    if i >= WARMUPS {
                        current_ns.push(pair[0].1);
                        frozen_ns.push(pair[1].1);
                        current_sql.push(pair[0].2);
                        frozen_sql.push(pair[1].2);
                        deltas.push(pair[0].1 - pair[1].1);
                    }
                }
                report("current-search", mode, &current_ns, &current_sql);
                report("frozen-search", mode, &frozen_ns, &frozen_sql);
                eprintln!(
                    "cascade-cost paired-added mode={mode:?} historical_statuses={statuses} mean_added_ms={} raw_added_ns={deltas:?}",
                    deltas.iter().sum::<f64>() / SAMPLES as f64 / 1_000_000.0
                );
            }
        }
    }
}
