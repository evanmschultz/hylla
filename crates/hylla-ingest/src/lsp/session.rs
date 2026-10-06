//! One language-server session per (root, language); how long a set of them
//! lives is [`crate::lsp::pool`]'s declaration.
//!
//! A server that never finishes `initialize` within the declared bound refuses
//! the ingest: edges built without it would be a static guess published as the
//! graph. Every bound is the caller's declaration ([`SessionBounds`]); nothing
//! here picks a timeout. Sessions close through the declared shutdown bounds,
//! including when opening fails, so no server outlives its owner.
//!
//! Sessions are rooted at an [`LspWorkspace`] copy of the source, never at the
//! caller's checkout, because a server writes into the tree it is rooted at.
//!
//! bage's client is synchronous, so every handshake and close runs on the
//! blocking pool, one task per session.

use std::fmt;
use std::num::NonZeroUsize;
use std::sync::Arc;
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
         bounds are declared; declare the shipped ones with `hylla settings reset \
         lsp.session_bounds`"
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
    /// A server session is needed and no session pool policy is declared, so
    /// nothing says how long a session may outlive its ingest.
    #[error(
        "ingest refused: `{language}` code needs a language server session and no session \
         pool policy is declared; declare the shipped one with `hylla settings reset \
         lsp.session_pool`"
    )]
    PoolPolicyUndeclared {
        /// Parser language name.
        language: String,
    },
    /// Another ingest of the same artifact branch and source root holds its
    /// session; one server never serves two ingests at once.
    #[error(
        "ingest refused: the language server session of `{artifact_id}@{branch}` at {root} \
         is held by another ingest"
    )]
    SessionInUse {
        /// The artifact id.
        artifact_id: String,
        /// The declared branch.
        branch: String,
        /// The source root the session was keyed by.
        root: Utf8PathBuf,
    },
    /// A file of a served language lies under none of that language's declared
    /// root markers, so its server could never load it into a project and every
    /// answer about it would be empty.
    #[error(
        "ingest refused: `{language}` file {path} is under no project root its server can load: \
         none of the declared root markers {root_markers:?} is in its directory or any directory \
         above it up to the ingest root ({unserved_files} such file(s)); add the project file or \
         declare the markers (settings `lsp_servers.root_markers`){}",
        CommittedOnly(*committed_tree_only)
    )]
    LayoutUnserved {
        /// Parser language name.
        language: String,
        /// The first such file in path order, root-relative.
        path: Utf8PathBuf,
        /// The markers declared for the language.
        root_markers: Vec<String>,
        /// How many files of the language are unserved, `path` included.
        unserved_files: usize,
        /// Whether the source is a committed tree, whose UNTRACKED files the
        /// server never sees. Load-bearing for C and C++: `compile_commands.json`
        /// is generated into an ignored build directory by convention, so a
        /// checkout that looks served is not, and only the message can say so.
        committed_tree_only: bool,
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

/// The clause a committed-tree source adds to [`LanguageServerSessionError::LayoutUnserved`].
///
/// A git ingest reads the declared branch, so a marker present in the working
/// copy but not committed is invisible to both the check and the server. Naming
/// that is the difference between a refusal a user can act on and one that looks
/// wrong to anyone who can see the file on disk.
struct CommittedOnly(bool);

impl fmt::Display for CommittedOnly {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.0 {
            return Ok(());
        }
        f.write_str(
            ". This ingest reads the declared branch, so an UNCOMMITTED or ignored marker does \
             not count — a generated `compile_commands.json` under an ignored build directory is \
             the common case. Commit a marker, or ingest the directory instead of the branch",
        )
    }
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

/// What [`LspSessions::run_each`] produced on one session.
pub(crate) struct SessionOutput<T> {
    /// Parser language name.
    pub(crate) language: String,
    /// Executable as declared.
    pub(crate) command: String,
    /// The work's result.
    pub(crate) output: T,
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
    /// The declared per-request wait every session was configured with.
    call_timeout: Duration,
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
        bounds: &SessionBounds,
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
        let home = std::fs::canonicalize(workspace.home()).map_err(|e| {
            LanguageServerSessionError::Root {
                root: workspace.home().to_owned(),
                cause: e.to_string(),
            }
        })?;
        let mut started = Self {
            root: absolute,
            sessions: Vec::with_capacity(detected.len()),
            call_timeout: bounds.call_timeout,
            _workspace: workspace,
        };
        for DetectedServer { language, server } in detected {
            let argv: Vec<String> = std::iter::once(server.command.clone())
                .chain(server.args.iter().cloned())
                .collect();
            // Started IN the workspace copy: a toolchain manager's proxy picks
            // its toolchain from the working directory, and the copy carries
            // the ingested commit's own pin. Started anywhere else, the server
            // runs whatever toolchain the caller's directory names, and a
            // server that cannot build the project answers with edges missing.
            let spawned = if server.private_home {
                Client::new_stdio_in_with_env(
                    &argv,
                    started.root.as_std_path(),
                    private_home_env(&home),
                )
            } else {
                Client::new_stdio_in(&argv, started.root.as_std_path())
            };
            match spawned {
                Ok(mut client) => {
                    // `Client::configure` consumes the config and each session
                    // owns its own, so the borrow cannot reach the call. The
                    // handshake members come from the CANDIDATE, so two servers
                    // of one language each get the options declared for it.
                    client.configure(server.handshake(bounds));
                    started.sessions.push(Session {
                        language: language.clone(),
                        server: server.clone(),
                        client,
                    });
                }
                Err(e) => {
                    let error = LanguageServerSessionError::NotReady {
                        root: started.root.clone(),
                        servers: vec![not_ready(language, server, bounds, &e)],
                    };
                    started.close().await;
                    return Err(error);
                }
            }
        }
        Ok(started)
    }

    /// The absolute root every server was opened at.
    pub fn root(&self) -> &Utf8Path {
        &self.root
    }

    /// The declared wait for each request's response, as every session was
    /// configured.
    pub(crate) fn call_timeout(&self) -> Duration {
        self.call_timeout
    }

    /// The parser language of every session, in language order.
    pub fn languages(&self) -> impl Iterator<Item = &str> {
        self.sessions.iter().map(|s| s.language.as_str())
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

    /// Runs `work` once per session on the blocking pool, at most
    /// `parallelism` sessions at once: bage's client is synchronous, so a
    /// session is the unit of concurrency. Results come back in language
    /// order, each with its language and server command, and every session
    /// stays owned by `self`.
    pub(crate) async fn run_each<T, F>(
        &mut self,
        parallelism: NonZeroUsize,
        work: F,
    ) -> Vec<SessionOutput<T>>
    where
        T: Send + 'static,
        F: Fn(&str, &mut Client) -> T + Send + Sync + 'static,
    {
        let work = Arc::new(work);
        let sessions = std::mem::take(&mut self.sessions);
        let mut finished: Vec<Option<(Session, T)>> = sessions.iter().map(|_| None).collect();
        let mut pending = sessions.into_iter().enumerate();
        let mut running = tokio::task::JoinSet::new();
        loop {
            while running.len() < parallelism.get() {
                let Some((index, mut session)) = pending.next() else {
                    break;
                };
                let work = Arc::clone(&work);
                running.spawn_blocking(move || {
                    let output = work(&session.language, &mut session.client);
                    (index, session, output)
                });
            }
            let Some(joined) = running.join_next().await else {
                break;
            };
            let (index, session, output) = joined.expect("a language server query task panicked");
            finished[index] = Some((session, output));
        }
        let mut outputs = Vec::with_capacity(finished.len());
        for (session, output) in finished.into_iter().flatten() {
            outputs.push(SessionOutput {
                language: session.language.clone(),
                command: session.server.command.clone(),
                output,
            });
            self.sessions.push(session);
        }
        outputs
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

/// Every variable a Unix program reads a per-user directory from, each pointed
/// inside `home`: `HOME`, and the XDG base directories that outrank it where
/// they are set.
fn private_home_env(home: &std::path::Path) -> [(&'static str, std::path::PathBuf); 5] {
    [
        ("HOME", home.to_path_buf()),
        ("XDG_CACHE_HOME", home.join(".cache")),
        ("XDG_CONFIG_HOME", home.join(".config")),
        ("XDG_DATA_HOME", home.join(".local/share")),
        ("XDG_STATE_HOME", home.join(".local/state")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detected(language: &str, command: &str, args: &[&str]) -> DetectedServer {
        DetectedServer {
            language: language.to_owned(),
            server: ServerCandidate::new(command, args.iter().map(|a| (*a).to_owned()).collect()),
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
            process_id: Some(std::process::id()),
            initialization_options: None,
            experimental_capabilities: None,
            ready_failures: Vec::new(),
            ready_signals: Vec::new(),
            diagnostic_failures: Vec::new(),
            hover_content_format: SessionBounds::default().hover_content_format,
            stderr_tail_bytes: 16 * 1024,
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
            &short_bounds(Duration::from_millis(40)),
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
            &short_bounds(Duration::from_millis(40)),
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

    /// The declared parallelism is the most sessions ever worked at once, and
    /// every session is worked and kept, in language order.
    #[tokio::test(flavor = "multi_thread")]
    async fn run_each_never_exceeds_the_declared_parallelism() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let (_source_dir, _base_dir, source, base) = world();
        let languages = ["go", "python", "rust", "typescript"];
        let detected: Vec<DetectedServer> = languages
            .iter()
            .map(|l| detected(l, "sleep", &["3600"]))
            .collect();
        for (declared, peak_expected) in [(1, 1), (2, 2), (8, 4)] {
            let mut sessions =
                LspSessions::start(&source, &base, &detected, &short_bounds(Duration::MAX))
                    .await
                    .expect("sleep spawns");
            let active = Arc::new(AtomicUsize::new(0));
            let peak = Arc::new(AtomicUsize::new(0));
            let (a, p) = (Arc::clone(&active), Arc::clone(&peak));
            let outputs = sessions
                .run_each(NonZeroUsize::new(declared).unwrap(), move |language, _| {
                    let now = a.fetch_add(1, Ordering::SeqCst) + 1;
                    p.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(150));
                    a.fetch_sub(1, Ordering::SeqCst);
                    language.to_owned()
                })
                .await;
            let order: Vec<&str> = outputs.iter().map(|o| o.output.as_str()).collect();
            assert_eq!(order, languages);
            assert_eq!(sessions.server_pids().len(), languages.len());
            assert_eq!(
                peak.load(Ordering::SeqCst),
                peak_expected,
                "declared parallelism {declared}"
            );
            sessions.close().await;
        }
    }

    /// Each server runs in the workspace copy, not in the caller's directory:
    /// a toolchain proxy picks its toolchain from there.
    #[tokio::test(flavor = "multi_thread")]
    async fn every_server_starts_in_the_workspace_copy() {
        let (_source_dir, _base_dir, source, base) = world();
        let out_dir = tempfile::TempDir::new().expect("tempdir");
        let out = out_dir.path().join("cwd");
        let out_arg = out.to_str().expect("utf8 tempdir").to_owned();
        let sessions = LspSessions::start(
            &source,
            &base,
            &[detected(
                "rust",
                "sh",
                &["-c", "pwd -P > \"$0\"; exec sleep 3600", &out_arg],
            )],
            &short_bounds(Duration::MAX),
        )
        .await
        .expect("sh spawns");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let written = loop {
            match std::fs::read_to_string(&out) {
                Ok(text) if text.ends_with('\n') => break text,
                _ if std::time::Instant::now() > deadline => panic!("server never wrote its cwd"),
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        let root = sessions.root().to_owned();
        sessions.close().await;
        assert_eq!(written.trim_end(), root.as_str());
        let caller = std::env::current_dir().expect("cwd");
        assert_ne!(
            std::path::Path::new(written.trim_end()),
            caller,
            "the control: the caller's directory is a different place"
        );
    }

    /// A server declaring a home of its own runs with every per-user location
    /// inside an empty directory beside the workspace copy, removed with the
    /// session; a server that does not inherits the caller's home.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_declared_private_home_is_the_servers_own_and_goes_with_the_session() {
        let (_source_dir, _base_dir, source, base) = world();
        let out_dir = tempfile::TempDir::new().expect("tempdir");
        let print_home = |file: &str, private_home: bool| {
            let out = out_dir.path().join(file).to_str().expect("utf8").to_owned();
            let script = "printf '%s|%s|%s|%s|%s\\n' \"$HOME\" \"${XDG_CACHE_HOME-}\" \
                          \"${XDG_CONFIG_HOME-}\" \"${XDG_DATA_HOME-}\" \"${XDG_STATE_HOME-}\" \
                          > \"$0\"; exec sleep 3600";
            let mut server = detected("x", "sh", &["-c", script, &out]).server;
            server.private_home = private_home;
            server
        };
        let sessions = LspSessions::start(
            &source,
            &base,
            &[
                DetectedServer {
                    language: "go".into(),
                    server: print_home("inherited", false),
                },
                DetectedServer {
                    language: "typescript".into(),
                    server: print_home("private", true),
                },
            ],
            &short_bounds(Duration::MAX),
        )
        .await
        .expect("sh spawns");
        let read = |file: &str| {
            let path = out_dir.path().join(file);
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                match std::fs::read_to_string(&path) {
                    Ok(text) if text.ends_with('\n') => break text.trim_end().to_owned(),
                    _ if std::time::Instant::now() > deadline => panic!("{file}: never written"),
                    _ => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        };
        let private = read("private");
        let inherited = read("inherited");
        let root = sessions.root().to_owned();
        let fields: Vec<&str> = private.split('|').collect();
        let home = Utf8PathBuf::from(fields[0]);
        assert_eq!(
            fields[1..],
            [
                home.join(".cache").as_str(),
                home.join(".config").as_str(),
                home.join(".local/share").as_str(),
                home.join(".local/state").as_str(),
            ],
            "every per-user location lies inside the private home"
        );
        assert!(
            home.is_dir(),
            "the private home exists while the server runs"
        );
        assert_eq!(
            std::fs::read_dir(home.as_std_path()).expect("list").count(),
            0,
            "the private home starts empty"
        );
        assert_eq!(
            home.parent(),
            root.parent(),
            "the private home sits beside the copy, in Hylla's scratch"
        );
        let caller = std::env::var("HOME").expect("the test runs with a HOME");
        assert_eq!(
            inherited.split('|').next(),
            Some(caller.as_str()),
            "the control: an undeclared server keeps the caller's home"
        );
        assert_ne!(home.as_str(), caller);
        sessions.close().await;
        assert!(!home.exists(), "the private home outlived its session");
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
            &short_bounds(Duration::from_millis(40)),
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
