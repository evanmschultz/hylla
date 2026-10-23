//! Per-run isolated directory layout + seed-before-spawn type-state guarantee (unit H2).
//!
//! INV-200: thinking/summary harnesses run HEADLESS in ISOLATED per-run dirs — zero
//! parent-config inheritance (defeats omp `~/.claude`+`~/.codex` MCP auto-inherit). `RunDir`
//! owns the on-disk layout under a CALLER-supplied `base` (this module reads no `std::env` —
//! `hylla-config` is the sole env authority; the harness caller resolves+injects `base`).
//! `seed()` creates and fsyncs every layout path, THEN returns `SeededRunDir` — the only type
//! a `SpawnSpec` can be built from (type-state: `RunDir` has no such constructor, so spawning
//! against an unseeded/partially-written tree is a compile error, not a runtime check).

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::ErrorKind;
use thiserror::Error;

/// Caller-supplied run identifier (UUID string, workflow `step_key`, etc.). Opaque path
/// segment to this module — minting/uniqueness is the caller's (lagom mint lifecycle) job.
pub type RunId = String;

/// Typed seed/GC failures — one variant per fallible fs op so callers branch on kind instead
/// of string-matching (HYLLA.md §8).
#[derive(Debug, Error)]
pub enum RunDirError {
    #[error("create dir {path}: {source}")]
    CreateDir {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The run root already exists — a run with this `run_id` was already seeded.
    /// Fail-loud: reusing the tree would share stale per-harness configs and a
    /// prior transcript (corrupting the audit trail), never the "clean isolated"
    /// guarantee the run dir promises.
    #[error("run dir already exists at {path}: refusing to reuse a dirty run tree")]
    RunDirExists { path: Utf8PathBuf },
    /// [`RunDir::reopen`] found no seeded tree: the root or one of its layout dirs is
    /// not a directory.
    #[error("no seeded run dir at {path} to reopen")]
    RunDirMissing { path: Utf8PathBuf },
    #[error("create transcript file {path}: {source}")]
    CreateTranscript {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("fsync {path}: {source}")]
    Fsync {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("remove run tree {path}: {source}")]
    Remove {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Unseeded per-run directory layout — paths only, nothing on disk yet.
///
/// Layout: `<base>/runs/<run_id>/{workspace/, claude/, codex-home/, omp-profile/, lagom/,
/// transcript.ndjson}` (workspace = harness cwd; claude/codex-home/omp-profile = per-harness
/// generated config dirs, INV-200 isolation matrix; lagom = mint-record scratch; transcript
/// = raw NDJSON, verbatim received lines).
#[derive(Debug, Clone)]
pub struct RunDir {
    root: Utf8PathBuf,
    run_id: RunId,
}

impl RunDir {
    /// Compute the layout under `base` (already-resolved absolute path — no env reads here).
    pub fn new(base: impl AsRef<Utf8Path>, run_id: impl Into<RunId>) -> Self {
        let run_id = run_id.into();
        let root = base.as_ref().join("runs").join(&run_id);
        Self { root, run_id }
    }

    /// Run identifier this layout was built for.
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// `<base>/runs/<run_id>` — parent of every other path below.
    pub fn root(&self) -> &Utf8Path {
        &self.root
    }

    /// Harness working directory (spawn `cwd`; omp Isolated tier layers generated `.claude/`
    /// + `.mcp.json` here via dir inheritance, INV-200).
    pub fn workspace(&self) -> Utf8PathBuf {
        self.root.join("workspace")
    }

    /// Generated `--settings`/`--mcp-config` targets for claude Isolated-tier spawns.
    pub fn claude(&self) -> Utf8PathBuf {
        self.root.join("claude")
    }

    /// `CODEX_HOME` target — generated `config.toml` + `AGENTS.md` for codex Isolated tier.
    pub fn codex_home(&self) -> Utf8PathBuf {
        self.root.join("codex-home")
    }

    /// `OMP_PROFILE` target for omp Isolated tier.
    pub fn omp_profile(&self) -> Utf8PathBuf {
        self.root.join("omp-profile")
    }

    /// lagom MintRecord scratch dir (gate seam, unit H-lagom).
    pub fn lagom(&self) -> Utf8PathBuf {
        self.root.join("lagom")
    }

    /// Raw NDJSON transcript — every received line appended verbatim (audit trail).
    pub fn transcript(&self) -> Utf8PathBuf {
        self.root.join("transcript.ndjson")
    }

    /// All directories the layout creates, in creation order.
    fn dirs(&self) -> [Utf8PathBuf; 5] {
        [
            self.workspace(),
            self.claude(),
            self.codex_home(),
            self.omp_profile(),
            self.lagom(),
        ]
    }

    /// Create + fsync every layout path (dirs, then the empty transcript file, then the run
    /// root itself) and return `SeededRunDir` — the type-state proof a `SpawnSpec` requires.
    /// Completes fully (durable on disk) BEFORE any spawn-spec construction is reachable.
    pub async fn seed(self) -> Result<SeededRunDir, RunDirError> {
        // Exclusively CLAIM the run root before writing anything under it. The
        // parent `<base>/runs` is shared across runs (create_dir_all), but the
        // root `<base>/runs/<run_id>` must be freshly created — an existing root
        // means this run_id was already seeded, so we fail loud (RunDirExists)
        // instead of silently sharing a dirty tree.
        if let Some(parent) = self.root.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|source| RunDirError::CreateDir {
                    path: parent.to_path_buf(),
                    source,
                })?;
        }
        match tokio::fs::create_dir(&self.root).await {
            Ok(()) => {}
            Err(source) if source.kind() == ErrorKind::AlreadyExists => {
                return Err(RunDirError::RunDirExists {
                    path: self.root.clone(),
                });
            }
            Err(source) => {
                return Err(RunDirError::CreateDir {
                    path: self.root.clone(),
                    source,
                });
            }
        }
        for dir in self.dirs() {
            tokio::fs::create_dir_all(&dir)
                .await
                .map_err(|source| RunDirError::CreateDir {
                    path: dir.clone(),
                    source,
                })?;
            fsync_dir(&dir)?;
        }
        let transcript = self.transcript();
        // `create_new` (O_EXCL): the root was just exclusively created, so the
        // transcript cannot preexist — asserting it fail-loud closes the last
        // dirty-reuse vector (never append onto a stale audit trail).
        let file = tokio::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&transcript)
            .await
            .map_err(|source| RunDirError::CreateTranscript {
                path: transcript.clone(),
                source,
            })?;
        file.sync_all().await.map_err(|source| RunDirError::Fsync {
            path: transcript.clone(),
            source,
        })?;
        fsync_dir(&self.root)?;
        Ok(SeededRunDir {
            inner: self,
            keep: false,
        })
    }

    /// Re-opens a tree an earlier [`Self::seed`] left, so what it holds can be rewritten.
    ///
    /// The tree survives the returned handle's drop: this handle did not make it, so a
    /// failure here must never collect a tree a live session still reads from.
    ///
    /// # Errors
    /// [`RunDirError::RunDirMissing`] when the root or a layout dir is not a directory.
    pub fn reopen(self) -> Result<SeededRunDir, RunDirError> {
        for dir in std::iter::once(self.root.clone()).chain(self.dirs()) {
            if !dir.is_dir() {
                return Err(RunDirError::RunDirMissing { path: dir });
            }
        }
        Ok(SeededRunDir {
            inner: self,
            keep: true,
        })
    }
}

/// fsync a directory's own metadata (POSIX: open as a file descriptor, `sync_all`) so
/// `create_dir_all` durability doesn't stop at the OS page cache. Short blocking syscall run
/// inline from async `seed()` — negligible latency, no `spawn_blocking` ceremony warranted.
fn fsync_dir(path: &Utf8Path) -> Result<(), RunDirError> {
    let file = File::open(path.as_std_path()).map_err(|source| RunDirError::Fsync {
        path: path.to_path_buf(),
        source,
    })?;
    file.sync_all().map_err(|source| RunDirError::Fsync {
        path: path.to_path_buf(),
        source,
    })
}

/// Proof-carrying seeded run dir — every layout path exists and is fsynced. `RunDir::seed` is
/// the sole producer; this is the ONLY type a `SpawnSpec` can be constructed from (type-state
/// gate — `RunDir` itself has no such conversion, so it is a compile error, not a runtime
/// check, to spawn against a directory that might not exist yet).
///
/// NOT `Clone`: this is a single-owner RAII handle whose [`Drop`] GCs the run tree. Cloning
/// would arm two `Drop`s over one tree → premature/double GC of a live run.
#[derive(Debug)]
pub struct SeededRunDir {
    inner: RunDir,
    /// When set, [`Drop`] retains the tree (audit trail kept). Flipped only by
    /// [`SeededRunDir::into_kept`] on a completed run.
    keep: bool,
}

impl SeededRunDir {
    /// Run identifier this layout was seeded for.
    pub fn run_id(&self) -> &str {
        self.inner.run_id()
    }

    /// `<base>/runs/<run_id>`.
    pub fn root(&self) -> &Utf8Path {
        self.inner.root()
    }

    /// Seeded harness working directory.
    pub fn workspace(&self) -> Utf8PathBuf {
        self.inner.workspace()
    }

    /// Seeded claude generated-config dir.
    pub fn claude(&self) -> Utf8PathBuf {
        self.inner.claude()
    }

    /// Seeded codex `CODEX_HOME`.
    pub fn codex_home(&self) -> Utf8PathBuf {
        self.inner.codex_home()
    }

    /// Seeded omp `OMP_PROFILE`.
    pub fn omp_profile(&self) -> Utf8PathBuf {
        self.inner.omp_profile()
    }

    /// Seeded lagom scratch dir.
    pub fn lagom(&self) -> Utf8PathBuf {
        self.inner.lagom()
    }

    /// Seeded transcript file (exists, empty, fsynced).
    pub fn transcript(&self) -> Utf8PathBuf {
        self.inner.transcript()
    }

    /// Retain the run tree past this handle's `Drop` — the transcript + generated
    /// configs survive for post-run AUDIT. Disarms the [`Drop`] GC and returns the
    /// [`RunDir`] path handle (still resolves `transcript()`, `workspace()`, …).
    ///
    /// Use on a COMPLETED run to keep the audit trail; a run that returns early (a
    /// `?` on any error) never reaches `into_kept`, so its partial/dirty tree still
    /// gets the Drop-GC. This is the keep-on-completion path: without it the
    /// unconditional Drop deletes `transcript.ndjson` before it can be read.
    #[must_use]
    pub fn into_kept(mut self) -> RunDir {
        self.keep = true;
        // `self` drops at end of scope with keep=true ⇒ Drop is a no-op, so the
        // tree survives; hand back the path handle for post-run reads.
        self.inner.clone()
    }

    /// Materialize every caller-supplied [`ExtraSeedFile`] DURABLY under the seeded run tree,
    /// BEFORE any process spawn (DL-88 usage-skills wiring, SPEC §6.14 / §14.1). Each file's
    /// [`ExtraSeedFile::dest`] is RunDir-relative and CONTAINMENT-checked against the run root —
    /// an absolute dest or any `..` escape is a typed fail-loud [`ExtraSeedError`], never a write
    /// outside the isolated tree. Content is OPAQUE bytes (a rendered usage skill, an
    /// agent-protocol doc) — this crate never interprets it, so `hylla-harness` carries NO
    /// `hylla-mcp` dependency (the renderer lives ABOVE the harness layer). Parents are created,
    /// then — BEFORE any write — the resolved parent is canonicalized and fail-loud rejected
    /// unless it stays inside the run root, and a symlink at the leaf is refused (S9: lexical
    /// containment cannot see a pre-existing/raced symlink component that would redirect the
    /// write outside the isolated tree). Bytes are then written and the file PLUS every
    /// directory created along the way (root..=parent, grandparents included — S10) are fsynced
    /// so the harness reads a complete, durable file at spawn.
    pub async fn seed_extra(&self, files: &[ExtraSeedFile]) -> Result<(), ExtraSeedError> {
        use tokio::io::AsyncWriteExt as _;

        let root = self.inner.root();
        for f in files {
            let dest = contained_dest(root, &f.dest)?;
            let io = |source: std::io::Error| ExtraSeedError::Io {
                path: dest.clone(),
                source,
            };
            if let Some(parent) = dest.parent() {
                tokio::fs::create_dir_all(parent.as_std_path())
                    .await
                    .map_err(|source| ExtraSeedError::Io {
                        path: parent.to_path_buf(),
                        source,
                    })?;
                // S9: lexical containment cannot see symlinks. Canonicalize the just-created
                // parent and fail loud unless it stays inside the run root — a pre-existing or
                // raced symlink component can never redirect the write outside the tree.
                ensure_within_root(root, parent)?;
            }
            // S9 leaf guard: refuse a symlink at the final component (create+truncate would
            // write straight THROUGH it to an outside target, past the parent check above).
            reject_symlink_leaf(&dest, root)?;
            let mut file = tokio::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(dest.as_std_path())
                .await
                .map_err(io)?;
            file.write_all(&f.bytes).await.map_err(io)?;
            file.sync_all().await.map_err(io)?;
            // fsync the WHOLE created dir chain (root..=parent) so every new dirent — grandparents
            // included (S10) — is durable before spawn, not just the leaf parent.
            if let Some(parent) = dest.parent() {
                fsync_dir_chain(root, parent).map_err(|e| match e {
                    RunDirError::Fsync { path, source } => ExtraSeedError::Io { path, source },
                    // fsync_dir only ever yields Fsync; map defensively without a panic.
                    other => io(std::io::Error::other(other.to_string())),
                })?;
            }
        }
        Ok(())
    }

    /// Explicit GC: remove the entire run tree now, typed-`Result`. Consumes `self` — no
    /// further use of this run dir is reachable afterward. `Drop` still fires on the way out
    /// (best-effort re-remove); see the `Drop` impl for why that's harmless.
    pub async fn gc(self) -> Result<(), RunDirError> {
        let root = self.inner.root().to_path_buf();
        tokio::fs::remove_dir_all(&root)
            .await
            .map_err(|source| RunDirError::Remove { path: root, source })
    }
}

impl Drop for SeededRunDir {
    fn drop(&mut self) {
        // Retained for audit via `into_kept()` — never GC a kept tree.
        if self.keep {
            return;
        }
        // Best-effort fallback GC: Drop is sync/infallible-by-contract, so this can't return
        // the typed error `gc()` gives callers who invoke it explicitly. Swallow intentional —
        // this crate carries no logging dep (H2 scope); `NotFound` just means an earlier
        // explicit `gc()` already removed the tree, which is the common, non-error case.
        let result = std::fs::remove_dir_all(self.inner.root().as_std_path());
        if let Err(err) = result {
            debug_assert!(
                err.kind() == ErrorKind::NotFound,
                "SeededRunDir drop-GC failed for a reason other than already-removed: {err}"
            );
        }
    }
}

/// Minimal per-harness process-spawn parameters, buildable ONLY from a `SeededRunDir`
/// (type-state gate — see module docs). Placeholder shape for H2: proves + exercises the
/// seed-before-spawn guarantee; the harness-adapter unit (INV-204, `HarnessAdapter::prepare`)
/// owns argv/env/io construction per harness and is expected to extend or replace this type.
#[derive(Debug, Clone)]
pub struct SpawnSpec {
    /// Harness working directory — always the seeded run's `workspace/`.
    pub cwd: Utf8PathBuf,
    /// Env vars the caller layers on top of the seeded dir (e.g. `CODEX_HOME`,
    /// `OMP_PROFILE`) — empty by default; adapter unit populates per harness.
    pub env: BTreeMap<String, String>,
}

impl From<&SeededRunDir> for SpawnSpec {
    /// Only reachable once `RunDir::seed` has completed — the compile-time half of the
    /// seed-before-spawn guarantee (the runtime half is `seed()`'s fsync-before-return).
    fn from(dir: &SeededRunDir) -> Self {
        Self {
            cwd: dir.workspace(),
            env: BTreeMap::new(),
        }
    }
}

/// One extra file the caller seeds into a run tree BEFORE spawn (DL-88 usage-skills wiring,
/// SPEC §6.14). `dest` is RunDir-RELATIVE (joined under the seeded root, per-harness convention
/// composed off the layout helpers — e.g. `claude/…`, `workspace/…`); `bytes` are OPAQUE
/// content the harness never interprets (a rendered onboarding/agent-protocol skill). Opaque by
/// design so `hylla-harness` NEVER depends on `hylla-mcp` — the content renderer sits above this
/// layer and hands finished bytes down.
#[derive(Clone, PartialEq, Eq)]
pub struct ExtraSeedFile {
    /// RunDir-relative destination (never absolute, never `..`-escaping — enforced at seed).
    pub dest: Utf8PathBuf,
    /// Opaque file bytes written verbatim (not a path, not interpreted here).
    pub bytes: Vec<u8>,
}

impl fmt::Debug for ExtraSeedFile {
    /// Print `dest` + byte length only — the content may be large (a full skill doc); dumping
    /// it into Debug/logs is noise, and keeping it out is defensive even though it is non-secret.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExtraSeedFile")
            .field("dest", &self.dest)
            .field("bytes", &format_args!("<{} bytes>", self.bytes.len()))
            .finish()
    }
}

/// Typed [`SeededRunDir::seed_extra`] failures — one variant per fail-loud reject reason plus a
/// wrapped I/O error, so callers branch on kind instead of string-matching (HYLLA.md §8).
#[derive(Debug, Error)]
pub enum ExtraSeedError {
    /// The dest was ABSOLUTE — an extra seed dest MUST be RunDir-relative so it can never point
    /// outside the isolated tree. Fail-loud (§14.1 isolation-by-construction).
    #[error("extra-seed dest {dest} must be run-dir-relative, got an absolute path")]
    AbsoluteDest {
        /// The offending absolute dest as supplied.
        dest: Utf8PathBuf,
    },
    /// The dest, resolved lexically, ESCAPED the run root (a `..` component climbed out). Refused
    /// rather than written outside the isolated tree.
    #[error("extra-seed dest {dest} escapes the run root {root}")]
    EscapesRoot {
        /// The offending relative dest.
        dest: Utf8PathBuf,
        /// The run root it escaped.
        root: Utf8PathBuf,
    },
    /// A path COMPONENT resolved — through a symlink — OUTSIDE the run root, OR the leaf dest
    /// already exists as a symlink. The lexical [`contained_dest`] check cannot see symlinks, so
    /// this post-`create_dir_all` canonicalization + leaf guard (S9) is the fail-loud backstop:
    /// seed bytes never land outside the isolated tree even under a pre-existing or raced symlink.
    #[error("extra-seed dest {dest} resolves through a symlink outside the run root {root}")]
    SymlinkEscape {
        /// The offending path (resolved parent, or the symlinked leaf).
        dest: Utf8PathBuf,
        /// The run root it escaped.
        root: Utf8PathBuf,
    },
    /// Creating/writing/fsyncing the contained dest failed.
    #[error("extra-seed io at {path}: {source}")]
    Io {
        /// The path whose fs op failed.
        path: Utf8PathBuf,
        /// The underlying I/O error.
        #[source]
        source: std::io::Error,
    },
}

/// Resolve a RunDir-relative `dest` under `root`, REJECTING escapes lexically (no filesystem
/// touch, so a symlink cannot race the check — and a freshly-seeded run tree has none anyway).
/// An absolute dest (`RootDir`/`Prefix`) is [`ExtraSeedError::AbsoluteDest`]; any `..`
/// ([`Utf8Component::ParentDir`]) is [`ExtraSeedError::EscapesRoot`]; `.` is skipped; normal
/// segments are appended. The returned path is always inside `root`.
fn contained_dest(root: &Utf8Path, dest: &Utf8Path) -> Result<Utf8PathBuf, ExtraSeedError> {
    let mut out = root.to_path_buf();
    for comp in dest.components() {
        match comp {
            Utf8Component::Normal(seg) => out.push(seg),
            Utf8Component::CurDir => {}
            Utf8Component::ParentDir => {
                return Err(ExtraSeedError::EscapesRoot {
                    dest: dest.to_path_buf(),
                    root: root.to_path_buf(),
                });
            }
            Utf8Component::RootDir | Utf8Component::Prefix(_) => {
                return Err(ExtraSeedError::AbsoluteDest {
                    dest: dest.to_path_buf(),
                });
            }
        }
    }
    Ok(out)
}

/// Post-`create_dir_all` symlink guard (S9): [`contained_dest`] is lexical-only and cannot see a
/// pre-existing or race-planted symlink COMPONENT that would redirect the write outside the run
/// tree. Canonicalize both `root` and `parent` (resolving every symlink + `..`) and fail loud
/// with [`ExtraSeedError::SymlinkEscape`] unless the resolved parent stays inside the resolved
/// root — establishing the invariant that seed bytes can never land outside the run tree.
fn ensure_within_root(root: &Utf8Path, parent: &Utf8Path) -> Result<(), ExtraSeedError> {
    let canon_root = root
        .as_std_path()
        .canonicalize()
        .map_err(|source| ExtraSeedError::Io {
            path: root.to_path_buf(),
            source,
        })?;
    let canon_parent =
        parent
            .as_std_path()
            .canonicalize()
            .map_err(|source| ExtraSeedError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
    if !canon_parent.starts_with(&canon_root) {
        return Err(ExtraSeedError::SymlinkEscape {
            dest: parent.to_path_buf(),
            root: root.to_path_buf(),
        });
    }
    Ok(())
}

/// Leaf-component symlink guard (S9): opening `dest` with create+truncate would FOLLOW a symlink
/// at the final path component, writing straight through it to an outside target — past the
/// canonicalized-parent check (which only covers directory components). If `dest` already exists
/// as a symlink, refuse fail-loud rather than follow it. Absent (`NotFound`) = the normal create
/// path; a real file/dir = safe to open/truncate.
fn reject_symlink_leaf(dest: &Utf8Path, root: &Utf8Path) -> Result<(), ExtraSeedError> {
    match std::fs::symlink_metadata(dest.as_std_path()) {
        Ok(meta) if meta.file_type().is_symlink() => Err(ExtraSeedError::SymlinkEscape {
            dest: dest.to_path_buf(),
            root: root.to_path_buf(),
        }),
        Ok(_) => Ok(()),
        Err(source) if source.kind() == ErrorKind::NotFound => Ok(()),
        Err(source) => Err(ExtraSeedError::Io {
            path: dest.to_path_buf(),
            source,
        }),
    }
}

/// fsync every directory from `root` (inclusive) down to `parent` (inclusive) so ALL dirents
/// `create_dir_all` may have minted — grandparents included (S10), not just the leaf parent —
/// are durable before spawn. `parent` is guaranteed inside `root` (containment + the
/// [`ensure_within_root`] guard ran), so walking `parent`'s ancestors terminates exactly at
/// `root`. fsyncing an already-durable dir is harmless/idempotent, so the whole chain is walked
/// rather than tracking which levels were freshly created. root→leaf order = parents-before-children.
fn fsync_dir_chain(root: &Utf8Path, parent: &Utf8Path) -> Result<(), RunDirError> {
    let mut chain: Vec<&Utf8Path> = Vec::new();
    let mut cur = Some(parent);
    while let Some(p) = cur {
        chain.push(p);
        if p == root {
            break;
        }
        cur = p.parent();
    }
    for dir in chain.into_iter().rev() {
        fsync_dir(dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use camino::Utf8PathBuf;

    fn base() -> (tempfile::TempDir, Utf8PathBuf) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8 tempdir");
        (tmp, base)
    }

    #[tokio::test]
    async fn seed_creates_and_fsyncs_every_layout_path_before_spawn_spec_is_constructible() {
        let (_tmp, base) = base();
        let dir = RunDir::new(&base, "run-h2-001");
        let seeded = dir.seed().await.expect("seed");

        for path in [
            seeded.workspace(),
            seeded.claude(),
            seeded.codex_home(),
            seeded.omp_profile(),
            seeded.lagom(),
        ] {
            assert!(path.is_dir(), "expected seeded dir at {path}");
        }
        assert!(
            seeded.transcript().is_file(),
            "expected seeded transcript file"
        );

        // Type-state acceptance: SpawnSpec is constructible ONLY from &SeededRunDir. There is
        // no `From<&RunDir>` impl at all — attempting one is a compile error, not a runtime
        // check (this line is the positive half of that guarantee).
        let spec = SpawnSpec::from(&seeded);
        assert_eq!(spec.cwd, seeded.workspace());
    }

    #[tokio::test]
    async fn run_id_and_root_reflect_caller_supplied_base_with_no_env_reads() {
        let (_tmp, base) = base();
        let dir = RunDir::new(&base, "run-h2-002");
        assert_eq!(dir.run_id(), "run-h2-002");
        assert_eq!(dir.root(), base.join("runs").join("run-h2-002"));
        let seeded = dir.seed().await.expect("seed");
        assert_eq!(seeded.root(), base.join("runs").join("run-h2-002"));
    }

    #[tokio::test]
    async fn explicit_gc_removes_the_run_tree() {
        let (_tmp, base) = base();
        let seeded = RunDir::new(&base, "run-h2-003").seed().await.expect("seed");
        let root = seeded.root().to_path_buf();
        assert!(root.is_dir());
        seeded.gc().await.expect("gc");
        assert!(!root.exists(), "expected run tree removed after gc()");
    }

    #[tokio::test]
    async fn drop_removes_the_run_tree_when_gc_was_never_called_explicitly() {
        let (_tmp, base) = base();
        let root = {
            let seeded = RunDir::new(&base, "run-h2-004").seed().await.expect("seed");
            let root = seeded.root().to_path_buf();
            assert!(root.is_dir());
            root
            // `seeded` drops here — best-effort GC fires.
        };
        assert!(!root.exists(), "expected run tree removed on drop");
    }

    #[tokio::test]
    async fn reseeding_same_run_id_is_a_typed_error_not_silent_reuse() {
        // F3 regression: seed a run, write a transcript line, then attempt to
        // seed the SAME run_id again. Pre-fix create_dir_all + create(truncate=false)
        // silently shared the dirty tree; post-fix it fails loud (RunDirExists) and
        // leaves the original tree untouched.
        let (_tmp, base) = base();
        let first = RunDir::new(&base, "run-h2-dup").seed().await.expect("seed");
        tokio::fs::write(first.transcript().as_std_path(), b"prior\n")
            .await
            .expect("write prior transcript");

        let err = RunDir::new(&base, "run-h2-dup")
            .seed()
            .await
            .expect_err("re-seed must fail");
        assert!(
            matches!(err, RunDirError::RunDirExists { .. }),
            "expected RunDirExists, got {err:?}"
        );
        // Original tree + transcript intact (never truncated or shared).
        let bytes = tokio::fs::read(first.transcript().as_std_path())
            .await
            .expect("original transcript survives");
        assert_eq!(bytes, b"prior\n");
    }

    /// A reopened tree is the earlier seed's, and its handle never collects it, even when it
    /// drops without reaching `into_kept`.
    #[tokio::test]
    async fn a_reopened_tree_survives_its_handle() {
        let (_tmp, base) = base();
        let first = RunDir::new(&base, "run-h2-reopen")
            .seed()
            .await
            .expect("seed")
            .into_kept();
        tokio::fs::write(first.transcript().as_std_path(), b"prior\n")
            .await
            .expect("write prior transcript");
        {
            let reopened = RunDir::new(&base, "run-h2-reopen")
                .reopen()
                .expect("reopen the seeded tree");
            assert_eq!(reopened.root(), first.root());
            // Drops here without `into_kept`.
        }
        let bytes = tokio::fs::read(first.transcript().as_std_path())
            .await
            .expect("the tree survives the reopened handle");
        assert_eq!(bytes, b"prior\n");
    }

    /// Nothing to reopen, or a tree missing a layout dir, is a typed refusal naming the path.
    #[tokio::test]
    async fn reopening_no_seeded_tree_is_a_typed_error() {
        let (_tmp, base) = base();
        let err = RunDir::new(&base, "run-h2-none")
            .reopen()
            .expect_err("nothing was seeded");
        assert!(
            matches!(&err, RunDirError::RunDirMissing { path } if path.ends_with("run-h2-none")),
            "{err:?}"
        );

        let kept = RunDir::new(&base, "run-h2-partial")
            .seed()
            .await
            .expect("seed")
            .into_kept();
        tokio::fs::remove_dir(kept.lagom().as_std_path())
            .await
            .expect("remove the lagom dir");
        let err = RunDir::new(&base, "run-h2-partial")
            .reopen()
            .expect_err("a layout dir is missing");
        assert!(
            matches!(&err, RunDirError::RunDirMissing { path } if *path == kept.lagom()),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn into_kept_retains_transcript_for_audit() {
        // F5 regression: a completed run's transcript is the audit trail, but Drop
        // unconditionally deletes the tree. `into_kept()` disarms Drop so the
        // transcript stays readable after the handle is consumed.
        let (_tmp, base) = base();
        let seeded = RunDir::new(&base, "run-h2-keep")
            .seed()
            .await
            .expect("seed");
        tokio::fs::write(seeded.transcript().as_std_path(), b"audit line\n")
            .await
            .expect("write transcript");

        let kept = seeded.into_kept(); // consumes `seeded`; its Drop must NOT remove.
        assert!(kept.root().is_dir(), "kept run tree must survive Drop");
        let bytes = tokio::fs::read(kept.transcript().as_std_path())
            .await
            .expect("transcript readable post-completion");
        assert_eq!(bytes, b"audit line\n");
    }

    #[tokio::test]
    async fn drop_after_explicit_gc_is_a_harmless_no_op() {
        let (_tmp, base) = base();
        let seeded = RunDir::new(&base, "run-h2-005").seed().await.expect("seed");
        let root = seeded.root().to_path_buf();
        seeded.gc().await.expect("gc");
        assert!(!root.exists());
        // No panic/debug_assert trip on the second (Drop-driven) removal attempt above —
        // NotFound is the expected, swallowed case.
    }

    #[tokio::test]
    async fn seed_extra_materializes_opaque_bytes_at_relative_dest_durably_before_spawn() {
        // Acceptance (a): extra seed bytes land at the per-harness RunDir-relative dest, fully
        // written + fsynced, so a spawn can read a complete file.
        let (_tmp, base) = base();
        let seeded = RunDir::new(&base, "run-extra-a")
            .seed()
            .await
            .expect("seed");
        let content = b"# Getting started with Hylla (generated)\n".to_vec();
        let files = vec![
            ExtraSeedFile {
                dest: Utf8PathBuf::from("claude/skills/onboarding.md"),
                bytes: content.clone(),
            },
            ExtraSeedFile {
                dest: Utf8PathBuf::from("workspace/AGENTS.md"),
                bytes: b"protocol".to_vec(),
            },
        ];
        seeded.seed_extra(&files).await.expect("seed_extra");

        let onboarding = seeded.root().join("claude/skills/onboarding.md");
        assert!(onboarding.is_file(), "extra seed file materialized");
        assert_eq!(
            tokio::fs::read(onboarding.as_std_path())
                .await
                .expect("read"),
            content,
            "opaque bytes are byte-exact"
        );
        assert!(seeded.root().join("workspace/AGENTS.md").is_file());
    }

    #[tokio::test]
    async fn seed_extra_rejects_parent_dir_escape_fail_loud() {
        // Acceptance (b): a `..` dest that would climb out of the run root is a typed reject,
        // and nothing is written outside the tree.
        let (_tmp, base) = base();
        let seeded = RunDir::new(&base, "run-extra-b")
            .seed()
            .await
            .expect("seed");
        let err = seeded
            .seed_extra(&[ExtraSeedFile {
                dest: Utf8PathBuf::from("../escapee.txt"),
                bytes: b"x".to_vec(),
            }])
            .await
            .expect_err("escape must be refused");
        assert!(
            matches!(err, ExtraSeedError::EscapesRoot { .. }),
            "got {err:?}"
        );
        // The sibling path the escape targeted was never created.
        assert!(!seeded.root().join("../escapee.txt").exists());
    }

    #[tokio::test]
    async fn seed_extra_rejects_absolute_dest_fail_loud() {
        // Acceptance (b) sibling: an absolute dest cannot point inside the isolated tree by
        // construction — refused typed rather than followed.
        let (_tmp, base) = base();
        let seeded = RunDir::new(&base, "run-extra-c")
            .seed()
            .await
            .expect("seed");
        let err = seeded
            .seed_extra(&[ExtraSeedFile {
                dest: Utf8PathBuf::from("/etc/evil"),
                bytes: b"x".to_vec(),
            }])
            .await
            .expect_err("absolute dest must be refused");
        assert!(
            matches!(err, ExtraSeedError::AbsoluteDest { .. }),
            "got {err:?}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn seed_extra_rejects_symlinked_parent_escape_fail_loud() {
        // S9: a pre-existing symlink at a PARENT component (claude/skills -> outside) would
        // redirect the write outside the run tree despite lexical containment. The canonicalized
        // parent guard rejects it fail-loud and nothing lands in the outside target.
        let (_tmp, base) = base();
        let seeded = RunDir::new(&base, "run-extra-symlink-parent")
            .seed()
            .await
            .expect("seed");
        let outside = tempfile::tempdir().expect("outside tempdir");
        let link = seeded.root().join("claude").join("skills");
        std::os::unix::fs::symlink(outside.path(), link.as_std_path()).expect("symlink");

        let err = seeded
            .seed_extra(&[ExtraSeedFile {
                dest: Utf8PathBuf::from("claude/skills/onboarding.md"),
                bytes: b"escape".to_vec(),
            }])
            .await
            .expect_err("symlinked parent escape must be refused");
        assert!(
            matches!(err, ExtraSeedError::SymlinkEscape { .. }),
            "got {err:?}"
        );
        assert!(
            !outside.path().join("onboarding.md").exists(),
            "no bytes escaped the run tree through the parent symlink"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn seed_extra_rejects_symlinked_leaf_escape_fail_loud() {
        // S9 leaf: dest itself is a symlink to an outside file; create+truncate must NOT follow
        // it. The leaf guard refuses fail-loud and the outside target is never written.
        let (_tmp, base) = base();
        let seeded = RunDir::new(&base, "run-extra-symlink-leaf")
            .seed()
            .await
            .expect("seed");
        let outside = tempfile::tempdir().expect("outside tempdir");
        let target = outside.path().join("victim.md");
        let link = seeded.root().join("claude").join("evil.md");
        std::os::unix::fs::symlink(&target, link.as_std_path()).expect("symlink");

        let err = seeded
            .seed_extra(&[ExtraSeedFile {
                dest: Utf8PathBuf::from("claude/evil.md"),
                bytes: b"escape".to_vec(),
            }])
            .await
            .expect_err("symlinked leaf escape must be refused");
        assert!(
            matches!(err, ExtraSeedError::SymlinkEscape { .. }),
            "got {err:?}"
        );
        assert!(
            !target.exists(),
            "no bytes written through the leaf symlink"
        );
    }

    #[tokio::test]
    async fn seed_extra_deep_nested_dest_fsyncs_whole_created_chain() {
        // S10: create+fsync must cover grandparent dirents, not just the leaf parent. A deep
        // dest exercises fsync_dir_chain over every newly-created level (a fsync failure on any
        // level would surface as a typed Io error here); the file + all intermediates persist.
        let (_tmp, base) = base();
        let seeded = RunDir::new(&base, "run-extra-deep")
            .seed()
            .await
            .expect("seed");
        seeded
            .seed_extra(&[ExtraSeedFile {
                dest: Utf8PathBuf::from("workspace/a/b/c/deep.md"),
                bytes: b"deep".to_vec(),
            }])
            .await
            .expect("seed_extra deep");

        let f = seeded.root().join("workspace/a/b/c/deep.md");
        assert!(f.is_file(), "deep dest materialized");
        for d in ["workspace/a", "workspace/a/b", "workspace/a/b/c"] {
            assert!(
                seeded.root().join(d).is_dir(),
                "intermediate dir {d} created"
            );
        }
        assert_eq!(
            tokio::fs::read(f.as_std_path()).await.expect("read"),
            b"deep"
        );
    }

    /// Acceptance (c): the harness crate MUST NOT depend on `hylla-mcp` (the skill-content
    /// renderer) nor `hylla-settings` (config store) — extra-seed content is opaque bytes handed
    /// down, so neither edge exists. A manifest read (not a link probe) locks the boundary.
    #[test]
    fn manifest_has_no_mcp_or_settings_dependency() {
        let manifest = std::fs::read_to_string(
            std::path::Path::new(hylla_test_support::test_package_dir_str()).join("Cargo.toml"),
        )
        .expect("read hylla-harness Cargo.toml");
        // Match the actual path-DEPENDENCY reference (`{ path = "../hylla-mcp" }`), NOT a bare
        // crate-name substring — the manifest's own doc comment legitimately NAMES both crates
        // ("no hylla-settings dep …"), so a substring check would false-positive on the comment.
        assert!(
            !manifest.contains("../hylla-mcp"),
            "hylla-harness must not depend on hylla-mcp (opaque-content boundary)"
        );
        assert!(
            !manifest.contains("../hylla-settings"),
            "hylla-harness must not depend on hylla-settings (H8 typed-serde boundary)"
        );
    }

    // No-env-reads is checked externally: `rg 'std::env' src/rundir.rs` = zero real reads
    // (acceptance gate) — a self-referential in-file test here is fragile (its own failure
    // message would match the pattern it's describing) and adds no coverage `rg` doesn't.
}
