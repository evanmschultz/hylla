//! The GDD edit-leg coordinator: a `NodeId`-addressed edit driven through
//! `bage::session::Session`'s two-phase, region-anchored, WAL-backed
//! protocol.
//!
//! `Session::prepare` is optimistic (no lock, WAL-only) and
//! `Session::commit` is the atomic point (per-file lock, re-resolve, atomic
//! write). Both stages can reject a stale region_hash as a `Conflict` — this
//! module surfaces that as one typed [`CoordinatorError::RegionConflict`]
//! regardless of which stage caught it, so a caller branches on "was this
//! edit stale" without needing to know bage's two-phase internals.
//!
//! bage undoes a failed op itself, so the coordinator never rolls a committed
//! plan back: a rollback would clear the intent bage keeps for
//! [`Coordinator::recover`] to finish an unfinished undo. The two failures
//! that leave the disk changed each carry their own variant:
//! [`CoordinatorError::LandedWalNotCleared`] (the change is durable) and
//! [`CoordinatorError::LeftBehind`] (the undo left residue). Recovery that
//! leaves a path as found is [`CoordinatorError::RecoverLeftPaths`].

use std::path::PathBuf;

use bage::hashing::{XxHasher, raw_hash};
use bage::parser::Adapter;
use bage::region::{self, EditResult};
use bage::session::{DeleteResult, LeftPath, MoveResult, Plan, Residue, Session, SessionError};
use bage::wal::WalError;
use hylla_model::NodeId;
use thiserror::Error;

use crate::resolve::{NodeLocatorResolver, ResolveNodeError, locator_to_anchor, locator_to_region};
use crate::wal_home::{KeptLog, WalHome};

/// Errors from [`Coordinator::apply_edit`].
#[derive(Debug, Error)]
pub enum CoordinatorError {
    /// The node id has no known locator to anchor an edit against.
    #[error("resolving node for edit: {0}")]
    Resolve(#[from] ResolveNodeError),
    /// bage rejected the edit as a region_hash OCC conflict — the region's
    /// live content no longer matches what the edit was anchored against
    /// (a stale offset whose content also changed, or ambiguous byte-
    /// identical twins). A hard reject: no file is touched, the caller must
    /// re-resolve the node and retry, bage never guesses a location
    /// (SPEC §8.3/§8.4).
    #[error("region_hash conflict for {path:?}: {reason}")]
    RegionConflict { path: String, reason: String },
    /// A destructive whole-file op (delete/move) was gated by an
    /// `expected_raw_hash` that no longer matches the live bytes — bage
    /// refuses to discard or relocate content the caller did not see. A hard
    /// reject: nothing is unlinked/moved (SPEC §8.1 drift anchor).
    #[error("raw_hash drift for {path:?}: live bytes no longer match expected")]
    Drift { path: String },
    /// A `create_file` (or a `move_file` destination) target already exists —
    /// bage never clobbers, the non-existence anchor is absolute. A hard
    /// reject: nothing is written.
    #[error("target already exists: {path:?}")]
    Exists { path: String },
    /// A `delete_file`/`move_file` source path does not exist — nothing to
    /// operate on, distinct from a drift reject.
    #[error("target does not exist: {path:?}")]
    NotFound { path: String },
    /// The op names an env file: `.env`, any `*.env` or any `.env.*`
    /// (DL-405, DL-408). Its bytes may be secrets, and a GDD write folds what
    /// it writes into the graph, so no leg creates, edits, moves or deletes
    /// one. Refused before any write: nothing is touched. `.env.example` is
    /// not barred.
    #[error(
        "{path:?} is an env file (`.env`, `*.env` or `.env.*`), which GDD never writes: it may hold secrets. Only `.env.example` is allowed. Nothing was written"
    )]
    NeverIngested { path: String },
    /// Any other bage session failure (format/lint/parse/IO/WAL, a recovery
    /// that could not run) — passed through unwrapped so a caller can branch
    /// on `SessionError`'s own variants. bage undid the op in full, so the
    /// disk is as the op found it.
    #[error("session: {0}")]
    Session(#[source] SessionError),
    /// The op's change LANDED and is durable, then clearing its WAL intent
    /// failed. The intent is marked landed, so [`Coordinator::recover`] keeps
    /// the change. The caller owns a landed mutation with no graph fold behind
    /// it — the opposite of every reject, which touches nothing.
    #[error(
        "{path:?}: the change LANDED on disk but its WAL intent was not cleared; \
         recovery keeps the change: {source}"
    )]
    LandedWalNotCleared {
        /// The file the change landed on (a move's destination).
        path: String,
        /// The failed clear.
        #[source]
        source: WalError,
    },
    /// The op failed with `cause`, and bage's undo left `residue` behind: a
    /// path still holding the op's bytes (recovery finishes that undo), a path
    /// kept because another writer changed it since, or a stray intent.
    #[error("{cause}; left behind: {}", residue_list(.residue))]
    LeftBehind {
        /// The failure, classified exactly as it would be alone.
        cause: Box<CoordinatorError>,
        /// What the undo could not finish, one entry per path or intent.
        residue: Vec<Residue>,
    },
    /// Recovery ran to completion but left these paths as found: each holds
    /// bytes its unfinished op neither started from nor wrote, or the log
    /// cannot order the writes to it. Their intents are cleared, so this
    /// report is the only record of them.
    #[error("GDD recovery left {} path(s) as found: {}", .left.len(), left_list(.left))]
    RecoverLeftPaths {
        /// Each path left as found, with the intent that touched it.
        left: Vec<LeftPath>,
    },
    /// Reading the file back after a committed edit failed — the edit landed,
    /// but the post-edit bytes the graph fold must ground itself in are
    /// unobtainable. Loud, never a silent fold over guessed content.
    #[error("post-edit read-back of {path:?}: {source}")]
    PostEditRead {
        /// The just-edited file.
        path: String,
        /// The underlying IO failure.
        #[source]
        source: std::io::Error,
    },
    /// The file's bytes changed between the committed edit and the read-back
    /// (an external writer raced the commit): the returned `EditResult`'s
    /// hashes no longer describe the live file, so the graph fold cannot
    /// proceed. Loud typed reject; the caller re-resolves and retries.
    #[error(
        "post-edit read-back of {path:?} no longer matches the committed file hash \
         (external concurrent mutation)"
    )]
    PostEditDrift {
        /// The just-edited file.
        path: String,
    },
    /// The shared WAL root could not be scanned for dead processes' logs, or a
    /// replayed log could not be removed.
    #[error(transparent)]
    WalHome(#[from] crate::wal_home::WalHomeError),
}

/// A committed region edit plus the VERIFIED live post-edit file bytes: the
/// read-back is hash-checked against the `EditResult`'s own
/// `new_file_raw_hash`, so `post_bytes` is guaranteed to be exactly the file
/// state the result describes — the grounding
/// `hylla_gdd::reingest_intersection_changeset` requires (SPEC §6.7.5:1623
/// re-ingest from live post-edit bytes).
#[derive(Debug)]
pub struct AppliedEdit {
    /// bage's write-back contract for the landed edit (SPEC §8.2).
    pub result: EditResult,
    /// The live post-edit file bytes, verified against
    /// `result.new_file_raw_hash`.
    pub post_bytes: Vec<u8>,
}

/// What a successful [`Coordinator::recover`] has to tell its caller.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Recovery {
    /// Dead processes' logs that were replayed but not removed, because
    /// they hold files this build does not read. Each needs a person to
    /// delete it; until then every start replays and reports it again.
    pub kept: Vec<KeptLog>,
}

/// Reclassifies a raw [`SessionError`] from an op on `path` into
/// [`CoordinatorError`]. Matched with no wildcard: a new bage variant fails
/// to compile here rather than slipping into the arm that promises an
/// untouched disk.
fn classify(err: SessionError, path: &str) -> CoordinatorError {
    match err {
        SessionError::Conflict { path, reason } => {
            CoordinatorError::RegionConflict { path, reason }
        }
        SessionError::Drift { path } => CoordinatorError::Drift { path },
        SessionError::Exists { path } => CoordinatorError::Exists { path },
        SessionError::NotFound { path } => CoordinatorError::NotFound { path },
        SessionError::LandedWalNotCleared { source } => CoordinatorError::LandedWalNotCleared {
            path: path.to_string(),
            source,
        },
        SessionError::LeftBehind { cause, residue } => CoordinatorError::LeftBehind {
            cause: Box::new(classify(*cause, path)),
            residue,
        },
        other @ (SessionError::Usage(_)
        | SessionError::Format { .. }
        | SessionError::Lint { .. }
        | SessionError::Parse { .. }
        | SessionError::Splice { .. }
        | SessionError::Wal(_)
        | SessionError::RecoverUnusable { .. }
        | SessionError::Write { .. }
        | SessionError::RecoverMissingOriginal { .. }
        | SessionError::Io { .. }) => CoordinatorError::Session(other),
    }
}

fn session_over(wal_dir: PathBuf) -> Session {
    Session::new(Box::new(Adapter::new()), Box::new(XxHasher), wal_dir)
}

/// Refuses the op when any path it touches is an env file (DL-405, DL-408). Every
/// write op calls this first, so the refusal precedes bage's WAL, its lock
/// and the disk.
fn refuse_env(paths: &[&str]) -> Result<(), CoordinatorError> {
    match paths
        .iter()
        .find(|path| hylla_model::is_never_ingested(camino::Utf8Path::new(path)))
    {
        Some(path) => Err(CoordinatorError::NeverIngested {
            path: (*path).to_owned(),
        }),
        None => Ok(()),
    }
}

fn residue_list(residue: &[Residue]) -> String {
    residue
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

fn left_list(left: &[LeftPath]) -> String {
    left.iter()
        .map(|l| format!("{:?} (intent {})", l.path, l.intent))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Coordinates region-anchored edits + whole-file legs against `NodeId`s.
///
/// Owns exactly ONE long-lived `bage::session::Session` (and therefore one
/// durable WAL home) for the whole process. Server-owned lifecycle (G2):
/// the single shared `Session` is what makes same-file cross-call
/// serialization work — bage's per-file lock map lives inside the `Session`,
/// so two edits to the same file serialize ONLY when they go through the
/// SAME `Session` instance (a fresh per-call `Session` would carry its own
/// empty lock map and let concurrent same-file writers interleave, SPEC
/// §6.7.6.1). The resolver is NOT owned — it is passed per [`apply_edit`]
/// call, since the node→locator lookup is request-scoped (the caller already
/// holds the node it fetched) while the WAL-backed `Session` is not.
pub struct Coordinator {
    session: Session,
    home: Option<WalHome>,
}

impl Coordinator {
    /// Builds a coordinator with one `Session` rooted at the durable
    /// `wal_dir`, using bage's real tree-sitter `Adapter` and `XxHasher` —
    /// the exact combination `hylla-ingest` used to produce the locators this
    /// coordinator resolves edits against, so region hashes always agree. The
    /// directory need not exist: bage's WAL append creates it lazily and
    /// [`recover`](Self::recover) tolerates its absence.
    ///
    /// `wal_dir` must belong to this coordinator alone: recovery replays every
    /// intent in it as a crash. A root other processes also use takes
    /// [`claim`](Self::claim).
    pub fn new(wal_dir: impl Into<PathBuf>) -> Self {
        Self {
            session: session_over(wal_dir.into()),
            home: None,
        }
    }

    /// Builds a coordinator whose log is its own locked directory under
    /// `root`, a root other processes on the same data dir share. Its
    /// [`recover`](Self::recover) replays only logs whose writers are gone.
    ///
    /// # Errors
    /// [`CoordinatorError::WalHome`] when the directory cannot be claimed.
    pub fn claim(root: impl Into<PathBuf>) -> Result<Self, CoordinatorError> {
        let home = WalHome::claim(root)?;
        Ok(Self {
            session: session_over(home.dir().to_path_buf()),
            home: Some(home),
        })
    }

    /// Startup crash-recovery (G2, SPEC §6.7.6 step 5): replays every WAL
    /// intent a prior process left, keeping landed changes, undoing unfinished
    /// ones, and clearing the WAL so no intent replays twice. A no-op on an
    /// empty or absent WAL home, so it is safe to call once before serving.
    ///
    /// A [`claim`](Self::claim)ed coordinator replays its own directory, the
    /// intents an older build left loose in the root, and each other process's
    /// directory it can lock, which only a gone process's can be; a live
    /// process's log is never read.
    ///
    /// # Errors
    /// [`CoordinatorError::RecoverLeftPaths`] when bage left any path as
    /// found — the intents are gone, so this error is the only report of
    /// them; [`CoordinatorError::Session`] when recovery could not run;
    /// [`CoordinatorError::WalHome`] when the shared root cannot be scanned
    /// or a replayed log cannot be removed.
    ///
    /// A replayed log kept only because it holds other files is not an
    /// error: its intents are replayed and nothing is deleted. It comes back
    /// in [`Recovery::kept`] for the caller to show.
    pub fn recover(&self) -> Result<Recovery, CoordinatorError> {
        let mut left = self.recover_dir(&self.session.wal_dir)?;
        let mut kept = Vec::new();
        if let Some(home) = &self.home {
            left.extend(self.recover_dir(home.root())?);
            for orphan in home.orphans()? {
                left.extend(self.recover_dir(orphan.dir())?);
                kept.extend(orphan.release()?);
            }
        }
        if left.is_empty() {
            Ok(Recovery { kept })
        } else {
            Err(CoordinatorError::RecoverLeftPaths { left })
        }
    }

    fn recover_dir(&self, dir: &std::path::Path) -> Result<Vec<LeftPath>, CoordinatorError> {
        self.session
            .recover(dir)
            .map(|report| report.left)
            .map_err(CoordinatorError::Session)
    }

    /// Applies a single region-anchored edit to `node_id`'s current
    /// locator, replacing its span with `new_text`.
    ///
    /// Resolves `node_id` via `resolver` to a `Locator`, converts it to the
    /// `Region`/`FileAnchor` pair bage needs, then drives `prepare` →
    /// `commit`. An `Exact` or `Shifted` resolve inside bage proceeds
    /// (`Shifted` lands at the NEW offset, never the stale one — bage's
    /// no-lost-update contract); a `Conflict`/`Ambiguous` resolve is a hard
    /// reject surfaced as [`CoordinatorError::RegionConflict`]. `commit`
    /// re-resolves under this `Session`'s per-file lock, so a concurrent
    /// same-file writer that raced this one either serializes behind it or,
    /// if the winner already rewrote the region, hard-rejects here — never a
    /// silent interleave (SPEC §6.7.6.1). bage undoes a failed commit and
    /// clears its intent; [`CoordinatorError::LandedWalNotCleared`] means the
    /// edit is durable, and [`CoordinatorError::LeftBehind`] names what the
    /// undo could not finish.
    ///
    /// Returns the [`AppliedEdit`] pair: the `EditResult` plus the live
    /// post-edit bytes read back and VERIFIED against
    /// `new_file_raw_hash` — a read-back that no longer matches (an external
    /// writer raced the commit) is a loud
    /// [`CoordinatorError::PostEditDrift`], never silently-mismatched
    /// grounding for the graph fold.
    pub fn apply_edit(
        &self,
        resolver: &dyn NodeLocatorResolver,
        node_id: &NodeId,
        new_text: impl Into<String>,
    ) -> Result<AppliedEdit, CoordinatorError> {
        let locator = resolver.locate(node_id)?;
        refuse_env(&[locator.file_path.as_str()])?;
        let edit = region::Edit {
            region: locator_to_region(&locator),
            new_text: new_text.into(),
        };
        let anchor = locator_to_anchor(&locator);

        let path = locator.file_path.as_str();
        let plan = self
            .session
            .prepare(&[edit], std::slice::from_ref(&anchor))
            .map_err(|e| classify(e, path))?;
        self.commit_plan(&plan, path)
    }

    /// Commits a prepared single-file `plan` and verifies the read-back. No
    /// rollback on failure: bage has already undone the commit, and a clear
    /// here would drop the intent it keeps for an unfinished undo.
    fn commit_plan(&self, plan: &Plan, path: &str) -> Result<AppliedEdit, CoordinatorError> {
        let mut results = self.session.commit(plan).map_err(|e| classify(e, path))?;
        let result = results.remove(0);
        let post_bytes =
            std::fs::read(&result.path).map_err(|source| CoordinatorError::PostEditRead {
                path: result.path.clone(),
                source,
            })?;
        if raw_hash(&XxHasher, &post_bytes) != result.new_file_raw_hash {
            return Err(CoordinatorError::PostEditDrift { path: result.path });
        }
        Ok(AppliedEdit { result, post_bytes })
    }

    /// Creates a new file at `path` with `content`, returning the whole-file
    /// [`EditResult`] (byte/line span + recomputed hashes over the entire new
    /// bytes) a caller folds into a freshly-minted file [`hylla_model::Node`].
    ///
    /// Whole-file legs need no `NodeId` resolve — bage's `create_file` is
    /// self-contained (its own per-file lock + WAL, no `prepare`/`commit`
    /// pair), so this bypasses the resolver entirely. A pre-existing path is a
    /// hard [`CoordinatorError::Exists`] reject (no clobber, SPEC §8.1); a
    /// format/lint/parse-floor failure over `content` rejects with nothing
    /// written. [`CoordinatorError::LandedWalNotCleared`] means the file was
    /// created; [`CoordinatorError::LeftBehind`] names what the undo left.
    pub fn create_file(&self, path: &str, content: &str) -> Result<EditResult, CoordinatorError> {
        refuse_env(&[path])?;
        self.session
            .create_file(path, content, None)
            .map_err(|e| classify(e, path))
    }

    /// Verifies `path`'s live bytes STILL hash to `expected_raw_hash` WITHOUT
    /// mutating disk — [`Self::delete_file`]'s drift gate DECOUPLED from the
    /// unlink.
    ///
    /// Why decoupled: the delete leg must run its graph-close BEFORE the
    /// destructive disk op (so a rejected working-band fold never strands an
    /// unlink with an orphaned open node), yet a stale-hash drift must still
    /// hard-reject touching NEITHER graph NOR disk. This pre-gate lets the leg
    /// reject drift up front, before the graph close fires. Uses the SAME plain
    /// [`std::fs::read`] + [`XxHasher`] `raw_hash` bage's own gate uses, so a
    /// pass here and the re-check inside the subsequent `delete_file` agree —
    /// barring an external writer racing in the tiny window between (the
    /// file-first residual every leg tolerates, backstopped by V7 reconcile).
    ///
    /// A missing path is [`CoordinatorError::NotFound`]; a live-hash mismatch is
    /// [`CoordinatorError::Drift`]; any other read IO error maps through the
    /// shared [`classify`] path exactly as bage's `read_for_anchor` would.
    pub fn verify_raw_hash(
        &self,
        path: &str,
        expected_raw_hash: &str,
    ) -> Result<(), CoordinatorError> {
        let live = std::fs::read(path).map_err(|e| {
            classify(
                if e.kind() == std::io::ErrorKind::NotFound {
                    SessionError::NotFound {
                        path: path.to_string(),
                    }
                } else {
                    SessionError::Io {
                        op: "read",
                        path: path.to_string(),
                        source: e,
                    }
                },
                path,
            )
        })?;
        if raw_hash(&XxHasher, &live) != expected_raw_hash {
            return Err(CoordinatorError::Drift {
                path: path.to_string(),
            });
        }
        Ok(())
    }

    /// Deletes `path`, gated by `expected_raw_hash`, returning the confirmed
    /// [`DeleteResult`] a caller uses to close the file node's version window.
    ///
    /// A live-bytes drift from `expected_raw_hash` is a hard
    /// [`CoordinatorError::Drift`] reject that unlinks NOTHING (bage never
    /// discards bytes the caller did not see); a missing path is
    /// [`CoordinatorError::NotFound`]. [`CoordinatorError::LandedWalNotCleared`]
    /// means `path` is gone; [`CoordinatorError::LeftBehind`] names what the
    /// undo left.
    pub fn delete_file(
        &self,
        path: &str,
        expected_raw_hash: &str,
    ) -> Result<DeleteResult, CoordinatorError> {
        refuse_env(&[path])?;
        self.session
            .delete_file(path, expected_raw_hash)
            .map_err(|e| classify(e, path))
    }

    /// Relocates `from` to `to`, preserving the bytes unchanged, returning the
    /// [`MoveResult`] whose `dest` carries the destination's whole-file
    /// [`EditResult`].
    ///
    /// Gated by the source `expected_raw_hash` (drift = hard
    /// [`CoordinatorError::Drift`] reject) and destination non-existence
    /// (clobber = [`CoordinatorError::Exists`] reject). Those typed rejects
    /// move NOTHING. [`CoordinatorError::LandedWalNotCleared`] (path = `to`)
    /// means the move completed; [`CoordinatorError::LeftBehind`] names what
    /// the undo left.
    pub fn move_file(
        &self,
        from: &str,
        to: &str,
        expected_raw_hash: &str,
    ) -> Result<MoveResult, CoordinatorError> {
        refuse_env(&[from, to])?;
        self.session
            .move_file(from, to, expected_raw_hash)
            .map_err(|e| classify(e, to))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use bage::hashing::{XxHasher, raw_hash};
    use bage::region::hash_region;
    use camino::Utf8PathBuf;
    use hylla_model::{ArtifactRef, HashHex, Locator, NodeIdBuilder};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::resolve::InMemoryLocatorResolver;

    const GO_SRC: &str = "package main\n\nfunc a() {}\n\nfunc b() {}\n\nfunc c() {}\n";

    fn node_id(segment: &str) -> NodeId {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        NodeIdBuilder::new(&artifact).segment(segment).build()
    }

    /// Builds a `Locator` anchoring the byte span of `needle` within `src`
    /// as it exists in `src` (not necessarily where it lives in the live
    /// file — tests use this to construct a deliberately stale locator).
    fn locator_for(path: &str, src: &str, needle: &str) -> Locator {
        let start = src.find(needle).unwrap();
        let end = start + needle.len();
        Locator {
            file_path: Utf8PathBuf::from(path),
            start_byte: start as u64,
            end_byte: end as u64,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 0,
            region_hash: HashHex::parse(hash_region(src.as_bytes(), start, end)).unwrap(),
            file_raw_hash: HashHex::parse(raw_hash(&XxHasher, src.as_bytes())).unwrap(),
            file_norm_hash: HashHex::parse(bage::hashing::norm_hash(&XxHasher, src.as_bytes()))
                .unwrap(),
        }
    }

    /// Builds a coordinator over `wal_dir` plus a one-entry resolver for
    /// `node` — the resolver is now a per-call argument (server-owned session,
    /// request-scoped resolver), so tests carry it alongside the coordinator.
    fn coordinator_with(
        wal_dir: &std::path::Path,
        node: NodeId,
        locator: Locator,
    ) -> (Coordinator, InMemoryLocatorResolver) {
        let mut resolver = InMemoryLocatorResolver::new();
        resolver.insert(node, locator);
        (Coordinator::new(wal_dir.to_path_buf()), resolver)
    }

    fn read(path: &camino::Utf8Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn exact_edit_commits_at_its_anchored_offset() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();

        let node = node_id("main.go/a");
        let locator = locator_for(path.as_str(), GO_SRC, "func a() {}");
        let (coordinator, resolver) = coordinator_with(wal_dir.path(), node.clone(), locator);

        let applied = coordinator
            .apply_edit(&resolver, &node, "func a() { return }")
            .unwrap();

        assert_eq!(applied.result.path, path.as_str());
        let live = read(&path);
        assert!(live.contains("func a() { return }"), "{live}");
        assert_eq!(
            applied.post_bytes,
            live.as_bytes(),
            "returned post-edit bytes ARE the live file"
        );
    }

    /// G2 crash-recovery (SPEC §6.7.6 step 5): a process that crashes AFTER a
    /// prepare recorded its WAL intent but BEFORE the matching commit leaves a
    /// dangling intent in the durable WAL home. On restart a fresh
    /// `Coordinator` over the SAME home `recover()`s it: the source file
    /// converges back to its pre-edit bytes (prepare stages nothing live, so
    /// there is no half-applied edit) and the WAL is cleared so no intent can
    /// ever replay twice — leaving nothing for the graph leg (which never ran,
    /// since commit never ran) to be inconsistent with.
    #[test]
    fn recover_converges_a_dangling_prepared_intent_and_clears_the_wal() {
        let dir = tempfile::tempdir().unwrap();
        // A DURABLE WAL home that outlives the "crashed" session — this is the
        // server-owned config-driven home in production; here a tempdir that
        // both the pre-crash and post-restart coordinators point at.
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();

        let locator = locator_for(path.as_str(), GO_SRC, "func a() {}");

        // "Session 1": prepare records the WAL intent, then the process
        // crashes — modelled by dropping the plan without committing.
        {
            let crashed = Coordinator::new(wal_dir.path().to_path_buf());
            let _plan = prepare(&crashed, &locator, "func a() { return }");
            assert_eq!(
                wal_files(wal_dir.path()).len(),
                1,
                "prepare persisted a WAL intent"
            );
            assert_eq!(read(&path), GO_SRC, "prepare stages nothing to the file");
        }

        // "Restart": a fresh Coordinator over the SAME durable WAL home
        // recovers the dangling intent.
        let restarted = Coordinator::new(wal_dir.path().to_path_buf());
        restarted.recover().unwrap();

        assert_eq!(read(&path), GO_SRC, "file converged to its pre-edit bytes");
        assert!(
            wal_files(wal_dir.path()).is_empty(),
            "no dangling intent survives recovery"
        );
        restarted.recover().unwrap();
        assert_eq!(read(&path), GO_SRC);
    }

    /// Intent files in `dir`, leaving out the claim's lock.
    fn intents(dir: &std::path::Path) -> usize {
        wal_files(dir)
            .iter()
            .filter(|p| p.file_name().is_some_and(|n| n != "lock"))
            .count()
    }

    /// Two coordinators claimed on one root: the one starting later replays
    /// nothing of the live one's log; once the live one is gone, the next
    /// start replays it and removes its directory.
    #[test]
    fn a_claimed_coordinator_replays_only_a_gone_writers_log() {
        let dir = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();
        let locator = locator_for(path.as_str(), GO_SRC, "func a() {}");

        let live = Coordinator::claim(root.path()).unwrap();
        let live_dir = live.session.wal_dir.clone();
        let _plan = prepare(&live, &locator, "func a() { return }");
        assert_eq!(intents(&live_dir), 1, "precondition: the live intent");

        let starting = Coordinator::claim(root.path()).unwrap();
        starting.recover().unwrap();
        assert_eq!(
            intents(&live_dir),
            1,
            "a live writer's intent is not replayed"
        );

        drop(live);
        let next = Coordinator::claim(root.path()).unwrap();
        next.recover().unwrap();
        assert!(
            !live_dir.exists(),
            "a gone writer's log is replayed and removed"
        );
        assert_eq!(read(&path), GO_SRC);
        assert!(
            starting.session.wal_dir.exists(),
            "a live writer's empty log stays"
        );
    }

    /// Intents an older build wrote straight into the root are still replayed.
    #[test]
    fn a_claimed_coordinator_replays_intents_loose_in_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();
        let locator = locator_for(path.as_str(), GO_SRC, "func a() {}");
        {
            let older = Coordinator::new(root.path().to_path_buf());
            let _plan = prepare(&older, &locator, "func a() { return }");
        }
        assert_eq!(intents(root.path()), 1, "precondition: a loose intent");
        let claimed = Coordinator::claim(root.path()).unwrap();
        claimed.recover().unwrap();
        assert_eq!(
            wal_files(root.path()),
            vec![claimed.session.wal_dir.clone()],
            "only the claimed dir is left"
        );
    }

    /// A gone writer's log that also holds a stray file is still replayed,
    /// and every start after it succeeds and names the folder it kept.
    #[test]
    fn a_gone_writers_log_with_a_stray_file_is_replayed_and_reported_every_start() {
        let dir = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();
        let locator = locator_for(path.as_str(), GO_SRC, "func a() {}");

        let dead_dir = {
            let dead = Coordinator::claim(root.path()).unwrap();
            let _plan = prepare(&dead, &locator, "func a() { return }");
            fs::write(dead.session.wal_dir.join(".DS_Store"), b"").unwrap();
            dead.session.wal_dir.clone()
        };
        assert_eq!(intents(&dead_dir), 2, "precondition: intent plus stray");

        for start in 0..3 {
            let next = Coordinator::claim(root.path()).unwrap();
            let recovery = next.recover().unwrap();
            assert_eq!(
                recovery
                    .kept
                    .iter()
                    .map(|k| (k.dir.clone(), k.files.clone()))
                    .collect::<Vec<_>>(),
                vec![(dead_dir.clone(), vec![".DS_Store".to_owned()])],
                "start {start}"
            );
            assert_eq!(intents(&dead_dir), 1, "only the stray file is left");
            assert!(dead_dir.join("lock").is_file(), "the lock stays");
        }
        assert_eq!(read(&path), GO_SRC);
    }

    /// Every file in the WAL home; bage keeps one per intent.
    fn wal_files(wal_dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        match fs::read_dir(wal_dir) {
            Ok(entries) => entries.map(|e| e.unwrap().path()).collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => panic!("read WAL home: {e}"),
        }
    }

    fn prepare(coordinator: &Coordinator, locator: &Locator, new_text: &str) -> Plan {
        let edit = region::Edit {
            region: locator_to_region(locator),
            new_text: new_text.into(),
        };
        coordinator
            .session
            .prepare(&[edit], std::slice::from_ref(&locator_to_anchor(locator)))
            .unwrap()
    }

    #[cfg(unix)]
    fn set_mode(path: &std::path::Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// A read-only WAL home after prepare: commit's appends to the existing
    /// intent file still succeed and the write lands, so the clear (an unlink)
    /// is the only step that fails — the one failure that leaves the change
    /// on disk. It must not wear a variant that promises an untouched disk,
    /// and recovery must keep the change rather than revert it.
    #[cfg(unix)]
    #[test]
    fn a_landed_edit_whose_clear_fails_is_reported_landed_and_kept_by_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();
        let locator = locator_for(path.as_str(), GO_SRC, "func a() {}");
        let coordinator = Coordinator::new(wal_dir.path().to_path_buf());

        let plan = prepare(&coordinator, &locator, "func a() { return }");
        set_mode(wal_dir.path(), 0o555);
        let err = coordinator.commit_plan(&plan, path.as_str()).unwrap_err();
        set_mode(wal_dir.path(), 0o755);

        assert!(
            matches!(&err, CoordinatorError::LandedWalNotCleared { path: p, .. } if p == path.as_str()),
            "{err}"
        );
        assert!(
            read(&path).contains("func a() { return }"),
            "the edit landed"
        );
        assert_eq!(
            wal_files(wal_dir.path()).len(),
            1,
            "the landed intent stays"
        );

        Coordinator::new(wal_dir.path().to_path_buf())
            .recover()
            .unwrap();
        assert!(
            read(&path).contains("func a() { return }"),
            "recovery keeps a landed change"
        );
        assert!(wal_files(wal_dir.path()).is_empty());
    }

    /// A commit that fails BEFORE its write lands (the file's directory
    /// refuses the atomic temp file) while the WAL home refuses the clear:
    /// bage puts the disk back but the intent stays. Returns the dirs, the
    /// file, and the error.
    #[cfg(unix)]
    fn reject_leaving_its_intent() -> (
        tempfile::TempDir,
        tempfile::TempDir,
        Utf8PathBuf,
        CoordinatorError,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();
        let locator = locator_for(path.as_str(), GO_SRC, "func a() {}");
        let coordinator = Coordinator::new(wal_dir.path().to_path_buf());

        let plan = prepare(&coordinator, &locator, "func a() { return }");
        set_mode(wal_dir.path(), 0o555);
        set_mode(dir.path(), 0o555);
        let err = coordinator.commit_plan(&plan, path.as_str()).unwrap_err();
        set_mode(dir.path(), 0o755);
        set_mode(wal_dir.path(), 0o755);
        (dir, wal_dir, path, err)
    }

    /// What the undo left must reach the caller typed, with the cause still
    /// classified — never flattened into a reject that promises nothing left.
    #[cfg(unix)]
    #[test]
    fn a_reject_whose_intent_stays_reports_it_as_left_behind() {
        let (_dir, wal_dir, path, err) = reject_leaving_its_intent();

        assert_eq!(read(&path), GO_SRC, "the reject wrote nothing");
        assert_eq!(wal_files(wal_dir.path()).len(), 1, "the intent stayed");
        let CoordinatorError::LeftBehind { cause, residue } = &err else {
            panic!("residue must not be dropped: {err}");
        };
        assert!(
            matches!(
                **cause,
                CoordinatorError::Session(SessionError::Write { .. })
            ),
            "{cause}"
        );
        assert!(
            matches!(residue.as_slice(), [Residue::IntentNotCleared { .. }]),
            "{residue:?}"
        );
    }

    /// Recovery that leaves a path as found clears its intent, so the report
    /// is the only record: it must fail loud naming the path, touching
    /// nothing. The same intent over an untouched file recovers clean.
    #[cfg(unix)]
    #[test]
    fn recovery_that_leaves_a_path_as_found_fails_loud_naming_it() {
        const FOREIGN: &str = "package main\n\nfunc foreign() {}\n";

        let (_dir, wal_dir, path, _err) = reject_leaving_its_intent();
        fs::write(&path, FOREIGN).unwrap();

        let err = Coordinator::new(wal_dir.path().to_path_buf())
            .recover()
            .unwrap_err();
        let CoordinatorError::RecoverLeftPaths { left } = &err else {
            panic!("a left path must fail recovery: {err}");
        };
        assert_eq!(
            left.iter().map(|l| l.path.as_str()).collect::<Vec<_>>(),
            [path.as_str()]
        );
        assert!(err.to_string().contains(path.as_str()), "{err}");
        assert_eq!(read(&path), FOREIGN, "left exactly as found");
        assert!(wal_files(wal_dir.path()).is_empty());

        let (_dir, wal_dir, path, _err) = reject_leaving_its_intent();
        Coordinator::new(wal_dir.path().to_path_buf())
            .recover()
            .expect("an untouched file needs nothing");
        assert_eq!(read(&path), GO_SRC);
    }

    /// A left-behind cause keeps its own classification, so a caller that
    /// branches on a stale region still sees one.
    #[test]
    fn a_left_behind_cause_keeps_its_classification() {
        let err = classify(
            SessionError::LeftBehind {
                cause: Box::new(SessionError::Conflict {
                    path: "main.go".into(),
                    reason: "stale".into(),
                }),
                residue: vec![Residue::ChangedSince {
                    path: "main.go".into(),
                }],
            },
            "main.go",
        );
        let CoordinatorError::LeftBehind { cause, residue } = &err else {
            panic!("{err}");
        };
        assert!(
            matches!(**cause, CoordinatorError::RegionConflict { .. }),
            "{cause}"
        );
        assert_eq!(residue.len(), 1);
        assert!(err.to_string().contains("changed since"), "{err}");
    }

    #[test]
    fn shifted_edit_proceeds_at_the_new_offset() {
        // The locator was captured against the ORIGINAL source; the live
        // file on disk has a header prepended, shifting every function's
        // byte offset without changing its content — bage's CST relocation
        // must find it and land the edit at the NEW offset.
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        let live_src = format!("// header\n{GO_SRC}");
        fs::write(&path, &live_src).unwrap();

        let node = node_id("main.go/c");
        // Anchored against the pre-header source, so the stale offset is
        // wrong on disk but the region_hash still matches the shifted node.
        let locator = locator_for(path.as_str(), GO_SRC, "func c() {}");
        let (coordinator, resolver) = coordinator_with(wal_dir.path(), node.clone(), locator);

        let applied = coordinator
            .apply_edit(&resolver, &node, "func c() { _ = 0 }")
            .unwrap();

        let live = read(&path);
        assert!(live.contains("func c() { _ = 0 }"), "{live}");
        assert!(live.starts_with("// header\n"), "{live}");
        assert_ne!(
            applied.result.changed_start,
            GO_SRC.find("func c() {}").unwrap(),
            "must land at the shifted offset, not the stale one"
        );
    }

    #[test]
    fn conflict_when_region_content_changed_is_a_typed_hard_reject() {
        // The live file's a() body differs from what the locator anchored
        // against — region_hash matches nothing live, a hard conflict.
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        let live_src = GO_SRC.replace("func a() {}", "func a() { x := 1; _ = x }");
        fs::write(&path, &live_src).unwrap();

        let node = node_id("main.go/a");
        let locator = locator_for(path.as_str(), GO_SRC, "func a() {}");
        let (coordinator, resolver) = coordinator_with(wal_dir.path(), node.clone(), locator);

        let err = coordinator
            .apply_edit(&resolver, &node, "func a() { return }")
            .unwrap_err();

        assert!(
            matches!(err, CoordinatorError::RegionConflict { .. }),
            "{err}"
        );
        assert_eq!(
            read(&path),
            live_src,
            "the untouched live file is preserved"
        );
    }

    #[test]
    fn ambiguous_twins_are_a_typed_hard_reject() {
        // Text-mode "line" nodes: two byte-identical lines share one
        // content hash at different offsets, so bage refuses to guess.
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("notes.txt")).unwrap();
        let original = "dup\nother\n";
        let live_src = "x\ndup\nmid\ndup\n";
        fs::write(&path, live_src).unwrap();

        let node = node_id("notes.txt/dup");
        let locator = locator_for(path.as_str(), original, "dup\n");
        let (coordinator, resolver) = coordinator_with(wal_dir.path(), node.clone(), locator);

        let err = coordinator
            .apply_edit(&resolver, &node, "replaced\n")
            .unwrap_err();

        assert!(
            matches!(err, CoordinatorError::RegionConflict { .. }),
            "{err}"
        );
        assert_eq!(read(&path), live_src);
    }

    /// A `Coordinator` for the whole-file legs — they address files by path,
    /// not by a resolved `NodeId`, so no resolver is involved at all.
    fn bare_coordinator(wal_dir: &std::path::Path) -> Coordinator {
        Coordinator::new(wal_dir.to_path_buf())
    }

    #[test]
    fn create_file_lands_new_bytes_and_returns_whole_file_result() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("new.go")).unwrap();
        let coordinator = bare_coordinator(wal_dir.path());

        let result = coordinator.create_file(path.as_str(), GO_SRC).unwrap();

        assert_eq!(result.path, path.as_str());
        assert_eq!(result.changed_start, 0);
        assert_eq!(result.changed_end, GO_SRC.len());
        assert_eq!(read(&path), GO_SRC);
        assert_eq!(
            result.new_file_raw_hash,
            raw_hash(&XxHasher, GO_SRC.as_bytes()),
            "whole-file raw_hash matches the landed bytes"
        );
    }

    /// No op writes a `.env` (DL-405), in any case spelling, and each refusal
    /// leaves the disk and the WAL as found. `.env.example` is written.
    #[test]
    fn every_write_op_refuses_a_env_path_and_touches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let coordinator = bare_coordinator(wal_dir.path());
        let is_env = |err: CoordinatorError| matches!(err, CoordinatorError::NeverIngested { .. });

        for name in [".env", ".ENV", "svc/.env"] {
            let path = root.join(name);
            let err = coordinator
                .create_file(path.as_str(), "KEY=secret\n")
                .unwrap_err();
            assert!(is_env(err), "{name}");
            assert!(!path.exists(), "{name} was created");
        }

        let secret = root.join(".env");
        fs::write(&secret, "KEY=secret\n").unwrap();
        let secret_hash = raw_hash(&XxHasher, b"KEY=secret\n");
        let plain = root.join("notes.go");
        fs::write(&plain, GO_SRC).unwrap();
        let plain_hash = raw_hash(&XxHasher, GO_SRC.as_bytes());

        let err = coordinator
            .delete_file(secret.as_str(), &secret_hash)
            .unwrap_err();
        assert!(is_env(err), "delete");
        let err = coordinator
            .move_file(
                plain.as_str(),
                secret.with_file_name(".Env").as_str(),
                &plain_hash,
            )
            .unwrap_err();
        assert!(is_env(err), "move onto a .env");
        let err = coordinator
            .move_file(
                secret.as_str(),
                root.join("public.txt").as_str(),
                &secret_hash,
            )
            .unwrap_err();
        assert!(is_env(err), "move a .env away");

        let node = node_id(".env/KEY");
        let (edit_coordinator, resolver) = coordinator_with(
            wal_dir.path(),
            node.clone(),
            locator_for(secret.as_str(), "KEY=secret\n", "secret"),
        );
        let err = edit_coordinator
            .apply_edit(&resolver, &node, "leaked")
            .unwrap_err();
        assert!(is_env(err), "edit");

        assert_eq!(read(&secret), "KEY=secret\n", "the .env is as found");
        assert_eq!(read(&plain), GO_SRC, "the move source is as found");
        assert!(!root.join("public.txt").exists());
        assert!(
            fs::read_dir(wal_dir.path()).map_or(true, |mut d| d.next().is_none()),
            "a refusal leaves no WAL intent"
        );

        let template = root.join(".env.example");
        coordinator
            .create_file(template.as_str(), "KEY=\n")
            .expect("an env template is not barred");
        assert_eq!(read(&template), "KEY=\n");
    }

    /// DL-408: a file ending in `.env` holds the same secrets as `.env`, so
    /// no GDD write may create one; `.env.example` stays writable.
    #[test]
    fn dl408_every_star_env_file_is_refused_before_any_write() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let coordinator = bare_coordinator(wal_dir.path());

        for name in ["prod.env", "app.env", "svc/staging.ENV"] {
            let path = root.join(name);
            let refused = coordinator.create_file(path.as_str(), "KEY=secret\n");
            assert!(
                matches!(refused, Err(CoordinatorError::NeverIngested { .. })),
                "{name}: expected NeverIngested, got {refused:?}"
            );
            assert!(!path.exists(), "{name} was created");
        }

        let template = root.join(".env.example");
        coordinator
            .create_file(template.as_str(), "KEY=\n")
            .expect("an env template is not barred");
    }

    /// A `.env.<suffix>` file is what dotenv loaders read per environment, so
    /// no op writes one, in any case spelling, and the template is exempt
    /// only by its exact name.
    #[test]
    fn every_dot_env_suffix_file_is_refused_before_any_write() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let coordinator = bare_coordinator(wal_dir.path());
        let is_env = |err: CoordinatorError| matches!(err, CoordinatorError::NeverIngested { .. });

        for name in [
            ".env.local",
            "web/.env.production",
            ".ENV.Development",
            ".env.json",
            ".env.Example",
        ] {
            let path = root.join(name);
            let err = coordinator
                .create_file(path.as_str(), "KEY=secret\n")
                .unwrap_err();
            assert!(is_env(err), "{name}");
            assert!(!path.exists(), "{name} was created");
        }

        let local = root.join(".env.local");
        fs::write(&local, "KEY=secret\n").unwrap();
        let local_hash = raw_hash(&XxHasher, b"KEY=secret\n");
        let plain = root.join("notes.go");
        fs::write(&plain, GO_SRC).unwrap();
        let plain_hash = raw_hash(&XxHasher, GO_SRC.as_bytes());

        let err = coordinator
            .delete_file(local.as_str(), &local_hash)
            .unwrap_err();
        assert!(is_env(err), "delete");
        let err = coordinator
            .move_file(
                plain.as_str(),
                root.join(".env.staging").as_str(),
                &plain_hash,
            )
            .unwrap_err();
        assert!(is_env(err), "move onto a .env.staging");
        let err = coordinator
            .move_file(
                local.as_str(),
                root.join("public.txt").as_str(),
                &local_hash,
            )
            .unwrap_err();
        assert!(is_env(err), "move a .env.local away");

        let node = node_id(".env.local/KEY");
        let (edit_coordinator, resolver) = coordinator_with(
            wal_dir.path(),
            node.clone(),
            locator_for(local.as_str(), "KEY=secret\n", "secret"),
        );
        let err = edit_coordinator
            .apply_edit(&resolver, &node, "leaked")
            .unwrap_err();
        assert!(is_env(err), "edit");

        assert_eq!(read(&local), "KEY=secret\n", "the .env.local is as found");
        assert_eq!(read(&plain), GO_SRC, "the move source is as found");
        assert!(!root.join("public.txt").exists());
        assert!(!root.join(".env.staging").exists());
        assert!(
            fs::read_dir(wal_dir.path()).map_or(true, |mut d| d.next().is_none()),
            "a refusal leaves no WAL intent"
        );

        let template = root.join(".env.example");
        coordinator
            .create_file(template.as_str(), "KEY=\n")
            .expect("an env template is not barred");
        assert_eq!(read(&template), "KEY=\n");
    }

    #[test]
    fn create_file_on_existing_path_is_a_typed_exists_reject() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();
        let coordinator = bare_coordinator(wal_dir.path());

        let err = coordinator
            .create_file(path.as_str(), "package other\n")
            .unwrap_err();

        assert!(matches!(err, CoordinatorError::Exists { .. }), "{err}");
        assert_eq!(read(&path), GO_SRC, "no clobber — original preserved");
    }

    #[test]
    fn delete_file_with_stale_raw_hash_hard_rejects_touching_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();
        let coordinator = bare_coordinator(wal_dir.path());

        // A raw_hash the live bytes do NOT match — bage must refuse to unlink.
        let stale = raw_hash(&XxHasher, b"package different\n");
        let err = coordinator.delete_file(path.as_str(), &stale).unwrap_err();

        assert!(matches!(err, CoordinatorError::Drift { .. }), "{err}");
        assert!(path.exists(), "the file was NOT unlinked");
        assert_eq!(read(&path), GO_SRC);
    }

    #[test]
    fn delete_file_with_matching_raw_hash_unlinks_and_confirms_the_hash() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();
        let coordinator = bare_coordinator(wal_dir.path());

        let expected = raw_hash(&XxHasher, GO_SRC.as_bytes());
        let result = coordinator.delete_file(path.as_str(), &expected).unwrap();

        assert_eq!(result.path, path.as_str());
        assert_eq!(result.raw_hash, expected);
        assert!(!path.exists(), "the file was unlinked");
    }

    #[test]
    fn verify_raw_hash_passes_on_match_and_never_unlinks() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();
        let coordinator = bare_coordinator(wal_dir.path());

        let expected = raw_hash(&XxHasher, GO_SRC.as_bytes());
        coordinator
            .verify_raw_hash(path.as_str(), &expected)
            .expect("matching hash verifies");
        // Non-destructive: the drift gate decoupled from the unlink leaves bytes.
        assert!(path.exists(), "verify never unlinks");
        assert_eq!(read(&path), GO_SRC);
    }

    #[test]
    fn verify_raw_hash_rejects_drift_touching_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();
        let coordinator = bare_coordinator(wal_dir.path());

        let stale = raw_hash(&XxHasher, b"package different\n");
        let err = coordinator
            .verify_raw_hash(path.as_str(), &stale)
            .unwrap_err();
        assert!(matches!(err, CoordinatorError::Drift { .. }), "{err}");
        assert!(path.exists(), "drift verify touches nothing");
    }

    #[test]
    fn verify_raw_hash_maps_missing_path_to_not_found() {
        let wal_dir = tempfile::tempdir().unwrap();
        let coordinator = bare_coordinator(wal_dir.path());
        let err = coordinator
            .verify_raw_hash("/no/such/path/main.go", "0000000000000000")
            .unwrap_err();
        assert!(matches!(err, CoordinatorError::NotFound { .. }), "{err}");
    }

    #[test]
    fn move_file_relocates_bytes_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let from = Utf8PathBuf::from_path_buf(dir.path().join("old.go")).unwrap();
        let to = Utf8PathBuf::from_path_buf(dir.path().join("new.go")).unwrap();
        fs::write(&from, GO_SRC).unwrap();
        let coordinator = bare_coordinator(wal_dir.path());

        let expected = raw_hash(&XxHasher, GO_SRC.as_bytes());
        let result = coordinator
            .move_file(from.as_str(), to.as_str(), &expected)
            .unwrap();

        assert_eq!(result.from, from.as_str());
        assert_eq!(result.dest.path, to.as_str());
        assert!(!from.exists(), "source unlinked");
        assert_eq!(read(&to), GO_SRC, "bytes relocated unchanged");
        assert_eq!(
            result.dest.new_file_raw_hash, expected,
            "moved bytes keep their raw_hash"
        );
    }

    #[test]
    fn move_file_with_stale_source_raw_hash_hard_rejects_touching_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let from = Utf8PathBuf::from_path_buf(dir.path().join("old.go")).unwrap();
        let to = Utf8PathBuf::from_path_buf(dir.path().join("new.go")).unwrap();
        fs::write(&from, GO_SRC).unwrap();
        let coordinator = bare_coordinator(wal_dir.path());

        let stale = raw_hash(&XxHasher, b"package different\n");
        let err = coordinator
            .move_file(from.as_str(), to.as_str(), &stale)
            .unwrap_err();

        assert!(matches!(err, CoordinatorError::Drift { .. }), "{err}");
        assert!(from.exists(), "source preserved");
        assert!(!to.exists(), "destination never created");
    }
}
