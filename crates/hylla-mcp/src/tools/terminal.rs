//! `hylla_terminal_{list,close}` — the orchestrator's view of the desktop's
//! terminals, and ending one. Every terminal is the desktop's; the
//! desktop's Settings and the phone list and close the same ones, by the same
//! number, through the same daemon.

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

#[cfg(not(unix))]
fn list(_service: &TerminalService) -> Result<TerminalListOutput, TerminalToolError> {
    Err(TerminalToolError::Unsupported)
}

#[cfg(not(unix))]
fn close(_service: &TerminalService, _id: u32) -> Result<TerminalCloseOutput, TerminalToolError> {
    Err(TerminalToolError::Unsupported)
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
}
