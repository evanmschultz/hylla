//! `hylla_board_name_remove`: the orchestrator takes one session's name off the board through
//! the core's removal, which holds every check and the one write.

use hylla_settings::BoardNameRemoveError;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Why a name was not taken off the board. Nothing was removed on any of these.
#[derive(Debug, thiserror::Error)]
pub(crate) enum BoardNameToolError {
    #[error(
        "this serve has no settings store or no board sessions folder, so it cannot take a \
         name off the board"
    )]
    NotConfigured { name: String },
    #[error(
        "`hylla_board_name_remove` is orchestrator-only; this serve is pinned to card `{pinned}`"
    )]
    Pinned { name: String, pinned: String },
    #[error(transparent)]
    Removal(#[from] BoardNameRemoveError),
}

impl BoardNameToolError {
    fn code(&self) -> &'static str {
        match self {
            Self::NotConfigured { .. } => "board-names-not-configured",
            Self::Pinned { .. } => crate::tools::card::BOARD_WRITE_FORBIDDEN,
            Self::Removal(refused) => match refused {
                BoardNameRemoveError::InvalidName { .. } => "name-invalid",
                BoardNameRemoveError::NotOnBoard { .. } => "name-not-on-board",
                BoardNameRemoveError::Alias { .. } => "name-is-alias",
                BoardNameRemoveError::AliasTarget { .. } => "name-has-aliases",
                BoardNameRemoveError::Person { .. } => "name-is-the-persons",
                BoardNameRemoveError::Held { .. } => "name-held",
                BoardNameRemoveError::HeldByAgent { .. } => "name-held-by-agent",
                BoardNameRemoveError::NamesChanging { .. } => "names-changing",
                BoardNameRemoveError::Store { .. } | BoardNameRemoveError::Io { .. } => {
                    "settings-failed"
                }
            },
        }
    }

    /// The name the call gave, or the one the store or lock failure names.
    fn name(&self) -> Option<&str> {
        match self {
            Self::NotConfigured { name } | Self::Pinned { name, .. } => Some(name.as_str()),
            Self::Removal(refused) => match refused {
                BoardNameRemoveError::InvalidName { name }
                | BoardNameRemoveError::NotOnBoard { name }
                | BoardNameRemoveError::Alias { name, .. }
                | BoardNameRemoveError::AliasTarget { name, .. }
                | BoardNameRemoveError::Person { name }
                | BoardNameRemoveError::Held { name, .. }
                | BoardNameRemoveError::HeldByAgent { name, .. }
                | BoardNameRemoveError::Store { name, .. } => Some(name.as_str()),
                BoardNameRemoveError::NamesChanging { .. } | BoardNameRemoveError::Io { .. } => {
                    None
                }
            },
        }
    }

    /// Whether the store, the lock files or this serve's wiring failed, rather than the call
    /// naming a name this removal does not take off.
    fn is_internal(&self) -> bool {
        matches!(
            self,
            Self::NotConfigured { .. }
                | Self::Removal(
                    BoardNameRemoveError::Store { .. } | BoardNameRemoveError::Io { .. }
                )
        )
    }
}

impl From<BoardNameToolError> for rmcp::ErrorData {
    fn from(err: BoardNameToolError) -> Self {
        let data = Some(serde_json::json!({ "hylla_error": err.code(), "name": err.name() }));
        let message = err.to_string();
        if err.is_internal() {
            rmcp::ErrorData::internal_error(message, data)
        } else {
            rmcp::ErrorData::invalid_params(message, data)
        }
    }
}

/// Takes one session's name off the board.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardNameRemoveParams {
    /// The session's name, as it is bound on the board.
    pub name: String,
}

/// The session taken off the board.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardNameRemoveOutput {
    /// The name taken off.
    pub name: String,
    /// The id it was bound under; what it wrote keeps this id.
    pub id: String,
}

impl HyllaServer {
    pub(crate) async fn run_board_name_remove(
        &self,
        params: BoardNameRemoveParams,
    ) -> Result<BoardNameRemoveOutput, BoardNameToolError> {
        if let Some(pin) = self.card_pin() {
            return Err(BoardNameToolError::Pinned {
                name: params.name,
                pinned: pin.card_id().to_owned(),
            });
        }
        let found = (self.settings.as_ref(), self.board_sessions_dir.as_deref());
        let (Some(settings), Some(dir)) = found else {
            return Err(BoardNameToolError::NotConfigured { name: params.name });
        };
        let removed = hylla_settings::remove_board_name(settings, dir, &params.name).await?;
        Ok(BoardNameRemoveOutput {
            name: removed.name,
            id: removed.uuid,
        })
    }
}

#[tool_router(router = board_name_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Takes one session's name off the board.
    #[tool(
        name = "hylla_board_name_remove",
        description = "Orch-only: takes one session's name off the board. It is then offered to no picker, and a new message to it is refused: as an unknown name, or, on a card the session wrote on or while the name is a declared default recipient, as a session not running now, unless Hylla cannot read who runs: then it is stored and the writer is told. Refused while a living session or an agent Hylla started holds it, for a name not on the board, for an alias, for a name aliases stand for, and for the person's name. What the session wrote keeps its text."
    )]
    async fn hylla_board_name_remove_tool(
        &self,
        Parameters(params): Parameters<BoardNameRemoveParams>,
    ) -> Result<Json<BoardNameRemoveOutput>, rmcp::ErrorData> {
        self.run_board_name_remove(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_settings::SettingsDb;
    use hylla_storage_sqlite::SqliteStorage;

    use super::*;
    use crate::ScopeBinding;

    async fn server() -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
    }

    /// The wire code a refusal carries.
    fn code(err: BoardNameToolError) -> Option<String> {
        rmcp::ErrorData::from(err)
            .data
            .and_then(|d| d["hylla_error"].as_str().map(str::to_owned))
    }

    /// It fails when a serve with no settings store or no sessions folder answers anything
    /// but its own refusal, so a removal it cannot make looks made.
    #[tokio::test]
    async fn a_serve_with_nowhere_to_remove_from_refuses_by_name() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let sessions = tempfile::tempdir().expect("sessions");
        for server in [
            server().await,
            server().await.with_settings(settings.clone()),
            server()
                .await
                .with_board_sessions_dir(sessions.path().to_owned()),
        ] {
            let err = server
                .run_board_name_remove(BoardNameRemoveParams {
                    name: "test1".to_owned(),
                })
                .await
                .expect_err("nowhere to remove from");
            assert_eq!(code(err).as_deref(), Some("board-names-not-configured"));
        }
    }

    /// It fails when the tool does not reach the core's removal: a bound name is not taken
    /// off, or a second call is not refused as not on the board.
    #[tokio::test]
    async fn the_tool_takes_a_name_off_and_refuses_it_after() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .board_identity_bind("test1", "u-test1")
            .await
            .expect("bound");
        let sessions = tempfile::tempdir().expect("sessions");
        let server = server()
            .await
            .with_settings(settings.clone())
            .with_board_sessions_dir(sessions.path().to_owned());
        let params = || BoardNameRemoveParams {
            name: "test1".to_owned(),
        };
        let removed = server
            .run_board_name_remove(params())
            .await
            .expect("taken off");
        assert_eq!(
            (removed.name.as_str(), removed.id.as_str()),
            ("test1", "u-test1")
        );
        assert!(
            settings
                .board_identity("test1")
                .await
                .expect("read")
                .is_none()
        );
        let again = server
            .run_board_name_remove(params())
            .await
            .expect_err("gone");
        assert_eq!(code(again).as_deref(), Some("name-not-on-board"));
    }

    /// It fails when a refusal maps to another code, or a caller's refusal is reported as
    /// the serve's own failure.
    #[test]
    fn each_refusal_has_its_code() {
        let name = || "test1".to_owned();
        for (refused, want, internal) in [
            (
                BoardNameRemoveError::InvalidName { name: name() },
                "name-invalid",
                false,
            ),
            (
                BoardNameRemoveError::NotOnBoard { name: name() },
                "name-not-on-board",
                false,
            ),
            (
                BoardNameRemoveError::Alias {
                    name: name(),
                    of: "orch".to_owned(),
                },
                "name-is-alias",
                false,
            ),
            (
                BoardNameRemoveError::AliasTarget {
                    name: name(),
                    aliases: vec!["old".to_owned()],
                },
                "name-has-aliases",
                false,
            ),
            (
                BoardNameRemoveError::Person { name: name() },
                "name-is-the-persons",
                false,
            ),
            (
                BoardNameRemoveError::Held {
                    name: name(),
                    holder: None,
                },
                "name-held",
                false,
            ),
            (
                BoardNameRemoveError::HeldByAgent {
                    name: name(),
                    record_name: name(),
                    short_id: "aaaaaa".to_owned(),
                },
                "name-held-by-agent",
                false,
            ),
            (
                BoardNameRemoveError::NamesChanging {
                    path: "/x/names-changing.gate".into(),
                },
                "names-changing",
                false,
            ),
            (
                BoardNameRemoveError::Store {
                    name: name(),
                    source: Box::new(hylla_settings::SettingsError::CorruptRow("x".to_owned())),
                },
                "settings-failed",
                true,
            ),
            (
                BoardNameRemoveError::Io {
                    op: "check",
                    path: "/x".into(),
                    source: std::io::Error::other("moved"),
                },
                "settings-failed",
                true,
            ),
        ] {
            let err = BoardNameToolError::from(refused);
            assert_eq!((err.code(), err.is_internal()), (want, internal), "{err}");
        }
    }
}
