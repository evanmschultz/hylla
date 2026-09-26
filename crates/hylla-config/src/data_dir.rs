//! Data-directory resolution — the SOLE authority for where Hylla's on-disk
//! state lives (INV-010).
//!
//! Kills the legacy cwd-relative `.hylla/db.sqlite3` default and Tauri's
//! zero-persistence in-memory open: every db/blob path in the workspace
//! resolves HERE, through the same fail-loud, provenance-tracked
//! [`crate::Cascade`] that owns env/config reads.
//!
//! Precedence for the root directory (most specific first):
//!
//! 1. Cascade key `data_dir` (= `HYLLA_DATA_DIR` env / `data_dir` TOML, via
//!    the standard [`crate::layers`] translation) — used **verbatim**, no
//!    `-dev` suffix ever. This is the portable-mode / explicit escape hatch;
//!    an operator who names a directory means exactly that directory.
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
/// (`HYLLA_DATA_DIR` env / `data_dir` TOML).
const DATA_DIR_KEY: &str = "data_dir";

/// The environment spelling of [`DATA_DIR_KEY`]. Named so a process handing its OWN resolved
/// root to a child it spawns writes the one variable this cascade reads, never a copy of it.
pub const DATA_DIR_VAR: &str = "HYLLA_DATA_DIR";

/// The cascade key holding a most-specific corpus-db path override.
const DB_PATH_KEY: &str = "storage.db_path";

/// The `:memory:` in-process sentinel — an ephemeral libsql db, never a
/// filesystem path; passed through unchanged.
const MEMORY_SENTINEL: &str = ":memory:";

/// The cascade key holding the lagom policy-asset root: the `policy_root` field
/// of the `lagom` settings.db row ([`crate::LAGOM_ROW`]).
///
/// Deliberately NOT under [`DataDirs::root`]: policy assets are DECLARED
/// inputs, not Hylla-owned state, so there is no default to place there.
pub const POLICY_ROOT_KEY: &str = "lagom.policy_root";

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
    /// Lagom policy-asset root: the cascade [`POLICY_ROOT_KEY`], verbatim.
    /// Inner = the layer that supplied the key. The ONLY provenance this
    /// root can carry — an undeclared policy root has no path at all.
    PolicyRootKey(Provenance),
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

    /// The desktop app's hand-edited declaration file
    /// (`desktop-settings.toml` under [`DataDirs::root`]).
    ///
    /// A launch from Finder or Spotlight inherits no shell environment, so a
    /// declaration the desktop needs has to live where the app can find it
    /// without one. Derived from the root, so a dogfood root and its `-dev`
    /// sibling each read their own file.
    ///
    /// A method rather than a struct field for the additive reason spelled out
    /// on [`DataDirs::audit_db`].
    pub fn desktop_settings(&self) -> ResolvedPath {
        ResolvedPath {
            path: self.root.path.join("desktop-settings.toml"),
            provenance: PathProvenance::UnderRoot,
        }
    }

    /// Base dir the per-agent isolated run directories are created under
    /// (`agent-runs/` beneath [`DataDirs::root`]).
    ///
    /// Hylla-owned short-lived scratch state, NOT a user declaration — so it
    /// has a default under the root, unlike [`resolve_policy_root`]. Derived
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
    /// under the root, unlike [`resolve_policy_root`]. Derived from the root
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
    /// default under the root, unlike [`resolve_policy_root`]. Derived from the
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

/// Resolve the lagom policy-asset root from the cascade.
///
/// A FREE FUNCTION rather than a [`DataDirs`] field for the reason spelled
/// out on [`DataDirs::audit_db`]: additive, so no literal `DataDirs { .. }`
/// construction in the workspace churns.
///
/// Undeclared = [`ConfigError::MissingPolicyRoot`], NEVER a guessed path.
/// Hylla chooses no location the user did not declare, and a plausible
/// default under [`DataDirs::root`] would be exactly the hardcode this
/// function exists to refuse.
///
/// An environment declaration is REFUSED ([`ConfigError::PolicyRootFromEnv`]):
/// the root is an ordinary setting (DL-390 item 5).
pub fn resolve_policy_root(cascade: &crate::Cascade) -> Result<ResolvedPath, ConfigError> {
    let Some(resolved) = cascade.resolve_optional::<String>(POLICY_ROOT_KEY)? else {
        return Err(ConfigError::MissingPolicyRoot {
            key: POLICY_ROOT_KEY.to_owned(),
        });
    };
    if let Provenance::Env(var) = resolved.provenance {
        return Err(ConfigError::PolicyRootFromEnv { var });
    }
    // Empty = cwd-relative asset loads under FALSE declared provenance.
    if resolved.value.trim().is_empty() {
        return Err(ConfigError::EmptyPathValue {
            key: POLICY_ROOT_KEY.to_owned(),
        });
    }
    let path = Utf8PathBuf::from(resolved.value);
    if path.is_relative() {
        return Err(ConfigError::RelativePolicyRoot { path });
    }
    Ok(ResolvedPath {
        path,
        provenance: PathProvenance::PolicyRootKey(resolved.provenance),
    })
}

/// [`resolve_policy_root`] over `cascade`, falling back to the stored `lagom`
/// row when no layer of the cascade declares the root.
///
/// For a host whose cascade carries no settings.db component layer: the row
/// then sits exactly where that layer would put it — above nothing but the
/// shipped definitions, below a file.
///
/// # Errors
/// As [`resolve_policy_root`], plus [`ConfigError::InvalidSettingsRow`] for a
/// malformed row.
pub fn resolve_declared_policy_root(
    cascade: &crate::Cascade,
    row: Option<&serde_json::Value>,
) -> Result<ResolvedPath, ConfigError> {
    match (resolve_policy_root(cascade), row) {
        (Err(ConfigError::MissingPolicyRoot { .. }), Some(row)) => {
            let mut stored = crate::Cascade::new();
            stored.push(crate::component_layer([(
                crate::LAGOM_ROW.to_owned(),
                row.clone(),
            )])?);
            resolve_policy_root(&stored)
        }
        (resolved, _) => resolved,
    }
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
    if let Some(resolved) = cascade.resolve_optional::<String>(DB_PATH_KEY)? {
        // Empty/whitespace-only db path = SQLite private anonymous temp db
        // (silent zero-persistence); reject loudly. `:memory:` is a distinct,
        // explicit sentinel that survives the trim check untouched.
        if resolved.value.trim().is_empty() {
            return Err(ConfigError::EmptyPathValue {
                key: DB_PATH_KEY.to_owned(),
            });
        }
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

    /// A cascade holding only the stored `lagom` row.
    fn row_cascade(row: serde_json::Value) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(
            crate::component_layer([(crate::LAGOM_ROW.to_owned(), row)]).expect("row projects"),
        );
        cascade
    }

    /// (1) A stored row resolves to exactly its path, naming the row.
    #[test]
    fn declared_policy_root_resolves_verbatim_with_row_provenance() {
        let cascade = row_cascade(serde_json::json!({"policy_root": "/declared/packaging/lagom"}));

        let resolved = resolve_policy_root(&cascade).expect("declared row resolves");

        assert_eq!(
            resolved.path,
            Utf8PathBuf::from("/declared/packaging/lagom")
        );
        assert_eq!(
            resolved.provenance,
            PathProvenance::PolicyRootKey(Provenance::Settings(crate::LAGOM_ROW.to_owned()))
        );
    }

    /// DL-390 item 5: the environment is refused, naming the variable, even
    /// with a valid absolute path — and the SAME path from a row is the control
    /// that resolves.
    #[test]
    fn an_environment_policy_root_is_refused_naming_the_variable() {
        let cascade = cascade_from(&[("HYLLA_LAGOM__POLICY_ROOT", "/declared/packaging/lagom")]);

        let err = resolve_policy_root(&cascade).expect_err("env must not resolve");

        assert!(
            matches!(&err, ConfigError::PolicyRootFromEnv { var } if var == "HYLLA_LAGOM__POLICY_ROOT"),
            "{err:?}"
        );
        assert!(
            err.to_string().contains("hylla settings set lagom"),
            "{err}"
        );
    }

    /// A relative root would load assets from whatever cwd the process has.
    #[test]
    fn a_relative_policy_root_is_refused() {
        let err = resolve_policy_root(&row_cascade(
            serde_json::json!({"policy_root": "packaging/lagom"}),
        ))
        .expect_err("relative must not resolve");
        assert!(
            matches!(&err, ConfigError::RelativePolicyRoot { path } if path == "packaging/lagom"),
            "{err:?}"
        );
    }

    /// The row fallback: taken only when no cascade layer declares the root,
    /// losing to a file, and never rescuing an env declaration.
    #[test]
    fn the_row_fallback_fills_only_an_undeclared_root() {
        let row = serde_json::json!({"policy_root": "/from/row"});
        let silent = cascade_from(&[("HYLLA_DATA_DIR", "/x")]);
        assert_eq!(
            resolve_declared_policy_root(&silent, Some(&row))
                .expect("row fills the gap")
                .path,
            Utf8PathBuf::from("/from/row")
        );
        assert!(matches!(
            resolve_declared_policy_root(&silent, None),
            Err(ConfigError::MissingPolicyRoot { .. })
        ));

        let dir = tempfile::tempdir().expect("tempdir");
        let file = Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).expect("utf8");
        std::fs::write(&file, "[lagom]\npolicy_root = \"/from/file\"\n").expect("write");
        let mut filed = Cascade::new();
        filed.push(Layer::from_file(&file).expect("file layer"));
        assert_eq!(
            resolve_declared_policy_root(&filed, Some(&row))
                .expect("file resolves")
                .path,
            Utf8PathBuf::from("/from/file")
        );

        let env = cascade_from(&[("HYLLA_LAGOM__POLICY_ROOT", "/from/env")]);
        assert!(matches!(
            resolve_declared_policy_root(&env, Some(&row)),
            Err(ConfigError::PolicyRootFromEnv { .. })
        ));
    }

    /// (2) Control for the clause above: the SAME cascade shape with the key
    /// omitted returns a typed error naming the key, and NO path — in
    /// particular nothing under a data root the cascade also declares.
    #[test]
    fn undeclared_policy_root_is_a_typed_error_naming_the_key_never_a_path() {
        let cascade = cascade_from(&[("HYLLA_DATA_DIR", "/custom/hylla/state")]);

        let err = resolve_policy_root(&cascade).expect_err("undeclared must not resolve");

        assert!(
            matches!(&err, ConfigError::MissingPolicyRoot { key } if key == POLICY_ROOT_KEY),
            "expected MissingPolicyRoot naming {POLICY_ROOT_KEY}, got {err:?}"
        );
        // The declared data root is genuinely resolvable, so a fallback under
        // it was AVAILABLE and still must not have been taken.
        let dirs = resolve_data_dirs(&cascade, None).expect("data root resolves");
        assert_eq!(dirs.root.path, Utf8PathBuf::from("/custom/hylla/state"));
    }

    /// Guard: a declared-but-empty policy root would load assets
    /// cwd-relative under FALSE declared provenance.
    #[test]
    fn empty_policy_root_value_is_rejected_rather_than_used_verbatim() {
        let cascade = row_cascade(serde_json::json!({"policy_root": "   "}));

        let err = resolve_policy_root(&cascade).expect_err("empty must not resolve");

        assert!(
            matches!(&err, ConfigError::EmptyPathValue { key } if key == POLICY_ROOT_KEY),
            "expected EmptyPathValue naming {POLICY_ROOT_KEY}, got {err:?}"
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

    #[test]
    fn desktop_settings_is_under_root_and_ignores_corpus_db_override() {
        let cascade = cascade_from(&[
            ("HYLLA_DATA_DIR", "/root"),
            ("HYLLA_STORAGE__DB_PATH", "/elsewhere/corpus.sqlite3"),
        ]);
        let file = resolve_data_dirs(&cascade, None)
            .expect("ok")
            .desktop_settings();
        assert_eq!(
            (file.path, file.provenance),
            (
                Utf8PathBuf::from("/root/desktop-settings.toml"),
                PathProvenance::UnderRoot
            )
        );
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
}
