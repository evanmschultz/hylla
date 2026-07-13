//! Per-run isolated directory layout + seed-before-spawn type-state guarantee (unit H2).
//!
//! SPEC §14.1: thinking/summary harnesses run HEADLESS in ISOLATED per-run dirs — zero
//! parent-config inheritance (defeats omp `~/.claude`+`~/.codex` MCP auto-inherit). `RunDir`
//! owns the on-disk layout under a CALLER-supplied `base` (this module reads no `std::env` —
//! `hylla-config` is the sole env authority; the harness caller resolves+injects `base`).
//! `seed()` creates and fsyncs every layout path, THEN returns `SeededRunDir` — the only type
//! a `SpawnSpec` can be built from (type-state: `RunDir` has no such constructor, so spawning
//! against an unseeded/partially-written tree is a compile error, not a runtime check).

use camino::{Utf8Path, Utf8PathBuf};
use std::collections::BTreeMap;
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
/// generated config dirs, SPEC §14.1 isolation matrix; lagom = mint-record scratch; transcript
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
    /// + `.mcp.json` here via dir inheritance, SPEC §14.1).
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
/// seed-before-spawn guarantee; the harness-adapter unit (SPEC §14.1 `HarnessAdapter::prepare`)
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

    // No-env-reads is checked externally: `rg 'std::env' src/rundir.rs` = zero real reads
    // (acceptance gate) — a self-referential in-file test here is fragile (its own failure
    // message would match the pattern it's describing) and adds no coverage `rg` doesn't.
}
