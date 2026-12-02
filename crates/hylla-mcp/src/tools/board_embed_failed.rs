//! `hylla_board_embed_failed` and `hylla_board_embed_retry`: the orchestrator's
//! list of board text the embed worker failed to embed, and its way to put
//! that text back in the worker's queue.
//!
//! Both pass through to the shared core in `hylla_work::board_embed`, which
//! alone decides what the caller may see. A serve pinned to a card is
//! refused: the board is the orchestrator's.

use hylla_work::board_embed::{FailedPage, FailedPieceKind, board_embed_failed, board_embed_retry};
use hylla_work::{WorkError, WorkNodeKind};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;
use crate::tools::card::{BOARD_DATA_FAILED, ToAgent, log_raw_cas_refusal};

const FAILED_TOOL: &str = "hylla_board_embed_failed";
const RETRY_TOOL: &str = "hylla_board_embed_retry";

/// `hylla_board_embed_failed` input.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardEmbedFailedParams {
    /// Only the pieces of this card, by its key. Omitted: every card's.
    pub card_key: Option<String>,
    /// The most pieces returned. Omitted: 50. At most 200.
    pub limit: Option<u32>,
}

/// What a failed piece is on its card's thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FailedPieceKindWire {
    /// The card's own title and text.
    Card,
    /// A comment on the card.
    Comment,
    /// A question, an answer or an outcome on the card.
    Entry,
}

impl FailedPieceKindWire {
    fn of(kind: FailedPieceKind) -> Self {
        match kind {
            FailedPieceKind::Card => Self::Card,
            FailedPieceKind::Comment => Self::Comment,
            FailedPieceKind::Entry => Self::Entry,
        }
    }
}

/// One failed piece.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FailedPieceDto {
    /// The key of the card the piece is, or hangs on.
    pub card_key: String,
    /// `card`, `comment` or `entry`.
    pub kind: FailedPieceKindWire,
    /// The node whose text failed.
    pub node_id: String,
    /// The class of the last failure, as the worker stored it.
    pub reason: Option<String>,
    /// Failed tries counted.
    pub tries: u32,
    /// When it was marked failed, in milliseconds since the Unix epoch.
    pub failed_at_ms: i64,
}

/// `hylla_board_embed_failed` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardEmbedFailedOutput {
    /// Oldest failure first.
    pub pieces: Vec<FailedPieceDto>,
}

/// `hylla_board_embed_retry` input: `card_key` or `all`, not both.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardEmbedRetryParams {
    /// Put back the failed pieces of this card, by its key.
    pub card_key: Option<String>,
    /// `true`: put back every failed piece the list shows.
    pub all: Option<bool>,
}

/// `hylla_board_embed_retry` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardEmbedRetryOutput {
    /// How many pieces went back to the worker's queue.
    pub put_back: u64,
}

/// What the two tools refuse or fail on.
#[derive(Debug, thiserror::Error)]
pub(crate) enum BoardEmbedFailedToolError {
    /// The serve is pinned to a card; the board is the orchestrator's.
    #[error("`{tool}` is orchestrator-only; this serve is pinned to card `{pinned}`")]
    OrchOnly { tool: &'static str, pinned: String },
    /// No work graph is wired.
    #[error("`{tool}` unavailable: no work.db configured on this server")]
    WorkNotConfigured { tool: &'static str },
    /// No settings.db is wired, so the board's rules cannot be read.
    #[error("`{tool}` unavailable: no settings.db configured on this server")]
    SettingsNotConfigured { tool: &'static str },
    /// A retry names neither one card nor all, or both.
    #[error("`{tool}` needs card_key or all: true, and not both")]
    NoTarget { tool: &'static str },
    /// A stored row failed a check. It holds no id and no row text; the log
    /// has the detail.
    #[error("`{tool}` cannot complete: {}", BOARD_DATA_FAILED)]
    ReadCannotComplete { tool: &'static str },
    /// The shared core refused or failed.
    #[error("`{tool}`: {}", ToAgent(source))]
    Work {
        tool: &'static str,
        source: Box<WorkError>,
    },
}

impl BoardEmbedFailedToolError {
    /// A row failure's text can name a card this caller may not read, so an
    /// agent reads fixed words and the log keeps the real error.
    fn work(tool: &'static str, source: WorkError) -> Self {
        if source.is_row_failure() {
            tracing::error!(tool, error = %source, "{BOARD_DATA_FAILED}");
            return Self::ReadCannotComplete { tool };
        }
        log_raw_cas_refusal(tool, &source);
        Self::Work {
            tool,
            source: Box::new(source),
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::OrchOnly { .. } => "settings-admin-forbidden",
            Self::WorkNotConfigured { .. } => "work-not-configured",
            Self::SettingsNotConfigured { .. } => "settings-failed",
            Self::NoTarget { .. } => "retry-target-invalid",
            Self::ReadCannotComplete { .. } => "read-cannot-complete",
            Self::Work { source, .. } => match **source {
                WorkError::InvalidKey { .. } | WorkError::PaddedName { .. } => "name-invalid",
                WorkError::SettingsRead(_) => "settings-failed",
                WorkError::VectorsNeedAFile => "work-not-configured",
                _ => "work-graph-failed",
            },
        }
    }

    fn is_caller_error(&self) -> bool {
        match self {
            Self::OrchOnly { .. } | Self::NoTarget { .. } => true,
            Self::Work { source, .. } => matches!(
                **source,
                WorkError::InvalidKey { .. } | WorkError::PaddedName { .. }
            ),
            _ => false,
        }
    }
}

impl From<BoardEmbedFailedToolError> for rmcp::ErrorData {
    fn from(err: BoardEmbedFailedToolError) -> Self {
        let mut data = serde_json::json!({ "hylla_error": err.code() });
        if matches!(err, BoardEmbedFailedToolError::NoTarget { .. }) {
            // The field a caller sets to fix it, so it need not parse prose.
            data["field"] = serde_json::Value::String("card_key".to_owned());
        }
        if err.is_caller_error() {
            rmcp::ErrorData::invalid_params(err.to_string(), Some(data))
        } else {
            rmcp::ErrorData::internal_error(err.to_string(), Some(data))
        }
    }
}

/// What the shared core takes for one call.
struct Reach<'a> {
    work: &'a hylla_work::WorkGraph,
    settings: &'a hylla_settings::SettingsDb,
    /// The card `card_key` names, when one is named.
    card: Option<hylla_model::NodeId>,
}

fn output(page: FailedPage) -> BoardEmbedFailedOutput {
    BoardEmbedFailedOutput {
        pieces: page
            .pieces
            .into_iter()
            .map(|piece| FailedPieceDto {
                card_key: piece.card_key,
                kind: FailedPieceKindWire::of(piece.kind),
                node_id: piece.node.to_string(),
                reason: piece.reason,
                tries: piece.tries,
                failed_at_ms: piece.failed_at_ms,
            })
            .collect(),
    }
}

#[tool_router(router = board_embed_failed_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Lists failed board text (orch-only).
    #[tool(
        name = "hylla_board_embed_failed",
        description = "Orch-only: lists board text the embed worker failed to embed after all its tries, so a search by meaning cannot find it. Each piece gives card_key, kind (card, comment, or entry for a question, answer or outcome), node_id, reason (the class of its last failure), tries and failed_at_ms. Oldest failure first. card_key keeps one card's pieces. limit is 50 when omitted and at most 200. A piece on a card in a private or undeclared column, or a card a pending decision moves into one, or whose card is gone, is neither listed nor counted. The worker tries each failed piece once more by itself after its declared wait, a day as shipped; hylla_board_embed_retry puts pieces back now."
    )]
    async fn hylla_board_embed_failed_tool(
        &self,
        Parameters(params): Parameters<BoardEmbedFailedParams>,
    ) -> Result<Json<BoardEmbedFailedOutput>, rmcp::ErrorData> {
        self.scope().check_tool(FAILED_TOOL)?;
        self.run_board_embed_failed(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Puts failed board text back in the worker's queue (orch-only).
    #[tool(
        name = "hylla_board_embed_retry",
        description = "Orch-only: puts failed board text back in the embed worker's queue with no tries counted, so the worker embeds it on a coming turn. Give card_key for one card's failed pieces, or all true for every one; not both. Only the pieces hylla_board_embed_failed would list go back: a card in a private or undeclared column stays as it is. Returns put_back, how many pieces went back. This call embeds nothing itself."
    )]
    async fn hylla_board_embed_retry_tool(
        &self,
        Parameters(params): Parameters<BoardEmbedRetryParams>,
    ) -> Result<Json<BoardEmbedRetryOutput>, rmcp::ErrorData> {
        self.scope().check_tool(RETRY_TOOL)?;
        self.run_board_embed_retry(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    fn refuse_pinned_board_embed(
        &self,
        tool: &'static str,
    ) -> Result<(), BoardEmbedFailedToolError> {
        match self.card_pin() {
            Some(pin) => Err(BoardEmbedFailedToolError::OrchOnly {
                tool,
                pinned: pin.card_id().to_owned(),
            }),
            None => Ok(()),
        }
    }

    /// What the shared core takes, read for one call.
    async fn board_embed_reach(
        &self,
        tool: &'static str,
        card_key: Option<&str>,
    ) -> Result<Reach<'_>, BoardEmbedFailedToolError> {
        let work = self
            .work_graph()
            .ok_or(BoardEmbedFailedToolError::WorkNotConfigured { tool })?;
        let settings = self
            .settings_db()
            .map_err(|_| BoardEmbedFailedToolError::SettingsNotConfigured { tool })?;
        let card = card_key
            .map(|key| work.id_for(WorkNodeKind::Card, key))
            .transpose()
            .map_err(|e| BoardEmbedFailedToolError::work(tool, e))?;
        Ok(Reach {
            work,
            settings,
            card,
        })
    }

    pub(crate) async fn run_board_embed_failed(
        &self,
        params: BoardEmbedFailedParams,
    ) -> Result<BoardEmbedFailedOutput, BoardEmbedFailedToolError> {
        self.refuse_pinned_board_embed(FAILED_TOOL)?;
        let reach = self
            .board_embed_reach(FAILED_TOOL, params.card_key.as_deref())
            .await?;
        let limit = params
            .limit
            .map(|limit| usize::try_from(limit).unwrap_or(usize::MAX));
        board_embed_failed(reach.work, reach.settings, reach.card.as_ref(), limit)
            .await
            .map(output)
            .map_err(|e| BoardEmbedFailedToolError::work(FAILED_TOOL, e))
    }

    pub(crate) async fn run_board_embed_retry(
        &self,
        params: BoardEmbedRetryParams,
    ) -> Result<BoardEmbedRetryOutput, BoardEmbedFailedToolError> {
        self.refuse_pinned_board_embed(RETRY_TOOL)?;
        let all = params.all.unwrap_or(false);
        if all == params.card_key.is_some() {
            return Err(BoardEmbedFailedToolError::NoTarget { tool: RETRY_TOOL });
        }
        let reach = self
            .board_embed_reach(RETRY_TOOL, params.card_key.as_deref())
            .await?;
        board_embed_retry(reach.work, reach.settings, reach.card.as_ref())
            .await
            .map(|put_back| BoardEmbedRetryOutput { put_back })
            .map_err(|e| BoardEmbedFailedToolError::work(RETRY_TOOL, e))
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;
    use std::sync::Arc;

    use camino::Utf8PathBuf;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
    use hylla_model::{ArtifactRef, NodeId, Scope};
    use hylla_storage_sqlite::{BoardEmbedClock, BoardEmbedPieceFailure, SqliteStorage, StoreRole};
    use hylla_work::{Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkGraph};

    use super::*;
    use crate::ScopeBinding;
    use crate::tools::card::CardPin;

    const REASON: &str = "the provider refused this request (status 400)";
    const MODEL: &str = "model-one";
    const NOW: i64 = 1_000_000;
    const WIDTH: u32 = 4;

    fn cascade() -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        cascade
    }

    fn scope() -> Scope {
        Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"))
    }

    fn orch() -> Author {
        Author::new("orchestrator").expect("author")
    }

    fn columns() -> DeclaredColumns {
        DeclaredColumns::new(["todo", "secret"]).expect("columns")
    }

    struct Board {
        _dir: tempfile::TempDir,
        path: Utf8PathBuf,
        server: HyllaServer,
    }

    impl Board {
        /// A board file with a vector index, and settings declaring `todo`
        /// and the person's own `secret`.
        async fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
            let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
            let work = work
                .with_vectors(&cascade(), NonZeroU32::new(WIDTH).expect("width"))
                .await
                .expect("vector index");
            let settings = hylla_settings::SettingsDb::open_in_memory()
                .await
                .expect("settings");
            for (name, position) in [("todo", 1), ("secret", 2)] {
                settings
                    .vocab_column_declare(name, position)
                    .await
                    .expect("column");
            }
            settings
                .board_column_set_private("secret", true)
                .await
                .expect("private column");
            let storage = SqliteStorage::open_in_memory().await.expect("storage");
            let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
                .with_work(work)
                .with_settings(settings);
            Self {
                _dir: dir,
                path,
                server,
            }
        }

        fn work(&self) -> &WorkGraph {
            self.server.work_graph().expect("work")
        }

        async fn card(&self, key: &str, column: &str) -> NodeId {
            self.work()
                .create_card(
                    NewCard {
                        key: key.to_owned(),
                        author: orch(),
                        title: format!("card {key}"),
                        column: column.to_owned(),
                        body: "words".to_owned(),
                        to: Vec::new(),
                    },
                    &columns(),
                )
                .await
                .expect("card")
                .id
        }

        async fn comment(&self, key: &str, card: &NodeId) -> NodeId {
            self.work()
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: key.to_owned(),
                        author: orch(),
                        body: "a comment".to_owned(),
                        to: Vec::new(),
                    },
                    &[(WorkEdgeKind::On, card.clone())],
                )
                .await
                .expect("comment")
                .id
        }

        /// Fails each of `ids` once at a try limit of one, under a model,
        /// through the worker's own storage writes on a second handle.
        async fn fail(&self, ids: &[&NodeId]) {
            let store = SqliteStorage::open_local_as(self.path.as_std_path(), StoreRole::Work)
                .await
                .expect("second handle");
            store
                .configure_embedding_dim(NonZeroU32::new(WIDTH).expect("width"))
                .expect("width");
            let (scope, clock): (Scope, BoardEmbedClock) = (scope(), Arc::new(|| NOW));
            let fence = store
                .board_embed_claim(&scope, "test", &clock, 60_000)
                .await
                .expect("claim")
                .expect("claimed");
            store
                .board_embed_begin_generation(&scope, &fence, &clock, MODEL)
                .await
                .expect("begin")
                .expect("not refused");
            while store
                .board_embed_close_page(&scope, &fence, &clock, MODEL, 1_000)
                .await
                .expect("close")
                .expect("not refused")
                .more
            {}
            while store
                .board_embed_fill_page(&scope, &fence, &clock, MODEL, 1_000)
                .await
                .expect("fill")
                .expect("not refused")
                .more
            {}
            for id in ids {
                let node = self
                    .work()
                    .storage()
                    .get_node(&scope, id)
                    .await
                    .expect("node");
                let failure = BoardEmbedPieceFailure {
                    node_id: (*id).clone(),
                    snapshot_start: node.version.snapshot_start,
                    content_fingerprint: node.core.content_fingerprint(),
                    error: REASON.to_owned(),
                    retry_in_ms: 10,
                    max_tries: 1,
                };
                let marked = store
                    .board_embed_piece_failed(&scope, &fence, &clock, MODEL, &failure)
                    .await
                    .expect("piece failed")
                    .expect("not refused");
                assert!(marked, "control: {id} is a waiting piece");
            }
            assert!(
                store
                    .board_embed_release(&scope, &fence)
                    .await
                    .expect("release"),
                "control: released"
            );
        }

        async fn listed(&self, card_key: Option<&str>) -> Vec<(String, FailedPieceKindWire)> {
            self.server
                .run_board_embed_failed(BoardEmbedFailedParams {
                    card_key: card_key.map(str::to_owned),
                    limit: None,
                })
                .await
                .expect("list")
                .pieces
                .into_iter()
                .map(|piece| (piece.card_key, piece.kind))
                .collect()
        }
    }

    fn pin() -> CardPin {
        CardPin::from_optional_parts(Some("open".to_owned()), Some("agent".to_owned()))
            .expect("pin")
            .expect("bound")
    }

    #[tokio::test]
    async fn the_failed_list_withholds_private_columns() {
        let board = Board::new().await;
        let open = board.card("open", "todo").await;
        let note = board.comment("open-c", &open).await;
        let hidden = board.card("hidden", "secret").await;
        let whisper = board.comment("hidden-c", &hidden).await;
        board.fail(&[&open, &note, &hidden, &whisper]).await;

        let out = board
            .server
            .run_board_embed_failed(BoardEmbedFailedParams::default())
            .await
            .expect("list");

        let wire = serde_json::to_value(&out).expect("json");
        let card = wire["pieces"]
            .as_array()
            .expect("pieces")
            .iter()
            .find(|piece| piece["kind"] == "card")
            .cloned()
            .expect("the card's piece");
        assert_eq!(
            card,
            serde_json::json!({
                "card_key": "open",
                "kind": "card",
                "node_id": open.to_string(),
                "reason": REASON,
                "tries": 1,
                "failed_at_ms": NOW,
            }),
            "{wire}"
        );
        let mut seen = board.listed(None).await;
        seen.sort();
        assert_eq!(
            seen,
            [
                ("open".to_owned(), FailedPieceKindWire::Card),
                ("open".to_owned(), FailedPieceKindWire::Comment),
            ],
            "the private card and its comment are neither listed nor counted"
        );
        assert!(board.listed(Some("hidden")).await.is_empty());
        assert!(
            board.listed(Some("no-such-card")).await.is_empty(),
            "a card not found reads as a hidden one"
        );
        let put_back = board
            .server
            .run_board_embed_retry(BoardEmbedRetryParams {
                card_key: Some("hidden".to_owned()),
                all: None,
            })
            .await
            .expect("retry");
        assert_eq!(put_back.put_back, 0, "a private card's pieces stay failed");
    }

    #[tokio::test]
    async fn retry_of_one_card_reports_the_count() {
        let board = Board::new().await;
        let a = board.card("a", "todo").await;
        let a_note = board.comment("a-c", &a).await;
        let b = board.card("b", "todo").await;
        board.fail(&[&a, &a_note, &b]).await;

        let put_back = board
            .server
            .run_board_embed_retry(BoardEmbedRetryParams {
                card_key: Some("a".to_owned()),
                all: None,
            })
            .await
            .expect("retry");

        assert_eq!(put_back.put_back, 2);
        assert_eq!(
            board.listed(None).await,
            [("b".to_owned(), FailedPieceKindWire::Card)],
            "only the named card's pieces went back"
        );
        let again = board
            .server
            .run_board_embed_retry(BoardEmbedRetryParams {
                card_key: None,
                all: Some(true),
            })
            .await
            .expect("retry all");
        assert_eq!(again.put_back, 1);
        assert!(board.listed(None).await.is_empty());
    }

    #[tokio::test]
    async fn a_retry_names_one_card_or_all() {
        let board = Board::new().await;
        for params in [
            BoardEmbedRetryParams::default(),
            BoardEmbedRetryParams {
                card_key: None,
                all: Some(false),
            },
            BoardEmbedRetryParams {
                card_key: Some("a".to_owned()),
                all: Some(true),
            },
        ] {
            let err = board
                .server
                .run_board_embed_retry(params)
                .await
                .expect_err("no single target");
            let wire = rmcp::ErrorData::from(err);
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            let data = wire.data.expect("data");
            assert_eq!(data["hylla_error"], "retry-target-invalid");
            assert_eq!(data["field"], "card_key");
        }
    }

    #[tokio::test]
    async fn a_card_pinned_serve_is_refused_the_failed_list() {
        let board = Board::new().await;
        let open = board.card("open", "todo").await;
        board.fail(&[&open]).await;
        let pinned = board.server.clone().with_card_pin(pin());

        let err = pinned
            .run_board_embed_failed(BoardEmbedFailedParams {
                card_key: Some("open".to_owned()),
                limit: None,
            })
            .await
            .expect_err("pinned");

        assert!(
            matches!(err, BoardEmbedFailedToolError::OrchOnly { .. }),
            "{err:?}"
        );
        let wire = rmcp::ErrorData::from(err);
        assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            wire.data.expect("data")["hylla_error"],
            "settings-admin-forbidden"
        );
    }

    #[tokio::test]
    async fn a_card_pinned_serve_is_refused_the_retry() {
        let board = Board::new().await;
        let open = board.card("open", "todo").await;
        board.fail(&[&open]).await;
        let pinned = board.server.clone().with_card_pin(pin());

        for params in [
            BoardEmbedRetryParams {
                card_key: Some("open".to_owned()),
                all: None,
            },
            BoardEmbedRetryParams {
                card_key: None,
                all: Some(true),
            },
        ] {
            let err = pinned
                .run_board_embed_retry(params)
                .await
                .expect_err("pinned");
            assert!(
                matches!(err, BoardEmbedFailedToolError::OrchOnly { .. }),
                "{err:?}"
            );
        }
        assert_eq!(
            board.listed(None).await,
            [("open".to_owned(), FailedPieceKindWire::Card)],
            "nothing went back"
        );
    }
}
