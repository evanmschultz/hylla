//! `hylla_board_name_remove`: the orchestrator takes one session's name off the board through
//! the core's removal, which holds every check and the one write. `hylla_board_agents`: any
//! unpinned session whose limit keeps it reads who runs now under the board's names, through the
//! core's one read, with no terminal and no row's assignment id, state or rank (`AGENTS_DETAIL`).

use hylla_settings::BoardNameRemoveError;
use hylla_work::AgentsDetail;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;
use crate::tools::card::{CardToolError, SIGHT_TRIES, sight_kept_changing};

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

/// What `hylla_board_agents` gives every caller beyond names, records and cards: nothing more.
///
/// A serve cannot read which tools its caller's limit keeps: the gate in front of it holds the
/// limit and passes nothing of it on. So the tool gives no field a limit keeps for one tool: the
/// terminal is `hylla_terminal_list`'s, and a row's assignment id, state and rank are
/// `hylla_board_queue`'s. A caller that may read them reads them there.
const AGENTS_DETAIL: AgentsDetail = AgentsDetail {
    terminal: false,
    rows: false,
};

/// `hylla_board_agents` input; it takes none.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardAgentsParams {}

/// Who runs now, as the core reads it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardAgentsOutput {
    /// Each agent running now, by its current name, sorted by name.
    pub running: Vec<AgentRunningDto>,
    /// Said when a lock could not be read: the list may then miss an agent.
    pub unread: Option<String>,
    /// Whether the board declares a queue; when it does not, no entry has a row.
    pub queue_declared: bool,
    /// Why an agent pinned to a card is never listed.
    pub pinned: String,
    /// The fields this answer leaves out of every entry, because this serve's caller may not
    /// read them here: `agent.terminal`, then `work.assignment_id`, `work.state` and
    /// `work.rank`. A field named here is null in every entry; a null `work` still means no
    /// row.
    pub withheld: Vec<String>,
}

/// One agent running now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AgentRunningDto {
    /// Its current board name.
    pub name: String,
    /// The agent record that holds the name, when one does.
    pub agent: Option<AgentHoldingDto>,
    /// The queue row it is on now, when it is on one you may see.
    pub work: Option<RowHeldDto>,
}

/// The agent record that holds a running name.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AgentHoldingDto {
    /// The agent's short id.
    pub short_id: String,
    /// Its agent type's name, or the type's id when no such type is stored now.
    pub type_name: String,
    /// Where the record stands: starting, living, ended or lost.
    pub state: String,
    /// The core's session string for its terminal; null when it has none, or when `withheld`
    /// names `agent.terminal`.
    pub terminal: Option<String>,
}

/// The queue row an agent is on now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RowHeldDto {
    /// The assignment's id; null when `withheld` names `work.assignment_id`.
    pub assignment_id: Option<String>,
    /// The key of the card the row is on.
    pub card_key: String,
    /// That card's title.
    pub card_title: String,
    /// Which duty, where the card holds several.
    pub duty: Option<String>,
    /// Its state, a word the board's queue declares; null when `withheld` names `work.state`.
    pub state: Option<String>,
    /// Its place in the queue, lowest first; null when it has none, or when `withheld` names
    /// `work.rank`.
    pub rank: Option<u32>,
}

impl HyllaServer {
    /// Who runs now, through the core's read, under this serve's sight, with only what
    /// [`AGENTS_DETAIL`] gives. Writes nothing and claims no name.
    pub(crate) async fn run_board_agents(&self) -> Result<BoardAgentsOutput, CardToolError> {
        self.board_agents_after_sight(|| async {}).await
    }

    /// [`run_board_agents`](Self::run_board_agents), with `between` run in each try, after
    /// its read of the caller's sight and before the rows it judges are read: where a column
    /// can turn private unseen by that sight. The rows go out only when the sight read after
    /// them is the same, so a column turned private in between hands nothing of its cards over.
    pub(super) async fn board_agents_after_sight<F, Fut>(
        &self,
        between: F,
    ) -> Result<BoardAgentsOutput, CardToolError>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        const TOOL: &str = "hylla_board_agents";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let settings = self
            .settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool: TOOL })?;
        for _ in 0..SIGHT_TRIES {
            let sight = self.sight(TOOL).await?;
            between().await;
            let read = hylla_work::agents_running(
                work,
                settings,
                &sight,
                AGENTS_DETAIL,
                hylla_work::send_locks(self.board_sessions_dir.as_deref()),
            )
            .await
            .map_err(|source| CardToolError::agents_running(TOOL, source))?;
            if self.sight(TOOL).await? == sight {
                return Ok(agents_output(read));
            }
        }
        Err(sight_kept_changing(TOOL))
    }
}

/// The list as the tool answers it, from a read whose sight stood.
fn agents_output(read: hylla_work::AgentsRunning) -> BoardAgentsOutput {
    BoardAgentsOutput {
        running: read
            .running
            .into_iter()
            .map(|running| AgentRunningDto {
                name: running.name,
                agent: running.agent.map(|agent| AgentHoldingDto {
                    short_id: agent.short_id,
                    type_name: agent.type_name,
                    state: agent.state.as_str().to_owned(),
                    terminal: agent.terminal,
                }),
                work: running.work.map(|row| RowHeldDto {
                    assignment_id: row.assignment.map(|id| id.as_str().to_owned()),
                    card_key: row.card_key,
                    card_title: row.card_title,
                    duty: row.duty,
                    state: row.state,
                    rank: row.rank,
                }),
            })
            .collect(),
        unread: read
            .unread
            .map(|_| hylla_work::AGENTS_UNREAD_NOTE.to_owned()),
        queue_declared: read.queue_declared,
        pinned: hylla_work::PINNED_NOT_LISTED.to_owned(),
        withheld: read
            .detail
            .withheld()
            .into_iter()
            .map(str::to_owned)
            .collect(),
    }
}

#[tool_router(router = board_name_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Who runs now.
    #[tool(
        name = "hylla_board_agents",
        description = "Lists the agents running now, sorted by name, and writes nothing. An agent is listed while a running program holds its board name's lock, under any name it goes by. A record alone, an agent that ran and runs no more, and a name that never ran here are not listed, and no one is shown as gone. An agent pinned to a card takes no lock, so it is never listed; it is reached on its card, as pinned says. Each entry gives the name, the agent record that holds it (short_id, type_name, state) when one does, and the queue row it is on now (card_key, card_title, duty), as the queue's read of the next work answers it for that name. A row on a card you may not see is not named. No caller gets terminal, or a row's assignment_id, state or rank, here: withheld names those four, which are null in every entry. The queue's holders read rows with hylla_board_queue, and your own row is whole in the read of your next work. The person's command line gives every field. When a lock cannot be read, unread says the list may be short. A serve pinned to a card is refused."
    )]
    async fn hylla_board_agents_tool(
        &self,
        Parameters(_params): Parameters<BoardAgentsParams>,
    ) -> Result<Json<BoardAgentsOutput>, rmcp::ErrorData> {
        self.run_board_agents()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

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

    /// The wire code a board tool's refusal carries.
    fn card_code(err: CardToolError) -> Option<String> {
        rmcp::ErrorData::from(err)
            .data
            .and_then(|d| d["hylla_error"].as_str().map(str::to_owned))
    }

    /// It fails when a serve with no work graph answers a list, so a read it cannot make looks
    /// like nobody running.
    #[tokio::test]
    async fn the_agents_list_needs_a_work_graph() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let err = server()
            .await
            .with_settings(settings)
            .run_board_agents()
            .await
            .expect_err("no work graph");
        assert_eq!(card_code(err).as_deref(), Some("work-not-configured"));
    }

    /// It fails when the handler itself lets a serve pinned to a card read who runs, so a
    /// route past the dispatcher's own check names other cards to it. No work graph is wired,
    /// so only the pin check answers this refusal.
    #[tokio::test]
    async fn the_agents_list_is_refused_to_a_pinned_serve() {
        let pin = crate::tools::card::CardPin::from_optional_parts(
            Some("work".into()),
            Some("agent-a".into()),
        )
        .expect("pin")
        .expect("bound");
        let err = server()
            .await
            .with_card_pin(pin)
            .run_board_agents()
            .await
            .expect_err("pinned");
        assert!(
            matches!(
                err,
                CardToolError::OrchOnly {
                    tool: "hylla_board_agents",
                    ..
                }
            ),
            "{err:?}"
        );
        assert_eq!(card_code(err).as_deref(), Some("settings-admin-forbidden"));
    }

    /// A work graph in `dir`, with the shipped storage and limits.
    #[cfg(target_os = "macos")]
    async fn work_graph(dir: &std::path::Path) -> hylla_work::WorkGraph {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("storage definition"),
        );
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                .expect("limits definition"),
        );
        let path = camino::Utf8PathBuf::from_path_buf(dir.join("work.db")).expect("utf8");
        hylla_work::WorkGraph::open_at(&path, &cascade)
            .await
            .expect("work.db")
    }

    /// It fails when the tool does not reach the core's read through this serve's sessions
    /// folder: a held name is not listed, a name nobody runs under is, or the pinned line is
    /// missing; or when a serve bound to no name is given a terminal or a row's standing.
    /// Red: in `AGENTS_DETAIL`, `rows: false` becomes `rows: true`.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn the_agents_list_reads_this_serves_locks() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        for name in ["b-live", "b-idle"] {
            settings
                .board_identity_bind(name, &format!("u-{name}"))
                .await
                .expect("bound");
        }
        let sessions = tempfile::tempdir().expect("sessions");
        let _live = hylla_settings::claim_board_name(sessions.path(), "b-live").expect("held");
        let data = tempfile::tempdir().expect("data");
        let listed = server()
            .await
            .with_settings(settings)
            .with_work(work_graph(data.path()).await)
            .with_board_sessions_dir(sessions.path().to_owned())
            .run_board_agents()
            .await
            .expect("listed");
        let names: Vec<&str> = listed.running.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["b-live"], "{listed:?}");
        assert_eq!(listed.unread, None);
        assert_eq!(listed.pinned, hylla_work::PINNED_NOT_LISTED);
        assert_eq!(
            listed.withheld,
            [
                "agent.terminal",
                "work.assignment_id",
                "work.state",
                "work.rank"
            ],
            "no caller of the tool reads these"
        );
    }

    /// A serve bound under `name`, holding its live lock in `sessions`.
    #[cfg(target_os = "macos")]
    fn bound(sessions: &std::path::Path, name: &str) -> crate::board_channel::BoardChannel {
        crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            hylla_work::Author::new(name).expect("author"),
            None,
        )
        .holding(hylla_settings::claim_board_name(sessions, name).expect("claim"))
    }

    /// It fails when a serve that holds the queue is given a row's assignment id, state or rank,
    /// or a terminal: the serve cannot read its caller's limit, so a session behind a limit that
    /// keeps no `hylla_board_queue`, bound under a name the queue's `holds_by` matches, would read
    /// another row's standing. The control proves this serve is the queue's holder.
    /// Red: put the holder check back: in `run_board_agents`, pass
    /// `AgentsDetail { terminal: false, rows: true }` when
    /// `channel.serve_is_holder(&names, &queue)` holds.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn the_queues_holder_reads_no_rows_standing_here() {
        let dir = tempfile::tempdir().expect("fixture");
        let sessions = dir.path().join("board-sessions");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings.seed_default_board_queue().await.expect("queue");
        let names = settings.board_names().await.expect("names");
        let holder = hylla_settings::shipped_board_queue()
            .expect("the seed")
            .escalation_name(&names);
        settings
            .board_identity_bind(&holder, "u-holder")
            .await
            .expect("bound");
        let queue = settings
            .board_queue()
            .await
            .expect("read")
            .expect("declared");
        let channel = bound(&sessions, &holder);
        assert!(
            channel.serve_is_holder(&names, &queue),
            "control: this serve holds the queue"
        );
        let listed = server()
            .await
            .with_settings(settings)
            .with_work(work_graph(dir.path()).await)
            .with_board_sessions_dir(sessions)
            .with_board_channel(channel)
            .run_board_agents()
            .await
            .expect("listed");
        let names: Vec<&str> = listed.running.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(
            names,
            [holder.as_str()],
            "control: the holder is listed: {listed:?}"
        );
        assert!(listed.queue_declared, "{listed:?}");
        assert_eq!(
            listed.withheld,
            [
                "agent.terminal",
                "work.assignment_id",
                "work.state",
                "work.rank"
            ],
            "{listed:?}"
        );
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
