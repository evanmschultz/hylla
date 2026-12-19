//! Refuses a code ingest whose declared language server cannot run, before any
//! store write.
//!
//! Which languages need a server, and which servers, is the caller's
//! declaration ([`LanguageServers`]), read from settings by the host: this
//! crate reads neither settings nor the environment. A language with a
//! declared server must have one runnable candidate. A language declared as
//! requiring a server refuses when none is declared, so removing a server row
//! can never ingest that code without its edges. Any other language is
//! handled by its own declared rules and needs no server.
//!
//! Runnable is proven by spawning, never by the declaration existing or by
//! parsing `PATH`: only the OS knows whether a bare name resolves and executes.
//!
//! This is the STRONGER of two bars the same registry feeds, and the gap is
//! deliberate. Ingest needs a RUNNING server because the cross-file edges come
//! out of it. The GDD write gate (`lsp_gate`, hylla-mcp) needs only the ROW,
//! because a GDD edit consumes no server — bage's structural parse does the
//! edit. So a declared-but-uninstalled server passes there and refuses here.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::process::{Command, Stdio};

pub use bage::lsp::{MissingExecutablePattern, ReadyFailure, ReadyMode, ReadySignal};
use camino::{Utf8Path, Utf8PathBuf};
use thiserror::Error;

use crate::lsp::pool::SessionPoolPolicy;
use crate::lsp::session::SessionBounds;

/// One declared way to launch a language server, the `initialize` members that
/// belong to that server rather than to a timing bound, and the status
/// notifications that say whether it has finished loading.
///
/// All ride on the CANDIDATE because all describe the executable: two servers
/// for one language take different options and speak different status
/// extensions, and only one of them might run in a container.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerCandidate {
    #[cfg(any(test, feature = "test-doubles"))]
    pub(crate) peer: Option<super::peer::Script>,
    /// Executable, bare name or path, exactly as declared.
    pub command: String,
    /// Launch arguments, in order.
    pub args: Vec<String>,
    /// What the user runs to install `command`; `None` when none was declared.
    pub install_hint: Option<String>,
    /// The declared `initializationOptions`, handed to the server VERBATIM;
    /// `None` omits the member. The shape is the server's, so nothing here
    /// inspects it — a TypeScript server's type acquisition is switched off
    /// through this and nowhere else.
    pub initialization_options: Option<serde_json::Value>,
    /// Whether `initialize` carries this process's id; `false` sends `null`,
    /// which a server in another pid namespace needs to avoid exiting at once.
    pub send_process_id: bool,
    /// The declared `capabilities.experimental`, handed to the server VERBATIM;
    /// `None` omits it. A server sends status notifications only when asked.
    pub experimental_capabilities: Option<serde_json::Value>,
    /// Status notifications that must report "done loading" before readiness
    /// is probed: a probe alone passes mid-load and the server then answers
    /// empty, so the graph would depend on timing.
    pub ready_signals: Vec<ReadySignal>,
    /// Status notifications that fail readiness at once with the server's own
    /// message.
    pub ready_failures: Vec<ReadyFailure>,
    /// This executable's declared delimiters for missing-tool errors.
    pub missing_executable_patterns: Vec<MissingExecutablePattern>,
    /// Whether the server runs with a home directory of its own, created
    /// empty for its session and removed with it; `false` inherits Hylla's. A
    /// server that reads a per-user cache would otherwise answer from what
    /// this machine holds, so one tree could ingest to two graphs.
    pub private_home: bool,
    /// Directory names linked from the checkout into the workspace copy
    /// wherever the checkout holds one beside a directory the copy has: a
    /// committed tree holds no installed dependencies, so without them a
    /// server follows no package import.
    pub linked_dirs: Vec<String>,
    /// How the server is told every project it must load; `None` leaves
    /// discovery to the server. Each project located gets a server of its
    /// own, with its own ready signal.
    pub projects: Option<ProjectDiscovery>,
    /// RFC 6901 pointer into `initializationOptions` where the absolute path
    /// of a build directory kept between ingests is written; `None` keeps
    /// none.
    pub build_dir: Option<String>,
    /// File names whose change restarts a server kept warm between ingests
    /// rather than telling it of the change; empty means any change restarts
    /// it.
    pub restart_on: Vec<String>,
    /// This server's own limits on a code-navigation query and on loading its
    /// project, in place of the session-wide ones; `None` keeps those (each
    /// server's definition carries its limit).
    pub query_bounds: Option<QueryBounds>,
}

/// One server's declared limits, in place of the session-wide ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryBounds {
    /// How long one request waits for its answer.
    pub call_timeout: std::time::Duration,
    /// How long a query is asked again before the ingest refuses.
    pub query_deadline: std::time::Duration,
    /// How long the server may take to load its project before the ingest
    /// refuses; `None` keeps the session-wide one.
    pub ready_deadline: Option<std::time::Duration>,
}

/// How a server is told every project the ingested files belong to: a server
/// discovers only the projects near its root, so one nested deeper is never
/// loaded and its files are never answered for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectDiscovery {
    /// Run with no shell in each directory holding the nearest root marker
    /// of an ingested file; the first line it prints names that directory's
    /// project.
    pub locate: Vec<String>,
    /// RFC 6901 pointer into `initializationOptions` where the list of every
    /// distinct project, as absolute paths, is written.
    pub option: String,
}

impl ServerCandidate {
    /// A candidate declaring the handshake members Hylla has always sent, no
    /// status notifications, and Hylla's own home.
    pub fn new(command: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            #[cfg(any(test, feature = "test-doubles"))]
            peer: None,
            command: command.into(),
            args,
            install_hint: None,
            initialization_options: None,
            send_process_id: true,
            experimental_capabilities: None,
            ready_signals: Vec::new(),
            ready_failures: Vec::new(),
            missing_executable_patterns: Vec::new(),
            private_home: false,
            linked_dirs: Vec::new(),
            projects: None,
            build_dir: None,
            restart_on: Vec::new(),
            query_bounds: None,
        }
    }

    /// `bounds` with this candidate's declared handshake members, status
    /// notifications and own limits applied, which is the config its own
    /// session is configured with.
    pub(crate) fn handshake(&self, bounds: &SessionBounds) -> SessionBounds {
        let (call_timeout, query_deadline, ready_deadline) = self.query_bounds.map_or(
            (
                bounds.call_timeout,
                bounds.query_deadline,
                bounds.ready_deadline,
            ),
            |own| {
                (
                    own.call_timeout,
                    own.query_deadline,
                    own.ready_deadline.unwrap_or(bounds.ready_deadline),
                )
            },
        );
        SessionBounds {
            process_id: self.send_process_id.then(std::process::id),
            initialization_options: self.initialization_options.clone(),
            experimental_capabilities: self.experimental_capabilities.clone(),
            ready_signals: self.ready_signals.clone(),
            ready_failures: self.ready_failures.clone(),
            missing_executable_patterns: self.missing_executable_patterns.clone(),
            call_timeout,
            query_deadline,
            ready_deadline,
            ..bounds.clone()
        }
    }
}

/// Every declared server, keyed by parser language name, candidates in try
/// order, plus each language's declared `requires_server`. Built by the caller
/// from its registry and unit-rule declarations.
///
/// The requirement is carried WHOLE rather than filtered down to the languages
/// that need a server: "declared to need none" and "not declared at all" are
/// different states, and a caller that keeps only the first set cannot tell them
/// apart afterwards.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LanguageServers {
    #[cfg(test)]
    fail_probes: bool,
    by_language: BTreeMap<String, Vec<ServerCandidate>>,
    requirements: BTreeMap<String, bool>,
    root_markers: BTreeMap<String, Vec<String>>,
    session_bounds: Option<SessionBounds>,
    workspace_root: Option<camino::Utf8PathBuf>,
    session_pool_policy: Option<SessionPoolPolicy>,
}

impl LanguageServers {
    #[cfg(test)]
    pub(crate) fn with_failed_probes(mut self) -> Self {
        self.fail_probes = true;
        self
    }

    /// Keys are ASCII-lowercased so a registry spelling matches the parser's
    /// lowercase language names. A language given twice keeps the later list,
    /// matching the registry's one-row-per-language upsert.
    pub fn new(declarations: impl IntoIterator<Item = (String, Vec<ServerCandidate>)>) -> Self {
        Self {
            #[cfg(test)]
            fail_probes: false,
            by_language: declarations
                .into_iter()
                .map(|(language, candidates)| (language.to_ascii_lowercase(), candidates))
                .collect(),
            requirements: BTreeMap::new(),
            root_markers: BTreeMap::new(),
            session_bounds: None,
            workspace_root: None,
            session_pool_policy: None,
        }
    }

    /// The file names that mark a project root each language's server loads,
    /// keys ASCII-lowercased as in [`Self::new`]. A language with no entry, or
    /// an empty list, declares no layout its server needs.
    #[must_use]
    pub fn with_root_markers(
        mut self,
        markers: impl IntoIterator<Item = (String, Vec<String>)>,
    ) -> Self {
        self.root_markers = markers
            .into_iter()
            .map(|(language, markers)| (language.to_ascii_lowercase(), markers))
            .collect();
        self
    }

    /// The declared root markers of `language`; empty when none are declared.
    pub fn root_markers(&self, language: &str) -> &[String] {
        self.root_markers
            .get(&language.to_ascii_lowercase())
            .map_or(&[], Vec::as_slice)
    }

    /// How long an ingest's sessions stay warm for the next ingest of the
    /// same branch. Without it an ingest that needs a session refuses rather
    /// than pick a lifetime.
    #[must_use]
    pub fn with_session_pool_policy(mut self, policy: SessionPoolPolicy) -> Self {
        self.session_pool_policy = Some(policy);
        self
    }

    /// The declared session pool policy, if any.
    pub fn session_pool_policy(&self) -> Option<SessionPoolPolicy> {
        self.session_pool_policy
    }

    /// The bounds every server session of an ingest observes. Without them an
    /// ingest that needs a session refuses rather than pick its own.
    #[must_use]
    pub fn with_session_bounds(mut self, bounds: SessionBounds) -> Self {
        self.session_bounds = Some(bounds);
        self
    }

    /// The declared session bounds, if any.
    pub fn session_bounds(&self) -> Option<&SessionBounds> {
        self.session_bounds.as_ref()
    }

    /// The directory an ingest materialises its server workspace under.
    ///
    /// Servers are rooted at a COPY, never at the caller's checkout, because a
    /// server writes into the tree it is rooted at. Where that copy lives is
    /// the host's declaration, exactly as the session bounds are; without it
    /// an ingest that needs a session refuses rather than pick a directory —
    /// and refusing is what keeps the checkout out of reach.
    #[must_use]
    pub fn in_workspace_root(mut self, root: impl Into<camino::Utf8PathBuf>) -> Self {
        self.workspace_root = Some(root.into());
        self
    }

    /// The declared workspace root, if any.
    pub fn workspace_root(&self) -> Option<&camino::Utf8Path> {
        self.workspace_root.as_deref()
    }

    /// Each language's declared `requires_server`, keys ASCII-lowercased as in
    /// [`Self::new`]. A language absent from the map is undeclared.
    #[must_use]
    pub fn with_language_requirements(
        mut self,
        declarations: impl IntoIterator<Item = (String, bool)>,
    ) -> Self {
        self.requirements = declarations
            .into_iter()
            .map(|(language, requires)| (language.to_ascii_lowercase(), requires))
            .collect();
        self
    }

    /// Whether `language` is declared as requiring a server.
    pub fn requires_server(&self, language: &str) -> bool {
        self.requirements
            .get(&language.to_ascii_lowercase())
            .copied()
            .unwrap_or(false)
    }

    /// Whether `language` is declared at all, either way. A language outside
    /// the declaration is one Hylla does not ingest.
    pub fn is_declared(&self, language: &str) -> bool {
        self.requirements
            .contains_key(&language.to_ascii_lowercase())
    }

    /// Whether any language is declared. An empty declaration cannot say
    /// which code is supported, so ingest refuses every code file under it.
    pub fn declares_languages(&self) -> bool {
        !self.requirements.is_empty()
    }

    /// The declared code languages — those whose code ingests only with a
    /// server — in name order.
    pub fn code_languages(&self) -> Vec<String> {
        self.requirements
            .iter()
            .filter(|(_, requires)| **requires)
            .map(|(language, _)| language.clone())
            .collect()
    }

    /// Whether `language`'s own declaration says its code ingests without a
    /// server — a language with nothing for a server to resolve across files.
    ///
    /// Distinct from `!requires_server`: an UNDECLARED language answers false
    /// here and false there, because nobody has said either way.
    pub fn declares_no_server(&self, language: &str) -> bool {
        self.requirements
            .get(&language.to_ascii_lowercase())
            .is_some_and(|requires| !requires)
    }

    /// The candidates declared for `language`, if any.
    pub fn candidates(&self, language: &str) -> Option<&[ServerCandidate]> {
        self.by_language
            .get(&language.to_ascii_lowercase())
            .map(Vec::as_slice)
    }
}

/// The first runnable candidate of one language.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedServer {
    /// Parser language name.
    pub language: String,
    /// The candidate that spawned.
    pub server: ServerCandidate,
}

/// A declared candidate that did not spawn.
///
/// Serializable because every host surface (CLI `--json`, MCP error data, the
/// FE wire) carries the refusal as data a caller branches on, never a string
/// it must parse for the install hint.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UnrunnableServer {
    /// Executable as declared.
    pub command: String,
    /// Declared install hint, if any.
    pub install_hint: Option<String>,
    /// The OS refusal, verbatim.
    pub cause: String,
}

/// A walked code language has no runnable server: none of its declared
/// candidates can run, or it requires a server and none is declared.
#[derive(Debug, Clone, PartialEq, Eq, Error, serde::Serialize)]
#[error(
    "ingest refused: `{language}` code needs a language server and {}",
    Candidates(language, expected)
)]
pub struct LanguageServerMissing {
    /// Parser language name.
    pub language: String,
    /// Every declared candidate, in try order, with why it did not run; empty
    /// when the language requires a server and none is declared.
    pub expected: Vec<UnrunnableServer>,
}

struct Candidates<'a>(&'a str, &'a [UnrunnableServer]);

impl fmt::Display for Candidates<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.1.is_empty() {
            return write!(
                f,
                "none is declared; declare one with `hylla lsp add {} --command <server> --arg \
                 --root-marker`, then run the ingest again",
                self.0
            );
        }
        f.write_str("none can run; ")?;
        for (i, server) in self.1.iter().enumerate() {
            if i > 0 {
                f.write_str("; ")?;
            }
            write!(f, "`{}` ({}): ", server.command, server.cause)?;
            match &server.install_hint {
                Some(hint) => write!(f, "install it with `{hint}`")?,
                None => write!(
                    f,
                    "no install hint declared; install `{}` on PATH or declare another server",
                    server.command
                )?,
            }
        }
        f.write_str(". Then run the ingest again.")
    }
}

/// For each of `languages` with a declared server, the first candidate that
/// spawns. Languages are checked in name order so the refusal is
/// deterministic; the first language with no runnable candidate, or requiring
/// a server with none declared, refuses.
///
/// # Errors
/// [`LanguageServerMissing`] naming the language and every candidate tried
/// (none when no server is declared).
pub fn detect<'a>(
    languages: impl IntoIterator<Item = &'a str>,
    servers: &LanguageServers,
) -> Result<Vec<DetectedServer>, LanguageServerMissing> {
    #[cfg(test)]
    if servers.fail_probes {
        return FailedProbe.detect(languages, servers);
    }
    ProcessProbe.detect(languages, servers)
}

#[cfg(test)]
struct FailedProbe;

#[cfg(test)]
impl CandidateProbe for FailedProbe {
    fn probe(&self, _: &ServerCandidate) -> Result<(), String> {
        Err("executable not found".into())
    }
}

trait CandidateProbe {
    fn probe(&self, candidate: &ServerCandidate) -> Result<(), String>;

    fn detect<'a>(
        &self,
        languages: impl IntoIterator<Item = &'a str>,
        servers: &LanguageServers,
    ) -> Result<Vec<DetectedServer>, LanguageServerMissing> {
        let languages: BTreeSet<String> =
            languages.into_iter().map(str::to_ascii_lowercase).collect();
        let mut detected = Vec::new();
        for language in languages {
            let Some(candidates) = servers.candidates(&language) else {
                if servers.requires_server(&language) {
                    return Err(LanguageServerMissing {
                        language,
                        expected: Vec::new(),
                    });
                }
                continue;
            };
            let mut expected = Vec::new();
            let mut found = None;
            for candidate in candidates {
                match self.probe(candidate) {
                    Ok(()) => {
                        found = Some(candidate.clone());
                        break;
                    }
                    Err(cause) => expected.push(UnrunnableServer {
                        command: candidate.command.clone(),
                        install_hint: candidate.install_hint.clone(),
                        cause,
                    }),
                }
            }
            match found {
                Some(server) => detected.push(DetectedServer { language, server }),
                None => return Err(LanguageServerMissing { language, expected }),
            }
        }
        Ok(detected)
    }
}

/// Refuses when a file of a detected language has none of its language's
/// declared root markers in its own directory or any directory above it up to
/// the root: no server rooted there can load it into a project, so every query
/// about it answers empty and readiness could only run out its deadline.
/// Necessary, not sufficient — a server may still decline a marked project,
/// which the declared ready deadline then reports.
///
/// `files` are root-relative with their parser language; `has_file` answers
/// for a root-relative path in the tree being ingested. Every unserved file of
/// every language is named, one entry per language in language order, so one
/// run shows all there is to fix.
///
/// `committed_tree_only` says whether `has_file` is answering from a committed
/// tree rather than a directory, so the refusal can say that an uncommitted
/// marker was not consulted — the reader is otherwise looking at a file on disk
/// the message claims is absent.
pub fn unserved_layout<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a Utf8Path)>,
    detected: &[DetectedServer],
    servers: &LanguageServers,
    committed_tree_only: bool,
    has_file: impl Fn(&Utf8Path) -> bool,
) -> Vec<crate::unparseable::UnservedLayout> {
    let marked: BTreeMap<&str, &[String]> = detected
        .iter()
        .map(|d| (d.language.as_str(), servers.root_markers(&d.language)))
        .filter(|(_, markers)| !markers.is_empty())
        .collect();
    let mut unserved: BTreeMap<&str, BTreeSet<&Utf8Path>> = BTreeMap::new();
    let mut served_dirs: HashMap<(&str, Utf8PathBuf), bool> = HashMap::new();
    for (language, path) in files {
        let language = language.to_ascii_lowercase();
        let Some((&key, markers)) = marked.get_key_value(language.as_str()) else {
            continue;
        };
        let dir = path.parent().unwrap_or(Utf8Path::new(""));
        let served = *served_dirs.entry((key, dir.to_owned())).or_insert_with(|| {
            dir.ancestors()
                .any(|at| markers.iter().any(|m| has_file(&at.join(m))))
        });
        if !served {
            unserved.entry(key).or_default().insert(path);
        }
    }
    unserved
        .into_iter()
        .map(|(language, paths)| crate::unparseable::UnservedLayout {
            language: language.to_owned(),
            files: paths.into_iter().map(Utf8Path::to_path_buf).collect(),
            root_markers: marked[language].to_vec(),
            committed_tree_only,
        })
        .collect()
}

/// Per language whose detected server declares [`ProjectDiscovery`], the
/// root-relative directory holding each file's NEAREST declared root marker,
/// in path order: the directories a server is told the projects of.
///
/// The nearest marker, not the outermost: a project nested in another
/// directory that holds a marker (a separate Cargo workspace under a
/// subdirectory) is only found from its own directory.
pub fn project_dirs<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a Utf8Path)>,
    detected: &[DetectedServer],
    servers: &LanguageServers,
    has_file: impl Fn(&Utf8Path) -> bool,
) -> ProjectDirs {
    let wanted: BTreeMap<&str, &[String]> = detected
        .iter()
        .filter(|d| d.server.projects.is_some())
        .map(|d| (d.language.as_str(), servers.root_markers(&d.language)))
        .filter(|(_, markers)| !markers.is_empty())
        .collect();
    let mut found = ProjectDirs::new();
    let mut nearest: HashMap<(&str, Utf8PathBuf), Option<Utf8PathBuf>> = HashMap::new();
    for (language, path) in files {
        let language = language.to_ascii_lowercase();
        let Some((&key, markers)) = wanted.get_key_value(language.as_str()) else {
            continue;
        };
        let dir = path.parent().unwrap_or(Utf8Path::new(""));
        let at = nearest
            .entry((key, dir.to_owned()))
            .or_insert_with(|| {
                dir.ancestors()
                    .find(|at| markers.iter().any(|m| has_file(&at.join(m))))
                    .map(Utf8Path::to_owned)
            })
            .clone();
        if let Some(at) = at {
            found.entry(key.to_owned()).or_default().insert(at);
        }
    }
    found
}

/// Per language, the root-relative directories its server is told the
/// projects of; see [`project_dirs`].
pub type ProjectDirs = BTreeMap<String, BTreeSet<Utf8PathBuf>>;

/// Spawns the candidate with no stdio and kills it at once: success of the
/// spawn is the whole proof. Wait for exit only after a successful stop.
struct ProcessProbe;

impl CandidateProbe for ProcessProbe {
    fn probe(&self, candidate: &ServerCandidate) -> Result<(), String> {
        #[cfg(any(test, feature = "test-doubles"))]
        if candidate.peer.is_some() {
            return Ok(());
        }
        let mut child = Command::new(&candidate.command)
            .args(&candidate.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        child.finish_probe()
    }
}

trait ProbeChild {
    fn stop(&mut self) -> std::io::Result<()>;
    fn reap(&mut self) -> std::io::Result<()>;
    fn try_reap(&mut self) -> std::io::Result<()>;

    fn finish_probe(&mut self) -> Result<(), String> {
        if let Err(error) = self.stop() {
            // It may still be running. Reap only if it already exited.
            let _ = self.try_reap();
            return Err(format!("spawned but could not be stopped: {error}"));
        }
        self.reap()
            .map_err(|e| format!("spawned but could not be reaped: {e}"))
    }
}

impl ProbeChild for std::process::Child {
    fn stop(&mut self) -> std::io::Result<()> {
        self.kill()
    }

    fn reap(&mut self) -> std::io::Result<()> {
        self.wait().map(|_| ())
    }

    fn try_reap(&mut self) -> std::io::Result<()> {
        self.try_wait().map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_stop_checks_for_exit_without_waiting_and_keeps_the_stop_error() {
        struct Unstoppable {
            checked: bool,
        }
        impl ProbeChild for Unstoppable {
            fn stop(&mut self) -> std::io::Result<()> {
                Err(std::io::Error::other("stop denied"))
            }

            fn reap(&mut self) -> std::io::Result<()> {
                panic!("the child may still be running")
            }

            fn try_reap(&mut self) -> std::io::Result<()> {
                assert!(!self.checked, "do not poll a running child");
                self.checked = true;
                Err(std::io::Error::other("exit status unavailable"))
            }
        }

        let mut child = Unstoppable { checked: false };
        assert_eq!(
            child.finish_probe().unwrap_err(),
            "spawned but could not be stopped: stop denied"
        );
        assert!(child.checked, "an exited child could be left unreaped");
    }

    const ABSENT: &str = "hylla-ingest-detect-absent-server";

    fn candidate(command: &str, args: &[&str], hint: Option<&str>) -> ServerCandidate {
        ServerCandidate {
            install_hint: hint.map(Into::into),
            ..ServerCandidate::new(command, args.iter().map(|a| (*a).to_owned()).collect())
        }
    }

    /// The session is configured with what the CANDIDATE declares, never what
    /// the shared bounds carried: the status notifications are one server's
    /// extension, so bounds shared across servers must not leak them.
    #[test]
    fn the_handshake_carries_the_candidates_status_declaration() {
        let signal = ReadySignal {
            method: "x/status".into(),
            when: serde_json::json!({"quiescent": true}),
            mode: ReadyMode::Latest,
        };
        let failure = ReadyFailure {
            method: "x/status".into(),
            when: serde_json::json!({"health": "error"}),
            message_pointer: Some("/message".into()),
            mode: ReadyMode::Latest,
        };
        let declared = ServerCandidate {
            send_process_id: false,
            initialization_options: Some(serde_json::json!({"candidate": true})),
            experimental_capabilities: Some(serde_json::json!({"statusNotification": true})),
            ready_signals: vec![signal.clone()],
            ready_failures: vec![failure.clone()],
            ..candidate("srv", &[], None)
        };
        let shared = SessionBounds {
            experimental_capabilities: Some(serde_json::json!({"other": 1})),
            ready_signals: vec![ReadySignal {
                method: "other".into(),
                when: serde_json::json!(null),
                mode: ReadyMode::Latest,
            }],
            ..SessionBounds::default()
        };
        let got = declared.handshake(&shared);
        assert_eq!(got.process_id, None);
        assert_eq!(
            got.initialization_options,
            Some(serde_json::json!({"candidate": true}))
        );
        assert_eq!(
            got.experimental_capabilities,
            Some(serde_json::json!({"statusNotification": true}))
        );
        assert_eq!(got.ready_signals, [signal]);
        assert_eq!(got.ready_failures, [failure]);
        let silent = candidate("srv", &[], None).handshake(&shared);
        assert_eq!(silent.experimental_capabilities, None);
        assert!(silent.ready_signals.is_empty() && silent.ready_failures.is_empty());
    }

    #[test]
    fn missing_tool_grammar_is_owned_by_each_candidate() {
        let pattern = MissingExecutablePattern {
            prefix: "tool [".into(),
            suffix: "] missing".into(),
        };
        let shared = SessionBounds {
            missing_executable_patterns: vec![MissingExecutablePattern {
                prefix: "other ".into(),
                suffix: " absent".into(),
            }],
            ..SessionBounds::default()
        };
        let declared = ServerCandidate {
            missing_executable_patterns: vec![pattern.clone()],
            ..candidate("srv", &[], None)
        };
        assert_eq!(
            declared.handshake(&shared).missing_executable_patterns,
            [pattern]
        );
        assert!(
            candidate("plain", &[], None)
                .handshake(&shared)
                .missing_executable_patterns
                .is_empty()
        );
    }

    /// A server's own limits replace the session-wide ones for its session
    /// alone; a ready bound it leaves out, or a server declaring none, keeps
    /// the session-wide one, and no other bound moves.
    #[test]
    fn the_handshake_takes_the_candidates_own_query_limits() {
        use std::time::Duration;
        let s = Duration::from_secs;
        let shared = SessionBounds {
            call_timeout: s(120),
            query_deadline: s(120),
            ready_deadline: s(120),
            ..SessionBounds::default()
        };
        let own = |ready_deadline| ServerCandidate {
            query_bounds: Some(QueryBounds {
                call_timeout: s(300),
                query_deadline: s(301),
                ready_deadline,
            }),
            ..candidate("srv", &[], None)
        };
        for (case, server, want) in [
            (
                "own ready bound",
                own(Some(s(600))),
                (s(300), s(301), s(600)),
            ),
            ("no own ready bound", own(None), (s(300), s(301), s(120))),
            (
                "no own bounds",
                candidate("srv", &[], None),
                (s(120), s(120), s(120)),
            ),
        ] {
            let got = server.handshake(&shared);
            assert_eq!(
                (got.call_timeout, got.query_deadline, got.ready_deadline),
                want,
                "{case}"
            );
        }
    }

    struct ScriptedProbe;

    impl CandidateProbe for ScriptedProbe {
        fn probe(&self, candidate: &ServerCandidate) -> Result<(), String> {
            match candidate.command.as_str() {
                ABSENT => Err("executable not found".into()),
                "primary" | "fallback" => Ok(()),
                other => panic!("unexpected candidate {other}"),
            }
        }
    }

    #[test]
    fn absent_server_refuses_naming_command_and_hint() {
        let absent = candidate(ABSENT, &[], Some("cargo install it"));
        let servers = LanguageServers::new([("Rust".to_owned(), vec![absent])]);
        let err = ScriptedProbe
            .detect(["rust"], &servers)
            .expect_err("absent server refuses");
        assert_eq!(err.language, "rust");
        assert_eq!(err.expected.len(), 1);
        assert_eq!(err.expected[0].cause, "executable not found");
        let text = err.to_string();
        assert!(text.contains(ABSENT), "{text}");
        assert!(
            text.contains("install it with `cargo install it`"),
            "{text}"
        );
    }

    #[test]
    fn absent_server_without_hint_still_says_install() {
        let servers =
            LanguageServers::new([("rust".to_owned(), vec![candidate(ABSENT, &[], None)])]);
        let text = ScriptedProbe
            .detect(["rust"], &servers)
            .expect_err("absent server refuses")
            .to_string();
        assert!(text.contains(ABSENT) && text.contains("install"), "{text}");
    }

    #[test]
    fn first_runnable_candidate_in_declared_order_wins() {
        let servers = LanguageServers::new([(
            "python".to_owned(),
            vec![
                candidate(ABSENT, &[], Some("hint")),
                candidate("primary", &["--stdio"], None),
                candidate("fallback", &[], None),
            ],
        )]);
        let detected = ScriptedProbe
            .detect(["python"], &servers)
            .expect("second candidate runs");
        assert_eq!(
            detected,
            [DetectedServer {
                language: "python".into(),
                server: candidate("primary", &["--stdio"], None),
            }]
        );
    }

    #[test]
    fn detection_skips_an_absent_command_and_selects_a_runnable_one() {
        let runnable = candidate("sleep", &["60"], None);
        let servers = LanguageServers::new([(
            "python".into(),
            vec![candidate(ABSENT, &[], None), runnable.clone()],
        )]);
        assert_eq!(
            detect(["python"], &servers),
            Ok(vec![DetectedServer {
                language: "python".into(),
                server: runnable,
            }])
        );
    }

    #[test]
    fn undeclared_language_needs_no_server() {
        let servers =
            LanguageServers::new([("rust".to_owned(), vec![candidate(ABSENT, &[], None)])]);
        assert_eq!(detect(["markdown", "json"], &servers), Ok(vec![]));
    }

    #[test]
    fn required_language_with_no_declared_server_refuses_naming_lsp_add() {
        let servers = LanguageServers::new([]).with_language_requirements([
            ("Rust".to_owned(), true),
            ("markdown".to_owned(), false),
        ]);
        let err = detect(["rust", "markdown"], &servers).expect_err("rust requires a server");
        assert_eq!(
            err,
            LanguageServerMissing {
                language: "rust".into(),
                expected: vec![],
            }
        );
        let text = err.to_string();
        assert!(
            text.contains("`rust`")
                && text.contains("none is declared")
                && text.contains("hylla lsp add rust"),
            "{text}"
        );
    }

    /// A marker in the file's own directory or any directory above it serves
    /// the file; one in a sibling or below it does not; an undeclared marker
    /// list checks nothing.
    #[test]
    fn a_root_marker_serves_the_files_below_it_only() {
        let rust = || DetectedServer {
            language: "rust".into(),
            server: candidate("true", &[], None),
        };
        let servers =
            LanguageServers::new([("rust".to_owned(), vec![candidate("true", &[], None)])])
                .with_root_markers([("rust".to_owned(), vec!["Cargo.toml".to_owned()])]);
        let tree: BTreeSet<&str> = [
            "crates/a/Cargo.toml",
            "crates/a/src/deep/x.rs",
            "crates/b/src/lib.rs",
            "crates/b/src/nested/Cargo.toml",
            "tools/y.rs",
        ]
        .into();
        let has = |p: &Utf8Path| tree.contains(p.as_str());
        let files = |paths: &[&'static str]| -> Vec<(&'static str, &'static Utf8Path)> {
            paths.iter().map(|p| ("rust", Utf8Path::new(*p))).collect()
        };
        assert_eq!(
            unserved_layout(
                files(&["crates/a/src/deep/x.rs"]),
                &[rust()],
                &servers,
                false,
                has
            ),
            []
        );
        let unserved = unserved_layout(
            files(&[
                "tools/y.rs",
                "crates/b/src/lib.rs",
                "crates/a/src/deep/x.rs",
            ]),
            &[rust()],
            &servers,
            false,
            has,
        );
        assert_eq!(
            unserved,
            [crate::unparseable::UnservedLayout {
                language: "rust".into(),
                files: vec!["crates/b/src/lib.rs".into(), "tools/y.rs".into()],
                root_markers: vec!["Cargo.toml".into()],
                committed_tree_only: false,
            }],
            "sibling and nested markers serve nothing above them, and every such file is named"
        );
        assert_eq!(
            unserved_layout(
                files(&["tools/y.rs"]),
                &[rust()],
                &LanguageServers::new([]),
                false,
                has
            ),
            []
        );
        let with_root = |p: &Utf8Path| p.as_str() == "Cargo.toml";
        assert_eq!(
            unserved_layout(
                files(&["tools/y.rs"]),
                &[rust()],
                &servers,
                false,
                with_root
            ),
            []
        );
    }

    /// A marker under a subdirectory of an ancestor serves the file, so a
    /// project file a build writes into a subdirectory can be declared as the
    /// server finds it.
    #[test]
    fn a_marker_may_name_a_subpath_below_an_ancestor() {
        let go = || DetectedServer {
            language: "go".into(),
            server: candidate("true", &[], None),
        };
        let servers = LanguageServers::new([("go".to_owned(), vec![candidate("true", &[], None)])])
            .with_root_markers([("go".to_owned(), vec!["build/go.work".to_owned()])]);
        let has = |p: &Utf8Path| p.as_str() == "build/go.work";
        assert_eq!(
            unserved_layout(
                [("go", Utf8Path::new("src/deep/main.go"))],
                &[go()],
                &servers,
                false,
                has
            ),
            []
        );
        let elsewhere = |p: &Utf8Path| p.as_str() == "other/go.work";
        assert!(
            !unserved_layout(
                [("go", Utf8Path::new("src/deep/main.go"))],
                &[go()],
                &servers,
                false,
                elsewhere
            )
            .is_empty(),
            "a marker outside every ancestor's declared subdirectory must not serve the file"
        );
    }

    /// A committed-tree ingest says an uncommitted marker was not consulted.
    /// Without that clause the refusal contradicts a marker the reader can
    /// see on disk, and reads as a bug rather than an action.
    #[test]
    fn a_committed_tree_refusal_names_the_uncommitted_marker_case() {
        let go = || DetectedServer {
            language: "go".into(),
            server: candidate("true", &[], None),
        };
        let servers = LanguageServers::new([("go".to_owned(), vec![candidate("true", &[], None)])])
            .with_root_markers([("go".to_owned(), vec!["go.mod".to_owned()])]);
        let none = |_: &Utf8Path| false;
        let refuse = |committed_tree_only| {
            unserved_layout(
                [("go", Utf8Path::new("src/main.go"))],
                &[go()],
                &servers,
                committed_tree_only,
                none,
            )
            .first()
            .expect("no marker anywhere refuses")
            .to_string()
        };
        let committed = refuse(true);
        assert!(
            committed.contains("UNCOMMITTED or ignored marker does not count")
                && committed.contains("ingest the directory"),
            "{committed}"
        );
        let directory = refuse(false);
        assert!(
            !directory.contains("UNCOMMITTED"),
            "a directory ingest must not be told about commits: {directory}"
        );
    }

    #[test]
    fn language_not_requiring_a_server_needs_none() {
        let servers = LanguageServers::new([]).with_language_requirements([
            ("rust".to_owned(), true),
            ("markdown".to_owned(), false),
        ]);
        assert_eq!(detect(["markdown"], &servers), Ok(vec![]));
    }

    /// Declared-to-need-none and undeclared answer the same question
    /// differently, which is the whole reason the requirement is carried whole.
    #[test]
    fn declares_no_server_separates_a_declared_false_from_an_undeclared_language() {
        let servers = LanguageServers::new([]).with_language_requirements([
            ("Markdown".to_owned(), false),
            ("rust".to_owned(), true),
        ]);
        assert!(servers.declares_no_server("markdown"));
        assert!(!servers.requires_server("markdown"));
        assert!(
            !servers.declares_no_server("zig"),
            "undeclared says nothing"
        );
        assert!(!servers.requires_server("zig"));
        assert!(servers.requires_server("Rust"));
        assert!(!servers.declares_no_server("rust"));
    }
}
