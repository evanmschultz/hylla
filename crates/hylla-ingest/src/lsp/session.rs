//! One language-server session per (declared root, language) for the length of
//! one ingest.
//!
//! A server that never finishes `initialize` within the declared bound refuses
//! the ingest: edges built without it would be a static guess published as the
//! graph. Every bound is the caller's declaration ([`SessionBounds`]); nothing
//! here picks a timeout. Sessions always close through the declared shutdown
//! bounds, including when opening or the ingest itself fails, so no server
//! outlives the ingest that started it.
//!
//! Sessions are rooted at an [`LspWorkspace`] copy of the source, never at the
//! caller's checkout, because a server writes into the tree it is rooted at.
//!
//! bage's client is synchronous, so every handshake and close runs on the
//! blocking pool, one task per session.

use std::time::Duration;

use bage::lsp::{Client, LspError};
use camino::{Utf8Path, Utf8PathBuf};
use thiserror::Error;

use crate::lsp::detect::{DetectedServer, ServerCandidate};
use crate::lsp::workspace::{LspWorkspace, WorkspaceError};
use crate::source::SourceTree;

/// Every bound a session observes, as the caller declared it.
pub use bage::lsp::ClientConfig as SessionBounds;

/// A walked code language could not get a ready server session.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LanguageServerSessionError {
    /// A server session is needed and no session bounds are declared, so no
    /// handshake could be bounded.
    #[error(
        "ingest refused: `{language}` code needs a language server session and no session \
         bounds are declared; declare them (settings key `lsp.session_bounds`)"
    )]
    BoundsUndeclared {
        /// Parser language name.
        language: String,
    },
    /// A server session is needed and no workspace root is declared, so there
    /// is nowhere to root the servers but the caller's checkout — which they
    /// would write into.
    #[error(
        "ingest refused: `{language}` code needs a language server session and no server \
         workspace root is declared; declare one so servers never write into the repository"
    )]
    WorkspaceRootUndeclared {
        /// Parser language name.
        language: String,
    },
    /// The workspace copy the servers are rooted at could not be produced.
    #[error("ingest refused: {0}")]
    Workspace(String),
    /// The declared root could not be resolved to the absolute path a server
    /// is rooted at.
    #[error("ingest refused: resolve language server root {root}: {cause}")]
    Root {
        /// The root as given.
        root: Utf8PathBuf,
        /// The OS refusal, verbatim.
        cause: String,
    },
    /// One or more servers did not start, or did not complete `initialize`
    /// within the declared bound. Every such server is named, so one run shows
    /// the user everything to fix.
    #[error(
        "ingest refused: language server(s) not ready at {root}: {}",
        servers.iter().map(ToString::to_string).collect::<Vec<_>>().join("; ")
    )]
    NotReady {
        /// Absolute root the sessions were opened at.
        root: Utf8PathBuf,
        /// Every server that was not ready, in language order; never empty.
        servers: Vec<ServerNotReady>,
    },
}

/// One server that was not ready.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error(
    "`{language}` server `{command}` did not complete `initialize` (declared \
     initialize_timeout_ms = {}): {cause}",
    initialize_timeout.as_millis()
)]
pub struct ServerNotReady {
    /// Parser language name.
    pub language: String,
    /// Executable as declared.
    pub command: String,
    /// Launch arguments as declared.
    pub args: Vec<String>,
    /// The declared handshake bound.
    pub initialize_timeout: Duration,
    /// bage's refusal, verbatim.
    pub cause: String,
}

/// A session that did not shut down within its declared bounds; bage has
/// killed and reaped the server regardless.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCloseFailure {
    /// Parser language name.
    pub language: String,
    /// Executable as declared.
    pub command: String,
    /// bage's refusal, verbatim.
    pub cause: String,
}

struct Session {
    language: String,
    server: ServerCandidate,
    client: Client,
}

/// The open sessions of one ingest, one per detected language, all rooted at
/// the same workspace copy — which outlives them and is removed with them.
pub struct LspSessions {
    root: Utf8PathBuf,
    sessions: Vec<Session>,
    /// Dropped after [`Self::close`] has awaited every shutdown, so no server
    /// is still writing when its tree is removed.
    _workspace: LspWorkspace,
}

impl LspSessions {
    /// Copies `source` into a fresh workspace under `workspace_root`, then
    /// spawns one server per detected language there, each configured with
    /// `bounds` before any request. No handshake yet: [`Self::initialize`]
    /// does that, so the owner holds every spawned server before any can fail
    /// to become ready. A spawn failure closes the servers already started.
    ///
    /// # Errors
    /// [`LanguageServerSessionError::Workspace`] when the copy cannot be
    /// produced; [`LanguageServerSessionError::Root`] when it does not
    /// resolve; [`LanguageServerSessionError::NotReady`] when a server does
    /// not spawn.
    pub async fn start(
        source: &SourceTree,
        workspace_root: &Utf8Path,
        detected: &[DetectedServer],
        bounds: SessionBounds,
    ) -> Result<Self, LanguageServerSessionError> {
        let workspace = LspWorkspace::open(workspace_root, source)
            .map_err(|e: WorkspaceError| LanguageServerSessionError::Workspace(e.to_string()))?;
        let absolute = std::fs::canonicalize(workspace.root())
            .map_err(|e| e.to_string())
            .and_then(|p| Utf8PathBuf::from_path_buf(p).map_err(|p| format!("non-UTF-8 {p:?}")))
            .map_err(|cause| LanguageServerSessionError::Root {
                root: workspace.root().to_owned(),
                cause,
            })?;
        let mut started = Self {
            root: absolute,
            sessions: Vec::with_capacity(detected.len()),
            _workspace: workspace,
        };
        for DetectedServer { language, server } in detected {
            let argv: Vec<String> = std::iter::once(server.command.clone())
                .chain(server.args.iter().cloned())
                .collect();
            match Client::new_stdio(&argv) {
                Ok(mut client) => {
                    client.configure(bounds);
                    started.sessions.push(Session {
                        language: language.clone(),
                        server: server.clone(),
                        client,
                    });
                }
                Err(e) => {
                    let error = LanguageServerSessionError::NotReady {
                        root: started.root.clone(),
                        servers: vec![not_ready(language, server, &bounds, &e)],
                    };
                    started.close().await;
                    return Err(error);
                }
            }
        }
        Ok(started)
    }

    /// OS process ids of the running servers, in language order.
    pub fn server_pids(&self) -> Vec<u32> {
        self.sessions
            .iter()
            .filter_map(|s| s.client.server_pid())
            .collect()
    }

    /// Runs every handshake concurrently, each under its declared
    /// `initialize_timeout`. Every refusal is returned, in language order; the
    /// sessions stay owned by `self`, whose owner closes them.
    ///
    /// # Errors
    /// [`LanguageServerSessionError::NotReady`] naming each language, server
    /// and declared bound.
    pub async fn initialize(&mut self) -> Result<(), LanguageServerSessionError> {
        let root_uri = bage::lsp::file_uri(self.root.as_str()).to_string();
        let sessions = std::mem::take(&mut self.sessions);
        let tasks: Vec<_> = sessions
            .into_iter()
            .map(|mut session| {
                let root_uri = root_uri.clone();
                tokio::task::spawn_blocking(move || {
                    let outcome = session.client.initialize(&root_uri);
                    (session, outcome)
                })
            })
            .collect();
        let mut servers = Vec::new();
        for task in tasks {
            let (session, outcome) = task
                .await
                .expect("a language server handshake task panicked");
            if let Err(e) = outcome {
                servers.push(not_ready(
                    &session.language,
                    &session.server,
                    &session.client.config(),
                    &e,
                ));
            }
            self.sessions.push(session);
        }
        if servers.is_empty() {
            Ok(())
        } else {
            Err(LanguageServerSessionError::NotReady {
                root: self.root.clone(),
                servers,
            })
        }
    }

    /// Shuts every session down concurrently through its declared
    /// `shutdown_timeout`, `exit_deadline` and `exit_poll`; a server still
    /// running past them is killed. Returns the sessions that did not shut
    /// down in order.
    pub async fn close(self) -> Vec<SessionCloseFailure> {
        let tasks: Vec<_> = self
            .sessions
            .into_iter()
            .map(|mut session| {
                tokio::task::spawn_blocking(move || {
                    let outcome = session.client.close();
                    (session.language, session.server.command, outcome)
                })
            })
            .collect();
        let mut failures = Vec::new();
        for task in tasks {
            let (language, command, outcome) =
                task.await.expect("a language server close task panicked");
            if let Err(e) = outcome {
                failures.push(SessionCloseFailure {
                    language,
                    command,
                    cause: e.to_string(),
                });
            }
        }
        // Explicit, and ordered after every shutdown has been awaited: a
        // workspace removed while a server is still running would race the
        // writes this whole indirection exists to contain.
        drop(self._workspace);
        failures
    }
}

fn not_ready(
    language: &str,
    server: &ServerCandidate,
    bounds: &SessionBounds,
    cause: &LspError,
) -> ServerNotReady {
    ServerNotReady {
        language: language.to_owned(),
        command: server.command.clone(),
        args: server.args.clone(),
        initialize_timeout: bounds.initialize_timeout,
        cause: cause.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detected(language: &str, command: &str, args: &[&str]) -> DetectedServer {
        DetectedServer {
            language: language.to_owned(),
            server: ServerCandidate {
                command: command.to_owned(),
                args: args.iter().map(|a| (*a).to_owned()).collect(),
                install_hint: None,
            },
        }
    }

    /// An empty source plus the base its workspace copy is minted under; both
    /// tempdirs are returned so they outlive the sessions.
    fn world() -> (
        tempfile::TempDir,
        tempfile::TempDir,
        SourceTree,
        Utf8PathBuf,
    ) {
        let source_dir = tempfile::TempDir::new().expect("tempdir");
        let base_dir = tempfile::TempDir::new().expect("tempdir");
        let source = SourceTree::dir(
            Utf8Path::from_path(source_dir.path())
                .expect("utf8 tempdir")
                .to_owned(),
        );
        let base = Utf8Path::from_path(base_dir.path())
            .expect("utf8 tempdir")
            .to_owned();
        (source_dir, base_dir, source, base)
    }

    fn short_bounds(initialize_timeout: Duration) -> SessionBounds {
        SessionBounds {
            initialize_timeout,
            call_timeout: Duration::from_secs(5),
            rename_deadline: Duration::from_secs(5),
            rename_retry: Duration::from_millis(50),
            query_deadline: Duration::from_secs(5),
            query_retry: Duration::from_millis(50),
            ready_deadline: Duration::from_secs(5),
            ready_retry: Duration::from_millis(50),
            shutdown_timeout: Duration::from_millis(200),
            exit_deadline: Duration::from_millis(200),
            exit_poll: Duration::from_millis(20),
        }
    }

    fn alive(pid: u32) -> bool {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .expect("run kill -0")
            .success()
    }

    /// The declared bound is what fires, the refusal names language, server
    /// and bound, and closing reaps the server that never answered.
    #[tokio::test(flavor = "multi_thread")]
    async fn never_ready_server_refuses_by_declared_bound_and_close_reaps_it() {
        let (_source_dir, _base_dir, source, base) = world();
        let mut sessions = LspSessions::start(
            &source,
            &base,
            &[detected("rust", "sleep", &["3600"])],
            short_bounds(Duration::from_millis(40)),
        )
        .await
        .expect("sleep spawns");
        let pids = sessions.server_pids();
        assert_eq!(pids.len(), 1);

        let started = std::time::Instant::now();
        let err = sessions
            .initialize()
            .await
            .expect_err("sleep never answers initialize");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "a 40 ms declared bound took {:?}",
            started.elapsed()
        );
        let text = err.to_string();
        for needle in [
            "`rust`",
            "`sleep`",
            "initialize_timeout_ms = 40",
            "no response after 40ms",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in {text}");
        }

        assert!(alive(pids[0]), "the server runs until its owner closes it");
        let failures = sessions.close().await;
        assert_eq!(failures.len(), 1, "sleep never answers shutdown either");
        assert!(!alive(pids[0]), "close left `sleep` running");
    }

    /// Every server that is not ready is named, not only the first.
    #[tokio::test(flavor = "multi_thread")]
    async fn every_not_ready_server_is_named() {
        let (_source_dir, _base_dir, source, base) = world();
        let mut sessions = LspSessions::start(
            &source,
            &base,
            &[
                detected("go", "sleep", &["3600"]),
                detected("rust", "sleep", &["3601"]),
            ],
            short_bounds(Duration::from_millis(40)),
        )
        .await
        .expect("sleep spawns");
        let err = sessions.initialize().await.expect_err("neither answers");
        sessions.close().await;
        let LanguageServerSessionError::NotReady { servers, .. } = &err else {
            panic!("expected NotReady, got {err:?}");
        };
        let named: Vec<(&str, &[String])> = servers
            .iter()
            .map(|s| (s.language.as_str(), s.args.as_slice()))
            .collect();
        assert_eq!(
            named,
            [
                ("go", &["3600".to_owned()][..]),
                ("rust", &["3601".to_owned()][..])
            ]
        );
    }

    /// A spawn failure after other servers started closes those servers.
    #[tokio::test(flavor = "multi_thread")]
    async fn spawn_failure_closes_the_servers_already_started() {
        let (_source_dir, _base_dir, source, base) = world();
        let err = LspSessions::start(
            &source,
            &base,
            &[
                detected("go", "sleep", &["3600"]),
                detected("rust", "hylla-ingest-session-absent-server", &[]),
            ],
            short_bounds(Duration::from_millis(40)),
        )
        .await
        .err()
        .expect("the absent server refuses");
        assert!(
            matches!(&err, LanguageServerSessionError::NotReady { servers, .. }
                if servers.len() == 1 && servers[0].language == "rust"),
            "{err:?}"
        );
        let leftover = std::process::Command::new("pgrep")
            .args(["-P", &std::process::id().to_string(), "sleep"])
            .output()
            .expect("run pgrep");
        assert!(
            leftover.stdout.is_empty(),
            "a started server outlived the refused start: {}",
            String::from_utf8_lossy(&leftover.stdout)
        );
    }
}
