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

use crate::lsp::detect::{DetectedServer, ProjectDirs, ProjectDiscovery, ServerCandidate};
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
    /// The declared command that names a directory's project did not, so the
    /// server cannot be told to load the files there.
    #[error(
        "ingest refused: `{language}` files under {dir} belong to no project the server can be \
         told to load: the declared `{command}` (lsp_servers workspace.projects.locate) {cause}. \
         Fix that project, or leave its files out with `--ignore {dir}/`"
    )]
    ProjectNotLocated {
        /// Parser language name.
        language: String,
        /// Root-relative directory the command ran in.
        dir: Utf8PathBuf,
        /// The command as declared, joined for reading.
        command: String,
        /// What went wrong, with the command's own output.
        cause: String,
    },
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
        projects: &ProjectDirs,
    ) -> Result<Self, LanguageServerSessionError> {
        let mut linked: Vec<String> = detected
            .iter()
            .flat_map(|d| d.server.linked_dirs.iter().cloned())
            .collect();
        linked.sort();
        linked.dedup();
        let workspace = LspWorkspace::open_linking(workspace_root, source, &linked)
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
        // Before any server spawns, so a project that cannot be named refuses
        // the ingest having started nothing.
        let mut handshakes = Vec::with_capacity(detected.len());
        for DetectedServer { language, server } in detected {
            let mut handshake = server.handshake(bounds);
            if let Some(discovery) = &server.projects {
                let dirs = projects.get(language).cloned().unwrap_or_default();
                let root = absolute.clone();
                let asked = discovery.clone();
                let language_owned = language.clone();
                let within = bounds.initialize_timeout;
                let located = tokio::task::spawn_blocking(move || {
                    locate_projects(&root, &language_owned, &asked, &dirs, within)
                })
                .await
                .expect("a project locate task panicked")?;
                // An empty list would switch the server's own discovery off and
                // name nothing in its place.
                if !located.is_empty() {
                    handshake.initialization_options = Some(with_projects(
                        handshake.initialization_options.take(),
                        &discovery.option,
                        located,
                    ));
                }
            }
            handshakes.push(handshake);
        }
        let mut started = Self {
            root: absolute,
            sessions: Vec::with_capacity(detected.len()),
            call_timeout: bounds.call_timeout,
            _workspace: workspace,
        };
        for (DetectedServer { language, server }, handshake) in detected.iter().zip(handshakes) {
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
                    client.configure(handshake);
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

/// Every distinct project `discovery.locate` names, run in each of `dirs`
/// under `root`, as absolute paths in sorted order. Each run is bounded by
/// `within`.
///
/// # Errors
/// [`LanguageServerSessionError::ProjectNotLocated`] for the first directory,
/// in path order, whose command could not run, failed, printed nothing, or
/// outran `within`.
fn locate_projects(
    root: &Utf8Path,
    language: &str,
    discovery: &ProjectDiscovery,
    dirs: &std::collections::BTreeSet<Utf8PathBuf>,
    within: Duration,
) -> Result<Vec<String>, LanguageServerSessionError> {
    let dirs: Vec<&Utf8PathBuf> = dirs.iter().collect();
    let width = std::thread::available_parallelism().map_or(4, NonZeroUsize::get);
    let mut answers: Vec<Result<String, String>> = Vec::with_capacity(dirs.len());
    for chunk in dirs.chunks(width.max(1)) {
        let ran: Vec<Result<String, String>> = std::thread::scope(|scope| {
            let running: Vec<_> = chunk
                .iter()
                .map(|dir| {
                    let at = root.join(dir);
                    scope.spawn(move || locate_one(&at, &discovery.locate, within))
                })
                .collect();
            running
                .into_iter()
                .map(|t| t.join().expect("a project locate thread panicked"))
                .collect()
        });
        answers.extend(ran);
    }
    let mut projects = std::collections::BTreeSet::new();
    for (dir, answer) in dirs.iter().zip(answers) {
        match answer {
            Ok(project) => {
                projects.insert(project);
            }
            Err(cause) => {
                return Err(LanguageServerSessionError::ProjectNotLocated {
                    language: language.to_owned(),
                    dir: (*dir).clone(),
                    command: discovery.locate.join(" "),
                    cause,
                });
            }
        }
    }
    Ok(projects.into_iter().collect())
}

/// One run of a declared locate command in `dir`: its first non-empty output
/// line, made absolute against `dir`. The whole run, output included, ends
/// within `within`.
fn locate_one(dir: &Utf8Path, argv: &[String], within: Duration) -> Result<String, String> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::mpsc::{Receiver, RecvTimeoutError};

    let (program, args) = argv.split_first().ok_or("is empty")?;
    let deadline = std::time::Instant::now() + within;
    let mut child = Command::new(program)
        .args(args)
        .current_dir(dir.as_std_path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Its own group, so one kill reaches every process it starts.
        .process_group(0)
        .spawn()
        .map_err(|e| format!("could not start: {e}"))?;
    let group = child.id();
    let bound = format!(
        "the declared lsp.session_bounds.initialize_timeout_ms = {} ms",
        within.as_millis()
    );
    // Drained while the command runs: a pipe holds only a few KiB, and a
    // command that fills it blocks writing until someone reads, so reading
    // after exit would wait out the whole bound on a command that had finished
    // its work. Answered over a channel so the wait for it can carry the
    // bound; a join cannot.
    let drain = |stream: Option<Box<dyn Read + Send>>| {
        let (sent, answer) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let read = stream.map_or(Ok(0), |mut s| s.read_to_end(&mut bytes));
            // No receiver means the run already refused on its bound; the
            // output is no longer anyone's.
            let _ = sent.send(read.map(|_| bytes));
        });
        answer
    };
    let stdout = drain(
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    let stderr = drain(
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() >= deadline => {
                // Killed so no run outlives the ingest that started it. The
                // group goes first, while the unreaped command still holds its
                // id; the reap that follows is the proof the command is gone.
                let group_killed = kill_group(group);
                let killed = child.kill();
                let reaped = child.wait();
                return Err(format!(
                    "did not finish within {bound} (group kill: {group_killed:?}, kill: \
                     {killed:?}, reap: {reaped:?})"
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => {
                // Not waitable is not known to be gone: kill what it started.
                let group_killed = kill_group(group);
                return Err(format!(
                    "could not be waited on: {e} (group kill: {group_killed:?})"
                ));
            }
        }
    };
    // A process the command left running can hold a pipe open long after the
    // command exits, so its output is waited on only until the same deadline.
    // On overrun the group is killed, which ends that process; the readers it
    // held then end on their own, answered to no one.
    let collect = |answer: &Receiver<std::io::Result<Vec<u8>>>| match answer
        .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
    {
        Ok(read) => Ok(read),
        Err(RecvTimeoutError::Timeout) => Err(format!(
            "exited {status}, but a process it started still held its output open past \
                 {bound} (group kill: {:?})",
            kill_group(group)
        )),
        Err(RecvTimeoutError::Disconnected) => {
            Err("its output reader stopped without an answer".to_owned())
        }
    };
    let stdout = collect(&stdout)?
        .map_err(|e| format!("printed unreadable output: {e}"))
        .and_then(|bytes| {
            String::from_utf8(bytes).map_err(|e| format!("printed unreadable output: {e}"))
        })?;
    // Read for the refusal only; an unreadable stream leaves it empty.
    let stderr = collect(&stderr)?
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    if !status.success() {
        return Err(format!("exited {status}: {}", stderr.trim()));
    }
    let line = stdout
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .ok_or_else(|| format!("printed no project: {}", stderr.trim()))?;
    Ok(if Utf8Path::new(line).is_absolute() {
        line.to_owned()
    } else {
        dir.join(line).into_string()
    })
}

/// SIGKILL to every process in process group `group`. Through the POSIX
/// `kill` utility because std cannot signal a group and this crate takes no
/// FFI dependency for one call on a refusal path.
fn kill_group(group: u32) -> Result<(), String> {
    let status = std::process::Command::new("kill")
        .args(["-s", "KILL", "--", &format!("-{group}")])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("could not start kill: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("kill exited {status}"))
    }
}

/// `options` with the list of `projects` written at RFC 6901 `pointer`,
/// making every object on the way.
fn with_projects(
    options: Option<serde_json::Value>,
    pointer: &str,
    projects: Vec<String>,
) -> serde_json::Value {
    let mut root = options.unwrap_or_else(|| serde_json::json!({}));
    let tokens: Vec<String> = pointer
        .split('/')
        .skip(1)
        .map(|t| t.replace("~1", "/").replace("~0", "~"))
        .collect();
    let mut at = &mut root;
    for token in &tokens {
        if !at.is_object() {
            *at = serde_json::json!({});
        }
        at = at
            .as_object_mut()
            .expect("just made an object")
            .entry(token.clone())
            .or_insert(serde_json::Value::Null);
    }
    *at = serde_json::Value::from(projects);
    root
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
            &ProjectDirs::new(),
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
            &ProjectDirs::new(),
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
            let mut sessions = LspSessions::start(
                &source,
                &base,
                &detected,
                &short_bounds(Duration::MAX),
                &ProjectDirs::new(),
            )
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
            &ProjectDirs::new(),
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
            &ProjectDirs::new(),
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

    /// The projects land at the declared pointer, every other declared option
    /// kept, every object on the way made.
    #[test]
    fn the_project_list_lands_at_the_declared_pointer_and_keeps_the_rest() {
        let declared = serde_json::json!({"checkOnSave": false});
        let merged = with_projects(
            Some(declared),
            "/linkedProjects",
            vec!["/w/Cargo.toml".into(), "/w/app/Cargo.toml".into()],
        );
        assert_eq!(
            merged,
            serde_json::json!({
                "checkOnSave": false,
                "linkedProjects": ["/w/Cargo.toml", "/w/app/Cargo.toml"],
            })
        );
        assert_eq!(
            with_projects(None, "/a/b~1c", vec!["p".into()]),
            serde_json::json!({"a": {"b/c": ["p"]}})
        );
    }

    /// The shipped locate command, `cargo locate-project --workspace`, run
    /// for real: a member crate names the root workspace, a nested workspace
    /// the root excludes names itself, so the server is told both and only
    /// both; a crate inside the root that is neither refuses, naming its
    /// directory and cargo's own words, before any server would start.
    #[test]
    fn cargo_names_each_directorys_own_workspace_and_a_stray_crate_refuses() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = Utf8Path::from_path(dir.path()).expect("utf8").to_owned();
        let package = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")
        };
        for (path, body) in [
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"app/tauri\"]\n".to_owned(),
            ),
            ("crates/a/Cargo.toml", package("a")),
            ("crates/a/src/lib.rs", String::new()),
            ("app/tauri/Cargo.toml", package("tauri_shell")),
            ("app/tauri/src/lib.rs", String::new()),
            ("fixtures/stray/Cargo.toml", package("stray")),
            ("fixtures/stray/src/lib.rs", String::new()),
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            std::fs::write(&path, body).expect("write");
        }
        let root = Utf8PathBuf::from_path_buf(std::fs::canonicalize(&root).expect("canonical"))
            .expect("utf8");
        let discovery = ProjectDiscovery {
            locate: [
                "cargo",
                "locate-project",
                "--workspace",
                "--message-format",
                "plain",
            ]
            .map(str::to_owned)
            .to_vec(),
            option: "/linkedProjects".into(),
        };
        let dirs = |list: &[&str]| list.iter().map(Utf8PathBuf::from).collect();
        let found = locate_projects(
            &root,
            "rust",
            &discovery,
            &dirs(&["crates/a", "app/tauri", ""]),
            Duration::from_secs(60),
        )
        .expect("both workspaces located");
        assert_eq!(
            found,
            [
                root.join("Cargo.toml").into_string(),
                root.join("app/tauri/Cargo.toml").into_string(),
            ]
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
        );

        let err = locate_projects(
            &root,
            "rust",
            &discovery,
            &dirs(&["crates/a", "fixtures/stray"]),
            Duration::from_secs(60),
        )
        .expect_err("cargo refuses a crate in no workspace");
        let LanguageServerSessionError::ProjectNotLocated { dir, cause, .. } = &err else {
            panic!("expected ProjectNotLocated, got {err:?}");
        };
        assert_eq!(dir, "fixtures/stray");
        assert!(cause.contains("workspace"), "cargo's own words: {cause}");
        assert!(
            err.to_string().contains("--ignore fixtures/stray/"),
            "{err}"
        );
    }

    /// A locate command that outruns the declared bound is killed and refuses.
    #[test]
    fn a_locate_command_past_its_bound_is_killed_and_refuses() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = Utf8Path::from_path(dir.path()).expect("utf8").to_owned();
        let discovery = ProjectDiscovery {
            locate: vec!["sleep".into(), "30".into()],
            option: "/linkedProjects".into(),
        };
        let started = std::time::Instant::now();
        let err = locate_projects(
            &root,
            "rust",
            &discovery,
            &[Utf8PathBuf::from("")].into_iter().collect(),
            Duration::from_millis(100),
        )
        .expect_err("sleep outruns 100 ms");
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(
            err.to_string().contains("initialize_timeout_ms = 100 ms"),
            "{err}"
        );
    }

    /// A command that prints far more than a pipe buffer holds, on both
    /// streams, finishes and is answered at once: its output is read while it
    /// runs, so it never blocks writing and never waits out the bound.
    #[test]
    fn a_locate_command_printing_more_than_a_pipe_holds_is_answered_at_once() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = Utf8Path::from_path(dir.path()).expect("utf8").to_owned();
        // 1 MiB on each stream after the project line; a pipe holds 16-64 KiB.
        let script = "echo /proj/Cargo.toml; \
                      head -c 1048576 /dev/zero | tr '\\0' x; \
                      head -c 1048576 /dev/zero | tr '\\0' y >&2";
        let started = std::time::Instant::now();
        let answered = locate_one(
            &root,
            &["sh".to_owned(), "-c".to_owned(), script.to_owned()],
            Duration::from_secs(20),
        );
        assert_eq!(answered.as_deref(), Ok("/proj/Cargo.toml"));
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "took {:?}: the output was read only after exit",
            started.elapsed()
        );
    }

    /// A command that answers and exits but leaves a process holding its
    /// output open refuses on its bound, not when that process ends, and the
    /// process it left is killed.
    #[test]
    fn a_locate_command_leaving_a_process_on_its_output_refuses_on_its_bound() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = Utf8Path::from_path(dir.path()).expect("utf8").to_owned();
        // A duration no other process on the host sleeps for, so pgrep finds
        // only the one this command leaves behind.
        let left = "sleep 8.0417";
        let script = format!("echo /proj/Cargo.toml; {left} &");
        let started = std::time::Instant::now();
        let answered = locate_one(
            &root,
            &["sh".to_owned(), "-c".to_owned(), script],
            Duration::from_secs(1),
        );
        let took = started.elapsed();
        let cause = answered.expect_err("a process still holds the output past the bound");
        assert!(
            took < Duration::from_secs(4),
            "took {took:?}: waited on the left process"
        );
        assert!(cause.contains("initialize_timeout_ms = 1000 ms"), "{cause}");
        let gone = (0..40).any(|_| {
            let found = std::process::Command::new("pgrep")
                .args(["-f", left])
                .output()
                .expect("run pgrep");
            if found.stdout.is_empty() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
            false
        });
        assert!(gone, "`{left}` outlived the locate run");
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
            &ProjectDirs::new(),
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
