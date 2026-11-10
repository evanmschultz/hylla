//! Data-directory resolution — the SOLE authority for where Hylla's on-disk
//! state lives (INV-010).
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

use camino::{Utf8Path, Utf8PathBuf};

use crate::ConfigError;
use crate::provenance::Provenance;

/// The platform application identifier — MUST match the Tauri bundle
/// `identifier` in `app/src-tauri/tauri.conf.json` so a Tauri-fed
/// `app_data_dir` and the platform-computed default resolve to the same
/// root when no explicit override is present.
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

/// The fully-resolved set of Hylla data paths (INV-010), each carrying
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
    /// db, distinct from the corpus `hylla.db` and `settings.db` (INV-213:
    /// per-agent tool-call audit stream, never the corpus; INV-214: its own
    /// settable retention window). Always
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

    /// Root of workflow command-step output (`command-output/` beneath
    /// [`DataDirs::root`]): each command run's whole stdout and stderr.
    ///
    /// A sibling of [`DataDirs::agent_runs`], never inside it, because run-tree
    /// cleanup deletes whole subtrees and a step's stored output outlives its
    /// run. Derived from the root, so a corpus `storage.db_path` override does
    /// not move it.
    pub fn command_output(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("command-output"),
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
}

/// The file name of [`DataDirs::terminal_sessions_socket`] beneath a root.
pub const TERMINAL_SESSIONS_SOCKET: &str = "sessions.sock";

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
    let root = resolve_root(cascade, fed_base)?;
    let corpus_db = resolve_corpus_db(cascade, &root.path)?;
    let settings_db = ResolvedPath {
        path: root.path.join("settings.db"),
        provenance: PathProvenance::UnderRoot,
    };
    let blobs = ResolvedPath {
        path: root.path.join("blobs"),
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
        return Ok(ResolvedPath {
            path: Utf8PathBuf::from(resolved.value),
            provenance: PathProvenance::DataDirKey(resolved.provenance),
        });
    }

    // 2. Tauri-fed base, with a `-dev` leaf suffix in debug builds.
    if let Some(base) = fed_base {
        return Ok(ResolvedPath {
            path: suffix_leaf(base)?,
            provenance: PathProvenance::FedBase,
        });
    }

    // 3. Platform default `dirs::data_dir()/io.hylla.app`, `-dev` leaf in debug.
    let path = platform_default_root()?;
    if let Some(trigger) = real_data_dir_trigger() {
        return Err(ConfigError::RealDataDirRefused { path, trigger });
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
) -> Result<ResolvedPath, ConfigError> {
    // A blank db path is SQLite's private anonymous temp db (silent
    // zero-persistence), so it is refused; `:memory:` is a distinct, explicit
    // sentinel that survives the blank check untouched.
    if let Some(resolved) = declared_non_blank_path(cascade, DB_PATH_KEY)? {
        let provenance = if resolved.value == MEMORY_SENTINEL {
            PathProvenance::Memory
        } else {
            PathProvenance::DbPathOverride(resolved.provenance)
        };
        return Ok(ResolvedPath {
            path: Utf8PathBuf::from(resolved.value),
            provenance,
        });
    }
    Ok(ResolvedPath {
        path: root.join("hylla.db"),
        provenance: PathProvenance::UnderRoot,
    })
}

/// The leaf marker a dev build's data root carries.
const DEV_SUFFIX: &str = "-dev";

/// Which build a data root belongs to.
///
/// Read from the root, never from the running binary: a debug CLI pointed at
/// the installed app's root is a stable host, and one pointed at a `-dev` root
/// is a dev host. Anything that must not cross between the two — a push link
/// that opens the stable or the dev phone app — keys on this.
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

        let ConfigError::RealDataDirRefused { path, trigger } = &err else {
            panic!("expected RealDataDirRefused, got {err:?}");
        };
        assert_eq!(*trigger, TEST_NO_REAL_DATA_DIR_VAR);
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

    /// Guard: the refusal binds ONLY the platform fallback. A declared
    /// `data_dir` and a fed base are the two ways a test names its own temp
    /// root, and refusing either would make the guard unsatisfiable.
    #[test]
    fn declared_root_and_fed_base_still_resolve_with_the_marker_set() {
        let _lock = crate::lock_env();
        let _named = crate::RestoreVar::unset(TEST_NO_REAL_DATA_DIR_VAR);
        let _nextest = crate::RestoreVar::unset(NEXTEST_MARKER_VAR);
        let _set = crate::RestoreVar::set(TEST_NO_REAL_DATA_DIR_VAR, "1");

        let declared = resolve_data_dirs(&cascade_from(&[("HYLLA_DATA_DIR", "/tmp/t")]), None)
            .expect("declared root resolves");
        assert_eq!(declared.root.path, Utf8PathBuf::from("/tmp/t"));
        let fed = resolve_data_dirs(&Cascade::new(), Some(Utf8Path::new("/tmp/fed")))
            .expect("fed base resolves");
        assert_eq!(fed.root.provenance, PathProvenance::FedBase);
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

    /// (c) On macOS a fed_base equal to the platform-computed `app_data_dir`
    /// resolves to the SAME root as the pure platform default — proving the
    /// Tauri edge and the CLI agree when the bundle identifier matches.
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

    /// Command output lands under the resolved root, is not moved by a corpus
    /// `storage.db_path` override, and sits outside the agent run tree, whose
    /// cleanup deletes whole subtrees.
    #[test]
    fn command_output_is_under_root_outside_the_run_tree_and_ignores_corpus_override() {
        let cascade = cascade_from(&[
            ("HYLLA_DATA_DIR", "/root"),
            ("HYLLA_STORAGE__DB_PATH", "/elsewhere/corpus.sqlite3"),
        ]);
        let dirs = resolve_data_dirs(&cascade, None).expect("ok");
        let out = dirs.command_output();
        assert!(out.path.starts_with(&dirs.root.path), "{}", out.path);
        assert_eq!(out.provenance, PathProvenance::UnderRoot);
        assert!(
            !out.path
                .starts_with(dirs.corpus_db.path.parent().expect("override has a parent")),
            "{}",
            out.path
        );
        let runs = dirs.agent_runs();
        assert!(!out.path.starts_with(&runs.path), "{}", out.path);
        assert_ne!(out.path, dirs.step_cache().path);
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
}
