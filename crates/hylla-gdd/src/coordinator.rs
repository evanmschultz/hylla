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
//! rejection also triggers a best-effort [`bage::session::Session::rollback`]
//! so a failed edit never leaves its WAL intent dangling for a future
//! `recover` to replay.

use std::path::PathBuf;

use bage::hashing::XxHasher;
use bage::parser::Adapter;
use bage::region::{self, EditResult};
use bage::session::{Session, SessionError};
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
    /// Any other bage session failure (format/lint/parse/WAL/IO) — passed
    /// through unwrapped so a caller that needs finer detail can still
    /// branch on `SessionError`'s own typed variants.
    #[error("session: {0}")]
    Session(#[source] SessionError),
}

/// Reclassifies a raw [`SessionError`] into [`CoordinatorError`], pulling
/// the region_hash-conflict case out to its own variant (see the module
/// doc) and passing every other variant through unchanged.
fn classify(err: SessionError) -> CoordinatorError {
    match err {
        SessionError::Conflict { path, reason } => {
            CoordinatorError::RegionConflict { path, reason }
        }
        other => CoordinatorError::Session(other),
    }
}

/// Coordinates a single region-anchored edit against a `NodeId`.
///
/// Owns one `bage::session::Session` (and therefore one WAL directory) plus
/// the [`NodeLocatorResolver`] that turns a `NodeId` into the `Locator` the
/// edit is anchored against.
pub struct Coordinator {
    session: Session,
    resolver: Box<dyn NodeLocatorResolver>,
}

impl Coordinator {
    /// Builds a coordinator with a fresh `Session` rooted at `wal_dir`,
    /// using bage's real tree-sitter `Adapter` and `XxHasher` — the exact
    /// combination `hylla-ingest` used to produce the locators this
    /// coordinator resolves edits against, so region hashes always agree.
    pub fn new(wal_dir: impl Into<PathBuf>, resolver: Box<dyn NodeLocatorResolver>) -> Self {
        Self {
            session: Session::new(Box::new(Adapter::new()), Box::new(XxHasher), wal_dir.into()),
            resolver,
        }
    }

    /// Applies a single region-anchored edit to `node_id`'s current
    /// locator, replacing its span with `new_text`.
    ///
    /// Resolves `node_id` to a `Locator`, converts it to the `Region`/
    /// `FileAnchor` pair bage needs, then drives `prepare` → `commit`. An
    /// `Exact` or `Shifted` resolve inside bage proceeds (`Shifted` lands at
    /// the NEW offset, never the stale one — bage's no-lost-update
    /// contract); a `Conflict`/`Ambiguous` resolve is a hard reject
    /// surfaced as [`CoordinatorError::RegionConflict`]. If `commit` itself
    /// rejects (e.g. a concurrent writer raced this one under the file
    /// lock), the plan's WAL intent is rolled back before returning the
    /// error.
    pub fn apply_edit(
        &self,
        node_id: &NodeId,
        new_text: impl Into<String>,
    ) -> Result<EditResult, CoordinatorError> {
        let locator = self.resolver.locate(node_id)?;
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
            Ok(mut results) => Ok(results.remove(0)),
            Err(err) => {
                // Best-effort cleanup: commit already failed, so a secondary
                // rollback failure has nothing new to tell the caller — the
                // original commit error is what matters.
                let _ = self.session.rollback(&mut plan);
                Err(classify(err))
            }
        }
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

    fn coordinator_with(wal_dir: &std::path::Path, node: NodeId, locator: Locator) -> Coordinator {
        let mut resolver = InMemoryLocatorResolver::new();
        resolver.insert(node, locator);
        Coordinator::new(wal_dir.to_path_buf(), Box::new(resolver))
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
        let coordinator = coordinator_with(wal_dir.path(), node.clone(), locator);

        let result = coordinator
            .apply_edit(&node, "func a() { return }")
            .unwrap();

        assert_eq!(result.path, path.as_str());
        let live = read(&path);
        assert!(live.contains("func a() { return }"), "{live}");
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
        let coordinator = coordinator_with(wal_dir.path(), node.clone(), locator);

        let result = coordinator.apply_edit(&node, "func c() { _ = 0 }").unwrap();

        let live = read(&path);
        assert!(live.contains("func c() { _ = 0 }"), "{live}");
        assert!(live.starts_with("// header\n"), "{live}");
        assert_ne!(
            result.changed_start,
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
        let coordinator = coordinator_with(wal_dir.path(), node.clone(), locator);

        let err = coordinator
            .apply_edit(&node, "func a() { return }")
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
        let coordinator = coordinator_with(wal_dir.path(), node.clone(), locator);

        let err = coordinator.apply_edit(&node, "replaced\n").unwrap_err();

        assert!(
            matches!(err, CoordinatorError::RegionConflict { .. }),
            "{err}"
        );
        assert_eq!(read(&path), live_src);
    }
}
