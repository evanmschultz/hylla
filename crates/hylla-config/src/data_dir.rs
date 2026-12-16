//! Data-directory resolution — the SOLE authority for where Hylla's on-disk
//! state lives.
//!
//! One resolver means no surface can fall back to a cwd-relative db or an
//! in-memory open that never persists: every db/blob path in the workspace
//! resolves HERE, through the same fail-loud, provenance-tracked
//! [`crate::Cascade`] that owns env/config reads.
//!
//! Precedence for the root directory (most specific first):
//!
//! 1. Cascade key `data_dir` (= `HYLLA_DATA_DIR` env, via the standard
//!    [`crate::layers`] translation) — used **verbatim**, no `-dev` suffix
//!    ever. It is the one location the environment carries, because
//!    `settings.db` lives under it and cannot hold the path to itself; an
//!    operator who names a directory means exactly that directory.
//! 2. `fed_base` — the base dir a Tauri edge feeds in (its `app_data_dir`).
//! 3. Platform default — [`dirs::data_dir`]`/`[`HYLLA_APP_ID`].
//!
//! For (2) and (3) ONLY, dev builds (`cfg!(debug_assertions)`) append `-dev`
//! to the resolved root's LEAF so repo-cloners never collide with an
//! installed release's data. The explicit `data_dir` key is never suffixed.
//!
//! Files inside the root: `hylla.db` (corpus), `settings.db`, `blobs/`. The
//! most-specific `storage.db_path` override still wins for the corpus db
//! only (reported via provenance); `settings.db` and `blobs/` always stay
//! under the resolved root. The `:memory:` sentinel is preserved verbatim.
//!
//! A process carrying a test marker never reaches a real data root: not by the
//! platform default, not by a named or fed root, and not by a `storage.db_path`.
//! A real root is the platform data folder joined with either leaf (the
//! installed app's and its `-dev` twin), under the account's home from the
//! account database and under the `HOME`-based default alike.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use camino::{Utf8Path, Utf8PathBuf};

use crate::ConfigError;
use crate::provenance::Provenance;

/// The leaf of the platform-default data root. It is not the Tauri bundle
/// identifier (`app.hylla`): the desktop app feeds no base, so it resolves this
/// same root as every other host.
pub const HYLLA_APP_ID: &str = "io.hylla.app";

/// The cascade key holding an explicit, verbatim data-directory override
/// (`HYLLA_DATA_DIR`).
const DATA_DIR_KEY: &str = "data_dir";

/// The environment spelling of [`DATA_DIR_KEY`]. Named so a process handing its OWN resolved
/// root to a child it spawns writes the one variable this cascade reads, never a copy of it.
pub const DATA_DIR_VAR: &str = "HYLLA_DATA_DIR";

/// The cascade key holding a most-specific corpus-db path override.
pub(crate) const DB_PATH_KEY: &str = "storage.db_path";

/// The cascade key naming where the GDD write-ahead logs live.
pub const GDD_WAL_DIR_KEY: &str = "gdd.wal_dir";

/// The cascade key naming the pdfium library ingest binds to read PDFs.
pub const PDFIUM_LIB_PATH_KEY: &str = "doc.pdfium_lib_path";

/// A declared path at `key`, or `None` when nothing declares one.
///
/// # Errors
/// [`ConfigError::EmptyPathValue`] for a blank declaration, which would resolve
/// against the working directory; a wrongly typed value as the cascade refuses.
pub(crate) fn declared_non_blank_path(
    cascade: &crate::Cascade,
    key: &str,
) -> Result<Option<crate::Resolved<String>>, ConfigError> {
    let declared = cascade.resolve_optional::<String>(key)?;
    if declared.as_ref().is_some_and(|d| d.value.trim().is_empty()) {
        return Err(ConfigError::EmptyPathValue {
            key: key.to_owned(),
        });
    }
    Ok(declared)
}

/// The ROOT the GDD write-ahead logs live under: a declared `gdd.wal_dir`
/// verbatim, else `gdd-wal/` under the data root. Never the working dir, which
/// is whatever checkout the process was started from.
///
/// # Errors
/// A blank or wrongly typed declaration.
pub fn resolve_gdd_wal_root(
    cascade: &crate::Cascade,
    dirs: &DataDirs,
) -> Result<Utf8PathBuf, ConfigError> {
    Ok(match declared_non_blank_path(cascade, GDD_WAL_DIR_KEY)? {
        Some(declared) => Utf8PathBuf::from(declared.value),
        None => dirs.gdd_wal().path,
    })
}

/// The declared pdfium library, if any.
///
/// # Errors
/// A blank or wrongly typed declaration.
pub fn resolve_pdfium_lib_path(
    cascade: &crate::Cascade,
) -> Result<Option<crate::Resolved<String>>, ConfigError> {
    declared_non_blank_path(cascade, PDFIUM_LIB_PATH_KEY)
}

/// The `:memory:` in-process sentinel — an ephemeral SQLite db, never a
/// filesystem path; passed through unchanged.
const MEMORY_SENTINEL: &str = ":memory:";

/// Marks a process as a test run that must never reach the real data root.
///
/// Presence arms it, whatever the value: a harness that sets it at all wants
/// the refusal, and an unexpected value must not silently disarm it.
pub const TEST_NO_REAL_DATA_DIR_VAR: &str = "HYLLA_TEST_NO_REAL_DATA_DIR";

/// Set by cargo-nextest on every test process it launches, and inherited by
/// every binary those tests spawn. `.config/nextest.toml` has no env table and
/// `.cargo/config.toml`'s `[env]` would also reach `cargo run` of the desktop
/// app, whose real root is legitimate, so the runner's own marker is the
/// harness signal that covers exactly the test processes.
const NEXTEST_MARKER_VAR: &str = "NEXTEST";

/// The test-runner marker present in this process, if any. A process carrying
/// one is a test or was launched by one: nobody is there to answer a prompt,
/// and the real data root is off limits.
#[must_use]
pub fn test_process_marker() -> Option<&'static str> {
    real_data_dir_trigger()
}

/// Where a resolved [`DataDirs`] field came from.
///
/// Distinct from [`Provenance`] because a data path can originate from the
/// cascade (carrying its own layer provenance), from a Tauri-fed base, from
/// the platform default, or be derived under an already-resolved root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathProvenance {
    /// Root: the cascade `data_dir` key, used verbatim (no `-dev` suffix).
    /// Inner = the layer that supplied the key.
    DataDirKey(Provenance),
    /// Root: a Tauri-fed base (`app_data_dir`); `-dev` leaf suffix applied
    /// in debug builds.
    FedBase,
    /// Root: the platform default [`dirs::data_dir`]`/`[`HYLLA_APP_ID`];
    /// `-dev` leaf suffix applied in debug builds.
    PlatformDefault,
    /// Root: a path the caller gave whole, such as the folder of a live terminal service's
    /// socket. Used verbatim; nothing was resolved.
    GivenRoot,
    /// A file/dir placed under the already-resolved root (the default
    /// `hylla.db`, `settings.db`, `blobs/`).
    UnderRoot,
    /// Corpus db: an explicit `storage.db_path` override, used verbatim.
    /// Inner = the layer that supplied the key.
    DbPathOverride(Provenance),
    /// Corpus db: the `:memory:` in-process sentinel.
    Memory,
}

/// A resolved path paired with the reason it has the value it has.
///
/// `path` is a `:memory:` sentinel string rather than a real path only when
/// [`PathProvenance::Memory`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPath {
    /// The resolved absolute (or verbatim-override / sentinel) path.
    pub path: Utf8PathBuf,
    /// Why `path` is what it is.
    pub provenance: PathProvenance,
}

/// The fully-resolved set of Hylla data paths, each carrying
/// its own provenance so a diagnostic can explain every location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDirs {
    /// The root directory all default state lives under.
    pub root: ResolvedPath,
    /// The corpus database (`hylla.db` under `root`, unless a
    /// `storage.db_path` override or `:memory:` sentinel applies).
    pub corpus_db: ResolvedPath,
    /// The settings database — always `settings.db` under `root`, never
    /// affected by a `storage.db_path` override.
    pub settings_db: ResolvedPath,
    /// The content-addressed blob store directory (`blobs/` under `root`).
    pub blobs: ResolvedPath,
}

impl DataDirs {
    /// The audit database (`audit.db` under [`DataDirs::root`]) — Hylla's THIRD
    /// db, distinct from the corpus `hylla.db` and `settings.db`: the
    /// per-agent tool-call audit stream, never the corpus, with its own
    /// retention window, declared by `audit.retention_days`. Always
    /// resolves under the root, NEVER affected by a `storage.db_path` override
    /// (that key moves the CORPUS db only), mirroring [`DataDirs::settings_db`].
    ///
    /// A method rather than an eager struct field on purpose: it is a pure
    /// function of the already-resolved root, so it is ADDITIVE — external
    /// literal `DataDirs { .. }` constructions keep compiling without a churn
    /// edit in every consumer crate.
    pub fn audit_db(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("audit.db"),
            provenance: PathProvenance::UnderRoot,
        }
    }

    /// The work-graph database (`work.db` under [`DataDirs::root`]).
    ///
    /// Its own file so a corpus query cannot return a work node: the corpus
    /// guarantee holds by construction, not by a filter someone can forget.
    /// Derived from the root, never from [`DataDirs::corpus_db`]: a
    /// `storage.db_path` override moves the CORPUS db only.
    ///
    /// A method rather than a struct field for the additive reason spelled out
    /// on [`DataDirs::audit_db`].
    pub fn work_db(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("work.db"),
            provenance: PathProvenance::UnderRoot,
        }
    }

    /// Base dir the per-agent isolated run directories are created under
    /// (`agent-runs/` beneath [`DataDirs::root`]).
    ///
    /// Hylla-owned short-lived scratch state, NOT a user declaration — so it
    /// has a default under the root. Derived
    /// from the root and never from [`DataDirs::corpus_db`]: a
    /// `storage.db_path` override moves the CORPUS db only, so run trees must
    /// not follow the corpus off-root, mirroring [`DataDirs::settings_db`].
    ///
    /// A method rather than a struct field for the additive reason spelled out
    /// on [`DataDirs::audit_db`].
    pub fn agent_runs(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("agent-runs"),
            provenance: PathProvenance::UnderRoot,
        }
    }

    /// Root of the workflow step-result cache (`step-cache/` beneath
    /// [`DataDirs::root`]).
    ///
    /// A SIBLING of [`DataDirs::agent_runs`], never a child: a cache outlives
    /// the run that filled it while a RunDir does not, so nesting it in the run
    /// tree would hand completed step results to run-tree cleanup and make a
    /// resume re-run work already paid for.
    ///
    /// Hylla-owned derived state, not a user declaration — hence a default
    /// under the root. Derived from the root
    /// and never from [`DataDirs::corpus_db`]: a `storage.db_path` override
    /// moves the CORPUS db only, so a corpus parked on a shared volume must not
    /// scatter cache entries beside it.
    ///
    /// A method rather than a struct field for the additive reason spelled out
    /// on [`DataDirs::audit_db`].
    pub fn step_cache(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("step-cache"),
            provenance: PathProvenance::UnderRoot,
        }
    }

    /// Base dir an ingest materialises its language-server workspace under
    /// (`lsp-workspaces/` beneath [`DataDirs::root`]).
    ///
    /// A language server WRITES into the tree it is rooted at — rust-analyzer
    /// lands a `Cargo.lock` and a whole `target/` tree — so rooting one at the
    /// user's checkout dirties the repository ingest is reading and the next
    /// ingest's dirty-tree guard refuses it. The server gets a copy instead,
    /// and everything it writes lands here.
    ///
    /// A SIBLING of [`DataDirs::agent_runs`], never a child: an ingest is not
    /// an agent run, so run-tree cleanup must not reach a live server's
    /// workspace.
    ///
    /// Hylla-owned short-lived scratch state, not a user declaration — hence a
    /// default under the root. Derived from the
    /// root and never from [`DataDirs::corpus_db`]: a `storage.db_path`
    /// override moves the CORPUS db only.
    ///
    /// A method rather than a struct field for the additive reason spelled out
    /// on [`DataDirs::audit_db`].
    pub fn lsp_workspaces(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("lsp-workspaces"),
            provenance: PathProvenance::UnderRoot,
        }
    }

    /// Where the core daemon records each language server it starts
    /// (`lsp-servers/` beneath [`DataDirs::root`]): one file per server, naming
    /// its pid, the nonce of the mark it was started with, and the daemon that
    /// started it. A daemon that died without closing its servers leaves them
    /// running; the next daemon on this root ends only those its records name
    /// that still carry their mark.
    ///
    /// Per root, as the daemon is: one daemon serves one root's socket, so it
    /// never reads another root's records.
    pub fn language_server_records(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("lsp-servers"),
            provenance: PathProvenance::UnderRoot,
        }
    }

    /// Where a release that opened PDFs in another app copied them. Nothing
    /// writes here; the desktop removes the folder at launch so no copy of a
    /// user's file outlives that release.
    pub fn attachment_copies(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("attachment-copies"),
            provenance: PathProvenance::UnderRoot,
        }
    }

    /// The root the GDD write-ahead logs live under when `gdd.wal_dir` is not
    /// declared (`gdd-wal/` beneath [`DataDirs::root`]); each serve keeps its
    /// own locked directory inside it.
    ///
    /// Under the root like `blobs/`, never under the process's working dir: a
    /// server started from a checkout must not write into it, and a crash
    /// recovers from the same place whichever dir the next server starts in.
    ///
    /// A method rather than a struct field for the additive reason spelled out
    /// on [`DataDirs::audit_db`].
    pub fn gdd_wal(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("gdd-wal"),
            provenance: PathProvenance::UnderRoot,
        }
    }

    /// Where the desktop terminal keeps the init files it injects into every
    /// shell it starts (`shell-integration/` beneath [`DataDirs::root`]).
    ///
    /// Under the root, never the home directory: two apps on two roots (an
    /// installed one and a lane's test build) each run their own build's
    /// files, and neither overwrites the other's.
    pub fn shell_integration(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("shell-integration"),
            provenance: PathProvenance::UnderRoot,
        }
    }

    /// The socket of the terminal service that holds this root's terminals
    /// (`sessions.sock` beneath [`DataDirs::root`]): one service per root, so
    /// the desktop app, the CLI and MCP on one root list and close the same
    /// terminals, and never another root's.
    pub fn terminal_sessions_socket(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join(TERMINAL_SESSIONS_SOCKET),
            provenance: PathProvenance::UnderRoot,
        }
    }

    /// Where each live `hylla serve --board-channel <name>` holds a lock on
    /// its name (`board-sessions/` beneath [`DataDirs::root`]), so a second
    /// serve on a name already connected is refused rather than taking it
    /// over. Per root, as the board itself is.
    pub fn board_sessions(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("board-sessions"),
            provenance: PathProvenance::UnderRoot,
        }
    }

    /// Where each process that starts agents holds a lock on a folder of its own for its
    /// whole life (`agent-hosts/` beneath [`DataDirs::root`]), so a later start can prove that
    /// the host of an agent record is gone. Beside `settings.db`, whose records it proves for.
    pub fn agent_hosts(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("agent-hosts"),
            provenance: PathProvenance::UnderRoot,
        }
    }
}

/// The file name of [`DataDirs::terminal_sessions_socket`] beneath a root.
pub const TERMINAL_SESSIONS_SOCKET: &str = "sessions.sock";

/// The corpus database's file name beneath a root.
const CORPUS_DB_FILE: &str = "hylla.db";

/// The settings database's file name beneath a root.
const SETTINGS_DB_FILE: &str = "settings.db";

/// The blob store's folder name beneath a root.
const BLOBS_DIR: &str = "blobs";

/// Why a given data root was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GivenRootError {
    /// The path is not UTF-8, and Hylla's paths are UTF-8.
    #[error("the data root {0:?} is not UTF-8")]
    NotUtf8(PathBuf),
    /// The path is relative, so it would depend on the working folder.
    #[error("the data root `{0}` is not an absolute path")]
    NotAbsolute(Utf8PathBuf),
    /// The path names no folder, such as `/`.
    #[error("the data root `{0}` names no folder")]
    NoFolderName(Utf8PathBuf),
    /// The path is not a terminal service socket beneath a root.
    #[error(
        "{0:?} is not a terminal service socket: its file name is not `{socket}`",
        socket = TERMINAL_SESSIONS_SOCKET
    )]
    NotTheSocket(PathBuf),
    /// A process carrying a test marker was given a real data root, or a folder inside one.
    #[error(
        "a test process may not use `{root}`: it is the real data folder or inside it \
         ({trigger} is set)"
    )]
    RealDataDirRefused {
        /// The root as it was given.
        root: Utf8PathBuf,
        /// The test-marker variable that armed the refusal.
        trigger: &'static str,
    },
}

impl DataDirs {
    /// The paths beneath `root`, which the caller gives whole. No data-root variable, setting or
    /// platform default is read, so a process with an empty environment gets the root it was
    /// given. A process carrying a test marker is refused a real root, as the resolver refuses
    /// it. The corpus database is `hylla.db` beneath the root, as no `storage.db_path` is read.
    ///
    /// # Errors
    /// [`GivenRootError`] when `root` is not UTF-8, not absolute, names no folder, or is a real
    /// root given to a test process.
    pub fn under_root(root: &Path) -> Result<Self, GivenRootError> {
        under_root_against(root, &production_real_roots)
    }

    /// The paths of the root whose terminal service listens on `socket`: the socket's folder,
    /// as [`DataDirs::under_root`] takes it.
    ///
    /// # Errors
    /// [`GivenRootError::NotTheSocket`] when the file name is not [`TERMINAL_SESSIONS_SOCKET`];
    /// else as [`DataDirs::under_root`] refuses the folder.
    pub fn of_terminal_sessions_socket(socket: &Path) -> Result<Self, GivenRootError> {
        let named = socket
            .file_name()
            .is_some_and(|name| name == TERMINAL_SESSIONS_SOCKET);
        let Some(root) = socket.parent().filter(|_| named) else {
            return Err(GivenRootError::NotTheSocket(socket.to_path_buf()));
        };
        Self::under_root(root)
    }
}

/// [`DataDirs::under_root`] with the real roots supplied by the caller, so a test can name made-up
/// ones. `real_roots` runs only in a process carrying a test marker.
fn under_root_against(
    root: &Path,
    real_roots: &dyn Fn() -> Vec<PathBuf>,
) -> Result<DataDirs, GivenRootError> {
    let root = Utf8Path::from_path(root)
        .ok_or_else(|| GivenRootError::NotUtf8(root.to_path_buf()))?
        .to_owned();
    if !root.is_absolute() {
        return Err(GivenRootError::NotAbsolute(root));
    }
    if root.file_name().is_none() {
        return Err(GivenRootError::NoFolderName(root));
    }
    if let Some(trigger) = real_data_dir_trigger()
        && reaches_real_root(root.as_std_path(), &real_roots())
    {
        return Err(GivenRootError::RealDataDirRefused { root, trigger });
    }
    let under = |leaf: &str| ResolvedPath {
        path: root.join(leaf),
        provenance: PathProvenance::UnderRoot,
    };
    let corpus_db = under(CORPUS_DB_FILE);
    let settings_db = under(SETTINGS_DB_FILE);
    let blobs = under(BLOBS_DIR);
    Ok(DataDirs {
        root: ResolvedPath {
            path: root,
            provenance: PathProvenance::GivenRoot,
        },
        corpus_db,
        settings_db,
        blobs,
    })
}

/// Resolve all Hylla data paths from a config cascade plus an optional
/// Tauri-fed base directory.
///
/// See the module docs for the full precedence contract. Every failure is a
/// typed [`ConfigError`]; there is no silent default anywhere — a missing
/// platform data dir or a non-UTF-8 platform path is a loud error, not a
/// guessed path.
pub fn resolve_data_dirs(
    cascade: &crate::Cascade,
    fed_base: Option<&Utf8Path>,
) -> Result<DataDirs, ConfigError> {
    resolve_data_dirs_against(cascade, fed_base, &production_real_roots)
}

/// [`resolve_data_dirs`] with the real roots supplied by the caller, so a test
/// can keep a marked process out of made-up roots. `real_roots` runs only in a
/// marked process: an unmarked one resolves exactly as it always has.
fn resolve_data_dirs_against(
    cascade: &crate::Cascade,
    fed_base: Option<&Utf8Path>,
    real_roots: &dyn Fn() -> Vec<PathBuf>,
) -> Result<DataDirs, ConfigError> {
    let marked = real_data_dir_trigger().map(|trigger| MarkedProcess {
        trigger,
        real_roots,
    });
    let root = resolve_root(cascade, fed_base, marked.as_ref())?;
    let corpus_db = resolve_corpus_db(cascade, &root.path, marked.as_ref())?;
    let settings_db = ResolvedPath {
        path: root.path.join(SETTINGS_DB_FILE),
        provenance: PathProvenance::UnderRoot,
    };
    let blobs = ResolvedPath {
        path: root.path.join(BLOBS_DIR),
        provenance: PathProvenance::UnderRoot,
    };
    Ok(DataDirs {
        root,
        corpus_db,
        settings_db,
        blobs,
    })
}

/// Resolve the root directory per the module precedence contract.
fn resolve_root(
    cascade: &crate::Cascade,
    fed_base: Option<&Utf8Path>,
    marked: Option<&MarkedProcess<'_>>,
) -> Result<ResolvedPath, ConfigError> {
    // 1. Explicit `data_dir` key wins, verbatim, never suffixed. A present
    //    but malformed value (non-string) still errors loudly via
    //    `resolve_optional` — only genuine absence falls through.
    if let Some(resolved) = cascade.resolve_optional::<String>(DATA_DIR_KEY)? {
        // Empty/whitespace-only = cwd-relative resurrection under FALSE
        // DataDirKey provenance; reject loudly, never use verbatim.
        if resolved.value.trim().is_empty() {
            return Err(ConfigError::EmptyPathValue {
                key: DATA_DIR_KEY.to_owned(),
            });
        }
        let path = Utf8PathBuf::from(resolved.value);
        if let Some(marked) = marked {
            marked.refuse_real(&path, RealDataDirRule::NamedRoot)?;
        }
        return Ok(ResolvedPath {
            path,
            provenance: PathProvenance::DataDirKey(resolved.provenance),
        });
    }

    // 2. Tauri-fed base, with a `-dev` leaf suffix in debug builds.
    if let Some(base) = fed_base {
        let path = suffix_leaf(base)?;
        if let Some(marked) = marked {
            marked.refuse_real(&path, RealDataDirRule::FedBase)?;
        }
        return Ok(ResolvedPath {
            path,
            provenance: PathProvenance::FedBase,
        });
    }

    // 3. Platform default `dirs::data_dir()/io.hylla.app`, `-dev` leaf in debug.
    let path = platform_default_root()?;
    if let Some(marked) = marked {
        return Err(ConfigError::RealDataDirRefused {
            path,
            trigger: marked.trigger,
            rule: RealDataDirRule::PlatformDefault,
        });
    }
    Ok(ResolvedPath {
        path,
        provenance: PathProvenance::PlatformDefault,
    })
}

/// The test-marker variable present in this process, if any.
///
/// Read from the process env rather than the cascade: a test that builds a
/// bare [`crate::Cascade`] carries no env layer, and the guard has to reach
/// that test too.
fn real_data_dir_trigger() -> Option<&'static str> {
    [TEST_NO_REAL_DATA_DIR_VAR, NEXTEST_MARKER_VAR]
        .into_iter()
        .find(|var| std::env::var_os(var).is_some())
}

/// The user's SSH directory, which holds private keys no Hylla surface may hand
/// out. `None` when the platform names no home directory, which a caller that
/// must keep keys out treats as a refusal, never as "nothing to avoid".
#[must_use]
pub fn user_ssh_dir() -> Option<std::path::PathBuf> {
    dirs::home_dir().map(|home| home.join(".ssh"))
}

/// Which rule refused a test process a data path. Named in the refusal, so it
/// says why it fired as well as what it refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RealDataDirRule {
    /// Nothing named a root, and the platform default is a real one.
    PlatformDefault,
    /// `HYLLA_DATA_DIR` or `data_dir` names a real root or a folder inside one.
    NamedRoot,
    /// The fed base resolves to a real root or a folder inside one.
    FedBase,
    /// `storage.db_path` names a real root or a path inside one.
    DbPath,
}

impl std::fmt::Display for RealDataDirRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::PlatformDefault => "the real platform data directory",
            Self::NamedRoot => "a named data directory that is the real data folder or inside it",
            Self::FedBase => "a fed data directory that is the real data folder or inside it",
            Self::DbPath => "a `storage.db_path` that is the real data folder or inside it",
        })
    }
}

/// A process carrying a test marker, and where its real roots come from.
struct MarkedProcess<'a> {
    trigger: &'static str,
    real_roots: &'a dyn Fn() -> Vec<PathBuf>,
}

impl MarkedProcess<'_> {
    /// Refuses `path` when it is a real root or lies inside one.
    fn refuse_real(&self, path: &Utf8Path, rule: RealDataDirRule) -> Result<(), ConfigError> {
        if reaches_real_root(path.as_std_path(), &(self.real_roots)()) {
            return Err(ConfigError::RealDataDirRefused {
                path: path.to_owned(),
                trigger: self.trigger,
                rule,
            });
        }
        Ok(())
    }
}

/// The two leaves a real root ends in: the installed app's and its `-dev`
/// twin. Both, whatever this build is, so a debug test cannot reach the
/// release root and a release test cannot reach the dev one.
fn real_root_leaves() -> [String; 2] {
    [
        HYLLA_APP_ID.to_owned(),
        format!("{HYLLA_APP_ID}{DEV_SUFFIX}"),
    ]
}

/// Each base joined with both leaves.
fn roots_in(bases: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    bases
        .into_iter()
        .flat_map(|base| real_root_leaves().map(|leaf| base.join(leaf)))
        .collect()
}

/// The real roots of the account whose home is `home`, built the way
/// [`dirs::data_dir`] builds its base from a home.
///
/// macOS: `Library/Application Support`. Other unix: `.local/share`, the base
/// `dirs` uses when `XDG_DATA_HOME` is unset. A set `XDG_DATA_HOME` is a
/// variable like `HOME`, so only the `dirs`-based roots cover it. Windows:
/// none, because its data folder does not come from a home folder; only the
/// `dirs`-based roots apply there, as before.
fn real_roots_under(home: &Path) -> Vec<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        Some(home.join("Library").join("Application Support"))
    } else if cfg!(unix) {
        Some(home.join(".local").join("share"))
    } else {
        None
    };
    roots_in(base)
}

/// The real roots under the account's home and under the `dirs` data base.
/// The account's home comes from the account database, which no variable
/// moves, so a test that changes `HOME` is still kept out of the real root.
/// The `dirs` base follows `HOME` and `XDG_DATA_HOME`, and its roots are kept
/// too.
fn real_roots_from(account_home: Option<&Path>, dirs_base: Option<PathBuf>) -> Vec<PathBuf> {
    let mut roots = account_home.map(real_roots_under).unwrap_or_default();
    roots.extend(roots_in(dirs_base));
    roots
}

/// The real roots of the account this process runs as.
fn production_real_roots() -> Vec<PathBuf> {
    real_roots_from(account_home(), dirs::data_dir())
}

/// The account's home from the account database, read once per process.
/// `None` when the database names none; then only the `dirs`-based roots keep
/// a marked process out, and that is said once on stderr.
#[cfg(unix)]
fn account_home() -> Option<&'static Path> {
    static HOME: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    HOME.get_or_init(|| {
        let home = account_home_from_database();
        if home.is_none() {
            eprintln!(
                "hylla-config: the account database names no home folder; a test process is \
                 kept out of the data roots under HOME only"
            );
        }
        home
    })
    .as_deref()
}

/// Windows keeps the `dirs`-based roots only.
#[cfg(not(unix))]
fn account_home() -> Option<&'static Path> {
    None
}

/// The home folder of the account this process runs as, from the account
/// database, never from `HOME`. `None` when it is not known.
#[must_use]
pub fn account_database_home() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        account_home_from_database()
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// The home folder of the account this process runs as, from the account
/// database. `None` when there is no record, no home or a relative one.
#[cfg(unix)]
fn account_home_from_database() -> Option<PathBuf> {
    let home = PathBuf::from(crate::account::read_record().ok()?.home?);
    home.is_absolute().then_some(home)
}

/// Whether `candidate` is one of `real_roots` or lies inside one. Both sides
/// are compared as paths after [`normalise`], component by component, so
/// `/x/ab` is not inside `/x/a`. Reads nothing from the environment.
fn reaches_real_root(candidate: &Path, real_roots: &[PathBuf]) -> bool {
    let candidate = normalise(candidate);
    real_roots
        .iter()
        .any(|root| is_within(&candidate, &normalise(root)))
}

/// `path` where creating it would land: walked one component at a time from
/// its absolute form, as the system walks it. A link is followed where it
/// stands, so a `..` before or after it lands where the system lands. A name
/// that does not exist is kept: once made it is a plain folder.
fn normalise(path: &Path) -> PathBuf {
    // The steps still to walk, the next one last.
    let mut todo = steps(&absolute(path));
    todo.reverse();
    let mut cur = PathBuf::new();
    let mut hops = 0;
    while let Some(step) = todo.pop() {
        match step {
            Step::Prefix(prefix) => cur = PathBuf::from(prefix),
            Step::Root => {
                // Keeps a Windows drive; on Unix this is `/`.
                let mut root = match cur.components().next() {
                    Some(Component::Prefix(prefix)) => PathBuf::from(prefix.as_os_str()),
                    _ => PathBuf::new(),
                };
                root.push(Component::RootDir);
                cur = root;
            }
            Step::Up => {
                cur.pop();
            }
            Step::Name(name) => {
                cur.push(name);
                // Past the limit the name is kept as it is. That is safe: the
                // limit is at least the system's, so the system refuses such
                // a path with a loop error and creates nothing through it.
                if hops < MAX_LINK_HOPS
                    && let Ok(target) = std::fs::read_link(&cur)
                {
                    hops += 1;
                    // A relative target starts at the link's folder; an
                    // absolute one starts again at its root.
                    cur.pop();
                    todo.extend(steps(&target).into_iter().rev());
                }
            }
        }
    }
    cur
}

/// `path` made absolute against the working directory.
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Links followed at most this many times in one walk: Linux's own limit,
/// and above macOS's 32.
const MAX_LINK_HOPS: u32 = 40;

/// One step of a path walk.
enum Step {
    Prefix(OsString),
    Root,
    Up,
    Name(OsString),
}

/// The steps of `path` in order, with `.` dropped.
fn steps(path: &Path) -> Vec<Step> {
    path.components()
        .filter_map(|part| match part {
            Component::Prefix(prefix) => Some(Step::Prefix(prefix.as_os_str().to_owned())),
            Component::RootDir => Some(Step::Root),
            Component::CurDir => None,
            Component::ParentDir => Some(Step::Up),
            Component::Normal(name) => Some(Step::Name(name.to_owned())),
        })
        .collect()
}

/// Whether `path` is `root` or below it, by whole components. Without case on
/// macOS, whose default volumes fold case. An empty `root` holds nothing.
fn is_within(path: &Path, root: &Path) -> bool {
    let mut parts = path.components();
    root.components().next().is_some()
        && root
            .components()
            .all(|want| parts.next().is_some_and(|have| same_name(have, want)))
}

/// Two path components name the same entry.
fn same_name(a: Component<'_>, b: Component<'_>) -> bool {
    if cfg!(target_os = "macos") {
        a.as_os_str().to_string_lossy().to_lowercase()
            == b.as_os_str().to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// The platform default root, computed without being claimed.
fn platform_default_root() -> Result<Utf8PathBuf, ConfigError> {
    let std_base = dirs::data_dir().ok_or(ConfigError::NoPlatformDataDir)?;
    let base =
        Utf8PathBuf::from_path_buf(std_base).map_err(|path| ConfigError::NonUtf8Path { path })?;
    Ok(base.join(with_dev_suffix(HYLLA_APP_ID)))
}

/// Resolve the corpus db: a `storage.db_path` override (verbatim, or the
/// `:memory:` sentinel) wins over the default `hylla.db` under `root`.
fn resolve_corpus_db(
    cascade: &crate::Cascade,
    root: &Utf8Path,
    marked: Option<&MarkedProcess<'_>>,
) -> Result<ResolvedPath, ConfigError> {
    // A blank db path is SQLite's private anonymous temp db (silent
    // zero-persistence), so it is refused; `:memory:` is a distinct, explicit
    // sentinel that survives the blank check untouched.
    if let Some(resolved) = declared_non_blank_path(cascade, DB_PATH_KEY)? {
        let path = Utf8PathBuf::from(resolved.value);
        let provenance = if path.as_str() == MEMORY_SENTINEL {
            PathProvenance::Memory
        } else {
            if let Some(marked) = marked {
                marked.refuse_real(&path, RealDataDirRule::DbPath)?;
            }
            PathProvenance::DbPathOverride(resolved.provenance)
        };
        return Ok(ResolvedPath { path, provenance });
    }
    Ok(ResolvedPath {
        path: root.join(CORPUS_DB_FILE),
        provenance: PathProvenance::UnderRoot,
    })
}

/// The leaf marker a dev build's data root carries.
const DEV_SUFFIX: &str = "-dev";

/// Which build a data root belongs to.
///
/// Read from the root, never from the running binary: a debug CLI pointed at
/// the installed app's root is a stable host, and one pointed at a `-dev` root
/// is a dev host. Anything that must not cross between the two keys on this:
/// only a stable root sends a push link that opens the phone app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataFlavor {
    /// The installed release's root, and any root named without the marker.
    Stable,
    /// A root whose leaf carries the `-dev` marker a debug build appends.
    Dev,
}

impl DataFlavor {
    /// Dev iff the root's leaf ends in the marker [`resolve_data_dirs`] appends
    /// for a debug build — the same constant, so the two cannot disagree.
    #[must_use]
    pub fn of_root(root: &Utf8Path) -> Self {
        match root.file_name() {
            Some(leaf) if leaf.ends_with(DEV_SUFFIX) => Self::Dev,
            _ => Self::Stable,
        }
    }
}

impl DataDirs {
    /// Which build this root belongs to; see [`DataFlavor`].
    #[must_use]
    pub fn flavor(&self) -> DataFlavor {
        DataFlavor::of_root(&self.root.path)
    }
}

/// Append `-dev` to `leaf` in debug builds, leave it unchanged in release —
/// so dev-mode data (repo-cloners) never collides with an installed release.
fn with_dev_suffix(leaf: &str) -> String {
    if cfg!(debug_assertions) {
        format!("{leaf}{DEV_SUFFIX}")
    } else {
        leaf.to_owned()
    }
}

/// Return `base` with [`with_dev_suffix`] applied to its final component.
///
/// A path with no final component (e.g. a bare root `/`) is not a usable
/// data-dir base — that is a loud [`ConfigError::EmptyFedBase`], never a
/// silent fallback.
fn suffix_leaf(base: &Utf8Path) -> Result<Utf8PathBuf, ConfigError> {
    let leaf = base
        .file_name()
        .ok_or_else(|| ConfigError::EmptyFedBase(base.to_owned()))?;
    let suffixed = with_dev_suffix(leaf);
    Ok(match base.parent() {
        Some(parent) => parent.join(suffixed),
        None => Utf8PathBuf::from(suffixed),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cascade;
    use crate::layers::Layer;

    /// Build a cascade from an explicit set of `HYLLA_`-prefixed pairs only
    /// — no real process-env mutation (acceptance (f)).
    fn cascade_from(pairs: &[(&str, &str)]) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        ));
        cascade
    }

    /// The flavor follows the root a host resolved, whatever the binary: a
    /// debug test binary naming the installed app's root is a stable host.
    #[test]
    fn the_flavor_is_read_from_the_root_not_the_binary() {
        let stable = cascade_from(&[(DATA_DIR_VAR, "/Library/io.hylla.app")]);
        let dev = cascade_from(&[(DATA_DIR_VAR, "/Library/io.hylla.app-dev")]);
        assert_eq!(
            resolve_data_dirs(&stable, None).unwrap().flavor(),
            DataFlavor::Stable
        );
        assert_eq!(
            resolve_data_dirs(&dev, None).unwrap().flavor(),
            DataFlavor::Dev
        );
        // A fed base takes the build's own marker, and reads back as that build.
        let fed = resolve_data_dirs(
            &Cascade::new(),
            Some(Utf8Path::new("/Library/io.hylla.app")),
        )
        .unwrap();
        let built = if cfg!(debug_assertions) {
            DataFlavor::Dev
        } else {
            DataFlavor::Stable
        };
        assert_eq!(fed.flavor(), built);
        // Only the leaf counts: a `-dev` parent does not make a stable root dev.
        assert_eq!(
            DataFlavor::of_root(Utf8Path::new("/x-dev/io.hylla.app")),
            DataFlavor::Stable
        );
    }

    /// A child handed [`DATA_DIR_VAR`] resolves the root its parent resolved, verbatim.
    #[test]
    fn the_data_dir_var_is_the_spelling_this_cascade_reads() {
        let cascade = cascade_from(&[(DATA_DIR_VAR, "/parent/resolved/root")]);
        let dirs = resolve_data_dirs(&cascade, None).expect("resolves");
        assert_eq!(dirs.root.path, Utf8PathBuf::from("/parent/resolved/root"));
    }

    /// (a) An injected `HYLLA_DATA_DIR` is the root verbatim, with NO `-dev`
    /// suffix even in a debug build, and carries env provenance.
    #[test]
    fn explicit_data_dir_is_verbatim_never_suffixed() {
        let cascade = cascade_from(&[("HYLLA_DATA_DIR", "/custom/hylla/state")]);
        let dirs = resolve_data_dirs(&cascade, None).expect("resolves");

        assert_eq!(dirs.root.path, Utf8PathBuf::from("/custom/hylla/state"));
        assert_eq!(
            dirs.root.provenance,
            PathProvenance::DataDirKey(Provenance::Env("HYLLA_DATA_DIR".to_owned()))
        );
        // No `-dev` leaf regardless of build profile.
        assert!(!dirs.root.path.as_str().ends_with("-dev"));
        // Files land under the verbatim root.
        assert_eq!(
            dirs.corpus_db.path,
            Utf8PathBuf::from("/custom/hylla/state/hylla.db")
        );
        assert_eq!(dirs.corpus_db.provenance, PathProvenance::UnderRoot);
        assert_eq!(
            dirs.settings_db.path,
            Utf8PathBuf::from("/custom/hylla/state/settings.db")
        );
        assert_eq!(
            dirs.blobs.path,
            Utf8PathBuf::from("/custom/hylla/state/blobs")
        );
    }

    /// A fed_base is IGNORED when an explicit `data_dir` key is present —
    /// the key is strictly more specific.
    #[test]
    fn explicit_data_dir_wins_over_fed_base() {
        let cascade = cascade_from(&[("HYLLA_DATA_DIR", "/explicit")]);
        let dirs = resolve_data_dirs(&cascade, Some(Utf8Path::new("/tauri/base"))).expect("ok");
        assert_eq!(dirs.root.path, Utf8PathBuf::from("/explicit"));
    }

    // Tests below whose subject is the platform path clear BOTH markers under
    // `lock_env`, so they behave identically under nextest (which sets
    // `NEXTEST`) and under a bare `cargo test`. Locals drop in reverse, so the
    // markers restore before the lock releases.

    /// The named var set, no `data_dir`: the platform default is refused with a
    /// typed error naming the exact path it would have opened.
    #[test]
    fn platform_default_is_refused_when_the_test_marker_is_set() {
        let _lock = crate::lock_env();
        let _named = crate::RestoreVar::unset(TEST_NO_REAL_DATA_DIR_VAR);
        let _nextest = crate::RestoreVar::unset(NEXTEST_MARKER_VAR);
        let _set = crate::RestoreVar::set(TEST_NO_REAL_DATA_DIR_VAR, "1");

        let err = resolve_data_dirs(&Cascade::new(), None)
            .expect_err("a test process must never reach the real data dir");

        let ConfigError::RealDataDirRefused {
            path,
            trigger,
            rule,
        } = &err
        else {
            panic!("expected RealDataDirRefused, got {err:?}");
        };
        assert_eq!(*trigger, TEST_NO_REAL_DATA_DIR_VAR);
        assert_eq!(*rule, RealDataDirRule::PlatformDefault);
        assert_eq!(
            path,
            &platform_default_root().expect("platform root computes")
        );
        assert!(err.to_string().contains(path.as_str()), "{err}");
    }

    /// Nextest marks every test process it launches, and that marker alone arms
    /// the refusal: `.config/nextest.toml` has no env table, so the runner's own
    /// variable is the one every nextest run is guaranteed to carry.
    #[test]
    fn platform_default_is_refused_under_the_nextest_marker() {
        let _lock = crate::lock_env();
        let _named = crate::RestoreVar::unset(TEST_NO_REAL_DATA_DIR_VAR);
        let _nextest = crate::RestoreVar::unset(NEXTEST_MARKER_VAR);
        let _set = crate::RestoreVar::set(NEXTEST_MARKER_VAR, "1");

        let err = resolve_data_dirs(&Cascade::new(), None).expect_err("refused");
        assert!(
            matches!(err, ConfigError::RealDataDirRefused { trigger, .. } if trigger == NEXTEST_MARKER_VAR),
            "{err:?}"
        );
    }

    /// Control for the named-root rule: a declared `data_dir` and a fed base
    /// are the two ways a test names its own temp root, and with the marker set
    /// both still resolve while they lie outside every real root. Refusing them
    /// would make the guard unsatisfiable.
    /// Catches: a refusal that fires on any named root, not only a real one.
    #[cfg(unix)]
    #[test]
    fn a_marked_process_naming_an_ordinary_temporary_folder_resolves() {
        let account = made_up_account();
        let _lock = crate::lock_env();
        let _named = crate::RestoreVar::unset(TEST_NO_REAL_DATA_DIR_VAR);
        let _nextest = crate::RestoreVar::unset(NEXTEST_MARKER_VAR);
        let _set = crate::RestoreVar::set(TEST_NO_REAL_DATA_DIR_VAR, "1");

        let ordinary = account.path("ordinary");
        let declared = account
            .resolve(&cascade_from(&[(DATA_DIR_VAR, ordinary.as_str())]), None)
            .expect("declared root resolves");
        assert_eq!(declared.root.path, ordinary);
        let fed_base = account.path("fed").join(HYLLA_APP_ID);
        let fed = account
            .resolve(&Cascade::new(), Some(fed_base.as_path()))
            .expect("fed base resolves");
        assert_eq!(fed.root.provenance, PathProvenance::FedBase);
    }

    /// A made-up account under a temp folder: its home, and its real roots
    /// made on disk so links and other spellings resolve through the file
    /// system. No test of the named-root rule looks at a real home.
    #[cfg(unix)]
    struct MadeUpAccount {
        tmp: tempfile::TempDir,
        home: PathBuf,
        roots: Vec<PathBuf>,
    }

    #[cfg(unix)]
    fn made_up_account() -> MadeUpAccount {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path().join("account");
        let roots = real_roots_under(&home);
        for root in &roots {
            std::fs::create_dir_all(root).expect("made-up root");
        }
        MadeUpAccount { tmp, home, roots }
    }

    #[cfg(unix)]
    impl MadeUpAccount {
        /// `rel` under the temp folder, outside the made-up home.
        fn path(&self, rel: &str) -> Utf8PathBuf {
            utf8(self.tmp.path().join(rel))
        }

        /// The made-up root whose leaf is `leaf`.
        fn root(&self, leaf: &str) -> Utf8PathBuf {
            let root = self
                .roots
                .iter()
                .find(|root| root.file_name().is_some_and(|name| name == leaf))
                .expect("a made-up root with that leaf");
            utf8(root.clone())
        }

        /// The installed app's made-up root.
        fn stable_root(&self) -> Utf8PathBuf {
            self.root(HYLLA_APP_ID)
        }

        /// Resolves against this account's made-up roots only.
        fn resolve(
            &self,
            cascade: &Cascade,
            fed_base: Option<&Utf8Path>,
        ) -> Result<DataDirs, ConfigError> {
            resolve_data_dirs_against(cascade, fed_base, &|| self.roots.clone())
        }

        /// Resolves `named` as `HYLLA_DATA_DIR`.
        fn resolve_named(&self, named: &str) -> Result<DataDirs, ConfigError> {
            self.resolve(&cascade_from(&[(DATA_DIR_VAR, named)]), None)
        }
    }

    #[cfg(unix)]
    fn utf8(path: PathBuf) -> Utf8PathBuf {
        Utf8PathBuf::from_path_buf(path).expect("utf8 temp path")
    }

    /// The rule a refusal names, or `None` when `result` is not a refusal.
    #[cfg(unix)]
    fn refused_by(result: &Result<DataDirs, ConfigError>) -> Option<RealDataDirRule> {
        match result {
            Err(ConfigError::RealDataDirRefused { rule, .. }) => Some(*rule),
            _ => None,
        }
    }

    /// Holds the marker for one test, under the env lock.
    #[cfg(unix)]
    struct Marked {
        _set: crate::RestoreVar,
        _nextest: crate::RestoreVar,
        _named: crate::RestoreVar,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    #[cfg(unix)]
    fn marked() -> Marked {
        let lock = crate::lock_env();
        let named = crate::RestoreVar::unset(TEST_NO_REAL_DATA_DIR_VAR);
        let nextest = crate::RestoreVar::unset(NEXTEST_MARKER_VAR);
        let set = crate::RestoreVar::set(TEST_NO_REAL_DATA_DIR_VAR, "1");
        Marked {
            _set: set,
            _nextest: nextest,
            _named: named,
            _lock: lock,
        }
    }

    /// A marked process naming the real root is refused, by the named-root
    /// rule, and the message says which rule. A fed base that resolves onto a
    /// real root is refused the same way.
    /// Catches: a guard that binds only the platform default.
    #[cfg(unix)]
    #[test]
    fn a_marked_process_naming_the_real_root_is_refused() {
        let account = made_up_account();
        let _marked = marked();
        let real = account.stable_root();

        let err = account.resolve_named(real.as_str()).expect_err("refused");
        let ConfigError::RealDataDirRefused {
            path,
            trigger,
            rule,
        } = &err
        else {
            panic!("expected RealDataDirRefused, got {err:?}");
        };
        assert_eq!(
            (path, *trigger, *rule),
            (&real, TEST_NO_REAL_DATA_DIR_VAR, RealDataDirRule::NamedRoot)
        );
        assert!(
            err.to_string()
                .contains("is the real data folder or inside it"),
            "{err}"
        );

        // The fed leaf takes this build's suffix, which lands on one of the two
        // real roots either way.
        let fed = account.resolve(&Cascade::new(), Some(real.as_path()));
        assert_eq!(refused_by(&fed), Some(RealDataDirRule::FedBase), "{fed:?}");
    }

    /// The `-dev` twin is a real root whatever this build is.
    /// Catches: comparing only this build's flavour of the leaf.
    #[cfg(unix)]
    #[test]
    fn a_marked_process_naming_the_dev_twin_is_refused() {
        let account = made_up_account();
        let _marked = marked();
        let twin = account.root(&format!("{HYLLA_APP_ID}{DEV_SUFFIX}"));
        let result = account.resolve_named(twin.as_str());
        assert_eq!(
            refused_by(&result),
            Some(RealDataDirRule::NamedRoot),
            "{result:?}"
        );
    }

    /// A folder inside a real root, existing or not, is refused.
    /// Catches: refusing only the root itself.
    #[cfg(unix)]
    #[test]
    fn a_marked_process_naming_a_folder_inside_the_real_root_is_refused() {
        let account = made_up_account();
        let _marked = marked();
        let real = account.stable_root();
        std::fs::create_dir_all(real.join("made")).expect("inner folder");
        for inner in [real.join("made"), real.join("not/made/yet")] {
            let result = account.resolve_named(inner.as_str());
            assert_eq!(
                refused_by(&result),
                Some(RealDataDirRule::NamedRoot),
                "{inner}: {result:?}"
            );
        }
    }

    /// A sibling whose name only begins like a real root's leaf is not inside
    /// it: containment is by whole components.
    /// Catches: a string-prefix test, under which `/x/ab` is inside `/x/a`.
    #[cfg(unix)]
    #[test]
    fn a_sibling_whose_name_begins_like_the_real_root_resolves() {
        let account = made_up_account();
        let _marked = marked();
        let base = account.stable_root();
        let base = base.parent().expect("root has a base");
        for leaf in ["io.hylla.apple", "io.hylla.app-devx", "io.hylla.app2"] {
            let sibling = base.join(leaf);
            let dirs = account
                .resolve_named(sibling.as_str())
                .unwrap_or_else(|err| panic!("{sibling}: {err}"));
            assert_eq!(dirs.root.path, sibling);
        }
    }

    /// A link to an ordinary folder, reached after a `..` past a folder not
    /// made yet, resolves: following links does not refuse every link.
    /// Catches: a walk that treats any link as a way into the real root.
    #[cfg(unix)]
    #[test]
    fn a_marked_process_naming_a_link_to_an_ordinary_folder_resolves() {
        let account = made_up_account();
        let _marked = marked();
        let ordinary = account.path("ordinary");
        std::fs::create_dir_all(&ordinary).expect("ordinary folder");
        std::os::unix::fs::symlink(&ordinary, account.path("link-to-ordinary")).expect("link");
        let named = account.path("not-made/../link-to-ordinary/inner");
        let dirs = account
            .resolve_named(named.as_str())
            .unwrap_or_else(|err| panic!("{named}: {err}"));
        assert_eq!(dirs.root.path, named);
    }

    /// Another spelling of the real root is still the real root: a link to
    /// it, a chain of links, a link to a folder not made yet inside it, a
    /// `..` that comes back, a link reached after a `..` past a folder not
    /// made yet, a trailing slash, and on macOS another letter case.
    /// Catches: comparing the strings as given, and resolving links only in
    /// the part of the path that exists.
    #[cfg(unix)]
    #[test]
    fn a_marked_process_reaching_the_real_root_through_a_link_or_dots_is_refused() {
        let account = made_up_account();
        let _marked = marked();
        let real = account.stable_root();
        let base = real.parent().expect("root has a base").to_owned();

        let link = account.path("link-to-root");
        std::os::unix::fs::symlink(&real, &link).expect("link");
        let pending = account.path("link-to-new-folder");
        std::os::unix::fs::symlink(real.join("new-folder"), &pending).expect("link");
        std::os::unix::fs::symlink(&real, base.join("link-in-base")).expect("link");
        // Relative, so the second hop starts at the first link's folder.
        std::os::unix::fs::symlink("link-to-root", account.path("link-to-link")).expect("link");

        let mut spellings = vec![
            link.to_string(),
            link.join("inner").to_string(),
            pending.to_string(),
            base.join("not-made/../link-in-base").to_string(),
            base.join("not-made/../link-in-base/inner").to_string(),
            account.path("not-made/../link-to-link/inner").to_string(),
            base.join("not-made/../io.hylla.app").to_string(),
            real.join("inner/..").to_string(),
            real.join(".").to_string(),
            format!("{real}/"),
            format!(
                "{}/../account/{}",
                account.home.display(),
                real.strip_prefix(&account.home).expect("root under home")
            ),
        ];
        if cfg!(target_os = "macos") {
            spellings.push(base.join("IO.Hylla.App").to_string());
        }
        for spelling in spellings {
            let result = account.resolve_named(&spelling);
            assert_eq!(
                refused_by(&result),
                Some(RealDataDirRule::NamedRoot),
                "{spelling}: {result:?}"
            );
        }
    }

    /// A `storage.db_path` into a real root is refused even when the root
    /// itself is an ordinary temp folder; `:memory:` is never a path.
    /// Catches: guarding the root but not the corpus override.
    #[cfg(unix)]
    #[test]
    fn a_marked_process_with_a_db_path_into_the_real_root_is_refused() {
        let account = made_up_account();
        let _marked = marked();
        let ordinary = account.path("ordinary");
        let into_real = account.stable_root().join("hylla.db");
        let result = account.resolve(
            &cascade_from(&[
                (DATA_DIR_VAR, ordinary.as_str()),
                ("HYLLA_STORAGE__DB_PATH", into_real.as_str()),
            ]),
            None,
        );
        assert_eq!(
            refused_by(&result),
            Some(RealDataDirRule::DbPath),
            "{result:?}"
        );

        let memory = account
            .resolve(
                &cascade_from(&[
                    (DATA_DIR_VAR, ordinary.as_str()),
                    ("HYLLA_STORAGE__DB_PATH", MEMORY_SENTINEL),
                ]),
                None,
            )
            .expect("memory resolves");
        assert_eq!(memory.corpus_db.provenance, PathProvenance::Memory);
    }

    /// The roots built from the account's home stay put when `HOME` moves, and
    /// the roots under the moved `HOME` are kept too. Pure functions only: the
    /// account home is made up and `HOME` points into the same temp folder.
    /// Catches: taking the real root from `HOME`, which a test can change.
    #[cfg(unix)]
    #[test]
    fn a_changed_home_does_not_move_the_real_root() {
        let account = made_up_account();
        let moved = account.tmp.path().join("moved-home");
        let _lock = crate::lock_env();
        let _home = crate::RestoreVar::set("HOME", &moved);
        let _xdg = crate::RestoreVar::unset("XDG_DATA_HOME");

        let roots = real_roots_from(Some(account.home.as_path()), dirs::data_dir());
        let in_account = account.stable_root().join("hylla.db");
        let in_moved = real_roots_under(&moved)[0].join("hylla.db");
        let ordinary = account.tmp.path().join("ordinary");
        assert_eq!(
            (
                reaches_real_root(in_account.as_std_path(), &roots),
                reaches_real_root(&in_moved, &roots),
                reaches_real_root(&ordinary, &roots),
            ),
            (true, true, false)
        );
    }

    /// The public account home is the home the account database's record
    /// holds, so a changed `HOME` (sudo, `env -i`, a caller's own value)
    /// cannot move it. Reads the database only; no variable is changed.
    /// Catches: taking the home from `HOME`.
    #[cfg(unix)]
    #[test]
    fn the_account_home_is_the_one_the_account_database_holds() {
        let record = crate::account_from_passwd().expect("this process's account has a record");
        assert_eq!(
            crate::account_database_home(),
            Some(record.home.into_std_path_buf())
        );
    }

    /// An unmarked process naming the real root resolves it verbatim, as the
    /// app's own children do, and never computes the real roots at all.
    /// Catches: a guard that changes behaviour for an unmarked process.
    #[cfg(unix)]
    #[test]
    fn an_unmarked_process_naming_the_real_root_resolves() {
        let account = made_up_account();
        let _lock = crate::lock_env();
        let _named = crate::RestoreVar::unset(TEST_NO_REAL_DATA_DIR_VAR);
        let _nextest = crate::RestoreVar::unset(NEXTEST_MARKER_VAR);
        let real = account.stable_root();
        let db = real.join("hylla.db");

        let dirs = resolve_data_dirs_against(
            &cascade_from(&[
                (DATA_DIR_VAR, real.as_str()),
                ("HYLLA_STORAGE__DB_PATH", db.as_str()),
            ]),
            None,
            &|| -> Vec<PathBuf> { panic!("an unmarked process computes no real roots") },
        )
        .expect("resolves");
        assert_eq!((dirs.root.path, dirs.corpus_db.path), (real, db));
    }

    /// Control for the refusal: with no marker set the SAME call resolves the
    /// platform default, so the refusal is caused by the marker and nothing else.
    #[test]
    fn platform_default_resolves_when_no_test_marker_is_set() {
        let _lock = crate::lock_env();
        let _named = crate::RestoreVar::unset(TEST_NO_REAL_DATA_DIR_VAR);
        let _nextest = crate::RestoreVar::unset(NEXTEST_MARKER_VAR);
        let Ok(dirs) = resolve_data_dirs(&Cascade::new(), None) else {
            // No platform data dir on this host; the refusal tests above still
            // hold because they compute the same root first.
            return;
        };
        assert_eq!(dirs.root.provenance, PathProvenance::PlatformDefault);
    }

    /// The marker callers outside this module read is the one the data-dir
    /// refusal reads: each marker alone arms it, and neither means none.
    #[test]
    fn the_exported_test_marker_is_each_runner_signal_and_only_those() {
        let _lock = crate::lock_env();
        let _named = crate::RestoreVar::unset(TEST_NO_REAL_DATA_DIR_VAR);
        let _nextest = crate::RestoreVar::unset(NEXTEST_MARKER_VAR);
        let neither = test_process_marker();
        let named = {
            let _set = crate::RestoreVar::set(TEST_NO_REAL_DATA_DIR_VAR, "1");
            test_process_marker()
        };
        let nextest = {
            let _set = crate::RestoreVar::set(NEXTEST_MARKER_VAR, "1");
            test_process_marker()
        };
        assert_eq!(
            (neither, named, nextest),
            (
                None,
                Some(TEST_NO_REAL_DATA_DIR_VAR),
                Some(NEXTEST_MARKER_VAR)
            )
        );
    }

    /// (b) No override + platform default: in a debug build the root leaf is
    /// `io.hylla.app-dev`; in release it is bare `io.hylla.app`.
    #[test]
    fn platform_default_root_leaf_carries_dev_suffix_in_debug() {
        let _lock = crate::lock_env();
        let _named = crate::RestoreVar::unset(TEST_NO_REAL_DATA_DIR_VAR);
        let _nextest = crate::RestoreVar::unset(NEXTEST_MARKER_VAR);
        let cascade = Cascade::new();
        let Ok(dirs) = resolve_data_dirs(&cascade, None) else {
            // No platform data dir available (unusual CI) — the typed error
            // path is exercised by other means; nothing to assert here.
            return;
        };
        assert_eq!(dirs.root.provenance, PathProvenance::PlatformDefault);
        let expected_leaf = with_dev_suffix(HYLLA_APP_ID);
        assert_eq!(dirs.root.path.file_name(), Some(expected_leaf.as_str()));
        if cfg!(debug_assertions) {
            assert_eq!(dirs.root.path.file_name(), Some("io.hylla.app-dev"));
        } else {
            assert_eq!(dirs.root.path.file_name(), Some("io.hylla.app"));
        }
    }

    /// (c) On macOS a fed_base of the platform data folder joined with
    /// [`HYLLA_APP_ID`] resolves to the SAME root as the pure platform default,
    /// so a host that feeds that base and one that feeds none agree.
    #[cfg(target_os = "macos")]
    #[test]
    fn fed_base_matches_platform_computed_root_when_identifier_matches() {
        let _lock = crate::lock_env();
        let _named = crate::RestoreVar::unset(TEST_NO_REAL_DATA_DIR_VAR);
        let _nextest = crate::RestoreVar::unset(NEXTEST_MARKER_VAR);
        let std_base = dirs::data_dir().expect("macOS always has a data dir");
        let base = Utf8PathBuf::from_path_buf(std_base).expect("utf8 home path");
        let fed = base.join(HYLLA_APP_ID); // exactly what Tauri app_data_dir yields

        let via_fed =
            resolve_data_dirs(&Cascade::new(), Some(fed.as_path())).expect("fed resolves");
        let via_platform = resolve_data_dirs(&Cascade::new(), None).expect("platform resolves");

        assert_eq!(via_fed.root.path, via_platform.root.path);
        assert_eq!(via_fed.root.provenance, PathProvenance::FedBase);
        assert_eq!(
            via_platform.root.provenance,
            PathProvenance::PlatformDefault
        );
    }

    /// (d) A `storage.db_path` override sets the corpus db verbatim (with
    /// its provenance) while `settings.db` stays under the resolved root.
    #[test]
    fn db_path_override_moves_corpus_db_only_not_settings() {
        let cascade = cascade_from(&[
            ("HYLLA_DATA_DIR", "/root"),
            ("HYLLA_STORAGE__DB_PATH", "/elsewhere/corpus.sqlite3"),
        ]);
        let dirs = resolve_data_dirs(&cascade, None).expect("ok");

        assert_eq!(
            dirs.corpus_db.path,
            Utf8PathBuf::from("/elsewhere/corpus.sqlite3")
        );
        assert_eq!(
            dirs.corpus_db.provenance,
            PathProvenance::DbPathOverride(Provenance::Env("HYLLA_STORAGE__DB_PATH".to_owned()))
        );
        // settings.db is unaffected by the corpus override.
        assert_eq!(
            dirs.settings_db.path,
            Utf8PathBuf::from("/root/settings.db")
        );
        assert_eq!(dirs.settings_db.provenance, PathProvenance::UnderRoot);
    }

    /// `audit.db` always lands under the resolved root and is NOT moved by a
    /// `storage.db_path` override (that key relocates the corpus db only) — the
    /// audit db is the third, independent database.
    #[test]
    fn audit_db_is_under_root_and_ignores_corpus_db_override() {
        let cascade = cascade_from(&[
            ("HYLLA_DATA_DIR", "/root"),
            ("HYLLA_STORAGE__DB_PATH", "/elsewhere/corpus.sqlite3"),
        ]);
        let dirs = resolve_data_dirs(&cascade, None).expect("ok");
        let audit = dirs.audit_db();
        assert_eq!(audit.path, Utf8PathBuf::from("/root/audit.db"));
        assert_eq!(audit.provenance, PathProvenance::UnderRoot);
        // Distinct file from every sibling db.
        assert_ne!(audit.path, dirs.corpus_db.path);
        assert_ne!(audit.path, dirs.settings_db.path);
    }

    /// `work.db` lands under the root beside `settings.db`/`audit.db`, and a
    /// corpus `storage.db_path` override does not drag it off-root.
    #[test]
    fn work_db_is_under_root_and_ignores_corpus_db_override() {
        let cascade = cascade_from(&[
            ("HYLLA_DATA_DIR", "/root"),
            ("HYLLA_STORAGE__DB_PATH", "/elsewhere/corpus.sqlite3"),
        ]);
        let dirs = resolve_data_dirs(&cascade, None).expect("ok");
        let work = dirs.work_db();
        assert_eq!(work.path, Utf8PathBuf::from("/root/work.db"));
        assert_eq!(work.provenance, PathProvenance::UnderRoot);
        assert_ne!(work.path, dirs.corpus_db.path);
        assert_ne!(work.path, dirs.settings_db.path);
        assert_ne!(work.path, dirs.audit_db().path);
    }

    /// The agent run-tree base lands under the resolved root and is NOT moved
    /// by a `storage.db_path` override — the override relocates the corpus db
    /// only, so the run tree must stay Hylla-owned state beneath the root.
    #[test]
    fn agent_runs_is_under_root_and_ignores_corpus_db_override() {
        let cascade = cascade_from(&[
            ("HYLLA_DATA_DIR", "/root"),
            ("HYLLA_STORAGE__DB_PATH", "/elsewhere/corpus.sqlite3"),
        ]);
        let dirs = resolve_data_dirs(&cascade, None).expect("ok");
        let runs = dirs.agent_runs();
        assert_eq!(runs.path, Utf8PathBuf::from("/root/agent-runs"));
        assert_eq!(runs.provenance, PathProvenance::UnderRoot);
        // Never derived from wherever the corpus happens to live.
        assert!(runs.path.starts_with(&dirs.root.path));
        assert!(!runs.path.starts_with("/elsewhere"));
        assert_ne!(runs.path, dirs.blobs.path);
    }

    /// The GDD write-ahead log lands under the resolved root, never under a
    /// relative path the process's working dir would resolve, and a corpus
    /// override does not move it.
    #[test]
    fn gdd_wal_is_under_root_and_ignores_corpus_db_override() {
        let cascade = cascade_from(&[
            ("HYLLA_DATA_DIR", "/root"),
            ("HYLLA_STORAGE__DB_PATH", "/elsewhere/corpus.sqlite3"),
        ]);
        let wal = resolve_data_dirs(&cascade, None).expect("ok").gdd_wal();
        assert_eq!(
            (wal.path, wal.provenance),
            (
                Utf8PathBuf::from("/root/gdd-wal"),
                PathProvenance::UnderRoot
            )
        );
    }

    /// A test app runs on a fixture root under a fixture or the real HOME; its
    /// shells must run its own init files, never another app's, so the files
    /// live under the root and never under the home directory.
    #[test]
    fn shell_integration_is_under_the_data_root_never_the_home_dir() {
        let fixture = "/fixture/lane/data";
        let cascade = cascade_from(&[
            (DATA_DIR_VAR, fixture),
            ("HYLLA_STORAGE__DB_PATH", "/elsewhere/corpus.sqlite3"),
        ]);
        let dir = resolve_data_dirs(&cascade, None)
            .expect("ok")
            .shell_integration();
        assert_eq!(
            (dir.path.as_str(), dir.provenance),
            (
                "/fixture/lane/data/shell-integration",
                PathProvenance::UnderRoot
            )
        );
        if let Some(home) = dirs::home_dir() {
            assert!(!dir.path.as_std_path().starts_with(&home), "{}", dir.path);
        }
    }

    /// The step-cache root lands under the resolved root and is NOT moved by a
    /// `storage.db_path` override pointing OUTSIDE that root — the override
    /// relocates the corpus db only, so derived Hylla state must not follow it
    /// off-root onto whatever volume the corpus happens to live on.
    #[test]
    fn step_cache_is_under_root_and_ignores_corpus_db_override() {
        let cascade = cascade_from(&[
            ("HYLLA_DATA_DIR", "/root"),
            ("HYLLA_STORAGE__DB_PATH", "/elsewhere/corpus.sqlite3"),
        ]);
        let dirs = resolve_data_dirs(&cascade, None).expect("ok");
        let cache = dirs.step_cache();

        // Under-root, not a pinned literal: WHERE beneath the root is clause
        // 2's business, and pinning it here would collapse the two clauses.
        assert!(
            cache.path.starts_with(&dirs.root.path),
            "step cache {} escaped the resolved root {}",
            cache.path,
            dirs.root.path
        );
        assert_eq!(cache.provenance, PathProvenance::UnderRoot);
        // The corpus override's directory is off-root and must not attract it.
        assert!(
            !cache
                .path
                .starts_with(dirs.corpus_db.path.parent().expect("override has a parent")),
            "step cache {} followed the corpus override off-root",
            cache.path
        );
    }

    /// Guard: the step cache is a SIBLING of the agent run tree, never equal to
    /// it and never nested inside it — run-tree cleanup is free to delete its
    /// whole subtree, and a cache that survives its run must be out of reach.
    #[test]
    fn step_cache_is_not_inside_the_agent_run_tree() {
        let cascade = cascade_from(&[("HYLLA_DATA_DIR", "/root")]);
        let dirs = resolve_data_dirs(&cascade, None).expect("ok");
        let cache = dirs.step_cache();
        let runs = dirs.agent_runs();

        assert_ne!(cache.path, runs.path);
        assert!(
            !cache.path.starts_with(&runs.path),
            "step cache {} is inside the run tree {} and would be GC'd with it",
            cache.path,
            runs.path
        );
    }

    /// The `:memory:` sentinel is preserved verbatim as the corpus db with
    /// [`PathProvenance::Memory`]; settings still land on disk under root.
    #[test]
    fn memory_sentinel_is_preserved_verbatim() {
        let cascade = cascade_from(&[
            ("HYLLA_DATA_DIR", "/root"),
            ("HYLLA_STORAGE__DB_PATH", ":memory:"),
        ]);
        let dirs = resolve_data_dirs(&cascade, None).expect("ok");

        assert_eq!(dirs.corpus_db.path, Utf8PathBuf::from(":memory:"));
        assert_eq!(dirs.corpus_db.provenance, PathProvenance::Memory);
        assert_eq!(
            dirs.settings_db.path,
            Utf8PathBuf::from("/root/settings.db")
        );
    }

    /// fed_base leaf gets the `-dev` suffix in debug builds (and no suffix
    /// in release), while its parent is preserved.
    #[test]
    fn fed_base_leaf_is_dev_suffixed_in_debug() {
        let dirs = resolve_data_dirs(&Cascade::new(), Some(Utf8Path::new("/data/io.hylla.app")))
            .expect("ok");
        assert_eq!(dirs.root.provenance, PathProvenance::FedBase);
        if cfg!(debug_assertions) {
            assert_eq!(dirs.root.path, Utf8PathBuf::from("/data/io.hylla.app-dev"));
        } else {
            assert_eq!(dirs.root.path, Utf8PathBuf::from("/data/io.hylla.app"));
        }
    }

    /// (e) A present-but-malformed `data_dir` (non-string) surfaces loudly
    /// as a typed `ConfigError::Deserialize`, never a silent platform
    /// fallback.
    #[test]
    fn malformed_data_dir_value_is_a_loud_typed_error() {
        // `42` infers to an integer via `infer_value`; deserializing into
        // String fails loudly rather than being ignored.
        let cascade = cascade_from(&[("HYLLA_DATA_DIR", "42")]);
        let err = resolve_data_dirs(&cascade, None).unwrap_err();
        assert!(matches!(err, ConfigError::Deserialize { key, .. } if key == "data_dir"));
    }

    /// A bare-root fed_base with no final component is a loud typed error.
    #[test]
    fn empty_fed_base_leaf_is_a_loud_typed_error() {
        let err = resolve_data_dirs(&Cascade::new(), Some(Utf8Path::new("/"))).unwrap_err();
        assert!(matches!(err, ConfigError::EmptyFedBase(_)));
    }

    /// An empty `HYLLA_DATA_DIR` is a loud `EmptyPathValue`, never a verbatim
    /// cwd-relative root under FALSE `DataDirKey` provenance.
    #[test]
    fn empty_data_dir_value_is_a_loud_typed_error() {
        let cascade = cascade_from(&[("HYLLA_DATA_DIR", "")]);
        let err = resolve_data_dirs(&cascade, None).unwrap_err();
        assert!(matches!(err, ConfigError::EmptyPathValue { key } if key == "data_dir"));
    }

    /// A whitespace-only `HYLLA_DATA_DIR` is rejected the same way (a trimmed
    /// empty string is still zero-persistence).
    #[test]
    fn whitespace_only_data_dir_value_is_a_loud_typed_error() {
        let cascade = cascade_from(&[("HYLLA_DATA_DIR", "   ")]);
        let err = resolve_data_dirs(&cascade, None).unwrap_err();
        assert!(matches!(err, ConfigError::EmptyPathValue { key } if key == "data_dir"));
    }

    /// An empty `storage.db_path` is a loud `EmptyPathValue`, never a silent
    /// SQLite private anonymous temp db (zero persistence).
    #[test]
    fn empty_db_path_value_is_a_loud_typed_error() {
        let cascade = cascade_from(&[("HYLLA_DATA_DIR", "/root"), ("HYLLA_STORAGE__DB_PATH", "")]);
        let err = resolve_data_dirs(&cascade, None).unwrap_err();
        assert!(matches!(err, ConfigError::EmptyPathValue { key } if key == "storage.db_path"));
    }

    /// A whitespace-only `storage.db_path` is rejected identically.
    #[test]
    fn whitespace_only_db_path_value_is_a_loud_typed_error() {
        let cascade = cascade_from(&[
            ("HYLLA_DATA_DIR", "/root"),
            ("HYLLA_STORAGE__DB_PATH", "\t "),
        ]);
        let err = resolve_data_dirs(&cascade, None).unwrap_err();
        assert!(matches!(err, ConfigError::EmptyPathValue { key } if key == "storage.db_path"));
    }

    /// It fails when a given root's paths drift from the ones the cascade resolves for the same
    /// root, or the root claims a provenance it did not have.
    #[test]
    fn a_given_root_holds_the_paths_the_cascade_gives_that_root() {
        let root = "/hylla-given/io.hylla.app-dev";
        let resolved = resolve_data_dirs(&cascade_from(&[(DATA_DIR_VAR, root)]), None)
            .expect("a named root resolves");
        let given = DataDirs::under_root(Path::new(root)).expect("an absolute root is taken");
        assert_eq!(given.root.path, resolved.root.path);
        assert_eq!(given.root.provenance, PathProvenance::GivenRoot);
        assert_eq!(given.corpus_db, resolved.corpus_db);
        assert_eq!(given.settings_db, resolved.settings_db);
        assert_eq!(given.blobs, resolved.blobs);
        assert_eq!(
            given.terminal_sessions_socket(),
            resolved.terminal_sessions_socket()
        );
        assert_eq!(given.flavor(), DataFlavor::Dev);
    }

    /// It fails when a relative, bare or non-UTF-8 root is taken.
    #[test]
    fn a_given_root_that_names_no_absolute_folder_is_refused() {
        assert!(matches!(
            DataDirs::under_root(Path::new("relative/root")),
            Err(GivenRootError::NotAbsolute(_))
        ));
        assert!(matches!(
            DataDirs::under_root(Path::new("/")),
            Err(GivenRootError::NoFolderName(_))
        ));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let bytes = std::ffi::OsStr::from_bytes(b"/hylla-\xff-root");
            assert!(matches!(
                DataDirs::under_root(Path::new(bytes)),
                Err(GivenRootError::NotUtf8(_))
            ));
        }
    }

    /// It fails when a socket's root is not the folder it sits in, or a path that is not the
    /// terminal service socket gives a root.
    #[test]
    fn a_socket_gives_the_root_it_sits_in() {
        let root = Path::new("/hylla-given/io.hylla.app");
        let from_socket =
            DataDirs::of_terminal_sessions_socket(&root.join(TERMINAL_SESSIONS_SOCKET))
                .expect("the socket's folder is a root");
        assert_eq!(
            from_socket,
            DataDirs::under_root(root).expect("an absolute root is taken")
        );
        for not_it in ["/hylla-given/io.hylla.app/other.sock", "/", ""] {
            assert!(
                matches!(
                    DataDirs::of_terminal_sessions_socket(Path::new(not_it)),
                    Err(GivenRootError::NotTheSocket(_))
                ),
                "{not_it}"
            );
        }
        assert!(matches!(
            DataDirs::of_terminal_sessions_socket(Path::new(TERMINAL_SESSIONS_SOCKET)),
            Err(GivenRootError::NotAbsolute(_))
        ));
    }

    /// It fails when a marked test process is given a real data root, or a folder inside one,
    /// or when it is refused a root of its own.
    #[cfg(unix)]
    #[test]
    fn a_marked_process_given_a_real_root_is_refused() {
        let account = made_up_account();
        let _marked = marked();
        let real = account.stable_root();
        let real_roots = || account.roots.clone();
        for given in [real.clone(), real.join("inner")] {
            assert_eq!(
                under_root_against(given.as_std_path(), &real_roots),
                Err(GivenRootError::RealDataDirRefused {
                    root: given.clone(),
                    trigger: TEST_NO_REAL_DATA_DIR_VAR,
                }),
                "{given}"
            );
        }
        let own = account.path("own-root");
        assert!(under_root_against(own.as_std_path(), &real_roots).is_ok());
    }

    /// It fails when a process with no test marker is refused the root it was given.
    #[cfg(unix)]
    #[test]
    fn an_unmarked_process_takes_the_root_it_was_given() {
        let account = made_up_account();
        let _lock = crate::lock_env();
        let _named = crate::RestoreVar::unset(TEST_NO_REAL_DATA_DIR_VAR);
        let _nextest = crate::RestoreVar::unset(NEXTEST_MARKER_VAR);
        let real = account.stable_root();
        let given = under_root_against(real.as_std_path(), &|| account.roots.clone())
            .expect("an unmarked process takes its root");
        assert_eq!(given.root.path, real);
    }
}
