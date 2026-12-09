//! `hylla terminal {list,start,close}`: the desktop's terminals from a shell, through
//! the same terminal service the desktop app, its phone and MCP use.
//! The service is the one on this data root; another root's terminals are
//! never reached.

use std::time::Duration;

use anyhow::Context;
use serde::Serialize;

use crate::cmd::common;

/// The `terminal` subcommand tree.
#[derive(Debug, clap::Args)]
pub struct TerminalArgs {
    #[command(subcommand)]
    pub action: TerminalAction,
}

#[derive(Debug, clap::Subcommand)]
pub enum TerminalAction {
    /// Lists every terminal: its number, name, the program in its foreground
    /// and that program's folder, its age and how long it has been idle.
    List,
    /// Starts a named terminal. Pass the program and its arguments after `--`.
    Start {
        #[arg(long)]
        name: String,
        #[arg(long)]
        folder: String,
        #[arg(long)]
        space: Option<String>,
        /// Literal words, not a shell expression. The service logs the command.
        #[arg(last = true, required = true, value_name = "WORD")]
        command: Vec<String>,
    },
    /// Ends one terminal by its number. Its shell and everything running in
    /// it are hung up, as when its window closes, and whatever ignores the
    /// hang-up is killed after the declared grace; unsaved work in it is lost.
    Close {
        /// The terminal's number, as `hylla terminal list` shows it.
        id: u32,
        /// Says you mean it: without it nothing is closed.
        #[arg(long)]
        yes: bool,
    },
}

/// One terminal, for `--json` and the human list.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct TerminalEntry {
    pub id: u32,
    pub pid: u32,
    pub name: Option<String>,
    pub command: Option<String>,
    pub folder: Option<String>,
    pub age_secs: Option<u64>,
    pub idle_secs: Option<u64>,
    pub ended: Option<i32>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum TerminalReport {
    List {
        /// The terminal service's socket: one per data root.
        service: String,
        /// False when no service runs there: none ever ran, or the one that
        /// ran stopped and its terminals ended with it.
        service_running: bool,
        terminals: Vec<TerminalEntry>,
        /// Sessions the service holds that the desktop app did not name.
        other_sessions: Vec<String>,
    },
    Started {
        terminal: u32,
        other_same_name: Vec<u32>,
    },
    Closed {
        id: u32,
        /// The shell that was hung up, when it was still running.
        hung_up_pid: Option<u32>,
    },
}

impl TerminalReport {
    pub fn human(&self) -> String {
        match self {
            Self::List {
                service,
                service_running: false,
                ..
            } => format!(
                "0 terminals: no terminal service is running on {service}. If one ran, it has \
                 stopped, and any terminals it held ended with it. The desktop app starts it \
                 again when a terminal opens"
            ),
            Self::List {
                service,
                terminals,
                other_sessions,
                ..
            } if terminals.is_empty() && other_sessions.is_empty() => format!(
                "0 terminals: the terminal service on {service} is running and holds no terminals"
            ),
            Self::List {
                service,
                terminals,
                other_sessions,
                ..
            } => {
                let mut out = format!("{} terminal(s) on {service}", terminals.len());
                for t in terminals {
                    let what = match (&t.command, &t.folder) {
                        (Some(c), Some(f)) => format!("{c} in {f}"),
                        (Some(c), None) => c.clone(),
                        (None, Some(f)) => format!("in {f}"),
                        (None, None) => "nothing it can name".to_owned(),
                    };
                    out.push_str(&format!("\n  {} ", t.id));
                    if let Some(name) = &t.name {
                        out.push_str(&format!("\"{name}\" "));
                    }
                    out.push_str(&format!("pid {}: {what}", t.pid));
                    if let Some(age) = t.age_secs {
                        out.push_str(&format!(", started {} ago", span(age)));
                    }
                    if let Some(idle) = t.idle_secs {
                        out.push_str(&format!(", idle {}", span(idle)));
                    }
                    if let Some(code) = t.ended {
                        out.push_str(&format!(", ENDED (exit {code})"));
                    }
                }
                for other in other_sessions {
                    out.push_str(&format!("\n  (not a desktop terminal) {other}"));
                }
                out
            }
            Self::Started {
                terminal,
                other_same_name,
            } => {
                let mut text = format!("started terminal {terminal}");
                if !other_same_name.is_empty() {
                    let numbers = other_same_name
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>();
                    text.push_str(&format!("; also named the same: {}", numbers.join(", ")));
                }
                text
            }
            Self::Closed {
                id,
                hung_up_pid: Some(pid),
            } => format!(
                "closed terminal {id}: its shell (pid {pid}) and everything in it were hung up, \
                 and whatever ignores that is killed after the grace"
            ),
            Self::Closed {
                id,
                hung_up_pid: None,
            } => format!("closed terminal {id}: it had already ended"),
        }
    }
}

/// A duration a reader takes in at a glance.
fn span(secs: u64) -> String {
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h {}m", s / 3600, (s % 3600) / 60),
        s => format!("{}d {}h", s / 86_400, (s % 86_400) / 3600),
    }
}

/// Runs a `terminal` action against the service on `env`'s data root, under
/// the reply bound settings.db declares for it.
pub async fn run(env: &common::HostEnv, args: TerminalArgs) -> anyhow::Result<TerminalReport> {
    let socket = common::root_dirs(env)?.terminal_sessions_socket().path;
    let settings = common::settings_for_read(env).await?;
    let bounds = settings
        .terminal_sessions()
        .await
        .context("read the terminal_sessions bounds")?
        .context(
            "settings.db declares no `terminal_sessions` bounds; the desktop app declares them \
             when it first starts on this data root",
        )?;
    let timeout = Duration::from_millis(bounds.connect_timeout_ms.get());
    let close_grace = Duration::from_millis(bounds.close_grace_ms.get());
    act(socket.as_std_path(), timeout, close_grace, args.action)
}

/// `close_grace`: how long a closed terminal's processes have after its
/// hang-up before the rest of its session is killed.
#[cfg(unix)]
fn act(
    socket: &std::path::Path,
    timeout: Duration,
    close_grace: Duration,
    action: TerminalAction,
) -> anyhow::Result<TerminalReport> {
    use hylla_sessions::ClientError;
    use hylla_sessions::terminals::{self, Closed};
    let failed = |e: ClientError| -> anyhow::Error {
        anyhow::Error::new(e).context(format!("the terminal service on {}", socket.display()))
    };
    match action {
        TerminalAction::List => {
            let (listed, others) = match terminals::list(socket, timeout) {
                Ok(found) => found,
                Err(ClientError::DaemonNotRunning { .. }) => {
                    return Ok(TerminalReport::List {
                        service: socket.display().to_string(),
                        service_running: false,
                        terminals: Vec::new(),
                        other_sessions: Vec::new(),
                    });
                }
                Err(e) => return Err(failed(e)),
            };
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
            let since = |ms: Option<u64>| ms.map(|ms| now.saturating_sub(ms) / 1000);
            Ok(TerminalReport::List {
                service: socket.display().to_string(),
                service_running: true,
                terminals: listed
                    .into_iter()
                    .map(|t| TerminalEntry {
                        id: t.id,
                        pid: t.listed.pid,
                        name: t.listed.name,
                        command: t.listed.command,
                        folder: t.listed.folder,
                        age_secs: since(t.listed.started_ms),
                        idle_secs: since(t.listed.output_ms),
                        ended: t
                            .listed
                            .exited
                            .map(|e| e.code.or(e.signal.map(|signal| 128 + signal)).unwrap_or(-1)),
                    })
                    .collect(),
                other_sessions: others.into_iter().map(|l| l.session).collect(),
            })
        }
        TerminalAction::Start {
            name,
            folder,
            space,
            command,
        } => {
            use hylla_sessions::{AgentLaunchError, TerminalStartAnswer, TerminalStartAsk};
            anyhow::ensure!(
                command.first().is_some_and(|word| !word.is_empty()),
                "the program name must not be empty"
            );
            let line = command
                .iter()
                .map(|word| format!("'{}'", word.replace('\'', "'\\''")))
                .collect::<Vec<_>>()
                .join(" ");
            let ask = TerminalStartAsk {
                name,
                folder,
                space,
                command: line,
                asker: None,
            };
            match hylla_sessions::terminal_start(socket, &ask, timeout) {
                Ok(TerminalStartAnswer::Opened {
                    terminal,
                    other_same_name,
                }) => Ok(TerminalReport::Started {
                    terminal,
                    other_same_name,
                }),
                Ok(TerminalStartAnswer::Refused { code, words }) => {
                    anyhow::bail!("{code}: {words}")
                }
                Ok(TerminalStartAnswer::Unknown {
                    terminal, words, ..
                }) => anyhow::bail!(
                    "terminal {terminal}: {words}; check `hylla terminal list` before starting again"
                ),
                Err(AgentLaunchError::MayHaveStarted(e)) => anyhow::bail!(
                    "command may have started: {e}; check `hylla terminal list` before starting again"
                ),
                Err(e) => Err(anyhow::Error::new(e)
                    .context(format!("the terminal service on {}", socket.display()))),
            }
        }
        TerminalAction::Close { id, yes } => {
            if !yes {
                anyhow::bail!(
                    "closing terminal {id} hangs up its shell and everything running in it, and \
                     unsaved work in it is lost; run it again with --yes to close it"
                );
            }
            match terminals::close(socket, id, close_grace, timeout) {
                Ok(Closed::HungUp { pid }) => Ok(TerminalReport::Closed {
                    id,
                    hung_up_pid: Some(pid),
                }),
                Ok(Closed::Forgotten) => Ok(TerminalReport::Closed {
                    id,
                    hung_up_pid: None,
                }),
                Err(
                    terminals::CloseError::NoSuchTerminal(_)
                    | terminals::CloseError::Client(ClientError::DaemonNotRunning { .. }),
                ) => anyhow::bail!(
                    "there is no terminal {id}; `hylla terminal list` shows which are running"
                ),
                Err(terminals::CloseError::Client(e)) => Err(failed(e)),
            }
        }
    }
}

#[cfg(not(unix))]
fn act(
    _socket: &std::path::Path,
    _timeout: Duration,
    _close_grace: Duration,
    _action: TerminalAction,
) -> anyhow::Result<TerminalReport> {
    anyhow::bail!("terminals are held by the terminal service, which runs on macOS and Linux only")
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(5);
    const GRACE: Duration = Duration::from_millis(300);

    fn daemon() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::Builder::new().prefix("hc").tempdir().unwrap();
        let socket = dir.path().join("s.sock");
        let daemon = hylla_sessions::Daemon::bind(hylla_sessions::Config {
            socket: socket.clone(),
            client_write_timeout: TIMEOUT,
            open_timeout: TIMEOUT,
            input_timeout: TIMEOUT,
            relaunch: None,
        })
        .unwrap();
        std::thread::spawn(move || daemon.serve());
        let deadline = Instant::now() + TIMEOUT;
        while UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "the daemon never listened");
            std::thread::sleep(Duration::from_millis(10));
        }
        (dir, socket)
    }

    /// The list names a real terminal; a close without `--yes` ends nothing,
    /// and one with it hangs the shell up.
    #[test]
    fn list_then_a_confirmed_close_ends_the_terminal_and_an_unconfirmed_one_does_not() {
        let (_dir, socket) = daemon();
        let work = tempfile::tempdir().unwrap();
        let client = hylla_sessions::Client::open(
            &socket,
            &hylla_sessions::Open {
                session: hylla_sessions::terminals::session_name(5),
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
        .unwrap();
        let pid = client.attached().pid;
        let report = act(&socket, TIMEOUT, GRACE, TerminalAction::List).unwrap();
        let TerminalReport::List { terminals, .. } = &report else {
            panic!("{report:?}")
        };
        assert_eq!(
            terminals.iter().map(|t| (t.id, t.pid)).collect::<Vec<_>>(),
            [(5, pid)]
        );
        assert!(
            report.human().contains(&format!("5 pid {pid}")),
            "{}",
            report.human()
        );

        let refused = act(
            &socket,
            TIMEOUT,
            GRACE,
            TerminalAction::Close { id: 5, yes: false },
        )
        .expect_err("unconfirmed");
        assert!(refused.to_string().contains("--yes"), "{refused}");
        let TerminalReport::List { terminals, .. } =
            act(&socket, TIMEOUT, GRACE, TerminalAction::List).unwrap()
        else {
            panic!()
        };
        assert_eq!(terminals.len(), 1, "an unconfirmed close closed it");

        let closed = act(
            &socket,
            TIMEOUT,
            GRACE,
            TerminalAction::Close { id: 5, yes: true },
        )
        .unwrap();
        assert!(matches!(
            closed,
            TerminalReport::Closed {
                id: 5,
                hung_up_pid: Some(p)
            } if p == pid
        ));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let TerminalReport::List { terminals, .. } =
                act(&socket, TIMEOUT, GRACE, TerminalAction::List).unwrap()
            else {
                panic!()
            };
            if terminals.is_empty() {
                break;
            }
            assert!(Instant::now() < deadline, "the shell outlived its close");
            std::thread::sleep(Duration::from_millis(20));
        }
        let gone = act(
            &socket,
            TIMEOUT,
            GRACE,
            TerminalAction::Close { id: 5, yes: true },
        )
        .expect_err("gone");
        assert!(gone.to_string().contains("no terminal 5"), "{gone}");
    }

    /// No service on the socket: no terminals, said as such, and a close
    /// names the number as no terminal.
    #[test]
    fn with_no_service_running_there_are_no_terminals_and_it_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("none.sock");
        let report = act(&socket, TIMEOUT, GRACE, TerminalAction::List).unwrap();
        assert!(
            matches!(
                &report,
                TerminalReport::List { service_running: false, terminals, .. } if terminals.is_empty()
            ),
            "{report:?}"
        );
        assert!(report.human().contains("no terminal service is running"));
        let none = act(
            &socket,
            TIMEOUT,
            GRACE,
            TerminalAction::Close { id: 4, yes: true },
        )
        .expect_err("nothing to close");
        assert!(none.to_string().contains("no terminal 4"), "{none}");
    }

    /// A service that was killed leaves its socket behind and holds nothing;
    /// a service started again holds no terminal. Neither is told that no
    /// terminal ever ran.
    #[test]
    fn a_killed_or_restarted_service_is_never_said_to_have_run_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("killed.sock");
        drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
        let killed = act(&socket, TIMEOUT, GRACE, TerminalAction::List)
            .unwrap()
            .human();
        assert!(
            !killed.contains("since the machine started")
                && killed.contains("has stopped, and any terminals it held ended with it"),
            "{killed}"
        );

        let (_dir, socket) = daemon();
        let restarted = act(&socket, TIMEOUT, GRACE, TerminalAction::List)
            .unwrap()
            .human();
        assert!(
            restarted.contains("is running and holds no terminals"),
            "{restarted}"
        );
    }

    /// Sessions the desktop did not name are still the service's: a list with
    /// no desktop terminal names every one of them, not "holds no terminals".
    #[test]
    fn other_sessions_are_listed_when_no_desktop_terminal_is_held() {
        let report = TerminalReport::List {
            service: "s.sock".to_owned(),
            service_running: true,
            terminals: Vec::new(),
            other_sessions: vec!["agent-1".to_owned(), "agent-2".to_owned()],
        };
        let text = report.human();
        assert!(
            text.contains("\n  (not a desktop terminal) agent-1")
                && text.contains("\n  (not a desktop terminal) agent-2")
                && !text.contains("holds no terminals"),
            "{text}"
        );
    }

    #[test]
    fn spans_read_at_a_glance() {
        assert_eq!(
            [0, 59, 60, 3599, 3600, 86_399, 86_400, 90_061].map(span),
            [
                "0s", "59s", "1m", "59m", "1h 0m", "23h 59m", "1d 0h", "1d 1h"
            ]
        );
    }
}
