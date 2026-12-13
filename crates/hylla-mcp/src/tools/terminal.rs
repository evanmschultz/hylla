//! `hylla_terminal_{list,start,close}` and `hylla_agent_launch` list, start and close desktop
//! terminals and launch agents. Every terminal is the desktop's;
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
    /// No agent record of a type whose limit keeps `tool` holds the board name this serve holds
    /// by its live lock; `why` says which link failed, and `undone` is what the refused call did
    /// not do.
    #[error(
        "only a session Hylla started from an agent type whose limit keeps {tool} may call it; \
         {why}. Nothing was {undone}"
    )]
    NotAllowed {
        tool: &'static str,
        undone: &'static str,
        why: String,
    },
    /// The record, type or limit that decides who may call `tool` could not be read, so the
    /// call is refused.
    #[error("who may use {tool} could not be read: {error}. Nothing was {undone}")]
    CheckFailed {
        tool: &'static str,
        undone: &'static str,
        error: String,
    },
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
            TerminalToolError::NotAllowed { .. } => TERMINAL_NOT_ALLOWED,
            TerminalToolError::CheckFailed { .. } => TERMINAL_CHECK_FAILED,
            TerminalToolError::NotConfigured => "terminal-service-not-configured",
            TerminalToolError::NoSuchTerminal(_) => "no-such-terminal",
            TerminalToolError::Service { .. } => "terminal-service-failed",
            TerminalToolError::Unsupported => "terminal-service-unsupported",
        };
        let message = err.to_string();
        match err {
            TerminalToolError::NotAllowed { tool, .. } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({ "hylla_error": code, "tool": tool })),
            ),
            TerminalToolError::CheckFailed { tool, .. } => rmcp::ErrorData::internal_error(
                message,
                Some(serde_json::json!({ "hylla_error": code, "tool": tool })),
            ),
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

/// The code of [`TerminalToolError::NotAllowed`].
const TERMINAL_NOT_ALLOWED: &str = "terminal-not-allowed";

/// The code of [`TerminalToolError::CheckFailed`].
const TERMINAL_CHECK_FAILED: &str = "terminal-check-failed";

/// The wire name of the list tool.
const LIST_TOOL: &str = "hylla_terminal_list";

/// The wire name of the close tool.
const CLOSE_TOOL: &str = "hylla_terminal_close";

const START_TOOL: &str = "hylla_terminal_start";

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerminalStartParams {
    /// The new terminal's display name.
    pub name: String,
    /// The absolute folder in which the command starts.
    pub folder: String,
    /// The command line. The log retains it; do not include literal secrets.
    pub command: String,
    /// Leave this out to use the default space.
    pub space: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TerminalStartOutput {
    pub terminal: u32,
    /// Other terminals with the same display name.
    pub other_same_name: Vec<u32>,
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
    /// type's own. This and the model are this launch's alone: the core checks each and the
    /// whole line, and keeps the call on the agent's record. A board launch may pick a profile
    /// and a model only; a change to a word, a component or a variable stays with a person, so
    /// the tool takes no other field.
    #[serde(default)]
    pub profile: Option<String>,
    /// The model that fills the line's `{model}` slot, before the profile's and the type's.
    #[serde(default)]
    pub model: Option<String>,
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
}

/// Why a launch started nothing, or may have started an agent no answer named.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AgentLaunchToolError {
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
    },
    /// The terminal service is too old to read a launch ask.
    #[error("the terminal service is too old to launch an agent; nothing was started: {0}")]
    TooOld(String),
    /// The ask never reached the terminal service whole.
    #[error("{0}")]
    NotSent(String),
}

impl From<AgentLaunchToolError> for rmcp::ErrorData {
    fn from(err: AgentLaunchToolError) -> Self {
        let message = err.to_string();
        let tagged = |code: &str| serde_json::json!({ "hylla_error": code });
        match err {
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
            } => rmcp::ErrorData::internal_error(
                message,
                Some(serde_json::json!({
                    "hylla_error": "launch-unknown",
                    "name": name,
                    "short_id": short_id,
                    "session": session,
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

    /// Whether this serve may call `tool`, as [`hylla_work::terminal_authority`] decides for the
    /// board name this serve holds by its live lock.
    async fn may_reach_terminals(
        &self,
        tool: &'static str,
        undone: &'static str,
    ) -> Result<&str, TerminalToolError> {
        let held = self.board_channel.as_ref().and_then(|channel| {
            let name = channel.author().as_str();
            channel.holds_name(name).then_some(name)
        });
        let Some(settings) = self.settings.as_ref() else {
            return Err(TerminalToolError::CheckFailed {
                tool,
                undone,
                error: "this serve has no settings.db, so it cannot read which agent record \
                        holds this session's name"
                    .to_owned(),
            });
        };
        match hylla_work::terminal_authority(settings, held, tool).await {
            Ok(hylla_work::TerminalAuthority::Allowed) => {
                held.ok_or_else(|| TerminalToolError::NotAllowed {
                    tool,
                    undone,
                    why: "this serve holds no board name by its live lock".to_owned(),
                })
            }
            Ok(hylla_work::TerminalAuthority::Refused(why)) => {
                Err(TerminalToolError::NotAllowed { tool, undone, why })
            }
            Err(e) => Err(TerminalToolError::CheckFailed {
                tool,
                undone,
                error: e.to_string(),
            }),
        }
    }

    async fn run_terminal_list(
        &self,
        _params: TerminalListParams,
    ) -> Result<TerminalListOutput, TerminalToolError> {
        self.may_reach_terminals(LIST_TOOL, "listed").await?;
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
        self.may_reach_terminals(CLOSE_TOOL, "closed").await?;
        let service = self.terminal_service()?.clone();
        let socket = service.socket.display().to_string();
        tokio::task::spawn_blocking(move || close(&service, params.id))
            .await
            .map_err(|e| TerminalToolError::Service {
                socket,
                message: format!("the closing task failed: {e}"),
            })?
    }

    async fn run_agent_launch(
        &self,
        params: AgentLaunchParams,
    ) -> Result<AgentLaunchOutput, AgentLaunchToolError> {
        self.may_reach_terminals(LAUNCH_TOOL, "started").await?;
        let service = self.terminal_service()?.clone();
        let name = params.name.clone();
        tokio::task::spawn_blocking(move || launch(&service, params))
            .await
            // The task may have ended after the ask was sent whole.
            .unwrap_or(Err(AgentLaunchToolError::Unknown {
                name,
                short_id: None,
                session: None,
            }))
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

fn start_unknown(
    words: String,
    terminal: Option<u32>,
    others: Option<Vec<u32>>,
) -> rmcp::ErrorData {
    rmcp::ErrorData::internal_error(
        words,
        Some(serde_json::json!({
            "hylla_error": "terminal-start-unknown",
            "terminal": terminal,
            "other_same_name": others,
        })),
    )
}

#[cfg(unix)]
fn start(
    service: &TerminalService,
    params: TerminalStartParams,
    asker: String,
) -> Result<TerminalStartOutput, rmcp::ErrorData> {
    use hylla_sessions::{AgentLaunchError, TerminalStartAnswer, TerminalStartAsk};
    let ask = TerminalStartAsk {
        name: params.name,
        folder: params.folder,
        command: hylla_sessions::proto::TerminalStartCommand::Shell(params.command),
        space: params.space,
        asker: Some(asker),
    };
    match hylla_sessions::terminal_start(&service.socket, &ask, service.timeout) {
        Ok(TerminalStartAnswer::Opened {
            terminal,
            other_same_name,
        }) => Ok(TerminalStartOutput {
            terminal,
            other_same_name,
        }),
        Ok(TerminalStartAnswer::Refused { code, words }) => {
            let details = Some(serde_json::json!({ "hylla_error": code }));
            Err(match code.as_str() {
                "invalid-command" | "invalid-folder" | "invalid-name" | "invalid-space" => {
                    rmcp::ErrorData::invalid_params(words, details)
                }
                _ => rmcp::ErrorData::internal_error(words, details),
            })
        }
        Ok(TerminalStartAnswer::Unknown {
            terminal,
            other_same_name,
            words,
        }) => Err(start_unknown(words, Some(terminal), Some(other_same_name))),
        Err(AgentLaunchError::MayHaveStarted(e)) => Err(start_unknown(
            format!(
                "The command may have started. Check hylla_terminal_list before starting again: {e}"
            ),
            None,
            None,
        )),
        Err(AgentLaunchError::TooOld(why)) => Err(rmcp::ErrorData::internal_error(
            format!(
                "The terminal service cannot start a named command. Nothing was started: {why}"
            ),
            Some(serde_json::json!({ "hylla_error": "terminal-service-unsupported" })),
        )),
        Err(unsent @ AgentLaunchError::NotSent(_)) => Err(rmcp::ErrorData::internal_error(
            unsent.to_string(),
            Some(serde_json::json!({ "hylla_error": "terminal-service-failed" })),
        )),
    }
}

#[cfg(not(unix))]
fn start(
    _service: &TerminalService,
    _params: TerminalStartParams,
    _asker: String,
) -> Result<TerminalStartOutput, rmcp::ErrorData> {
    Err(TerminalToolError::Unsupported.into())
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
    } = params;
    let ask = AgentLaunchAsk {
        agent_type,
        name: name.clone(),
        prompt,
        folder,
        space,
        profile,
        model,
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
        }),
        Ok(AgentLaunchAnswer::Unknown {
            short_id, session, ..
        }) => Err(AgentLaunchToolError::Unknown {
            name,
            short_id: Some(short_id),
            session: Some(session),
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
        description = "Lists the desktop's terminals: number, name, the program in the \
                       foreground and its folder, age, idle time and whether it ended. Only a \
                       session Hylla started from an agent type whose limit keeps this tool \
                       may call it: an agent record of that type holds the board name the \
                       session holds by its live lock. terminal-not-allowed means no such \
                       record holds this session's name."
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

    /// Runs a command in a named desktop terminal.
    #[tool(
        name = "hylla_terminal_start",
        description = "Starts a command in a named desktop terminal in an absolute folder. The log \
                       retains the command; do not include literal secrets. Returns its number and \
                       the numbers of other terminals with that name. Only a session whose locked \
                       board name belongs to an agent of a type that keeps this tool may call it."
    )]
    async fn hylla_terminal_start_tool(
        &self,
        Parameters(params): Parameters<TerminalStartParams>,
    ) -> Result<Json<TerminalStartOutput>, rmcp::ErrorData> {
        let asker = self
            .may_reach_terminals(START_TOOL, "started")
            .await?
            .to_owned();
        let service = self.terminal_service()?.clone();
        tokio::task::spawn_blocking(move || start(&service, params, asker))
            .await
            .map_err(|e| start_unknown(format!("The command may have started: {e}"), None, None))?
            .map(Json)
    }

    /// Ends one of the desktop's terminals.
    #[tool(
        name = "hylla_terminal_close",
        description = "Ends one of the desktop's terminals by its number. Its shell and \
                       everything running in it are hung up, as when its window closes, and \
                       whatever ignores the hang-up (a nohup job) is killed after the declared \
                       grace; unsaved work in it is lost. Only a session Hylla started from an \
                       agent type whose limit keeps this tool may call it: an agent record of \
                       that type holds the board name the session holds by its live lock. \
                       terminal-not-allowed means no such record holds this session's name."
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
                       Only a session Hylla started from an agent type whose limit keeps this \
                       tool may call it: an agent record of that type holds the board name the \
                       session holds by its live lock. terminal-not-allowed means no such record \
                       holds this session's name. launch-unknown means it may have started: \
                       hylla_terminal_list shows a terminal named for it if it did. \
                       Never launch again under a new name. \
                       It may pick a start profile and a model, and nothing else: a board \
                       launch may pick a profile and a model only, and a change to a word, a \
                       component or a variable stays with a person, through hylla launch or its \
                       launch screen. The core checks both and the whole line, and refuses one \
                       that does not fit with the reason."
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
    use hylla_settings::{AgentHost, NewAgentRecord, SettingsDb, ShortId};
    use hylla_storage_sqlite::SqliteStorage;

    use super::*;
    use crate::ScopeBinding;

    const TIMEOUT: Duration = Duration::from_secs(5);
    const CLOSE_GRACE: Duration = Duration::from_millis(300);

    /// The board name the serves in these checks speak as, and the agent records hold.
    const AGENT: &str = "lead-a";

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

    /// A settings.db with the shipped agent types and, when `held` names one, a living record
    /// of the shipped type `held` under the short id `aaaaaa` that holds [`AGENT`]. Its host is
    /// claimed under `hosts`.
    async fn settings_with(held: Option<&str>, hosts: &std::path::Path) -> SettingsDb {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_agent_types()
            .await
            .expect("the shipped types");
        let Some(type_name) = held else {
            return settings;
        };
        let type_id = settings
            .agent_type_get_by_name(type_name)
            .await
            .expect("a type read")
            .unwrap_or_else(|| panic!("the type {type_name} is stored"))
            .id;
        let host = AgentHost::claim(hosts).expect("a host");
        let short_id = ShortId::parse("aaaaaa").expect("a short id");
        settings
            .agent_record_save(&NewAgentRecord {
                short_id: short_id.clone(),
                name: AGENT.to_owned(),
                type_id,
                terminal: None,
                start_folder: "/agents/aaaaaa".into(),
                hylla_made_start_folder: false,
                working_folder: None,
                started_at: time::OffsetDateTime::now_utc(),
                host: host.mark(),
            })
            .await
            .expect("the record");
        settings
            .agent_record_mark_living(&short_id)
            .await
            .expect("living");
        settings
    }

    /// `server` speaking as `name`, holding the live lock on `lock` in `locks` when one is
    /// given.
    fn speaking_as(
        server: HyllaServer,
        locks: &std::path::Path,
        name: &str,
        lock: Option<&str>,
    ) -> HyllaServer {
        let channel = crate::board_channel::BoardChannel::new(
            Duration::from_millis(1),
            hylla_work::Author::new(name).expect("author"),
            None,
        );
        server.with_board_channel(match lock {
            Some(lock) => {
                channel.holding(hylla_settings::claim_board_name(locks, lock).expect("a lock"))
            }
            None => channel,
        })
    }

    /// A serve on `socket` (none: no terminal service) speaking as [`AGENT`], holding its live
    /// lock under `dir`, whose name a living record of the shipped orch type holds.
    async fn orch(socket: Option<&std::path::Path>, dir: &tempfile::TempDir) -> HyllaServer {
        let settings = settings_with(Some("orch"), &dir.path().join("hosts")).await;
        speaking_as(
            server(socket).await.with_settings(settings),
            dir.path(),
            AGENT,
            Some(AGENT),
        )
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
                requested_space: None,
            },
            TIMEOUT,
        )
        .expect("open");
        let pid = client.attached().pid;
        client.send(b"sleep 300\n").unwrap();
        let dir = tempfile::tempdir().expect("locks");
        let server = orch(Some(&socket), &dir).await;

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
        let dir = tempfile::tempdir().unwrap();
        let unwired = orch(None, &dir).await;
        let err = unwired
            .run_terminal_list(TerminalListParams {})
            .await
            .expect_err("unwired");
        assert!(matches!(err, TerminalToolError::NotConfigured), "{err}");
        drop(unwired);

        let socket = dir.path().join("none.sock");
        let absent = orch(Some(&socket), &dir).await;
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

        fn wire(err: AgentLaunchToolError) -> (String, String, serde_json::Value) {
            let wire = rmcp::ErrorData::from(err);
            let data = wire.data.clone().unwrap_or_default();
            let code = data["hylla_error"].as_str().unwrap_or_default().to_owned();
            (code, wire.message.to_string(), data)
        }

        /// The error `tool` answers on `server`, where the call is expected to fail.
        async fn error_of(server: &HyllaServer, tool: &str) -> rmcp::ErrorData {
            let err: rmcp::ErrorData = match tool {
                LIST_TOOL => server
                    .run_terminal_list(TerminalListParams {})
                    .await
                    .expect_err("a failure")
                    .into(),
                CLOSE_TOOL => server
                    .run_terminal_close(TerminalCloseParams { id: 4 })
                    .await
                    .expect_err("a failure")
                    .into(),
                LAUNCH_TOOL => server
                    .run_agent_launch(asked("b-ada"))
                    .await
                    .expect_err("a failure")
                    .into(),
                other => panic!("no terminal tool is named {other}"),
            };
            assert!(!err.message.contains(SECRET), "{tool}: {}", err.message);
            err
        }

        /// The code and words `tool` answers on `server`, which has no terminal service, so a
        /// call that passes the authority check stops at the missing service.
        async fn answer_of(server: &HyllaServer, tool: &str) -> (String, String) {
            let err = error_of(server, tool).await;
            let code = err.data.unwrap_or_default()["hylla_error"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            (code, err.message.to_string())
        }

        /// It fails when a terminal tool passes a serve that speaks a board name without
        /// holding that name's live lock, or holds no board name; when the name such a serve
        /// holds is not the one the check reads; or when a refusal does not say which link
        /// failed and that nothing was done. Which record types and states pass is
        /// `hylla_work::terminal_authority`'s own table; here one pass and one type refusal
        /// show its answer reaches the tools.
        ///
        /// Red: in `may_reach_terminals`, pass the spoken name whether or not its lock is held.
        #[tokio::test(flavor = "multi_thread")]
        async fn only_a_name_held_by_a_record_of_a_type_that_keeps_the_tool_reaches_it() {
            // Past the authority check, each call stops at the terminal service this serve lacks.
            const PASSED: &str = "terminal-service-not-configured";
            const NO_NAME: &str = "holds no board name by its live lock";
            const DROPPED: &str = "does not keep";
            const ALL: [&str; 3] = [LIST_TOOL, CLOSE_TOOL, LAUNCH_TOOL];
            // Another board name, whose live lock a serve may hold.
            const OTHER: &str = "lead-b";
            // Each case: its name; the type of the living record that holds [`AGENT`]; the name
            // the serve speaks as, if any, and the name whose live lock it holds; the tools
            // that pass; and the words each refusal carries.
            type Speaks = Option<(&'static str, Option<&'static str>)>;
            type Case = (
                &'static str,
                &'static str,
                Speaks,
                &'static [&'static str],
                &'static str,
            );
            let cases: [Case; 5] = [
                (
                    "a living orch",
                    "orch",
                    Some((AGENT, Some(AGENT))),
                    &ALL,
                    "",
                ),
                (
                    "a living builder",
                    "builder",
                    Some((AGENT, Some(AGENT))),
                    &[],
                    DROPPED,
                ),
                ("no board name", "orch", None, &[], NO_NAME),
                (
                    "the orch's name, no lock",
                    "orch",
                    Some((AGENT, None)),
                    &[],
                    NO_NAME,
                ),
                (
                    "the orch's name, another name's lock",
                    "orch",
                    Some((AGENT, Some(OTHER))),
                    &[],
                    NO_NAME,
                ),
            ];
            for (case, type_name, speaks, passes, words) in cases {
                let dir = tempfile::tempdir().expect("locks");
                let hosts = dir.path().join("hosts");
                let settings = settings_with(Some(type_name), &hosts).await;
                let serve = server(None).await.with_settings(settings);
                let serve = match speaks {
                    Some((name, lock)) => speaking_as(serve, dir.path(), name, lock),
                    None => serve,
                };
                for (tool, undone) in [
                    (LIST_TOOL, "listed"),
                    (CLOSE_TOOL, "closed"),
                    (LAUNCH_TOOL, "started"),
                ] {
                    let (code, message) = answer_of(&serve, tool).await;
                    if passes.contains(&tool) {
                        assert_eq!(code, PASSED, "{case}, {tool}: {message}");
                    } else {
                        assert_eq!(code, TERMINAL_NOT_ALLOWED, "{case}, {tool}: {message}");
                        assert!(
                            message.contains(words)
                                && message.contains(&format!("Nothing was {undone}")),
                            "{case}, {tool}: {message}"
                        );
                    }
                }
            }
        }

        /// It fails when a check that could not read who may use a tool, on a record whose
        /// state does not read or on a serve with no settings.db, reads as anything but an
        /// internal failure under its own code, naming the tool, why, and that nothing was
        /// done; or when the core is asked after it.
        ///
        /// Red: in `may_reach_terminals`, answer a failed read, or a missing settings.db, with
        /// `NotAllowed`.
        #[tokio::test(flavor = "multi_thread")]
        async fn a_check_that_could_not_read_is_a_failure_of_its_own() {
            let calls = Arc::new(AtomicUsize::new(0));
            let (_core, socket) = launching(typed(Arc::clone(&calls)));
            let dir = tempfile::tempdir().expect("locks");
            let settings = settings_with(Some("orch"), &dir.path().join("hosts")).await;
            assert_eq!(
                hylla_work::terminal_authority(&settings, Some(AGENT), LAUNCH_TOOL)
                    .await
                    .expect("control: the record reads"),
                hylla_work::TerminalAuthority::Allowed
            );
            let short_id = ShortId::parse("aaaaaa").expect("a short id");
            settings
                .agent_record_set_state_text(&short_id, "paused")
                .await
                .expect("a word this build does not read");
            let unread = hylla_settings::SettingsError::UnknownAgentState {
                short_id: "aaaaaa".to_owned(),
            }
            .to_string();
            let unreadable = speaking_as(
                server(Some(&socket)).await.with_settings(settings),
                dir.path(),
                AGENT,
                Some(AGENT),
            );
            // A second name: the first one's live lock is held above.
            let unwired = speaking_as(
                server(Some(&socket)).await,
                dir.path(),
                "lead-c",
                Some("lead-c"),
            );
            for (case, serve, why) in [
                (
                    "a record whose state does not read",
                    &unreadable,
                    unread.as_str(),
                ),
                ("no settings.db", &unwired, "this serve has no settings.db"),
            ] {
                for (tool, undone) in [
                    (LIST_TOOL, "listed"),
                    (CLOSE_TOOL, "closed"),
                    (LAUNCH_TOOL, "started"),
                ] {
                    let wire = error_of(serve, tool).await;
                    assert_eq!(
                        wire.code,
                        rmcp::model::ErrorCode::INTERNAL_ERROR,
                        "{case}, {tool}: {}",
                        wire.message
                    );
                    let data = wire.data.clone().unwrap_or_default();
                    assert_eq!(
                        (data["hylla_error"].as_str(), data["tool"].as_str()),
                        (Some(TERMINAL_CHECK_FAILED), Some(tool)),
                        "{case}: {}",
                        wire.message
                    );
                    assert!(
                        wire.message
                            .contains(&format!("who may use {tool} could not be read"))
                            && wire.message.contains(why)
                            && wire.message.contains(&format!("Nothing was {undone}")),
                        "{case}: {}",
                        wire.message
                    );
                }
            }
            assert_eq!(calls.load(Ordering::SeqCst), 0, "the core was asked");
        }

        /// It fails when the start profile or the model the tool is given does not reach the
        /// core's ask as given, or reaches it under another field; when the tool's input offers
        /// a field besides the launch's own and the profile and the model; or when it takes a
        /// change to a word, a component or a variable rather than refuse it.
        ///
        /// Red: in `launch`, change `model,` in the `AgentLaunchAsk` to `model: None,`.
        #[tokio::test(flavor = "multi_thread")]
        async fn a_board_launch_gives_the_core_its_profile_and_model_and_nothing_else() {
            let heard = Arc::new(std::sync::Mutex::new(None));
            let kept = Arc::clone(&heard);
            let (_dir, socket) = launching(Box::new(move |ask: AgentLaunchAsk| {
                *kept.lock().expect("the call") = Some((ask.profile.clone(), ask.model.clone()));
                AgentLaunchAnswer::Typed {
                    short_id: "k3f9".into(),
                    name: ask.name,
                    session: "desktop-57".into(),
                    terminal: Some(57),
                    words: "started".into(),
                }
            }));
            let dir = tempfile::tempdir().expect("locks");
            let serve = orch(Some(&socket), &dir).await;
            let params = AgentLaunchParams {
                profile: Some("codex".into()),
                model: Some("m".into()),
                ..asked("b-ada")
            };
            serve.run_agent_launch(params).await.expect("typed");
            let call = heard
                .lock()
                .expect("the call")
                .take()
                .expect("the core was asked");
            assert_eq!(call, (Some("codex".to_owned()), Some("m".to_owned())));

            let tool = crate::HyllaServer::combined_tool_router()
                .list_all()
                .into_iter()
                .find(|tool| tool.name == LAUNCH_TOOL)
                .expect("the launch tool is routed");
            let schema = serde_json::Value::Object((*tool.input_schema).clone());
            let offered: std::collections::BTreeSet<&str> = schema["properties"]
                .as_object()
                .expect("the tool's fields")
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(
                offered,
                [
                    "type", "name", "prompt", "folder", "space", "profile", "model"
                ]
                .into_iter()
                .collect(),
                "{schema}"
            );
            assert_eq!(schema["additionalProperties"], false, "{schema}");

            let plain = serde_json::json!({
                "type": "builder", "name": "b", "prompt": "p", "folder": "/f",
                "profile": "codex", "model": "m"
            });
            let read: AgentLaunchParams =
                serde_json::from_value(plain.clone()).expect("the control reads");
            assert_eq!(
                (read.profile.as_deref(), read.model.as_deref()),
                (Some("codex"), Some("m"))
            );
            for (key, value) in [
                ("set", serde_json::json!(["A=1"])),
                ("unset", serde_json::json!(["B"])),
                ("use", serde_json::json!(["2=c"])),
                ("word", serde_json::json!(["1.1=x"])),
                ("add", serde_json::json!(["3=d"])),
                ("drop", serde_json::json!(["4"])),
            ] {
                let mut edited = plain.clone();
                edited[key] = value;
                assert!(
                    serde_json::from_value::<AgentLaunchParams>(edited).is_err(),
                    "the tool took {key}"
                );
            }
        }

        /// It fails when a serve started by hand reaches the core while it holds its board name
        /// by its live lock, or when an orch's launch loses what the core answered.
        #[tokio::test(flavor = "multi_thread")]
        async fn a_refused_launch_never_asks_the_core_and_an_orchs_says_what_started() {
            let calls = Arc::new(AtomicUsize::new(0));
            let (_dir, socket) = launching(typed(Arc::clone(&calls)));
            let dir = tempfile::tempdir().expect("locks");
            let by_hand = speaking_as(
                server(Some(&socket))
                    .await
                    .with_settings(settings_with(None, &dir.path().join("hosts")).await),
                dir.path(),
                AGENT,
                Some(AGENT),
            );
            let (code, message, _) = wire(
                by_hand
                    .run_agent_launch(asked("b-ada"))
                    .await
                    .expect_err("a serve started by hand"),
            );
            assert_eq!(code, TERMINAL_NOT_ALLOWED, "{message}");
            assert!(message.contains("Nothing was started"), "{message}");
            assert_eq!(calls.load(Ordering::SeqCst), 0, "the core was asked");
            drop(by_hand);

            let out = orch(Some(&socket), &dir)
                .await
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
            assert_eq!(calls.load(Ordering::SeqCst), 1);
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
            let dir = tempfile::tempdir().expect("locks");
            let orch = orch(Some(&socket), &dir).await;
            let ask = |name: &str| orch.run_agent_launch(asked(name));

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
            let locks = tempfile::tempdir().expect("locks");
            let too_old = orch(Some(&old), &locks).await;
            let (code, message, _) = wire(
                too_old
                    .run_agent_launch(asked("b-old"))
                    .await
                    .expect_err("too old"),
            );
            assert_eq!(code, "terminal-service-unsupported", "{message}");
            peered.join().expect("the old peer");
            drop(too_old);

            let lost = dir.path().join("lost.sock");
            let peered = peer(&lost, |_| {});
            let gone = orch(Some(&lost), &locks).await;
            let (code, message, data) = wire(
                gone.run_agent_launch(asked("b-lost"))
                    .await
                    .expect_err("lost"),
            );
            assert_eq!(code, "launch-unknown", "{message}");
            assert!(message.contains("b-lost"), "{message}");
            assert_eq!(data["name"], serde_json::json!("b-lost"));
            peered.join().expect("the lost peer");
            drop(gone);

            let nobody = orch(Some(&dir.path().join("none.sock")), &locks).await;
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

        /// A start reaches the host only for a locked orch. The host receives the held
        /// name as requester, distinct from the terminal name, and supplies the reply.
        #[tokio::test(flavor = "multi_thread")]
        async fn terminal_start_checks_authority_and_forwards_the_locked_requester() {
            for (role, holds_name, refusal) in [
                ("builder", true, Some("does not keep")),
                ("orch", false, Some("holds no board name by its live lock")),
                ("orch", true, None),
            ] {
                let dir = tempfile::tempdir().expect("isolated host and locks");
                let socket = dir.path().join("s.sock");
                let listener = UnixListener::bind(&socket).expect("bind the test host");
                let settings = settings_with(Some(role), &dir.path().join("hosts")).await;
                let served = server(Some(&socket)).await.with_settings(settings);
                let served = speaking_as(served, dir.path(), AGENT, holds_name.then_some(AGENT));
                let mut session = Session::start(served).await;
                let arguments = serde_json::json!({
                    "name": "build log", "folder": "/abs/lane", "command": "show-log", "space": "work"
                });
                if let Some(reason) = refusal {
                    let answer = session.call("hylla_terminal_start", arguments).await;
                    session.end().await;
                    let error = &answer["error"];
                    assert_eq!(
                        error["data"]["hylla_error"], TERMINAL_NOT_ALLOWED,
                        "{answer}"
                    );
                    let message = error["message"].as_str().expect("refusal message");
                    assert!(message.contains(reason), "{answer}");
                    listener.set_nonblocking(true).expect("nonblocking accept");
                    let missed = listener.accept().expect_err("no request to the host");
                    assert_eq!(missed.kind(), std::io::ErrorKind::WouldBlock);
                } else {
                    let host = std::thread::spawn(move || {
                        let mut stream = accept_within(&listener);
                        stream
                            .set_read_timeout(Some(TIMEOUT))
                            .expect("read timeout");
                        let frame = |s: &mut UnixStream| {
                            proto::read_frame(s).expect("read frame").expect("a frame")
                        };
                        assert_eq!(frame(&mut stream).0, Tag::Hello);
                        let (tag, body) = frame(&mut stream);
                        assert_eq!(tag, Tag::TerminalStart);
                        let ask: proto::TerminalStartAsk =
                            serde_json::from_slice(&body).expect("start ask");
                        let reply = proto::TerminalStartAnswer::Opened {
                            terminal: 57,
                            other_same_name: vec![12],
                        };
                        proto::write_json(&mut stream, Tag::TerminalStarted, &reply)
                            .expect("reply without starting a terminal");
                        ask
                    });
                    let answer = session
                        .call("hylla_terminal_start", arguments.clone())
                        .await;
                    session.end().await;
                    let ask = host.join().expect("test host received the ask");
                    let mut expected = arguments;
                    expected["asker"] = serde_json::json!(AGENT);
                    assert_eq!(serde_json::to_value(ask).expect("ask fields"), expected);
                    let reply = &answer["result"]["structuredContent"];
                    assert_eq!(reply["terminal"], 57, "{answer}");
                    assert_eq!(
                        reply["other_same_name"],
                        serde_json::json!([12]),
                        "{answer}"
                    );
                }
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn terminal_start_distinguishes_input_from_service_errors() {
            let dir = tempfile::tempdir().expect("private host");
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let mut session = Session::start(orch(Some(&socket), &dir).await).await;
            for (reason, expected) in [("invalid-folder", -32602), ("settings-unreadable", -32603)]
            {
                let listener = listener.try_clone().unwrap();
                let host = std::thread::spawn(move || {
                    let mut stream = accept_within(&listener);
                    stream.set_read_timeout(Some(TIMEOUT)).unwrap();
                    for tag in [Tag::Hello, Tag::TerminalStart] {
                        assert_eq!(proto::read_frame(&mut stream).unwrap().unwrap().0, tag);
                    }
                    let answer = proto::TerminalStartAnswer::Refused {
                        code: reason.into(),
                        words: "fixture refusal".into(),
                    };
                    proto::write_json(&mut stream, Tag::TerminalStarted, &answer).unwrap();
                });
                let answer = session
                    .call(
                        "hylla_terminal_start",
                        serde_json::json!({"name":"test", "folder":"/abs/lane", "command":":"}),
                    )
                    .await;
                host.join().unwrap();
                assert_eq!(answer["error"]["data"]["hylla_error"], reason, "{answer}");
                assert_eq!(answer["error"]["code"], expected, "{answer}");
            }
            session.end().await;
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
            let locks = tempfile::tempdir().expect("locks");
            let pinned = orch(Some(&socket), &locks).await.with_card_pin(pin);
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
