//! Real time-travel versioning: a monotonic [`Version`] number and the
//! [`VersionWindow`] that models the `(version_start, version_end)` lineage
//! spine.
//!
//! The Go MVP carried a `version_end`/`OpenVersionEnd` column on every row
//! and filtered every query by it, but no write path ever closed a window —
//! history rows never physically existed (`RUST_REWRITE_EVALUATION.md`
//! "Versioning honesty"). The locked ruling for this rebuild is REAL
//! time-travel: window-closing happens inside the atomic `apply()` (owned by
//! `hylla-storage-turso`), and `as_of_version` reads must see closed rows.
//! This module supplies the pure, storage-independent shape + the
//! forward-only comparator both adapters and the storage layer share.

use serde::{Deserialize, Serialize};

use crate::ModelError;

/// A monotonic, caller-supplied snapshot version number.
///
/// Forward-only per `(artifact_id, branch)`: re-ingesting an earlier commit
/// for the same key must be rejected at the ingest entry point (SPEC
/// §3.1.13/§3.7). This type only carries the comparator; the storage layer
/// enforces rejection against persisted state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Version(pub i64);

impl Version {
    /// Wraps a raw monotonic version number.
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    /// The raw `i64` value.
    pub fn value(self) -> i64 {
        self.0
    }

    /// True when `self` is strictly forward of `prior` — the same
    /// forward-only check the ingest entry point and the storage `apply()`
    /// upsert guard both need, expressed once here so nobody hand-rolls a
    /// `>=`-vs-`>` off-by-one.
    pub fn is_forward_from(self, prior: Version) -> bool {
        self > prior
    }
}

/// A half-open version window `[version_start, version_end)` — the unit of
/// real bi-temporal history.
///
/// `version_end = None` means the window is currently open (this is the HEAD
/// state for its key); closing a window records the version at which it
/// stopped being current, so a later `as_of_version` read can select the row
/// whose window contained the requested version instead of only ever seeing
/// the latest state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionWindow {
    /// The version at which this row became current.
    pub version_start: Version,
    /// The version at which this row stopped being current, or `None` if it
    /// is still open (HEAD).
    pub version_end: Option<Version>,
}

impl VersionWindow {
    /// Opens a new window starting at `version_start` with no end (HEAD).
    pub fn open(version_start: Version) -> Self {
        Self {
            version_start,
            version_end: None,
        }
    }

    /// True when this window has no `version_end` yet (it is HEAD).
    pub fn is_open(&self) -> bool {
        self.version_end.is_none()
    }

    /// Closes an open window at `version_end`, enforcing the forward-only
    /// invariant: a window may only close at a version strictly after the
    /// one it started at. Returns a new closed window rather than mutating
    /// in place — window-closing is a state transition, not a field tweak.
    ///
    /// # Errors
    /// Returns [`ModelError::NonForwardVersion`] if `version_end` is not
    /// strictly forward of `version_start`.
    pub fn close(self, version_end: Version) -> Result<Self, ModelError> {
        if !version_end.is_forward_from(self.version_start) {
            return Err(ModelError::NonForwardVersion {
                start: self.version_start.value(),
                end: version_end.value(),
            });
        }
        Ok(Self {
            version_start: self.version_start,
            version_end: Some(version_end),
        })
    }

    /// Whether `v` falls inside this window: `version_start <= v` and, if
    /// closed, `v < version_end`. This is the predicate an `as_of_version`
    /// read applies to select the historically-correct row.
    pub fn contains(&self, v: Version) -> bool {
        v >= self.version_start && self.version_end.is_none_or(|end| v < end)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn version_is_forward_from_smaller() {
        assert!(Version::new(2).is_forward_from(Version::new(1)));
        assert!(!Version::new(1).is_forward_from(Version::new(1)));
        assert!(!Version::new(1).is_forward_from(Version::new(2)));
    }

    #[test]
    fn open_window_has_no_end_and_is_open() {
        let w = VersionWindow::open(Version::new(1));
        assert!(w.is_open());
        assert_eq!(w.version_end, None);
    }

    #[test]
    fn close_forward_succeeds_and_stops_being_open() {
        let w = VersionWindow::open(Version::new(1))
            .close(Version::new(2))
            .expect("forward close");
        assert!(!w.is_open());
        assert_eq!(w.version_end, Some(Version::new(2)));
    }

    #[test]
    fn close_non_forward_is_rejected() {
        let w = VersionWindow::open(Version::new(5));
        let err = w.close(Version::new(5)).unwrap_err();
        assert_eq!(err, ModelError::NonForwardVersion { start: 5, end: 5 });

        let w = VersionWindow::open(Version::new(5));
        let err = w.close(Version::new(4)).unwrap_err();
        assert_eq!(err, ModelError::NonForwardVersion { start: 5, end: 4 });
    }

    #[test]
    fn contains_open_window_is_unbounded_above() {
        let w = VersionWindow::open(Version::new(3));
        assert!(!w.contains(Version::new(2)));
        assert!(w.contains(Version::new(3)));
        assert!(w.contains(Version::new(100)));
    }

    #[test]
    fn contains_closed_window_excludes_end() {
        let w = VersionWindow::open(Version::new(3))
            .close(Version::new(6))
            .unwrap();
        assert!(!w.contains(Version::new(2)));
        assert!(w.contains(Version::new(3)));
        assert!(w.contains(Version::new(5)));
        assert!(!w.contains(Version::new(6)));
    }
}
