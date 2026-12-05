//! Git provenance for the snapshot↔commit mapping.
//!
//! Resolves a commit into a **first-parent ordinal** — a monotonic `i64` that
//! counts the linear main-line history (second-parent merge sides excluded) —
//! plus the raw commit hash carried alongside as durable provenance.
//!
//! Encoding note: an auto-git ingest (no explicit `--release-version`)
//! records `{snapshot, version=ordinal, scheme=GitOrdinal, git_hash}` — the
//! first-parent [`ordinal`](CommitProvenance::ordinal) IS persisted into the
//! `snapshot_versions.version` column as a scheme-tagged `GitOrdinal` release
//! value. The per-row `scheme`
//! discriminator keeps it from ever cross-comparing against a `SemverDecimal`
//! value, so it is range-queryable AS a version within its own scheme, while the
//! raw `git_hash` is kept alongside as provenance (V4 also resolves hash-ranges
//! through it). An explicit `--release-version` takes precedence: it records
//! a `SemverDecimal` value (the decimal number `major*10^15 + minor*10^9 +
//! patch`) and the ordinal is dropped, the hash still kept. The ingest's
//! dirty-tree guard reads [`dirty_paths_except`].
//!
//! # Pure-Rust gitoxide, NEVER a subprocess, NEVER runs ingested code (V1c-gix)
//! This supersedes the F2 "shell out to `git`" ruling. Hylla is a STATIC
//! analyzer: it must NEVER execute code carried by an ingested, possibly hostile
//! repo. The old `git status` subprocess did exactly that — a repo-local
//! `.git/config core.fsmonitor=<script>` or a `.gitattributes` `filter=evil` +
//! `[filter "evil"] clean=<script>` let the untrusted repo run arbitrary
//! commands during a provenance probe (RCE). [`gix`] reads objects, refs,
//! and the worktree DIRECTLY — no `git` process is ever spawned by this module.
//!
//! ## The one linked filter that must stay DEAD (`open_worktree`)
//! `gix`'s `status` feature transitively links `gix-filter`, whose pipeline can
//! spawn external `filter.<name>.clean/smudge/process` driver commands while
//! comparing a worktree file to its index blob — the same RCE surface. Those
//! commands come ONLY from config sections the repo trusts, extracted through
//! [`gix::open::Options::filter_config_section`]. Every repo we open pins a
//! predicate (`deny_repo_local_config`) that REJECTS every repository-local
//! (`.git/config` / worktree) config section, so the driver list is always
//! EMPTY and `convert_to_git` finds no driver to run — filtered content is
//! treated as-is. Conservative dirtiness is safe here (a filter we ignore can
//! only make a clean file look dirty — false-dirty, never false-clean).
//! Belt-and-braces, repos open with [`gix::open::Options::isolated`] so inherited
//! `GIT_DIR`/`GIT_CONFIG_*` env can neither retarget the repo nor inject config,
//! and `core.fsmonitor` is never honored by `gix` at all.
//!
//! # Fail-loud, never a wrong ordinal
//! A shallow clone has a truncated history, so its first-parent count is a
//! *lie*; a non-git dir has none. Both are typed errors
//! ([`GitError::ShallowClone`] / [`GitError::NotAGitRepo`]) checked BEFORE the
//! count is ever computed — the ordinal is either exact or an error, never a
//! silently-wrong number that would poison the snapshot mapping.

use camino::{Utf8Path, Utf8PathBuf};
use thiserror::Error;

/// A resolved commit's identity: its first-parent [`ordinal`](Self::ordinal)
/// paired with the raw `hash`, both persisted at an auto-git ingest. The
/// ordinal becomes the `snapshot_versions.version` value under a `GitOrdinal`
/// scheme tag (range-queryable as a release identity), and the `hash` is kept as
/// immutable provenance (`snapshot_versions.git_hash`) for V4 hash-range
/// resolution. An explicit `--release-version` overrides the ordinal: then
/// only the hash is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitProvenance {
    /// First-parent commit count of the resolved commit (`≥ 1`). Persisted as the
    /// `GitOrdinal`-scheme `snapshot_versions.version` value on an auto-git ingest
    /// so it is range-queryable as a release identity; dropped only when
    /// an explicit `--release-version` takes precedence.
    pub ordinal: i64,
    /// Full 40-hex commit hash the ordinal was computed for.
    pub hash: String,
}

/// Every failure mode of git provenance resolution. Each variant is a distinct,
/// branchable cause — callers match the variant, never the message.
/// The fail-loud contract lives in [`NotAGitRepo`](Self::NotAGitRepo) and
/// [`ShallowClone`](Self::ShallowClone): a truncated/absent history is an error,
/// never a wrong ordinal.
///
/// Variant SHAPES are stable API (re-exported via `lib.rs`, wrapped by
/// `IngestError::Git`). Since V1c-gix replaced the `git` subprocess with in-
/// process [`gix`], the process-only variants
/// ([`Spawn`](Self::Spawn)/[`Wait`](Self::Wait)/[`Timeout`](Self::Timeout)/
/// [`NonUtf8`](Self::NonUtf8)/[`ParseOrdinal`](Self::ParseOrdinal)) are retained
/// for that stability but are no longer produced; live gix failures surface as
/// [`Command`](Self::Command) (operation + cause), [`NotAGitRepo`](Self::NotAGitRepo),
/// [`ShallowClone`](Self::ShallowClone) or [`CommitTime`](Self::CommitTime).
#[derive(Debug, Error)]
pub enum GitError {
    /// Retained for API stability; not produced since V1c-gix (no subprocess).
    #[error("spawn git subprocess: {source}")]
    Spawn {
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// Retained for API stability; not produced since V1c-gix (no subprocess).
    #[error("wait on git subprocess: {source}")]
    Wait {
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// Retained for API stability; not produced since V1c-gix (no subprocess).
    #[error("git operation exceeded {timeout:?} timeout")]
    Timeout {
        /// The bound that was exceeded.
        timeout: std::time::Duration,
    },
    /// Retained for API stability; not produced since V1c-gix (no subprocess).
    #[error("git operation emitted non-UTF-8 output for `{args}`")]
    NonUtf8 {
        /// The operation description that produced non-UTF-8 output.
        args: String,
    },
    /// `repo_root` is not inside a usable git work tree — no ordinal exists.
    /// [`gix`] could not open a worktree repo there (absent/corrupt `.git`,
    /// or a bare repo with no work tree). The open cause is intentionally
    /// dropped: this mirrors the old `--is-inside-work-tree` boolean contract,
    /// where any non-`true` answer is uniformly "not a git repo".
    #[error("not a git repository: {root}")]
    NotAGitRepo {
        /// The path probed.
        root: Utf8PathBuf,
    },
    /// `repo_root` is a shallow clone: its truncated history would yield a wrong
    /// first-parent count, so any ordinal request is rejected outright
    /// (fail-loud).
    #[error("shallow clone has a truncated history, ordinal would be wrong: {root}")]
    ShallowClone {
        /// The shallow repo path.
        root: Utf8PathBuf,
    },
    /// A gix operation failed for a reason not otherwise typed — an unknown
    /// revision, an unborn `HEAD`, a rev-walk error, or a status error. Carries
    /// the operation description plus the exact cause for the operator (NO
    /// SILENT CAPS). `code` is always `None` (no subprocess exit code exists).
    #[error("git operation `{args}` failed: {stderr}")]
    Command {
        /// The operation description that failed.
        args: String,
        /// Process exit code — always `None` post-V1c-gix (in-process).
        code: Option<i32>,
        /// The underlying gix error, stringified for the operator.
        stderr: String,
    },
    /// A commit's committer time cannot be read as whole UTC seconds that
    /// fit in an `i64`, or a corrected date built on it overflows: no date
    /// is given rather than a wrong one.
    #[error("commit {commit} has a committer time that does not fit: {cause}")]
    CommitTime {
        /// The commit's full hash.
        commit: String,
        /// What did not fit, for the operator.
        cause: String,
    },
    /// Retained for API stability; not produced since V1c-gix (the ordinal is a
    /// counted rev-walk length, never parsed from text).
    #[error("parse first-parent ordinal from output {output:?}: {source}")]
    ParseOrdinal {
        /// The raw output that failed to parse.
        output: String,
        /// The integer-parse error.
        #[source]
        source: std::num::ParseIntError,
    },
}

/// Wrap any [`gix`] error as [`GitError::Command`] with a stable operation
/// description. Centralizes the gix→typed mapping so callers branch on the
/// VARIANT, never on the stringified cause.
fn op_failed(args: impl Into<String>, err: impl std::fmt::Display) -> GitError {
    GitError::Command {
        args: args.into(),
        code: None,
        stderr: err.to_string(),
    }
}

/// Config-trust gate for [`gix::open::Options::filter_config_section`]: returns
/// `false` for EVERY repository-local (`.git/config` / worktree) config section,
/// `true` otherwise. gix sources external filter-driver commands
/// (`filter.<name>.clean/smudge/process`) only from sections this predicate
/// admits, so an attacker-controlled repo config yields NO drivers → the
/// worktree-vs-index filter pipeline runs NO external command (the never-run-
/// ingested-code invariant). It gates all other repo-local trusted config too,
/// exactly matching git's own untrusted-repository posture.
fn deny_repo_local_config(meta: &gix::config::file::Metadata) -> bool {
    meta.source.kind() != gix::config::source::Kind::Repository
}

/// Open `repo_root` as an in-process [`gix`] worktree repo hardened against
/// executing ingested code: [`isolated`](gix::open::Options::isolated) drops all
/// env-borne config (`GIT_DIR` retarget, `GIT_CONFIG_*` injection), and
/// [`deny_repo_local_config`] empties the external filter-driver set. A bare or
/// absent worktree is [`GitError::NotAGitRepo`] to preserve the old
/// `--is-inside-work-tree` contract that all provenance ops required.
pub(crate) fn open_worktree(repo_root: &Utf8Path) -> Result<gix::Repository, GitError> {
    count_open(repo_root);
    open_hardened(repo_root)
}

#[cfg(feature = "test-doubles")]
thread_local! {
    /// Each attempt to open a repository on this thread, so a test can show
    /// that a path which must read nothing never even tried.
    static OPENS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Each attempt to open the repository at a root, from any thread: a caller
/// may open on a blocking thread the test never runs on, and a test's own
/// temporary root keeps it apart from tests running beside it.
#[cfg(feature = "test-doubles")]
static OPENS_BY_ROOT: std::sync::Mutex<std::collections::BTreeMap<camino::Utf8PathBuf, u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

#[cfg(feature = "test-doubles")]
fn count_open(repo_root: &Utf8Path) {
    OPENS.with(|n| n.set(n.get() + 1));
    *OPENS_BY_ROOT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(repo_root.to_owned())
        .or_default() += 1;
}

#[cfg(not(feature = "test-doubles"))]
fn count_open(_repo_root: &Utf8Path) {}

/// How many repository opens this thread has attempted.
#[cfg(feature = "test-doubles")]
pub(crate) fn opens_on_this_thread() -> u64 {
    OPENS.with(std::cell::Cell::get)
}

/// How many opens of the repository at `repo_root` any thread has attempted.
#[cfg(feature = "test-doubles")]
pub(crate) fn opens_of(repo_root: &Utf8Path) -> u64 {
    OPENS_BY_ROOT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(repo_root)
        .copied()
        .unwrap_or(0)
}

/// [`open_worktree`] without the count, for an opener that counted itself.
fn open_hardened(repo_root: &Utf8Path) -> Result<gix::Repository, GitError> {
    let options = gix::open::Options::isolated().filter_config_section(deny_repo_local_config);
    // Open cause is deliberately dropped: any failure to open a worktree repo at
    // `root` collapses to the single boolean "not a git repo" verdict the old
    // `rev-parse --is-inside-work-tree` probe produced (fail-loud, typed).
    let repo =
        gix::open_opts(repo_root.as_std_path(), options).map_err(|_| GitError::NotAGitRepo {
            root: repo_root.to_owned(),
        })?;
    if repo.workdir().is_none() {
        return Err(GitError::NotAGitRepo {
            root: repo_root.to_owned(),
        });
    }
    Ok(repo)
}

/// First-parent ordinal of `rev` in `repo_root`: the count of commits on the
/// first-parent chain from `rev` (second-parent merge sides excluded, so a merge
/// counts as one main-line step, not the whole branch it absorbed).
///
/// `rev` is resolved through gix's revspec parser
/// ([`rev_parse_single`](gix::Repository::rev_parse_single)) then peeled to a
/// commit; there is NO argv/option-injection surface (unlike the old `git
/// rev-list <rev>` argument path) — a hostile `rev` can at worst fail to parse.
///
/// Order is load-bearing: the worktree open and shallow check run FIRST, so a
/// non-git or shallow root is a typed error, never a wrong number.
///
/// # Errors
/// [`GitError::NotAGitRepo`] / [`GitError::ShallowClone`] on a bad root;
/// [`GitError::Command`] for an unknown/unpeelable `rev` or a rev-walk failure.
pub fn first_parent_ordinal(repo_root: &Utf8Path, rev: &str) -> Result<i64, GitError> {
    let repo = open_worktree(repo_root)?;
    if repo.is_shallow() {
        return Err(GitError::ShallowClone {
            root: repo_root.to_owned(),
        });
    }

    let tip = repo
        .rev_parse_single(rev)
        .map_err(|e| op_failed(format!("rev-parse {rev}"), e))?
        .object()
        .map_err(|e| op_failed(format!("read object {rev}"), e))?
        .peel_to_commit()
        .map_err(|e| op_failed(format!("peel {rev} to commit"), e))?
        .id;

    let walk = repo
        .rev_walk(Some(tip))
        .first_parent_only()
        .all()
        .map_err(|e| op_failed(format!("rev-walk --first-parent {rev}"), e))?;

    let mut ordinal: i64 = 0;
    for info in walk {
        info.map_err(|e| op_failed(format!("rev-walk --first-parent {rev}"), e))?;
        ordinal += 1;
    }
    Ok(ordinal)
}

/// Full commit hash of `HEAD` in `repo_root` — the raw provenance token that IS
/// persisted (`snapshot_versions.git_hash`); the ordinal is derived from it.
///
/// # Errors
/// [`GitError::NotAGitRepo`] on a non-git root; [`GitError::Command`] on an
/// unborn/invalid `HEAD`.
pub fn head_hash(repo_root: &Utf8Path) -> Result<String, GitError> {
    let repo = open_worktree(repo_root)?;
    let id = repo.head_id().map_err(|e| op_failed("resolve HEAD", e))?;
    Ok(id.detach().to_string())
}

/// `HEAD`'s [`CommitProvenance`] — hash plus first-parent ordinal — resolved at
/// a git-repo ingest. Both are load-bearing now: with no explicit
/// `--release-version`, [`crate::release::build_release_mapping`] records the `ordinal` as the
/// `GitOrdinal`-scheme `snapshot_versions.version` value and the `hash` as
/// `git_hash`. An explicit `--release-version` takes precedence, recording a
/// `SemverDecimal` value (decimal number) and dropping the ordinal (the hash still kept). Shares
/// the fail-loud path of [`first_parent_ordinal`], so a shallow/absent history is
/// a typed error, never a wrong ordinal.
///
/// # Errors
/// As [`first_parent_ordinal`] plus [`head_hash`].
pub fn head_provenance(repo_root: &Utf8Path) -> Result<CommitProvenance, GitError> {
    let hash = head_hash(repo_root)?;
    let ordinal = first_parent_ordinal(repo_root, &hash)?;
    Ok(CommitProvenance { ordinal, hash })
}

/// One commit on a first-parent line with its git-axis number: the
/// corrected commit date that orders it, and the raw committer time it came
/// from. The hash is the commit's identity; the dates only order it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitDate {
    /// Full 40-hex commit hash.
    pub hash: String,
    /// Git's corrected commit date (commit-graph generation number v2), in
    /// UTC seconds: see [`corrected_commit_date`].
    pub corrected: i64,
    /// The raw committer time, in UTC seconds.
    pub committed: i64,
}

/// What [`CommitDates`] keeps for each commit it has dated.
#[derive(Debug, Clone, Copy)]
struct Dated {
    corrected: i64,
    committed: i64,
    first_parent: Option<gix::ObjectId>,
}

/// A commit read but not yet dated: its parents are dated first.
struct Pending {
    id: gix::ObjectId,
    committed: i64,
    parents: Vec<gix::ObjectId>,
    /// How many of `parents` are already known to be dated.
    next: usize,
}

/// Corrected commit dates over one opened repository, memoised: each commit
/// is read once however many descendants, or later questions, ask for it.
/// Open one to date many commits; the free functions each open their own.
/// The walk keeps its own stack, so a deep history costs heap, never the
/// thread's stack.
///
/// Parents are read from each commit object as written. The hardened open
/// admits no repository-local config, so no `refs/replace/` replacement
/// applies whether `core.useReplaceRefs` is absent or set; gix never reads
/// `info/grafts`. Tests hold each.
pub struct CommitDates {
    repo: gix::Repository,
    memo: std::collections::HashMap<gix::ObjectId, Dated>,
    /// Commit objects read so far.
    reads: usize,
    /// First-parent steps [`Self::is_on_first_parent_line`] has taken.
    line_steps: usize,
}

impl std::fmt::Debug for CommitDates {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommitDates")
            .field("dated", &self.memo.len())
            .field("reads", &self.reads)
            .field("line_steps", &self.line_steps)
            .finish_non_exhaustive()
    }
}

impl CommitDates {
    /// Opens `repo_root` as `open_worktree` opens it, refused when
    /// shallow: a cut history gives a wrong date.
    ///
    /// # Errors
    /// [`GitError::NotAGitRepo`] / [`GitError::ShallowClone`] on a bad root.
    pub fn open(repo_root: &Utf8Path) -> Result<Self, GitError> {
        Ok(Self {
            repo: open_full_history(repo_root)?,
            memo: std::collections::HashMap::new(),
            reads: 0,
            line_steps: 0,
        })
    }

    /// The corrected commit date of `rev`: see [`corrected_commit_date`].
    ///
    /// # Errors
    /// [`GitError::CommitTime`] when a committer time cannot be read as i64
    /// seconds or a date overflows; [`GitError::Command`] for an unknown
    /// `rev` or an unreadable commit.
    pub fn corrected(&mut self, rev: &str) -> Result<i64, GitError> {
        let id = resolve_commit(&self.repo, rev)?;
        Ok(self.date(id)?.corrected)
    }

    /// Every commit on the first-parent line of `tip`, oldest first: see
    /// [`first_parent_dates`].
    ///
    /// # Errors
    /// As [`Self::corrected`].
    pub fn first_parent_dates(&mut self, tip: &str) -> Result<Vec<CommitDate>, GitError> {
        let mut next = Some(resolve_commit(&self.repo, tip)?);
        let mut line = Vec::new();
        while let Some(id) = next {
            let dated = self.date(id)?;
            line.push(CommitDate {
                hash: id.to_string(),
                corrected: dated.corrected,
                committed: dated.committed,
            });
            next = dated.first_parent;
        }
        line.reverse();
        Ok(line)
    }

    /// Whether `commit` is on the first-parent line of `tip`, `tip` itself
    /// included.
    ///
    /// Corrected dates rise strictly along the line, so the walk down from
    /// `tip` stops at the first commit that is not `commit` and is dated at
    /// or below it: every commit past that one is dated lower still.
    ///
    /// # Errors
    /// As [`Self::corrected`], for either rev.
    pub fn is_on_first_parent_line(&mut self, tip: &str, commit: &str) -> Result<bool, GitError> {
        let wanted = resolve_commit(&self.repo, commit)?;
        let mut next = Some(resolve_commit(&self.repo, tip)?);
        let target = self.date(wanted)?.corrected;
        while let Some(id) = next {
            if id == wanted {
                return Ok(true);
            }
            self.line_steps += 1;
            let dated = self.date(id)?;
            if dated.corrected <= target {
                return Ok(false);
            }
            next = dated.first_parent;
        }
        Ok(false)
    }

    /// The raw committer time and the parents of `id`, in their written order.
    fn read(&mut self, id: gix::ObjectId) -> Result<Pending, GitError> {
        self.reads += 1;
        let commit = self
            .repo
            .find_commit(id)
            .map_err(|e| op_failed(format!("read commit {id}"), e))?;
        let decoded = commit
            .decode()
            .map_err(|e| op_failed(format!("decode commit {id}"), e))?;
        let time_error = |cause: &dyn std::fmt::Display| GitError::CommitTime {
            commit: id.to_string(),
            cause: cause.to_string(),
        };
        let committed = decoded
            .committer()
            .map_err(|e| time_error(&e))?
            .time()
            .map_err(|e| time_error(&e))?
            .seconds;
        Ok(Pending {
            id,
            committed,
            parents: decoded.parents().collect(),
            next: 0,
        })
    }

    /// The corrected commit date of `id` and of every ancestor it needs.
    fn date(&mut self, id: gix::ObjectId) -> Result<Dated, GitError> {
        if let Some(dated) = self.memo.get(&id) {
            return Ok(*dated);
        }
        let mut stack = vec![self.read(id)?];
        while let Some(top) = stack.last_mut() {
            while top
                .parents
                .get(top.next)
                .is_some_and(|p| self.memo.contains_key(p))
            {
                top.next += 1;
            }
            if let Some(&parent) = top.parents.get(top.next) {
                let pending = self.read(parent)?;
                stack.push(pending);
                continue;
            }
            let done = stack.pop().expect("the loop holds a top");
            let dated = self.settle(&done)?;
            self.memo.insert(done.id, dated);
        }
        Ok(self.memo[&id])
    }

    /// Dates `pending`, whose parents are all dated.
    fn settle(&self, pending: &Pending) -> Result<Dated, GitError> {
        let newest_parent = pending.parents.iter().map(|p| self.memo[p].corrected).max();
        let corrected = match newest_parent {
            // 0 stays free to mean "no git", so a root at or before the epoch is 1.
            None => pending.committed.max(1),
            Some(newest) => newest
                .checked_add(1)
                .ok_or_else(|| GitError::CommitTime {
                    commit: pending.id.to_string(),
                    cause: format!(
                        "one past its newest parent's date {newest} does not fit in i64"
                    ),
                })?
                .max(pending.committed),
        };
        Ok(Dated {
            corrected,
            committed: pending.committed,
            first_parent: pending.parents.first().copied(),
        })
    }
}

/// `repo_root` opened as [`open_worktree`] opens it, refused when shallow:
/// a cut history gives a wrong date.
fn open_full_history(repo_root: &Utf8Path) -> Result<gix::Repository, GitError> {
    let repo = open_worktree(repo_root)?;
    if repo.is_shallow() {
        return Err(GitError::ShallowClone {
            root: repo_root.to_owned(),
        });
    }
    Ok(repo)
}

/// The commit `rev` names, through gix's revspec parser, peeled to a commit.
fn resolve_commit(repo: &gix::Repository, rev: &str) -> Result<gix::ObjectId, GitError> {
    Ok(repo
        .rev_parse_single(rev)
        .map_err(|e| op_failed(format!("rev-parse {rev}"), e))?
        .object()
        .map_err(|e| op_failed(format!("read object {rev}"), e))?
        .peel_to_commit()
        .map_err(|e| op_failed(format!("peel {rev} to commit"), e))?
        .id)
}

/// The git-axis number of `rev`: git's corrected commit date (the
/// commit-graph generation number v2), in UTC seconds. A commit with no
/// parent has its committer time, or 1 when that time is 0 or earlier; any
/// other commit has the larger of its committer time and one more than the
/// largest date among ALL its parents. It depends only on the commit and its
/// ancestors, so a commit older than, or between, others already dated gets
/// its own place among them.
///
/// Iterative and memoised: one read per ancestor.
///
/// # Errors
/// [`GitError::NotAGitRepo`] / [`GitError::ShallowClone`] on a bad root;
/// [`GitError::CommitTime`] when a committer time cannot be read as i64
/// seconds or a date overflows; [`GitError::Command`] for an unknown `rev`
/// or an unreadable commit.
pub fn corrected_commit_date(repo_root: &Utf8Path, rev: &str) -> Result<i64, GitError> {
    CommitDates::open(repo_root)?.corrected(rev)
}

/// Every commit on the first-parent line of `rev`, oldest first, with its
/// corrected and raw committer dates. Corrected dates rise strictly along
/// the line, since each commit is dated after its first parent.
///
/// # Errors
/// As [`corrected_commit_date`].
pub fn first_parent_dates(repo_root: &Utf8Path, rev: &str) -> Result<Vec<CommitDate>, GitError> {
    CommitDates::open(repo_root)?.first_parent_dates(rev)
}

/// Whether `commit` is on the first-parent line of `tip`, `tip` itself
/// included: see [`CommitDates::is_on_first_parent_line`]. It dates both
/// revs, so it reads the history below `tip`.
///
/// # Errors
/// As [`corrected_commit_date`], for either rev.
pub fn is_on_first_parent_line(
    repo_root: &Utf8Path,
    tip: &str,
    commit: &str,
) -> Result<bool, GitError> {
    CommitDates::open(repo_root)?.is_on_first_parent_line(tip, commit)
}

/// Whether `wanted` is `tip` itself or in its history, through any parent.
pub(crate) fn reaches(
    git: &gix::Repository,
    tip: &str,
    wanted: gix::ObjectId,
) -> Result<bool, GitError> {
    let walk_failed = |cause: &dyn std::fmt::Display| GitError::Command {
        args: format!("rev-walk {tip}"),
        code: None,
        stderr: cause.to_string(),
    };
    let tip = gix::ObjectId::from_hex(tip.as_bytes()).map_err(|e| walk_failed(&e))?;
    let walk = git.rev_walk([tip]).all().map_err(|e| walk_failed(&e))?;
    for info in walk {
        if info.map_err(|e| walk_failed(&e))?.id == wanted {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Answers which commits one commit holds in its history. The repository
/// answers in [`branch_base`]; a logic test hands in a small fake, so
/// [`newest_held_snapshot`] is tested with no repository.
pub trait CommitHistory {
    /// Which of `candidates` are `commit` itself or in its history, through
    /// any parent, read in one walk of that history: one walk per candidate
    /// would read the whole history again for each one it does not hold. A
    /// commit the history does not hold is never an ancestor.
    ///
    /// # Errors
    /// Whatever reading the history fails with.
    fn held<'a>(
        &self,
        commit: &str,
        candidates: &[&'a str],
    ) -> Result<std::collections::HashSet<&'a str>, GitError>;
}

/// The repository's own history, read by a gix walk over every parent.
struct RepoHistory {
    repo: gix::Repository,
}

impl CommitHistory for RepoHistory {
    fn held<'a>(
        &self,
        commit: &str,
        candidates: &[&'a str],
    ) -> Result<std::collections::HashSet<&'a str>, GitError> {
        let mut wanted: std::collections::HashMap<gix::ObjectId, Vec<&'a str>> =
            std::collections::HashMap::new();
        for candidate in candidates {
            if let Some(id) = gix::ObjectId::from_hex(candidate.as_bytes())
                .ok()
                .filter(|id| self.repo.has_object(id))
            {
                wanted.entry(id).or_default().push(candidate);
            }
        }
        let mut held = std::collections::HashSet::new();
        if wanted.is_empty() {
            return Ok(held);
        }
        let walk_failed = |cause: &dyn std::fmt::Display| GitError::Command {
            args: format!("rev-walk {commit}"),
            code: None,
            stderr: cause.to_string(),
        };
        let tip = gix::ObjectId::from_hex(commit.as_bytes()).map_err(|e| walk_failed(&e))?;
        let walk = self
            .repo
            .rev_walk([tip])
            .all()
            .map_err(|e| walk_failed(&e))?;
        for info in walk {
            let id = info.map_err(|e| walk_failed(&e))?.id;
            if let Some(found) = wanted.remove(&id) {
                held.extend(found);
                if wanted.is_empty() {
                    break;
                }
            }
        }
        Ok(held)
    }
}

/// The newest of `snapshots` whose commit `base` holds: `base` itself or one
/// of its ancestors. Each snapshot is its key and its commit hash; the
/// largest key is the newest. A newer snapshot whose commit `base` does not
/// hold is passed over, so the answer never names a commit after `base`.
///
/// # Errors
/// The first error `history` gives; a failed read is never read as "not held".
pub fn newest_held_snapshot<K: Ord + Copy>(
    history: &impl CommitHistory,
    base: &str,
    snapshots: &[(K, &str)],
) -> Result<Option<K>, GitError> {
    if snapshots.is_empty() {
        return Ok(None);
    }
    let commits: Vec<&str> = snapshots.iter().map(|(_, commit)| *commit).collect();
    let held = history.held(base, &commits)?;
    Ok(snapshots
        .iter()
        .filter(|(_, commit)| held.contains(commit))
        .map(|(key, _)| *key)
        .max())
}

/// Where a branch was cut from main, and the main snapshot it starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchBase<K> {
    /// The merge-base of the branch head and main, as a full hash.
    pub merge_base: String,
    /// The newest main snapshot whose commit is the merge-base or one of its
    /// ancestors, or `None` when no snapshot is.
    pub snapshot: Option<K>,
}

/// The merge-base of `branch_head` and `main` in `repo_root`, and the newest
/// of `snapshots` (main's ingested snapshots, each its key and commit hash)
/// whose commit the merge-base holds: see [`newest_held_snapshot`]. Both revs
/// go through gix's revspec parser and are peeled to commits. When several
/// merge-bases tie, gix's best one is taken. `None` when the two histories
/// share no commit.
///
/// # Errors
/// [`GitError::NotAGitRepo`] / [`GitError::ShallowClone`] on a bad root: a cut
/// history cannot name the merge-base. [`GitError::Command`] for an unknown
/// rev, a failed merge-base search or a failed history walk.
pub fn branch_base<K: Ord + Copy>(
    repo_root: &Utf8Path,
    branch_head: &str,
    main: &str,
    snapshots: &[(K, &str)],
) -> Result<Option<BranchBase<K>>, GitError> {
    let repo = open_full_history(repo_root)?;
    let head = resolve_commit(&repo, branch_head)?;
    let main_tip = resolve_commit(&repo, main)?;
    let merge_base = match repo.merge_base(head, main_tip) {
        Ok(id) => id.detach().to_string(),
        Err(gix::repository::merge_base::Error::NotFound { .. }) => return Ok(None),
        Err(e) => return Err(op_failed(format!("merge-base {branch_head} {main}"), e)),
    };
    let snapshot = newest_held_snapshot(&RepoHistory { repo }, &merge_base, snapshots)?;
    Ok(Some(BranchBase {
        merge_base,
        snapshot,
    }))
}

/// What `HEAD` names in a work tree. Ingest compares it against the declared
/// branch, so every state that is not a local branch stays distinguishable
/// rather than collapsing into a name that could accidentally match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckedOut {
    /// `HEAD` is attached to `refs/heads/<name>`, born or unborn.
    Branch(String),
    /// `HEAD` is attached to a ref outside `refs/heads`; carries the full name.
    OtherRef(String),
    /// `HEAD` points straight at an object; carries its full hash.
    Detached {
        /// The object `HEAD` points to.
        commit: String,
    },
}

impl CheckedOut {
    /// Whether this is exactly the local branch `branch`.
    #[must_use]
    pub fn is_branch(&self, branch: &str) -> bool {
        matches!(self, Self::Branch(name) if name == branch)
    }
}

impl std::fmt::Display for CheckedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Branch(name) => write!(f, "branch `{name}`"),
            Self::OtherRef(name) => write!(f, "non-branch ref `{name}`"),
            Self::Detached { commit } => write!(f, "detached HEAD at `{commit}`"),
        }
    }
}

/// What `HEAD` names in `repo_root`'s work tree. Reads refs only; runs nothing.
///
/// # Errors
/// [`GitError::NotAGitRepo`] on a non-git root; [`GitError::Command`] when
/// `HEAD` cannot be read.
pub fn checked_out_branch(repo_root: &Utf8Path) -> Result<CheckedOut, GitError> {
    let repo = open_worktree(repo_root)?;
    let head = repo.head().map_err(|e| op_failed("read HEAD", e))?;
    Ok(checked_out_of(head.kind))
}

fn checked_out_of(kind: gix::head::Kind) -> CheckedOut {
    let name = match kind {
        gix::head::Kind::Symbolic(reference) => reference.name,
        gix::head::Kind::Unborn(name) => name,
        gix::head::Kind::Detached { target, .. } => {
            return CheckedOut::Detached {
                commit: target.to_string(),
            };
        }
    };
    match name.as_ref().category_and_short_name() {
        Some((gix::reference::Category::LocalBranch, short)) => {
            CheckedOut::Branch(short.to_string())
        }
        _ => CheckedOut::OtherRef(name.as_bstr().to_string()),
    }
}

/// Whether `repo_root`'s work tree has uncommitted changes to tracked files OR
/// untracked files (matching `git status --porcelain --untracked-files=normal`:
/// any status entry = dirty). A dirty tree matches no commit, so recording a
/// snapshot↔ordinal mapping for it would be a lie. The ingest's own guard
/// reads [`dirty_paths_except`] instead, which leaves out the paths the ingest
/// itself ignores.
///
/// The worktree-vs-index comparison runs entirely in-process; external filter
/// drivers are structurally disabled (`open_worktree`), so a hostile
/// `.gitattributes`/`.git/config` filter can never execute. Untracked detection
/// is a filter-free directory walk; `showUntrackedFiles` is forced on regardless
/// of (rejected) repo config, so an untracked-only dirty tree can never
/// masquerade as clean.
///
/// # Errors
/// [`GitError::NotAGitRepo`] on a non-git root; [`GitError::Command`] if the
/// status computation itself fails.
pub fn is_dirty(repo_root: &Utf8Path) -> Result<bool, GitError> {
    Ok(!dirty_paths(repo_root)?.is_empty())
}

/// Every path [`is_dirty`] counts as dirty, root-relative and in path order:
/// changed, staged, deleted and untracked alike. A refusal that names them
/// lets the user see which file the status disagrees on.
///
/// # Errors
/// As [`is_dirty`].
pub fn dirty_paths(repo_root: &Utf8Path) -> Result<Vec<String>, GitError> {
    dirty_paths_except(repo_root, &|_, _| false)
}

/// [`dirty_paths`] less every path `left_out` names, root-relative; its
/// second argument says whether the path is a folder. A folder git reports
/// as one untracked entry is left out when `left_out` names the folder, or
/// else when every file below it is. A rename counts as its two sides, so a
/// file moved to a name left out still counts where it was.
///
/// # Errors
/// As [`is_dirty`].
pub fn dirty_paths_except(
    repo_root: &Utf8Path,
    left_out: &dyn Fn(&Utf8Path, bool) -> bool,
) -> Result<Vec<String>, GitError> {
    let repo = open_worktree(repo_root)?;
    let platform = repo
        .status(gix::progress::Discard)
        .map_err(|e| op_failed("status", e))?
        // Force untracked reporting on (like `--untracked-files=normal`); repo
        // config that would suppress it is already rejected, but this is explicit.
        .untracked_files(gix::status::UntrackedFiles::Collapsed)
        // Rename tracking would report a rename as its destination alone.
        .tree_index_track_renames(gix::status::tree_index::TrackRenames::Disabled)
        .index_worktree_rewrites(None);
    let iter = platform
        .into_iter(Vec::<gix::bstr::BString>::new())
        .map_err(|e| op_failed("status", e))?;
    let mut paths = Vec::new();
    for item in iter {
        let item = item.map_err(|e| op_failed("status", e))?;
        let path = item.location().to_string();
        // gix collapses an untracked folder into one entry, even a tree of
        // empty folders; git tracks no folder, so `git status` calls that
        // tree clean.
        if holds_counted_file(repo_root, Utf8Path::new(&path), left_out) {
            paths.push(path);
        }
    }
    paths.sort();
    paths.dedup();
    Ok(paths)
}

/// Whether root-relative `path` is, or is a folder holding, a file or
/// symlink that `left_out` does not name. A folder `left_out` names is not
/// walked. A path with nothing on disk (a deleted file) counts unless left
/// out. Links are never followed. A folder that cannot be listed is not
/// known to be empty, so it counts.
fn holds_counted_file(
    root: &Utf8Path,
    path: &Utf8Path,
    left_out: &dyn Fn(&Utf8Path, bool) -> bool,
) -> bool {
    let full = root.join(path);
    let is_dir = std::fs::symlink_metadata(full.as_std_path()).is_ok_and(|meta| meta.is_dir());
    if left_out(path, is_dir) {
        return false;
    }
    if !is_dir {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(full.as_std_path()) else {
        return true;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return true;
        };
        let Ok(name) = entry.file_name().into_string() else {
            return true;
        };
        if holds_counted_file(root, &path.join(name), left_out) {
            return true;
        }
    }
    false
}

/// Why a file cannot be read as it was at a pinned commit, or compared with
/// its branch. Each cause is its own variant so a caller can say which, and
/// none of them ever falls back to the file on disk.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PinnedGitError {
    /// No folder is at the repository's path any more.
    #[error("the repository folder {root} is gone")]
    RepoMissing {
        /// The repository's root.
        root: Utf8PathBuf,
    },
    /// The folder is there but holds no readable git repository.
    #[error("{root} is not a git repository Hylla can read")]
    NotAGitRepo {
        /// The repository's root.
        root: Utf8PathBuf,
    },
    /// The commit is missing from a shallow clone, whose history may stop
    /// before it.
    #[error("commit {commit} is not in {root}, a shallow clone that may stop before it")]
    Shallow {
        /// The repository's root.
        root: Utf8PathBuf,
        /// The pinned commit.
        commit: String,
    },
    /// The commit is not in the repository, as after a rebase and a cleanup.
    #[error("commit {commit} is not in the repository at {root}")]
    NotInRepo {
        /// The repository's root.
        root: Utf8PathBuf,
        /// The pinned commit.
        commit: String,
    },
    /// The commit has no file at the path.
    #[error("commit {commit} has no file {path}")]
    NotInCommit {
        /// The pinned commit.
        commit: String,
        /// The path in the repository.
        path: String,
    },
    /// Something other than a file is at the path in that commit: a folder,
    /// a link or a submodule.
    #[error("{path} at commit {commit} is not a file")]
    NotAFile {
        /// The pinned commit.
        commit: String,
        /// The path in the repository.
        path: String,
    },
    /// The commit holds only a Git LFS pointer, so the file's lines are not
    /// in the repository at all.
    #[error("{path} at commit {commit} is stored with Git LFS; the commit holds only a pointer")]
    LfsPointer {
        /// The pinned commit.
        commit: String,
        /// The path in the repository.
        path: String,
    },
    /// The file at that commit is larger than a read may be.
    #[error("{path} at commit {commit} is {size} bytes, more than the {max_bytes} allowed")]
    TooLarge {
        /// The pinned commit.
        commit: String,
        /// The path in the repository.
        path: String,
        /// Its size.
        size: u64,
        /// The limit.
        max_bytes: u64,
    },
    /// The branch a link was made on no longer exists, so there is nothing
    /// to compare with.
    #[error("branch {branch} no longer exists in {root}")]
    BranchGone {
        /// The repository's root.
        root: Utf8PathBuf,
        /// The branch.
        branch: String,
    },
    /// An id, path or branch name that cannot name anything in a repository.
    #[error("{what} {value:?} is malformed: {reason}")]
    Malformed {
        /// Which input: `commit`, `path` or `branch`.
        what: &'static str,
        /// The value as given.
        value: String,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// Any other failure reading the repository, with its cause.
    #[error("reading {root} failed at `{op}`: {cause}")]
    Unreadable {
        /// The repository's root.
        root: Utf8PathBuf,
        /// What was being read.
        op: String,
        /// The cause, for the person.
        cause: String,
    },
}

/// A file's bytes as one commit holds them, and the id of that blob.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommittedBlob {
    /// Full hex id of the blob.
    pub oid: String,
    /// Its bytes, exactly as committed: line endings and filters are what
    /// was stored, never what a checkout would write.
    pub bytes: Vec<u8>,
}

/// The first line every Git LFS pointer carries; compared as a plain string,
/// as the format requires.
const LFS_VERSION_LINE: &[u8] = b"version https://git-lfs.github.com/spec/v1\n";

/// A pointer is always under this many bytes.
const LFS_POINTER_MAX: usize = 1024;

/// Whether `bytes` are a Git LFS pointer rather than a file's content: under
/// 1024 bytes, opening with the spec's version line.
#[must_use]
pub fn is_lfs_pointer(bytes: &[u8]) -> bool {
    bytes.len() < LFS_POINTER_MAX && bytes.starts_with(LFS_VERSION_LINE)
}

/// The repository at `repo_root`, opened as [`open_worktree`] opens one, with
/// a folder that is not there told apart from one that holds no repository.
fn open_pinned(repo_root: &Utf8Path) -> Result<gix::Repository, PinnedGitError> {
    count_open(repo_root);
    match std::fs::symlink_metadata(repo_root.as_std_path()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(PinnedGitError::RepoMissing {
                root: repo_root.to_owned(),
            });
        }
        _ => {}
    }
    open_hardened(repo_root).map_err(|_| PinnedGitError::NotAGitRepo {
        root: repo_root.to_owned(),
    })
}

/// `repo_path` checked as a path inside a repository: relative, `/`-separated,
/// with no empty, `.` or `..` part, so it names one entry of a tree.
fn checked_repo_path(repo_path: &str) -> Result<&str, PinnedGitError> {
    let bad = |reason| PinnedGitError::Malformed {
        what: "path",
        value: repo_path.to_owned(),
        reason,
    };
    if repo_path.is_empty() || repo_path.starts_with('/') {
        return Err(bad("it must be relative to the repository root"));
    }
    if repo_path.contains('\\') || repo_path.contains('\0') {
        return Err(bad("it must use / between its parts"));
    }
    if repo_path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(bad("every part must be a plain name"));
    }
    Ok(repo_path)
}

fn checked_oid(what: &'static str, hex: &str) -> Result<gix::ObjectId, PinnedGitError> {
    let bad = |reason| PinnedGitError::Malformed {
        what,
        value: hex.to_owned(),
        reason,
    };
    if hex.len() != 40 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(bad("it must be 40 lowercase hex digits"));
    }
    gix::ObjectId::from_hex(hex.as_bytes()).map_err(|_| bad("it is not an object id"))
}

/// The tree entry at `repo_path` in the tree of `commit`, or `None` when the
/// tree has nothing there.
fn entry_in(
    root: &Utf8Path,
    commit: &gix::Commit<'_>,
    repo_path: &str,
) -> Result<Option<(gix::objs::tree::EntryMode, gix::ObjectId)>, PinnedGitError> {
    let unreadable = |op: &str, e: &dyn std::fmt::Display| PinnedGitError::Unreadable {
        root: root.to_owned(),
        op: op.to_owned(),
        cause: e.to_string(),
    };
    let tree = commit
        .tree()
        .map_err(|e| unreadable("read the commit's tree", &e))?;
    let entry = tree
        .lookup_entry(repo_path.split('/'))
        .map_err(|e| unreadable("look up the path", &e))?;
    Ok(entry.map(|e| (e.mode(), e.object_id())))
}

/// The bytes `repo_path` had at `commit` in the repository at `repo_root`,
/// read from the commit's own tree. The work tree, the index and status are
/// never read, so an edit on disk can never be returned as the pinned file.
///
/// Refused before reading when the blob is over `max_bytes`, and refused
/// after reading when it is a Git LFS pointer: those bytes are not the file.
///
/// # Errors
/// Every [`PinnedGitError`] but [`PinnedGitError::BranchGone`].
pub fn blob_at(
    repo_root: &Utf8Path,
    commit: &str,
    repo_path: &str,
    max_bytes: u64,
) -> Result<CommittedBlob, PinnedGitError> {
    let repo_path = checked_repo_path(repo_path)?;
    let oid = checked_oid("commit", commit)?;
    let repo = open_pinned(repo_root)?;
    let unreadable = |op: &str, e: &dyn std::fmt::Display| PinnedGitError::Unreadable {
        root: repo_root.to_owned(),
        op: op.to_owned(),
        cause: e.to_string(),
    };
    let object = repo
        .try_find_object(oid)
        .map_err(|e| unreadable("find the commit", &e))?;
    let Some(object) = object else {
        return Err(if repo.is_shallow() {
            PinnedGitError::Shallow {
                root: repo_root.to_owned(),
                commit: commit.to_owned(),
            }
        } else {
            PinnedGitError::NotInRepo {
                root: repo_root.to_owned(),
                commit: commit.to_owned(),
            }
        });
    };
    let found = object
        .try_into_commit()
        .map_err(|_| PinnedGitError::Malformed {
            what: "commit",
            value: commit.to_owned(),
            reason: "it names an object that is not a commit",
        })?;
    let (mode, blob) =
        entry_in(repo_root, &found, repo_path)?.ok_or_else(|| PinnedGitError::NotInCommit {
            commit: commit.to_owned(),
            path: repo_path.to_owned(),
        })?;
    if !mode.is_blob() {
        return Err(PinnedGitError::NotAFile {
            commit: commit.to_owned(),
            path: repo_path.to_owned(),
        });
    }
    let size = repo
        .find_header(blob)
        .map_err(|e| unreadable("size the file", &e))?
        .size();
    if size > max_bytes {
        return Err(PinnedGitError::TooLarge {
            commit: commit.to_owned(),
            path: repo_path.to_owned(),
            size,
            max_bytes,
        });
    }
    let bytes = repo
        .find_blob(blob)
        .map_err(|e| unreadable("read the file", &e))?
        .take_data();
    if is_lfs_pointer(&bytes) {
        return Err(PinnedGitError::LfsPointer {
            commit: commit.to_owned(),
            path: repo_path.to_owned(),
        });
    }
    Ok(CommittedBlob {
        oid: blob.to_string(),
        bytes,
    })
}

/// The id of the file at `repo_path` in the tree of the commit `branch`'s
/// head points at, or `None` when that tree holds no file there. Only refs
/// and objects are read: the work tree, the index and status never are, so
/// uncommitted work cannot make a link look changed or unchanged.
///
/// # Errors
/// [`PinnedGitError::BranchGone`] when `refs/heads/<branch>` is not there;
/// [`PinnedGitError::RepoMissing`], [`PinnedGitError::NotAGitRepo`],
/// [`PinnedGitError::Malformed`] and [`PinnedGitError::Unreadable`].
pub fn blob_oid_at_branch_head(
    repo_root: &Utf8Path,
    branch: &str,
    repo_path: &str,
) -> Result<Option<String>, PinnedGitError> {
    let repo = open_pinned(repo_root)?;
    oid_at_branch_head(&repo, repo_root, branch, repo_path)
}

/// [`blob_oid_at_branch_head`] for each `(branch, repo_path)` of one
/// repository, in order, through ONE open of it: a card with many links into
/// one repository costs one open, never one per link.
///
/// # Errors
/// The open's own errors, for the whole call; each entry's errors are its
/// own, as [`blob_oid_at_branch_head`] gives them.
pub fn blob_oids_at_branch_heads(
    repo_root: &Utf8Path,
    wanted: &[(&str, &str)],
) -> Result<Vec<Result<Option<String>, PinnedGitError>>, PinnedGitError> {
    let repo = open_pinned(repo_root)?;
    Ok(wanted
        .iter()
        .map(|(branch, repo_path)| oid_at_branch_head(&repo, repo_root, branch, repo_path))
        .collect())
}

fn oid_at_branch_head(
    repo: &gix::Repository,
    repo_root: &Utf8Path,
    branch: &str,
    repo_path: &str,
) -> Result<Option<String>, PinnedGitError> {
    let repo_path = checked_repo_path(repo_path)?;
    let name = format!("refs/heads/{branch}");
    let full: gix::refs::FullName =
        name.as_str()
            .try_into()
            .map_err(|_| PinnedGitError::Malformed {
                what: "branch",
                value: branch.to_owned(),
                reason: "it is not a valid branch name",
            })?;
    let unreadable = |op: &str, e: &dyn std::fmt::Display| PinnedGitError::Unreadable {
        root: repo_root.to_owned(),
        op: op.to_owned(),
        cause: e.to_string(),
    };
    let mut reference = repo
        .try_find_reference(&full)
        .map_err(|e| unreadable("find the branch", &e))?
        .ok_or_else(|| PinnedGitError::BranchGone {
            root: repo_root.to_owned(),
            branch: branch.to_owned(),
        })?;
    let head = reference
        .peel_to_commit()
        .map_err(|e| unreadable("read the branch's head commit", &e))?;
    Ok(entry_in(repo_root, &head, repo_path)?
        .filter(|(mode, _)| mode.is_blob())
        .map(|(_, oid)| oid.to_string()))
}

/// What `HEAD` names, read in one open of the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadState {
    /// The commit `HEAD` resolves to, or `None` before the first commit.
    pub commit: Option<String>,
    /// What `HEAD` is attached to.
    pub checked_out: CheckedOut,
}

/// The commit and branch `HEAD` names in `repo_root`, from one open.
///
/// # Errors
/// [`PinnedGitError::RepoMissing`], [`PinnedGitError::NotAGitRepo`] and
/// [`PinnedGitError::Unreadable`].
pub fn head_state(repo_root: &Utf8Path) -> Result<HeadState, PinnedGitError> {
    let repo = open_pinned(repo_root)?;
    let head = repo.head().map_err(|e| PinnedGitError::Unreadable {
        root: repo_root.to_owned(),
        op: "read HEAD".to_owned(),
        cause: e.to_string(),
    })?;
    let commit = head.id().map(|id| id.detach().to_string());
    Ok(HeadState {
        commit,
        checked_out: checked_out_of(head.kind),
    })
}

/// Whether `repo_path` differs from what `commit` holds there, in the index
/// (staged) or in the work tree (not yet staged). Only this one path is
/// compared. A work-tree file differing only as the repository's own
/// line-ending rules write it is not an edit, as `git status` agrees. The
/// filter drivers stay off, as `open_worktree` describes.
///
/// # Errors
/// [`PinnedGitError::Malformed`] for a bad path or commit, the open errors
/// of [`head_state`], and [`PinnedGitError::Unreadable`] when the commit or
/// the status cannot be read.
pub fn uncommitted_edits(
    repo_root: &Utf8Path,
    commit: &str,
    repo_path: &str,
) -> Result<bool, PinnedGitError> {
    let repo_path = checked_repo_path(repo_path)?;
    let oid = checked_oid("commit", commit)?;
    let repo = open_pinned(repo_root)?;
    let unreadable = |op: &str, e: &dyn std::fmt::Display| PinnedGitError::Unreadable {
        root: repo_root.to_owned(),
        op: op.to_owned(),
        cause: e.to_string(),
    };
    let tree = repo
        .find_commit(oid)
        .map_err(|e| unreadable("find the commit", &e))?
        .tree_id()
        .map_err(|e| unreadable("read the commit's tree", &e))?
        .detach();
    // `literal`: a name holding `*`, `?` or `[` is the file's own name, never
    // a pattern that could match another file or miss this one. Narrowed to
    // the one path, a move of it reads as its deletion here; unnarrowed,
    // status pairs it into a rename found under the new name.
    let pattern: gix::bstr::BString = format!(":(literal){repo_path}").into();
    let mut items = repo
        .status(gix::progress::Discard)
        .map_err(|e| unreadable("status", &e))?
        .head_tree(tree)
        .untracked_files(gix::status::UntrackedFiles::Files)
        .into_iter([pattern])
        .map_err(|e| unreadable("status", &e))?;
    match items.next() {
        Some(item) => item.map(|_| true).map_err(|e| unreadable("status", &e)),
        None => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use camino::Utf8PathBuf;
    use gix::ObjectId;
    use std::time::{Duration, SystemTime};
    use tempfile::TempDir;

    /// Utf8 path of a `TempDir`.
    fn path(dir: &TempDir) -> Utf8PathBuf {
        Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 temp path")
    }

    /// Deterministic committer/author for fixture commits (no config lookup).
    fn osig() -> gix::actor::Signature {
        gix::actor::Signature {
            name: "T".into(),
            email: "t@t.test".into(),
            time: gix::date::Time {
                seconds: 1_700_000_000,
                offset: 0,
            },
        }
    }

    /// Same identity, borrowed, for the ref-updating [`commit_head`] path.
    fn sig() -> gix::actor::SignatureRef<'static> {
        gix::actor::SignatureRef {
            name: "T".into(),
            email: "t@t.test".into(),
            time: "1700000000 +0000",
        }
    }

    /// `gix init` a fresh non-bare repo, returning its tempdir + Utf8 root.
    fn init_repo() -> (TempDir, Utf8PathBuf) {
        let dir = TempDir::new().expect("tempdir");
        let root = path(&dir);
        gix::init(root.as_std_path()).expect("gix init");
        (dir, root)
    }

    /// Plain (trusted-fixture) open — distinct from the hardened production
    /// [`open_worktree`]; used only to author objects into the test repo.
    fn open(root: &Utf8Path) -> gix::Repository {
        gix::open(root.as_std_path()).expect("gix open fixture")
    }

    /// Write the empty tree, returning its id (topology-only fixtures).
    fn empty_tree(repo: &gix::Repository) -> ObjectId {
        repo.write_object(gix::objs::Tree::empty())
            .expect("write empty tree")
            .detach()
    }

    /// Write a single-blob tree `{name -> content}`, returning its id.
    fn blob_tree(repo: &gix::Repository, name: &str, content: &str) -> ObjectId {
        let oid = repo.write_blob(content).expect("write blob").detach();
        let tree = gix::objs::Tree {
            entries: vec![gix::objs::tree::Entry {
                mode: gix::objs::tree::EntryKind::Blob.into(),
                filename: name.into(),
                oid,
            }],
        };
        repo.write_object(&tree).expect("write tree").detach()
    }

    /// Write a commit OBJECT with explicit parents (no ref update) — full
    /// topology control for merge/first-parent fixtures.
    fn raw_commit(
        repo: &gix::Repository,
        msg: &str,
        tree: ObjectId,
        parents: &[ObjectId],
    ) -> ObjectId {
        let commit = gix::objs::Commit {
            message: msg.into(),
            tree,
            author: osig(),
            committer: osig(),
            encoding: None,
            parents: parents.iter().copied().collect(),
            extra_headers: Vec::new(),
        };
        repo.write_object(&commit).expect("write commit").detach()
    }

    /// Commit `tree` onto `HEAD` (updates the ref), returning the commit id.
    fn commit_head(
        repo: &gix::Repository,
        msg: &str,
        tree: ObjectId,
        parents: &[ObjectId],
    ) -> ObjectId {
        repo.commit_as(sig(), sig(), "HEAD", msg, tree, parents.iter().copied())
            .expect("commit HEAD")
            .detach()
    }

    /// Persist an on-disk index (`.git/index`) matching `tree`, so a matching
    /// worktree reads as clean.
    fn write_index_from_tree(repo: &gix::Repository, tree: ObjectId) {
        let mut idx = repo
            .index_from_tree(tree.as_ref())
            .expect("index from tree");
        idx.write(gix::index::write::Options::default())
            .expect("write index");
    }

    /// Write a worktree file under `root` (fixture I/O).
    fn write(root: &Utf8Path, file: &str, contents: &str) {
        std::fs::write(root.join(file).as_std_path(), contents).expect("write worktree file");
    }

    /// Append raw text to the repo-local `.git/config`.
    fn append_git_config(root: &Utf8Path, text: &str) {
        use std::io::Write;
        let cfg = root.join(".git").join("config");
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(cfg.as_std_path())
            .expect("open .git/config");
        f.write_all(text.as_bytes()).expect("append config");
    }

    /// Force a tracked file's mtime into the future so gix must re-hash its
    /// content (rather than trusting stat), driving the worktree-vs-index filter
    /// pipeline — the code path that would run an external filter driver.
    fn bump_mtime_future(root: &Utf8Path, file: &str) {
        let f = std::fs::File::open(root.join(file).as_std_path()).expect("open for mtime");
        f.set_modified(SystemTime::now() + Duration::from_secs(600))
            .expect("set mtime");
    }

    /// A commit OBJECT committed at `seconds` UTC with explicit parents.
    fn commit_at(repo: &gix::Repository, seconds: i64, parents: &[ObjectId]) -> ObjectId {
        let who = gix::actor::Signature {
            time: gix::date::Time { seconds, offset: 0 },
            ..osig()
        };
        let commit = gix::objs::Commit {
            message: format!("at {seconds}").into(),
            tree: empty_tree(repo),
            author: who.clone(),
            committer: who,
            encoding: None,
            parents: parents.iter().copied().collect(),
            extra_headers: Vec::new(),
        };
        repo.write_object(&commit).expect("write commit").detach()
    }

    fn corrected(root: &Utf8Path, id: ObjectId) -> i64 {
        corrected_commit_date(root, &id.to_string()).expect("corrected date")
    }

    #[test]
    fn corrected_date_of_a_rising_line_is_its_committer_times() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let c1 = commit_at(&repo, 1_000, &[]);
        let c2 = commit_at(&repo, 2_000, &[c1]);
        let c3 = commit_at(&repo, 3_000, &[c2]);
        assert_eq!(corrected(&root, c1), 1_000);
        assert_eq!(corrected(&root, c2), 2_000);
        assert_eq!(corrected(&root, c3), 3_000);
    }

    #[test]
    fn corrected_date_of_a_child_in_its_parents_second_is_one_more() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let c1 = commit_at(&repo, 1_000, &[]);
        let c2 = commit_at(&repo, 1_000, &[c1]);
        let c3 = commit_at(&repo, 1_000, &[c2]);
        assert_eq!(corrected(&root, c2), 1_001);
        assert_eq!(corrected(&root, c3), 1_002);
    }

    #[test]
    fn corrected_date_of_a_child_older_than_its_parent_is_one_more_than_the_parent() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let c1 = commit_at(&repo, 2_000, &[]);
        let c2 = commit_at(&repo, 1_500, &[c1]);
        assert_eq!(corrected(&root, c2), 2_001);
    }

    #[test]
    fn corrected_date_of_a_merge_follows_its_newer_second_parent() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let base = commit_at(&repo, 100, &[]);
        let main = commit_at(&repo, 200, &[base]);
        let side = commit_at(&repo, 500, &[base]);
        let merge = commit_at(&repo, 300, &[main, side]);
        assert_eq!(corrected(&root, merge), 501);
    }

    #[test]
    fn corrected_date_of_an_octopus_merge_reads_every_parent() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let base = commit_at(&repo, 100, &[]);
        let p1 = commit_at(&repo, 150, &[base]);
        let p2 = commit_at(&repo, 400, &[base]);
        let p3 = commit_at(&repo, 900, &[base]);
        let p4 = commit_at(&repo, 300, &[base]);
        let octopus = commit_at(&repo, 200, &[p1, p2, p3, p4]);
        assert_eq!(corrected(&root, octopus), 901);
    }

    #[test]
    fn corrected_date_of_a_root_at_or_before_the_epoch_is_one() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let at_zero = commit_at(&repo, 0, &[]);
        let before = commit_at(&repo, -50, &[]);
        let child = commit_at(&repo, 0, &[at_zero]);
        assert_eq!(corrected(&root, at_zero), 1);
        assert_eq!(corrected(&root, before), 1);
        assert_eq!(corrected(&root, child), 2);
    }

    /// A history with a merge whose side is newer, equal seconds and a
    /// backward time: `(commits by name, first-parent line oldest first)`.
    fn tangled_history(repo: &gix::Repository) -> (Vec<ObjectId>, Vec<ObjectId>) {
        let c1 = commit_at(repo, 1_000, &[]);
        let c2 = commit_at(repo, 1_000, &[c1]);
        let side = commit_at(repo, 5_000, &[c1]);
        let c3 = commit_at(repo, 900, &[c2]);
        let merge = commit_at(repo, 1_000, &[c3, side]);
        let c4 = commit_at(repo, 1_000, &[merge]);
        let c5 = commit_at(repo, 500, &[c4]);
        (
            vec![c1, c2, side, c3, merge, c4, c5],
            vec![c1, c2, c3, merge, c4, c5],
        )
    }

    #[test]
    fn corrected_date_does_not_depend_on_what_was_asked_before() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let (all, _) = tangled_history(&repo);
        let alone: Vec<i64> = all.iter().map(|id| corrected(&root, *id)).collect();
        assert_eq!(alone, vec![1_000, 1_001, 5_000, 1_002, 5_001, 5_002, 5_003]);

        let mut tip_first = CommitDates::open(&root).expect("open");
        let mut asked: Vec<i64> = all
            .iter()
            .rev()
            .map(|id| tip_first.date(*id).expect("date").corrected)
            .collect();
        asked.reverse();
        assert_eq!(asked, alone, "asked tip first, after other commits");

        let mut root_first = CommitDates::open(&root).expect("open");
        let asked: Vec<i64> = all
            .iter()
            .map(|id| root_first.date(*id).expect("date").corrected)
            .collect();
        assert_eq!(asked, alone, "asked root first, after other commits");
    }

    #[test]
    fn first_parent_dates_rise_strictly_over_equal_and_backward_times() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let (_, line) = tangled_history(&repo);
        let tip = line.last().expect("a line").to_string();
        let dates = first_parent_dates(&root, &tip).expect("dates");

        let hashes: Vec<String> = line.iter().map(ToString::to_string).collect();
        let got: Vec<String> = dates.iter().map(|d| d.hash.clone()).collect();
        assert_eq!(
            got, hashes,
            "the first-parent line, oldest first, side excluded"
        );
        let committed: Vec<i64> = dates.iter().map(|d| d.committed).collect();
        assert_eq!(committed, vec![1_000, 1_000, 900, 1_000, 1_000, 500]);
        assert!(
            dates.windows(2).all(|w| w[0].corrected < w[1].corrected),
            "corrected dates rise strictly: {dates:?}"
        );
        for date in &dates {
            assert_eq!(
                date.corrected,
                corrected_commit_date(&root, &date.hash).expect("alone"),
                "the line's date of {} is its date asked alone",
                date.hash
            );
        }
    }

    #[test]
    fn is_on_first_parent_line_excludes_merged_sides_and_descendants() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let base = commit_at(&repo, 100, &[]);
        let main = commit_at(&repo, 200, &[base]);
        let side = commit_at(&repo, 300, &[base]);
        let merge = commit_at(&repo, 400, &[main, side]);
        let on = |tip: ObjectId, commit: ObjectId| {
            is_on_first_parent_line(&root, &tip.to_string(), &commit.to_string()).expect("check")
        };
        assert!(on(merge, merge));
        assert!(on(merge, main));
        assert!(on(merge, base));
        assert!(!on(merge, side), "a merged side is not on the line");
        assert!(!on(main, merge), "a descendant is not on the line");
    }

    /// Corrected dates rise strictly along a line, so the check stops at the
    /// first line commit dated at or below the one asked about, however long
    /// the line below it is.
    #[test]
    fn is_on_first_parent_line_stops_at_the_first_commit_dated_at_or_below() {
        const LENGTH: usize = 1_000;
        let (_d, root) = init_repo();
        let repo = open(&root);
        let mut line = vec![commit_at(&repo, 1_000, &[])];
        for i in 1..LENGTH {
            let seconds = 1_000 + i64::try_from(i).expect("fits");
            line.push(commit_at(&repo, seconds, &[line[i - 1]]));
        }
        let tip = line[LENGTH - 1].to_string();
        // Off the line, branched four commits below the tip: dated one past
        // its parent, so equal to the next line commit's date.
        let side = commit_at(&repo, 0, &[line[LENGTH - 5]]);

        let mut dates = CommitDates::open(&root).expect("open");
        assert!(
            !dates
                .is_on_first_parent_line(&tip, &side.to_string())
                .expect("check")
        );
        assert_eq!(
            dates.line_steps, 4,
            "the walk stops at the line commit dated equal to the side, not at the root"
        );

        let mut dates = CommitDates::open(&root).expect("open");
        let deep = line[10].to_string();
        assert!(dates.is_on_first_parent_line(&tip, &deep).expect("check"));
        assert_eq!(
            dates.line_steps,
            LENGTH - 11,
            "a commit on the line ends the walk"
        );
    }

    /// The measure of the handle: dating every commit of a history one by
    /// one through one handle reads each commit once in all, where a fresh
    /// open per commit reads each commit's whole ancestry again.
    #[test]
    fn one_handle_dates_many_commits_with_one_read_per_commit() {
        const LENGTH: usize = 300;
        let (_d, root) = init_repo();
        let repo = open(&root);
        let (tangled, _) = tangled_history(&repo);
        let mut all = tangled.clone();
        let mut tip = *tangled.last().expect("a history");
        for i in 0..LENGTH {
            tip = commit_at(&repo, 2_000 + i64::try_from(i).expect("fits"), &[tip]);
            all.push(tip);
        }

        let mut batch = CommitDates::open(&root).expect("open");
        let batched: Vec<i64> = all
            .iter()
            .map(|id| batch.corrected(&id.to_string()).expect("date"))
            .collect();
        assert_eq!(batch.reads, all.len(), "each commit is read once in all");

        let mut fresh_reads = 0;
        let alone: Vec<i64> = all
            .iter()
            .map(|id| {
                let mut once = CommitDates::open(&root).expect("open");
                let date = once.corrected(&id.to_string()).expect("date");
                fresh_reads += once.reads;
                date
            })
            .collect();
        assert_eq!(batched, alone, "the handle dates as a fresh open does");
        // The tangled history's seven commits have 1, 2, 2, 3, 5, 6, 7
        // ancestors (themselves included); each line commit after it adds one.
        let tangled_reads = 1 + 2 + 2 + 3 + 5 + 6 + 7;
        let line_reads: usize = (1..=LENGTH).map(|i| 7 + i).sum();
        assert_eq!(fresh_reads, tangled_reads + line_reads);
    }

    #[test]
    fn corrected_dates_refuse_a_shallow_clone() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let c1 = commit_at(&repo, 100, &[]);
        let c2 = commit_at(&repo, 200, &[c1]);
        std::fs::write(
            root.join(".git").join("shallow").as_std_path(),
            format!("{c2}\n"),
        )
        .expect("write .git/shallow");
        let rev = c2.to_string();
        assert!(matches!(
            corrected_commit_date(&root, &rev),
            Err(GitError::ShallowClone { .. })
        ));
        assert!(matches!(
            first_parent_dates(&root, &rev),
            Err(GitError::ShallowClone { .. })
        ));
        assert!(matches!(
            is_on_first_parent_line(&root, &rev, &rev),
            Err(GitError::ShallowClone { .. })
        ));
    }

    #[test]
    fn corrected_date_refuses_a_committer_time_that_does_not_fit() {
        use gix::objs::Write as _;
        let (_d, root) = init_repo();
        let repo = open(&root);
        let tree = empty_tree(&repo);
        let raw = format!(
            "tree {tree}\nauthor T <t@t.test> 1 +0000\n\
             committer T <t@t.test> 99999999999999999999 +0000\n\nhuge\n"
        );
        let huge = repo
            .objects
            .write_buf(gix::objs::Kind::Commit, raw.as_bytes())
            .expect("write raw commit");
        let got = corrected_commit_date(&root, &huge.to_string());
        assert!(
            matches!(got, Err(GitError::CommitTime { ref commit, .. }) if *commit == huge.to_string()),
            "a time past i64 is refused: {got:?}"
        );

        let newest = commit_at(&repo, i64::MAX, &[]);
        let child = commit_at(&repo, 1, &[newest]);
        let got = corrected_commit_date(&root, &child.to_string());
        assert!(
            matches!(got, Err(GitError::CommitTime { ref commit, .. }) if *commit == child.to_string()),
            "one past i64::MAX is refused: {got:?}"
        );
    }

    #[test]
    fn corrected_date_reads_written_parents_past_replace_refs_and_grafts() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let c1 = commit_at(&repo, 100, &[]);
        let c2 = commit_at(&repo, 200, &[c1]);
        let newer = commit_at(&repo, 5_000, &[]);
        let replace = root.join(".git").join("refs").join("replace");
        std::fs::create_dir_all(replace.as_std_path()).expect("refs/replace");
        std::fs::write(
            replace.join(c1.to_string()).as_std_path(),
            format!("{newer}\n"),
        )
        .expect("write replace ref");
        let info = root.join(".git").join("info");
        std::fs::create_dir_all(info.as_std_path()).expect("info");
        std::fs::write(info.join("grafts").as_std_path(), format!("{c2} {newer}\n"))
            .expect("write grafts");
        // gix applies replace refs only when it finds this key set.
        append_git_config(&root, "[core]\n\tuseReplaceRefs = false\n");

        // Control: an open that does honour the replacement sees it, so the
        // fixture would change the date if the hardened open honoured it.
        let honouring = gix::open_opts(
            root.as_std_path(),
            gix::open::Options::isolated().config_overrides(["core.useReplaceRefs=false"]),
        )
        .expect("open honouring replacements");
        let seen = honouring.find_commit(c1).expect("c1");
        assert_eq!(
            seen.decode()
                .expect("decode")
                .committer()
                .expect("committer")
                .time()
                .expect("time")
                .seconds,
            5_000,
            "the control open reads c1 as its replacement"
        );

        assert_eq!(corrected(&root, c1), 100);
        assert_eq!(corrected(&root, c2), 200);
        let line: Vec<String> = first_parent_dates(&root, &c2.to_string())
            .expect("dates")
            .into_iter()
            .map(|d| d.hash)
            .collect();
        assert_eq!(line, vec![c1.to_string(), c2.to_string()]);
    }

    #[test]
    fn corrected_date_refuses_a_committer_time_that_is_not_a_number() {
        use gix::objs::Write as _;
        let (_d, root) = init_repo();
        let repo = open(&root);
        let tree = empty_tree(&repo);
        let raw = format!(
            "tree {tree}\nauthor T <t@t.test> 1 +0000\n\
             committer T <t@t.test> soon +0000\n\nwordy\n"
        );
        let wordy = repo
            .objects
            .write_buf(gix::objs::Kind::Commit, raw.as_bytes())
            .expect("write raw commit");
        // gix's commit parser refuses such a time, so the read fails at decode,
        // before the time could be taken as anything.
        let refused = format!("decode commit {wordy}");
        let got = corrected_commit_date(&root, &wordy.to_string());
        assert!(
            matches!(got, Err(GitError::Command { ref args, .. }) if *args == refused),
            "a time that is not a number is refused, never defaulted: {got:?}"
        );
        let child = commit_at(&repo, 100, &[wordy]);
        let got = corrected_commit_date(&root, &child.to_string());
        assert!(
            matches!(got, Err(GitError::Command { ref args, .. }) if *args == refused),
            "a descendant's date is refused too: {got:?}"
        );
    }

    /// Git's default is to apply `refs/replace/` when `core.useReplaceRefs` is
    /// absent. With the key absent the hardened open still reads each commit
    /// as written, so the date does not hang on how gix reads the switch.
    #[test]
    fn corrected_date_ignores_replace_refs_with_the_switch_absent() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let c1 = commit_at(&repo, 100, &[]);
        let c2 = commit_at(&repo, 200, &[c1]);
        let newer = commit_at(&repo, 5_000, &[]);
        let replace = root.join(".git").join("refs").join("replace");
        std::fs::create_dir_all(replace.as_std_path()).expect("refs/replace");
        std::fs::write(
            replace.join(c1.to_string()).as_std_path(),
            format!("{newer}\n"),
        )
        .expect("write replace ref");
        let config = std::fs::read_to_string(root.join(".git").join("config").as_std_path())
            .expect("read .git/config");
        assert!(
            !config.to_ascii_lowercase().contains("usereplacerefs"),
            "the switch is absent: {config}"
        );
        let target = open(&root)
            .find_reference(format!("refs/replace/{c1}").as_str())
            .expect("the replace ref is in place")
            .target()
            .try_id()
            .map(ToOwned::to_owned);
        assert_eq!(target, Some(newer), "c1 is replaced by the newer commit");

        assert_eq!(corrected(&root, c1), 100);
        assert_eq!(corrected(&root, c2), 200);
        let line: Vec<String> = first_parent_dates(&root, &c2.to_string())
            .expect("dates")
            .into_iter()
            .map(|d| d.hash)
            .collect();
        assert_eq!(line, vec![c1.to_string(), c2.to_string()]);
    }

    /// Histories are deep: 5,000 commits on a thread whose stack would not
    /// hold one frame per commit, each commit read exactly once.
    #[test]
    fn corrected_date_walks_a_deep_history_without_recursion() {
        const DEPTH: usize = 5_000;
        let (_d, root) = init_repo();
        let repo = open(&root);
        let mut tip = commit_at(&repo, 1_000, &[]);
        for _ in 1..DEPTH {
            tip = commit_at(&repo, 1_000, &[tip]);
        }
        let worker_root = root.clone();
        let (corrected, reads) = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut dates = CommitDates::open(&worker_root).expect("open");
                let corrected = dates.date(tip).expect("date").corrected;
                (corrected, dates.reads)
            })
            .expect("spawn")
            .join()
            .expect("the walk finishes on a small stack");
        assert_eq!(reads, DEPTH, "each commit is read once");
        assert_eq!(corrected, 1_000 + i64::try_from(DEPTH).expect("fits") - 1);
    }

    /// The design's measured claim on this repository: on main's first-parent
    /// line no two commits share a corrected date, though many share a second.
    #[test]
    #[ignore = "measure, run by hand"]
    fn corrected_dates_on_this_repository_main_are_distinct() {
        let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let started = std::time::Instant::now();
        let dates = first_parent_dates(&root, "main").expect("main's dates");
        let took = started.elapsed();
        let mut raw: Vec<i64> = dates.iter().map(|d| d.committed).collect();
        raw.sort_unstable();
        let sharing_a_second = raw.windows(2).filter(|w| w[0] == w[1]).count();
        assert!(
            dates.windows(2).all(|w| w[0].corrected < w[1].corrected),
            "corrected dates rise strictly along main"
        );
        let mut corrected: Vec<i64> = dates.iter().map(|d| d.corrected).collect();
        corrected.sort_unstable();
        corrected.dedup();
        assert_eq!(
            corrected.len(),
            dates.len(),
            "no two corrected dates are equal"
        );
        println!(
            "measure: {} commits on main's first-parent line, {sharing_a_second} repeat a raw second, \
             0 repeat a corrected date, {took:?}",
            dates.len()
        );
    }

    /// A hand-written history: each commit names its parents.
    struct FakeHistory(&'static [(&'static str, &'static [&'static str])]);

    impl CommitHistory for FakeHistory {
        fn held<'a>(
            &self,
            commit: &str,
            candidates: &[&'a str],
        ) -> Result<std::collections::HashSet<&'a str>, GitError> {
            let mut todo = vec![commit];
            let mut seen = std::collections::HashSet::new();
            while let Some(next) = todo.pop() {
                if seen.insert(next)
                    && let Some((_, parents)) = self.0.iter().find(|(id, _)| *id == next)
                {
                    todo.extend(parents.iter().copied());
                }
            }
            Ok(candidates
                .iter()
                .copied()
                .filter(|candidate| seen.contains(candidate))
                .collect())
        }
    }

    /// A history that counts the walks asked of it.
    struct CountingHistory<'h> {
        history: &'h FakeHistory,
        walks: std::cell::Cell<usize>,
    }

    impl CommitHistory for CountingHistory<'_> {
        fn held<'a>(
            &self,
            commit: &str,
            candidates: &[&'a str],
        ) -> Result<std::collections::HashSet<&'a str>, GitError> {
            self.walks.set(self.walks.get() + 1);
            self.history.held(commit, candidates)
        }
    }

    /// Main runs a, b, c, then merges side line x into m and goes on to d.
    const MAIN: FakeHistory = FakeHistory(&[
        ("a", &[]),
        ("b", &["a"]),
        ("c", &["b"]),
        ("x", &["a"]),
        ("m", &["c", "x"]),
        ("d", &["m"]),
    ]);

    /// A case's name, its base, its snapshots and the snapshot it picks.
    type HeldCase<'a> = (&'a str, &'a str, &'a [(u32, &'a str)], Option<u32>);

    #[test]
    fn newest_held_snapshot_picks_the_newest_ancestor_and_never_a_newer_commit() {
        let cases: &[HeldCase] = &[
            (
                "a newer snapshot not held is passed over",
                "c",
                &[(1, "a"), (2, "b"), (3, "d")],
                Some(2),
            ),
            (
                "the base itself is held",
                "c",
                &[(1, "a"), (2, "c"), (3, "d")],
                Some(2),
            ),
            (
                "a side line merged after the base is not held",
                "c",
                &[(1, "a"), (2, "x")],
                Some(1),
            ),
            (
                "a merge base holds both its parents' lines",
                "m",
                &[(1, "b"), (2, "x"), (3, "d")],
                Some(2),
            ),
            (
                "the input order does not matter",
                "c",
                &[(3, "d"), (1, "a"), (2, "b")],
                Some(2),
            ),
            (
                "a commit the history does not hold is passed over",
                "c",
                &[(1, "a"), (2, "gone")],
                Some(1),
            ),
            ("nothing held", "a", &[(1, "b"), (2, "d")], None),
            ("no snapshots", "c", &[], None),
        ];
        for (name, base, snapshots, want) in cases {
            let got = newest_held_snapshot(&MAIN, base, snapshots).expect(name);
            assert_eq!(got, *want, "{name}");
        }
    }

    #[test]
    fn newest_held_snapshot_walks_the_history_once_for_all_snapshots() {
        // Main ingested ten times after the branch was cut at "c": the ten
        // newest snapshots are not held, so each would cost a full walk.
        const LONG: FakeHistory = FakeHistory(&[
            ("a", &[]),
            ("b", &["a"]),
            ("c", &["b"]),
            ("d1", &["c"]),
            ("d2", &["d1"]),
            ("d3", &["d2"]),
            ("d4", &["d3"]),
            ("d5", &["d4"]),
            ("d6", &["d5"]),
            ("d7", &["d6"]),
            ("d8", &["d7"]),
            ("d9", &["d8"]),
        ]);
        let cases: &[HeldCase] = &[
            (
                "none of ten is held",
                "c",
                &[
                    (1, "d1"),
                    (2, "d2"),
                    (3, "d3"),
                    (4, "d4"),
                    (5, "d5"),
                    (6, "d6"),
                    (7, "d7"),
                    (8, "d8"),
                    (9, "d9"),
                    (10, "gone"),
                ],
                None,
            ),
            (
                "only the oldest of ten is held",
                "c",
                &[
                    (1, "a"),
                    (2, "d1"),
                    (3, "d2"),
                    (4, "d3"),
                    (5, "d4"),
                    (6, "d5"),
                    (7, "d6"),
                    (8, "d7"),
                    (9, "d8"),
                    (10, "d9"),
                ],
                Some(1),
            ),
        ];
        for (name, base, snapshots, want) in cases {
            let counting = CountingHistory {
                history: &LONG,
                walks: std::cell::Cell::new(0),
            };
            let got = newest_held_snapshot(&counting, base, snapshots).expect(name);
            assert_eq!(got, *want, "{name}");
            assert_eq!(counting.walks.get(), 1, "{name}: one walk");
        }
    }

    #[test]
    fn newest_held_snapshot_passes_a_failed_read_on_never_skips_it() {
        struct Broken;
        impl CommitHistory for Broken {
            fn held<'a>(
                &self,
                _: &str,
                _: &[&'a str],
            ) -> Result<std::collections::HashSet<&'a str>, GitError> {
                Err(op_failed("rev-walk", "broken"))
            }
        }
        let got = newest_held_snapshot(&Broken, "c", &[(1, "a")]);
        assert!(matches!(got, Err(GitError::Command { .. })), "{got:?}");
    }

    /// Points `name` at `tip`, whatever it pointed at before.
    fn set_ref(repo: &gix::Repository, name: &str, tip: ObjectId) {
        repo.reference(
            name,
            tip,
            gix::refs::transaction::PreviousValue::Any,
            "test",
        )
        .expect("set ref");
    }

    /// A case's name, its branch head, main, the snapshots, and the
    /// merge-base and snapshot it gives.
    type BaseCase<'a> = (
        &'a str,
        &'a str,
        &'a str,
        &'a [(u32, &'a str)],
        Option<(&'a str, Option<u32>)>,
    );

    #[test]
    fn branch_base_picks_main_snapshots_the_merge_base_holds() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let mut clock = 1_700_000_000;
        let mut at = |parents: &[ObjectId]| {
            clock += 1;
            commit_at(&repo, clock, parents)
        };
        let c1 = at(&[]);
        let c2 = at(&[c1]);
        let c3 = at(&[c2]);
        // The branch is cut at c2 and moves on while main does.
        let f1 = at(&[c2]);
        let f2 = at(&[f1]);
        let c4 = at(&[c3]);
        let side = at(&[c3]);
        let merged = at(&[c4, side]);
        let c5 = at(&[merged]);
        // The branch takes main in at c4.
        let took_main = at(&[f2, c4]);
        let u1 = at(&[]);
        let unrelated = at(&[u1]);
        set_ref(&repo, "refs/heads/main", c5);
        set_ref(&repo, "refs/heads/feature", f2);

        let hex = |ids: &[ObjectId]| ids.iter().map(ToString::to_string).collect::<Vec<_>>();
        let main_line = hex(&[c1, c2, c3, c4, merged, c5]);
        let all: Vec<(u32, &str)> = (1..).zip(main_line.iter().map(String::as_str)).collect();
        let after_cut: Vec<(u32, &str)> = all[3..].to_vec();
        let (c2s, c4s, c5s) = (c2.to_string(), c4.to_string(), c5.to_string());
        let (c2s, c4s, c5s) = (c2s.as_str(), c4s.as_str(), c5s.as_str());
        let took = took_main.to_string();
        let (all, after_cut) = (all.as_slice(), after_cut.as_slice());

        let cases: &[BaseCase] = &[
            (
                "a branch cut before main moved on",
                "refs/heads/feature",
                "refs/heads/main",
                all,
                Some((c2s, Some(2))),
            ),
            (
                "a branch that merged main in",
                took.as_str(),
                "refs/heads/main",
                all,
                Some((c4s, Some(4))),
            ),
            (
                "a branch head equal to main",
                c5s,
                "refs/heads/main",
                all,
                Some((c5s, Some(6))),
            ),
            (
                "only snapshots after the cut",
                "refs/heads/feature",
                "refs/heads/main",
                after_cut,
                Some((c2s, None)),
            ),
        ];
        for (name, head, main, snapshots, want) in cases {
            let got = branch_base(&root, head, main, snapshots).expect(name);
            let want = (*want).map(|(base, snapshot)| BranchBase {
                merge_base: base.to_owned(),
                snapshot,
            });
            assert_eq!(got, want, "{name}");
        }

        let got = branch_base(&root, &unrelated.to_string(), "refs/heads/main", all)
            .expect("unrelated history");
        assert_eq!(got, None, "an unrelated history shares no commit");
    }

    #[test]
    fn branch_base_refuses_a_shallow_clone() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let t = empty_tree(&repo);
        let c1 = commit_head(&repo, "c1", t, &[]);
        std::fs::write(
            root.join(".git").join("shallow").as_std_path(),
            format!("{c1}\n"),
        )
        .expect("write .git/shallow");
        let got = branch_base::<u32>(&root, "HEAD", "HEAD", &[]);
        assert!(matches!(got, Err(GitError::ShallowClone { .. })), "{got:?}");
    }

    #[test]
    fn linear_history_ordinal_equals_commit_count() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let t = empty_tree(&repo);
        let c1 = commit_head(&repo, "c1", t, &[]);
        let c2 = commit_head(&repo, "c2", t, &[c1]);
        let c3 = commit_head(&repo, "c3", t, &[c2]);

        assert_eq!(first_parent_ordinal(&root, &c1.to_string()).unwrap(), 1);
        assert_eq!(first_parent_ordinal(&root, &c2.to_string()).unwrap(), 2);
        assert_eq!(first_parent_ordinal(&root, &c3.to_string()).unwrap(), 3);

        // HEAD provenance carries both; ordinal == linear depth.
        let prov = head_provenance(&root).unwrap();
        assert_eq!(prov.ordinal, 3);
        assert_eq!(prov.hash, c3.to_string());
        assert_eq!(head_hash(&root).unwrap(), c3.to_string());
    }

    #[test]
    fn merge_counts_first_parent_chain_only() {
        // main:  c1 - c2 --------- m
        //                 \       /
        // feat:            f1 ---/
        // First-parent chain of m = m, c2, c1 (feat's f1 excluded) = 3, NOT 4.
        let (_d, root) = init_repo();
        let repo = open(&root);
        let t = empty_tree(&repo);
        let c1 = raw_commit(&repo, "c1", t, &[]);
        let c2 = raw_commit(&repo, "c2", t, &[c1]);
        let f1 = raw_commit(&repo, "f1", t, &[c2]);
        // Merge: first parent c2 (main), second parent f1 (feat).
        let m = raw_commit(&repo, "merge feat", t, &[c2, f1]);

        assert_eq!(first_parent_ordinal(&root, &m.to_string()).unwrap(), 3);
        // Sanity: an all-parent walk would see all 4 commits — proves the
        // first-parent exclusion is real, not a fixture artifact.
        let all = repo
            .rev_walk(Some(m))
            .all()
            .unwrap()
            .filter(Result::is_ok)
            .count();
        assert_eq!(all, 4, "fixture must have 4 total commits");
    }

    #[test]
    fn shallow_clone_is_typed_error_never_wrong_ordinal() {
        // A shallow repo is defined by a non-empty `.git/shallow` boundary file;
        // gix's `is_shallow()` keys on exactly that, so we fabricate it directly
        // (no `git clone --depth` subprocess).
        let (_d, root) = init_repo();
        let repo = open(&root);
        let t = empty_tree(&repo);
        let c1 = commit_head(&repo, "c1", t, &[]);
        std::fs::write(
            root.join(".git").join("shallow").as_std_path(),
            format!("{c1}\n"),
        )
        .expect("write .git/shallow");

        match first_parent_ordinal(&root, "HEAD") {
            Err(GitError::ShallowClone { root: r }) => assert_eq!(r, root),
            other => panic!("expected ShallowClone, got {other:?}"),
        }
    }

    #[test]
    fn non_git_dir_is_typed_not_a_git_repo() {
        let dir = TempDir::new().unwrap();
        let root = path(&dir);
        match first_parent_ordinal(&root, "HEAD") {
            Err(GitError::NotAGitRepo { root: r }) => assert_eq!(r, root),
            other => panic!("expected NotAGitRepo, got {other:?}"),
        }
        // head_hash + is_dirty share the same guard.
        assert!(matches!(
            head_hash(&root),
            Err(GitError::NotAGitRepo { .. })
        ));
        assert!(matches!(is_dirty(&root), Err(GitError::NotAGitRepo { .. })));
    }

    #[test]
    fn checked_out_branch_reports_every_head_state() {
        let (_d, root) = init_repo();
        let head = root.join(".git").join("HEAD");
        std::fs::write(head.as_std_path(), "ref: refs/heads/trunk\n").expect("point HEAD");
        assert_eq!(
            checked_out_branch(&root).unwrap(),
            CheckedOut::Branch("trunk".into()),
            "unborn branch is still the branch HEAD names"
        );

        let repo = open(&root);
        let c1 = commit_head(&repo, "c1", empty_tree(&repo), &[]);
        assert_eq!(
            checked_out_branch(&root).unwrap(),
            CheckedOut::Branch("trunk".into())
        );
        assert!(checked_out_branch(&root).unwrap().is_branch("trunk"));
        assert!(!checked_out_branch(&root).unwrap().is_branch("main"));

        std::fs::write(head.as_std_path(), "ref: refs/tags/v1\n").expect("point HEAD at tag");
        assert_eq!(
            checked_out_branch(&root).unwrap(),
            CheckedOut::OtherRef("refs/tags/v1".into())
        );
        assert!(!checked_out_branch(&root).unwrap().is_branch("v1"));

        std::fs::write(head.as_std_path(), format!("{c1}\n")).expect("detach HEAD");
        assert_eq!(
            checked_out_branch(&root).unwrap(),
            CheckedOut::Detached {
                commit: c1.to_string()
            }
        );

        let plain = TempDir::new().unwrap();
        assert!(matches!(
            checked_out_branch(&path(&plain)),
            Err(GitError::NotAGitRepo { .. })
        ));
    }

    #[test]
    fn is_dirty_tracks_tracked_and_untracked_state() {
        // Clean baseline: committed a.txt, matching index + worktree.
        let (_d, root) = init_repo();
        let repo = open(&root);
        let tree = blob_tree(&repo, "a.txt", "clean");
        commit_head(&repo, "c1", tree, &[]);
        write(&root, "a.txt", "clean");
        write_index_from_tree(&repo, tree);
        assert!(!is_dirty(&root).unwrap(), "clean tree must be not-dirty");

        // Modify the tracked file (size changes) -> dirty.
        write(&root, "a.txt", "modified content");
        assert!(
            is_dirty(&root).unwrap(),
            "modified tracked file must be dirty"
        );

        // Fresh clean repo + an untracked file -> dirty.
        let (_d2, root2) = init_repo();
        let repo2 = open(&root2);
        let tree2 = blob_tree(&repo2, "a.txt", "clean");
        commit_head(&repo2, "c1", tree2, &[]);
        write(&root2, "a.txt", "clean");
        write_index_from_tree(&repo2, tree2);
        assert!(!is_dirty(&root2).unwrap(), "clean tree must be not-dirty");
        write(&root2, "untracked.txt", "x");
        assert!(is_dirty(&root2).unwrap(), "untracked file must be dirty");
    }

    /// An untracked folder the predicate names as a folder is left out
    /// whole, without a look at each file below it.
    #[test]
    fn an_untracked_folder_left_out_by_name_is_not_walked() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let tree = blob_tree(&repo, "a.txt", "clean");
        commit_head(&repo, "c1", tree, &[]);
        write(&root, "a.txt", "clean");
        write_index_from_tree(&repo, tree);
        std::fs::create_dir_all(root.join("build/deep").as_std_path()).expect("dirs");
        write(&root, "build/out.rs", "x");
        write(&root, "build/deep/more.rs", "x");

        let asked = std::cell::RefCell::new(Vec::new());
        let left_out = |path: &Utf8Path, is_dir: bool| {
            asked.borrow_mut().push((path.to_string(), is_dir));
            is_dir && path.as_str() == "build"
        };
        let dirty = dirty_paths_except(&root, &left_out).expect("status runs");
        assert!(dirty.is_empty(), "{dirty:?}");
        assert_eq!(asked.into_inner(), vec![("build".to_owned(), true)]);
    }

    /// Every dirty path is named, in path order: a refusal that only says
    /// "dirty" leaves the user to guess which file `git status` disagrees on.
    #[test]
    fn dirty_paths_names_every_modified_and_untracked_file() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let tree = blob_tree(&repo, "a.txt", "clean");
        commit_head(&repo, "c1", tree, &[]);
        write(&root, "a.txt", "clean");
        write_index_from_tree(&repo, tree);
        assert_eq!(dirty_paths(&root).unwrap(), Vec::<String>::new());

        write(&root, "a.txt", "modified content");
        write(&root, "z_untracked.txt", "x");
        assert_eq!(
            dirty_paths(&root).unwrap(),
            vec!["a.txt".to_owned(), "z_untracked.txt".to_owned()]
        );
    }

    /// git tracks files, never directories, so a tree of empty directories is
    /// clean to `git status`; Xcode leaves exactly that behind
    /// (`xcshareddata/swiftpm/configuration`). The control: a file inside one
    /// makes it dirty.
    #[test]
    fn directories_holding_no_file_are_not_dirty() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let tree = blob_tree(&repo, "a.txt", "clean");
        commit_head(&repo, "c1", tree, &[]);
        write(&root, "a.txt", "clean");
        write_index_from_tree(&repo, tree);
        std::fs::create_dir_all(root.join("x/swiftpm/configuration")).unwrap();
        assert_eq!(dirty_paths(&root).unwrap(), Vec::<String>::new());

        write(&root, "x/swiftpm/configuration/file", "x");
        assert_eq!(dirty_paths(&root).unwrap(), vec!["x".to_owned()]);
    }

    /// EXEC PROBE 1: a hostile repo-local `core.fsmonitor=<marker script>` must
    /// NEVER run. gix does not honor `core.fsmonitor` at all, and the section is
    /// repo-local (rejected anyway) — the marker file must never appear.
    #[test]
    fn hostile_fsmonitor_config_is_never_executed() {
        let marker_d = TempDir::new().unwrap();
        let marker = path(&marker_d).join("fsmonitor_ran");

        let (_d, root) = init_repo();
        let repo = open(&root);
        let tree = blob_tree(&repo, "a.txt", "clean");
        commit_head(&repo, "c1", tree, &[]);
        write(&root, "a.txt", "clean");
        write_index_from_tree(&repo, tree);
        // Untracked file makes the tree dirty, guaranteeing status does real work.
        write(&root, "untracked.txt", "x");
        append_git_config(&root, &format!("[core]\n\tfsmonitor = touch {marker}\n"));

        let dirty = is_dirty(&root).expect("is_dirty runs");
        assert!(dirty, "untracked file must still report dirty");
        assert!(
            !marker.as_std_path().exists(),
            "hostile core.fsmonitor executed — RCE via ingested repo config"
        );
    }

    /// EXEC PROBE 2: a hostile `.gitattributes` `filter=evil` + repo-local
    /// `[filter "evil"] clean=<marker script>` must NEVER run its driver when
    /// status compares the tracked file's worktree content to its index blob.
    /// The tracked file is modified (same size) with a future mtime to FORCE
    /// gix to re-hash it through the filter pipeline; with repo-local config
    /// rejected the driver set is empty, so the marker must never appear.
    #[test]
    fn hostile_gitattributes_filter_is_never_executed() {
        let marker_d = TempDir::new().unwrap();
        let marker = path(&marker_d).join("clean_filter_ran");

        let (_d, root) = init_repo();
        let repo = open(&root);
        let tree = blob_tree(&repo, "secret.txt", "AAAA");
        commit_head(&repo, "c1", tree, &[]);
        write(&root, "secret.txt", "AAAA");
        write_index_from_tree(&repo, tree);

        // Hostile filter wiring (all repo-local / worktree, attacker-controlled).
        append_git_config(
            &root,
            &format!("[filter \"evil\"]\n\tclean = touch {marker}\n"),
        );
        write(&root, ".gitattributes", "secret.txt filter=evil\n");

        // Same-size modification + future mtime -> gix must re-hash content,
        // exercising convert_to_git (the driver-invoking path).
        write(&root, "secret.txt", "BBBB");
        bump_mtime_future(&root, "secret.txt");

        let dirty = is_dirty(&root).expect("is_dirty runs");
        assert!(
            !marker.as_std_path().exists(),
            "hostile filter.evil.clean executed — RCE via ingested .gitattributes"
        );
        // The modified tracked file (and untracked .gitattributes) => dirty.
        assert!(dirty, "modified tracked file must report dirty");
    }

    /// A Git LFS pointer is told by its exact version line and its size;
    /// a file that merely mentions the line, or is too long to be one, is
    /// content.
    #[test]
    fn an_lfs_pointer_is_its_version_line_under_1024_bytes() {
        let pointer = b"version https://git-lfs.github.com/spec/v1\noid sha256:ab\nsize 1\n";
        assert!(is_lfs_pointer(pointer));
        assert!(!is_lfs_pointer(b""));
        assert!(!is_lfs_pointer(
            b"version https://git-lfs.github.com/spec/v2\n"
        ));
        assert!(!is_lfs_pointer(
            b"# version https://git-lfs.github.com/spec/v1\n"
        ));
        let mut long = pointer.to_vec();
        long.resize(1024, b'x');
        assert!(!is_lfs_pointer(&long), "a pointer is under 1024 bytes");
        long.truncate(1023);
        assert!(is_lfs_pointer(&long));
    }

    /// Every input that cannot name an object, and every place that is not a
    /// file, is its own typed error before or instead of a read.
    #[test]
    fn a_pinned_read_refuses_each_bad_input_by_its_own_variant() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let file = blob_tree(&repo, "a.txt", "0123456789");
        let dir = repo
            .write_object(gix::objs::Tree {
                entries: vec![gix::objs::tree::Entry {
                    mode: gix::objs::tree::EntryKind::Tree.into(),
                    filename: "sub".into(),
                    oid: file,
                }],
            })
            .expect("tree")
            .detach();
        let c = commit_head(&repo, "c1", dir, &[]).to_string();

        assert_eq!(
            blob_at(&root, &c, "sub/a.txt", 100).expect("read").bytes,
            b"0123456789"
        );
        assert!(matches!(
            blob_at(&root, &c, "sub", 100),
            Err(PinnedGitError::NotAFile { .. })
        ));
        assert!(matches!(
            blob_at(&root, &c, "sub/none", 100),
            Err(PinnedGitError::NotInCommit { .. })
        ));
        assert!(matches!(
            blob_at(&root, &c, "sub/a.txt", 9),
            Err(PinnedGitError::TooLarge {
                size: 10,
                max_bytes: 9,
                ..
            })
        ));
        for bad in [
            "",
            "/sub/a.txt",
            "sub/../a.txt",
            "sub//a.txt",
            "./sub/a.txt",
        ] {
            assert!(
                matches!(
                    blob_at(&root, &c, bad, 100),
                    Err(PinnedGitError::Malformed { what: "path", .. })
                ),
                "{bad:?}"
            );
        }
        for bad in ["HEAD", "abc", &c.to_uppercase()] {
            assert!(
                matches!(
                    blob_at(&root, bad, "sub/a.txt", 100),
                    Err(PinnedGitError::Malformed { what: "commit", .. })
                ),
                "{bad:?}"
            );
        }
        assert!(matches!(
            blob_oid_at_branch_head(&root, "a..b", "sub/a.txt"),
            Err(PinnedGitError::Malformed { what: "branch", .. })
        ));
        assert!(matches!(
            blob_oid_at_branch_head(&root, "nope", "sub/a.txt"),
            Err(PinnedGitError::BranchGone { .. })
        ));
        assert!(matches!(
            blob_at(&root.join("gone"), &c, "sub/a.txt", 100),
            Err(PinnedGitError::RepoMissing { .. })
        ));
        assert_eq!(head_state(&root).expect("head").commit, Some(c));
        let (_e, empty) = init_repo();
        assert_eq!(head_state(&empty).expect("unborn").commit, None);
    }

    /// Many links into one repository are compared through one open of it,
    /// each answered as a lone compare would answer it.
    #[test]
    fn many_branch_head_compares_share_one_open() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let a = repo.write_blob("a\n").expect("blob").detach();
        let b = repo.write_blob("b\n").expect("blob").detach();
        let mut entries = vec![
            gix::objs::tree::Entry {
                mode: gix::objs::tree::EntryKind::Blob.into(),
                filename: "a.txt".into(),
                oid: a,
            },
            gix::objs::tree::Entry {
                mode: gix::objs::tree::EntryKind::Blob.into(),
                filename: "b.txt".into(),
                oid: b,
            },
        ];
        entries.sort_by(|x, y| x.filename.cmp(&y.filename));
        let tree = repo
            .write_object(gix::objs::Tree { entries })
            .expect("tree")
            .detach();
        commit_head(&repo, "c1", tree, &[]);
        let CheckedOut::Branch(branch) = head_state(&root).expect("head").checked_out else {
            panic!("HEAD is on a branch");
        };
        let before = opens_on_this_thread();
        let got = blob_oids_at_branch_heads(
            &root,
            &[
                (&branch, "a.txt"),
                (&branch, "b.txt"),
                (&branch, "none.txt"),
                ("gone", "a.txt"),
            ],
        )
        .expect("one open");
        assert_eq!(opens_on_this_thread() - before, 1, "one open for all four");
        assert_eq!(got.len(), 4);
        assert_eq!(got[0].as_ref().expect("a"), &Some(a.to_string()));
        assert_eq!(got[1].as_ref().expect("b"), &Some(b.to_string()));
        assert_eq!(got[2].as_ref().expect("none"), &None);
        assert!(matches!(got[3], Err(PinnedGitError::BranchGone { .. })));
        assert!(matches!(
            blob_oids_at_branch_heads(&root.join("gone"), &[(&branch, "a.txt")]),
            Err(PinnedGitError::RepoMissing { .. })
        ));
    }

    /// The commit and the branch `HEAD` names come from one open of the
    /// repository, so a `HEAD` that moves between two reads cannot pair one
    /// commit with another commit's branch.
    #[test]
    fn head_state_reads_commit_and_branch_from_one_open() {
        let (_d, root) = init_repo();
        let head = root.join(".git").join("HEAD");
        std::fs::write(head.as_std_path(), "ref: refs/heads/trunk\n").expect("point HEAD");
        let before = opens_on_this_thread();
        assert_eq!(
            head_state(&root).expect("unborn"),
            HeadState {
                commit: None,
                checked_out: CheckedOut::Branch("trunk".into()),
            }
        );
        assert_eq!(opens_on_this_thread() - before, 1, "one open");

        let repo = open(&root);
        let c1 = commit_head(&repo, "c1", empty_tree(&repo), &[]).to_string();
        let before = opens_on_this_thread();
        assert_eq!(
            head_state(&root).expect("born"),
            HeadState {
                commit: Some(c1.clone()),
                checked_out: CheckedOut::Branch("trunk".into()),
            }
        );
        assert_eq!(opens_on_this_thread() - before, 1, "one open");

        std::fs::write(head.as_std_path(), format!("{c1}\n")).expect("detach HEAD");
        assert_eq!(
            head_state(&root).expect("detached"),
            HeadState {
                commit: Some(c1.clone()),
                checked_out: CheckedOut::Detached { commit: c1 },
            }
        );
        assert!(matches!(
            head_state(&root.join("gone")),
            Err(PinnedGitError::RepoMissing { .. })
        ));
    }

    /// Uncommitted edits are judged for the one path, against the commit's
    /// tree, staged or not; another file's edits and a checkout's own line
    /// endings are not edits to it.
    #[test]
    fn uncommitted_edits_are_judged_for_one_path_against_the_commit() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let attrs = "* text=auto\n";
        let tree = {
            let a = repo.write_blob("one\ntwo\n").expect("blob").detach();
            let b = repo.write_blob("b\n").expect("blob").detach();
            let ga = repo.write_blob(attrs).expect("blob").detach();
            let mut entries = vec![
                gix::objs::tree::Entry {
                    mode: gix::objs::tree::EntryKind::Blob.into(),
                    filename: ".gitattributes".into(),
                    oid: ga,
                },
                gix::objs::tree::Entry {
                    mode: gix::objs::tree::EntryKind::Blob.into(),
                    filename: "a[1].txt".into(),
                    oid: a,
                },
                gix::objs::tree::Entry {
                    mode: gix::objs::tree::EntryKind::Blob.into(),
                    filename: "b.txt".into(),
                    oid: b,
                },
            ];
            entries.sort_by(|x, y| x.filename.cmp(&y.filename));
            repo.write_object(gix::objs::Tree { entries })
                .expect("tree")
                .detach()
        };
        let c = commit_head(&repo, "c1", tree, &[]).to_string();
        write(&root, ".gitattributes", attrs);
        write(&root, "a[1].txt", "one\ntwo\n");
        write(&root, "b.txt", "b\n");
        write_index_from_tree(&repo, tree);
        assert!(!uncommitted_edits(&root, &c, "a[1].txt").expect("clean"));

        write(&root, "b.txt", "b edited\n");
        assert!(
            !uncommitted_edits(&root, &c, "a[1].txt").expect("other file"),
            "another file's edit is not an edit to this one"
        );

        write(&root, "a[1].txt", "one\r\ntwo\r\n");
        bump_mtime_future(&root, "a[1].txt");
        assert!(
            !uncommitted_edits(&root, &c, "a[1].txt").expect("crlf"),
            "a checkout's own line endings are not an edit"
        );

        write(&root, "a[1].txt", "one\nchanged\n");
        assert!(uncommitted_edits(&root, &c, "a[1].txt").expect("edited"));

        // Staged and on disk alike: the edit is in the index, not the commit.
        let staged = blob_tree(&repo, "a[1].txt", "one\nchanged\n");
        write_index_from_tree(&repo, staged);
        assert!(uncommitted_edits(&root, &c, "a[1].txt").expect("staged"));

        std::fs::remove_file(root.join("a[1].txt").as_std_path()).expect("delete");
        write_index_from_tree(&repo, tree);
        assert!(uncommitted_edits(&root, &c, "a[1].txt").expect("deleted"));
    }

    /// A file moved away, staged or not, has uncommitted edits at its old
    /// path: what the commit holds there is no longer there. A file whose
    /// name the old one merely starts with is another file.
    #[test]
    fn a_moved_file_has_uncommitted_edits_and_a_longer_name_is_another_file() {
        let (_d, root) = init_repo();
        let repo = open(&root);
        let one = repo.write_blob("one\ntwo\nthree\n").expect("blob").detach();
        let tree_of = |names: &[&str]| {
            let mut entries: Vec<gix::objs::tree::Entry> = names
                .iter()
                .map(|name| gix::objs::tree::Entry {
                    mode: gix::objs::tree::EntryKind::Blob.into(),
                    filename: (*name).into(),
                    oid: one,
                })
                .collect();
            entries.sort_by(|x, y| x.filename.cmp(&y.filename));
            repo.write_object(gix::objs::Tree { entries })
                .expect("tree")
                .detach()
        };
        let committed = tree_of(&["a.txt", "a.txt.bak"]);
        let c = commit_head(&repo, "c1", committed, &[]).to_string();
        write(&root, "a.txt", "one\ntwo\nthree\n");
        write(&root, "a.txt.bak", "one\ntwo\nthree\n");
        write_index_from_tree(&repo, committed);
        assert!(!uncommitted_edits(&root, &c, "a.txt").expect("clean"));

        write(&root, "a.txt.bak", "edited\n");
        assert!(
            !uncommitted_edits(&root, &c, "a.txt").expect("longer name"),
            "an edit to a.txt.bak is not an edit to a.txt"
        );

        std::fs::rename(
            root.join("a.txt").as_std_path(),
            root.join("moved.txt").as_std_path(),
        )
        .expect("move");
        write_index_from_tree(&repo, tree_of(&["a.txt.bak", "moved.txt"]));
        assert!(
            uncommitted_edits(&root, &c, "a.txt").expect("moved, staged"),
            "a.txt is no longer where the commit had it"
        );
    }

    /// Names the one test a re-spawned child of this binary runs.
    const ENV_CHILD: &str = "HYLLA_INGEST_GIT_ENV_CHILD";
    /// The fixture repo a child checks, handed down by its parent.
    const ENV_CHILD_REPO: &str = "HYLLA_INGEST_GIT_ENV_CHILD_REPO";
    /// The head the child must resolve, handed down by its parent.
    const ENV_CHILD_HEAD: &str = "HYLLA_INGEST_GIT_ENV_CHILD_HEAD";
    /// Bounds the child, so a stuck one fails the test instead of hanging it.
    const ENV_CHILD_DEADLINE: Duration = Duration::from_secs(120);

    /// `name` as libtest spells it: this module's path without the crate.
    fn test_name(name: &str) -> String {
        let (_, module) = module_path!()
            .split_once("::")
            .expect("a module path carries its crate");
        format!("{module}::{name}")
    }

    /// True inside the child [`run_in_env_child`] spawned for `name`.
    fn is_env_child(name: &str) -> bool {
        std::env::var(ENV_CHILD).as_deref() == Ok(test_name(name).as_str())
    }

    /// Runs test `name` again in a child of this binary whose environment
    /// holds `vars` from its start. Git env must never be written into THIS
    /// process: sibling tests here shell out to `git`, which would inherit
    /// the redirect and act on the wrong repository.
    fn run_in_env_child(name: &str, vars: &[(&str, &str)]) {
        let full = test_name(name);
        let exe = std::env::current_exe().expect("a running test binary has a path");
        let mut child = std::process::Command::new(&exe)
            .args(["--exact", full.as_str(), "--nocapture"])
            .env(ENV_CHILD, &full)
            .envs(vars.iter().copied())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("re-spawn {exe:?} for {full}: {e}"));
        // Polled, never blocked on; one test's output stays far inside the
        // pipe buffer, so draining after exit cannot stall the child.
        let deadline = std::time::Instant::now() + ENV_CHILD_DEADLINE;
        let exited = loop {
            match child.try_wait().expect("a spawned child can be polled") {
                Some(status) => break Some(status),
                None if std::time::Instant::now() >= deadline => {
                    // Already failing; a kill error would only hide the
                    // child's output behind a less useful message.
                    let _ = child.kill();
                    break None;
                }
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        let out = child
            .wait_with_output()
            .expect("an exited child's output can be read");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            exited.is_some_and(|s| s.success()) && stdout.contains("1 passed"),
            "child {full} ({exited:?}) must run exactly this test and pass\n{stdout}\n{stderr}"
        );
    }

    /// A child's handed-down variable; its absence means the parent broke.
    fn child_var(key: &str) -> String {
        std::env::var(key).unwrap_or_else(|e| panic!("the parent sets {key}: {e}"))
    }

    /// Env-hardening guard: inherited `GIT_DIR`/`GIT_WORK_TREE`/`GIT_INDEX_FILE`
    /// must NOT retarget provenance at another repo. gix opens the EXPLICIT path
    /// with [`gix::open::Options::isolated`], so the redirect env is ignored.
    #[test]
    fn inherited_git_redirect_env_does_not_retarget_repo() {
        const NAME: &str = "inherited_git_redirect_env_does_not_retarget_repo";
        if is_env_child(NAME) {
            let repo_a = Utf8PathBuf::from(child_var(ENV_CHILD_REPO));
            let redirect = Utf8PathBuf::from(child_var("GIT_DIR"));
            assert!(
                !redirect.starts_with(&repo_a),
                "the inherited GIT_DIR must name another repo: {redirect}"
            );
            assert_eq!(
                first_parent_ordinal(&repo_a, "HEAD").unwrap(),
                5,
                "must resolve repo_a, not inherited GIT_DIR"
            );
            assert_eq!(
                head_hash(&repo_a).unwrap(),
                child_var(ENV_CHILD_HEAD),
                "head_hash must target repo_a"
            );
            assert_eq!(head_provenance(&repo_a).unwrap().ordinal, 5);
            return;
        }

        let (_a_d, repo_a) = init_repo();
        let ra = open(&repo_a);
        let ta = empty_tree(&ra);
        let mut prev: Vec<ObjectId> = Vec::new();
        let mut last = ObjectId::null(gix::hash::Kind::Sha1);
        for i in 1..=5 {
            last = commit_head(&ra, &format!("c{i}"), ta, &prev);
            prev = vec![last];
        }
        let head_a = last.to_string();

        let (_b_d, repo_b) = init_repo();
        let rb = open(&repo_b);
        let tb = empty_tree(&rb);
        commit_head(&rb, "b1", tb, &[]);
        let repo_b_git = repo_b.join(".git");

        run_in_env_child(
            NAME,
            &[
                ("GIT_DIR", repo_b_git.as_str()),
                ("GIT_WORK_TREE", repo_b.as_str()),
                ("GIT_INDEX_FILE", repo_b_git.join("index").as_str()),
                (ENV_CHILD_REPO, repo_a.as_str()),
                (ENV_CHILD_HEAD, head_a.as_str()),
            ],
        );
    }

    /// Env-hardening guard 2: inherited `GIT_CONFIG_COUNT`/`GIT_CONFIG_KEY_0`/
    /// `GIT_CONFIG_VALUE_0` injecting `status.showUntrackedFiles=no` must NOT
    /// flip [`is_dirty`] to false-clean. `isolated()` drops env config entirely,
    /// so an untracked-only dirty tree still reports dirty.
    #[test]
    fn inherited_git_config_env_does_not_poison_is_dirty() {
        const NAME: &str = "inherited_git_config_env_does_not_poison_is_dirty";
        if is_env_child(NAME) {
            assert_eq!(child_var("GIT_CONFIG_KEY_0"), "status.showUntrackedFiles");
            assert!(
                is_dirty(Utf8Path::new(&child_var(ENV_CHILD_REPO))).unwrap(),
                "is_dirty must ignore inherited GIT_CONFIG_* and report the untracked file as dirty"
            );
            return;
        }

        let (_d, root) = init_repo();
        let repo = open(&root);
        let tree = blob_tree(&repo, "a.txt", "clean");
        commit_head(&repo, "c1", tree, &[]);
        write(&root, "a.txt", "clean");
        write_index_from_tree(&repo, tree);
        write(&root, "untracked.txt", "x");

        run_in_env_child(
            NAME,
            &[
                ("GIT_CONFIG_COUNT", "1"),
                ("GIT_CONFIG_KEY_0", "status.showUntrackedFiles"),
                ("GIT_CONFIG_VALUE_0", "no"),
                (ENV_CHILD_REPO, root.as_str()),
            ],
        );
    }

    /// Env-hardening guard 3: inherited `GIT_CONFIG_GLOBAL` pointed at an evil
    /// global cfg (`[status] showUntrackedFiles = no`) must NOT poison
    /// [`is_dirty`]. `isolated()` ignores env-referenced global config.
    #[test]
    fn inherited_git_config_global_file_does_not_poison_is_dirty() {
        const NAME: &str = "inherited_git_config_global_file_does_not_poison_is_dirty";
        if is_env_child(NAME) {
            let cfg = child_var("GIT_CONFIG_GLOBAL");
            assert!(
                std::fs::read_to_string(&cfg).is_ok_and(|c| c.contains("showUntrackedFiles")),
                "the inherited global config must be the poisoned one: {cfg}"
            );
            assert!(
                is_dirty(Utf8Path::new(&child_var(ENV_CHILD_REPO))).unwrap(),
                "is_dirty must ignore inherited GIT_CONFIG_GLOBAL and report the untracked file as dirty"
            );
            return;
        }

        let (_d, root) = init_repo();
        let repo = open(&root);
        let tree = blob_tree(&repo, "a.txt", "clean");
        commit_head(&repo, "c1", tree, &[]);
        write(&root, "a.txt", "clean");
        write_index_from_tree(&repo, tree);
        write(&root, "untracked.txt", "x");

        let cfg_d = TempDir::new().unwrap();
        let cfg = path(&cfg_d).join("evil.cfg");
        std::fs::write(cfg.as_std_path(), "[status]\n\tshowUntrackedFiles = no\n")
            .expect("write evil cfg");

        run_in_env_child(
            NAME,
            &[
                ("GIT_CONFIG_GLOBAL", cfg.as_str()),
                (ENV_CHILD_REPO, root.as_str()),
            ],
        );
    }
}
