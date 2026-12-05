//! The `lsp_servers` repo: the BYO Language Server registry, held in
//! settings.db.
//!
//! WHY it exists: code ingest builds cross-file edges from a real language
//! server, and the GDD-IDE stack (hover/goto/format/lint) launches one too.
//! Which server a language uses is a user DECLARATION — `rust-analyzer` vs a
//! fork, `basedpyright` vs `pyright`, custom flags, custom workspace-root
//! sentinels. Hylla ships SEEDED, EDITABLE defaults
//! ([`SettingsDb::seed_default_lsp_servers`], data in `seed/lsp_servers.json`),
//! never a compiled table: a seeded row is an ordinary row the user may edit or
//! remove. Re-seeding follows the conffile rule: an unedited row takes a newer
//! shipped body, an edited or removed one is left as the user left it.
//!
//! Each `(language)` maps to an [`LspDeclaration`]: ORDERED candidates (the
//! primary is `command`/`args`/`install_hint`, the rest `fallbacks`), each with
//! the install hint a missing-server error points the user at, plus optional
//! `root_markers` (`None` = the gate falls back to its own anchor).
//! [`LspServer`] is the primary-candidate view older surfaces write through.
//!
//! Fail-loud: an unregistered language is a typed
//! [`SettingsError::LspNotRegistered`], NEVER a silent built-in fallback — a
//! compiled fallback would be a declaration the user cannot see or edit.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::db::{Query, Row, Transaction, Value};
use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::retry::{count_returned_with_lock_retry, execute_with_lock_retry};
use crate::seed::{
    Conffile, ShippedDifference, ShippedSeedReport, canonical_hash, conffile_verdict,
    record_shipped, seed_read_first, shipped_row_id, unreadable,
};
use crate::util::{self, Listing};
use crate::{SealDriverError, SettingsDb, SettingsError};

/// One `lsp_servers` row: how to launch the language server for `language`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspServer {
    /// Language key (PK, e.g. `"rust"`). CANONICALIZED to ASCII-lowercase on write
    /// AND lookup ([`SettingsDb::lsp_set`]/`lsp_get`/`lsp_remove`) so it always
    /// matches the L2 gate's query — bage's `Lang::name` is canonical lowercase
    /// (`"rust"`, `"toml"`, …). Without this a `"Python"`/`"Toml"` registration
    /// would store verbatim and NEVER satisfy the lowercase gate query — a silent
    /// miss (NIT L2fix). A bage typo (`"rustt"`) still won't match, but that is
    /// not a real language and cannot be validated here without a bage dep.
    pub language: String,
    /// Server executable (looked up on `PATH` or an absolute path by the L2
    /// gate — this repo stores the string verbatim, never resolves it).
    pub command: String,
    /// Launch arguments, in order (stored as a JSON array).
    pub args: Vec<String>,
    /// Optional workspace-root sentinel filenames (e.g. `["Cargo.toml"]`);
    /// `None` = the L2 gate uses its own default anchor. Stored as a nullable
    /// JSON array — an empty `Vec` is DISTINCT from `None` (explicit "no
    /// markers" vs "unspecified") and round-trips as `[]`.
    pub root_markers: Option<Vec<String>>,
    /// The command a user runs to install `command`; `None` = none declared,
    /// so a missing-server error can only say the server is missing.
    pub install_hint: Option<String>,
}

/// One way to launch a language server, how to install it when absent, the
/// `initialize` members that are the server's own rather than a timing bound,
/// and the status notifications that say whether it has finished loading.
///
/// Per CANDIDATE, not per language: a language's candidates are DIFFERENT
/// executables — `tsc --lsp` and `typescript-language-server` both serve
/// TypeScript and take different options — so one blob per language could only
/// be right for one of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspCandidate {
    /// Executable, looked up on `PATH` or absolute; stored verbatim.
    pub command: String,
    /// Launch arguments, in order.
    #[serde(default)]
    pub args: Vec<String>,
    /// The command a user runs to install this server. `None` = the declarer
    /// gave none, so an error can say only that the server is missing.
    #[serde(default)]
    pub install_hint: Option<String>,
    /// The `initializationOptions` member of `initialize`, handed to the server
    /// VERBATIM; `None` omits the member.
    ///
    /// The shape belongs to the SERVER, so Hylla defines none of it and encodes
    /// no policy. Server behaviour reachable no other way is declared here: a
    /// TypeScript server's automatic type acquisition, which runs a package
    /// manager and reaches the network, is switched off through this member and
    /// nowhere else.
    #[serde(default)]
    pub initialization_options: Option<serde_json::Value>,
    /// Whether `initialize` carries this process's id; `false` sends `null`.
    ///
    /// A server exits when the pid it was given stops being alive, and a server
    /// in another pid namespace — a container — sees the host's pid as dead
    /// from the start, so such a server needs `false`.
    #[serde(default = "send_process_id_default")]
    pub send_process_id: bool,
    /// The `capabilities.experimental` member of `initialize`, handed to the
    /// server VERBATIM; `None` omits it. A server sends its status
    /// notifications only when asked here, so a ready signal or failure rule on
    /// such a notification needs its opt-in declared alongside it.
    #[serde(default)]
    pub experimental_capabilities: Option<serde_json::Value>,
    /// Status notifications that mean "done loading". Readiness is not
    /// probed until each holds, as its mode reads it, because a probe alone
    /// passes while a server is still loading and then answers empty.
    #[serde(default)]
    pub ready_signals: Vec<LspReadySignal>,
    /// Status notifications that mean "not functional and done trying":
    /// readiness fails at once while the latest one matches.
    #[serde(default)]
    pub ready_failures: Vec<LspReadyFailure>,
    /// Whether the server runs with a home directory of its own: created
    /// empty for the session beside its workspace copy, removed with it, and
    /// named by every variable a program reads its per-user directories from.
    /// `false` inherits Hylla's.
    ///
    /// A server that reads a per-user cache answers from whatever that cache
    /// holds on this machine, so the same code ingests to a different graph on
    /// two machines; a TypeScript server resolves imports from its global
    /// typings cache whether or not type acquisition is on. Left unset when
    /// false, so declarations written before it existed hash as they did.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private_home: bool,
    /// What the server's workspace copy needs beyond the ingested files, and
    /// how the server is told every project in it. `None` declares neither.
    /// Left unset when `None`, so declarations written before it existed hash
    /// as they did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<LspWorkspace>,
    /// This server's own limits on a code-navigation query and on loading its
    /// project, in place of the session-wide `lsp.session_bounds` ones (each
    /// server's definition carries the limit the user declares). `None` keeps
    /// the session-wide limits. Left unset when `None`, so declarations written before it
    /// existed hash as they did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_bounds: Option<LspQueryBounds>,
    /// Literal delimiters for missing-tool errors this server reports.
    /// An omitted declaration disables this classification.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_executable_patterns: Vec<LspMissingExecutablePattern>,
}

/// The server's literal text surrounding a missing executable name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspMissingExecutablePattern {
    /// Text immediately before the executable name.
    pub prefix: String,
    /// Text immediately after the executable name.
    pub suffix: String,
}

/// One server's own limits, in milliseconds, in place of the session-wide
/// `lsp.session_bounds` ones.
///
/// `call_timeout_ms` and `query_deadline_ms` are declared together, because
/// they bound one wait: an attempt unanswered after `call_timeout_ms` is
/// abandoned and asked again, so a deadline above a shorter attempt limit never
/// lets the slow answer arrive. `ready_deadline_ms` bounds a different wait,
/// the server loading its project, so it may be left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspQueryBounds {
    /// How long one request waits for its answer.
    pub call_timeout_ms: u64,
    /// How long a query is asked again before the ingest refuses.
    pub query_deadline_ms: u64,
    /// How long the server may take to load its project before the ingest
    /// refuses; `None` keeps the session-wide `ready_deadline_ms`. Left unset
    /// when `None`, so declarations written before it existed hash as they
    /// did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_deadline_ms: Option<u64>,
    /// Why this server needs limits of its own, for the person reading the
    /// declaration. Never read by Hylla.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// What a server's workspace copy needs beyond the ingested files.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspWorkspace {
    /// Directory names linked, read as they are, from the checkout into the
    /// copy wherever the checkout holds one beside a directory the copy has.
    ///
    /// A committed tree holds no installed dependencies, so a server rooted at
    /// its copy finds none of the packages the code imports; a TypeScript
    /// server needs the project's `node_modules` to follow a package import.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_dirs: Vec<String>,
    /// How the server is told every project it must load. `None` leaves
    /// discovery to the server, which finds only what lies near its root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<LspProjects>,
    /// RFC 6901 pointer into `initialization_options` where Hylla writes the
    /// absolute path of a build directory kept for this server between
    /// ingests, one per repository, branch and project, under Hylla's own
    /// data directory. `None` keeps nothing.
    ///
    /// A server that builds the project to answer — rust-analyzer runs every
    /// build script and proc macro before it is ready — otherwise rebuilds
    /// from nothing on every ingest, because its workspace copy is fresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_dir: Option<String>,
    /// File names whose change makes a server kept warm between ingests
    /// restart instead of being told of the change: files that reshape the
    /// project the server loaded, which an edit to one source file does not.
    /// Matched against a changed path's last component.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub restart_on: Vec<String>,
}

/// How a server is told every project root the ingested files belong to.
///
/// A server discovers projects near the root it is opened at; one nested
/// deeper — a second Cargo workspace under a subdirectory — is never loaded,
/// and every question about its files goes unanswered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspProjects {
    /// Run, with no shell, in each directory holding the nearest root marker
    /// of an ingested file; its output's first line names the project that
    /// directory belongs to (a manifest path). Each distinct answer is one
    /// project.
    pub locate: Vec<String>,
    /// RFC 6901 pointer into `initialization_options` the list of every
    /// project, as absolute paths, is written at.
    pub option: String,
}

/// A server status notification that must match `when` before readiness is
/// probed, and while answers are taken. The method and shape are the server's
/// own extension, so Hylla names no server and no method.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspReadySignal {
    /// The notification method to watch.
    pub method: String,
    /// Members the params must carry, compared recursively: an object matches
    /// when every member named matches; any other value must be equal.
    pub when: serde_json::Value,
    /// Whether the latest notification or any notification counts. Absent
    /// reads as [`LspReadyMode::Latest`], and `latest` is left unwritten, so
    /// declarations written before the member existed hash as they did.
    #[serde(default, skip_serializing_if = "LspReadyMode::is_latest")]
    pub mode: LspReadyMode,
}

/// How a server's notifications count toward an [`LspReadySignal`].
///
/// A server re-sends a STATE whenever it changes, so only its latest value is
/// true. It says an EVENT once, and the method that carried it goes on to
/// carry unrelated messages: read as a state, the event is un-met by the next
/// unrelated message, and every answer is held until the query bound runs out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LspReadyMode {
    /// A state: the signal holds only while the latest notification of its
    /// method matches.
    #[default]
    Latest,
    /// An event: the signal holds from the first matching notification on,
    /// whatever the server says after.
    Once,
}

impl LspReadyMode {
    /// Whether this is the mode a declaration silent about it reads as.
    pub fn is_latest(&self) -> bool {
        *self == Self::Latest
    }
}

/// A server status notification that, while it is the LATEST and matches
/// `when`, fails readiness at once with the server's own message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspReadyFailure {
    /// The notification method to watch.
    pub method: String,
    /// Members the params must carry, matched as [`LspReadySignal::when`] is.
    pub when: serde_json::Value,
    /// RFC 6901 pointer to the server's message inside the params; `None`
    /// reports the whole params.
    #[serde(default)]
    pub message_pointer: Option<String>,
}

/// A declaration silent about the pid keeps the wire behaviour every Hylla
/// release so far has had.
const fn send_process_id_default() -> bool {
    true
}

impl LspCandidate {
    /// A candidate launched by `command` with `args`, declaring the handshake
    /// members Hylla has always sent and no status notifications.
    pub fn new(command: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            command: command.into(),
            args,
            install_hint: None,
            initialization_options: None,
            send_process_id: send_process_id_default(),
            experimental_capabilities: None,
            ready_signals: Vec::new(),
            ready_failures: Vec::new(),
            private_home: false,
            workspace: None,
            query_bounds: None,
            missing_executable_patterns: Vec::new(),
        }
    }
}

/// A validated [`LspDeclaration`] could not be built.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum InvalidLspDeclaration {
    /// The language key was empty.
    #[error("lsp declaration has an empty language")]
    EmptyLanguage,
    /// No candidate server was declared; nothing could ever launch.
    #[error("lsp declaration for `{language}` declares no candidate server")]
    NoCandidates { language: String },
    /// Candidate `position` (0 = primary) has an empty command.
    #[error("lsp declaration for `{language}`: candidate {position} has an empty command")]
    EmptyCommand { language: String, position: usize },
    /// Candidate `position` declares an install hint that is empty; absence is
    /// spelled `None`, so an empty string can only be a mistake.
    #[error("lsp declaration for `{language}`: candidate {position} has an empty install hint")]
    EmptyInstallHint { language: String, position: usize },
    /// Candidate `position` declares a ready signal or failure rule with an
    /// empty method, which no notification can ever carry: a signal would hold
    /// readiness until its deadline, a rule would never fire.
    #[error(
        "lsp declaration for `{language}`: candidate {position} watches a status notification \
         with an empty method"
    )]
    EmptyStatusMethod { language: String, position: usize },
    /// Empty or control-character delimiters cannot safely name a missing tool.
    #[error(
        "lsp declaration for `{language}`: candidate {position} has invalid missing_executable_patterns delimiters; use non-empty text without control characters"
    )]
    InvalidMissingExecutablePattern { language: String, position: usize },
    /// Candidate `position` declares a failure message pointer that is not an
    /// RFC 6901 pointer, so it could never find the message.
    #[error(
        "lsp declaration for `{language}`: candidate {position} has message pointer {pointer:?}, \
         which is not an RFC 6901 pointer (it must be empty or start with `/`)"
    )]
    InvalidMessagePointer {
        language: String,
        position: usize,
        pointer: String,
    },
    /// Candidate `position` declares how its projects are found, but no
    /// command to find them or no pointer that could place them.
    #[error(
        "lsp declaration for `{language}`: candidate {position} declares workspace.projects with \
         {problem}"
    )]
    InvalidProjects {
        language: String,
        position: usize,
        problem: &'static str,
    },
    /// Candidate `position` declares a build directory pointer that is not an
    /// RFC 6901 pointer to a member, so the path could never be placed.
    #[error(
        "lsp declaration for `{language}`: candidate {position} has build_dir {pointer:?}, which \
         is not an RFC 6901 pointer to a member (it must start with `/`)"
    )]
    InvalidBuildDir {
        language: String,
        position: usize,
        pointer: String,
    },
    /// Candidate `position` declares a restart file name that is not one plain
    /// name, which no changed path's last component can be.
    #[error(
        "lsp declaration for `{language}`: candidate {position} restarts on {name:?}, which is \
         not a single file name"
    )]
    InvalidRestartOn {
        language: String,
        position: usize,
        name: String,
    },
    /// Candidate `position` declares a linked directory that is not one plain
    /// name, which could reach outside the directory it sits in.
    #[error(
        "lsp declaration for `{language}`: candidate {position} links {name:?}, which is not a \
         single directory name"
    )]
    InvalidLinkedDir {
        language: String,
        position: usize,
        name: String,
    },
    /// Candidate `position` declares a query limit of 0, which fails every
    /// request before its answer can arrive.
    #[error(
        "lsp declaration for `{language}`: candidate {position} declares query_bounds.{field} = 0, \
         which fails every request before it can be answered; declare a number of milliseconds \
         above 0"
    )]
    ZeroQueryBound {
        language: String,
        position: usize,
        field: &'static str,
    },
}

/// A language's full server declaration: ordered candidates, tried first to
/// last, plus optional workspace-root sentinels.
#[derive(Debug, Clone, PartialEq)]
pub struct LspDeclaration {
    language: String,
    candidates: Vec<LspCandidate>,
    root_markers: Option<Vec<String>>,
}

impl LspDeclaration {
    /// Validates and builds a declaration; `language` is canonicalized to
    /// ASCII-lowercase exactly as [`SettingsDb::lsp_set`] keys it.
    ///
    /// # Errors
    /// [`InvalidLspDeclaration`] for an empty language, no candidates, an empty
    /// command, or an empty install hint.
    pub fn new(
        language: &str,
        candidates: Vec<LspCandidate>,
        root_markers: Option<Vec<String>>,
    ) -> Result<Self, InvalidLspDeclaration> {
        let language = language.to_ascii_lowercase();
        if language.is_empty() {
            return Err(InvalidLspDeclaration::EmptyLanguage);
        }
        if candidates.is_empty() {
            return Err(InvalidLspDeclaration::NoCandidates { language });
        }
        for (position, c) in candidates.iter().enumerate() {
            if c.command.is_empty() {
                return Err(InvalidLspDeclaration::EmptyCommand { language, position });
            }
            if c.install_hint.as_deref() == Some("") {
                return Err(InvalidLspDeclaration::EmptyInstallHint { language, position });
            }
            if c.missing_executable_patterns.iter().any(|p| {
                p.prefix.is_empty()
                    || p.suffix.is_empty()
                    || p.prefix.chars().any(char::is_control)
                    || p.suffix.chars().any(char::is_control)
            }) {
                return Err(InvalidLspDeclaration::InvalidMissingExecutablePattern {
                    language,
                    position,
                });
            }
            let methods = c.ready_signals.iter().map(|s| s.method.as_str());
            if methods
                .chain(c.ready_failures.iter().map(|f| f.method.as_str()))
                .any(str::is_empty)
            {
                return Err(InvalidLspDeclaration::EmptyStatusMethod { language, position });
            }
            if let Some(pointer) = c
                .ready_failures
                .iter()
                .filter_map(|f| f.message_pointer.as_deref())
                .find(|p| !p.is_empty() && !p.starts_with('/'))
            {
                return Err(InvalidLspDeclaration::InvalidMessagePointer {
                    language,
                    position,
                    pointer: pointer.to_owned(),
                });
            }
            if let Some(bounds) = &c.query_bounds {
                for (field, value) in [
                    ("call_timeout_ms", Some(bounds.call_timeout_ms)),
                    ("query_deadline_ms", Some(bounds.query_deadline_ms)),
                    ("ready_deadline_ms", bounds.ready_deadline_ms),
                ] {
                    if value == Some(0) {
                        return Err(InvalidLspDeclaration::ZeroQueryBound {
                            language,
                            position,
                            field,
                        });
                    }
                }
            }
            let Some(workspace) = &c.workspace else {
                continue;
            };
            if let Some(name) = workspace.linked_dirs.iter().find(|name| {
                name.is_empty() || *name == "." || *name == ".." || name.contains(['/', '\\'])
            }) {
                return Err(InvalidLspDeclaration::InvalidLinkedDir {
                    language,
                    position,
                    name: name.clone(),
                });
            }
            if let Some(pointer) = workspace
                .build_dir
                .as_ref()
                .filter(|p| p.len() < 2 || !p.starts_with('/'))
            {
                return Err(InvalidLspDeclaration::InvalidBuildDir {
                    language,
                    position,
                    pointer: pointer.clone(),
                });
            }
            if let Some(name) = workspace.restart_on.iter().find(|name| {
                name.is_empty() || *name == "." || *name == ".." || name.contains(['/', '\\'])
            }) {
                return Err(InvalidLspDeclaration::InvalidRestartOn {
                    language,
                    position,
                    name: name.clone(),
                });
            }
            if let Some(projects) = &workspace.projects {
                let problem = if projects.locate.first().is_none_or(String::is_empty) {
                    Some("no `locate` command")
                } else if !projects.option.starts_with('/') {
                    Some("an `option` that is not an RFC 6901 pointer to a member")
                } else {
                    None
                };
                if let Some(problem) = problem {
                    return Err(InvalidLspDeclaration::InvalidProjects {
                        language,
                        position,
                        problem,
                    });
                }
            }
        }
        Ok(Self {
            language,
            candidates,
            root_markers,
        })
    }

    /// Canonical lowercase language key.
    pub fn language(&self) -> &str {
        &self.language
    }

    /// Every candidate, in the declared try order; never empty.
    pub fn candidates(&self) -> &[LspCandidate] {
        &self.candidates
    }

    /// Workspace-root sentinels, `None` when unspecified.
    pub fn root_markers(&self) -> Option<&[String]> {
        self.root_markers.as_deref()
    }
}

/// The shipped defaults as data, so the declaration a user sees and edits is
/// the same bytes a reviewer reads — nothing about a server is compiled logic.
const SEED_LSP_SERVERS: &str = include_str!("../seed/lsp_servers.json");

/// The `shipped_seed_rows` set the shipped declarations are recorded under.
pub(crate) const LSP_SEED_SET: &str = "lsp_servers";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedLsp {
    language: String,
    candidates: Vec<LspCandidate>,
    #[serde(default)]
    root_markers: Option<Vec<String>>,
    /// What earlier releases wrote for this language, so a row still holding
    /// one is known unedited although no hash was recorded when it was written.
    #[serde(default)]
    previously_shipped: Vec<SeedBody>,
}

/// One earlier shipped body of a language's declaration.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedBody {
    candidates: Vec<LspCandidate>,
    #[serde(default)]
    root_markers: Option<Vec<String>>,
}

/// A shipped declaration plus the conffile hashes of its earlier bodies.
struct ShippedLsp {
    decl: LspDeclaration,
    previously_shipped: Vec<String>,
}

/// Parses and validates the shipped seed; a malformed seed is a build defect
/// surfaced as a typed error, never a partially applied seed.
fn seed_declarations() -> Result<Vec<ShippedLsp>, SettingsError> {
    let seeds: Vec<SeedLsp> = serde_json::from_str(SEED_LSP_SERVERS)?;
    let valid = |language: &str, candidates, root_markers| {
        LspDeclaration::new(language, candidates, root_markers)
            .map_err(|e| SettingsError::CorruptRow(format!("shipped lsp seed: {e}")))
    };
    seeds
        .into_iter()
        .map(|s| {
            let previously_shipped = s
                .previously_shipped
                .into_iter()
                .map(|b| {
                    canonical_hash(&declared_json(&valid(
                        &s.language,
                        b.candidates,
                        b.root_markers,
                    )?))
                })
                .collect::<Result<Vec<_>, SettingsError>>()?;
            Ok(ShippedLsp {
                decl: valid(&s.language, s.candidates, s.root_markers)?,
                previously_shipped,
            })
        })
        .collect()
}

/// The shipped server declarations, one per language, straight from the seed.
///
/// For a caller that must run a server exactly as a fresh install declares it
/// without opening a settings database: a hand-copied candidate drifts from
/// the seed, and a server run without its declared ready signal answers empty
/// while it is still loading.
///
/// # Errors
/// [`SettingsError`] when the shipped seed does not parse or validate.
pub fn shipped_lsp_declarations() -> Result<Vec<LspDeclaration>, SettingsError> {
    Ok(seed_declarations()?.into_iter().map(|s| s.decl).collect())
}

/// The declared body the conffile hash covers: every candidate with every
/// member, and the root markers — everything but the key and the timestamp.
fn declared_json(decl: &LspDeclaration) -> serde_json::Value {
    serde_json::json!({
        "candidates": decl.candidates,
        "root_markers": decl.root_markers,
    })
}

/// The conffile hash of the stored declaration for `language`, if a row
/// exists. A row no declaration admits hashes as no shipped body can, so it is
/// kept as an edit and the read path still refuses it by name; a driver
/// failure propagates.
fn current_declaration_hash(
    tx: &Transaction,
    language: &str,
) -> Result<Option<String>, SettingsError> {
    let mut rows = tx
        .query(
            &format!("SELECT {DECLARATION_SELECT} FROM lsp_servers WHERE language = ?1"),
            [Value::Text(language.to_owned())],
        )
        .seal()?;
    let Some(row) = rows.next() else {
        return Ok(None);
    };
    match row_to_declaration(&row) {
        Ok(stored) => Ok(Some(canonical_hash(&declared_json(&stored))?)),
        Err(SettingsError::CorruptRow(_) | SettingsError::Json(_)) => {
            Ok(Some("unreadable".to_owned()))
        }
        Err(e) => Err(e),
    }
}

/// Only the PRIMARY candidate's handshake members take columns; every fallback
/// carries its own inside the `fallbacks` JSON, so a fallback is declared on
/// exactly the same terms as the primary.
fn declaration_params(decl: &LspDeclaration, now: String) -> Result<Vec<Value>, SettingsError> {
    let (primary, rest) = decl
        .candidates
        .split_first()
        .expect("LspDeclaration::new refuses an empty candidate list");
    let root_markers = match &decl.root_markers {
        Some(m) => Value::Text(serde_json::to_string(m)?),
        None => Value::Null,
    };
    let json_or_null = |v: &Option<serde_json::Value>| -> Result<Value, SettingsError> {
        Ok(match v {
            Some(v) => Value::Text(serde_json::to_string(v)?),
            None => Value::Null,
        })
    };
    Ok(vec![
        Value::Text(decl.language.clone()),
        Value::Text(primary.command.clone()),
        Value::Text(serde_json::to_string(&primary.args)?),
        root_markers,
        primary
            .install_hint
            .clone()
            .map_or(Value::Null, Value::Text),
        Value::Text(serde_json::to_string(rest)?),
        json_or_null(&primary.initialization_options)?,
        Value::Integer(i64::from(primary.send_process_id)),
        json_or_null(&primary.experimental_capabilities)?,
        Value::Text(serde_json::to_string(&primary.ready_signals)?),
        Value::Text(serde_json::to_string(&primary.ready_failures)?),
        Value::Integer(i64::from(primary.private_home)),
        match &primary.workspace {
            Some(w) => Value::Text(serde_json::to_string(w)?),
            None => Value::Null,
        },
        match &primary.query_bounds {
            Some(b) => Value::Text(serde_json::to_string(b)?),
            None => Value::Null,
        },
        Value::Text(serde_json::to_string(&primary.missing_executable_patterns)?),
        Value::Text(now),
    ])
}

/// The columns a full declaration reads back, in [`row_to_declaration`] order.
const DECLARATION_SELECT: &str = "language, command, args, root_markers, install_hint, fallbacks, \
     initialization_options, send_process_id, experimental_capabilities, ready_signals, \
     ready_failures, private_home, workspace, query_bounds, missing_executable_patterns";

/// Upserts a whole declaration from [`declaration_params`].
const DECLARATION_UPSERT: &str = "INSERT INTO lsp_servers (language, command, args, root_markers, \
     install_hint, fallbacks, initialization_options, send_process_id, experimental_capabilities, \
     ready_signals, ready_failures, private_home, workspace, query_bounds, missing_executable_patterns, updated_at)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
     ON CONFLICT(language) DO UPDATE SET
        command = excluded.command, args = excluded.args,
        root_markers = excluded.root_markers,
        install_hint = excluded.install_hint, fallbacks = excluded.fallbacks,
        initialization_options = excluded.initialization_options,
        send_process_id = excluded.send_process_id,
        experimental_capabilities = excluded.experimental_capabilities,
        ready_signals = excluded.ready_signals,
        ready_failures = excluded.ready_failures,
        private_home = excluded.private_home,
        workspace = excluded.workspace,
        query_bounds = excluded.query_bounds,
        missing_executable_patterns = excluded.missing_executable_patterns,
        updated_at = excluded.updated_at";

/// What [`SettingsDb::lsp_declare_refusing_fallback_loss`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspDeclareOutcome {
    /// The declaration is stored.
    Written,
    /// Nothing was written: the stored row holds these fallback candidates
    /// and the declaration has none, so writing it would drop them.
    WouldDropFallbacks {
        /// The command of each stored fallback, in order.
        fallbacks: Vec<String>,
    },
}

impl SettingsDb {
    /// Registers (upsert on `language`) a full declaration: primary plus
    /// ordered fallbacks, each with its install hint.
    ///
    /// # Errors
    /// JSON-serialization, timestamp, or driver failures.
    pub async fn lsp_declare(&self, decl: &LspDeclaration) -> Result<(), SettingsError> {
        let params = declaration_params(decl, util::now_rfc3339()?)?;
        execute_with_lock_retry(
            || self.conn().execute(DECLARATION_UPSERT, params.clone()),
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// [`SettingsDb::lsp_declare`], refused when the stored row holds
    /// fallback candidates and `decl` declares none: such a write would drop
    /// them with no word. The check and the write are one statement.
    ///
    /// # Errors
    /// As [`SettingsDb::lsp_declare`], plus the read that names a refusal's
    /// fallbacks.
    pub async fn lsp_declare_refusing_fallback_loss(
        &self,
        decl: &LspDeclaration,
    ) -> Result<LspDeclareOutcome, SettingsError> {
        let params = declaration_params(decl, util::now_rfc3339()?)?;
        let sql = format!(
            "{DECLARATION_UPSERT}
     WHERE json_array_length(lsp_servers.fallbacks) = 0
        OR json_array_length(excluded.fallbacks) > 0
     RETURNING language"
        );
        let written = count_returned_with_lock_retry(
            || self.conn().query(&sql, params.clone()),
            |_| std::future::ready(()),
        )
        .await?;
        if written > 0 {
            return Ok(LspDeclareOutcome::Written);
        }
        let stored = self.lsp_declaration(decl.language()).await?;
        Ok(LspDeclareOutcome::WouldDropFallbacks {
            fallbacks: stored
                .candidates()
                .iter()
                .skip(1)
                .map(|c| c.command.clone())
                .collect(),
        })
    }

    /// Seeds the shipped server declarations under the dpkg conffile rule, in
    /// ONE transaction, taken only when a row or record is still to write.
    ///
    /// A language never seeded is inserted. A row still holding what a seed
    /// wrote — or what an older release shipped, listed as
    /// `previously_shipped` — was never edited, so a changed shipped
    /// declaration replaces it; without that, an install that predates a
    /// shipped fix keeps the broken default forever. A row the user edited is
    /// KEPT and named in [`ShippedSeedReport::edited_kept`]. A seeded language
    /// the user removed stays removed.
    ///
    /// # Errors
    /// A malformed shipped seed ([`SettingsError::CorruptRow`] /
    /// [`SettingsError::Json`]), timestamp, or driver failures.
    pub async fn seed_default_lsp_servers(&self) -> Result<ShippedSeedReport, SettingsError> {
        self.seed_lsp_servers_from(seed_declarations()?).await
    }

    async fn seed_lsp_servers_from(
        &self,
        seed: Vec<ShippedLsp>,
    ) -> Result<ShippedSeedReport, SettingsError> {
        let now = util::now_rfc3339()?;
        seed_read_first(self.conn(), move |s| {
            let mut report = ShippedSeedReport::default();
            for ShippedLsp {
                decl,
                previously_shipped,
            } in &seed
            {
                let shipped = canonical_hash(&declared_json(decl))?;
                let current = current_declaration_hash(s.tx(), decl.language())?;
                let verdict = conffile_verdict(
                    s,
                    LSP_SEED_SET,
                    decl.language(),
                    &shipped,
                    previously_shipped,
                    current.as_deref(),
                    &now,
                )?;
                if matches!(verdict, Conffile::Insert | Conffile::Replace) {
                    s.write()?
                        .run(DECLARATION_UPSERT, declaration_params(decl, now.clone())?)
                        .seal()?;
                }
                report.note(decl.language.clone(), verdict);
            }
            Ok(report)
        })
        .await
    }

    /// Every shipped language whose stored row is not this release's declaration. A language
    /// the user removed is not listed: removing it was their choice.
    pub(crate) async fn lsp_shipped_differences(
        &self,
    ) -> Result<Vec<ShippedDifference>, SettingsError> {
        let mut out = Vec::new();
        for ShippedLsp { decl, .. } in seed_declarations()? {
            let shipped = declared_json(&decl);
            let yours = match self.lsp_declaration(decl.language()).await {
                Ok(stored) => declared_json(&stored),
                Err(SettingsError::LspNotRegistered { .. }) => continue,
                Err(e @ (SettingsError::CorruptRow(_) | SettingsError::Json(_))) => unreadable(&e),
                Err(e) => return Err(e),
            };
            if canonical_hash(&yours)? != canonical_hash(&shipped)? {
                out.push(ShippedDifference::new(
                    LSP_SEED_SET,
                    decl.language(),
                    yours,
                    shipped,
                ));
            }
        }
        Ok(out)
    }

    /// Writes this release's declaration for `language` over the stored row, bringing back one
    /// the user removed, and records it as shipped so the next release moves it again.
    ///
    /// # Errors
    /// [`SettingsError::NotShipped`] when no shipped declaration names `language`; seed,
    /// timestamp or driver failures.
    pub async fn lsp_reset_to_shipped(&self, language: &str) -> Result<(), SettingsError> {
        let key = language.to_ascii_lowercase();
        let decl = seed_declarations()?
            .into_iter()
            .map(|s| s.decl)
            .find(|d| d.language() == key)
            .ok_or_else(|| SettingsError::NotShipped {
                id: shipped_row_id(LSP_SEED_SET, &key),
            })?;
        let hash = canonical_hash(&declared_json(&decl))?;
        let now = util::now_rfc3339()?;
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_migration_tx(conn)?;
                tx.run(DECLARATION_UPSERT, declaration_params(&decl, now.clone())?)
                    .seal()?;
                record_shipped(&tx, LSP_SEED_SET, &key, &hash, &now)?;
                commit_migration_tx(tx)
            })
            .await
    }

    /// Fetches the full declaration for `language`.
    ///
    /// # Errors
    /// [`SettingsError::LspNotRegistered`] if unregistered;
    /// [`SettingsError::CorruptRow`] for a stored row no declaration admits;
    /// reconstruction or driver failures otherwise.
    pub async fn lsp_declaration(&self, language: &str) -> Result<LspDeclaration, SettingsError> {
        let key = language.to_ascii_lowercase();
        let mut rows = self
            .conn()
            .query(
                &format!("SELECT {DECLARATION_SELECT} FROM lsp_servers WHERE language = ?1"),
                [Value::Text(key.clone())],
            )
            .await
            .seal()?;
        match rows.next() {
            Some(row) => row_to_declaration(&row),
            None => Err(SettingsError::LspNotRegistered { language: key }),
        }
    }

    /// Lists full declarations ordered by `language`, drained, or truncated
    /// and reported.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn lsp_declarations(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<LspDeclaration>, SettingsError> {
        util::list_drained(
            self.conn(),
            &format!("SELECT {DECLARATION_SELECT} FROM lsp_servers ORDER BY language"),
            limit,
            row_to_declaration,
        )
        .await
    }

    /// Registers (upsert on `language`) the launch config for a language,
    /// stamping `updated_at = now()`.
    ///
    /// REPLACES the whole declaration with this single server and its own
    /// `install_hint`: stored fallbacks are cleared, because they described a
    /// different server and would point a user at the wrong install. The
    /// handshake members and status notifications reset with them — each is
    /// shaped by the server it was written for, so carrying it onto a different
    /// executable would hand that server a declaration nobody made for it. Use
    /// [`SettingsDb::lsp_declare`] to keep candidates, hints and handshake
    /// declarations.
    ///
    /// ARRAY-SHAPE INVARIANT: the `Vec<String>` typed boundary IS the
    /// parse-boundary validation — `serde_json::to_string(&Vec<String>)`
    /// STRUCTURALLY emits a JSON array, so this write path can never store a
    /// non-array `args`/`root_markers`. The DB `CHECK(json_valid)` is only a
    /// weaker JSON-validity floor for raw inserts (it ADMITS `'5'`/`'{}'`); a
    /// raw-inserted non-array blob is caught at READ (`row_to_lsp`'s
    /// `Vec<String>` reconstruction → typed [`SettingsError::Json`]). See the
    /// `DDL_V4` doc for the full column-shape layering.
    ///
    /// # Errors
    /// JSON-serialization of `args`/`root_markers`, timestamp, or driver
    /// failures (incl. a `CHECK(json_valid)` violation on a non-JSON blob).
    pub async fn lsp_set(&self, server: &LspServer) -> Result<(), SettingsError> {
        // Canonicalize the PK to lowercase so a `"Python"`/`"Toml"` registration
        // matches the L2 gate's lowercase `Lang::name()` query (NIT L2fix).
        let language = server.language.to_ascii_lowercase();
        let args_json = serde_json::to_string(&server.args)?;
        // `None` root_markers persist as SQL NULL (distinct from `[]`); the L2
        // gate reads NULL as "use the default anchor", not "no markers".
        let root_markers_json = match &server.root_markers {
            Some(m) => Value::Text(serde_json::to_string(m)?),
            None => Value::Null,
        };
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(language),
            Value::Text(server.command.clone()),
            Value::Text(args_json),
            root_markers_json,
            Value::Text(now),
            server.install_hint.clone().map_or(Value::Null, Value::Text),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO lsp_servers (language, command, args, root_markers, updated_at, install_hint)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(language) DO UPDATE SET
                    command = excluded.command, args = excluded.args,
                    root_markers = excluded.root_markers,
                    install_hint = excluded.install_hint, fallbacks = '[]',
                    initialization_options = NULL, send_process_id = 1,
                    experimental_capabilities = NULL, ready_signals = '[]',
                    ready_failures = '[]', missing_executable_patterns = '[]', private_home = 0, workspace = NULL,
                    query_bounds = NULL, updated_at = excluded.updated_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Removes the registration for `language`; returns `true` iff a row
    /// existed.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn lsp_remove(&self, language: &str) -> Result<bool, SettingsError> {
        // Canonical lowercase lookup — mirrors `lsp_set`'s PK canonicalization.
        let params = vec![Value::Text(language.to_ascii_lowercase())];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM lsp_servers WHERE language = ?1 RETURNING language",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Lists registrations ordered by `language`, drained, or truncated and
    /// reported.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn lsp_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<LspServer>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT language, command, args, root_markers, install_hint FROM lsp_servers \
             ORDER BY language",
            limit,
            row_to_lsp,
        )
        .await
    }

    /// Fetches the registration for `language`, or fails loud with
    /// [`SettingsError::LspNotRegistered`] — NEVER a silent default (the L2
    /// gate branches on the typed miss).
    ///
    /// # Errors
    /// [`SettingsError::LspNotRegistered`] if unregistered; reconstruction or
    /// driver failures otherwise.
    pub async fn lsp_get(&self, language: &str) -> Result<LspServer, SettingsError> {
        // Canonical lowercase lookup — mirrors `lsp_set`'s PK canonicalization so a
        // gate query (`Lang::name()`, lowercase) matches a `"Python"`-cased set.
        let key = language.to_ascii_lowercase();
        let mut rows = self
            .conn()
            .query(
                "SELECT language, command, args, root_markers, install_hint FROM lsp_servers \
                 WHERE language = ?1",
                [Value::Text(key.clone())],
            )
            .await
            .seal()?;
        match rows.next() {
            Some(row) => row_to_lsp(&row),
            None => Err(SettingsError::LspNotRegistered { language: key }),
        }
    }
}

/// Reconstructs an [`LspServer`] from a
/// `(language, command, args, root_markers, install_hint)` row. A NULL
/// `root_markers` column yields `None`; a present JSON array yields `Some(vec)`.
fn row_to_lsp(row: &Row) -> Result<LspServer, SettingsError> {
    let language: String = row.get(0).seal()?;
    let command: String = row.get(1).seal()?;
    let args_json: String = row.get(2).seal()?;
    let root_markers_json: Option<String> = row.get(3).seal()?;
    Ok(LspServer {
        language,
        command,
        args: serde_json::from_str(&args_json)?,
        root_markers: root_markers_json
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
        install_hint: row.get(4).seal()?,
    })
}

/// Reconstructs an [`LspDeclaration`] from a [`DECLARATION_SELECT`] row. A row
/// no declaration admits — e.g. an empty command written by a raw insert — is
/// [`SettingsError::CorruptRow`], never a launchable value.
fn row_to_declaration(row: &Row) -> Result<LspDeclaration, SettingsError> {
    let server = row_to_lsp(row)?;
    let install_hint = server.install_hint;
    let fallbacks_json: String = row.get(5).seal()?;
    let fallbacks: Vec<LspCandidate> = serde_json::from_str(&fallbacks_json)?;
    let initialization_options: Option<String> = row.get(6).seal()?;
    let send_process_id: i64 = row.get(7).seal()?;
    let experimental_capabilities: Option<String> = row.get(8).seal()?;
    let ready_signals: String = row.get(9).seal()?;
    let ready_failures: String = row.get(10).seal()?;
    let private_home: i64 = row.get(11).seal()?;
    let workspace: Option<String> = row.get(12).seal()?;
    let query_bounds: Option<String> = row.get(13).seal()?;
    let mut candidates = Vec::with_capacity(1 + fallbacks.len());
    candidates.push(LspCandidate {
        command: server.command,
        args: server.args,
        install_hint,
        initialization_options: initialization_options
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
        send_process_id: send_process_id != 0,
        experimental_capabilities: experimental_capabilities
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
        ready_signals: serde_json::from_str(&ready_signals)?,
        ready_failures: serde_json::from_str(&ready_failures)?,
        private_home: private_home != 0,
        workspace: workspace.map(|s| serde_json::from_str(&s)).transpose()?,
        query_bounds: query_bounds.map(|s| serde_json::from_str(&s)).transpose()?,
        missing_executable_patterns: serde_json::from_str(&row.get::<String>(14).seal()?)?,
    });
    candidates.extend(fallbacks);
    LspDeclaration::new(&server.language, candidates, server.root_markers)
        .map_err(|e| SettingsError::CorruptRow(format!("lsp_servers row: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE_LANGUAGES: [&str; 6] = ["go", "javascript", "python", "rust", "tsx", "typescript"];

    #[tokio::test]
    async fn missing_executable_patterns_round_trip_per_candidate() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let primary = serde_json::json!({
            "command": "primary-server",
            "missing_executable_patterns": [{"prefix": "exec: \"", "suffix": "\": missing"}]
        });
        let fallback = serde_json::json!({
            "command": "fallback-server",
            "missing_executable_patterns": [{"prefix": "tool `", "suffix": "` unavailable"}]
        });
        let candidates = [primary, fallback]
            .into_iter()
            .map(|value| serde_json::from_value::<LspCandidate>(value).expect("declared patterns"))
            .collect();
        let declaration = LspDeclaration::new("rust", candidates, None).expect("declaration");
        db.lsp_declare(&declaration).await.expect("store");
        let stored = db.lsp_declaration("rust").await.expect("read");
        assert_eq!(stored, declaration);
        let encoded = serde_json::to_value(stored.candidates()).expect("encode");
        assert_eq!(
            encoded[0]["missing_executable_patterns"],
            serde_json::json!([
                {"prefix": "exec: \"", "suffix": "\": missing"}
            ])
        );
        assert_eq!(
            encoded[1]["missing_executable_patterns"],
            serde_json::json!([
                {"prefix": "tool `", "suffix": "` unavailable"}
            ])
        );
    }

    #[tokio::test]
    async fn legacy_server_replacement_clears_missing_tool_grammar() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let declaration = LspDeclaration::new(
            "custom",
            vec![LspCandidate {
                missing_executable_patterns: vec![LspMissingExecutablePattern {
                    prefix: "tool [".into(),
                    suffix: "] missing".into(),
                }],
                ..LspCandidate::new("old-server", vec![])
            }],
            None,
        )
        .expect("declaration");
        db.lsp_declare(&declaration).await.expect("declare");
        db.lsp_set(&LspServer {
            language: "custom".into(),
            command: "replacement".into(),
            args: vec![],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("replace");
        let stored = db.lsp_declaration("custom").await.expect("read");
        assert_eq!(stored.candidates()[0].command, "replacement");
        assert!(
            stored.candidates()[0]
                .missing_executable_patterns
                .is_empty()
        );
    }

    #[test]
    fn missing_tool_delimiters_refuse_invalid_candidates() {
        for (prefix, suffix) in [
            ("", "after"),
            ("before", ""),
            ("bad\n", "after"),
            ("before", "bad\0"),
        ] {
            let candidate = LspCandidate {
                missing_executable_patterns: vec![LspMissingExecutablePattern {
                    prefix: prefix.into(),
                    suffix: suffix.into(),
                }],
                ..LspCandidate::new("server", vec![])
            };
            assert!(matches!(
                LspDeclaration::new("custom", vec![candidate], None),
                Err(InvalidLspDeclaration::InvalidMissingExecutablePattern { position: 0, .. })
            ));
        }
    }

    #[test]
    fn missing_tool_patterns_distinguish_absent_empty_and_malformed() {
        for value in [
            serde_json::json!({"command": "server"}),
            serde_json::json!({"command": "server", "missing_executable_patterns": []}),
        ] {
            let candidate: LspCandidate = serde_json::from_value(value).expect("empty grammar");
            assert!(candidate.missing_executable_patterns.is_empty());
        }
        for patterns in [
            serde_json::json!(null),
            serde_json::json!([{"prefix": "before"}]),
            serde_json::json!([{"prefix": "before", "suffix": "after", "typo": true}]),
        ] {
            assert!(
                serde_json::from_value::<LspCandidate>(serde_json::json!({
                    "command": "server", "missing_executable_patterns": patterns,
                }))
                .is_err()
            );
        }
        let shipped = shipped_lsp_declarations().expect("seed");
        let go = shipped.iter().find(|d| d.language() == "go").expect("go");
        assert_eq!(
            go.candidates()[0].missing_executable_patterns,
            [LspMissingExecutablePattern {
                prefix: "exec: \"".into(),
                suffix: "\": executable file not found in $PATH".into(),
            }]
        );
        assert!(
            shipped
                .iter()
                .filter(|d| d.language() != "go")
                .flat_map(LspDeclaration::candidates)
                .all(|c| c.missing_executable_patterns.is_empty())
        );
    }

    /// A freshly seeded settings.db declares every code language with a
    /// non-empty command and install hint on every candidate.
    #[tokio::test]
    async fn each_code_language_declares_command_and_install_hint() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(
            db.seed_default_lsp_servers().await.expect("seed").inserted,
            CODE_LANGUAGES
        );
        let listing = db.lsp_declarations(None).await.expect("list");
        let langs: Vec<&str> = listing.items.iter().map(LspDeclaration::language).collect();
        assert_eq!(langs, CODE_LANGUAGES);
        for decl in &listing.items {
            assert!(!decl.candidates().is_empty(), "{}", decl.language());
            for c in decl.candidates() {
                assert!(!c.command.is_empty(), "{} empty command", decl.language());
                assert!(
                    c.install_hint.as_deref().is_some_and(|h| !h.is_empty()),
                    "{} `{}` has no install hint",
                    decl.language(),
                    c.command
                );
            }
        }
        let python = db.lsp_declaration("python").await.expect("python");
        let python: Vec<&str> = python
            .candidates()
            .iter()
            .map(|c| c.command.as_str())
            .collect();
        assert_eq!(python, ["basedpyright-langserver", "pyright-langserver"]);
    }

    /// JavaScript, TSX and TypeScript declare TypeScript 7's own server as their
    /// ONLY candidate: detection takes the first candidate that spawns, so any
    /// second candidate would be unreachable behind a `tsc` that spawns.
    ///
    /// Each turns off automatic type acquisition: left on, the server runs
    /// `npm install` during an ingest, reaching the network and a cache nobody
    /// declared. Each runs with a home of its own: with acquisition off the
    /// server still resolves imports from the global typings cache under the
    /// user's home, so the graph would depend on what this machine holds. Each
    /// reads the checkout's installed `node_modules`, which a committed tree
    /// lacks, so a package import resolves as the project installed it.
    #[tokio::test]
    async fn typescript_family_declares_tsc_lsp_only() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        for language in ["javascript", "tsx", "typescript"] {
            let decl = db.lsp_declaration(language).await.expect("declared");
            assert_eq!(
                decl.candidates(),
                [LspCandidate {
                    install_hint: Some("npm install -g typescript@7".into()),
                    initialization_options: Some(serde_json::json!({
                        "userPreferences": {"disableAutomaticTypeAcquisition": true}
                    })),
                    private_home: true,
                    workspace: Some(LspWorkspace {
                        linked_dirs: vec!["node_modules".into()],
                        restart_on: [
                            "package.json",
                            "tsconfig*.json",
                            "jsconfig*.json",
                            "pnpm-lock.yaml",
                            "pnpm-workspace.yaml",
                            "package-lock.json",
                            "yarn.lock",
                        ]
                        .map(str::to_owned)
                        .to_vec(),
                        ..LspWorkspace::default()
                    }),
                    ..LspCandidate::new("tsc", vec!["--lsp".into(), "--stdio".into()])
                }],
                "{language}"
            );
        }
        for language in ["go", "python", "rust"] {
            let decl = db.lsp_declaration(language).await.expect("declared");
            assert!(
                decl.candidates().iter().all(|c| !c.private_home),
                "{language}: its toolchain lives under the user's home"
            );
        }
    }

    /// Only rust-analyzer declares limits of its own, read back from the
    /// seeded row: its first answer inside a large proc macro, and its first
    /// load of a large workspace, outlast the session-wide limits. Every other
    /// shipped server keeps those.
    #[tokio::test]
    async fn only_rust_declares_its_own_query_limits() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        for decl in db.lsp_declarations(None).await.expect("list").items {
            let own: Vec<Option<(u64, u64, Option<u64>)>> = decl
                .candidates()
                .iter()
                .map(|c| {
                    c.query_bounds
                        .as_ref()
                        .map(|b| (b.call_timeout_ms, b.query_deadline_ms, b.ready_deadline_ms))
                })
                .collect();
            if decl.language() == "rust" {
                assert_eq!(own, [Some((600_000, 600_000, Some(600_000)))]);
            } else {
                assert!(
                    own.iter().all(Option::is_none),
                    "{}: {own:?}",
                    decl.language()
                );
            }
        }
    }

    /// A server's own query limits round-trip through the stored row, and a
    /// zero limit is refused by name before anything is written.
    #[tokio::test]
    async fn a_servers_query_limits_round_trip_and_a_zero_one_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let bounds = LspQueryBounds {
            call_timeout_ms: 1_000,
            query_deadline_ms: 2_000,
            ready_deadline_ms: Some(3_000),
            why: Some("slow macro".into()),
        };
        let candidate = LspCandidate {
            query_bounds: Some(bounds.clone()),
            ..LspCandidate::new("srv", vec![])
        };
        let decl = LspDeclaration::new("x", vec![candidate.clone()], None).expect("valid");
        db.lsp_declare(&decl).await.expect("declare");
        let back = db.lsp_declaration("x").await.expect("read");
        assert_eq!(back.candidates()[0].query_bounds, Some(bounds.clone()));

        for (field, zeroed) in [
            (
                "call_timeout_ms",
                LspQueryBounds {
                    call_timeout_ms: 0,
                    ..bounds.clone()
                },
            ),
            (
                "query_deadline_ms",
                LspQueryBounds {
                    query_deadline_ms: 0,
                    ..bounds.clone()
                },
            ),
            (
                "ready_deadline_ms",
                LspQueryBounds {
                    ready_deadline_ms: Some(0),
                    ..bounds.clone()
                },
            ),
        ] {
            let refused = LspDeclaration::new(
                "x",
                vec![LspCandidate {
                    query_bounds: Some(zeroed),
                    ..candidate.clone()
                }],
                None,
            );
            assert_eq!(
                refused,
                Err(InvalidLspDeclaration::ZeroQueryBound {
                    language: "x".into(),
                    position: 0,
                    field,
                })
            );
        }
    }

    /// Rust declares how its projects are named, so a Cargo workspace nested
    /// below the ingest root is loaded too: `cargo locate-project` names each
    /// directory's own workspace, written to rust-analyzer's `linkedProjects`.
    /// No other shipped language declares any.
    #[tokio::test]
    async fn rust_declares_its_projects_and_no_other_language_does() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        for decl in db.lsp_declarations(None).await.expect("list").items {
            let projects: Vec<&LspProjects> = decl
                .candidates()
                .iter()
                .filter_map(|c| c.workspace.as_ref()?.projects.as_ref())
                .collect();
            if decl.language() == "rust" {
                assert_eq!(
                    projects,
                    [&LspProjects {
                        locate: [
                            "cargo",
                            "locate-project",
                            "--workspace",
                            "--message-format",
                            "plain"
                        ]
                        .map(str::to_owned)
                        .to_vec(),
                        option: "/linkedProjects".into(),
                    }]
                );
            } else {
                assert!(projects.is_empty(), "{}: {projects:?}", decl.language());
            }
        }
    }

    /// A declared private home survives the store, on the primary candidate's
    /// column and inside a fallback's JSON; a plain registration clears it with
    /// every other member shaped for the server it replaces.
    #[tokio::test]
    async fn private_home_round_trips_and_a_plain_registration_clears_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let candidate = |command: &str| LspCandidate {
            private_home: true,
            ..LspCandidate::new(command, vec![])
        };
        let decl = LspDeclaration::new(
            "typescript",
            vec![candidate("tsc"), candidate("tsgo")],
            None,
        )
        .expect("valid");
        db.lsp_declare(&decl).await.expect("declare");
        let read = db.lsp_declaration("typescript").await.expect("read");
        assert_eq!(
            read.candidates()
                .iter()
                .map(|c| c.private_home)
                .collect::<Vec<_>>(),
            [true, true]
        );
        db.lsp_set(&LspServer {
            language: "typescript".into(),
            command: "tsc".into(),
            args: vec![],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("plain registration");
        let read = db.lsp_declaration("typescript").await.expect("read");
        assert!(!read.candidates()[0].private_home);
    }

    /// A language declares root markers exactly when its server cannot resolve
    /// a project without one of them, and every declared marker is a file that
    /// server itself loads a project from — never a mere presence signal.
    ///
    /// Measured per language, not assumed. `gopls` outside a module answers
    /// `could not import … in GOROOT`: it answers, so the ingest looks complete
    /// and the graph is thin — which is what the markers refuse. `pyright` and
    /// `tsc --lsp` resolve a cross-file import from the workspace root with no
    /// config file at all, so declaring a marker for them would refuse layouts
    /// their server serves. `package.json` is NOT a marker: a server that finds
    /// one still has no project.
    #[tokio::test]
    async fn a_language_declares_root_markers_iff_its_server_needs_them() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        for language in CODE_LANGUAGES {
            let decl = db.lsp_declaration(language).await.expect("declared");
            let expected: Option<Vec<String>> = match language {
                "rust" => Some(vec!["Cargo.toml".into(), "rust-project.json".into()]),
                "go" => Some(vec!["go.mod".into(), "go.work".into()]),
                _ => None,
            };
            assert_eq!(decl.root_markers(), expected.as_deref(), "{language}");
        }
    }

    /// Re-seeding inserts nothing and leaves a user-edited row byte-identical.
    #[tokio::test]
    async fn edited_row_survives_reseed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        let edited = LspDeclaration::new(
            "rust",
            vec![LspCandidate {
                install_hint: Some("build ra-fork".into()),
                ..LspCandidate::new("/opt/ra-fork", vec!["--log".into()])
            }],
            Some(vec!["Cargo.toml".into()]),
        )
        .expect("valid");
        db.lsp_declare(&edited).await.expect("edit");
        let report = db.seed_default_lsp_servers().await.expect("re-seed");
        assert_eq!(report.written(), 0);
        assert_eq!(report.edited_kept, ["rust"]);
        assert_eq!(db.lsp_declaration("rust").await.expect("get"), edited);
    }

    /// The shipped rust-analyzer row asks for its status notifications and
    /// waits on them: without the wait a probe passes mid-load and the server
    /// answers empty.
    #[tokio::test]
    async fn rust_analyzer_waits_for_its_own_quiescent_status() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        let rust = db.lsp_declaration("rust").await.expect("rust");
        let [primary] = rust.candidates() else {
            panic!("one rust candidate: {rust:?}");
        };
        assert_eq!(
            primary.experimental_capabilities,
            Some(serde_json::json!({"serverStatusNotification": true}))
        );
        assert_eq!(
            primary.ready_signals,
            [LspReadySignal {
                method: "experimental/serverStatus".into(),
                when: serde_json::json!({"quiescent": true}),
                mode: LspReadyMode::Latest,
            }]
        );
        assert_eq!(
            primary.ready_failures,
            [LspReadyFailure {
                method: "experimental/serverStatus".into(),
                when: serde_json::json!({"health": "error", "quiescent": true}),
                message_pointer: Some("/message".into()),
            }]
        );
    }

    /// The shipped rust-analyzer row turns off its startup `cargo check` and
    /// its whole-workspace cache priming: ingest reads no server diagnostics,
    /// asks only about the units it holds, and both compete with the queries
    /// for the whole machine. It turns every cargo feature on: one server per
    /// workspace sees a shared crate only with the features its own workspace
    /// enables, so code another workspace switches on would carry no edge.
    #[tokio::test]
    async fn rust_analyzer_runs_no_check_primes_no_cache_and_sees_every_feature() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        let rust = db.lsp_declaration("rust").await.expect("rust");
        let [primary] = rust.candidates() else {
            panic!("one rust candidate: {rust:?}");
        };
        assert_eq!(
            primary.initialization_options,
            Some(serde_json::json!({
                "checkOnSave": false,
                "cachePriming": {"enable": false},
                "cargo": {"features": "all"}
            }))
        );
    }

    /// The shipped rust-analyzer row keeps its build-script and proc-macro
    /// build between ingests, at `cargo.targetDir`, and restarts rather than
    /// being told of a change to a file that reshapes the cargo workspace. No
    /// other shipped language declares either.
    #[tokio::test]
    async fn rust_analyzer_keeps_its_build_and_restarts_on_workspace_files() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        for decl in db.lsp_declarations(None).await.expect("list").items {
            for c in decl.candidates() {
                let workspace = c.workspace.clone().unwrap_or_default();
                if decl.language() == "rust" {
                    assert_eq!(workspace.build_dir.as_deref(), Some("/cargo/targetDir"));
                    for name in [
                        "Cargo.toml",
                        "Cargo.lock",
                        "build.rs",
                        "rust-toolchain.toml",
                    ] {
                        assert!(
                            workspace.restart_on.iter().any(|n| n == name),
                            "{name} unnamed: {:?}",
                            workspace.restart_on
                        );
                    }
                } else {
                    assert_eq!(workspace.build_dir, None, "{}", decl.language());
                }
            }
        }
    }

    /// Every shipped server names the files that reshape its project, so it
    /// can be kept warm across a commit that changes none of them;
    /// one naming none would restart on every commit.
    #[tokio::test]
    async fn every_shipped_server_names_what_restarts_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        for decl in db.lsp_declarations(None).await.expect("list").items {
            for c in decl.candidates() {
                let restart_on = c.workspace.clone().unwrap_or_default().restart_on;
                assert!(
                    !restart_on.is_empty(),
                    "{} `{}` restarts on every commit",
                    decl.language(),
                    c.command
                );
            }
        }
    }

    /// A build directory pointer that cannot name a member is refused, as a
    /// project pointer is.
    #[test]
    fn a_build_dir_that_is_no_pointer_is_refused() {
        let candidate = LspCandidate {
            workspace: Some(LspWorkspace {
                build_dir: Some("cargo/targetDir".into()),
                ..LspWorkspace::default()
            }),
            ..LspCandidate::new("rust-analyzer", vec![])
        };
        let err = LspDeclaration::new("rust", vec![candidate], None).expect_err("not a pointer");
        assert!(
            matches!(err, InvalidLspDeclaration::InvalidBuildDir { .. }),
            "{err:?}"
        );
    }

    /// The shipped gopls row waits for gopls's own end-of-load message. gopls
    /// sends it as `window/showMessage` to a client that does not claim
    /// work-done progress, which is the client it gets, so no capability is
    /// declared beside it. The message is an event, said once, and gopls's
    /// next `showMessage` is about something else, so the signal is `once`.
    #[tokio::test]
    async fn gopls_waits_for_its_own_finished_loading_message() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        let go = db.lsp_declaration("go").await.expect("go");
        let [primary] = go.candidates() else {
            panic!("one go candidate: {go:?}");
        };
        assert_eq!(primary.experimental_capabilities, None);
        assert_eq!(
            primary.ready_signals,
            [LspReadySignal {
                method: "window/showMessage".into(),
                when: serde_json::json!({"message": "Finished loading packages."}),
                mode: LspReadyMode::Once,
            }]
        );
        assert_eq!(
            primary.ready_failures,
            [LspReadyFailure {
                method: "window/showMessage".into(),
                when: serde_json::json!({"type": 1}),
                message_pointer: Some("/message".into()),
            }]
        );
    }

    /// A signal silent about its mode is `latest`, as every declaration
    /// written before the member existed; `latest` and `once` are read; any
    /// other value refuses, naming both.
    #[test]
    fn a_ready_signal_mode_is_latest_unless_declared_and_refuses_an_unknown_value() {
        let parse = |raw: &str| serde_json::from_str::<LspReadySignal>(raw);
        let signal = |mode: &str| format!(r#"{{"method":"x/status","when":{{}}{mode}}}"#);
        assert_eq!(
            parse(&signal("")).expect("silent").mode,
            LspReadyMode::Latest
        );
        assert_eq!(
            parse(&signal(r#","mode":"latest""#)).expect("latest").mode,
            LspReadyMode::Latest
        );
        assert_eq!(
            parse(&signal(r#","mode":"once""#)).expect("once").mode,
            LspReadyMode::Once
        );
        let err = parse(&signal(r#","mode":"always""#)).expect_err("unknown mode");
        let told = err.to_string();
        for needle in ["always", "latest", "once"] {
            assert!(told.contains(needle), "missing {needle:?} in {told}");
        }
    }

    /// `latest` is left unwritten and `once` is written, so a declaration made
    /// before the member existed hashes as it did and a `once` one does not.
    #[test]
    fn only_a_once_mode_is_written() {
        let signal = |mode| LspReadySignal {
            method: "x/status".into(),
            when: serde_json::json!({}),
            mode,
        };
        assert_eq!(
            serde_json::to_value(signal(LspReadyMode::Latest)).expect("json"),
            serde_json::json!({"method": "x/status", "when": {}})
        );
        assert_eq!(
            serde_json::to_value(signal(LspReadyMode::Once)).expect("json"),
            serde_json::json!({"method": "x/status", "when": {}, "mode": "once"})
        );
    }

    /// The TypeScript and Python servers send no notification when their load
    /// ends, so their shipped rows declare none: a signal nobody sends would
    /// hold every ingest of that language until its ready deadline.
    #[tokio::test]
    async fn servers_that_announce_no_end_of_load_declare_no_signal() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        for language in ["javascript", "python", "tsx", "typescript"] {
            let decl = db.lsp_declaration(language).await.expect("declared");
            for c in decl.candidates() {
                assert!(
                    c.experimental_capabilities.is_none()
                        && c.ready_signals.is_empty()
                        && c.ready_failures.is_empty(),
                    "{language} `{}` declares status notifications nobody measured",
                    c.command
                );
            }
        }
    }

    /// A go row an earlier release wrote — with or without root markers — is
    /// unedited, so a re-seed gives it the ready signal; an edited one stays
    /// the user's.
    #[tokio::test]
    async fn an_unedited_earlier_go_row_takes_the_ready_signal() {
        let earlier = |markers: Option<Vec<String>>| {
            LspDeclaration::new(
                "go",
                vec![LspCandidate {
                    install_hint: Some("go install golang.org/x/tools/gopls@latest".into()),
                    ..LspCandidate::new("gopls", vec![])
                }],
                markers,
            )
            .expect("valid")
        };
        let fresh = SettingsDb::open_in_memory().await.expect("open");
        fresh.seed_default_lsp_servers().await.expect("seed");
        let shipped = fresh.lsp_declaration("go").await.expect("go");
        for markers in [Some(vec!["go.mod".into(), "go.work".into()]), None] {
            let db = SettingsDb::open_in_memory().await.expect("open");
            db.lsp_declare(&earlier(markers.clone()))
                .await
                .expect("earlier row");
            let report = db.seed_default_lsp_servers().await.expect("seed");
            assert_eq!(report.updated, ["go"], "{markers:?}");
            assert_eq!(db.lsp_declaration("go").await.expect("go"), shipped);

            let db = SettingsDb::open_in_memory().await.expect("open");
            let mut edited = earlier(markers.clone());
            edited.candidates[0].args = vec!["-remote=auto".into()];
            db.lsp_declare(&edited).await.expect("edited row");
            let report = db.seed_default_lsp_servers().await.expect("seed");
            assert_eq!(report.edited_kept, ["go"], "{markers:?}");
            assert_eq!(db.lsp_declaration("go").await.expect("go"), edited);
        }
    }

    /// Seed upgrades must recognize the exact prior declaration, not a clone of new defaults.
    #[tokio::test]
    async fn prior_go_once_body_takes_missing_tool_failure_declarations() {
        let value = serde_json::json!({
            "command": "gopls", "args": [], "install_hint": "go install golang.org/x/tools/gopls@latest",
            "ready_signals": [{"method": "window/showMessage", "when": {"message": "Finished loading packages."}, "mode": "once"}],
            "workspace": {"restart_on": ["go.mod", "go.sum", "go.work", "go.work.sum"]}
        });
        let candidate: LspCandidate = serde_json::from_value(value).expect("old body");
        let prior = LspDeclaration::new(
            "go",
            vec![candidate],
            Some(vec!["go.mod".into(), "go.work".into()]),
        )
        .expect("prior");
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lsp_declare(&prior).await.expect("old row");
        let report = db.seed_default_lsp_servers().await.expect("upgrade");
        assert_eq!(report.updated, ["go"]);
        let current = db.lsp_declaration("go").await.expect("read");
        let shipped = shipped_lsp_declarations()
            .expect("seed")
            .into_iter()
            .find(|declaration| declaration.language() == "go")
            .expect("Go declaration");
        assert_eq!(current, shipped);
    }

    /// A go row holding the signal a release wrote before the mode existed —
    /// read as `latest` — is unedited, so a re-seed moves it to `once`;
    /// whether or not that release recorded what it wrote.
    #[tokio::test]
    async fn an_unedited_go_row_with_a_latest_signal_moves_to_once() {
        let fresh = SettingsDb::open_in_memory().await.expect("open");
        fresh.seed_default_lsp_servers().await.expect("seed");
        let shipped = fresh.lsp_declaration("go").await.expect("go");
        let mut earlier = shipped.clone();
        earlier.candidates[0].ready_signals[0].mode = LspReadyMode::Latest;
        earlier.candidates[0].missing_executable_patterns.clear();
        earlier.candidates[0].ready_failures.clear();
        assert_ne!(earlier, shipped, "the shipped go signal is not `once`");

        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lsp_declare(&earlier).await.expect("earlier row");
        let report = db.seed_default_lsp_servers().await.expect("seed");
        assert_eq!(report.updated, ["go"]);
        assert_eq!(db.lsp_declaration("go").await.expect("go"), shipped);

        // Recorded as shipped by the release that wrote it.
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        db.lsp_declare(&earlier).await.expect("earlier row");
        let earlier_hash = canonical_hash(&declared_json(&earlier)).expect("hash");
        db.conn()
            .with_conn(move |conn| {
                let tx = begin_migration_tx(conn)?;
                record_shipped(
                    &tx,
                    LSP_SEED_SET,
                    "go",
                    &earlier_hash,
                    "2026-01-01T00:00:00Z",
                )?;
                commit_migration_tx(tx)
            })
            .await
            .expect("record the earlier body");
        let report = db.seed_default_lsp_servers().await.expect("seed");
        assert_eq!(report.updated, ["go"]);
        assert_eq!(db.lsp_declaration("go").await.expect("go"), shipped);
    }

    /// The database-free read is the seeded rows themselves, so a caller using
    /// it runs each server as a fresh install declares it.
    #[tokio::test]
    async fn the_shipped_declarations_are_what_a_fresh_install_seeds() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        let seeded = db.lsp_declarations(None).await.expect("list").items;
        let mut shipped = shipped_lsp_declarations().expect("shipped seed parses");
        shipped.sort_by(|a, b| a.language().cmp(b.language()));
        let mut seeded_sorted = seeded;
        seeded_sorted.sort_by(|a, b| a.language().cmp(b.language()));
        assert!(!shipped.is_empty());
        assert_eq!(shipped, seeded_sorted);
    }

    /// A rust row an earlier release wrote — with or without root markers —
    /// is unedited, so a re-seed moves it to the shipped body; the same row
    /// with one member changed is the user's and stays as it is.
    #[tokio::test]
    async fn an_unedited_earlier_rust_row_takes_the_status_declaration() {
        let earlier = |markers: Option<Vec<String>>| {
            LspDeclaration::new(
                "rust",
                vec![LspCandidate {
                    install_hint: Some("rustup component add rust-analyzer".into()),
                    ..LspCandidate::new("rust-analyzer", vec![])
                }],
                markers,
            )
            .expect("valid")
        };
        let shipped = || async {
            let db = SettingsDb::open_in_memory().await.expect("open");
            db.seed_default_lsp_servers().await.expect("seed");
            db.lsp_declaration("rust").await.expect("rust")
        };
        let shipped = shipped().await;
        for markers in [
            Some(vec!["Cargo.toml".into(), "rust-project.json".into()]),
            None,
        ] {
            let db = SettingsDb::open_in_memory().await.expect("open");
            db.lsp_declare(&earlier(markers.clone()))
                .await
                .expect("earlier row");
            let report = db.seed_default_lsp_servers().await.expect("seed");
            assert_eq!(report.updated, ["rust"], "{markers:?}");
            assert_eq!(db.lsp_declaration("rust").await.expect("rust"), shipped);

            let db = SettingsDb::open_in_memory().await.expect("open");
            let mut edited = earlier(markers.clone());
            edited.candidates[0].args = vec!["--log-file".into()];
            db.lsp_declare(&edited).await.expect("edited row");
            let report = db.seed_default_lsp_servers().await.expect("seed");
            assert_eq!(report.edited_kept, ["rust"], "{markers:?}");
            assert_eq!(db.lsp_declaration("rust").await.expect("rust"), edited);
        }
    }

    /// A rust row the release before rust's own ready bound wrote, recorded as
    /// shipped, is unedited, so a re-seed moves it to the row declaring that
    /// bound; the same row changed by the user stays as it is. The session-wide
    /// ready bound every other server keeps is still 120 s.
    #[tokio::test]
    async fn an_unedited_rust_row_takes_its_own_ready_bound_and_the_session_wide_one_stays() {
        const EARLIER_WHY: &str = "rust-analyzer expands a large proc macro the first time a position inside it is asked about, and answers only then: definition queries on the imports of a Tauri crate whose generate_handler![...] lists 217 commands took 84 to 241 s on a 12-core machine whose load reached about 130. 600 s is about 2.5 times the slowest answer measured, so a loaded machine still gets it, and a server that truly hangs still fails loudly within 10 minutes. Both limits move together because an attempt cut off sooner is asked again from the start.";
        let shipped = shipped_lsp_declarations()
            .expect("shipped seed parses")
            .into_iter()
            .find(|d| d.language() == "rust")
            .expect("rust ships a server");
        let mut earlier = shipped.clone();
        earlier.candidates[0].query_bounds = Some(LspQueryBounds {
            call_timeout_ms: 600_000,
            query_deadline_ms: 600_000,
            ready_deadline_ms: None,
            why: Some(EARLIER_WHY.into()),
        });
        for (case, edited) in [("unedited", false), ("edited", true)] {
            let db = SettingsDb::open_in_memory().await.expect("open");
            // Written as the earlier release seeded it: the row and its record.
            db.seed_lsp_servers_from(vec![ShippedLsp {
                decl: earlier.clone(),
                previously_shipped: Vec::new(),
            }])
            .await
            .expect("earlier seed");
            let mut stored = earlier.clone();
            if edited {
                stored.candidates[0].args = vec!["--log-file".into()];
                db.lsp_declare(&stored).await.expect("edited row");
            }
            let report = db.seed_default_lsp_servers().await.expect("seed");
            let back = db.lsp_declaration("rust").await.expect("rust");
            if edited {
                assert_eq!(report.edited_kept, ["rust"], "{case}");
                assert_eq!(back, stored, "{case}");
            } else {
                assert_eq!(report.updated, ["rust"], "{case}");
                assert_eq!(back, shipped, "{case}");
            }
        }
        assert_eq!(
            crate::lsp_session::shipped_lsp_session_bounds()
                .expect("shipped bounds")
                .ready_deadline_ms,
            120_000
        );
    }

    /// The status declaration round-trips through the store on the primary AND
    /// on a fallback, and `lsp_set` — a different server — clears it.
    #[tokio::test]
    async fn status_notifications_round_trip_and_reset_with_the_server() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let candidate = |command: &str| LspCandidate {
            experimental_capabilities: Some(serde_json::json!({"statusNotification": 1})),
            ready_signals: vec![
                LspReadySignal {
                    method: "x/status".into(),
                    when: serde_json::json!({"state": "idle"}),
                    mode: LspReadyMode::Latest,
                },
                LspReadySignal {
                    method: "x/loaded".into(),
                    when: serde_json::json!({}),
                    mode: LspReadyMode::Once,
                },
            ],
            ready_failures: vec![LspReadyFailure {
                method: "x/status".into(),
                when: serde_json::json!({"state": "dead"}),
                message_pointer: None,
            }],
            ..LspCandidate::new(command, vec![])
        };
        let decl = LspDeclaration::new("zig", vec![candidate("zls"), candidate("zls-old")], None)
            .expect("valid");
        db.lsp_declare(&decl).await.expect("declare");
        assert_eq!(db.lsp_declaration("zig").await.expect("read"), decl);
        db.lsp_set(&LspServer {
            language: "zig".into(),
            command: "other".into(),
            args: vec![],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("set");
        assert_eq!(
            db.lsp_declaration("zig").await.expect("read").candidates(),
            [LspCandidate::new("other", vec![])]
        );
    }

    /// A removed shipped server stays removed across a reopen and re-seed:
    /// `lsp_remove` reporting success is never silently undone.
    #[tokio::test]
    async fn removed_server_stays_gone_after_reopen_and_reseed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = SettingsDb::open(&path).await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        assert!(db.lsp_remove("rust").await.expect("rm"));
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(
            db.seed_default_lsp_servers()
                .await
                .expect("re-seed")
                .written(),
            0
        );
        assert!(matches!(
            db.lsp_get("rust").await,
            Err(SettingsError::LspNotRegistered { .. })
        ));
    }

    /// A reset row follows the NEXT release too: the reset records the shipped hash, so a
    /// changed shipped body replaces it instead of reading it as the user's edit.
    #[tokio::test]
    async fn a_reset_row_moves_with_the_next_release() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lsp_set(&LspServer {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec![],
            root_markers: Some(vec!["Cargo.toml".into(), "Cargo.lock".into()]),
            install_hint: None,
        })
        .await
        .expect("a row from before any seed");
        let kept = db.seed_default_lsp_servers().await.expect("seed");
        assert_eq!(kept.edited_kept, ["rust"]);

        db.lsp_reset_to_shipped("rust").await.expect("reset");
        let next: Vec<ShippedLsp> = seed_declarations()
            .expect("seed")
            .into_iter()
            .map(|mut s| {
                if s.decl.language() == "rust" {
                    s.decl.candidates[0].args = vec!["--next-release".into()];
                }
                s
            })
            .collect();
        let report = db.seed_lsp_servers_from(next).await.expect("next release");
        assert_eq!(report.updated, ["rust"], "{report:?}");
        assert!(report.edited_kept.is_empty(), "{report:?}");
    }

    /// A language a newer seed adds is inserted on upgrade; one removed under
    /// the older seed stays removed.
    #[tokio::test]
    async fn new_seed_server_appears_on_upgrade() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let older: Vec<ShippedLsp> = seed_declarations()
            .expect("seed")
            .into_iter()
            .filter(|s| s.decl.language() != "go")
            .collect();
        db.seed_lsp_servers_from(older).await.expect("older seed");
        assert!(db.lsp_remove("rust").await.expect("rm"));
        let report = db.seed_default_lsp_servers().await.expect("upgrade");
        assert_eq!(report.inserted, ["go"]);
        assert_eq!(report.written(), 1);
        assert_eq!(db.lsp_get("go").await.expect("go").command, "gopls");
        assert!(matches!(
            db.lsp_get("rust").await,
            Err(SettingsError::LspNotRegistered { .. })
        ));
    }

    /// A one-candidate declaration over a row with fallbacks is refused and
    /// writes nothing; over a row without them, a new language, or with
    /// fallbacks of its own, it is written.
    #[tokio::test]
    async fn declaring_refuses_only_a_write_that_drops_fallbacks() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        let one = |language: &str| {
            LspDeclaration::new(language, vec![LspCandidate::new("x", vec![])], None)
                .expect("declaration")
        };
        let python = db.lsp_declaration("python").await.expect("python");
        let shipped_fallbacks: Vec<String> = python
            .candidates()
            .iter()
            .skip(1)
            .map(|c| c.command.clone())
            .collect();
        assert!(!shipped_fallbacks.is_empty(), "{python:?}");
        assert_eq!(
            db.lsp_declare_refusing_fallback_loss(&one("python"))
                .await
                .expect("declare"),
            LspDeclareOutcome::WouldDropFallbacks {
                fallbacks: shipped_fallbacks
            }
        );
        assert_eq!(db.lsp_declaration("python").await.expect("python"), python);

        let with_fallback = LspDeclaration::new(
            "python",
            vec![
                LspCandidate::new("x", vec![]),
                LspCandidate::new("y", vec![]),
            ],
            None,
        )
        .expect("declaration");
        for (case, decl) in [
            ("a row without fallbacks", one("go")),
            ("a new language", one("zig")),
            ("a declaration with its own fallbacks", with_fallback),
        ] {
            assert_eq!(
                db.lsp_declare_refusing_fallback_loss(&decl)
                    .await
                    .expect("declare"),
                LspDeclareOutcome::Written,
                "{case}"
            );
            assert_eq!(
                db.lsp_declaration(decl.language()).await.expect("read"),
                decl,
                "{case}"
            );
        }
    }

    /// The listed record carries the seeded install hint.
    #[tokio::test]
    async fn listed_server_carries_install_hint() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        for server in db.lsp_list(None).await.expect("list").items {
            assert!(
                server
                    .install_hint
                    .as_deref()
                    .is_some_and(|h| !h.is_empty()),
                "{} lists no install hint",
                server.language
            );
        }
    }

    /// The primary-candidate view reads a seeded row; `lsp_set` replaces the
    /// whole declaration, clearing the hint and fallbacks it no longer owns.
    #[tokio::test]
    async fn lsp_set_over_a_declaration_clears_hint_and_fallbacks() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        assert_eq!(
            db.lsp_get("python").await.expect("get").command,
            "basedpyright-langserver"
        );
        db.lsp_set(&LspServer {
            language: "python".into(),
            command: "pylsp".into(),
            args: vec![],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("set");
        let decl = db.lsp_declaration("python").await.expect("decl");
        assert_eq!(decl.candidates(), [LspCandidate::new("pylsp", vec![])]);
    }

    /// `lsp_set` replaces the server, so query limits declared for the old
    /// one go with it.
    #[tokio::test]
    async fn lsp_set_over_a_declaration_clears_its_query_bounds() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let declared = LspDeclaration::new(
            "custom",
            vec![LspCandidate {
                query_bounds: Some(LspQueryBounds {
                    call_timeout_ms: 1_000,
                    query_deadline_ms: 2_000,
                    ready_deadline_ms: None,
                    why: None,
                }),
                ..LspCandidate::new("old-server", vec![])
            }],
            None,
        )
        .expect("declaration");
        db.lsp_declare(&declared).await.expect("declare");
        db.lsp_set(&LspServer {
            language: "custom".into(),
            command: "replacement".into(),
            args: vec![],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("replace");
        let stored = db.lsp_declaration("custom").await.expect("read");
        assert_eq!(
            stored.candidates(),
            [LspCandidate::new("replacement", vec![])]
        );
    }

    /// A declaration no server could launch from is refused at construction.
    #[test]
    fn invalid_declarations_are_refused() {
        let c = |cmd: &str, hint: Option<&str>| LspCandidate {
            install_hint: hint.map(Into::into),
            ..LspCandidate::new(cmd, vec![])
        };
        assert_eq!(
            LspDeclaration::new("", vec![c("x", None)], None),
            Err(InvalidLspDeclaration::EmptyLanguage)
        );
        assert_eq!(
            LspDeclaration::new("Go", vec![], None),
            Err(InvalidLspDeclaration::NoCandidates {
                language: "go".into()
            })
        );
        assert_eq!(
            LspDeclaration::new("go", vec![c("gopls", None), c("", None)], None),
            Err(InvalidLspDeclaration::EmptyCommand {
                language: "go".into(),
                position: 1
            })
        );
        assert_eq!(
            LspDeclaration::new("go", vec![c("gopls", Some(""))], None),
            Err(InvalidLspDeclaration::EmptyInstallHint {
                language: "go".into(),
                position: 0
            })
        );
        let signal = LspCandidate {
            ready_signals: vec![LspReadySignal {
                method: String::new(),
                when: serde_json::json!({}),
                mode: LspReadyMode::Latest,
            }],
            ..c("gopls", None)
        };
        assert_eq!(
            LspDeclaration::new("go", vec![c("gopls", None), signal], None),
            Err(InvalidLspDeclaration::EmptyStatusMethod {
                language: "go".into(),
                position: 1
            })
        );
        let failure = |method: &str, pointer: &str| LspCandidate {
            ready_failures: vec![LspReadyFailure {
                method: method.into(),
                when: serde_json::json!({}),
                message_pointer: Some(pointer.into()),
            }],
            ..c("gopls", None)
        };
        assert_eq!(
            LspDeclaration::new("go", vec![failure("", "/m")], None),
            Err(InvalidLspDeclaration::EmptyStatusMethod {
                language: "go".into(),
                position: 0
            })
        );
        assert_eq!(
            LspDeclaration::new("go", vec![failure("s", "message")], None),
            Err(InvalidLspDeclaration::InvalidMessagePointer {
                language: "go".into(),
                position: 0,
                pointer: "message".into()
            })
        );
        for pointer in ["", "/message"] {
            assert!(LspDeclaration::new("go", vec![failure("s", pointer)], None).is_ok());
        }
    }

    /// A stored row with an empty command reads as a corrupt row, never as a
    /// launchable declaration.
    #[tokio::test]
    async fn empty_command_row_reads_as_corrupt() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.conn()
            .execute(
                "INSERT INTO lsp_servers (language, command, args, root_markers, updated_at)
                 VALUES ('go', '', '[]', NULL, 'now')",
                (),
            )
            .await
            .expect("raw insert");
        assert!(matches!(
            db.lsp_declaration("go").await,
            Err(SettingsError::CorruptRow(_))
        ));
    }

    /// Round-trip: set then get returns the exact record, including `args` and
    /// `Some(root_markers)`.
    #[tokio::test]
    async fn set_get_round_trip_with_markers() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = LspServer {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec!["--stdio".into()],
            root_markers: Some(vec!["Cargo.toml".into(), "Cargo.lock".into()]),
            install_hint: Some("rustup component add rust-analyzer".into()),
        };
        db.lsp_set(&server).await.expect("set");
        assert_eq!(db.lsp_get("rust").await.expect("get"), server);
    }

    /// `None` root_markers persist as SQL NULL and round-trip as `None`,
    /// DISTINCT from an empty `Vec` which round-trips as `Some([])`.
    #[tokio::test]
    async fn none_vs_empty_markers_distinct() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let none = LspServer {
            language: "go".into(),
            command: "gopls".into(),
            args: vec![],
            root_markers: None,
            install_hint: None,
        };
        let empty = LspServer {
            language: "py".into(),
            command: "pyright-langserver".into(),
            args: vec!["--stdio".into()],
            root_markers: Some(vec![]),
            install_hint: None,
        };
        db.lsp_set(&none).await.expect("set none");
        db.lsp_set(&empty).await.expect("set empty");
        assert_eq!(db.lsp_get("go").await.expect("get").root_markers, None);
        assert_eq!(
            db.lsp_get("py").await.expect("get").root_markers,
            Some(vec![])
        );
    }

    /// NIT L2fix: a MIXED-CASE registration key (`"Python"`) canonicalizes to
    /// lowercase, so the L2 gate's lowercase `Lang::name()` query (`"python"`)
    /// HITS it — no silent miss. `lsp_remove` is case-insensitive symmetrically.
    #[tokio::test]
    async fn language_key_is_case_insensitive() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lsp_set(&LspServer {
            language: "Python".into(),
            command: "pyright-langserver".into(),
            args: vec!["--stdio".into()],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("set mixed-case");
        // Gate-style lowercase query hits the canonicalized row.
        let got = db.lsp_get("python").await.expect("lowercase lookup hits");
        assert_eq!(got.language, "python", "PK stored canonical lowercase");
        // Direct mixed-case lookup also hits (query is canonicalized too).
        assert!(db.lsp_get("PYTHON").await.is_ok(), "upper lookup hits");
        // Remove is case-insensitive.
        assert!(db.lsp_remove("Python").await.expect("rm"), "mixed rm hits");
        assert!(matches!(
            db.lsp_get("python").await,
            Err(SettingsError::LspNotRegistered { .. })
        ));
    }

    /// Upsert overwrites the launch config for an existing language.
    #[tokio::test]
    async fn upsert_overwrites() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lsp_set(&LspServer {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec!["--stdio".into()],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("s1");
        db.lsp_set(&LspServer {
            language: "rust".into(),
            command: "ra-fork".into(),
            args: vec!["-v".into()],
            root_markers: Some(vec!["Cargo.toml".into()]),
            install_hint: None,
        })
        .await
        .expect("s2");
        let got = db.lsp_get("rust").await.expect("get");
        assert_eq!(got.command, "ra-fork");
        assert_eq!(got.args, vec!["-v".to_string()]);
        assert_eq!(got.root_markers, Some(vec!["Cargo.toml".to_string()]));
        assert_eq!(db.lsp_list(None).await.expect("list").items.len(), 1);
    }

    /// BYO-ONLY fail-loud: an unregistered language is a typed
    /// [`SettingsError::LspNotRegistered`], NEVER a silent default.
    #[tokio::test]
    async fn unregistered_language_is_typed_error() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        // Fresh db ships zero defaults.
        assert!(db.lsp_list(None).await.expect("list").items.is_empty());
        let err = db.lsp_get("rust").await.expect_err("must miss");
        assert!(matches!(
            err,
            SettingsError::LspNotRegistered { language } if language == "rust"
        ));
    }

    /// Remove reports removal then miss; a removed language reverts to the
    /// typed `LspNotRegistered` miss.
    #[tokio::test]
    async fn remove_reports_then_misses() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lsp_set(&LspServer {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec![],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("set");
        assert!(db.lsp_remove("rust").await.expect("rm"));
        assert!(!db.lsp_remove("rust").await.expect("rm2"));
        assert!(matches!(
            db.lsp_get("rust").await,
            Err(SettingsError::LspNotRegistered { .. })
        ));
    }

    /// List drains fully by default; an explicit limit truncates and reports it.
    #[tokio::test]
    async fn list_drain_vs_limit_truncation() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for i in 0..4 {
            db.lsp_set(&LspServer {
                language: format!("lang{i}"),
                command: "srv".into(),
                args: vec![],
                root_markers: None,
                install_hint: None,
            })
            .await
            .expect("set");
        }
        let all = db.lsp_list(None).await.expect("all");
        assert_eq!(all.items.len(), 4);
        assert!(!all.truncated);
        let capped = db.lsp_list(Some(2)).await.expect("capped");
        assert_eq!(capped.items.len(), 2);
        assert!(capped.truncated);
    }

    /// The DB `CHECK(json_valid)` rejects a raw insert with a malformed `args`
    /// blob (defense-in-depth beyond the typed repo).
    #[tokio::test]
    async fn check_constraint_rejects_bad_args_json() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(
            db.conn()
                .execute(
                    "INSERT INTO lsp_servers (language, command, args, root_markers, updated_at)
                     VALUES ('rust', 'rust-analyzer', 'not-json', NULL, 'now')",
                    (),
                )
                .await
                .is_err(),
            "CHECK(json_valid(args)) must reject a non-JSON args blob"
        );
    }

    /// The nullable `root_markers` column's `CHECK(root_markers IS NULL OR
    /// json_valid)` rejects a raw insert with a malformed (non-NULL, non-JSON)
    /// blob — the NULL-vs-`[]` distinction must not leave the guard open to a
    /// corrupt string. Mirrors [`check_constraint_rejects_bad_args_json`].
    #[tokio::test]
    async fn check_constraint_rejects_bad_root_markers_json() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(
            db.conn()
                .execute(
                    "INSERT INTO lsp_servers (language, command, args, root_markers, updated_at)
                     VALUES ('rust', 'rust-analyzer', '[]', 'not-json', 'now')",
                    (),
                )
                .await
                .is_err(),
            "CHECK(root_markers IS NULL OR json_valid(root_markers)) must reject a non-JSON blob"
        );
    }

    /// NIT LOCK: the DB `CHECK(json_valid(args))` does NOT enforce array shape —
    /// a raw insert of VALID-but-NON-ARRAY JSON (`args = '5'`) is ACCEPTED at the
    /// DB layer (falsifying the pre-fix docstring's "cannot store a malformed
    /// args blob" claim). The typed Rust READ boundary is what catches it: a
    /// subsequent `lsp_get` reconstructs `args` via `Vec<String>` and surfaces a
    /// typed [`SettingsError::Json`], never a silent bad value.
    #[tokio::test]
    async fn json_valid_admits_non_array_args_caught_at_typed_read() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        // `'5'` is valid JSON but not an array — the CHECK admits it.
        db.conn()
            .execute(
                "INSERT INTO lsp_servers (language, command, args, root_markers, updated_at)
                 VALUES ('rust', 'rust-analyzer', '5', NULL, 'now')",
                (),
            )
            .await
            .expect(
                "json_valid('5') is TRUE — the CHECK is only a validity floor, not a shape gate",
            );

        let err = db
            .lsp_get("rust")
            .await
            .expect_err("a non-array args blob must fail the typed Vec<String> read");
        assert!(
            matches!(err, SettingsError::Json(_)),
            "non-array stored args surfaces as typed SettingsError::Json, got {err:?}"
        );
    }

    /// An explicit `limit` of `usize::MAX` must not abort the process by
    /// reserving that many rows: the page is sized by the rows read, never by
    /// the limit. A reserve of the limit dies on a capacity overflow before a
    /// row is read, which no transport can map to a typed error.
    ///
    /// The seed is larger than any page a reader might reserve for, so a bound
    /// applied to the LIMIT binding instead of to an allocation answers short.
    /// Zero-padded languages make the `ORDER BY language` sort key equal
    /// insertion order, so the vector compare is exact. The length assertion
    /// fires first, localising a short answer to a count rather than a vector
    /// diff.
    #[tokio::test]
    async fn huge_limit_does_not_abort_and_returns_all_rows() {
        const SEEDED: usize = 1026;
        let db = SettingsDb::open_in_memory().await.expect("open");
        let seeded: Vec<String> = (0..SEEDED).map(|i| format!("lang{i:07}")).collect();
        for language in &seeded {
            db.lsp_set(&LspServer {
                language: language.clone(),
                command: "srv".into(),
                args: vec![],
                root_markers: None,
                install_hint: None,
            })
            .await
            .expect("set");
        }
        let listing = db.lsp_list(Some(usize::MAX)).await.expect("huge limit");
        let languages: Vec<String> = listing.items.iter().map(|s| s.language.clone()).collect();
        assert_eq!(
            languages.len(),
            seeded.len(),
            "every seeded row, none clamped away"
        );
        assert_eq!(languages, seeded, "every row, in language order");
    }
}
