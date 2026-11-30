//! `hylla_terminal_{list,close}` and `hylla_agent_launch` — the view of the desktop's
//! terminals, ending one, and launching an agent in a new one. Every terminal is the desktop's;
//! the desktop's Settings and the phone list and close the same ones, by the same number, through
//! the same daemon.
//!
//! A launch is asked of the core that daemon hosts, which looks up the type, opens the tab and
//! starts the agent. This serve only decides who may ask, and says what came back.

use std::path::PathBuf;
use std::time::Duration;

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// The daemon holding the terminals of the data root this serve runs on.
#[derive(Debug, Clone)]
pub(crate) struct TerminalService {
    pub(crate) socket: PathBuf,
    /// Each exchange with the daemon, as `terminal_sessions.connect_timeout_ms`
    /// declares it.
    pub(crate) timeout: Duration,
    /// How long a closed terminal's processes have after its hang-up, as
    /// `terminal_sessions.close_grace_ms` declares it.
    pub(crate) close_grace: Duration,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum TerminalToolError {
    #[error(
        "this serve has no terminal service: settings.db declares no `terminal_sessions` \
         bounds, so it cannot reach the desktop's terminals"
    )]
    NotConfigured,
    #[error("there is no terminal {0}; hylla_terminal_list shows which are running")]
    NoSuchTerminal(u32),
    #[error("the terminal service on {socket}: {message}")]
    Service { socket: String, message: String },
    #[error("terminals are held by the terminal service, which runs on macOS and Linux only")]
    #[cfg_attr(unix, allow(dead_code))]
    Unsupported,
}

impl From<TerminalToolError> for rmcp::ErrorData {
    fn from(err: TerminalToolError) -> Self {
        let code = match &err {
            TerminalToolError::NotConfigured => "terminal-service-not-configured",
            TerminalToolError::NoSuchTerminal(_) => "no-such-terminal",
            TerminalToolError::Service { .. } => "terminal-service-failed",
            TerminalToolError::Unsupported => "terminal-service-unsupported",
        };
        let message = err.to_string();
        match err {
            TerminalToolError::NoSuchTerminal(id) => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({ "hylla_error": code, "id": id.to_string() })),
            ),
            _ => rmcp::ErrorData::internal_error(
                message,
                Some(serde_json::json!({ "hylla_error": code })),
            ),
        }
    }
}

/// Lists the desktop's terminals.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerminalListParams {}

/// One terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TerminalDto {
    /// The number the desktop, the phone and `hylla_terminal_close` use.
    pub id: u32,
    /// The shell's process id.
    pub pid: u32,
    /// The person's own name for it, when they gave one.
    pub name: Option<String>,
    /// The program in its foreground now, as typed: the shell at a prompt.
    /// Absent once the shell has ended.
    pub command: Option<String>,
    /// The folder that program is in now.
    pub folder: Option<String>,
    /// The program and arguments the terminal started.
    pub started_as: Vec<String>,
    /// How long ago it started, in seconds.
    pub age_secs: Option<u64>,
    /// How long since it last printed anything, in seconds.
    pub idle_secs: Option<u64>,
    /// The exit code of a shell that has ended and is kept until closed.
    pub ended: Option<i32>,
}

/// A session the daemon holds that the desktop app did not name. Listed so
/// nothing the service runs is hidden; it cannot be closed by number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct OtherSessionDto {
    pub session: String,
    pub pid: u32,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TerminalListOutput {
    /// The terminal service: its socket, one per data root, so two Hylla apps
    /// on one machine never list each other's terminals.
    pub service: String,
    /// False when no service is running on that socket, so there are no
    /// terminals: none ever ran, or the one that ran stopped and its
    /// terminals ended with it.
    pub service_running: bool,
    pub terminals: Vec<TerminalDto>,
    pub other_sessions: Vec<OtherSessionDto>,
}

/// Ends one of the desktop's terminals.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerminalCloseParams {
    /// The terminal's number, as `hylla_terminal_list` gives it.
    pub id: u32,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TerminalCloseOutput {
    pub id: u32,
    /// What happened, in plain words.
    pub said: String,
    /// The shell that was hung up, when it was still running.
    pub hung_up_pid: Option<u32>,
}

/// The wire name of the launch tool.
pub const LAUNCH_TOOL: &str = "hylla_agent_launch";

/// Launches an agent of a type in a new tab of the desktop. No `Debug`: the prompt must never
/// reach a log line or an error's words. rmcp's own records hold the arguments whole, so the CLI
/// host holds rmcp at INFO whatever RUST_LOG declares (`RMCP_HELD` in `hylla-cli`'s host).
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentLaunchParams {
    /// The agent type's name, as the desktop's Settings shows it.
    #[serde(rename = "type")]
    pub agent_type: String,
    /// The board name the new agent is known by. It must be free.
    pub name: String,
    /// What the agent is told first.
    pub prompt: String,
    /// The absolute folder the agent starts in.
    pub folder: String,
    /// The space the tab opens in. Left out, the core picks its default.
    #[serde(default)]
    pub space: Option<String>,
    /// The stored start profile this launch uses in place of its type's own. Left out, the
    /// type's own. This and every change below are this launch's alone: the core checks each,
    /// applies it to the start line, checks the whole line again, and keeps the call on the
    /// agent's record.
    #[serde(default)]
    pub profile: Option<String>,
    /// The model that fills the line's `{model}` slot, before the profile's and the type's.
    #[serde(default)]
    pub model: Option<String>,
    /// `NAME=VALUE` words set in the line's before text.
    #[serde(default)]
    pub set: Vec<String>,
    /// Names taken out of the line's before text.
    #[serde(default)]
    pub unset: Vec<String>,
    /// `<place>=<component>`: a stored component in place of the one at that place, places
    /// counted from one in the profile's order.
    #[serde(default, rename = "use")]
    pub uses: Vec<String>,
    /// `<place>.<word>=<text>`: one word of the component at that place, as literal text.
    #[serde(default, rename = "word")]
    pub words: Vec<String>,
    /// `<place>=<component>`: a stored component put in before that place.
    #[serde(default, rename = "add")]
    pub adds: Vec<String>,
    /// `<place>`: a place taken out of the line.
    #[serde(default, rename = "drop")]
    pub drops: Vec<String>,
}

/// An agent whose launch line was typed into its new tab.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AgentLaunchOutput {
    /// The agent's short id.
    pub short_id: String,
    /// The board name it is known by.
    pub name: String,
    /// The terminal session that holds its tab.
    pub session: String,
    /// The tab's number, as `hylla_terminal_list` gives it, when the session is a desktop one.
    pub terminal: Option<u32>,
    /// What happened, in plain words.
    pub said: String,
    /// Set when the launch was allowed by the board name this serve holds and not by an agent
    /// type's limit: the stopgap's code, what allowed the launch, and the card that holds its
    /// owner, its question and its removal.
    pub stopgap: Option<String>,
}

/// The code of the stopgap that lets a serve started by hand launch by the name it holds.
const LAUNCH_BY_HELD_NAME: &str = "launch-by-held-name";

/// The card that holds the stopgap's owner, the developer's ruling and what removes it.
const LAUNCH_BY_HELD_NAME_CARD: &str = "stopgap-a-hand-started-session-may-launch-agents-by-the-board-name-it-holds-remove-when-every-session-has-its-type-2026-11-24";

/// What a caller is told each time [`LAUNCH_BY_HELD_NAME`] allowed its launch.
fn held_name_stopgap(holder: &str) -> String {
    format!(
        "{LAUNCH_BY_HELD_NAME}: this launch was allowed by the board name `{holder}` this \
         session holds (queue setting holds_by), not by an agent type's limit. A stopgap; its \
         owner, the ruling and its removal are on card {LAUNCH_BY_HELD_NAME_CARD}."
    )
}

/// Why a launch started nothing, or may have started an agent no answer named.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AgentLaunchToolError {
    /// A serve with no minted limit that is no holder of the queue: `holders` is what the
    /// queue's `holds_by` matches.
    #[error(
        "only a serve that holds, by its live lock, a board name matching holds_by ({holders}) \
         may launch an agent. Nothing was started"
    )]
    NotTheHolder { holders: String },
    /// No queue is declared, so no name may launch.
    #[error(
        "no board queue is declared, so no board name may launch an agent from a serve started \
         by hand. Nothing was started"
    )]
    NoHolder,
    /// No `settings.db` is wired, so who may launch cannot be read.
    #[error("this serve has no settings.db, so it cannot read who may launch. Nothing was started")]
    NoSettings,
    /// `settings.db` could not be read.
    #[error("who may launch could not be read from settings.db: {0}. Nothing was started")]
    Settings(hylla_settings::SettingsError),
    #[error(transparent)]
    Terminal(#[from] TerminalToolError),
    /// The core started nothing, and says why under `code`.
    #[error("{words}")]
    Refused { code: String, words: String },
    /// The launch failed after its record was saved, and was taken back as far as the two flags
    /// say.
    #[error("{words}")]
    Undone {
        code: String,
        words: String,
        short_id: String,
        record_removed: bool,
        prompt_file_removed: bool,
    },
    /// The ask reached the core and no answer says whether the agent started.
    #[error(
        "the launch of {name} may have started: hylla_terminal_list shows a terminal named {name} \
         if it did. Do not launch again under a new name"
    )]
    Unknown {
        name: String,
        short_id: Option<String>,
        session: Option<String>,
        /// What allowed the ask, when the held board name did: the agent may be running.
        stopgap: Option<String>,
    },
    /// The terminal service is too old to read a launch ask.
    #[error("the terminal service is too old to launch an agent; nothing was started: {0}")]
    TooOld(String),
    /// The ask never reached the terminal service whole.
    #[error("{0}")]
    NotSent(String),
}

/// What a launch refusal not of the core's own is coded.
const LAUNCH_NOT_ALLOWED: &str = "launch-not-allowed";

impl From<AgentLaunchToolError> for rmcp::ErrorData {
    fn from(err: AgentLaunchToolError) -> Self {
        let message = err.to_string();
        let tagged = |code: &str| serde_json::json!({ "hylla_error": code });
        match err {
            AgentLaunchToolError::NotTheHolder { .. }
            | AgentLaunchToolError::NoHolder
            | AgentLaunchToolError::NoSettings => {
                rmcp::ErrorData::invalid_params(message, Some(tagged(LAUNCH_NOT_ALLOWED)))
            }
            AgentLaunchToolError::Settings(_) => {
                rmcp::ErrorData::internal_error(message, Some(tagged("launch-check-failed")))
            }
            AgentLaunchToolError::Terminal(terminal) => terminal.into(),
            AgentLaunchToolError::Refused { code, .. } => {
                rmcp::ErrorData::invalid_params(message, Some(tagged(&code)))
            }
            AgentLaunchToolError::Undone {
                code,
                short_id,
                record_removed,
                prompt_file_removed,
                ..
            } => rmcp::ErrorData::internal_error(
                message,
                Some(serde_json::json!({
                    "hylla_error": code,
                    "short_id": short_id,
                    "record_removed": record_removed,
                    "prompt_file_removed": prompt_file_removed,
                })),
            ),
            AgentLaunchToolError::Unknown {
                name,
                short_id,
                session,
                stopgap,
            } => rmcp::ErrorData::internal_error(
                message,
                Some(serde_json::json!({
                    "hylla_error": "launch-unknown",
                    "name": name,
                    "short_id": short_id,
                    "session": session,
                    "stopgap": stopgap,
                })),
            ),
            AgentLaunchToolError::TooOld(_) => rmcp::ErrorData::internal_error(
                message,
                Some(tagged("terminal-service-unsupported")),
            ),
            AgentLaunchToolError::NotSent(_) => {
                rmcp::ErrorData::internal_error(message, Some(tagged("terminal-service-failed")))
            }
        }
    }
}

impl HyllaServer {
    fn terminal_service(&self) -> Result<&TerminalService, TerminalToolError> {
        self.terminals
            .as_ref()
            .ok_or(TerminalToolError::NotConfigured)
    }

    async fn run_terminal_list(
        &self,
        _params: TerminalListParams,
    ) -> Result<TerminalListOutput, TerminalToolError> {
        let service = self.terminal_service()?.clone();
        let socket = service.socket.display().to_string();
        tokio::task::spawn_blocking(move || list(&service))
            .await
            .map_err(|e| TerminalToolError::Service {
                socket,
                message: format!("the listing task failed: {e}"),
            })?
    }

    async fn run_terminal_close(
        &self,
        params: TerminalCloseParams,
    ) -> Result<TerminalCloseOutput, TerminalToolError> {
        let service = self.terminal_service()?.clone();
        let socket = service.socket.display().to_string();
        tokio::task::spawn_blocking(move || close(&service, params.id))
            .await
            .map_err(|e| TerminalToolError::Service {
                socket,
                message: format!("the closing task failed: {e}"),
            })?
    }

    /// Whether this serve may ask for a launch. A minted limit already kept the tool out of every
    /// session it does not grant. A serve started by hand may ask only while it is a holder of
    /// the queue: it speaks as its current name, holds that name by its live lock, and the
    /// queue's `holds_by` matches it. No argument names the asker. That fallback goes once
    /// every session is started from an agent type.
    ///
    /// Answers the held name when that name, and no limit, allowed the launch.
    async fn may_launch(&self) -> Result<Option<String>, AgentLaunchToolError> {
        if self.minted_limit {
            return Ok(None);
        }
        let db = self
            .settings
            .as_ref()
            .ok_or(AgentLaunchToolError::NoSettings)?;
        let queue = db
            .board_queue()
            .await
            .map_err(AgentLaunchToolError::Settings)?
            .ok_or(AgentLaunchToolError::NoHolder)?;
        let names = db
            .board_names()
            .await
            .map_err(AgentLaunchToolError::Settings)?;
        match self
            .board_channel
            .as_ref()
            .filter(|channel| channel.serve_is_holder(&names, &queue))
        {
            Some(channel) => Ok(Some(channel.author().as_str().to_owned())),
            None => Err(AgentLaunchToolError::NotTheHolder {
                holders: queue.holds_by.describe(),
            }),
        }
    }

    async fn run_agent_launch(
        &self,
        params: AgentLaunchParams,
    ) -> Result<AgentLaunchOutput, AgentLaunchToolError> {
        let held_name = self.may_launch().await?;
        let service = self.terminal_service()?.clone();
        // Said before the ask leaves: an ask whose answer is lost may still have started the
        // agent, and what allowed it must be on record either way.
        let stopgap = held_name.map(|holder| {
            let words = held_name_stopgap(&holder);
            tracing::warn!(code = LAUNCH_BY_HELD_NAME, holder = %holder, "{words}");
            words
        });
        let name = params.name.clone();
        let answer = tokio::task::spawn_blocking(move || launch(&service, params))
            .await
            // The task may have ended after the ask was sent whole.
            .unwrap_or(Err(AgentLaunchToolError::Unknown {
                name,
                short_id: None,
                session: None,
                stopgap: None,
            }));
        match answer {
            Ok(mut launched) => {
                launched.stopgap = stopgap;
                Ok(launched)
            }
            Err(AgentLaunchToolError::Unknown {
                name,
                short_id,
                session,
                ..
            }) => Err(AgentLaunchToolError::Unknown {
                name,
                short_id,
                session,
                stopgap,
            }),
            Err(started_nothing) => Err(started_nothing),
        }
    }
}

#[cfg(unix)]
fn service_error(service: &TerminalService, e: hylla_sessions::ClientError) -> TerminalToolError {
    TerminalToolError::Service {
        socket: service.socket.display().to_string(),
        message: e.to_string(),
    }
}

#[cfg(unix)]
fn list(service: &TerminalService) -> Result<TerminalListOutput, TerminalToolError> {
    let (terminals, others) =
        match hylla_sessions::terminals::list(&service.socket, service.timeout) {
            Ok(found) => found,
            // Nothing listens: no terminal has run here since the machine
            // started, and the answer says that rather than an empty list
            // alone.
            Err(hylla_sessions::ClientError::DaemonNotRunning { .. }) => {
                return Ok(TerminalListOutput {
                    service: service.socket.display().to_string(),
                    service_running: false,
                    terminals: Vec::new(),
                    other_sessions: Vec::new(),
                });
            }
            Err(e) => return Err(service_error(service, e)),
        };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let secs_since = |ms: Option<u64>| ms.map(|ms| now.saturating_sub(ms) / 1000);
    Ok(TerminalListOutput {
        service: service.socket.display().to_string(),
        service_running: true,
        terminals: terminals
            .into_iter()
            .map(|t| TerminalDto {
                id: t.id,
                pid: t.listed.pid,
                name: t.listed.name,
                command: t.listed.command,
                folder: t.listed.folder,
                started_as: t.listed.argv,
                age_secs: secs_since(t.listed.started_ms),
                idle_secs: secs_since(t.listed.output_ms),
                ended: t
                    .listed
                    .exited
                    .map(|e| e.code.or(e.signal.map(|signal| 128 + signal)).unwrap_or(-1)),
            })
            .collect(),
        other_sessions: others
            .into_iter()
            .map(|l| OtherSessionDto {
                session: l.session,
                pid: l.pid,
            })
            .collect(),
    })
}

#[cfg(unix)]
fn close(service: &TerminalService, id: u32) -> Result<TerminalCloseOutput, TerminalToolError> {
    use hylla_sessions::terminals::{CloseError, Closed};
    match hylla_sessions::terminals::close(
        &service.socket,
        id,
        service.close_grace,
        service.timeout,
    ) {
        Ok(Closed::HungUp { pid }) => Ok(TerminalCloseOutput {
            id,
            said: format!(
                "Terminal {id} was hung up: its shell (pid {pid}) and everything running in it \
                 got SIGHUP, as when its window closes, and whatever ignores that is killed \
                 {} ms later. It leaves the list once the shell exits.",
                service.close_grace.as_millis()
            ),
            hung_up_pid: Some(pid),
        }),
        Ok(Closed::Forgotten) => Ok(TerminalCloseOutput {
            id,
            said: format!("Terminal {id} had already ended; it is gone from the list."),
            hung_up_pid: None,
        }),
        Err(CloseError::NoSuchTerminal(id)) => Err(TerminalToolError::NoSuchTerminal(id)),
        // No service, no terminals: there is no terminal `id` to close.
        Err(CloseError::Client(hylla_sessions::ClientError::DaemonNotRunning { .. })) => {
            Err(TerminalToolError::NoSuchTerminal(id))
        }
        Err(CloseError::Client(e)) => Err(service_error(service, e)),
    }
}

/// Asks the core for the launch, once: an ask sent twice could start two agents.
#[cfg(unix)]
fn launch(
    service: &TerminalService,
    params: AgentLaunchParams,
) -> Result<AgentLaunchOutput, AgentLaunchToolError> {
    use hylla_sessions::{AgentLaunchAnswer, AgentLaunchAsk, AgentLaunchError};
    let AgentLaunchParams {
        agent_type,
        name,
        prompt,
        folder,
        space,
        profile,
        model,
        set,
        unset,
        uses,
        words,
        adds,
        drops,
    } = params;
    let ask = AgentLaunchAsk {
        agent_type,
        name: name.clone(),
        prompt,
        folder,
        space,
        profile,
        model,
        set,
        unset,
        uses,
        words,
        adds,
        drops,
    };
    match hylla_sessions::agent_launch(&service.socket, &ask, service.timeout) {
        Ok(AgentLaunchAnswer::Typed {
            short_id,
            name,
            session,
            terminal,
            words,
        }) => Ok(AgentLaunchOutput {
            short_id,
            name,
            session,
            terminal,
            said: words,
            stopgap: None,
        }),
        Ok(AgentLaunchAnswer::Unknown {
            short_id, session, ..
        }) => Err(AgentLaunchToolError::Unknown {
            name,
            short_id: Some(short_id),
            session: Some(session),
            stopgap: None,
        }),
        Ok(AgentLaunchAnswer::Refused { code, words }) => {
            Err(AgentLaunchToolError::Refused { code, words })
        }
        Ok(AgentLaunchAnswer::Undone {
            code,
            words,
            short_id,
            record_removed,
            prompt_file_removed,
        }) => Err(AgentLaunchToolError::Undone {
            code,
            words,
            short_id,
            record_removed,
            prompt_file_removed,
        }),
        Err(AgentLaunchError::MayHaveStarted(_)) => Err(AgentLaunchToolError::Unknown {
            name,
            short_id: None,
            session: None,
            stopgap: None,
        }),
        Err(AgentLaunchError::TooOld(why)) => Err(AgentLaunchToolError::TooOld(why)),
        Err(unsent @ AgentLaunchError::NotSent(_)) => {
            Err(AgentLaunchToolError::NotSent(unsent.to_string()))
        }
    }
}

#[cfg(not(unix))]
fn list(_service: &TerminalService) -> Result<TerminalListOutput, TerminalToolError> {
    Err(TerminalToolError::Unsupported)
}

#[cfg(not(unix))]
fn close(_service: &TerminalService, _id: u32) -> Result<TerminalCloseOutput, TerminalToolError> {
    Err(TerminalToolError::Unsupported)
}

#[cfg(not(unix))]
fn launch(
    _service: &TerminalService,
    _params: AgentLaunchParams,
) -> Result<AgentLaunchOutput, AgentLaunchToolError> {
    Err(TerminalToolError::Unsupported.into())
}

#[tool_router(router = terminal_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Lists the desktop's terminals.
    #[tool(
        name = "hylla_terminal_list",
        description = "Orch-only: lists the desktop's terminals: number, name, the program in \
                       the foreground and its folder, age, idle time and whether it ended."
    )]
    async fn hylla_terminal_list_tool(
        &self,
        Parameters(params): Parameters<TerminalListParams>,
    ) -> Result<Json<TerminalListOutput>, rmcp::ErrorData> {
        self.run_terminal_list(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Ends one of the desktop's terminals.
    #[tool(
        name = "hylla_terminal_close",
        description = "Orch-only: ends one of the desktop's terminals by its number. Its shell \
                       and everything running in it are hung up, as when its window closes, \
                       and whatever ignores the hang-up (a nohup job) is killed after the \
                       declared grace; unsaved work in it is lost."
    )]
    async fn hylla_terminal_close_tool(
        &self,
        Parameters(params): Parameters<TerminalCloseParams>,
    ) -> Result<Json<TerminalCloseOutput>, rmcp::ErrorData> {
        self.run_terminal_close(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Launches an agent of a type in a new tab.
    #[tool(
        name = "hylla_agent_launch",
        description = "Launches an agent of the named type in a new tab of the desktop, under a \
                       free board name, in an absolute folder, and tells it the prompt first. \
                       Only a serve that holds by its live lock a name the board queue's holds_by matches \
                       may call it. launch-unknown means it may have started: hylla_terminal_list shows \
                       a terminal named for it if it did. Never launch again under a new name. \
                       It may give a start profile, a model, and changes to the start line \
                       (set, unset, use, word, add, drop), each in the form hylla launch takes \
                       it; the core checks each and the whole line, and refuses one that does \
                       not fit with the reason."
    )]
    async fn hylla_agent_launch_tool(
        &self,
        Parameters(params): Parameters<AgentLaunchParams>,
    ) -> Result<Json<AgentLaunchOutput>, rmcp::ErrorData> {
        self.run_agent_launch(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;
    use std::time::Instant;

    use hylla_sessions::{Client, Open};
    use hylla_storage_sqlite::SqliteStorage;

    use super::*;
    use crate::ScopeBinding;

    const TIMEOUT: Duration = Duration::from_secs(5);
    const CLOSE_GRACE: Duration = Duration::from_millis(300);

    /// The real daemon, served from this test process on its own socket.
    fn daemon() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::Builder::new()
            .prefix("ht")
            .tempdir()
            .expect("a socket dir");
        let socket = dir.path().join("s.sock");
        let daemon = hylla_sessions::Daemon::bind(hylla_sessions::Config {
            socket: socket.clone(),
            client_write_timeout: TIMEOUT,
            open_timeout: TIMEOUT,
            input_timeout: TIMEOUT,
            relaunch: None,
        })
        .expect("the daemon binds");
        std::thread::spawn(move || daemon.serve());
        let deadline = Instant::now() + TIMEOUT;
        while UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "the daemon never listened");
            std::thread::sleep(Duration::from_millis(10));
        }
        (dir, socket)
    }

    async fn server(socket: Option<&std::path::Path>) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        match socket {
            Some(socket) => server.with_terminal_sessions(socket, TIMEOUT, CLOSE_GRACE),
            None => server,
        }
    }

    /// The list shows a desktop terminal by its number and what runs in it;
    /// closing it by that number ends its shell, and a second close names
    /// the terminal as gone.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_orchestrator_lists_a_terminal_and_closing_it_ends_its_shell() {
        let (_dir, socket) = daemon();
        let work = tempfile::tempdir().unwrap();
        let mut client = Client::open(
            &socket,
            &Open {
                session: hylla_sessions::terminals::session_name(12),
                argv: vec!["/bin/sh".into()],
                cwd: Some(work.path().to_str().unwrap().to_owned()),
                env: vec![("PS1".into(), "$ ".into())],
                cols: 80,
                rows: 24,
                ring_bytes: 64 * 1024,
                space: None,
                name: None,
                name_max_chars: None,
            },
            TIMEOUT,
        )
        .expect("open");
        let pid = client.attached().pid;
        client.send(b"sleep 300\n").unwrap();
        let server = server(Some(&socket)).await;

        let deadline = Instant::now() + Duration::from_secs(10);
        let listed = loop {
            let got = server
                .run_terminal_list(TerminalListParams {})
                .await
                .expect("list");
            if got.terminals.first().and_then(|t| t.command.as_deref()) == Some("sleep") {
                break got;
            }
            assert!(Instant::now() < deadline, "sleep never listed: {got:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(listed.service, socket.display().to_string());
        assert!(listed.service_running);
        let one = &listed.terminals[0];
        assert_eq!((one.id, one.pid, one.ended), (12, pid, None));
        assert_eq!(
            one.folder.as_deref().map(std::path::Path::new),
            Some(&*work.path().canonicalize().unwrap())
        );
        assert_eq!(one.started_as, ["/bin/sh"]);
        assert!(one.age_secs.is_some());

        let closed = server
            .run_terminal_close(TerminalCloseParams { id: 12 })
            .await
            .expect("close");
        assert_eq!(closed.hung_up_pid, Some(pid));
        // A closed terminal leaves the daemon only once its shell has exited.
        while !server
            .run_terminal_list(TerminalListParams {})
            .await
            .expect("list")
            .terminals
            .is_empty()
        {
            assert!(Instant::now() < deadline, "the shell outlived its close");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let again = server
            .run_terminal_close(TerminalCloseParams { id: 12 })
            .await
            .expect_err("gone");
        let wire = rmcp::ErrorData::from(again);
        assert_eq!(
            wire.data.as_ref().and_then(|d| d["hylla_error"].as_str()),
            Some("no-such-terminal")
        );
    }

    /// No declared bounds is refused by name. No service running is no
    /// terminals, and the answer says the service is not running rather than
    /// only listing nothing; closing a number there names it as no terminal.
    #[tokio::test]
    async fn an_unwired_service_is_refused_and_an_absent_one_says_so() {
        let unwired = server(None).await;
        let err = unwired
            .run_terminal_list(TerminalListParams {})
            .await
            .expect_err("unwired");
        assert!(matches!(err, TerminalToolError::NotConfigured), "{err}");

        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("none.sock");
        let absent = server(Some(&socket)).await;
        let listed = absent
            .run_terminal_list(TerminalListParams {})
            .await
            .expect("an absent service lists");
        assert_eq!(
            (
                listed.service_running,
                listed.terminals.len(),
                listed.service
            ),
            (false, 0, socket.display().to_string())
        );
        let err = absent
            .run_terminal_close(TerminalCloseParams { id: 4 })
            .await
            .expect_err("nothing to close");
        assert!(matches!(err, TerminalToolError::NoSuchTerminal(4)), "{err}");
    }

    /// The launch tool against a real daemon whose handler stands for the core, a peer that
    /// stands for an older or a lost one, and a session served over in-memory pipes.
    mod launch {
        use std::io::Read as _;
        use std::os::unix::net::UnixListener;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use hylla_sessions::proto::{self, ProtoError, Refused, Tag};
        use hylla_sessions::serve::{LaunchHandler, ServeHook, Start, serve_with};
        use hylla_sessions::{AgentLaunchAnswer, AgentLaunchAsk};
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _};

        use super::*;

        /// The name the declared queue's holds_by names in these checks.
        const HOLDER: &str = "lead-a";
        /// Prompt text that must reach no audit row.
        const SECRET: &str = "SECRET-first-words-7f3a";

        fn asked(name: &str) -> AgentLaunchParams {
            AgentLaunchParams {
                agent_type: "builder".into(),
                name: name.into(),
                prompt: SECRET.into(),
                folder: "/abs/lane".into(),
                space: None,
                profile: None,
                model: None,
                set: Vec::new(),
                unset: Vec::new(),
                uses: Vec::new(),
                words: Vec::new(),
                adds: Vec::new(),
                drops: Vec::new(),
            }
        }

        /// A daemon on its own socket whose launch handler is `handler`, served from this test
        /// process. Its thread ends with the test process; it starts no process of its own.
        fn launching(handler: LaunchHandler) -> (tempfile::TempDir, PathBuf) {
            let dir = tempfile::Builder::new()
                .prefix("hl")
                .tempdir()
                .expect("a socket dir");
            let socket = dir.path().join("s.sock");
            let daemon = hylla_sessions::Daemon::bind(hylla_sessions::Config {
                socket: socket.clone(),
                client_write_timeout: TIMEOUT,
                open_timeout: TIMEOUT,
                input_timeout: TIMEOUT,
                relaunch: None,
            })
            .expect("the daemon binds");
            let (set, was_set) = std::sync::mpsc::channel();
            let hook = ServeHook::new(move |context| {
                // WHY: the receiver is gone only once the check has already failed.
                let _ = set.send(context.launch_slot().answer_with(handler).is_ok());
                None
            });
            let at = socket.clone();
            std::thread::spawn(move || {
                // WHY: a daemon that stops serving fails the check that talks to it.
                let _ = serve_with(daemon, &at, Start::Serve, Some(hook));
            });
            assert_eq!(
                was_set.recv_timeout(TIMEOUT),
                Ok(true),
                "the hook set no handler"
            );
            (dir, socket)
        }

        /// A handler that counts its calls and answers typed, with the asked name.
        fn typed(calls: Arc<AtomicUsize>) -> LaunchHandler {
            Box::new(move |ask: AgentLaunchAsk| {
                calls.fetch_add(1, Ordering::SeqCst);
                AgentLaunchAnswer::Typed {
                    short_id: "k3f9".into(),
                    name: ask.name,
                    session: "desktop-57".into(),
                    terminal: Some(57),
                    words: format!("a {} was started", ask.agent_type),
                }
            })
        }

        /// A serve on `socket` with a settings.db whose queue, when `holds_by` is given, is
        /// held by that name.
        async fn launcher(socket: &std::path::Path, holds_by: Option<&str>) -> HyllaServer {
            let settings = hylla_settings::SettingsDb::open_in_memory()
                .await
                .expect("settings");
            if let Some(holder) = holds_by {
                let mut queue = hylla_settings::shipped_board_queue().expect("the shipped queue");
                queue.holds_by = hylla_settings::HoldsBy::one(holder);
                settings
                    .setting_set(
                        hylla_settings::BOARD_QUEUE_KEY,
                        &serde_json::to_value(&queue).expect("JSON"),
                    )
                    .await
                    .expect("the queue row");
            }
            server(Some(socket)).await.with_settings(settings)
        }

        /// `server` speaking as `name`, holding the live lock on `lock` when one is given.
        fn speaking_as(
            server: HyllaServer,
            locks: &tempfile::TempDir,
            name: &str,
            lock: Option<&str>,
        ) -> HyllaServer {
            let channel = crate::board_channel::BoardChannel::new(
                Duration::from_millis(1),
                hylla_work::Author::new(name).expect("author"),
                None,
            );
            server.with_board_channel(match lock {
                Some(lock) => channel
                    .holding(hylla_settings::claim_board_name(locks.path(), lock).expect("a lock")),
                None => channel,
            })
        }

        fn wire(err: AgentLaunchToolError) -> (String, String, serde_json::Value) {
            let wire = rmcp::ErrorData::from(err);
            let data = wire.data.clone().unwrap_or_default();
            let code = data["hylla_error"].as_str().unwrap_or_default().to_owned();
            (code, wire.message.to_string(), data)
        }

        /// It fails when, under the shipped `holds_by`, a serve started by hand and bound as
        /// `orch2` cannot launch, or one bound as `fable2` can: every name the list matches
        /// launches as `orch` does, and no other.
        ///
        /// Red: in `may_launch`, change `channel.serve_is_holder(&names, &queue)` to
        /// `channel.holds_name("orch")`.
        #[tokio::test(flavor = "multi_thread")]
        async fn every_name_the_shipped_holds_by_matches_launches_by_hand() {
            let calls = Arc::new(AtomicUsize::new(0));
            let (_dir, socket) = launching(typed(Arc::clone(&calls)));
            let locks = tempfile::tempdir().expect("locks");
            let shipped = || async {
                let settings = hylla_settings::SettingsDb::open_in_memory()
                    .await
                    .expect("settings");
                let queue = hylla_settings::shipped_board_queue().expect("the shipped queue");
                settings
                    .setting_set(
                        hylla_settings::BOARD_QUEUE_KEY,
                        &serde_json::to_value(&queue).expect("JSON"),
                    )
                    .await
                    .expect("the queue row");
                server(Some(&socket)).await.with_settings(settings)
            };

            let other = speaking_as(shipped().await, &locks, "fable2", Some("fable2"));
            let err = other
                .run_agent_launch(asked("b-ada"))
                .await
                .expect_err("fable2 is no holder");
            let (code, message, _) = wire(err);
            assert_eq!(code, LAUNCH_NOT_ALLOWED, "{message}");
            assert!(message.contains("`orch`, `orch{n}`"), "{message}");
            assert_eq!(calls.load(Ordering::SeqCst), 0, "the core was asked");

            for holder in ["orch", "orch2"] {
                let serve = speaking_as(shipped().await, &locks, holder, Some(holder));
                let out = serve
                    .run_agent_launch(asked("b-ada"))
                    .await
                    .unwrap_or_else(|e| panic!("{holder}: {}", wire(e).1));
                assert_eq!(out.name, "b-ada", "{holder}");
                let stopgap = out.stopgap.expect("a launch by the held name says so");
                assert!(stopgap.contains(holder), "{holder}: {stopgap}");
            }
        }

        /// It fails when a part of the launch's call the tool is given does not reach the core's
        /// ask as given, or reaches it under another field: the tool parses the fields and
        /// decides nothing about them.
        ///
        /// Red: in `launch`, change `words,` in the `AgentLaunchAsk` to `words: Vec::new(),`.
        #[tokio::test(flavor = "multi_thread")]
        async fn the_launchs_call_reaches_the_cores_ask_whole() {
            let heard = Arc::new(std::sync::Mutex::new(None));
            let kept = Arc::clone(&heard);
            let (_dir, socket) = launching(Box::new(move |ask: AgentLaunchAsk| {
                let call = (
                    ask.profile.clone(),
                    ask.model.clone(),
                    ask.set.clone(),
                    ask.unset.clone(),
                    ask.uses.clone(),
                    ask.words.clone(),
                    ask.adds.clone(),
                    ask.drops.clone(),
                );
                *kept.lock().expect("the call") = Some(call);
                AgentLaunchAnswer::Typed {
                    short_id: "k3f9".into(),
                    name: ask.name,
                    session: "desktop-57".into(),
                    terminal: Some(57),
                    words: "started".into(),
                }
            }));
            let locks = tempfile::tempdir().expect("locks");
            let serve = speaking_as(
                launcher(&socket, Some(HOLDER)).await,
                &locks,
                HOLDER,
                Some(HOLDER),
            );
            let one = |word: &str| vec![word.to_owned()];
            let params = AgentLaunchParams {
                profile: Some("codex".into()),
                model: Some("m".into()),
                set: one("A=1"),
                unset: one("B"),
                uses: one("2=c"),
                words: one("1.1=x"),
                adds: one("3=d"),
                drops: one("4"),
                ..asked("b-ada")
            };
            serve.run_agent_launch(params).await.expect("typed");
            let call = heard
                .lock()
                .expect("the call")
                .take()
                .expect("the core was asked");
            assert_eq!(
                call,
                (
                    Some("codex".to_owned()),
                    Some("m".to_owned()),
                    one("A=1"),
                    one("B"),
                    one("2=c"),
                    one("1.1=x"),
                    one("3=d"),
                    one("4"),
                )
            );
            let wire: AgentLaunchParams = serde_json::from_value(serde_json::json!({
                "type": "builder", "name": "b", "prompt": "p", "folder": "/f",
                "use": ["2=c"], "word": ["1.1=x"], "add": ["3=d"], "drop": ["4"]
            }))
            .expect("the tool's fields");
            assert_eq!(
                (wire.uses, wire.words, wire.adds, wire.drops),
                (one("2=c"), one("1.1=x"), one("3=d"), one("4"))
            );
        }

        /// It fails when a serve started by hand launches without holding the queue holder's
        /// name by its live lock, or when one that holds it cannot: a name it only speaks as,
        /// another name's lock, no channel and no declared queue each start nothing, and the
        /// core is never asked.
        #[tokio::test(flavor = "multi_thread")]
        async fn only_the_queue_holders_own_serve_launches_by_hand() {
            let calls = Arc::new(AtomicUsize::new(0));
            let (_dir, socket) = launching(typed(Arc::clone(&calls)));
            let locks = tempfile::tempdir().expect("locks");

            let refused = [
                ("no channel", launcher(&socket, Some(HOLDER)).await),
                (
                    "another name",
                    speaking_as(
                        launcher(&socket, Some(HOLDER)).await,
                        &locks,
                        "b-x",
                        Some("b-x"),
                    ),
                ),
                (
                    "no lock",
                    speaking_as(launcher(&socket, Some(HOLDER)).await, &locks, HOLDER, None),
                ),
                (
                    "another's lock",
                    speaking_as(
                        launcher(&socket, Some(HOLDER)).await,
                        &locks,
                        HOLDER,
                        Some("b-y"),
                    ),
                ),
                ("no settings", server(Some(&socket)).await),
            ];
            for (what, server) in refused {
                let err = server
                    .run_agent_launch(asked("b-ada"))
                    .await
                    .expect_err(what);
                let (code, message, data) = wire(err);
                assert_eq!(code, LAUNCH_NOT_ALLOWED, "{what}: {message}");
                assert!(!message.contains(SECRET), "{what}: {message}");
                assert!(
                    data.get("stopgap").is_none(),
                    "{what}: a refused caller: {data}"
                );
            }
            {
                let unqueued =
                    speaking_as(launcher(&socket, None).await, &locks, HOLDER, Some(HOLDER));
                let err = unqueued
                    .run_agent_launch(asked("b-ada"))
                    .await
                    .expect_err("no queue");
                assert_eq!(wire(err).0, LAUNCH_NOT_ALLOWED);
            }
            assert_eq!(calls.load(Ordering::SeqCst), 0, "the core was asked");

            let holder = speaking_as(
                launcher(&socket, Some(HOLDER)).await,
                &locks,
                HOLDER,
                Some(HOLDER),
            );
            let out = holder
                .run_agent_launch(asked("b-ada"))
                .await
                .unwrap_or_else(|e| panic!("the control: {}", wire(e).1));
            assert_eq!(
                (
                    out.short_id.as_str(),
                    out.name.as_str(),
                    out.session.as_str()
                ),
                ("k3f9", "b-ada", "desktop-57")
            );
            assert_eq!(out.terminal, Some(57));
            assert_eq!(out.said, "a builder was started");
            let stopgap = out.stopgap.expect("a launch by the held name says so");
            assert!(stopgap.starts_with("launch-by-held-name: "), "{stopgap}");
            assert!(stopgap.contains(HOLDER), "{stopgap}");
            assert!(stopgap.contains(LAUNCH_BY_HELD_NAME_CARD), "{stopgap}");
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }

        /// It fails when a serve behind a minted limit is held to the queue holder's name: the
        /// limit already decided, so a custom name, or none, launches.
        #[tokio::test(flavor = "multi_thread")]
        async fn a_minted_limit_alone_decides_whatever_the_name() {
            let calls = Arc::new(AtomicUsize::new(0));
            let (_dir, socket) = launching(typed(Arc::clone(&calls)));
            let locks = tempfile::tempdir().expect("locks");
            let by_hand = speaking_as(
                launcher(&socket, Some(HOLDER)).await,
                &locks,
                "my-lead",
                Some("my-lead"),
            );
            let err = by_hand
                .run_agent_launch(asked("b-ada"))
                .await
                .expect_err("the control: a serve started by hand under that name");
            assert_eq!(wire(err).0, LAUNCH_NOT_ALLOWED);
            drop(by_hand);
            for (what, server) in [
                (
                    "a custom name",
                    speaking_as(
                        launcher(&socket, Some(HOLDER)).await,
                        &locks,
                        "my-lead",
                        Some("my-lead"),
                    )
                    .with_minted_limit(),
                ),
                ("no name", server(Some(&socket)).await.with_minted_limit()),
            ] {
                let out = server
                    .run_agent_launch(asked("b-ada"))
                    .await
                    .unwrap_or_else(|e| panic!("{what}: {}", wire(e).1));
                assert_eq!(out.name, "b-ada", "{what}");
                assert_eq!(out.stopgap, None, "{what}: a limit allowed it, no stopgap");
            }
            assert_eq!(calls.load(Ordering::SeqCst), 2);
        }

        /// It fails when the core's refusal loses its code, an undone launch loses what was
        /// taken back, or an open tab with no word of the agent reads as anything but unknown,
        /// with the asked name and the tool that shows it.
        #[tokio::test(flavor = "multi_thread")]
        async fn the_cores_answers_keep_their_codes() {
            let (_dir, socket) =
                launching(Box::new(|ask: AgentLaunchAsk| match ask.name.as_str() {
                    "b-refused" => AgentLaunchAnswer::Refused {
                        code: "no-such-type".into(),
                        words: "no agent type is named builder".into(),
                    },
                    "b-undone" => AgentLaunchAnswer::Undone {
                        code: "launch-undone".into(),
                        words: "the tab did not open".into(),
                        short_id: "u1".into(),
                        record_removed: true,
                        prompt_file_removed: false,
                    },
                    _ => AgentLaunchAnswer::Unknown {
                        short_id: "q2".into(),
                        name: ask.name.clone(),
                        session: "desktop-9".into(),
                        words: "the line was not seen".into(),
                    },
                }));
            let minted = server(Some(&socket)).await.with_minted_limit();
            let ask = |name: &str| minted.run_agent_launch(asked(name));

            let (code, message, _) = wire(ask("b-refused").await.expect_err("refused"));
            assert_eq!(
                (code.as_str(), message.as_str()),
                ("no-such-type", "no agent type is named builder")
            );
            let (code, _, data) = wire(ask("b-undone").await.expect_err("undone"));
            assert_eq!(code, "launch-undone");
            assert_eq!(
                (
                    &data["short_id"],
                    &data["record_removed"],
                    &data["prompt_file_removed"]
                ),
                (
                    &serde_json::json!("u1"),
                    &serde_json::json!(true),
                    &serde_json::json!(false)
                )
            );
            let (code, message, data) = wire(ask("b-quiet").await.expect_err("unknown"));
            assert_eq!(code, "launch-unknown");
            assert!(
                message.contains("b-quiet") && message.contains("hylla_terminal_list"),
                "{message}"
            );
            assert_eq!(data["short_id"], serde_json::json!("q2"));
        }

        /// Accepts one connection on `listener` within `TIMEOUT`, as a blocking stream.
        fn accept_within(listener: &UnixListener) -> UnixStream {
            listener
                .set_nonblocking(true)
                .expect("a non-blocking listener");
            let deadline = Instant::now() + TIMEOUT;
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        stream.set_nonblocking(false).expect("a blocking stream");
                        return stream;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "no client connected");
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("accept: {e}"),
                }
            }
        }

        /// A peer on `socket` that stands for the terminal service: it reads the `Hello` and
        /// the ask's whole frame, then does `then` and closes.
        fn peer(
            socket: &std::path::Path,
            then: impl FnOnce(&mut UnixStream) + Send + 'static,
        ) -> std::thread::JoinHandle<()> {
            let listener = UnixListener::bind(socket).expect("bind the peer");
            std::thread::spawn(move || {
                let mut stream = accept_within(&listener);
                stream
                    .set_read_timeout(Some(TIMEOUT))
                    .expect("a read timeout");
                match proto::read_frame(&mut stream).expect("a frame") {
                    Some((Tag::Hello, _)) => {}
                    other => panic!("the client did not open with hello: {other:?}"),
                }
                let mut header = [0u8; 5];
                stream.read_exact(&mut header).expect("the ask's header");
                assert_eq!(header[0], Tag::AgentLaunch as u8, "not a launch ask");
                let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
                let mut body = vec![0u8; usize::try_from(len).expect("a length that fits")];
                stream.read_exact(&mut body).expect("the ask's body");
                then(&mut stream);
            })
        }

        /// It fails when a service too old to read the ask reads as anything but unsupported,
        /// when an ask sent whole whose answer is lost reads as anything but unknown, with the
        /// asked name, or when an ask that reached no service reads as anything but a failure
        /// that says nothing was started.
        #[tokio::test(flavor = "multi_thread")]
        async fn an_old_service_is_unsupported_and_a_lost_answer_is_unknown() {
            let dir = tempfile::Builder::new()
                .prefix("hp")
                .tempdir()
                .expect("a socket dir");

            let old = dir.path().join("old.sock");
            let peered = peer(&old, |stream| {
                let message = format!(
                    "the session daemon cannot read a frame on this connection: {}",
                    ProtoError::UnknownTag(Tag::AgentLaunch as u8)
                );
                proto::write_json(stream, Tag::Refused, &Refused { message }).expect("the refusal");
            });
            let too_old = server(Some(&old)).await.with_minted_limit();
            let (code, message, _) = wire(
                too_old
                    .run_agent_launch(asked("b-old"))
                    .await
                    .expect_err("too old"),
            );
            assert_eq!(code, "terminal-service-unsupported", "{message}");
            peered.join().expect("the old peer");

            let lost = dir.path().join("lost.sock");
            let peered = peer(&lost, |_| {});
            let gone = server(Some(&lost)).await.with_minted_limit();
            let (code, message, data) = wire(
                gone.run_agent_launch(asked("b-lost"))
                    .await
                    .expect_err("lost"),
            );
            assert_eq!(code, "launch-unknown", "{message}");
            assert!(message.contains("b-lost"), "{message}");
            assert_eq!(data["name"], serde_json::json!("b-lost"));
            assert_eq!(
                data["stopgap"],
                serde_json::Value::Null,
                "a limit allowed it"
            );
            peered.join().expect("the lost peer");

            // The same lost answer when the held board name allowed the ask: the agent may be
            // running, so the unknown outcome keeps its code and says what allowed it.
            let lost_held = dir.path().join("lost-held.sock");
            let peered = peer(&lost_held, |_| {});
            let locks = tempfile::tempdir().expect("locks");
            let holder = speaking_as(
                launcher(&lost_held, Some(HOLDER)).await,
                &locks,
                HOLDER,
                Some(HOLDER),
            );
            let (code, _, data) = wire(
                holder
                    .run_agent_launch(asked("b-lost-held"))
                    .await
                    .expect_err("lost, by the held name"),
            );
            assert_eq!(code, "launch-unknown");
            let stopgap = data["stopgap"]
                .as_str()
                .expect("the unknown outcome says it");
            assert!(stopgap.starts_with("launch-by-held-name: "), "{stopgap}");
            assert!(stopgap.contains(HOLDER), "{stopgap}");
            peered.join().expect("the lost peer of the holder");

            let nobody = server(Some(&dir.path().join("none.sock")))
                .await
                .with_minted_limit();
            let (code, message, _) = wire(
                nobody
                    .run_agent_launch(asked("b-none"))
                    .await
                    .expect_err("not sent"),
            );
            assert_eq!(code, "terminal-service-failed", "{message}");
            assert!(message.contains("nothing was started"), "{message}");
        }

        /// One session served from this process over in-memory pipes, past its handshake.
        struct Session {
            writes: tokio::io::DuplexStream,
            reads: tokio::io::BufReader<tokio::io::DuplexStream>,
            running: rmcp::service::RunningService<rmcp::RoleServer, HyllaServer>,
            next_id: u64,
        }

        impl Session {
            const CLIENT: &str = "launch-audit-test";

            /// Serves `server` and runs the handshake beside it, since the serve starts only
            /// once the client has said it is there.
            async fn start(server: HyllaServer) -> Self {
                use rmcp::ServiceExt as _;
                let (mut writes, server_reads) = tokio::io::duplex(64 * 1024);
                let (server_writes, reads) = tokio::io::duplex(64 * 1024);
                let mut reads = tokio::io::BufReader::new(reads);
                let handshake = async {
                    let hello = serde_json::json!({
                        "jsonrpc": "2.0", "id": 0, "method": "initialize",
                        "params": {
                            "protocolVersion": "2025-11-25",
                            "capabilities": {},
                            "clientInfo": {"name": Self::CLIENT, "version": "0.1.0"},
                        },
                    });
                    send_line(&mut writes, &hello).await;
                    let init = read_line(&mut reads).await;
                    assert_eq!(init["id"], serde_json::json!(0), "{init}");
                    let ready = serde_json::json!({
                        "jsonrpc": "2.0", "method": "notifications/initialized"
                    });
                    send_line(&mut writes, &ready).await;
                };
                let (running, ()) = tokio::time::timeout(TIMEOUT, async {
                    tokio::join!(server.serve((server_reads, server_writes)), handshake)
                })
                .await
                .expect("the handshake ended in time");
                Self {
                    writes,
                    reads,
                    running: running.expect("the serve starts"),
                    next_id: 1,
                }
            }

            /// The answer to `method`; any other line on the way is set aside.
            async fn request(
                &mut self,
                method: &str,
                params: serde_json::Value,
            ) -> serde_json::Value {
                let id = self.next_id;
                self.next_id += 1;
                let asked = serde_json::json!({
                    "jsonrpc": "2.0", "id": id, "method": method, "params": params
                });
                send_line(&mut self.writes, &asked).await;
                loop {
                    let line = read_line(&mut self.reads).await;
                    if line["id"] == serde_json::json!(id) {
                        return line;
                    }
                }
            }

            async fn call(
                &mut self,
                tool: &str,
                arguments: serde_json::Value,
            ) -> serde_json::Value {
                self.request(
                    "tools/call",
                    serde_json::json!({"name": tool, "arguments": arguments}),
                )
                .await
            }

            /// Closes the client's end and waits for the serve to end.
            async fn end(self) {
                let Self {
                    writes,
                    reads,
                    running,
                    ..
                } = self;
                drop(writes);
                drop(reads);
                let quit = tokio::time::timeout(TIMEOUT, running.waiting())
                    .await
                    .expect("the serve ended in time")
                    .expect("the serve's task");
                assert!(
                    matches!(quit, rmcp::service::QuitReason::Closed),
                    "{quit:?}"
                );
            }
        }

        async fn send_line(writes: &mut tokio::io::DuplexStream, line: &serde_json::Value) {
            writes
                .write_all(format!("{line}\n").as_bytes())
                .await
                .expect("write to the serve");
            writes.flush().await.expect("flush to the serve");
        }

        /// The next line the serve wrote, within `TIMEOUT`.
        async fn read_line(
            reads: &mut tokio::io::BufReader<tokio::io::DuplexStream>,
        ) -> serde_json::Value {
            let mut raw = String::new();
            let read = tokio::time::timeout(TIMEOUT, reads.read_line(&mut raw))
                .await
                .expect("the serve answered in time")
                .expect("read from the serve");
            assert!(read > 0, "the serve closed its end");
            serde_json::from_str(&raw).expect("a JSON-RPC line")
        }

        /// It fails when `audit.db` keeps a launch's prompt: sent as `prompt`, under a
        /// misspelled key, inside a kept key, or inside a settings request. Each call is still
        /// recorded, with the kept arguments as sent and the prompt as its length and hash.
        #[tokio::test(flavor = "multi_thread")]
        async fn no_audit_row_holds_a_launch_prompt() {
            let audit = hylla_audit::AuditDb::open_in_memory().await.expect("audit");
            let settings = hylla_settings::SettingsDb::open_in_memory()
                .await
                .expect("settings");
            let served = server(None)
                .await
                .with_settings(settings)
                .with_audit(audit.clone());
            let mut session = Session::start(served).await;
            let launch = |extra: serde_json::Value| {
                let mut arguments = serde_json::json!({
                    "type": "builder", "name": "b-ada", "folder": "/abs/lane",
                });
                for (key, value) in extra.as_object().expect("an object") {
                    arguments[key] = value.clone();
                }
                arguments
            };
            let sent = [
                (LAUNCH_TOOL, launch(serde_json::json!({"prompt": SECRET}))),
                (LAUNCH_TOOL, launch(serde_json::json!({"Prompt": SECRET}))),
                (
                    LAUNCH_TOOL,
                    launch(serde_json::json!({"name": {"prompt": SECRET}, "prompt": "x"})),
                ),
                (
                    crate::tools::settings_request::REQUEST_TOOL,
                    serde_json::json!({"calls": [
                        {"tool": LAUNCH_TOOL, "arguments": {"prompt": SECRET}},
                    ]}),
                ),
            ];
            for (tool, arguments) in &sent {
                let answer = session.call(tool, arguments.clone()).await;
                assert!(!answer.to_string().contains(SECRET), "{tool}: {answer}");
            }
            session.end().await;

            let run = audit
                .runs_by_agent(Session::CLIENT, None)
                .await
                .expect("runs")
                .items
                .into_iter()
                .next()
                .expect("the session's run");
            let calls = audit
                .tool_calls(&run.run_id, None)
                .await
                .expect("calls")
                .items;
            assert_eq!(calls.len(), sent.len(), "every call is recorded");
            for call in &calls {
                assert!(!call.args_json.contains(SECRET), "{}", call.args_json);
            }
            let first: serde_json::Value =
                serde_json::from_str(&calls[0].args_json).expect("recorded JSON");
            assert_eq!(first["name"], serde_json::json!("b-ada"), "{first}");
            assert_eq!(first["folder"], serde_json::json!("/abs/lane"), "{first}");
            assert_eq!(first["prompt"]["withheld"], serde_json::json!("prompt"));
            assert_eq!(
                first["prompt"]["bytes"],
                serde_json::json!(serde_json::json!(SECRET).to_string().len())
            );
            assert!(first["prompt"]["sha1"].is_string(), "{first}");
        }

        /// It fails when a card-pinned serve can launch: it is refused before the core is
        /// asked, as every orchestrator-only tool is.
        #[tokio::test(flavor = "multi_thread")]
        async fn a_card_pinned_serve_never_launches() {
            let calls = Arc::new(AtomicUsize::new(0));
            let (_dir, socket) = launching(typed(Arc::clone(&calls)));
            let pin = crate::CardPin::from_optional_parts(
                Some("kb-card".to_owned()),
                Some("b-x".to_owned()),
            )
            .expect("a pin")
            .expect("pinned");
            let pinned = server(Some(&socket))
                .await
                .with_minted_limit()
                .with_card_pin(pin);
            let mut session = Session::start(pinned).await;
            let answer = session
                .call(
                    LAUNCH_TOOL,
                    serde_json::json!({
                        "type": "builder", "name": "b-ada", "prompt": "p", "folder": "/abs",
                    }),
                )
                .await;
            assert_eq!(
                answer["error"]["data"]["hylla_error"],
                serde_json::json!("settings-admin-forbidden"),
                "{answer}"
            );
            session.end().await;
            assert_eq!(calls.load(Ordering::SeqCst), 0, "the core was asked");
        }
    }
}
