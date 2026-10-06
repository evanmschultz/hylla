//! The board's one search for the front end: the same work-graph search the
//! MCP serves, behind the same `board.search` setting.
//!
//! Board embeddings ship off. While they are off, `modes` says `keyword`
//! alone and a vector or mixed request is refused naming the setting.

use std::collections::BTreeSet;
use std::num::NonZeroUsize;

use hylla_config::Cascade;
use hylla_settings::{BOARD_SEARCH_KEY, BoardSearchSettings, SettingsDb, SettingsError};
use hylla_work::{
    BoardEmbedder, BoardEmbedderError, BoardQuery, BoardSearch, BoardSearchReport, BoardVectors,
    CardHit, CardState, SearchMode, WorkError, WorkGraph,
};
use serde::{Deserialize, Serialize};

/// `POST /board_search` body. Every part is optional; together they keep
/// only cards that pass all of them.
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
}

/// `POST /board_search` answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardSearchResponse {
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
}

/// The board search setting on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSearchSettingsWire {
    /// Whether board text is embedded.
    pub embeddings: bool,
    /// The `models.<id>` row that embeds it; required while `embeddings`.
    #[serde(default)]
    pub embedding_model: Option<String>,
    /// Mixed search's fusion constant, greater than zero.
    pub rrf_k: u32,
}

impl BoardSearchSettingsWire {
    fn of(s: &BoardSearchSettings) -> Self {
        Self {
            embeddings: s.embeddings,
            embedding_model: s.embedding_model.clone(),
            rrf_k: s.rrf_k.get(),
        }
    }
}

/// Why a board search or a setting change was refused.
#[derive(Debug, thiserror::Error)]
pub enum BoardSearchError {
    /// Vector or mixed asked while board embeddings are off or undeclared.
    #[error(
        "{mode} search needs board embeddings, which are off. Turn them on in Settings (`{BOARD_SEARCH_KEY}`), or search by keyword."
    )]
    EmbeddingsOff {
        /// The refused mode.
        mode: &'static str,
    },
    /// Embeddings are on, but this host holds no model declarations.
    #[error(
        "Board embeddings are on, but this app was started without its model settings. Restart it."
    )]
    ModelsNotWired,
    /// The named model does not resolve.
    #[error("The board embedding model can't be used: {0}")]
    Model(#[from] BoardEmbedderError),
    /// A limit of zero.
    #[error("limit must be greater than zero")]
    ZeroLimit,
    /// The work graph refused or failed.
    #[error(transparent)]
    Work(#[from] WorkError),
    /// settings.db refused or failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

impl BoardSearchError {
    /// Whether the caller's request, not the host, is at fault.
    #[must_use]
    pub fn is_caller_error(&self) -> bool {
        match self {
            Self::EmbeddingsOff { .. } | Self::Model(_) | Self::ZeroLimit => true,
            Self::Work(e) => matches!(
                e,
                WorkError::EmptyQuery
                    | WorkError::BadSearchCursor { .. }
                    | WorkError::SearchCursorStale { .. }
                    | WorkError::QueryTooLong { .. }
            ),
            Self::Settings(e) => e.is_declaration_refusal(),
            Self::ModelsNotWired => false,
        }
    }
}

/// The modes `setting` lets a host holding `cascade` offer.
fn offered(setting: Option<&BoardSearchSettings>, cascade: Option<&Cascade>) -> Vec<SearchMode> {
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

async fn vectors(
    work: &WorkGraph,
    cascade: Option<&Cascade>,
    algo: &str,
) -> Result<BoardVectors, BoardSearchError> {
    let cascade = cascade.ok_or(BoardSearchError::ModelsNotWired)?;
    let embedder = BoardEmbedder::resolve(cascade, algo)?;
    Ok(BoardVectors::open(work, cascade, embedder).await?)
}

/// Runs one board search under the declared setting.
///
/// # Errors
/// [`BoardSearchError`] naming what refused.
pub async fn board_search(
    work: &WorkGraph,
    settings: &SettingsDb,
    cascade: Option<&Cascade>,
    req: BoardSearchRequest,
) -> Result<BoardSearchResponse, BoardSearchError> {
    let setting = settings.board_search().await?;
    let modes = offered(setting.as_ref(), cascade);
    let limit = match req.limit {
        Some(0) => return Err(BoardSearchError::ZeroLimit),
        Some(n) => NonZeroUsize::new(n as usize),
        None => None,
    };
    let mode = req.mode.unwrap_or(SearchMode::Keyword);
    let algo = setting
        .as_ref()
        .and_then(BoardSearchSettings::embedding_algo);
    let off = || BoardSearchError::EmbeddingsOff {
        mode: mode.as_str(),
    };
    let query: Option<BoardQuery> = match req.query {
        Some(_) if mode.needs_vectors() && algo.is_none() => return Err(off()),
        Some(text) => Some(
            mode.query(text, setting.as_ref().map(|s| s.rrf_k))
                .ok_or_else(off)?,
        ),
        None => None,
    };
    let vectors = match (&query, algo) {
        (Some(q), Some(algo)) if q.needs_vectors() => Some(vectors(work, cascade, algo).await?),
        _ => None,
    };
    let search = BoardSearch {
        columns: req.columns.map(|c| c.into_iter().collect::<BTreeSet<_>>()),
        states: req.states.map(|s| s.into_iter().collect::<BTreeSet<_>>()),
        query,
        limit,
        after: req.cursor,
    };
    let page = work.search_board(&search, vectors.as_ref()).await?;
    Ok(BoardSearchResponse {
        at_seq: page.at.value() / hylla_model::Snapshot::SCALE,
        cards: page.cards,
        matched: page.matched,
        truncated: page.truncated,
        next_cursor: page.next_cursor,
        filtered: page.report,
        modes,
    })
}

/// The declared setting, `None` when undeclared.
///
/// # Errors
/// A settings.db failure or a corrupt row.
pub async fn board_search_settings(
    settings: &SettingsDb,
) -> Result<Option<BoardSearchSettingsWire>, BoardSearchError> {
    Ok(settings
        .board_search()
        .await?
        .as_ref()
        .map(BoardSearchSettingsWire::of))
}

/// Declares the setting. Turning embeddings on resolves the named model and
/// makes the board's vector index first, so an unusable model writes nothing.
///
/// # Errors
/// [`BoardSearchError`] naming what refused; nothing is written then.
pub async fn board_search_settings_set(
    work: &WorkGraph,
    settings: &SettingsDb,
    cascade: Option<&Cascade>,
    wire: BoardSearchSettingsWire,
) -> Result<BoardSearchSettingsWire, BoardSearchError> {
    let declared = BoardSearchSettings::declare(wire.embeddings, wire.embedding_model, wire.rrf_k)?;
    if let Some(algo) = declared.embedding_algo() {
        vectors(work, cascade, algo).await?;
    }
    settings.board_search_set(&declared).await?;
    let stored = settings.board_search().await?.ok_or_else(|| {
        SettingsError::CorruptRow(format!(
            "settings `{BOARD_SEARCH_KEY}` absent after a successful write"
        ))
    })?;
    Ok(BoardSearchSettingsWire::of(&stored))
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_config::{Layer, STORAGE_WRITE_DEFAULTS_TOML};
    use hylla_work::{Author, DeclaredColumns, NewCard};

    use super::*;

    fn cascade() -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        cascade
    }

    async fn board(dir: &tempfile::TempDir) -> WorkGraph {
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
        let columns = DeclaredColumns::new(["backlog", "done"]).expect("columns");
        for (key, column, body) in [
            ("a", "backlog", "kestrel nest"),
            ("b", "done", "kestrel egg"),
        ] {
            work.create_card(
                NewCard {
                    key: key.to_owned(),
                    author: Author::new("person").expect("author"),
                    title: format!("card {key}"),
                    column: column.to_owned(),
                    body: body.to_owned(),
                },
                &columns,
            )
            .await
            .expect("card");
        }
        work
    }

    async fn seeded() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        db.seed_default_board_search().await.expect("seed");
        db
    }

    #[tokio::test]
    async fn keyword_search_with_a_state_filter_and_keyword_only_modes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = board(&dir).await;
        let db = seeded().await;
        let out = board_search(
            &work,
            &db,
            Some(&cascade()),
            BoardSearchRequest {
                query: Some("kestrel".to_owned()),
                states: Some(vec![CardState::Active]),
                columns: Some(vec!["done".to_owned()]),
                ..BoardSearchRequest::default()
            },
        )
        .await
        .expect("search");
        assert_eq!(
            out.cards.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(),
            vec!["b"]
        );
        assert_eq!(out.modes, vec![SearchMode::Keyword]);
        let wire = serde_json::to_value(&out).expect("json");
        assert_eq!(wire["cards"][0]["reasons"][0]["via"], "keyword");
        assert_eq!(wire["cards"][0]["states"], serde_json::json!(["active"]));
        assert_eq!(wire["modes"], serde_json::json!(["keyword"]));
    }

    #[tokio::test]
    async fn vector_and_mixed_are_refused_while_embeddings_are_off() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = board(&dir).await;
        let db = seeded().await;
        for mode in [SearchMode::Vector, SearchMode::Mixed] {
            let err = board_search(
                &work,
                &db,
                Some(&cascade()),
                BoardSearchRequest {
                    query: Some("kestrel".to_owned()),
                    mode: Some(mode),
                    ..BoardSearchRequest::default()
                },
            )
            .await
            .expect_err("refused");
            assert!(
                matches!(err, BoardSearchError::EmbeddingsOff { .. }),
                "{err:?}"
            );
            assert!(err.is_caller_error());
            assert!(err.to_string().contains(BOARD_SEARCH_KEY), "{err}");
        }
    }

    #[tokio::test]
    async fn the_request_refuses_an_unknown_field() {
        let parsed: Result<BoardSearchRequest, _> =
            serde_json::from_value(serde_json::json!({"query": "x", "colums": ["done"]}));
        assert!(
            parsed.is_err(),
            "a misspelt filter must not be dropped silently"
        );
    }

    #[tokio::test]
    async fn turning_embeddings_on_with_no_model_settings_writes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = board(&dir).await;
        let db = seeded().await;
        let err = board_search_settings_set(
            &work,
            &db,
            None,
            BoardSearchSettingsWire {
                embeddings: true,
                embedding_model: Some("embed_board".to_owned()),
                rrf_k: 60,
            },
        )
        .await
        .expect_err("no model settings");
        assert!(matches!(err, BoardSearchError::ModelsNotWired), "{err:?}");
        let read = board_search_settings(&db)
            .await
            .expect("read")
            .expect("row");
        assert!(!read.embeddings);
    }
}
