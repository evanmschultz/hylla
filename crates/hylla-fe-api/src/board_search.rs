//! The board's one search for the front end: the shared work-graph board
//! search ([`hylla_work::search_board_as_declared`]) the MCP tool and the
//! desktop and phone app call too, behind the same `board.search` setting.
//! Both the devserver routes and the Tauri commands go through here, so the
//! front end has one contract on every host.
//!
//! Board embeddings ship off. While they are off, `modes` says `keyword`
//! alone and a vector or mixed request is refused naming the setting.

use hylla_config::Cascade;
use hylla_settings::{BoardSearchSettings, SettingsDb, SettingsError};
use hylla_work::WorkGraph;
pub use hylla_work::{BoardSearchAnswer, BoardSearchRefusal, BoardSearchRequest, IndexFailCause};

#[cfg(feature = "card-answer")]
use crate::card_answer::{CardAnswerRunner, MeaningIndexState};
use serde::Serialize;

/// What kind of refusal a [`BoardSearchRefusalWire`] carries, so a screen can
/// say it in the person's words without reading the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardSearchRefusalKind {
    /// Meaning or mixed asked while board embeddings are off.
    EmbeddingsOff,
    /// A `board.search` declaration no search could honour; `field` names
    /// the part at fault.
    Setting,
    /// Embeddings are on, but this host was started without its model
    /// declarations.
    ModelsNotWired,
    /// Meaning search was just turned on and its index is still being made.
    GettingReady,
    /// Meaning search could not get ready: making its index failed, and it
    /// is tried again only when the person asks.
    IndexFailed,
    /// The named embedding model can't be used.
    Model,
    /// The search itself failed on the host, the meaning model not answering
    /// among them; `cause` says what kind of failure it was.
    Failed,
    /// Anything else; the message says what.
    Other,
}

/// A [`BoardSearchRefusal`] as every front-end host sends it: the typed
/// error's own words in `error`, as agents and logs read them, with its kind
/// and field beside them. The Tauri commands return it, the phone's link
/// carries it as its JSON text, and the devserver answers it as the body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BoardSearchRefusalWire {
    /// The refusal's own message.
    pub error: String,
    /// What kind of refusal it is.
    pub refusal: BoardSearchRefusalKind,
    /// The setting field at fault, for [`BoardSearchRefusalKind::Setting`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<&'static str>,
    /// Why meaning search could not get ready, alone, for
    /// [`BoardSearchRefusalKind::IndexFailed`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What kind of failure it was, for [`BoardSearchRefusalKind::IndexFailed`]
    /// and [`BoardSearchRefusalKind::Failed`], so a screen says it in plain
    /// words and keeps the failure's own for whoever asks for the detail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<IndexFailCause>,
}

impl From<&BoardSearchRefusal> for BoardSearchRefusalWire {
    fn from(e: &BoardSearchRefusal) -> Self {
        let (reason, cause) = match e {
            BoardSearchRefusal::IndexFailed { reason, cause, .. } => {
                (Some(reason.clone()), Some(*cause))
            }
            BoardSearchRefusal::Work(_) => (None, Some(IndexFailCause::of(e))),
            _ => (None, None),
        };
        let (refusal, field) = match e {
            BoardSearchRefusal::EmbeddingsOff { .. } => {
                (BoardSearchRefusalKind::EmbeddingsOff, None)
            }
            BoardSearchRefusal::ModelsNotWired => (BoardSearchRefusalKind::ModelsNotWired, None),
            BoardSearchRefusal::GettingReady { .. } => (BoardSearchRefusalKind::GettingReady, None),
            BoardSearchRefusal::IndexFailed { .. } => (BoardSearchRefusalKind::IndexFailed, None),
            BoardSearchRefusal::Model(_) => (BoardSearchRefusalKind::Model, None),
            BoardSearchRefusal::Settings(inner) => match **inner {
                SettingsError::InvalidBoardSearch { field, .. } => {
                    (BoardSearchRefusalKind::Setting, Some(field))
                }
                _ => (BoardSearchRefusalKind::Other, None),
            },
            BoardSearchRefusal::Work(_) => (BoardSearchRefusalKind::Failed, None),
            BoardSearchRefusal::Weights(_)
            | BoardSearchRefusal::ZeroLimit
            | BoardSearchRefusal::SettingsNotWired => (BoardSearchRefusalKind::Other, None),
        };
        Self {
            error: e.to_string(),
            refusal,
            field,
            reason,
            cause,
        }
    }
}

impl From<BoardSearchRefusal> for BoardSearchRefusalWire {
    fn from(e: BoardSearchRefusal) -> Self {
        Self::from(&e)
    }
}

/// A refusal of reading or saving the `board.search` setting. Saving is no
/// search, so a failure on the host is not said as a search that could not
/// finish: Settings shows the host's own words for it.
#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct BoardSearchSettingsRefusal(pub BoardSearchRefusal);

impl From<BoardSearchRefusal> for BoardSearchSettingsRefusal {
    fn from(e: BoardSearchRefusal) -> Self {
        Self(e)
    }
}

impl From<&BoardSearchSettingsRefusal> for BoardSearchRefusalWire {
    fn from(e: &BoardSearchSettingsRefusal) -> Self {
        let wire = Self::from(&e.0);
        match e.0 {
            BoardSearchRefusal::Work(_) => Self {
                refusal: BoardSearchRefusalKind::Other,
                cause: None,
                ..wire
            },
            _ => wire,
        }
    }
}

impl From<BoardSearchSettingsRefusal> for BoardSearchRefusalWire {
    fn from(e: BoardSearchSettingsRefusal) -> Self {
        Self::from(&e)
    }
}

/// Runs one board search under the declared setting.
///
/// # Errors
/// [`BoardSearchRefusal`] naming what refused.
pub async fn board_search(
    work: &WorkGraph,
    settings: &SettingsDb,
    cascade: Option<&Cascade>,
    req: BoardSearchRequest,
) -> Result<BoardSearchAnswer, BoardSearchRefusal> {
    hylla_work::search_board_as_declared(work, Some(settings), cascade, req).await
}

/// [`board_search`] on a host that makes meaning search's index, as the
/// desktop and the devserver do through their answer runner: a meaning
/// search that finds the index not made says why when the host's last try
/// failed, rather than "getting ready" for ever, and otherwise sees that a
/// try is under way.
///
/// # Errors
/// As [`board_search`]; [`BoardSearchRefusal::IndexFailed`] with the
/// failure's reason.
#[cfg(feature = "card-answer")]
pub async fn board_search_hosted(
    work: &WorkGraph,
    settings: &SettingsDb,
    cascade: Option<&Cascade>,
    host: &CardAnswerRunner,
    req: BoardSearchRequest,
) -> Result<BoardSearchAnswer, BoardSearchRefusal> {
    match board_search(work, settings, cascade, req).await {
        Err(BoardSearchRefusal::GettingReady { mode }) => match host.meaning_index_state() {
            MeaningIndexState::GettingReady => Err(BoardSearchRefusal::GettingReady { mode }),
            MeaningIndexState::Failed { cause, reason } => Err(BoardSearchRefusal::IndexFailed {
                mode,
                cause,
                reason,
            }),
        },
        other => other,
    }
}

/// The declared setting, `None` when undeclared.
///
/// # Errors
/// A settings.db failure or a corrupt row.
pub async fn board_search_settings(
    settings: &SettingsDb,
) -> Result<Option<BoardSearchSettings>, BoardSearchSettingsRefusal> {
    Ok(hylla_work::board_search_setting(Some(settings)).await?)
}

/// Declares the setting. Turning embeddings on resolves the named model and
/// makes the board's vector index first, so an unusable model writes nothing.
///
/// # Errors
/// [`BoardSearchRefusal`] naming what refused; nothing is written then.
pub async fn board_search_settings_set(
    work: &WorkGraph,
    settings: &SettingsDb,
    cascade: Option<&Cascade>,
    declared: BoardSearchSettings,
) -> Result<BoardSearchSettings, BoardSearchSettingsRefusal> {
    Ok(hylla_work::declare_board_search(work, settings, cascade, declared).await?)
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_config::{Layer, STORAGE_WRITE_DEFAULTS_TOML};
    use hylla_settings::BOARD_SEARCH_KEY;
    use hylla_work::{Author, CardState, DeclaredColumns, NewCard, SearchMode};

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
                    to: Vec::new(),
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
    async fn declared_kind_filter_reaches_the_shared_search() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = board(&dir).await;
        let db = seeded().await;
        let id = work
            .id_for(hylla_work::WorkNodeKind::Card, "b")
            .expect("id");
        let card = work.node(&id).await.expect("card");
        hylla_work::Board::new(&work, &db)
            .style(
                &card,
                &Author::new("person").expect("author"),
                Some(Some("note".to_owned())),
                None,
            )
            .await
            .expect("style");
        let request: BoardSearchRequest = serde_json::from_value(serde_json::json!({
            "query": "kestrel", "kinds": ["note"], "limit": 1
        }))
        .expect("request");
        let out = board_search(&work, &db, Some(&cascade()), request)
            .await
            .expect("search");
        assert_eq!(
            out.cards
                .iter()
                .map(|card| card.key.as_str())
                .collect::<Vec<_>>(),
            ["b"]
        );
        assert_eq!(out.filtered.not_in_kinds, 1);
    }

    #[tokio::test]
    async fn undeclared_kind_filter_is_a_caller_refusal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = board(&dir).await;
        let db = seeded().await;
        let request = serde_json::from_value(serde_json::json!({
            "query": "kestrel", "kinds": ["Skill"]
        }))
        .expect("request");
        let error = board_search(&work, &db, Some(&cascade()), request)
            .await
            .expect_err("undeclared kind");
        assert!(matches!(&error, BoardSearchRefusal::Settings(source)
            if matches!(**source, hylla_settings::SettingsError::UnknownBoardDeclaration { .. })));
        assert!(error.is_caller_error(), "{error:?}");
        let wire = serde_json::to_value(BoardSearchRefusalWire::from(&error)).expect("wire");
        assert_eq!(wire["error"], error.to_string());
        assert_eq!(wire["refusal"], "other");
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
    async fn offered_modes_follow_model_readiness_without_making_an_index() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = board(&dir).await;
        let db = seeded().await;
        db.board_search_set(&BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_board".to_owned()),
            similarity_threshold: Some(0.3),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(30_000),
        })
        .await
        .expect("on");
        let valid = serde_json::json!({
            "model": "local/fixture-embed", "embedding_dim": 8,
            "max_input_tokens": 8192, "tokenizer": "cl100k_base"
        });
        db.setting_set(
            "providers.local",
            &serde_json::json!({
                "base_url": "http://127.0.0.1:1/v1", "auth_mode": "none",
                "timeout_ms": 100, "connect_timeout_ms": 100
            }),
        )
        .await
        .expect("provider");
        for state in ["missing", "valid", "removed", "malformed"] {
            match state {
                "valid" => db
                    .setting_set("models.embed_board", &valid)
                    .await
                    .expect("model"),
                "removed" => {
                    assert!(
                        db.setting_delete("models.embed_board")
                            .await
                            .expect("delete")
                    );
                }
                "malformed" => db
                    .setting_set(
                        "models.embed_board",
                        &serde_json::json!({
                            "model": "local/fixture-embed", "embedding_dim": "eight"
                        }),
                    )
                    .await
                    .expect("malformed"),
                _ => {}
            }
            let mut declared = cascade();
            declared.push(Layer::defaults(hylla_config::EMBED_BATCH_DEFAULTS_TOML).expect("batch"));
            declared.push(Layer::defaults(hylla_config::WEIGHTS_DEFAULTS_TOML).expect("weights"));
            let (layer, _) = db
                .declared_layer_leaving_out_unreadable()
                .await
                .expect("layer");
            declared.push(layer);
            let found = board_search(
                &work,
                &db,
                Some(&declared),
                BoardSearchRequest {
                    query: Some("kestrel".to_owned()),
                    ..BoardSearchRequest::default()
                },
            )
            .await
            .expect("keyword");
            assert_eq!(found.cards.len(), 2, "{state}");
            let expected = if state == "valid" {
                SearchMode::ALL.to_vec()
            } else {
                vec![SearchMode::Keyword]
            };
            assert_eq!(found.modes, expected, "{state}");
            for mode in [SearchMode::Vector, SearchMode::Mixed] {
                let err = board_search(
                    &work,
                    &db,
                    Some(&declared),
                    BoardSearchRequest {
                        query: Some("kestrel".to_owned()),
                        mode: Some(mode),
                        ..BoardSearchRequest::default()
                    },
                )
                .await
                .expect_err("no usable index");
                let wire = serde_json::to_value(BoardSearchRefusalWire::from(&err)).expect("wire");
                if state == "valid" {
                    assert!(
                        matches!(err, BoardSearchRefusal::GettingReady { .. }),
                        "{err:?}"
                    );
                    assert_eq!(wire["refusal"], "getting_ready");
                } else {
                    assert!(matches!(err, BoardSearchRefusal::Model(_)), "{err:?}");
                    assert_eq!(wire["refusal"], "model");
                }
            }
            assert_eq!(work.vector_index_width().await.expect("index"), None);
        }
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
                matches!(err, BoardSearchRefusal::EmbeddingsOff { mode: m } if m == mode),
                "{err:?}"
            );
            assert!(err.is_caller_error());
            assert!(err.to_string().contains(BOARD_SEARCH_KEY), "{err}");
            let wire = serde_json::to_value(BoardSearchRefusalWire::from(&err)).expect("json");
            assert_eq!(
                wire,
                serde_json::json!({ "error": err.to_string(), "refusal": "embeddings_off" })
            );
        }
    }

    #[tokio::test]
    async fn a_refused_declaration_names_its_field_on_the_wire() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = board(&dir).await;
        let db = seeded().await;
        for (declared, field) in [
            (
                BoardSearchSettings {
                    embeddings: true,
                    embedding_model: None,
                    similarity_threshold: Some(0.3),
                    keyword_weight: 1.0,
                    vector_weight: 1.0,
                    search_deadline_ms: Some(250),
                },
                "embedding_model",
            ),
            (
                BoardSearchSettings {
                    embeddings: false,
                    embedding_model: Some("embed_board".to_owned()),
                    similarity_threshold: Some(2.0),
                    keyword_weight: 1.0,
                    vector_weight: 1.0,
                    search_deadline_ms: Some(250),
                },
                "similarity_threshold",
            ),
        ] {
            let err = board_search_settings_set(&work, &db, None, declared)
                .await
                .expect_err("refused");
            let wire = serde_json::to_value(BoardSearchRefusalWire::from(&err)).expect("json");
            assert_eq!(wire["refusal"], "setting", "{wire}");
            assert_eq!(wire["field"], field, "{wire}");
            assert_eq!(wire["error"], err.to_string(), "{wire}");
        }
        let unwired = BoardSearchRefusal::ModelsNotWired;
        let wire = serde_json::to_value(BoardSearchRefusalWire::from(&unwired)).expect("json");
        assert_eq!(wire["refusal"], "models_not_wired", "{wire}");
    }

    #[test]
    fn a_search_the_meaning_model_failed_says_its_kind_and_keeps_its_words() {
        let err = BoardSearchRefusal::from(hylla_work::WorkError::Embedding {
            model: "fixture/text-embedding-fixture".to_owned(),
            source: hylla_llm::LlmError::Transport(
                "error sending request for url (http://127.0.0.1:9/v1/embeddings)".to_owned(),
            ),
        });
        let wire = serde_json::to_value(BoardSearchRefusalWire::from(&err)).expect("json");
        assert_eq!(
            wire,
            serde_json::json!({
                "error": err.to_string(),
                "refusal": "failed",
                "cause": "model",
            })
        );
        // The same failure saving the setting is no search, and keeps the
        // refusal the setting's path always gave it.
        let saving = BoardSearchSettingsRefusal(err);
        let wire = serde_json::to_value(BoardSearchRefusalWire::from(&saving)).expect("json");
        assert_eq!(
            wire,
            serde_json::json!({ "error": saving.to_string(), "refusal": "other" })
        );
        // A limit of zero is the caller's, not a failure of the host's.
        let wire =
            serde_json::to_value(BoardSearchRefusalWire::from(&BoardSearchRefusal::ZeroLimit))
                .expect("json");
        assert_eq!(wire["refusal"], "other", "{wire}");
        assert!(wire.get("cause").is_none(), "{wire}");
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
            BoardSearchSettings {
                embeddings: true,
                embedding_model: Some("embed_board".to_owned()),
                similarity_threshold: Some(0.3),
                keyword_weight: 1.0,
                vector_weight: 1.0,
                search_deadline_ms: Some(250),
            },
        )
        .await
        .expect_err("no model settings");
        assert!(
            matches!(err.0, BoardSearchRefusal::ModelsNotWired),
            "{err:?}"
        );
        assert_eq!(
            BoardSearchRefusalWire::from(&err).refusal,
            BoardSearchRefusalKind::ModelsNotWired
        );
        let read = board_search_settings(&db)
            .await
            .expect("read")
            .expect("row");
        assert!(!read.embeddings);
    }
}
