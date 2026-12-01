//! The three time axes every node and edge row carries: the release version,
//! git commit time and the ingest snapshot. Each axis is a half-open pair
//! `[start, end)`; an end of [`OPEN`] means the row is still current.
//!
//! - **Version**: the project's declared release. Each end is a
//!   [`VersionPoint`]: the release number and the [`ReleaseRank`] beside it.
//!   [`NO_VERSION`] marks a row ingested without a release. A pre-release
//!   tail is text kept beside the row; a read chooses tails by [`TailRule`].
//! - **Git**: git's corrected commit date in UTC seconds. [`NO_GIT`] marks a
//!   row ingested without git. The commit hash is the identity and lives in the
//!   branch's mapping, never on the row.
//! - **Snapshot**: the order of ingesting.
//!
//! A git or version read never returns a row that has no git or no version
//! unless the predicate asks for those rows by name ([`GitPredicate::include_no_git`],
//! [`VersionPredicate::include_no_version`]).
//!
//! This module holds the pure types and predicates; it knows nothing of SQL.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::release::ReleaseRank;

/// The end of a pair that is still open: the row is current on that axis.
pub const OPEN: i64 = i64::MAX;

/// The git value of a row ingested without git. Git times are seconds after
/// the epoch, so a real commit time is always above it.
pub const NO_GIT: i64 = 0;

/// The version number of a row ingested without a release. Every real
/// release number is zero or more.
pub const NO_VERSION: i64 = -1;

/// Why a pair could not be built. Typed so callers branch on the variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AxisError {
    /// The start was not strictly below the end.
    #[error("{axis} pair must close forward: start={start} end={end}")]
    NotForward {
        /// Which axis.
        axis: Axis,
        /// The start value (the number, for the version axis).
        start: i64,
        /// The end value (the number, for the version axis).
        end: i64,
    },
    /// The start sat at or below the value reserved for "none" on that axis
    /// (or below zero for the snapshot). A none pair is built only through its
    /// `NONE` constant.
    #[error("{axis} pair start {start} is reserved or out of range")]
    ReservedStart {
        /// Which axis.
        axis: Axis,
        /// The offending start.
        start: i64,
    },
}

/// One of the three axes, named in errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    /// The release version.
    Version,
    /// The git commit time.
    Git,
    /// The ingest snapshot.
    Snapshot,
}

impl std::fmt::Display for Axis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Version => "version",
            Self::Git => "git",
            Self::Snapshot => "snapshot",
        })
    }
}

/// A point on the version axis: the release number and its rank.
///
/// Points order by number first, then by rank (field order drives the derived
/// `Ord`). A plain release has [`ReleaseRank::Release`], above every name
/// with a tail of the same number. Two tails of one number share one point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct VersionPoint {
    /// The release number.
    pub number: i64,
    /// Whether the name has a pre-release tail.
    pub rank: ReleaseRank,
}

impl VersionPoint {
    /// The point of a row with no version.
    pub const NONE: Self = Self {
        number: NO_VERSION,
        rank: ReleaseRank::Release,
    };

    /// The open end of the version axis.
    pub const OPEN: Self = Self {
        number: OPEN,
        rank: ReleaseRank::Release,
    };

    /// A point with an explicit rank.
    #[must_use]
    pub const fn new(number: i64, rank: ReleaseRank) -> Self {
        Self { number, rank }
    }

    /// A plain release: the number with [`ReleaseRank::Release`].
    #[must_use]
    pub const fn release(number: i64) -> Self {
        Self::new(number, ReleaseRank::Release)
    }

    /// A name with a tail: the number with [`ReleaseRank::Tail`].
    #[must_use]
    pub const fn tail(number: i64) -> Self {
        Self::new(number, ReleaseRank::Tail)
    }
}

/// True when `point` lies in the half-open window `[start, end)`.
fn window_contains<P: Ord>(start: &P, end: &P, point: &P) -> bool {
    start <= point && point < end
}

/// True when the half-open windows `[start, end)` and `[from, to)` share a
/// point. An empty window shares none.
fn window_overlaps<P: Ord>(start: &P, end: &P, from: &P, to: &P) -> bool {
    start < to && from < end && start < end && from < to
}

/// A row's window on the version axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VersionPair {
    start: VersionPoint,
    end: VersionPoint,
}

impl VersionPair {
    /// The pair of a row with no version: both ends at [`VersionPoint::NONE`].
    pub const NONE: Self = Self {
        start: VersionPoint::NONE,
        end: VersionPoint::NONE,
    };

    /// A real version window.
    ///
    /// # Errors
    /// [`AxisError::ReservedStart`] when the start number is below zero (the
    /// none pair is [`VersionPair::NONE`]); [`AxisError::NotForward`] when the
    /// start point is not below the end point.
    pub fn new(start: VersionPoint, end: VersionPoint) -> Result<Self, AxisError> {
        if start.number < 0 {
            return Err(AxisError::ReservedStart {
                axis: Axis::Version,
                start: start.number,
            });
        }
        if start >= end {
            return Err(AxisError::NotForward {
                axis: Axis::Version,
                start: start.number,
                end: end.number,
            });
        }
        Ok(Self { start, end })
    }

    /// A window from `start` that is still open.
    ///
    /// # Errors
    /// As [`VersionPair::new`].
    pub fn open_from(start: VersionPoint) -> Result<Self, AxisError> {
        Self::new(start, VersionPoint::OPEN)
    }

    /// The start point.
    #[must_use]
    pub const fn start(&self) -> VersionPoint {
        self.start
    }

    /// The end point.
    #[must_use]
    pub const fn end(&self) -> VersionPoint {
        self.end
    }

    /// True for the pair of a row with no version.
    #[must_use]
    pub fn is_none(&self) -> bool {
        self.start.number == NO_VERSION
    }

    /// True while the window is still open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.end.number == OPEN
    }

    /// True when `point` lies in `[start, end)`. A none pair contains no point.
    #[must_use]
    pub fn contains(&self, point: VersionPoint) -> bool {
        !self.is_none() && window_contains(&self.start, &self.end, &point)
    }

    /// True when the window shares a point with `[from, to)`. A none pair
    /// overlaps nothing.
    #[must_use]
    pub fn overlaps(&self, from: VersionPoint, to: VersionPoint) -> bool {
        !self.is_none() && window_overlaps(&self.start, &self.end, &from, &to)
    }
}

/// A row's window on the git axis, in corrected commit seconds (UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GitPair {
    start: i64,
    end: i64,
}

impl GitPair {
    /// The pair of a row with no git: `(NO_GIT, NO_GIT)`.
    pub const NONE: Self = Self {
        start: NO_GIT,
        end: NO_GIT,
    };

    /// A real git window.
    ///
    /// # Errors
    /// [`AxisError::ReservedStart`] when `start <= NO_GIT` (the none pair is
    /// [`GitPair::NONE`]); [`AxisError::NotForward`] when `start >= end`.
    pub fn new(start: i64, end: i64) -> Result<Self, AxisError> {
        if start <= NO_GIT {
            return Err(AxisError::ReservedStart {
                axis: Axis::Git,
                start,
            });
        }
        if start >= end {
            return Err(AxisError::NotForward {
                axis: Axis::Git,
                start,
                end,
            });
        }
        Ok(Self { start, end })
    }

    /// A window from `start` that is still open.
    ///
    /// # Errors
    /// As [`GitPair::new`].
    pub fn open_from(start: i64) -> Result<Self, AxisError> {
        Self::new(start, OPEN)
    }

    /// The start time.
    #[must_use]
    pub const fn start(&self) -> i64 {
        self.start
    }

    /// The end time.
    #[must_use]
    pub const fn end(&self) -> i64 {
        self.end
    }

    /// True for the pair of a row with no git.
    #[must_use]
    pub const fn is_none(&self) -> bool {
        self.start == NO_GIT
    }

    /// True while the window is still open.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.end == OPEN
    }

    /// True when `time` lies in `[start, end)`. A none pair contains no time.
    #[must_use]
    pub fn contains(&self, time: i64) -> bool {
        !self.is_none() && window_contains(&self.start, &self.end, &time)
    }

    /// True when the window shares a time with `[from, to)`. A none pair
    /// overlaps nothing.
    #[must_use]
    pub fn overlaps(&self, from: i64, to: i64) -> bool {
        !self.is_none() && window_overlaps(&self.start, &self.end, &from, &to)
    }
}

/// A row's window on the snapshot axis: the order of ingesting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SnapshotPair {
    start: i64,
    end: i64,
}

impl SnapshotPair {
    /// A snapshot window.
    ///
    /// # Errors
    /// [`AxisError::ReservedStart`] when `start < 0`; [`AxisError::NotForward`]
    /// when `start >= end`.
    pub fn new(start: i64, end: i64) -> Result<Self, AxisError> {
        if start < 0 {
            return Err(AxisError::ReservedStart {
                axis: Axis::Snapshot,
                start,
            });
        }
        if start >= end {
            return Err(AxisError::NotForward {
                axis: Axis::Snapshot,
                start,
                end,
            });
        }
        Ok(Self { start, end })
    }

    /// A window from `start` that is still open.
    ///
    /// # Errors
    /// As [`SnapshotPair::new`].
    pub fn open_from(start: i64) -> Result<Self, AxisError> {
        Self::new(start, OPEN)
    }

    /// The start snapshot.
    #[must_use]
    pub const fn start(&self) -> i64 {
        self.start
    }

    /// The end snapshot.
    #[must_use]
    pub const fn end(&self) -> i64 {
        self.end
    }

    /// True while the window is still open.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.end == OPEN
    }

    /// True when `snapshot` lies in `[start, end)`.
    #[must_use]
    pub fn contains(&self, snapshot: i64) -> bool {
        window_contains(&self.start, &self.end, &snapshot)
    }

    /// True when the window shares a snapshot with `[from, to)`.
    #[must_use]
    pub fn overlaps(&self, from: i64, to: i64) -> bool {
        window_overlaps(&self.start, &self.end, &from, &to)
    }
}

/// What a predicate selects on one axis: a point, or a half-open range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisSelect<P> {
    /// Rows whose window contains this point.
    At(P),
    /// Rows whose window shares a point with `[start, end)`.
    Range {
        /// The first point of the range.
        start: P,
        /// One past the last point of the range.
        end: P,
    },
}

/// A read filter on the git axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitPredicate {
    /// The point or range of commit times.
    pub select: AxisSelect<i64>,
    /// Also return rows with no git. Off unless asked for by name.
    #[serde(default)]
    pub include_no_git: bool,
}

impl GitPredicate {
    /// Rows current at commit time `time`.
    #[must_use]
    pub const fn at(time: i64) -> Self {
        Self {
            select: AxisSelect::At(time),
            include_no_git: false,
        }
    }

    /// Rows current at some time in `[start, end)`.
    #[must_use]
    pub const fn range(start: i64, end: i64) -> Self {
        Self {
            select: AxisSelect::Range { start, end },
            include_no_git: false,
        }
    }

    /// The same predicate, also returning rows with no git.
    #[must_use]
    pub const fn including_no_git(mut self) -> Self {
        self.include_no_git = true;
        self
    }

    /// True when a row with this git window passes the filter.
    #[must_use]
    pub fn matches(&self, pair: &GitPair) -> bool {
        if pair.is_none() {
            return self.include_no_git;
        }
        match self.select {
            AxisSelect::At(time) => pair.contains(time),
            AxisSelect::Range { start, end } => pair.overlaps(start, end),
        }
    }
}

/// Which pre-release tails a version read returns, by the tail text kept on
/// each row. A plain release has the empty tail.
///
/// No tail word has a built-in meaning and tails have no order: a reader
/// leaves them out, takes them in, or names them by text.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TailRule {
    /// Only plain releases (the empty tail). The default.
    #[default]
    Exclude,
    /// Plain releases and every tail.
    Include,
    /// Only rows whose tail is exactly this text. A plain release is not
    /// returned; a caller that wants both asks twice or uses [`Self::Include`].
    Exact(String),
    /// Only rows whose tail starts with this text and is not empty. A plain
    /// release is not returned, even for an empty prefix; a caller that wants
    /// both asks twice or uses [`Self::Include`].
    StartsWith(String),
}

impl TailRule {
    /// True when a row with this tail passes the rule. `tail` is the row's
    /// tail text, empty for a plain release.
    #[must_use]
    pub fn admits(&self, tail: &str) -> bool {
        match self {
            Self::Exclude => tail.is_empty(),
            Self::Include => true,
            Self::Exact(text) => !tail.is_empty() && tail == text,
            Self::StartsWith(prefix) => !tail.is_empty() && tail.starts_with(prefix.as_str()),
        }
    }

    /// True for the default rule, which the wire form leaves out.
    #[must_use]
    pub fn is_exclude(&self) -> bool {
        matches!(self, Self::Exclude)
    }
}

/// A read filter on the version axis.
///
/// [`Self::matches`] judges a row's window; [`Self::tails`] judges the
/// row's tail text. A row passes when both pass. A row with no version is
/// judged by [`Self::include_no_version`] alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionPredicate {
    /// The point or range of versions.
    pub select: AxisSelect<VersionPoint>,
    /// Also return rows with no version. Off unless asked for by name.
    #[serde(default)]
    pub include_no_version: bool,
    /// Which tails pass. Left out of the wire form when it is the default.
    #[serde(default, skip_serializing_if = "TailRule::is_exclude")]
    pub tails: TailRule,
}

impl VersionPredicate {
    /// Rows current at version `point`.
    #[must_use]
    pub const fn at(point: VersionPoint) -> Self {
        Self {
            select: AxisSelect::At(point),
            include_no_version: false,
            tails: TailRule::Exclude,
        }
    }

    /// Rows current at some version in `[start, end)`.
    #[must_use]
    pub const fn range(start: VersionPoint, end: VersionPoint) -> Self {
        Self {
            select: AxisSelect::Range { start, end },
            include_no_version: false,
            tails: TailRule::Exclude,
        }
    }

    /// The same predicate, also returning rows with no version.
    #[must_use]
    pub fn including_no_version(mut self) -> Self {
        self.include_no_version = true;
        self
    }

    /// The same predicate with this tail rule.
    #[must_use]
    pub fn with_tails(mut self, tails: TailRule) -> Self {
        self.tails = tails;
        self
    }

    /// True when a row with this version window passes the filter.
    #[must_use]
    pub fn matches(&self, pair: &VersionPair) -> bool {
        if pair.is_none() {
            return self.include_no_version;
        }
        match self.select {
            AxisSelect::At(point) => pair.contains(point),
            AxisSelect::Range { start, end } => pair.overlaps(start, end),
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn constants_match_the_design() {
        assert_eq!(OPEN, i64::MAX);
        assert_eq!(NO_GIT, 0);
        assert_eq!(NO_VERSION, -1);
    }

    #[test]
    fn git_point_at_start_inside_at_end_and_outside() {
        let pair = GitPair::new(100, 200).unwrap();
        assert!(pair.contains(100), "start is inside");
        assert!(pair.contains(150), "middle is inside");
        assert!(!pair.contains(200), "end is outside");
        assert!(!pair.contains(99), "before start is outside");
        assert!(!pair.contains(201), "after end is outside");
        assert!(GitPredicate::at(100).matches(&pair));
        assert!(!GitPredicate::at(200).matches(&pair));
    }

    #[test]
    fn version_point_at_start_inside_at_end_and_outside() {
        let pair = VersionPair::new(VersionPoint::release(10), VersionPoint::release(20)).unwrap();
        assert!(pair.contains(VersionPoint::release(10)));
        assert!(pair.contains(VersionPoint::release(15)));
        assert!(!pair.contains(VersionPoint::release(20)));
        assert!(!pair.contains(VersionPoint::release(9)));
        // A tail of the end number sorts below the end release.
        assert!(pair.contains(VersionPoint::tail(20)));
        // A tail of the start number sorts below the start release.
        assert!(!pair.contains(VersionPoint::tail(10)));
    }

    #[test]
    fn snapshot_point_at_start_inside_at_end_and_outside() {
        let pair = SnapshotPair::new(3, 7).unwrap();
        assert!(pair.contains(3));
        assert!(pair.contains(5));
        assert!(!pair.contains(7));
        assert!(!pair.contains(2));
        assert!(pair.overlaps(6, 10));
        assert!(!pair.overlaps(7, 10));
        assert!(!pair.overlaps(0, 3));
    }

    #[test]
    fn ranges_are_half_open() {
        let pair = GitPair::new(100, 200).unwrap();
        assert!(GitPredicate::range(150, 300).matches(&pair));
        assert!(GitPredicate::range(199, 300).matches(&pair));
        assert!(
            !GitPredicate::range(200, 300).matches(&pair),
            "touching end"
        );
        assert!(
            !GitPredicate::range(50, 100).matches(&pair),
            "touching start"
        );
        assert!(GitPredicate::range(50, 101).matches(&pair));
        assert!(!GitPredicate::range(150, 150).matches(&pair), "empty range");
    }

    #[test]
    fn git_range_from_one_never_matches_no_git_unless_named() {
        let none = GitPair::NONE;
        assert_eq!((none.start(), none.end()), (NO_GIT, NO_GIT));
        assert!(!GitPredicate::range(1, OPEN).matches(&none));
        assert!(!GitPredicate::range(0, OPEN).matches(&none));
        assert!(!GitPredicate::at(0).matches(&none));
        assert!(
            GitPredicate::range(1, OPEN)
                .including_no_git()
                .matches(&none)
        );
        assert!(GitPredicate::at(5).including_no_git().matches(&none));
        // Naming no-git rows still returns the rows the range selects.
        let real = GitPair::new(10, 20).unwrap();
        assert!(
            GitPredicate::range(1, OPEN)
                .including_no_git()
                .matches(&real)
        );
        assert!(
            !GitPredicate::range(30, OPEN)
                .including_no_git()
                .matches(&real)
        );
    }

    #[test]
    fn version_range_never_matches_no_version_unless_named() {
        let none = VersionPair::NONE;
        assert_eq!(none.start().number, NO_VERSION);
        assert_eq!(none.end().number, NO_VERSION);
        let all = VersionPredicate::range(VersionPoint::NONE, VersionPoint::OPEN);
        assert!(!all.matches(&none));
        assert!(!VersionPredicate::at(VersionPoint::NONE).matches(&none));
        assert!(all.including_no_version().matches(&none));
    }

    #[test]
    fn open_contains_every_finite_point() {
        let git = GitPair::open_from(1).unwrap();
        let version = VersionPair::open_from(VersionPoint::tail(0)).unwrap();
        let snapshot = SnapshotPair::open_from(0).unwrap();
        for p in [1, 2, 1_700_000_000, i64::MAX - 1] {
            assert!(git.contains(p), "git {p}");
            assert!(snapshot.contains(p), "snapshot {p}");
            assert!(version.contains(VersionPoint::release(p)), "version {p}");
            assert!(version.contains(VersionPoint::tail(p)), "version rank {p}");
        }
        assert!(snapshot.contains(0));
        assert!(git.is_open() && snapshot.is_open() && version.is_open());
    }

    #[test]
    fn no_git_and_no_version_are_reserved_for_the_none_pairs() {
        assert_eq!(
            GitPair::new(NO_GIT, 10),
            Err(AxisError::ReservedStart {
                axis: Axis::Git,
                start: 0
            })
        );
        assert_eq!(
            VersionPair::new(VersionPoint::NONE, VersionPoint::release(3)),
            Err(AxisError::ReservedStart {
                axis: Axis::Version,
                start: -1
            })
        );
        assert_eq!(
            SnapshotPair::new(-1, 3),
            Err(AxisError::ReservedStart {
                axis: Axis::Snapshot,
                start: -1
            })
        );
        assert!(GitPair::NONE.is_none());
        assert!(VersionPair::NONE.is_none());
    }

    #[test]
    fn pairs_must_close_forward() {
        assert_eq!(
            GitPair::new(5, 5),
            Err(AxisError::NotForward {
                axis: Axis::Git,
                start: 5,
                end: 5
            })
        );
        assert!(SnapshotPair::new(5, 4).is_err());
        assert!(VersionPair::new(VersionPoint::release(3), VersionPoint::tail(3)).is_err());
        assert!(VersionPair::new(VersionPoint::tail(3), VersionPoint::release(3)).is_ok());
    }

    #[test]
    fn version_points_order_by_number_then_rank() {
        assert!(VersionPoint::release(1) < VersionPoint::tail(2));
        assert!(VersionPoint::tail(2) < VersionPoint::release(2));
        assert_eq!(
            VersionPoint::new(2, ReleaseRank::Tail),
            VersionPoint::tail(2)
        );
        assert!(VersionPoint::NONE < VersionPoint::release(0));
        assert!(VersionPoint::release(i64::MAX - 1) < VersionPoint::OPEN);
    }

    #[test]
    fn predicates_round_trip_through_serde_and_default_the_none_flags() {
        for pred in [
            GitPredicate::at(5),
            GitPredicate::range(1, OPEN).including_no_git(),
        ] {
            let json = serde_json::to_string(&pred).unwrap();
            assert_eq!(serde_json::from_str::<GitPredicate>(&json).unwrap(), pred);
        }
        let v = VersionPredicate::range(VersionPoint::release(1), VersionPoint::OPEN);
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(serde_json::from_str::<VersionPredicate>(&json).unwrap(), v);
        let bare: GitPredicate = serde_json::from_str(r#"{"select":{"at":5}}"#).unwrap();
        assert!(!bare.include_no_git);
        let bare: VersionPredicate =
            serde_json::from_str(r#"{"select":{"at":{"number":1,"rank":1}}}"#).unwrap();
        assert!(!bare.include_no_version);
        assert_eq!(bare.tails, TailRule::Exclude);
        assert_eq!(bare.select, AxisSelect::At(VersionPoint::release(1)));
        let bad =
            serde_json::from_str::<VersionPredicate>(r#"{"select":{"at":{"number":1,"rank":2}}}"#);
        assert!(bad.is_err(), "a rank outside 0 and 1 is refused");
    }

    #[test]
    fn version_predicate_tail_rule_round_trips_and_the_default_is_omitted() {
        let plain = VersionPredicate::at(VersionPoint::release(1));
        let json = serde_json::to_string(&plain).unwrap();
        assert_eq!(
            json,
            r#"{"select":{"at":{"number":1,"rank":1}},"include_no_version":false}"#
        );
        for rule in [
            TailRule::Include,
            TailRule::Exact("rc.1".to_owned()),
            TailRule::StartsWith("rc".to_owned()),
        ] {
            let pred = VersionPredicate::range(VersionPoint::tail(1), VersionPoint::OPEN)
                .with_tails(rule.clone());
            let json = serde_json::to_string(&pred).unwrap();
            assert!(json.contains("\"tails\""), "{json}");
            assert_eq!(
                serde_json::from_str::<VersionPredicate>(&json).unwrap(),
                pred
            );
        }
        assert_eq!(
            serde_json::to_string(&TailRule::Exact("rc.1".to_owned())).unwrap(),
            r#"{"exact":"rc.1"}"#
        );
        assert_eq!(
            serde_json::to_string(&TailRule::Include).unwrap(),
            r#""include""#
        );
    }

    #[test]
    fn tail_rule_exclude_admits_only_the_release() {
        let rule = TailRule::default();
        assert_eq!(rule, TailRule::Exclude);
        assert!(rule.admits(""));
        assert!(!rule.admits("rc.1"));
        assert!(!rule.admits("SNAPSHOT"));
    }

    #[test]
    fn tail_rule_include_admits_every_tail_and_the_release() {
        for tail in ["", "rc.1", "SNAPSHOT", "foo"] {
            assert!(TailRule::Include.admits(tail), "{tail:?}");
        }
    }

    #[test]
    fn tail_rule_exact_admits_only_that_text_and_not_the_release() {
        let rule = TailRule::Exact("rc.1".to_owned());
        assert!(rule.admits("rc.1"));
        assert!(!rule.admits("rc.10"), "exact, not a prefix");
        assert!(!rule.admits("rc"));
        assert!(!rule.admits("RC.1"), "case counts");
        assert!(!rule.admits(""), "the release is not admitted");
        assert!(!TailRule::Exact(String::new()).admits(""));
    }

    #[test]
    fn tail_rule_starts_with_admits_by_prefix_and_not_the_release() {
        let rule = TailRule::StartsWith("rc".to_owned());
        assert!(rule.admits("rc"));
        assert!(rule.admits("rc.1"));
        assert!(rule.admits("rc.10"));
        assert!(!rule.admits("beta.1"));
        assert!(!rule.admits("xrc"));
        assert!(!rule.admits(""), "the release is not admitted");
        let empty = TailRule::StartsWith(String::new());
        assert!(empty.admits("anything"));
        assert!(!empty.admits(""), "the release is not admitted");
    }
}
