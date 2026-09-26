//! The GDD edit-leg coordinator: a `NodeId`-addressed edit driven through
//! `bage::session::Session`'s two-phase, region-anchored, WAL-backed
//! protocol.
//!
//! `Session::prepare` is optimistic (no lock, WAL-only) and
//! `Session::commit` is the atomic point (per-file lock, re-resolve, atomic
//! write). Both stages can reject a stale region_hash as a `Conflict` — this
//! module surfaces that as one typed [`CoordinatorError::RegionConflict`]
//! regardless of which stage caught it, so a caller branches on "was this
//! edit stale" without needing to know bage's two-phase internals. A commit
//! rejection triggers a [`bage::session::Session::rollback`] to drop the WAL
//! intent, and a rollback that fails is reported beside the reject, never
//! dropped. When the rejection IS the WAL clear failing, the bytes are already
//! durable, so it carries its own [`CoordinatorError::PostCommitWalClear`]
//! instead of hiding among the rejects that touch nothing — and that variant
//! reports whether the rollback's retry dropped the intent, because that alone
//! decides whether the next recovery reverts the landed bytes.

use std::path::PathBuf;

use bage::hashing::{XxHasher, raw_hash};
use bage::parser::Adapter;
use bage::region::{self, EditResult};
use bage::session::{DeleteResult, MoveResult, Session, SessionError};
use hylla_model::NodeId;
use thiserror::Error;

use crate::resolve::{NodeLocatorResolver, ResolveNodeError, locator_to_anchor, locator_to_region};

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
    /// Any other bage session failure (format/lint/parse/IO, and a WAL
    /// failure from any stage EXCEPT the post-write commit clear, which is
    /// [`CoordinatorError::PostCommitWalClear`]) — passed through unwrapped
    /// so a caller that needs finer detail can still branch on
    /// `SessionError`'s own typed variants. A commit-stage failure reaching
    /// here left the file untouched; the whole-file legs also land here AFTER
    /// their durable op and do NOT yet split that out — each names its own
    /// observable check.
    #[error("session: {0}")]
    Session(#[source] SessionError),
    /// The commit WROTE the file and then failed clearing bage's WAL intent:
    /// the new bytes ARE durable and the graph was not folded. The caller owns
    /// a landed mutation to reconcile — the opposite recovery from every other
    /// commit reject, which touches no bytes at all, so the two may not share a
    /// variant.
    #[error(
        "post-commit WAL clear for {path:?}: the edit LANDED on disk; {}: {source}",
        wal_fate(.retry_failure)
    )]
    PostCommitWalClear {
        /// The file whose new bytes landed.
        path: String,
        /// The commit's failed clear.
        #[source]
        source: SessionError,
        /// `Some`: the rollback's retried clear failed too, so the next
        /// [`Coordinator::recover`] REVERTS the landed bytes — unless a later
        /// op's clear drops the shared log first, which makes them stay.
        /// `None`: the intent is gone and the bytes stay.
        retry_failure: Option<Box<SessionError>>,
    },
    /// A commit reject that touched no bytes, whose rollback then failed to
    /// drop the plan's WAL intent. The intent survives, and the next
    /// [`Coordinator::recover`] rewrites the file with its pre-edit bytes —
    /// discarding any change made to it in between — unless a later op's
    /// clear drops the shared log first. Not a clean reject: the caller owns
    /// a dangling intent, not just a retry.
    #[error("{reject}; its WAL rollback ALSO failed, so the intent survives: {rollback}")]
    RejectRollback {
        /// The commit reject, classified exactly as it would be alone.
        reject: Box<CoordinatorError>,
        /// The rollback's failed clear.
        #[source]
        rollback: SessionError,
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

/// Reclassifies a raw [`SessionError`] into [`CoordinatorError`], pulling
/// the region_hash-conflict case out to its own variant (see the module
/// doc) and passing every other variant through unchanged.
fn classify(err: SessionError) -> CoordinatorError {
    match err {
        SessionError::Conflict { path, reason } => {
            CoordinatorError::RegionConflict { path, reason }
        }
        SessionError::Drift { path } => CoordinatorError::Drift { path },
        SessionError::Exists { path } => CoordinatorError::Exists { path },
        SessionError::NotFound { path } => CoordinatorError::NotFound { path },
        other => CoordinatorError::Session(other),
    }
}

fn wal_fate(retry_failure: &Option<Box<SessionError>>) -> String {
    match retry_failure {
        Some(retry) => format!(
            "its intent still dangles (retried clear: {retry}) and the next recovery reverts it"
        ),
        None => "the retried clear dropped its intent, so the bytes stay".to_string(),
    }
}

/// Reclassifies a `Session::commit` failure, splitting out the ONE outcome
/// that owns a durable disk mutation. `rollback` is the retried clear's
/// outcome, the only evidence of whether the intent survived; a failed one
/// is never dropped, since a surviving intent rewrites the file at the next
/// recovery whichever way the commit went.
///
/// A plan appends its WAL intent in `prepare`, so the only WAL operation left
/// inside `commit` is the CLEAR that runs once every file is written: a WAL
/// failure from this stage means the new bytes ARE on disk. A single-file plan
/// rules out the other order — bage records a file as written only on its own
/// success arm, so a same-file reject cannot have landed anything — which
/// makes the split exact rather than a guess about which bytes moved.
fn classify_commit(
    path: &str,
    err: SessionError,
    rollback: Result<(), SessionError>,
) -> CoordinatorError {
    if matches!(err, SessionError::Wal(_)) {
        return CoordinatorError::PostCommitWalClear {
            path: path.to_string(),
            source: err,
            retry_failure: rollback.err().map(Box::new),
        };
    }
    match rollback {
        Ok(()) => classify(err),
        Err(rollback) => CoordinatorError::RejectRollback {
            reject: Box::new(classify(err)),
            rollback,
        },
    }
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
}

impl Coordinator {
    /// Builds a coordinator with one `Session` rooted at the durable
    /// `wal_dir`, using bage's real tree-sitter `Adapter` and `XxHasher` —
    /// the exact combination `hylla-ingest` used to produce the locators this
    /// coordinator resolves edits against, so region hashes always agree. The
    /// directory need not exist: bage's WAL append creates it lazily and
    /// [`recover`](Self::recover) tolerates its absence.
    pub fn new(wal_dir: impl Into<PathBuf>) -> Self {
        Self {
            session: Session::new(Box::new(Adapter::new()), Box::new(XxHasher), wal_dir.into()),
        }
    }

    /// Startup crash-recovery (G2, SPEC §6.7.6 step 5): replays any WAL
    /// intent left dangling by a process that crashed between a prepare and
    /// its commit, converging every affected file back to a consistent state
    /// and clearing the WAL so no intent replays twice. A no-op (never an
    /// error) when the WAL home is empty or absent — the common clean-start
    /// case — so it is always safe to call once before serving.
    pub fn recover(&self) -> Result<(), CoordinatorError> {
        self.session
            .recover(&self.session.wal_dir)
            .map_err(classify)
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
    /// silent interleave (SPEC §6.7.6.1). A commit reject leaves the file's
    /// bytes untouched and rolls the plan's WAL intent back before returning
    /// — a rollback that fails is [`CoordinatorError::RejectRollback`], never
    /// a clean reject. ONE commit failure carries its own variant: a failure
    /// clearing the WAL runs AFTER the write, so
    /// [`CoordinatorError::PostCommitWalClear`] means the edit is durable, and
    /// its `retry_failure` says whether the rollback's retry left the intent
    /// that the next recovery replays.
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
        let edit = region::Edit {
            region: locator_to_region(&locator),
            new_text: new_text.into(),
        };
        let anchor = locator_to_anchor(&locator);

        let mut plan = self
            .session
            .prepare(&[edit], std::slice::from_ref(&anchor))
            .map_err(classify)?;

        match self.session.commit(&plan) {
            Ok(mut results) => {
                let result = results.remove(0);
                let post_bytes = std::fs::read(&result.path).map_err(|source| {
                    CoordinatorError::PostEditRead {
                        path: result.path.clone(),
                        source,
                    }
                })?;
                if raw_hash(&XxHasher, &post_bytes) != result.new_file_raw_hash {
                    return Err(CoordinatorError::PostEditDrift { path: result.path });
                }
                Ok(AppliedEdit { result, post_bytes })
            }
            Err(err) => {
                let rollback = self.session.rollback(&mut plan);
                Err(classify_commit(locator.file_path.as_str(), err, rollback))
            }
        }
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
    /// written.
    ///
    /// A [`CoordinatorError::Session`] carries no such promise: bage clears
    /// its WAL intent AFTER the file is written and fsynced, so that failure
    /// leaves the new file in place. Until it splits into its own variant the
    /// caller's discriminator is `path` existing after a `Session` error,
    /// which the clobber reject cannot produce.
    pub fn create_file(&self, path: &str, content: &str) -> Result<EditResult, CoordinatorError> {
        self.session
            .create_file(path, content, None)
            .map_err(classify)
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
            classify(if e.kind() == std::io::ErrorKind::NotFound {
                SessionError::NotFound {
                    path: path.to_string(),
                }
            } else {
                SessionError::Io {
                    op: "read",
                    path: path.to_string(),
                    source: e,
                }
            })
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
    /// [`CoordinatorError::NotFound`].
    ///
    /// A [`CoordinatorError::Session`] carries no such promise: bage clears
    /// its WAL intent AFTER the unlink, so that failure means `path` is
    /// already GONE. Until it splits into its own variant the caller's
    /// discriminator is `path` no longer existing.
    pub fn delete_file(
        &self,
        path: &str,
        expected_raw_hash: &str,
    ) -> Result<DeleteResult, CoordinatorError> {
        self.session
            .delete_file(path, expected_raw_hash)
            .map_err(classify)
    }

    /// Relocates `from` to `to`, preserving the bytes unchanged, returning the
    /// [`MoveResult`] whose `dest` carries the destination's whole-file
    /// [`EditResult`].
    ///
    /// Gated by the source `expected_raw_hash` (drift = hard
    /// [`CoordinatorError::Drift`] reject) and destination non-existence
    /// (clobber = [`CoordinatorError::Exists`] reject). Those typed rejects
    /// move NOTHING.
    ///
    /// A [`CoordinatorError::Session`] does not carry that promise: bage
    /// unlinks the source and clears its WAL intent AFTER writing the
    /// destination, so either step failing leaves the destination in place —
    /// duplicated bytes, or a completed move reported as an error. Until that
    /// splits into its own variant the caller's discriminator is `to`
    /// EXISTING after a `Session` error, which only a landed write produces.
    pub fn move_file(
        &self,
        from: &str,
        to: &str,
        expected_raw_hash: &str,
    ) -> Result<MoveResult, CoordinatorError> {
        self.session
            .move_file(from, to, expected_raw_hash)
            .map_err(classify)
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
        use bage::region;

        use crate::resolve::{locator_to_anchor, locator_to_region};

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
        let wal_log = wal_dir.path().join("wal.log");
        {
            let crashed = Coordinator::new(wal_dir.path().to_path_buf());
            let edit = region::Edit {
                region: locator_to_region(&locator),
                new_text: "func a() { return }".into(),
            };
            let anchor = locator_to_anchor(&locator);
            let _plan = crashed
                .session
                .prepare(&[edit], std::slice::from_ref(&anchor))
                .unwrap();
            assert!(wal_log.exists(), "prepare persisted a WAL intent");
            assert_eq!(read(&path), GO_SRC, "prepare stages nothing to the file");
            // `crashed` (and `_plan`) drop here with the intent still on disk.
        }

        // "Restart": a fresh Coordinator over the SAME durable WAL home
        // recovers the dangling intent.
        let restarted = Coordinator::new(wal_dir.path().to_path_buf());
        restarted.recover().unwrap();

        assert_eq!(read(&path), GO_SRC, "file converged to its pre-edit bytes");
        assert!(!wal_log.exists(), "no dangling intent survives recovery");
        // Idempotent: a second recover over the now-clean home is a no-op.
        restarted.recover().unwrap();
        assert_eq!(read(&path), GO_SRC);
    }

    /// The ONE commit outcome that leaves bytes behind: bage writes every file
    /// and only then clears its WAL intent, so a WAL home the process cannot
    /// unlink from fails AFTER the edit is durable. The caller must be able to
    /// tell that from a reject that touched nothing — the two need opposite
    /// recovery, and the generic session reject promises no disk change.
    #[cfg(unix)]
    #[test]
    fn a_wal_clear_failure_reports_the_edit_as_landed_on_disk() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let log_home = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();

        // bage appends the intent and clears it through the same name, but the
        // append FOLLOWS a symlink while the clear unlinks the LINK. Pointing
        // the log out of a read-only WAL home therefore lets the append
        // succeed and leaves the clear — the only step that runs past the file
        // write — as the single operation that can still fail.
        let log = log_home.path().join("wal.log");
        let link = wal_dir.path().join("wal.log");
        fs::write(&log, b"").unwrap();
        std::os::unix::fs::symlink(&log, &link).unwrap();
        fs::set_permissions(wal_dir.path(), fs::Permissions::from_mode(0o555)).unwrap();

        let node = node_id("main.go/a");
        let locator = locator_for(path.as_str(), GO_SRC, "func a() {}");
        let (coordinator, resolver) = coordinator_with(wal_dir.path(), node.clone(), locator);

        let err = coordinator
            .apply_edit(&resolver, &node, "func a() { return }")
            .unwrap_err();

        fs::set_permissions(wal_dir.path(), fs::Permissions::from_mode(0o755)).unwrap();

        let live = read(&path);
        assert!(
            live.contains("func a() { return }"),
            "the edit is DURABLE on disk: {live}"
        );
        assert!(
            !fs::read(&log).unwrap().is_empty(),
            "the intent survives, so recovery will revert the landed edit"
        );
        assert!(
            matches!(
                err,
                CoordinatorError::PostCommitWalClear {
                    retry_failure: Some(_),
                    ..
                }
            ),
            "a landed-then-failed commit must NOT wear the reject variant that \
             promises no disk change, and must say the intent survived: {err}"
        );
    }

    fn wal_failure() -> SessionError {
        SessionError::Wal(bage::wal::WalError::Io {
            op: "remove",
            path: "wal.log".into(),
            source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        })
    }

    /// A commit-stage region conflict wrote nothing, so it must stay the
    /// retryable reject even though it arrives through the same arm as the
    /// post-write clear failure.
    #[test]
    fn a_commit_stage_conflict_stays_a_region_conflict() {
        let conflict = SessionError::Conflict {
            path: "main.go".into(),
            reason: "conflict".into(),
        };
        let err = classify_commit("main.go", conflict, Ok(()));
        assert!(
            matches!(err, CoordinatorError::RegionConflict { .. }),
            "{err}"
        );
    }

    /// A reject whose rollback failed leaves an intent that rewrites the file
    /// at the next recovery, so the caller must get BOTH causes, with the
    /// reject still classified — never the clean reject alone.
    #[test]
    fn a_reject_whose_rollback_failed_names_both_causes() {
        let conflict = SessionError::Conflict {
            path: "main.go".into(),
            reason: "stale region".into(),
        };
        let err = classify_commit("main.go", conflict, Err(wal_failure()));
        let CoordinatorError::RejectRollback { reject, rollback } = &err else {
            panic!("a failed rollback must not read as a clean reject: {err}");
        };
        assert!(
            matches!(**reject, CoordinatorError::RegionConflict { .. }),
            "{reject}"
        );
        assert!(matches!(rollback, SessionError::Wal(_)), "{rollback}");
        let text = err.to_string();
        assert!(text.contains("stale region"), "{text}");
        assert!(
            text.contains("Permission denied") || text.contains("permission denied"),
            "{text}"
        );
    }

    /// Whether the landed bytes survive the next recovery is decided by the
    /// rollback's retried clear, so the variant must carry THAT outcome and
    /// its message must not promise a revert the retry already cancelled.
    #[test]
    fn a_post_write_clear_failure_reports_whether_the_retry_dropped_the_intent() {
        let dropped = classify_commit("main.go", wal_failure(), Ok(()));
        assert!(
            matches!(
                dropped,
                CoordinatorError::PostCommitWalClear {
                    retry_failure: None,
                    ..
                }
            ),
            "{dropped}"
        );
        assert!(dropped.to_string().contains("the bytes stay"), "{dropped}");

        let kept = classify_commit("main.go", wal_failure(), Err(wal_failure()));
        assert!(
            matches!(
                kept,
                CoordinatorError::PostCommitWalClear {
                    retry_failure: Some(_),
                    ..
                }
            ),
            "{kept}"
        );
        assert!(
            kept.to_string().contains("next recovery reverts it"),
            "{kept}"
        );
    }

    /// Lands an edit on `main.go` whose WAL clear fails, then makes the WAL
    /// home writable again — the state a transient clear failure leaves. The
    /// returned tempdirs keep the paths alive for the caller.
    #[cfg(unix)]
    fn land_with_dangling_intent() -> (
        tempfile::TempDir,
        tempfile::TempDir,
        tempfile::TempDir,
        Utf8PathBuf,
        CoordinatorError,
    ) {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let log_home = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();

        let log = log_home.path().join("wal.log");
        fs::write(&log, b"").unwrap();
        std::os::unix::fs::symlink(&log, wal_dir.path().join("wal.log")).unwrap();
        fs::set_permissions(wal_dir.path(), fs::Permissions::from_mode(0o555)).unwrap();

        let node = node_id("main.go/a");
        let locator = locator_for(path.as_str(), GO_SRC, "func a() {}");
        let (coordinator, resolver) = coordinator_with(wal_dir.path(), node.clone(), locator);
        let err = coordinator
            .apply_edit(&resolver, &node, "func a() { return }")
            .unwrap_err();
        fs::set_permissions(wal_dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        (dir, wal_dir, log_home, path, err)
    }

    /// The restart half of `retry_failure: Some`: the landed bytes are on
    /// disk until the next start, and that start's `recover` puts the
    /// pre-edit bytes back. The variant's message promises exactly this, so a
    /// bage change to either half must turn this red before the message lies.
    #[cfg(unix)]
    #[test]
    fn a_dangling_intent_is_reverted_by_the_next_recovery() {
        let (_dir, wal_dir, _log_home, path, err) = land_with_dangling_intent();
        assert!(
            matches!(
                err,
                CoordinatorError::PostCommitWalClear {
                    retry_failure: Some(_),
                    ..
                }
            ),
            "{err}"
        );
        assert!(
            err.to_string().contains("next recovery reverts it"),
            "{err}"
        );
        assert!(
            read(&path).contains("func a() { return }"),
            "the edit is on disk until the restart"
        );

        Coordinator::new(wal_dir.path().to_path_buf())
            .recover()
            .unwrap();

        assert_eq!(read(&path), GO_SRC, "the restart reverted the landed edit");
        assert!(
            !wal_dir.path().join("wal.log").exists(),
            "the replayed intent cannot revert anything twice"
        );
    }

    /// The other fate `retry_failure` documents: the log is shared, so any
    /// later successful clear drops the dangling intent, and the landed edit
    /// then survives the restart with no graph fold behind it.
    #[cfg(unix)]
    #[test]
    fn a_later_clear_keeps_the_dangling_edit_on_disk() {
        let (dir, wal_dir, _log_home, path, _err) = land_with_dangling_intent();

        const OTHER: &str = "package main\n\nfunc z() {}\n";
        let other = Utf8PathBuf::from_path_buf(dir.path().join("other.go")).unwrap();
        fs::write(&other, OTHER).unwrap();
        let node = node_id("other.go/z");
        let locator = locator_for(other.as_str(), OTHER, "func z() {}");
        let (coordinator, resolver) = coordinator_with(wal_dir.path(), node.clone(), locator);
        coordinator
            .apply_edit(&resolver, &node, "func z() { return }")
            .expect("an unrelated edit succeeds once the WAL home is writable");

        Coordinator::new(wal_dir.path().to_path_buf())
            .recover()
            .unwrap();
        assert!(
            read(&path).contains("func a() { return }"),
            "the later clear dropped the intent, so the restart cannot revert the edit"
        );
    }

    /// End to end through bage: a commit that rejects BEFORE writing (the
    /// file's directory refuses the atomic temp file) while the WAL home
    /// refuses the rollback's clear. The file must be untouched, the intent
    /// must survive, and the error must be `RejectRollback` naming both.
    #[cfg(unix)]
    #[test]
    fn a_commit_reject_whose_rollback_fails_is_not_a_clean_reject() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let wal_dir = tempfile::tempdir().unwrap();
        let log_home = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("main.go")).unwrap();
        fs::write(&path, GO_SRC).unwrap();

        let log = log_home.path().join("wal.log");
        fs::write(&log, b"").unwrap();
        std::os::unix::fs::symlink(&log, wal_dir.path().join("wal.log")).unwrap();
        fs::set_permissions(wal_dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();

        let node = node_id("main.go/a");
        let locator = locator_for(path.as_str(), GO_SRC, "func a() {}");
        let (coordinator, resolver) = coordinator_with(wal_dir.path(), node.clone(), locator);
        let err = coordinator
            .apply_edit(&resolver, &node, "func a() { return }")
            .unwrap_err();

        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(wal_dir.path(), fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(read(&path), GO_SRC, "the reject wrote nothing");
        assert!(
            !fs::read(&log).unwrap().is_empty(),
            "the failed rollback left the intent behind"
        );
        let CoordinatorError::RejectRollback { reject, rollback } = &err else {
            panic!("a failed rollback must not read as a clean reject: {err}");
        };
        assert!(
            matches!(
                **reject,
                CoordinatorError::Session(SessionError::Write { .. })
            ),
            "{reject}"
        );
        assert!(matches!(rollback, SessionError::Wal(_)), "{rollback}");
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
