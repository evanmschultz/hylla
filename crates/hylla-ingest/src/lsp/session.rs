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

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use bage::lsp::{Client, LspError, RequestTraceEvent, RequestTraceSink};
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
    /// server cannot be told to load the files there. Every such directory is
    /// named, so one run shows all there is to fix.
    #[error(
        "ingest refused: `{language}` files under {} director{} belong to no project the server \
         can be told to load by the declared `{command}` (lsp_servers workspace.projects.locate):{}\
         \nFix those projects, or leave their files out. Ready to paste: {}",
        dirs.len(),
        if dirs.len() == 1 { "y" } else { "ies" },
        dirs.iter().map(|d| format!("\n- {}: {}", d.dir, d.cause)).collect::<String>(),
        crate::unparseable::paste_ignores(dirs.iter().map(|d| format!("{}/", d.dir)))
    )]
    ProjectNotLocated {
        /// Parser language name.
        language: String,
        /// The command as declared, joined for reading.
        command: String,
        /// Every directory the command named no project for, in path order.
        dirs: Vec<UnlocatedDir>,
    },
    /// No declared locate command was started, in any directory, because this
    /// process's SIGCHLD setting could let a stop on the bound signal another
    /// process group.
    #[error(
        "ingest refused: the declared `{command}` (lsp_servers workspace.projects.locate) \
         was not started for `{language}`: {cause}"
    )]
    LocateNotStarted {
        /// Parser language name.
        language: String,
        /// The command as declared, joined for reading.
        command: String,
        /// Why no command may start, and what to change.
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
        /// The checked-out branch.
        branch: String,
        /// The source root the session was keyed by.
        root: Utf8PathBuf,
    },
    /// Files of a served language lie under none of that language's declared
    /// root markers, so its server could never load them into a project and
    /// every answer about them would be empty. Every such file is named.
    #[error("ingest refused: {0}")]
    LayoutUnserved(crate::unparseable::UnservedLayout),
    /// Invalid delimiters cannot classify the server's failures.
    #[error(
        "ingest refused: `{language}` server `{command}` has invalid missing_executable_patterns"
    )]
    InvalidMissingExecutablePattern {
        /// Parser language name.
        language: String,
        /// Declared server executable.
        command: String,
    },
    /// Every failed server is named so one ingest shows everything to fix.
    #[error("ingest refused: language server(s) not ready at {root}: {}", servers.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))]
    NotReady {
        /// Absolute root the sessions were opened at.
        root: Utf8PathBuf,
        /// Every server that was not ready, in language order; never empty.
        servers: Vec<ServerNotReady>,
    },
}

/// What [`LspSessions::follow`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Followed {
    /// Every server was told the changed files of its language, `files` of
    /// them, and keeps running.
    Told { files: usize },
    /// The servers must restart, and why.
    Restart { because: String },
}

/// Whether file `name` matches `pattern`, where each `*` stands for any run
/// of characters and everything else is literal.
pub(crate) fn name_matches(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(first) = parts.next() else {
        return pattern == name;
    };
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let pieces: Vec<&str> = parts.collect();
    let Some((last, middle)) = pieces.split_last() else {
        return rest.is_empty();
    };
    for piece in middle {
        match rest.find(piece) {
            Some(at) => rest = &rest[at + piece.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// One directory whose project could not be named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlocatedDir {
    /// Root-relative directory the command ran in.
    pub dir: Utf8PathBuf,
    /// What went wrong, with the command's own output.
    pub cause: String,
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

/// A missing dependency is actionable, not a reason to wait longer.
#[derive(Debug, Clone, PartialEq, Eq, Error, serde::Serialize)]
#[error(
    "`{language}` server `{command}` needs executable `{executable}` on PATH; {remedy}. Server said: {message}"
)]
pub struct MissingServerExecutable {
    /// Parser language name.
    pub language: String,
    /// Declared server command.
    pub command: String,
    /// Missing dependency named by the server.
    pub executable: String,
    /// Installation hint for the server, not its missing dependency.
    pub install_hint: Option<String>,
    /// Declared installation advice, or an explicit absent-advice message.
    pub remedy: String,
    /// Original server error, with stderr context.
    pub message: String,
}

impl MissingServerExecutable {
    pub(crate) fn of(
        language: &str,
        command: &str,
        install_hint: Option<&str>,
        source: &LspError,
    ) -> Option<Box<Self>> {
        let LspError::MissingExecutable { executable, .. } = source else {
            return None;
        };
        Some(Box::new(Self {
            language: language.to_owned(),
            command: command.to_owned(),
            executable: executable.clone(),
            install_hint: install_hint.map(str::to_owned),
            remedy: install_hint.map_or_else(
                || {
                    "no install hint is declared for this server; install its required toolchain"
                        .to_owned()
                },
                |hint| format!("the server's declared install hint is `{hint}`"),
            ),
            message: source.to_string(),
        }))
    }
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
    /// Candidate's declared remedy, never inferred from its executable.
    pub(crate) install_hint: Option<String>,
    /// The server's own query limits, when its declaration carries them, so a
    /// refusal names the limit it actually ran under and where it is declared.
    pub(crate) query_bounds: Option<crate::lsp::detect::QueryBounds>,
    /// The work's result.
    pub(crate) output: T,
}

impl<T> SessionOutput<T> {
    /// The same session with `output` as its result, this one's kept.
    pub(crate) fn with<U>(&self, output: U) -> SessionOutput<U> {
        SessionOutput {
            language: self.language.clone(),
            command: self.command.clone(),
            install_hint: self.install_hint.clone(),
            query_bounds: self.query_bounds,
            output,
        }
    }

    /// The same session's output with its result changed by `f`.
    pub(crate) fn map<U>(self, f: impl FnOnce(T) -> U) -> SessionOutput<U> {
        SessionOutput {
            language: self.language,
            command: self.command,
            install_hint: self.install_hint,
            query_bounds: self.query_bounds,
            output: f(self.output),
        }
    }
}

/// Which files one session answers for: every file of its language, or — for
/// a server told the projects it loads — the files of the one project it was
/// given.
///
/// One server per project, each with its own ready signal, so a project that
/// loads slowly never holds back the answers about another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionScope {
    language: String,
    project: Option<ProjectScope>,
    label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectScope {
    /// The project as located, relative to the copy's root.
    name: String,
    /// The root-relative directories, each holding a file's nearest root
    /// marker, that belong to this project.
    dirs: BTreeSet<Utf8PathBuf>,
    /// Every such directory of the language, whichever project it belongs to:
    /// what a file's nearest marker is looked up in.
    marked: Arc<BTreeSet<Utf8PathBuf>>,
}

impl SessionScope {
    /// A session answering for every file of `language`.
    #[must_use]
    pub fn language_wide(language: impl Into<String>) -> Self {
        let language = language.into();
        Self {
            label: language.clone(),
            language,
            project: None,
        }
    }

    fn of_project(language: &str, project: ProjectScope) -> Self {
        Self {
            label: format!("{language} ({})", project.name),
            language: language.to_owned(),
            project: Some(project),
        }
    }

    /// The parser language this session serves.
    #[must_use]
    pub fn language(&self) -> &str {
        &self.language
    }

    /// The project this session loads, relative to the copy's root; `None`
    /// for a language-wide session.
    #[must_use]
    pub fn project(&self) -> Option<&str> {
        self.project.as_ref().map(|p| p.name.as_str())
    }

    /// The language, and the project when the session has one: how a
    /// message names the server.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Whether a file of this session's language at root-relative `path` is
    /// one this session answers for: its nearest marked directory belongs to
    /// the session's project.
    #[must_use]
    pub fn serves(&self, path: &Utf8Path) -> bool {
        let Some(project) = &self.project else {
            return true;
        };
        path.parent()
            .unwrap_or(Utf8Path::new(""))
            .ancestors()
            .find(|dir| project.marked.contains(*dir))
            .is_some_and(|dir| project.dirs.contains(dir))
    }
}

struct RequestMetadata;

/// Records `client`'s requests under `label` in `trace`, or as debug logs
/// when no trace is declared.
fn record_requests(client: &mut Client, label: &str, trace: Option<Arc<dyn RequestTraceSink>>) {
    client.set_request_trace(
        label.to_owned(),
        Some(trace.unwrap_or_else(|| Arc::new(RequestMetadata))),
    );
}

/// One session's client as [`LspSessions::run_each_ready`]'s work gets it:
/// asked directly, and told which sink records its requests from here on, so
/// work that runs several passes names each pass's requests as its own.
pub(crate) struct Asking<'s> {
    client: &'s mut Client,
    trace_label: &'s str,
}

impl Asking<'_> {
    pub(crate) fn client(&mut self) -> &mut Client {
        self.client
    }

    /// Records this session's requests from now on in `trace`, or as debug
    /// logs when no trace is declared.
    pub(crate) fn set_trace(&mut self, trace: Option<Arc<dyn RequestTraceSink>>) {
        record_requests(self.client, self.trace_label, trace);
    }
}

impl RequestTraceSink for RequestMetadata {
    fn record(&self, event: &RequestTraceEvent) {
        tracing::debug!(
            session = %event.session,
            request_id = ?event.request_id,
            method = %event.method,
            path = ?event.path,
            line = ?event.line,
            character = ?event.character,
            hop = ?event.hop,
            "language server request"
        );
    }
}

static NEXT_SESSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Gives the next server a session start spawns one environment variable of
/// its own, to mark it: the variable's name and a value made for that server
/// alone. `None` starts it without one. The server sees one more variable
/// beside the environment it inherits.
pub(crate) type MarkNext<'a> = &'a (dyn Fn() -> Option<(&'static str, String)> + Send + Sync);

struct Session {
    scope: SessionScope,
    server: ServerCandidate,
    client: Client,
    trace_label: String,
    /// The value of the one variable this server was started with to mark it,
    /// when its starter asked for one.
    mark: Option<String>,
}

/// The longest declared wait any session's server has to load its project,
/// and the language whose own declaration sets it; `None` when the
/// session-wide bound is that longest wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadyWait {
    pub(crate) deadline: Duration,
    pub(crate) declared_by: Option<String>,
}

impl ReadyWait {
    /// The longest of `session_wide` and each server's effective ready wait,
    /// given by its language; a tie keeps the session-wide bound.
    fn longest<'a>(
        session_wide: Duration,
        servers: impl IntoIterator<Item = (&'a str, Duration)>,
    ) -> Self {
        servers.into_iter().fold(
            Self {
                deadline: session_wide,
                declared_by: None,
            },
            |wait, (language, deadline)| {
                if deadline > wait.deadline {
                    Self {
                        deadline,
                        declared_by: Some(language.to_owned()),
                    }
                } else {
                    wait
                }
            },
        )
    }
}

/// The open sessions of one ingest — one per detected language, or one per
/// project for a server told its projects — all rooted at the same workspace
/// copy, which outlives them.
pub struct LspSessions {
    root: Utf8PathBuf,
    sessions: Vec<Session>,
    /// The declared per-request wait every session was configured with.
    call_timeout: Duration,
    /// The longest declared wait for a server to load its project.
    ready_wait: ReadyWait,
    /// Dropped after [`Self::close`] has awaited every shutdown, so no server
    /// is still writing when its tree is removed.
    _workspace: LspWorkspace,
}

impl LspSessions {
    pub(crate) fn set_trace(&mut self, trace: Option<Arc<dyn RequestTraceSink>>) {
        for session in &mut self.sessions {
            record_requests(&mut session.client, &session.trace_label, trace.clone());
        }
    }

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
        key: &str,
        detected: &[DetectedServer],
        bounds: &SessionBounds,
        projects: &ProjectDirs,
    ) -> Result<Self, LanguageServerSessionError> {
        Self::start_observed(
            source,
            workspace_root,
            key,
            detected,
            bounds,
            projects,
            |_| {},
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn start_traced(
        source: &SourceTree,
        workspace_root: &Utf8Path,
        key: &str,
        detected: &[DetectedServer],
        bounds: &SessionBounds,
        projects: &ProjectDirs,
        trace: Option<Arc<dyn RequestTraceSink>>,
        mark: Option<MarkNext<'_>>,
    ) -> Result<Self, LanguageServerSessionError> {
        Self::start_with_hooks(
            source,
            workspace_root,
            key,
            detected,
            bounds,
            projects,
            trace,
            mark,
            |_| {},
        )
        .await
    }

    async fn start_observed(
        source: &SourceTree,
        workspace_root: &Utf8Path,
        key: &str,
        detected: &[DetectedServer],
        bounds: &SessionBounds,
        projects: &ProjectDirs,
        observe_spawn: impl FnMut(u32) + Send,
    ) -> Result<Self, LanguageServerSessionError> {
        Self::start_with_hooks(
            source,
            workspace_root,
            key,
            detected,
            bounds,
            projects,
            None,
            None,
            observe_spawn,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_with_hooks(
        source: &SourceTree,
        workspace_root: &Utf8Path,
        key: &str,
        detected: &[DetectedServer],
        bounds: &SessionBounds,
        projects: &ProjectDirs,
        trace: Option<Arc<dyn RequestTraceSink>>,
        mark: Option<MarkNext<'_>>,
        mut observe_spawn: impl FnMut(u32) + Send,
    ) -> Result<Self, LanguageServerSessionError> {
        let mut linked: Vec<String> = detected
            .iter()
            .flat_map(|d| d.server.linked_dirs.iter().cloned())
            .collect();
        linked.sort();
        linked.dedup();
        let workspace = LspWorkspace::open_keyed(workspace_root, key, source, &linked)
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
        let mut planned: Vec<(&DetectedServer, SessionScope, SessionBounds)> = Vec::new();
        for detected_server in detected {
            let DetectedServer { language, server } = detected_server;
            let handshake = server.handshake(bounds);
            let located = match &server.projects {
                None => BTreeMap::new(),
                Some(discovery) => {
                    let dirs = projects.get(language).cloned().unwrap_or_default();
                    let root = absolute.clone();
                    let asked = discovery.clone();
                    let language_owned = language.clone();
                    let within = bounds.initialize_timeout;
                    tokio::task::spawn_blocking(move || {
                        locate_projects(&root, &language_owned, &asked, &dirs, within)
                    })
                    .await
                    .expect("a project locate task panicked")?
                }
            };
            // No project located leaves discovery to the server: an empty
            // list would switch its own discovery off and name nothing.
            let (Some(discovery), false) = (&server.projects, located.is_empty()) else {
                let scope = SessionScope::language_wide(language.clone());
                let handshake = with_build_dir(handshake, server, &workspace, &scope);
                planned.push((detected_server, scope, handshake));
                continue;
            };
            let marked = Arc::new(projects.get(language).cloned().unwrap_or_default());
            for (project, dirs) in located {
                let name = Utf8Path::new(&project)
                    .strip_prefix(&absolute)
                    .map_or_else(|_| project.clone(), |rel| rel.as_str().to_owned());
                let scope = SessionScope::of_project(
                    language,
                    ProjectScope {
                        name,
                        dirs,
                        marked: Arc::clone(&marked),
                    },
                );
                let mut handshake = with_build_dir(handshake.clone(), server, &workspace, &scope);
                handshake.initialization_options = Some(with_member(
                    handshake.initialization_options.take(),
                    &discovery.option,
                    serde_json::Value::from(vec![project]),
                ));
                planned.push((detected_server, scope, handshake));
            }
        }
        let mut started = Self {
            root: absolute,
            sessions: Vec::with_capacity(planned.len()),
            call_timeout: bounds.call_timeout,
            ready_wait: ReadyWait::longest(
                bounds.ready_deadline,
                planned.iter().map(|(detected, _, handshake)| {
                    (detected.language.as_str(), handshake.ready_deadline)
                }),
            ),
            _workspace: workspace,
        };
        for (DetectedServer { language, server }, scope, handshake) in planned {
            let argv: Vec<String> = std::iter::once(server.command.clone())
                .chain(server.args.iter().cloned())
                .collect();
            // Started IN the workspace copy: a toolchain manager's proxy picks
            // its toolchain from the working directory, and the copy carries
            // the ingested commit's own pin. Started anywhere else, the server
            // runs whatever toolchain the caller's directory names, and a
            // server that cannot build the project answers with edges missing.
            let mark = mark.and_then(|next| next());
            let mut env: Vec<(String, std::ffi::OsString)> = Vec::new();
            if server.private_home {
                env.extend(
                    private_home_env(&home)
                        .into_iter()
                        .map(|(name, value)| (name.to_owned(), value.into_os_string())),
                );
            }
            if let Some((name, value)) = &mark {
                env.push(((*name).to_owned(), value.into()));
            }
            let spawned = if env.is_empty() {
                Client::new_stdio_in(&argv, started.root.as_std_path())
            } else {
                Client::new_stdio_in_with_env(&argv, started.root.as_std_path(), env)
            };
            match spawned {
                Ok(mut client) => {
                    let sequence = NEXT_SESSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let trace_label =
                        format!("{}:{}:{sequence}", std::process::id(), scope.label());
                    record_requests(&mut client, &trace_label, trace.clone());
                    if let Some(pid) = client.server_pid() {
                        observe_spawn(pid);
                    }
                    // Failed configuration still leaves a live child that needs owned cleanup.
                    let configured = client.configure(handshake);
                    started.sessions.push(Session {
                        scope,
                        server: server.clone(),
                        client,
                        trace_label,
                        mark: mark.map(|(_, value)| value),
                    });
                    if let Err(cause) = configured {
                        let error = match cause {
                            LspError::InvalidMissingExecutablePattern => {
                                LanguageServerSessionError::InvalidMissingExecutablePattern {
                                    language: language.clone(),
                                    command: server.command.clone(),
                                }
                            }
                            cause => LanguageServerSessionError::NotReady {
                                root: started.root.clone(),
                                servers: vec![not_ready(language, server, bounds, &cause)],
                            },
                        };
                        started.close().await;
                        return Err(error);
                    }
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

    /// The longest declared wait for a server to load its project, and where
    /// it is declared.
    pub(crate) fn ready_wait(&self) -> &ReadyWait {
        &self.ready_wait
    }

    /// The parser language of every session, in language order; a language
    /// served per project appears once per project.
    pub fn languages(&self) -> impl Iterator<Item = &str> {
        self.sessions.iter().map(|s| s.scope.language())
    }

    /// What every session answers for, in language order.
    pub fn scopes(&self) -> impl Iterator<Item = &SessionScope> {
        self.sessions.iter().map(|s| &s.scope)
    }

    /// Brings running servers to `source`'s head without restarting them:
    /// the copy is synced, then every server is sent the new
    /// text of each changed file of its language it answers for, so no answer
    /// reads a file's old bytes. A change a server cannot be told of — a
    /// removed file, a file its declaration says reshapes the project, or any
    /// change to a server that declares no such files — is reported as a
    /// restart instead; the copy is already synced for it.
    ///
    /// # Errors
    /// [`LanguageServerSessionError::Workspace`] when the copy cannot be
    /// synced.
    pub(crate) async fn follow(
        &mut self,
        source: &SourceTree,
    ) -> Result<Followed, LanguageServerSessionError> {
        let synced = match self._workspace.resync(source) {
            None => {
                return Ok(Followed::Restart {
                    because: "the workspace copy cannot follow a head".to_owned(),
                });
            }
            Some(Err(e)) => return Err(LanguageServerSessionError::Workspace(e.to_string())),
            Some(Ok(synced)) => synced.clone(),
        };
        if let Some(path) = synced.removed.first() {
            return Ok(Followed::Restart {
                because: format!("{path} was removed, which no server can be told"),
            });
        }
        for path in &synced.written {
            let name = path.file_name().unwrap_or_default();
            for session in &self.sessions {
                let restart_on = &session.server.restart_on;
                if restart_on.is_empty() {
                    return Ok(Followed::Restart {
                        because: format!(
                            "{path} changed and `{}` declares no restart_on, so any change \
                             restarts it",
                            session.server.command
                        ),
                    });
                }
                if restart_on.iter().any(|pattern| name_matches(pattern, name)) {
                    return Ok(Followed::Restart {
                        because: format!(
                            "{path} changed, which reshapes what {} loaded",
                            session.scope.label()
                        ),
                    });
                }
            }
        }
        let mut told: Vec<(Utf8PathBuf, &'static str, String)> = Vec::new();
        for path in &synced.written {
            let Some(crate::router::Route::Bage(lang)) = crate::router::route(path) else {
                continue;
            };
            let Ok(text) = source.read(path).map(String::from_utf8) else {
                return Ok(Followed::Restart {
                    because: format!("{path} could not be read to tell the servers"),
                });
            };
            let Ok(text) = text else {
                continue;
            };
            told.push((path.clone(), lang.name(), text));
        }
        let files = told.len();
        let told = Arc::new(told);
        let root = self.root.clone();
        let every = NonZeroUsize::new(self.sessions.len()).unwrap_or(NonZeroUsize::MIN);
        let outputs = self
            .run_each(every, move |scope, client| {
                for (path, language, text) in told.iter() {
                    if *language == scope.language() && scope.serves(path) {
                        client.ensure_open(root.join(path).as_str(), text)?;
                    }
                }
                Ok::<(), LspError>(())
            })
            .await;
        for output in outputs {
            if let Err(e) = output.output {
                return Ok(Followed::Restart {
                    because: format!("`{}` could not be told of a change: {e}", output.command),
                });
            }
        }
        Ok(Followed::Told { files })
    }

    /// OS process ids of the running servers, in language order.
    pub fn server_pids(&self) -> Vec<u32> {
        self.sessions
            .iter()
            .filter_map(|s| s.client.server_pid())
            .collect()
    }

    /// Each server started with a mark: its OS process id and the value of its
    /// mark, in the order the servers started.
    pub(crate) fn marked_servers(&self) -> Vec<(u32, String)> {
        self.sessions
            .iter()
            .filter_map(|s| Some((s.client.server_pid()?, s.mark.clone()?)))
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
                    session.scope.label(),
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
    /// session is the unit of concurrency. `work` is told what the session
    /// answers for, and asks it only about those files. Results come back in
    /// language order, each with its language and server command, and every
    /// session stays owned by `self`.
    pub(crate) async fn run_each<T, F>(
        &mut self,
        parallelism: NonZeroUsize,
        work: F,
    ) -> Vec<SessionOutput<T>>
    where
        T: Send + 'static,
        F: Fn(&SessionScope, &mut Client) -> T + Send + Sync + 'static,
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
                    let output = work(&session.scope, &mut session.client);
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
                language: session.scope.language().to_owned(),
                command: session.server.command.clone(),
                install_hint: session.server.install_hint.clone(),
                query_bounds: session.server.query_bounds,
                output,
            });
            self.sessions.push(session);
        }
        outputs
    }

    /// [`Self::run_each`] with every session first waiting, all at once, on
    /// `wait` — its readiness — and only then taking one of `parallelism`
    /// slots to run `work`, which keeps the slot to its end. A server that
    /// loads slowly holds no slot, so it never keeps a loaded one from being
    /// asked. `work` may set the sink each of its steps' requests are
    /// recorded in. Each output carries how long its session waited; a failed
    /// wait skips `work`.
    pub(crate) async fn run_each_ready<T, E, W, F>(
        &mut self,
        parallelism: NonZeroUsize,
        wait: W,
        work: F,
    ) -> Vec<SessionOutput<(Duration, Result<T, E>)>>
    where
        T: Send + 'static,
        E: Send + 'static,
        W: Fn(&SessionScope, &mut Client) -> Result<(), E> + Send + Sync + 'static,
        F: Fn(&SessionScope, &mut Asking<'_>) -> Result<T, E> + Send + Sync + 'static,
    {
        let (wait, work) = (Arc::new(wait), Arc::new(work));
        let slots = Arc::new(tokio::sync::Semaphore::new(parallelism.get()));
        let sessions = std::mem::take(&mut self.sessions);
        /// One session back from its wait and its work.
        type Done<T, E> = (Session, Duration, Result<T, E>);
        let mut finished: Vec<Option<Done<T, E>>> = sessions.iter().map(|_| None).collect();
        let mut running = tokio::task::JoinSet::new();
        for (index, mut session) in sessions.into_iter().enumerate() {
            let (wait, work, slots) = (Arc::clone(&wait), Arc::clone(&work), Arc::clone(&slots));
            running.spawn(async move {
                let started = std::time::Instant::now();
                let (mut session, waited) = tokio::task::spawn_blocking(move || {
                    let waited = wait(&session.scope, &mut session.client);
                    (session, waited)
                })
                .await
                .expect("a language server readiness task panicked");
                let ready_after = started.elapsed();
                if let Err(e) = waited {
                    return (index, session, ready_after, Err(e));
                }
                let _slot = slots
                    .acquire_owned()
                    .await
                    .expect("the slot semaphore is never closed");
                let (session, output) = tokio::task::spawn_blocking(move || {
                    let output = work(
                        &session.scope,
                        &mut Asking {
                            client: &mut session.client,
                            trace_label: &session.trace_label,
                        },
                    );
                    (session, output)
                })
                .await
                .expect("a language server query task panicked");
                (index, session, ready_after, output)
            });
        }
        while let Some(joined) = running.join_next().await {
            let (index, session, ready_after, output) =
                joined.expect("a language server session task panicked");
            finished[index] = Some((session, ready_after, output));
        }
        let mut outputs = Vec::with_capacity(finished.len());
        for (session, ready_after, output) in finished.into_iter().flatten() {
            outputs.push(SessionOutput {
                language: session.scope.language().to_owned(),
                command: session.server.command.clone(),
                install_hint: session.server.install_hint.clone(),
                query_bounds: session.server.query_bounds,
                output: (ready_after, output),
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
                    (
                        session.scope.label().to_owned(),
                        session.server.command,
                        outcome,
                    )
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
/// under `root`, as absolute paths in sorted order, each with the directories
/// that named it. Each run is bounded by `within`.
///
/// # Errors
/// [`LanguageServerSessionError::ProjectNotLocated`] naming EVERY directory,
/// in path order, whose command could not run, failed, printed nothing, or
/// outran `within`, so one run shows all there is to fix.
/// [`LanguageServerSessionError::LocateNotStarted`], once, when this
/// process's SIGCHLD setting lets no locate command start.
fn locate_projects(
    root: &Utf8Path,
    language: &str,
    discovery: &ProjectDiscovery,
    dirs: &BTreeSet<Utf8PathBuf>,
    within: Duration,
) -> Result<BTreeMap<String, BTreeSet<Utf8PathBuf>>, LanguageServerSessionError> {
    if dirs.is_empty() {
        return Ok(BTreeMap::new());
    }
    // One answer for the whole run, not the same one for each directory.
    if let Some(cause) = sigchld_refusal(&sigchld_setting()) {
        return Err(LanguageServerSessionError::LocateNotStarted {
            language: language.to_owned(),
            command: discovery.locate.join(" "),
            cause,
        });
    }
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
    let mut projects: BTreeMap<String, BTreeSet<Utf8PathBuf>> = BTreeMap::new();
    let mut unlocated = Vec::new();
    for (dir, answer) in dirs.iter().zip(answers) {
        match answer {
            Ok(project) => {
                projects.entry(project).or_default().insert((*dir).clone());
            }
            Err(cause) => unlocated.push(UnlocatedDir {
                dir: (*dir).clone(),
                cause,
            }),
        }
    }
    if !unlocated.is_empty() {
        return Err(LanguageServerSessionError::ProjectNotLocated {
            language: language.to_owned(),
            command: discovery.locate.join(" "),
            dirs: unlocated,
        });
    }
    Ok(projects)
}

/// `handshake` with this session's lasting build directory written at the
/// pointer `server` declares for one; unchanged when it declares none.
fn with_build_dir(
    mut handshake: SessionBounds,
    server: &ServerCandidate,
    workspace: &LspWorkspace,
    scope: &SessionScope,
) -> SessionBounds {
    let Some(pointer) = &server.build_dir else {
        return handshake;
    };
    // One directory per project: two servers building into one directory
    // wait on each other's build lock.
    let name: String = scope
        .label()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dir = workspace.build_dir(&name);
    handshake.initialization_options = Some(with_member(
        handshake.initialization_options.take(),
        pointer,
        serde_json::Value::from(dir.into_string()),
    ));
    handshake
}

/// One run of a declared locate command in `dir`: its first non-empty output
/// line, made absolute against `dir`. The whole run, output included, ends
/// within `within`.
fn locate_one(dir: &Utf8Path, argv: &[String], within: Duration) -> Result<String, String> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let (program, args) = argv.split_first().ok_or("is empty")?;
    // A command reaped unasked frees its group id at its exit, so a kill on
    // the bound could reach another group: such a command is not started.
    // Refuse, do not reset: a library does not change a process-wide signal
    // setting, and no known start path of ours inherits SIGCHLD ignored.
    // `locate_projects` reports this once per run; this guard covers any
    // other caller.
    if let Some(why) = sigchld_refusal(&sigchld_setting()) {
        return Err(format!("was not started: {why}"));
    }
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
    settle_locate(
        &mut SpawnedLocate { child, group },
        dir,
        &stdout,
        &stderr,
        deadline,
        &bound,
        LOCATE_CLEANUP_GRACE,
    )
}

/// Why this process's SIGCHLD setting makes the system reap a child at its
/// exit, unasked, given the setting's handler and flags; `None` when it does
/// not. Pure: it reads and changes no signal state.
fn reaps_children_unasked(handler: libc::sighandler_t, flags: libc::c_int) -> Option<&'static str> {
    if handler == libc::SIG_IGN {
        Some("ignores SIGCHLD")
    } else if flags & libc::SA_NOCLDWAIT != 0 {
        Some("sets SA_NOCLDWAIT on SIGCHLD")
    } else {
        None
    }
}

/// This process's SIGCHLD setting as `sigaction` reads it: its handler and
/// flags, or why it could not be read.
type SigchldSetting = Result<(libc::sighandler_t, libc::c_int), String>;

/// Why no locate command may start under `setting`, said whole for the
/// person who starts the program; `None` when a child stays unreaped until
/// this process waits for it.
fn sigchld_refusal(setting: &SigchldSetting) -> Option<String> {
    let start_plainly = "start the program with SIGCHLD at its default";
    match setting {
        Ok((handler, flags)) => reaps_children_unasked(*handler, *flags).map(|why| {
            format!(
                "this process {why}, so the system would reap the command at its exit and a \
                 stop on the bound could signal another process group; {start_plainly}"
            )
        }),
        Err(cause) => Some(format!(
            "the SIGCHLD setting of this process could not be read ({cause}), so nothing shows \
             that the command stays unreaped until a stop on the bound; {start_plainly}"
        )),
    }
}

/// This process's current SIGCHLD setting. It reads the setting and changes
/// nothing.
fn sigchld_setting() -> SigchldSetting {
    // SAFETY: an all-zero `sigaction` is a valid value of the plain C struct.
    let mut now: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: a null new action only reads the setting into `now`, which
    // this frame owns.
    let read = unsafe { libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut now) };
    if read != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok((now.sa_sigaction, now.sa_flags))
}

/// The most a refused locate run spends polling for its command's exit after
/// the two clean-up signals; it bounds that waiting only.
const LOCATE_CLEANUP_GRACE: Duration = Duration::from_secs(2);

/// What one output reader of a locate run answered: its read, or `None` when
/// it stopped without an answer.
type Drained = Option<std::io::Result<Vec<u8>>>;

/// The signalling and reaping a locate run needs from its command, so the
/// order of those calls can be checked without a real process.
trait LocateChild {
    /// Reaps the command if it has exited; `None` while it runs.
    fn try_reap(&mut self) -> std::io::Result<Option<std::process::ExitStatus>>;
    /// SIGKILL to the command's whole process group, by one synchronous call.
    fn kill_group(&mut self) -> GroupKill;
    /// SIGKILL to the command itself.
    fn kill(&mut self) -> std::io::Result<()>;
    /// The number of the command's process group.
    fn group(&self) -> u32;
}

/// A started locate command, leader of its own process group.
struct SpawnedLocate {
    child: std::process::Child,
    group: u32,
}

impl LocateChild for SpawnedLocate {
    fn try_reap(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.child.try_wait()
    }
    fn kill_group(&mut self) -> GroupKill {
        kill_group(self.group)
    }
    fn kill(&mut self) -> std::io::Result<()> {
        self.child.kill()
    }
    fn group(&self) -> u32 {
        self.group
    }
}

/// What one group kill came to.
#[derive(Debug)]
enum GroupKill {
    /// The system accepted the signal for the group; not proof that every
    /// member has ended.
    Sent,
    /// The group was refused or the system call failed, with why.
    Failed(String),
}

impl std::fmt::Display for GroupKill {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sent => f.write_str("sent"),
            Self::Failed(why) => write!(f, "failed: {why}"),
        }
    }
}

/// Kills `child`'s group once and `child` once, then only polls for its exit
/// until `grace` after the call. Nothing is signalled after those two calls,
/// whatever the polls answer, so no group signal can follow a reap. The group
/// signal is synchronous, so no process of ours remains that could signal the
/// group later.
///
/// The leader stays unreaped through the group call: on both paths that reach
/// this function, no reap of ours precedes it.
///
/// The group signal is safe only while the command is unreaped, since its
/// unreaped leader holds the group's id. That holds only if nothing else in
/// this process reaps this child. `locate_one` starts no command while this
/// process ignores SIGCHLD or sets SA_NOCLDWAIT on it. That check is a
/// snapshot taken before the spawn, so the setting must not change during a
/// run. Assumption, not established here: no other waiter in this process
/// reaps it.
fn stop_unreaped(child: &mut impl LocateChild, grace: Duration) -> String {
    let cleanup_deadline = std::time::Instant::now() + grace;
    let group_killed = child.kill_group();
    let killed = child.kill();
    let signals = format!("group kill: {group_killed}, kill: {killed:?}");
    loop {
        match child.try_reap() {
            Ok(Some(status)) => return format!("{signals}; reaped: {status}"),
            Err(e) => {
                return format!(
                    "{signals}; the wait for its exit failed: {e}; the command is left as it \
                     is and not signalled again"
                );
            }
            Ok(None) if std::time::Instant::now() >= cleanup_deadline => {
                // The caller drops the `Child`; std's drop neither signals
                // nor reaps, so nothing after this signals the group.
                return format!(
                    "UNRESOLVED: the command, leader of process group {}, was not seen to exit \
                     within the clean-up grace of {} ms ({signals}); it is left unreaped and \
                     is not signalled again",
                    child.group(),
                    grace.as_millis()
                );
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

/// The answer of a started locate run: its output is waited on first, then
/// its exit, all within `deadline`. Nothing is signalled once the command is
/// reaped, since its group id may then belong to another group. A refusal
/// spends at most `grace` more on clean-up.
fn settle_locate(
    child: &mut impl LocateChild,
    dir: &Utf8Path,
    stdout: &std::sync::mpsc::Receiver<std::io::Result<Vec<u8>>>,
    stderr: &std::sync::mpsc::Receiver<std::io::Result<Vec<u8>>>,
    deadline: std::time::Instant,
    bound: &str,
    grace: Duration,
) -> Result<String, String> {
    use std::sync::mpsc::{Receiver, RecvTimeoutError};

    // Output first, reaping nothing: a process the command left running can
    // hold a pipe open long after the command exits, and the group kill that
    // ends it is safe only while the command is unreaped. The readers it held
    // then end on their own, answered to no one.
    let drained = |answer: &Receiver<std::io::Result<Vec<u8>>>| -> Option<Drained> {
        match answer.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
            Ok(read) => Some(Some(read)),
            Err(RecvTimeoutError::Disconnected) => Some(None),
            Err(RecvTimeoutError::Timeout) => None,
        }
    };
    let Some((stdout, stderr)) =
        drained(stdout).and_then(|out| drained(stderr).map(|err| (out, err)))
    else {
        return Err(format!(
            "it or a process it started still held its output open past {bound} ({})",
            stop_unreaped(child, grace)
        ));
    };
    let status = loop {
        match child.try_reap() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() >= deadline => {
                // Killed so no run outlives the ingest that started it; only
                // a reap proves the command is gone.
                return Err(format!(
                    "did not finish within {bound} ({})",
                    stop_unreaped(child, grace)
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => {
                // Not waitable is not known to be unreaped, so its group id
                // may already be another group's: nothing is signalled.
                return Err(format!(
                    "could not be waited on: {e}; it and any process it started were not \
                     signalled; whether they still run is not known"
                ));
            }
        }
    };
    let stopped = || "its output reader stopped without an answer".to_owned();
    let stdout = stdout
        .ok_or_else(stopped)?
        .map_err(|e| format!("printed unreadable output: {e}"))
        .and_then(|bytes| {
            String::from_utf8(bytes).map_err(|e| format!("printed unreadable output: {e}"))
        })?;
    // Read for the refusal only; an unreadable stream leaves it empty.
    let stderr = stderr
        .ok_or_else(stopped)?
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

/// The `kill(2)` operand that names exactly process group `group`: its number,
/// negated. `None` for a number that names anything else: 0 and 1 make the
/// operands for the caller's own group and for every process the caller may
/// signal, and a number past `i32::MAX` does not fit a `pid_t`. Pure: it
/// signals nothing.
fn group_operand(group: u32) -> Option<libc::pid_t> {
    if group <= 1 {
        return None;
    }
    libc::pid_t::try_from(group).ok().map(|pid| -pid)
}

/// SIGKILL to every process in process group `group`, by one direct
/// `kill(2)` call. Direct and synchronous because a helper process would hold
/// the group's number while it runs and could send its signal after the
/// group's leader is reaped and the number is free for another group; when
/// this returns, nothing of ours is left to signal the group.
///
/// `Sent` means the system accepted the signal for the group; it is not proof
/// that every member has ended. `Failed` carries the refusal or the system's
/// error, and "no such process" among them is not proof that every member or
/// descendant has ended either.
// Its home becomes the leaf crate of board card
// move-one-leaf-crate-that-holds-a-childs-identity-2026-11-15 when the crate
// map is ruled.
//
// Only the real-process test of a left process reaches it, with its own
// child's group; no test passes it a chosen number. A test that passed it 0 or
// 1 would send KILL to the caller's own group or to every process the user owns
// the moment the number check was wrong. `group_operand` carries the check
// and is tested alone.
fn kill_group(group: u32) -> GroupKill {
    let Some(operand) = group_operand(group) else {
        return GroupKill::Failed(format!(
            "group {group} refused: it would name a target other than one process group"
        ));
    };
    // SAFETY: a plain system call with two integers; no memory is touched.
    let answer = unsafe { libc::kill(operand, libc::SIGKILL) };
    if answer == 0 {
        GroupKill::Sent
    } else {
        GroupKill::Failed(std::io::Error::last_os_error().to_string())
    }
}

/// `options` with `value` written at RFC 6901 `pointer`, making every object
/// on the way and keeping every other member.
fn with_member(
    options: Option<serde_json::Value>,
    pointer: &str,
    value: serde_json::Value,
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
    *at = value;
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

/// Sessions whose servers are `sleep`: each starts and never answers, so a
/// request to it runs out `call_timeout`. For tests of how work is scheduled
/// over sessions.
#[cfg(test)]
pub(crate) struct IdleSessions {
    pub(crate) sessions: LspSessions,
    _dirs: [tempfile::TempDir; 2],
}

#[cfg(test)]
impl IdleSessions {
    /// One session per name in `languages`, in that order.
    pub(crate) async fn start(languages: &[&str], call_timeout: Duration) -> Self {
        let dirs = [
            tempfile::TempDir::new().expect("tempdir"),
            tempfile::TempDir::new().expect("tempdir"),
        ];
        let utf8 = |dir: &tempfile::TempDir| {
            Utf8Path::from_path(dir.path())
                .expect("utf8 tempdir")
                .to_owned()
        };
        let detected: Vec<DetectedServer> = languages
            .iter()
            .map(|language| DetectedServer {
                language: (*language).to_owned(),
                server: ServerCandidate::new("sleep", vec!["3600".to_owned()]),
            })
            .collect();
        let sessions = LspSessions::start(
            &SourceTree::dir(utf8(&dirs[0])),
            &utf8(&dirs[1]),
            "idle",
            &detected,
            &SessionBounds {
                call_timeout,
                query_deadline: call_timeout,
                query_retry: Duration::from_millis(1),
                shutdown_timeout: Duration::from_millis(200),
                exit_deadline: Duration::from_millis(200),
                exit_poll: Duration::from_millis(20),
                process_id: Some(std::process::id()),
                ..SessionBounds::default()
            },
            &ProjectDirs::new(),
        )
        .await
        .expect("sleep spawns");
        Self {
            sessions,
            _dirs: dirs,
        }
    }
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

    /// The warm-up reports against the longest ready wait any server has,
    /// named where it is declared: a server's own longer bound wins over the
    /// session-wide one, and a shorter or equal one leaves the session-wide
    /// one named.
    #[test]
    fn the_longest_ready_wait_is_named_where_it_is_declared() {
        let s = Duration::from_secs;
        for (case, servers, want) in [
            ("no server", vec![], (s(120), None)),
            (
                "rust declares a longer one",
                vec![("python", s(120)), ("rust", s(600))],
                (s(600), Some("rust")),
            ),
            ("a shorter own one", vec![("rust", s(60))], (s(120), None)),
            ("an equal own one", vec![("rust", s(120))], (s(120), None)),
        ] {
            let got = ReadyWait::longest(s(120), servers);
            assert_eq!((got.deadline, got.declared_by.as_deref()), want, "{case}");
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
            missing_executable_patterns: Vec::new(),
            diagnostic_failures: Vec::new(),
            hover_content_format: SessionBounds::default().hover_content_format,
            stderr_tail_bytes: 16 * 1024,
        }
    }

    /// Real gopls must consume the shipped failure rules with an isolated toolchain PATH.
    #[test]
    #[ignore = "requires installed gopls and Go; run explicitly through the load queue"]
    fn shipped_gopls_missing_tool_and_healthy_control() {
        let gopls = std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
            .map(|dir| dir.join("gopls"))
            .find(|p| p.is_file())
            .expect("installed gopls")
            .canonicalize()
            .expect("gopls path");
        let output = std::process::Command::new("go")
            .args(["env", "GOROOT"])
            .output()
            .expect("Go root");
        assert!(output.status.success());
        let go_root =
            std::path::PathBuf::from(String::from_utf8(output.stdout).expect("utf8").trim());
        let declaration = hylla_settings::shipped_lsp_declarations()
            .expect("seed")
            .into_iter()
            .find(|d| d.language() == "go")
            .expect("Go declaration");
        let declared = &declaration.candidates()[0];
        for available in [false, true] {
            let dir = tempfile::tempdir().expect("fixture");
            let root = dir.path().canonicalize().expect("root");
            let tools = root.join("tools");
            std::fs::create_dir(&tools).expect("tools");
            if available {
                #[cfg(unix)]
                std::os::unix::fs::symlink(go_root.join("bin/go"), tools.join("go"))
                    .expect("Go link");
                #[cfg(not(unix))]
                std::fs::copy(go_root.join("bin/go.exe"), tools.join("go.exe")).expect("Go copy");
            }
            let content = "package t\n\nfunc f() int { return helper() }\n";
            std::fs::write(root.join("go.mod"), "module example.com/t\n\ngo 1.23\n")
                .expect("module");
            std::fs::write(root.join("a.go"), content).expect("source");
            std::fs::write(
                root.join("b.go"),
                "package t\nfunc helper() int { return 1 }\n",
            )
            .expect("dependency");
            let mut client = Client::new_stdio_in_with_env(
                &[gopls.to_string_lossy().into_owned()],
                &root,
                [
                    ("PATH", tools.clone()),
                    ("HOME", root.clone()),
                    ("GOCACHE", root.join("cache")),
                    ("GOMODCACHE", root.join("modules")),
                    ("GOROOT", go_root.clone()),
                    ("GOTOOLCHAIN", "local".into()),
                    ("GOENV", "off".into()),
                    ("GOFLAGS", "".into()),
                    ("GOWORK", "off".into()),
                    ("GOPATH", root.join("gopath")),
                ],
            )
            .expect("gopls");
            let mut config = short_bounds(Duration::from_secs(10));
            config.ready_deadline = Duration::from_secs(60);
            config.ready_failures = declared
                .ready_failures
                .iter()
                .map(|f| bage::lsp::ReadyFailure {
                    method: f.method.clone(),
                    when: f.when.clone(),
                    message_pointer: f.message_pointer.clone(),
                    mode: bage::lsp::ReadyMode::Latest,
                })
                .collect();
            config.ready_signals = declared
                .ready_signals
                .iter()
                .map(|s| bage::lsp::ReadySignal {
                    method: s.method.clone(),
                    when: s.when.clone(),
                    mode: match s.mode {
                        hylla_settings::LspReadyMode::Latest => bage::lsp::ReadyMode::Latest,
                        hylla_settings::LspReadyMode::Once => bage::lsp::ReadyMode::Once,
                    },
                })
                .collect();
            config.missing_executable_patterns = declared
                .missing_executable_patterns
                .iter()
                .map(|p| bage::lsp::MissingExecutablePattern {
                    prefix: p.prefix.clone(),
                    suffix: p.suffix.clone(),
                })
                .collect();
            client.configure(config).expect("configuration");
            client
                .initialize(&bage::lsp::file_uri(root.to_str().expect("utf8")).to_string())
                .expect("initialize");
            let result =
                client.await_ready(root.join("a.go").to_str().expect("utf8"), content, 2, 22);
            let closed = client.close();
            if available {
                result.expect("healthy Go toolchain");
            } else {
                let error = result.expect_err("Go absent");
                let missing = MissingServerExecutable::of(
                    "go",
                    &declared.command,
                    declared.install_hint.as_deref(),
                    &error,
                )
                .expect("typed missing tool");
                assert_eq!(missing.executable, "go");
                assert_eq!(missing.command, "gopls");
                assert_eq!(missing.install_hint, declared.install_hint);
            }
            if let Err(error) = closed {
                assert!(matches!(error, LspError::Timeout { .. }));
            }
            assert_eq!(client.server_pid(), None);
        }
    }

    /// The scripted server, as the declared `language` server, run with
    /// `args`: these tests prove our own refusal text and trace, which no
    /// real server's answers change.
    fn scripted(language: &str, args: &[&str]) -> DetectedServer {
        DetectedServer {
            language: language.to_owned(),
            server: crate::testing::loading_server_candidate(
                &args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>(),
            ),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn initialize_timeout_names_session_and_hop() {
        let (_source_dir, _base_dir, source, base) = world();
        // The server never answers `initialize`, so only the declared bound
        // can end the wait.
        let mut sessions = LspSessions::start(
            &source,
            &base,
            "trace-timeout",
            &[scripted("go", &["0", "initialize"])],
            &short_bounds(Duration::from_nanos(1)),
            &ProjectDirs::new(),
        )
        .await
        .expect("the scripted server spawns");
        let outcome = sessions.initialize().await;
        sessions.close().await;
        let error = outcome.expect_err("the declared initialize bound must expire");
        let LanguageServerSessionError::NotReady { servers, .. } = error else {
            panic!("expected initialize refusal: {error}");
        };
        assert_eq!(servers.len(), 1);
        assert_eq!(
            servers[0].command,
            crate::testing::scripted_server_program()
        );
        assert!(
            servers[0].cause.contains("initialize"),
            "{}",
            servers[0].cause
        );
        assert!(servers[0].cause.contains("session"), "{}", servers[0].cause);
        assert!(servers[0].cause.contains("Timeout"), "{}", servers[0].cause);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn real_gopls_initialize_with_declared_time_is_a_healthy_control() {
        let (_source_dir, _base_dir, source, base) = world();
        let mut sessions = LspSessions::start(
            &source,
            &base,
            "trace-healthy",
            &[detected("go", "gopls", &[])],
            &short_bounds(Duration::from_secs(10)),
            &ProjectDirs::new(),
        )
        .await
        .expect("installed gopls must spawn");
        let outcome = sessions.initialize().await;
        let pids = sessions.server_pids();
        sessions.close().await;
        outcome.expect("gopls answers initialize within its declared bound");
        assert_eq!(pids.len(), 1);
        assert!(!alive(pids[0]), "close left gopls running");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn captured_lsp_reply_keeps_its_original_trace_phase() {
        use crate::lsp::trace::{TraceDeclaration, TraceWriter};
        use std::io::{Cursor, Read, Write};

        struct PeerReader {
            frames: std::sync::mpsc::Receiver<Option<Vec<u8>>>,
            current: Cursor<Vec<u8>>,
        }
        impl Read for PeerReader {
            fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
                if bytes.is_empty() {
                    return Ok(0);
                }
                loop {
                    let read = self.current.read(bytes)?;
                    if read != 0 {
                        return Ok(read);
                    }
                    match self.frames.recv() {
                        Ok(Some(frame)) => self.current = Cursor::new(frame),
                        Ok(None) | Err(_) => return Ok(0),
                    }
                }
            }
        }
        struct PeerWriter {
            frames: std::sync::mpsc::Sender<Option<Vec<u8>>>,
            pending: Vec<u8>,
            captured: std::sync::mpsc::Receiver<()>,
        }
        impl Write for PeerWriter {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.pending.extend_from_slice(bytes);
                while let Some(header_end) = self.pending.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let header = std::str::from_utf8(&self.pending[..header_end]).unwrap();
                    let length: usize = header
                        .strip_prefix("Content-Length: ")
                        .expect("LSP frame length")
                        .parse()
                        .unwrap();
                    let end = header_end + 4 + length;
                    if self.pending.len() < end {
                        break;
                    }
                    let request: serde_json::Value =
                        serde_json::from_slice(&self.pending[header_end + 4..end]).unwrap();
                    self.pending.drain(..end);
                    if request["method"] == "shutdown" {
                        let response = serde_json::json!({
                            "jsonrpc": "2.0", "id": request["id"], "result": null
                        })
                        .to_string();
                        self.frames
                            .send(Some(
                                format!("Content-Length: {}\r\n\r\n{response}", response.len())
                                    .into_bytes(),
                            ))
                            .expect("live client reader");
                        // The request deadline starts after write returns. Require
                        // actual reader capture first, not a fast peer response.
                        self.captured
                            .recv_timeout(Duration::from_secs(10))
                            .expect("reader captured shutdown reply");
                    } else if request["method"] == "exit" {
                        self.frames.send(None).expect("reader EOF");
                    }
                }
                Ok(bytes.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        struct PausedReply {
            sink: Arc<dyn RequestTraceSink>,
            entered: std::sync::mpsc::SyncSender<()>,
            captured: std::sync::mpsc::SyncSender<()>,
            release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
            finished: std::sync::mpsc::SyncSender<()>,
        }
        impl RequestTraceSink for PausedReply {
            fn record(&self, event: &RequestTraceEvent) {
                let held =
                    event.method == "shutdown" && event.hop == bage::lsp::RequestTraceHop::Reply;
                if held {
                    self.entered.send(()).expect("callback observed");
                    self.captured.send(()).expect("request write acknowledged");
                    self.release
                        .lock()
                        .expect("release lock")
                        .recv_timeout(Duration::from_secs(10))
                        .expect("bounded callback release");
                }
                self.sink.record(event);
                if held {
                    self.finished.send(()).expect("callback drained");
                }
            }
        }

        let evidence = tempfile::tempdir().expect("evidence");
        let path = Utf8PathBuf::from_path_buf(evidence.path().join("late.jsonl")).unwrap();
        let (writer, sender) = TraceWriter::open(&TraceDeclaration {
            path: path.clone(),
            capacity: std::num::NonZeroUsize::new(64).unwrap(),
        })
        .expect("trace");
        let (entered_tx, entered) = std::sync::mpsc::sync_channel(1);
        let (release, release_rx) = std::sync::mpsc::sync_channel(1);
        let (finished_tx, finished) = std::sync::mpsc::sync_channel(1);
        let (frames, replies) = std::sync::mpsc::channel();
        let (captured_tx, captured) = std::sync::mpsc::sync_channel(1);
        let mut client = Client::from_conn(
            PeerReader {
                frames: replies,
                current: Cursor::new(Vec::new()),
            },
            PeerWriter {
                frames,
                pending: Vec::new(),
                captured,
            },
        );
        client
            .configure(short_bounds(Duration::from_secs(2)))
            .expect("declared bounds");
        client.set_request_trace(
            "captured-reply".into(),
            Some(Arc::new(PausedReply {
                sink: sender.sink("lsp.close"),
                entered: entered_tx,
                captured: captured_tx,
                release: std::sync::Mutex::new(release_rx),
                finished: finished_tx,
            })),
        );
        let (mut client, closed) = tokio::task::spawn_blocking(move || {
            let closed = client.close();
            (client, closed)
        })
        .await
        .expect("close task");
        entered
            .try_recv()
            .expect("real client captured shutdown reply");
        client.set_request_trace(
            "captured-reply".into(),
            Some(sender.sink("lsp.after_close")),
        );
        release.send(()).expect("release captured callback");
        tokio::task::spawn_blocking(move || {
            finished
                .recv_timeout(Duration::from_secs(10))
                .expect("captured callback forwarded");
        })
        .await
        .expect("callback completion waiter");
        drop(client);
        drop(sender);
        writer.finish().await.expect("captured callback drained");
        assert!(matches!(
            closed,
            Err(LspError::Timeout { method, .. }) if method == "shutdown"
        ));
        let events: Vec<serde_json::Value> = std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let reply = events
            .iter()
            .find(|event| event["method"] == "shutdown" && event["hop"] == "reply")
            .expect("late reply remains durable");
        assert_eq!(
            reply["phase"], "lsp.close",
            "late reply must not use the new phase"
        );
        assert!(events.iter().any(|event| {
            event["method"] == "shutdown" && event["hop"] == "send" && event["phase"] == "lsp.close"
        }));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn initialize_reaches_declared_jsonl_before_shutdown() {
        use crate::lsp::trace::{TraceDeclaration, TraceWriter};

        let (_source_dir, _base_dir, source, base) = world();
        let evidence = tempfile::tempdir().expect("evidence");
        let path = Utf8PathBuf::from_path_buf(evidence.path().join("requests.jsonl"))
            .expect("UTF-8 evidence path");
        let declaration = TraceDeclaration {
            path: path.clone(),
            capacity: std::num::NonZeroUsize::new(64).expect("positive declared capacity"),
        };
        let (writer, sender) = TraceWriter::open(&declaration).expect("declared destination");
        let mut sessions = LspSessions::start_traced(
            &source,
            &base,
            "trace-jsonl",
            &[scripted("go", &["0"])],
            &short_bounds(Duration::from_secs(10)),
            &ProjectDirs::new(),
            Some(sender.sink("lsp.start")),
            None,
        )
        .await
        .expect("the scripted server spawns");
        let outcome = sessions.initialize().await;
        sessions.set_trace(Some(sender.sink("lsp.close")));
        sessions.close().await;
        drop(sender);
        writer.finish().await.expect("all callbacks drained");
        outcome.expect("healthy initialize");
        let lines: Vec<serde_json::Value> = std::fs::read_to_string(path)
            .expect("declared evidence")
            .lines()
            .map(|line| serde_json::from_str(line).expect("JSONL event"))
            .collect();
        let initialize: Vec<_> = lines
            .iter()
            .filter(|line| line["method"] == "initialize")
            .collect();
        assert_eq!(initialize.len(), 2, "one send and one reply");
        assert_eq!(initialize[0]["hop"], "send");
        assert_eq!(initialize[1]["hop"], "reply");
        assert_eq!(initialize[0]["request_id"], initialize[1]["request_id"]);
        assert_eq!(initialize[0]["session"], initialize[1]["session"]);
        assert!(initialize.iter().all(|event| event["phase"] == "lsp.start"));
        let shutdown: Vec<_> = lines
            .iter()
            .filter(|event| event["method"] == "shutdown")
            .collect();
        assert_eq!(shutdown.len(), 2, "shutdown send and reply remain traced");
        assert!(shutdown.iter().all(|event| event["phase"] == "lsp.close"));
        assert!(
            shutdown
                .iter()
                .all(|event| event["session"] == initialize[0]["session"])
        );
        assert!(
            initialize[0]["session"]
                .as_str()
                .is_some_and(|label| !label.is_empty())
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn document_timeout_trace_names_path_and_position() {
        let (source_dir, _base_dir, source, base) = world();
        let content = "package example\nfunc target() int { return 1 }\nfunc caller() int { return target() }\n";
        std::fs::write(source_dir.path().join("a.go"), content).expect("Go source");
        // The server never answers `textDocument/definition`, so only the
        // declared bounds can end the request.
        let mut sessions = LspSessions::start(
            &source,
            &base,
            "document-timeout",
            &[scripted("go", &["0", "textDocument/definition"])],
            &short_bounds(Duration::from_secs(10)),
            &ProjectDirs::new(),
        )
        .await
        .expect("the scripted server spawns");
        let initialized = sessions.initialize().await;
        if let Err(error) = initialized {
            sessions.close().await;
            panic!("healthy initialization required: {error}");
        }
        let document = sessions.root().join("a.go");
        let expected_uri = bage::lsp::file_uri(document.as_str()).to_string();
        let outcomes = sessions
            .run_each(std::num::NonZeroUsize::MIN, move |_, client| {
                let mut bounds = short_bounds(Duration::from_secs(10));
                bounds.call_timeout = Duration::from_nanos(1);
                bounds.query_deadline = Duration::from_millis(20);
                bounds.query_retry = Duration::from_millis(1);
                client.configure(bounds)?;
                client.definition(document.as_str(), content, 2, 28)
            })
            .await;
        sessions.close().await;
        assert_eq!(outcomes.len(), 1);
        let error = outcomes
            .into_iter()
            .next()
            .unwrap()
            .output
            .expect_err("declared one-nanosecond document request must time out");
        let LspError::QueryDeadline {
            method, path, last, ..
        } = &error
        else {
            panic!("expected query deadline retaining timeout metadata: {error}");
        };
        assert_eq!(method, "textDocument/definition");
        assert_eq!(bage::lsp::file_uri(path).to_string(), expected_uri);
        assert!(last.contains(&expected_uri), "{last}");
        assert!(last.contains("line 2"), "{last}");
        assert!(last.contains("character 28"), "{last}");
        assert!(last.contains("Timeout"), "{last}");
        assert!(last.contains("session"), "{last}");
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
            "k",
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

    #[tokio::test(flavor = "multi_thread")]
    async fn declared_missing_tool_patterns_reach_bage_client_config() {
        let (_source_dir, _base_dir, source, base) = world();
        let pattern = bage::lsp::MissingExecutablePattern {
            prefix: "tool [".into(),
            suffix: "] missing".into(),
        };
        let mut declared = detected("rust", "sleep", &["3600"]);
        declared.server.missing_executable_patterns = vec![pattern.clone()];
        let sessions = LspSessions::start(
            &source,
            &base,
            "patterns",
            &[declared, detected("go", "sleep", &["3600"])],
            &short_bounds(Duration::from_millis(40)),
            &ProjectDirs::new(),
        )
        .await
        .expect("valid configuration");
        let configured: Vec<_> = sessions
            .sessions
            .iter()
            .map(|s| s.client.config().missing_executable_patterns)
            .collect();
        sessions.close().await;
        assert_eq!(configured, [vec![pattern], vec![]]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn invalid_missing_executable_pattern_refuses_session_start() {
        let (_source_dir, _base_dir, source, base) = world();
        let mut server = detected("rust", "sleep", &["3600"]);
        server.server.missing_executable_patterns = vec![bage::lsp::MissingExecutablePattern {
            prefix: String::new(),
            suffix: " missing".to_owned(),
        }];
        let result = LspSessions::start(
            &source,
            &base,
            "invalid-pattern",
            &[server],
            &short_bounds(Duration::from_millis(40)),
            &ProjectDirs::new(),
        )
        .await;
        let error = match result {
            Ok(sessions) => {
                sessions.close().await;
                panic!("invalid configuration was accepted");
            }
            Err(error) => error,
        };
        assert!(
            matches!(error, LanguageServerSessionError::InvalidMissingExecutablePattern { language, command }
            if language == "rust" && command == "sleep")
        );
    }

    /// Every server that is not ready is named, not only the first.
    #[tokio::test(flavor = "multi_thread")]
    async fn every_not_ready_server_is_named() {
        let (_source_dir, _base_dir, source, base) = world();
        let mut sessions = LspSessions::start(
            &source,
            &base,
            "k",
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
                "k",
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
                .run_each(NonZeroUsize::new(declared).unwrap(), move |scope, _| {
                    let now = a.fetch_add(1, Ordering::SeqCst) + 1;
                    p.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(150));
                    a.fetch_sub(1, Ordering::SeqCst);
                    scope.language().to_owned()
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

    /// A server still loading holds no query slot: with one slot, the server
    /// that is ready is asked while the other is still waiting, so one
    /// project's load never blocks another's answers. The
    /// slow one's wait is first in order, so a slot-first schedule fails this.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_loading_server_never_holds_the_slot_a_ready_one_needs() {
        let (_source_dir, _base_dir, source, base) = world();
        let mut sessions = LspSessions::start(
            &source,
            &base,
            "k",
            &[
                detected("go", "sleep", &["3600"]),
                detected("rust", "sleep", &["3601"]),
            ],
            &short_bounds(Duration::MAX),
            &ProjectDirs::new(),
        )
        .await
        .expect("sleep spawns");
        let started = std::time::Instant::now();
        let outputs = sessions
            .run_each_ready(
                NonZeroUsize::MIN,
                |scope, _| {
                    if scope.language() == "go" {
                        std::thread::sleep(Duration::from_millis(1500));
                    }
                    Ok::<(), ()>(())
                },
                move |_, _| Ok::<Duration, ()>(started.elapsed()),
            )
            .await;
        sessions.close().await;
        let asked: BTreeMap<&str, Duration> = outputs
            .iter()
            .map(|o| (o.language.as_str(), *o.output.1.as_ref().expect("asked")))
            .collect();
        assert!(
            asked["rust"] < Duration::from_millis(1000),
            "the ready server waited for the loading one's slot: {asked:?}"
        );
        assert!(asked["go"] >= Duration::from_millis(1500), "{asked:?}");
        let waited: BTreeMap<&str, Duration> = outputs
            .iter()
            .map(|o| (o.language.as_str(), o.output.0))
            .collect();
        assert!(waited["go"] >= Duration::from_millis(1500), "{waited:?}");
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
            "k",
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
            "k",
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
        let merged = with_member(
            Some(declared),
            "/linkedProjects",
            serde_json::json!(["/w/Cargo.toml"]),
        );
        assert_eq!(
            merged,
            serde_json::json!({
                "checkOnSave": false,
                "linkedProjects": ["/w/Cargo.toml"],
            })
        );
        assert_eq!(
            with_member(None, "/a/b~1c", serde_json::json!(["p"])),
            serde_json::json!({"a": {"b/c": ["p"]}})
        );
        assert_eq!(
            with_member(
                Some(serde_json::json!({"cargo": {"features": "all"}})),
                "/cargo/targetDir",
                serde_json::json!("/keep/build")
            ),
            serde_json::json!({"cargo": {"features": "all", "targetDir": "/keep/build"}}),
            "a member beside a declared one keeps it"
        );
    }

    #[test]
    fn a_restart_name_matches_literally_or_by_star() {
        for (pattern, name, matches) in [
            ("Cargo.toml", "Cargo.toml", true),
            ("Cargo.toml", "Cargo.lock", false),
            ("Cargo.toml", "xCargo.toml", false),
            ("tsconfig*.json", "tsconfig.json", true),
            ("tsconfig*.json", "tsconfig.node.json", true),
            ("tsconfig*.json", "tsconfig.json.bak", false),
            ("requirements*.txt", "requirements-dev.txt", true),
            ("*", "anything", true),
            ("a*b*c", "aXbYc", true),
            ("a*b*c", "aXcYb", false),
        ] {
            assert_eq!(name_matches(pattern, name), matches, "{pattern} vs {name}");
        }
    }

    /// A file belongs to the project of its NEAREST marked directory: a crate
    /// nested in a directory of the root workspace, but in a workspace of
    /// its own, is served by its own session and never the root's.
    #[test]
    fn a_project_session_serves_the_files_of_its_nearest_marked_directory() {
        let marked: Arc<BTreeSet<Utf8PathBuf>> = Arc::new(
            ["", "crates/a", "app/tauri"]
                .into_iter()
                .map(Utf8PathBuf::from)
                .collect(),
        );
        let scope = |name: &str, dirs: &[&str]| {
            SessionScope::of_project(
                "rust",
                ProjectScope {
                    name: name.into(),
                    dirs: dirs.iter().map(Utf8PathBuf::from).collect(),
                    marked: Arc::clone(&marked),
                },
            )
        };
        let root = scope("Cargo.toml", &["", "crates/a"]);
        let app = scope("app/tauri/Cargo.toml", &["app/tauri"]);
        for (path, by_root) in [
            ("build.rs", true),
            ("crates/a/src/lib.rs", true),
            ("crates/a/src/deep/x.rs", true),
            ("app/tauri/src/main.rs", false),
            ("app/tauri/build.rs", false),
            ("app/src/ui.rs", true),
        ] {
            let path = Utf8Path::new(path);
            assert_eq!(root.serves(path), by_root, "{path}");
            assert_eq!(app.serves(path), !by_root, "{path}");
        }
        assert!(SessionScope::language_wide("rust").serves(Utf8Path::new("any/where.rs")));
        assert_eq!(app.label(), "rust (app/tauri/Cargo.toml)");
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
        let set = |list: &[&str]| -> BTreeSet<Utf8PathBuf> {
            list.iter().map(Utf8PathBuf::from).collect()
        };
        assert_eq!(
            found,
            BTreeMap::from([
                (
                    root.join("Cargo.toml").into_string(),
                    set(&["", "crates/a"])
                ),
                (
                    root.join("app/tauri/Cargo.toml").into_string(),
                    set(&["app/tauri"])
                ),
            ])
        );

        let err = locate_projects(
            &root,
            "rust",
            &discovery,
            &dirs(&["crates/a", "fixtures/stray", "fixtures/stray/src"]),
            Duration::from_secs(60),
        )
        .expect_err("cargo refuses a crate in no workspace");
        let LanguageServerSessionError::ProjectNotLocated {
            dirs: unlocated, ..
        } = &err
        else {
            panic!("expected ProjectNotLocated, got {err:?}");
        };
        let named: Vec<&str> = unlocated.iter().map(|d| d.dir.as_str()).collect();
        assert_eq!(
            named,
            ["fixtures/stray", "fixtures/stray/src"],
            "every directory is named, not the first"
        );
        assert!(
            unlocated[0].cause.contains("workspace"),
            "cargo's own words: {}",
            unlocated[0].cause
        );
        assert!(
            err.to_string()
                .contains("--ignore 'fixtures/stray/' --ignore 'fixtures/stray/src/'"),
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

    /// The SIGCHLD settings under which the system reaps a child unasked are
    /// named, and the others are not.
    #[test]
    fn a_sigchld_setting_that_reaps_children_unasked_is_named() {
        let handler: libc::sighandler_t = 0x1000;
        for (case, action, flags, reaps) in [
            ("the default", libc::SIG_DFL, 0, false),
            ("a handler", handler, 0, false),
            (
                "a handler with other flags",
                handler,
                libc::SA_RESTART,
                false,
            ),
            ("ignored", libc::SIG_IGN, 0, true),
            (
                "the default with SA_NOCLDWAIT",
                libc::SIG_DFL,
                libc::SA_NOCLDWAIT,
                true,
            ),
            (
                "a handler with SA_NOCLDWAIT",
                handler,
                libc::SA_NOCLDWAIT,
                true,
            ),
        ] {
            assert_eq!(
                reaps_children_unasked(action, flags).is_some(),
                reaps,
                "{case}"
            );
        }
    }

    /// The refusal says what is wrong: a setting that reaps is named with
    /// what it would do, and a setting that could not be read says so, and
    /// never claims the system would reap.
    #[test]
    fn a_sigchld_refusal_says_whether_the_setting_reaps_or_could_not_be_read() {
        let reaps = sigchld_refusal(&Ok((libc::SIG_IGN, 0))).expect("ignored refuses");
        assert!(reaps.contains("ignores SIGCHLD"), "{reaps}");
        assert!(
            reaps.contains("the system would reap the command"),
            "{reaps}"
        );
        assert!(reaps.contains("SIGCHLD at its default"), "{reaps}");
        assert_eq!(sigchld_refusal(&Ok((libc::SIG_DFL, 0))), None);
        let unread =
            sigchld_refusal(&Err("Bad address".to_owned())).expect("an unread setting refuses");
        assert!(
            unread.contains("SIGCHLD setting of this process could not be read"),
            "{unread}"
        );
        assert!(unread.contains("Bad address"), "{unread}");
        assert!(!unread.contains("would reap"), "{unread}");
        assert!(unread.contains("SIGCHLD at its default"), "{unread}");
    }

    /// Set only in the copy of this test program that
    /// `a_locate_run_is_not_started_while_sigchld_is_ignored` starts.
    const SIGCHLD_IGNORED_RUN: &str = "HYLLA_INGEST_TEST_SIGCHLD_IGNORED_RUN";

    /// A process that ignores SIGCHLD starts no locate command and says why:
    /// the system would reap the command at its exit, so its group id could
    /// pass to another group before a kill on the bound. The ignored state
    /// lives only in a copy of this test program, started with SIGCHLD
    /// ignored, so no other test runs under it.
    #[test]
    fn a_locate_run_is_not_started_while_sigchld_is_ignored() {
        if std::env::var_os(SIGCHLD_IGNORED_RUN).is_some() {
            let dir = tempfile::TempDir::new().expect("tempdir");
            let root = Utf8Path::from_path(dir.path()).expect("utf8").to_owned();
            let marker = root.join("started");
            let argv = vec![
                "sh".to_owned(),
                "-c".to_owned(),
                format!("touch '{marker}'; echo /proj/Cargo.toml"),
            ];
            let cause = locate_one(&root, &argv, Duration::from_secs(20))
                .expect_err("no locate command starts while SIGCHLD is ignored");
            assert!(cause.contains("SIGCHLD"), "{cause}");
            let err = locate_projects(
                &root,
                "rust",
                &ProjectDiscovery {
                    locate: argv,
                    option: "/linkedProjects".into(),
                },
                &["", "a", "b"].into_iter().map(Utf8PathBuf::from).collect(),
                Duration::from_secs(20),
            )
            .expect_err("no locate command starts while SIGCHLD is ignored");
            let said = err.to_string();
            assert_eq!(
                said.matches("SIGCHLD at its default").count(),
                1,
                "one run says it once, not once for each directory: {said}"
            );
            assert!(!marker.exists(), "a command started: {said}");
            return;
        }
        use std::os::unix::process::CommandExt;
        let name = format!(
            "{}::a_locate_run_is_not_started_while_sigchld_is_ignored",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, rest)| rest)
        );
        let mut copy = std::process::Command::new(std::env::current_exe().expect("test program"));
        copy.args(["--exact", &name, "--nocapture"])
            .env(SIGCHLD_IGNORED_RUN, "1");
        // SAFETY: `signal` is async-signal-safe, and it changes only the
        // copy about to start, never this test process.
        unsafe {
            copy.pre_exec(|| {
                if libc::signal(libc::SIGCHLD, libc::SIG_IGN) == libc::SIG_ERR {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let ran = copy.output().expect("run the copy of this test program");
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        );
        assert!(ran.status.success(), "{said}");
        assert!(said.contains("1 passed"), "the copy ran no test: {said}");
    }

    /// A locate command that records each signal and reap asked of it, and
    /// answers `try_reap` from a script. It signals nothing.
    /// Once its `try_reap` script is spent, it answers "still running" for
    /// ever, so a command that never exits can be expressed.
    struct RecordedLocate {
        calls: Vec<&'static str>,
        try_reaps: std::collections::VecDeque<std::io::Result<Option<std::process::ExitStatus>>>,
        group_kill: Option<GroupKill>,
        kill: Option<std::io::Result<()>>,
    }

    impl RecordedLocate {
        fn answering(
            try_reaps: impl IntoIterator<Item = std::io::Result<Option<std::process::ExitStatus>>>,
        ) -> Self {
            Self {
                calls: Vec::new(),
                try_reaps: try_reaps.into_iter().collect(),
                group_kill: None,
                kill: None,
            }
        }

        /// Scripts the answers of the two signals; both succeed by default.
        fn signalled(mut self, group_kill: GroupKill, kill: std::io::Result<()>) -> Self {
            self.group_kill = Some(group_kill);
            self.kill = Some(kill);
            self
        }
    }

    impl LocateChild for RecordedLocate {
        fn try_reap(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
            self.calls.push("try_reap");
            self.try_reaps.pop_front().unwrap_or(Ok(None))
        }
        fn kill_group(&mut self) -> GroupKill {
            self.calls.push("kill_group");
            self.group_kill.take().unwrap_or(GroupKill::Sent)
        }
        fn kill(&mut self) -> std::io::Result<()> {
            self.calls.push("kill");
            self.kill.take().unwrap_or(Ok(()))
        }
        fn group(&self) -> u32 {
            4242
        }
    }

    fn exited(code: i32) -> std::process::ExitStatus {
        use std::os::unix::process::ExitStatusExt;
        std::process::ExitStatus::from_raw(code << 8)
    }

    type Answer = std::sync::mpsc::Receiver<std::io::Result<Vec<u8>>>;
    type Sender = std::sync::mpsc::Sender<std::io::Result<Vec<u8>>>;

    /// A reader that has already answered `bytes`.
    fn answered(bytes: &str) -> Answer {
        let (sent, answer) = std::sync::mpsc::channel();
        sent.send(Ok(bytes.as_bytes().to_vec())).expect("send");
        answer
    }

    /// A reader that has not answered; it stays open while the sender lives.
    fn unanswered() -> (Sender, Answer) {
        std::sync::mpsc::channel()
    }

    fn settle(
        child: &mut RecordedLocate,
        stdout: &Answer,
        stderr: &Answer,
        deadline: std::time::Instant,
    ) -> Result<String, String> {
        settle_locate(
            child,
            Utf8Path::new("/w"),
            stdout,
            stderr,
            deadline,
            "the bound",
            Duration::ZERO,
        )
    }

    /// A reader still open at the deadline: the group is killed before the
    /// command is polled, and the poll that reaps it ends the clean-up.
    #[test]
    fn a_reader_open_at_the_deadline_kills_the_group_before_any_reap() {
        let mut child = RecordedLocate::answering([Ok(Some(exited(0)))]);
        let (_held, stdout) = unanswered();
        let cause = settle(
            &mut child,
            &stdout,
            &answered(""),
            std::time::Instant::now(),
        )
        .expect_err("stdout is still open");
        assert_eq!(child.calls, ["kill_group", "kill", "try_reap"]);
        assert!(
            cause.contains("held its output open past the bound"),
            "{cause}"
        );
    }

    /// The same holds when only the second reader is still open.
    #[test]
    fn a_second_reader_open_at_the_deadline_kills_the_group_before_any_reap() {
        let mut child = RecordedLocate::answering([Ok(Some(exited(0)))]);
        let (_held, stderr) = unanswered();
        let cause = settle(
            &mut child,
            &answered("/proj\n"),
            &stderr,
            std::time::Instant::now(),
        )
        .expect_err("stderr is still open");
        assert_eq!(child.calls, ["kill_group", "kill", "try_reap"]);
        assert!(
            cause.contains("held its output open past the bound"),
            "{cause}"
        );
    }

    /// Both readers ended but the command still runs at the deadline: the
    /// group is killed before the command is reaped.
    #[test]
    fn a_command_running_at_the_deadline_kills_the_group_before_the_reap() {
        let mut child = RecordedLocate::answering([Ok(None)]);
        let cause = settle(
            &mut child,
            &answered(""),
            &answered(""),
            std::time::Instant::now(),
        )
        .expect_err("the command still runs");
        assert_eq!(child.calls, ["try_reap", "kill_group", "kill", "try_reap"]);
        assert!(cause.contains("did not finish within the bound"), "{cause}");
        assert!(cause.contains("UNRESOLVED"), "{cause}");
    }

    /// Both signals fail and the command never exits: no third signal, only
    /// polls, and the answer is loud.
    #[test]
    fn cleanup_with_both_signals_failed_and_no_exit_is_unresolved() {
        let mut child = RecordedLocate::answering([]).signalled(
            GroupKill::Failed("Operation not permitted (os error 1)".to_owned()),
            Err(std::io::Error::other("no such process")),
        );
        let said = stop_unreaped(&mut child, Duration::ZERO);
        assert_eq!(child.calls, ["kill_group", "kill", "try_reap"]);
        assert!(said.contains("UNRESOLVED"), "{said}");
        assert!(said.contains("process group 4242"), "{said}");
        assert!(
            said.contains("not seen to exit within the clean-up grace"),
            "{said}"
        );
        assert!(
            said.contains("left unreaped and is not signalled again"),
            "{said}"
        );
        assert!(
            said.contains("group kill: failed: Operation not permitted (os error 1)"),
            "{said}"
        );
        assert!(said.contains("no such process"), "{said}");
    }

    /// The group number check refuses every number that would name a target
    /// other than one process group, and turns the rest into the negated
    /// operand. It is pure and calls nothing.
    #[test]
    fn group_operand_refuses_numbers_that_name_other_targets() {
        let past_pid = u32::try_from(i32::MAX).expect("fits") + 1;
        for refused in [0, 1, past_pid, u32::MAX] {
            assert_eq!(group_operand(refused), None, "{refused}");
        }
        assert_eq!(group_operand(2), Some(-2));
        assert_eq!(group_operand(4242), Some(-4242));
        let max = u32::try_from(i32::MAX).expect("fits");
        assert_eq!(group_operand(max), Some(-i32::MAX));
    }

    /// Signals sent but no exit seen: still unresolved, still no third signal.
    #[test]
    fn cleanup_with_signals_sent_and_no_exit_is_unresolved() {
        let mut child = RecordedLocate::answering([]);
        let said = stop_unreaped(&mut child, Duration::ZERO);
        assert_eq!(child.calls, ["kill_group", "kill", "try_reap"]);
        assert!(said.contains("UNRESOLVED"), "{said}");
        assert!(said.contains("group kill: sent, kill: Ok(())"), "{said}");
    }

    /// Reaped on the first poll: the clean-up ends there.
    #[test]
    fn cleanup_reaped_on_the_first_poll_ends_there() {
        let mut child = RecordedLocate::answering([Ok(Some(exited(9)))]);
        let said = stop_unreaped(&mut child, Duration::ZERO);
        assert_eq!(child.calls, ["kill_group", "kill", "try_reap"]);
        assert!(said.contains("reaped: exit status: 9"), "{said}");
        assert!(!said.contains("UNRESOLVED"), "{said}");
    }

    /// A failed wait on the first poll stops the clean-up at once.
    #[test]
    fn cleanup_stops_at_a_failed_first_poll() {
        let mut child = RecordedLocate::answering([Err(std::io::Error::other("no child"))]);
        let said = stop_unreaped(&mut child, Duration::ZERO);
        assert_eq!(child.calls, ["kill_group", "kill", "try_reap"]);
        assert!(
            said.contains("the wait for its exit failed: no child"),
            "{said}"
        );
        assert!(
            said.contains("left as it is and not signalled again"),
            "{said}"
        );
    }

    /// A failed wait after a pending poll stops the clean-up at once. The
    /// grace is one the run cannot outlive, so the script, not the clock,
    /// ends the loop.
    #[test]
    fn cleanup_stops_at_a_failed_poll_after_a_pending_one() {
        let mut child =
            RecordedLocate::answering([Ok(None), Err(std::io::Error::other("no child"))]);
        let said = stop_unreaped(&mut child, Duration::from_secs(3600));
        assert_eq!(child.calls, ["kill_group", "kill", "try_reap", "try_reap"]);
        assert!(
            said.contains("the wait for its exit failed: no child"),
            "{said}"
        );
    }

    /// A command seen to exit is answered, and nothing is signalled after.
    #[test]
    fn a_command_seen_to_exit_is_never_signalled() {
        let mut child = RecordedLocate::answering([Ok(None), Ok(Some(exited(0)))]);
        let answer = settle(
            &mut child,
            &answered("\nproj/Cargo.toml\n"),
            &answered(""),
            std::time::Instant::now() + Duration::from_secs(3600),
        );
        assert_eq!(answer.as_deref(), Ok("/w/proj/Cargo.toml"));
        assert_eq!(child.calls, ["try_reap", "try_reap"]);
    }

    /// A failed exit is refused with its error output, unsignalled.
    #[test]
    fn a_command_exiting_with_failure_refuses_unsignalled() {
        let mut child = RecordedLocate::answering([Ok(Some(exited(3)))]);
        let cause = settle(
            &mut child,
            &answered("/proj\n"),
            &answered("no manifest\n"),
            std::time::Instant::now() + Duration::from_secs(3600),
        )
        .expect_err("exit code 3");
        assert_eq!(child.calls, ["try_reap"]);
        assert!(cause.contains("no manifest"), "{cause}");
    }

    /// A reader that stopped without an answer refuses after the reap,
    /// unsignalled.
    #[test]
    fn a_reader_stopping_without_an_answer_refuses_unsignalled() {
        let mut child = RecordedLocate::answering([Ok(Some(exited(0)))]);
        let stdout = {
            let (_dropped, answer) = unanswered();
            answer
        };
        let cause = settle(
            &mut child,
            &stdout,
            &answered(""),
            std::time::Instant::now() + Duration::from_secs(3600),
        )
        .expect_err("stdout reader stopped");
        assert_eq!(child.calls, ["try_reap"]);
        assert!(cause.contains("stopped without an answer"), "{cause}");
    }

    /// A command that cannot be waited on is not known to be unreaped, so
    /// nothing is signalled and the refusal says it is not known whether they run.
    #[test]
    fn a_command_that_cannot_be_waited_on_is_left_unsignalled() {
        let mut child = RecordedLocate::answering([Err(std::io::Error::other("no child"))]);
        let cause = settle(
            &mut child,
            &answered("/proj\n"),
            &answered(""),
            std::time::Instant::now() + Duration::from_secs(3600),
        )
        .expect_err("try_reap failed");
        assert_eq!(child.calls, ["try_reap"]);
        assert!(
            cause.contains("could not be waited on: no child"),
            "{cause}"
        );
        assert!(
            cause.contains("were not signalled; whether they still run is not known"),
            "{cause}"
        );
    }

    /// A spawn failure after other servers started closes those servers.
    #[tokio::test(flavor = "multi_thread")]
    async fn spawn_failure_closes_the_servers_already_started() {
        struct Sibling(std::process::Child);
        impl Drop for Sibling {
            fn drop(&mut self) {
                if self.0.try_wait().expect("poll owned sibling").is_none() {
                    self.0.kill().expect("stop owned sibling");
                }
                self.0.wait().expect("reap owned sibling");
            }
        }
        let mut unrelated = Sibling(
            std::process::Command::new("sleep")
                .arg("3600")
                .spawn()
                .expect("unrelated sibling fixture"),
        );
        let (_source_dir, _base_dir, source, base) = world();
        let mut owned = Vec::new();
        let err = LspSessions::start_observed(
            &source,
            &base,
            "k",
            &[
                detected("go", "sleep", &["3600"]),
                detected("rust", "hylla-ingest-session-absent-server", &[]),
            ],
            &short_bounds(Duration::from_millis(40)),
            &ProjectDirs::new(),
            |pid| owned.push(pid),
        )
        .await
        .err()
        .expect("the absent server refuses");
        assert!(
            matches!(&err, LanguageServerSessionError::NotReady { servers, .. }
                if servers.len() == 1 && servers[0].language == "rust"),
            "{err:?}"
        );
        assert_eq!(owned.len(), 1, "the first server started before refusal");
        assert!(
            !alive(owned[0]),
            "owned server outlived refused start: {}",
            owned[0]
        );
        assert!(
            unrelated.0.try_wait().unwrap().is_none(),
            "unrelated sibling remains alive"
        );
    }
}
