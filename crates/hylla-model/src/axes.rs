//! The three time axes every node and edge row carries: the release version,
//! git commit time and the ingest snapshot. Each axis is a half-open pair
//! `[start, end)`; an end of [`OPEN`] means the row is still current.
//!
//! - **Version**: the project's declared release. Each end is a
//!   [`VersionPoint`]: the release number and the [`ReleaseRank`] beside it.
//!   [`NO_VERSION`] marks a row ingested without a release. A pre-release
//!   tail is text kept beside the row; a read chooses tails by [`TailRule`].
//!   Tails have no order, so a window between two tails of one number
//!   ([`VersionPair::between_tails`]) is built from their texts, and an exact
//!   "as of this pre-release" read goes through the tag's commit on the git
//!   axis.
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
    /// A predicate bound reached the value reserved for rows with no value
    /// on that axis. Those rows are asked for by name, never by a bound.
    #[error("{axis} predicate bound {bound} reaches the value reserved for rows with no {axis}")]
    ReservedBound {
        /// Which axis.
        axis: Axis,
        /// The offending bound (the number, for the version axis).
        bound: i64,
    },
    /// An exact tail rule named the empty tail. The plain release is asked
    /// for by [`TailRule::Exclude`].
    #[error("an exact tail rule needs a non-empty tail")]
    EmptyExactTail,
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
    /// A window between two tails of one number is built by
    /// [`VersionPair::between_tails`]: points alone cannot tell those tails apart.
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

    /// A window between two pre-release tails of one release number, such as
    /// `1.2.0-rc.1` to `1.2.0-rc.2`. Both ends are [`VersionPoint::tail`] of
    /// `number`.
    ///
    /// Tails have no order, so the window closes forward only because the two
    /// texts differ; which text came first is never judged. The pair keeps no
    /// text: each row keeps its tail text beside it. On the version axis the
    /// window holds the one point its tails share, `tail(number)`.
    ///
    /// # Errors
    /// [`AxisError::ReservedStart`] when `number` is below zero or is the
    /// open end; [`AxisError::NotForward`] when the two texts are equal.
    pub fn between_tails(
        number: i64,
        start_tail: &ExactTail,
        end_tail: &ExactTail,
    ) -> Result<Self, AxisError> {
        if number < 0 || number == OPEN {
            return Err(AxisError::ReservedStart {
                axis: Axis::Version,
                start: number,
            });
        }
        if start_tail == end_tail {
            return Err(AxisError::NotForward {
                axis: Axis::Version,
                start: number,
                end: number,
            });
        }
        let point = VersionPoint::tail(number);
        Ok(Self {
            start: point,
            end: point,
        })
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

    /// The half-open end a read compares against. A window between two tails
    /// of one number has equal ends; it holds their shared point, which ends
    /// just below the plain release of that number.
    fn read_end(&self) -> VersionPoint {
        if self.start == self.end {
            VersionPoint::release(self.end.number)
        } else {
            self.end
        }
    }

    /// True when `point` lies in `[start, end)`. A none pair contains no point.
    #[must_use]
    pub fn contains(&self, point: VersionPoint) -> bool {
        !self.is_none() && window_contains(&self.start, &self.read_end(), &point)
    }

    /// True when the window shares a point with `[from, to)`. A none pair
    /// overlaps nothing.
    #[must_use]
    pub fn overlaps(&self, from: VersionPoint, to: VersionPoint) -> bool {
        !self.is_none() && window_overlaps(&self.start, &self.read_end(), &from, &to)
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
///
/// Every bound is a real commit time, above [`NO_GIT`]: a bound at or below
/// it would make a window overlap read return the rows with no git. Those
/// rows are asked for only by [`Self::include_no_git`]. The constructors and
/// the JSON reader refuse such a bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "GitPredicateWire")]
pub struct GitPredicate {
    /// The point or range of commit times.
    select: AxisSelect<i64>,
    /// Also return rows with no git. Off unless asked for by name.
    pub include_no_git: bool,
}

/// The JSON form of [`GitPredicate`], checked before it becomes one.
#[derive(Deserialize)]
struct GitPredicateWire {
    select: AxisSelect<i64>,
    #[serde(default)]
    include_no_git: bool,
}

impl TryFrom<GitPredicateWire> for GitPredicate {
    type Error = AxisError;

    fn try_from(wire: GitPredicateWire) -> Result<Self, AxisError> {
        let mut pred = match wire.select {
            AxisSelect::At(time) => Self::at(time)?,
            AxisSelect::Range { start, end } => Self::range(start, end)?,
        };
        pred.include_no_git = wire.include_no_git;
        Ok(pred)
    }
}

/// Refuses a git bound at or below [`NO_GIT`].
const fn git_bound(bound: i64) -> Result<i64, AxisError> {
    if bound <= NO_GIT {
        Err(AxisError::ReservedBound {
            axis: Axis::Git,
            bound,
        })
    } else {
        Ok(bound)
    }
}

impl GitPredicate {
    /// Rows current at commit time `time`.
    ///
    /// # Errors
    /// [`AxisError::ReservedBound`] when `time <= NO_GIT`.
    pub const fn at(time: i64) -> Result<Self, AxisError> {
        match git_bound(time) {
            Ok(time) => Ok(Self {
                select: AxisSelect::At(time),
                include_no_git: false,
            }),
            Err(err) => Err(err),
        }
    }

    /// Rows current at some time in `[start, end)`.
    ///
    /// # Errors
    /// [`AxisError::ReservedBound`] when `start <= NO_GIT`.
    pub const fn range(start: i64, end: i64) -> Result<Self, AxisError> {
        match git_bound(start) {
            Ok(start) => Ok(Self {
                select: AxisSelect::Range { start, end },
                include_no_git: false,
            }),
            Err(err) => Err(err),
        }
    }

    /// The same predicate, also returning rows with no git.
    #[must_use]
    pub const fn including_no_git(mut self) -> Self {
        self.include_no_git = true;
        self
    }

    /// The point or range of commit times.
    #[must_use]
    pub const fn select(&self) -> AxisSelect<i64> {
        self.select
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

/// A pre-release tail named whole by [`TailRule::Exact`]. Never empty: the
/// plain release has the empty tail and is asked for by [`TailRule::Exclude`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ExactTail(String);

impl ExactTail {
    /// The tail `text`, without a leading `-` (`rc.1`).
    ///
    /// # Errors
    /// [`AxisError::EmptyExactTail`] when `text` is empty.
    pub fn new(text: impl Into<String>) -> Result<Self, AxisError> {
        let text = text.into();
        if text.is_empty() {
            return Err(AxisError::EmptyExactTail);
        }
        Ok(Self(text))
    }

    /// The tail text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ExactTail {
    type Error = AxisError;

    fn try_from(text: String) -> Result<Self, AxisError> {
        Self::new(text)
    }
}

impl From<ExactTail> for String {
    fn from(tail: ExactTail) -> Self {
        tail.0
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
    Exact(ExactTail),
    /// Only rows whose tail starts with this text and is not empty. The empty
    /// prefix admits every tail. A plain release is not returned, even for the
    /// empty prefix; a caller that wants both asks twice or uses
    /// [`Self::Include`].
    StartsWith(String),
}

impl TailRule {
    /// The rule that admits only the tail `text`.
    ///
    /// # Errors
    /// [`AxisError::EmptyExactTail`] when `text` is empty.
    pub fn exact(text: impl Into<String>) -> Result<Self, AxisError> {
        ExactTail::new(text).map(Self::Exact)
    }

    /// True when a row with this tail passes the rule. `tail` is the row's
    /// tail text, empty for a plain release.
    #[must_use]
    pub fn admits(&self, tail: &str) -> bool {
        match self {
            Self::Exclude => tail.is_empty(),
            Self::Include => true,
            Self::Exact(text) => tail == text.as_str(),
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
/// [`Self::matches_window`] judges a row's window alone; [`Self::matches_row`]
/// judges a row by its window and its tail text, by [`Self::tails`]. A row
/// with no version is judged by [`Self::include_no_version`] alone.
///
/// Every bound is a real release number, zero or more: a bound below that
/// would make a window overlap read return the rows with no version. Those
/// rows are asked for only by [`Self::include_no_version`]. The constructors
/// and the JSON reader refuse such a bound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "VersionPredicateWire")]
pub struct VersionPredicate {
    /// The point or range of versions.
    select: AxisSelect<VersionPoint>,
    /// Also return rows with no version. Off unless asked for by name.
    pub include_no_version: bool,
    /// Which tails pass. Left out of the wire form when it is the default.
    #[serde(skip_serializing_if = "TailRule::is_exclude")]
    pub tails: TailRule,
}

/// The JSON form of [`VersionPredicate`], checked before it becomes one.
#[derive(Deserialize)]
struct VersionPredicateWire {
    select: AxisSelect<VersionPoint>,
    #[serde(default)]
    include_no_version: bool,
    #[serde(default)]
    tails: TailRule,
}

impl TryFrom<VersionPredicateWire> for VersionPredicate {
    type Error = AxisError;

    fn try_from(wire: VersionPredicateWire) -> Result<Self, AxisError> {
        let mut pred = match wire.select {
            AxisSelect::At(point) => Self::at(point)?,
            AxisSelect::Range { start, end } => Self::range(start, end)?,
        };
        pred.include_no_version = wire.include_no_version;
        Ok(pred.with_tails(wire.tails))
    }
}

/// Refuses a version bound whose number is below zero.
const fn version_bound(bound: VersionPoint) -> Result<VersionPoint, AxisError> {
    if bound.number < 0 {
        Err(AxisError::ReservedBound {
            axis: Axis::Version,
            bound: bound.number,
        })
    } else {
        Ok(bound)
    }
}

impl VersionPredicate {
    /// Rows current at version `point`.
    ///
    /// # Errors
    /// [`AxisError::ReservedBound`] when the point's number is below zero.
    pub const fn at(point: VersionPoint) -> Result<Self, AxisError> {
        match version_bound(point) {
            Ok(point) => Ok(Self {
                select: AxisSelect::At(point),
                include_no_version: false,
                tails: TailRule::Exclude,
            }),
            Err(err) => Err(err),
        }
    }

    /// Rows current at some version in `[start, end)`.
    ///
    /// # Errors
    /// [`AxisError::ReservedBound`] when the start number is below zero.
    pub const fn range(start: VersionPoint, end: VersionPoint) -> Result<Self, AxisError> {
        match version_bound(start) {
            Ok(start) => Ok(Self {
                select: AxisSelect::Range { start, end },
                include_no_version: false,
                tails: TailRule::Exclude,
            }),
            Err(err) => Err(err),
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

    /// The point or range of versions.
    #[must_use]
    pub const fn select(&self) -> AxisSelect<VersionPoint> {
        self.select
    }

    /// True when a row with this version window passes the filter, judged by
    /// the window alone and never by the tail rule.
    #[must_use]
    pub fn matches_window(&self, pair: &VersionPair) -> bool {
        if pair.is_none() {
            return self.include_no_version;
        }
        match self.select {
            AxisSelect::At(point) => pair.contains(point),
            AxisSelect::Range { start, end } => pair.overlaps(start, end),
        }
    }

    /// True when a row with this version window and this tail text passes
    /// the filter: the window and the tail rule both pass. `tail` is empty
    /// for a plain release. A row with no version passes by
    /// [`Self::include_no_version`] alone.
    #[must_use]
    pub fn matches_row(&self, pair: &VersionPair, tail: &str) -> bool {
        if pair.is_none() {
            return self.include_no_version;
        }
        self.matches_window(pair) && self.tails.admits(tail)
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
        assert!(GitPredicate::at(100).unwrap().matches(&pair));
        assert!(!GitPredicate::at(200).unwrap().matches(&pair));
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
        assert!(GitPredicate::range(150, 300).unwrap().matches(&pair));
        assert!(GitPredicate::range(199, 300).unwrap().matches(&pair));
        assert!(
            !GitPredicate::range(200, 300).unwrap().matches(&pair),
            "touching end"
        );
        assert!(
            !GitPredicate::range(50, 100).unwrap().matches(&pair),
            "touching start"
        );
        assert!(GitPredicate::range(50, 101).unwrap().matches(&pair));
        assert!(
            !GitPredicate::range(150, 150).unwrap().matches(&pair),
            "empty range"
        );
    }

    #[test]
    fn git_range_from_one_never_matches_no_git_unless_named() {
        let none = GitPair::NONE;
        assert_eq!((none.start(), none.end()), (NO_GIT, NO_GIT));
        assert!(!GitPredicate::range(1, OPEN).unwrap().matches(&none));
        assert!(
            GitPredicate::range(1, OPEN)
                .unwrap()
                .including_no_git()
                .matches(&none)
        );
        assert!(
            GitPredicate::at(5)
                .unwrap()
                .including_no_git()
                .matches(&none)
        );
        // Naming no-git rows still returns the rows the range selects.
        let real = GitPair::new(10, 20).unwrap();
        assert!(
            GitPredicate::range(1, OPEN)
                .unwrap()
                .including_no_git()
                .matches(&real)
        );
        assert!(
            !GitPredicate::range(30, OPEN)
                .unwrap()
                .including_no_git()
                .matches(&real)
        );
    }

    #[test]
    fn version_range_never_matches_no_version_unless_named() {
        let none = VersionPair::NONE;
        assert_eq!(none.start().number, NO_VERSION);
        assert_eq!(none.end().number, NO_VERSION);
        let all = VersionPredicate::range(VersionPoint::tail(0), VersionPoint::OPEN).unwrap();
        assert!(!all.matches_window(&none));
        assert!(!all.matches_row(&none, ""));
        assert!(
            !VersionPredicate::at(VersionPoint::release(0))
                .unwrap()
                .matches_window(&none)
        );
        let named = all.including_no_version();
        assert!(named.matches_window(&none));
        assert!(named.matches_row(&none, ""));
        assert!(
            named.matches_row(&none, "rc.1"),
            "no version: the tail rule is not asked"
        );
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
        let same = AxisError::NotForward {
            axis: Axis::Version,
            start: 3,
            end: 3,
        };
        assert_eq!(
            VersionPair::new(VersionPoint::release(3), VersionPoint::release(3)),
            Err(same)
        );
        assert_eq!(
            VersionPair::new(VersionPoint::tail(3), VersionPoint::tail(3)),
            Err(same),
            "points alone never tell two tails apart"
        );
        assert!(VersionPair::new(VersionPoint::release(3), VersionPoint::tail(4)).is_ok());
    }

    #[test]
    fn two_tails_of_one_number_close_forward_when_their_texts_differ() {
        let rc1 = ExactTail::new("rc.1").unwrap();
        let rc2 = ExactTail::new("rc.2").unwrap();
        let pair = VersionPair::between_tails(3, &rc1, &rc2).unwrap();
        assert_eq!(pair.start(), VersionPoint::tail(3));
        assert_eq!(pair.end(), VersionPoint::tail(3));
        assert!(!pair.is_open() && !pair.is_none());
        assert_eq!(
            VersionPair::between_tails(3, &rc2, &rc1),
            Ok(pair),
            "no order between tails: either text may come first"
        );
        assert_eq!(
            VersionPair::between_tails(3, &rc1, &rc1),
            Err(AxisError::NotForward {
                axis: Axis::Version,
                start: 3,
                end: 3
            })
        );
        assert_eq!(
            VersionPair::between_tails(-1, &rc1, &rc2),
            Err(AxisError::ReservedStart {
                axis: Axis::Version,
                start: -1
            })
        );
        assert_eq!(
            VersionPair::between_tails(OPEN, &rc1, &rc2),
            Err(AxisError::ReservedStart {
                axis: Axis::Version,
                start: OPEN
            })
        );
    }

    #[test]
    fn a_window_between_two_tails_holds_only_their_shared_point() {
        let pair = VersionPair::between_tails(
            3,
            &ExactTail::new("rc.1").unwrap(),
            &ExactTail::new("rc.2").unwrap(),
        )
        .unwrap();
        assert!(pair.contains(VersionPoint::tail(3)));
        assert!(!pair.contains(VersionPoint::release(3)));
        assert!(!pair.contains(VersionPoint::release(2)));
        assert!(!pair.contains(VersionPoint::tail(4)));
        assert!(pair.overlaps(VersionPoint::release(1), VersionPoint::OPEN));
        assert!(pair.overlaps(VersionPoint::tail(3), VersionPoint::release(3)));
        assert!(!pair.overlaps(VersionPoint::release(3), VersionPoint::OPEN));
        assert!(!pair.overlaps(VersionPoint::release(1), VersionPoint::tail(3)));
        let pred = VersionPredicate::at(VersionPoint::tail(3))
            .unwrap()
            .with_tails(TailRule::exact("rc.1").unwrap());
        assert!(pred.matches_row(&pair, "rc.1"));
        assert!(!pred.matches_row(&pair, "rc.2"));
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
            GitPredicate::at(5).unwrap(),
            GitPredicate::range(1, OPEN).unwrap().including_no_git(),
        ] {
            let json = serde_json::to_string(&pred).unwrap();
            assert_eq!(serde_json::from_str::<GitPredicate>(&json).unwrap(), pred);
        }
        let v = VersionPredicate::range(VersionPoint::release(1), VersionPoint::OPEN).unwrap();
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(serde_json::from_str::<VersionPredicate>(&json).unwrap(), v);
        let bare: GitPredicate = serde_json::from_str(r#"{"select":{"at":5}}"#).unwrap();
        assert!(!bare.include_no_git);
        let bare: VersionPredicate =
            serde_json::from_str(r#"{"select":{"at":{"number":1,"rank":1}}}"#).unwrap();
        assert!(!bare.include_no_version);
        assert_eq!(bare.tails, TailRule::Exclude);
        assert_eq!(bare.select(), AxisSelect::At(VersionPoint::release(1)));
        let bad =
            serde_json::from_str::<VersionPredicate>(r#"{"select":{"at":{"number":1,"rank":2}}}"#);
        assert!(bad.is_err(), "a rank outside 0 and 1 is refused");
    }

    #[test]
    fn version_predicate_tail_rule_round_trips_and_the_default_is_omitted() {
        let plain = VersionPredicate::at(VersionPoint::release(1)).unwrap();
        let json = serde_json::to_string(&plain).unwrap();
        assert_eq!(
            json,
            r#"{"select":{"at":{"number":1,"rank":1}},"include_no_version":false}"#
        );
        for rule in [
            TailRule::Include,
            TailRule::exact("rc.1").unwrap(),
            TailRule::StartsWith("rc".to_owned()),
        ] {
            let pred = VersionPredicate::range(VersionPoint::tail(1), VersionPoint::OPEN)
                .unwrap()
                .with_tails(rule.clone());
            let json = serde_json::to_string(&pred).unwrap();
            assert!(json.contains("\"tails\""), "{json}");
            assert_eq!(
                serde_json::from_str::<VersionPredicate>(&json).unwrap(),
                pred
            );
        }
        assert_eq!(
            serde_json::to_string(&TailRule::exact("rc.1").unwrap()).unwrap(),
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
        let rule = TailRule::exact("rc.1").unwrap();
        assert!(rule.admits("rc.1"));
        assert!(!rule.admits("rc.10"), "exact, not a prefix");
        assert!(!rule.admits("rc"));
        assert!(!rule.admits("RC.1"), "case counts");
        assert!(!rule.admits(""), "the release is not admitted");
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
        assert!(
            empty.admits("anything"),
            "the empty prefix admits every tail"
        );
        assert!(!empty.admits(""), "the release is not admitted");
    }

    #[test]
    fn predicates_read_from_json_refuse_bounds_that_reach_the_none_values() {
        for json in [
            r#"{"select":{"at":0}}"#,
            r#"{"select":{"at":-5}}"#,
            r#"{"select":{"range":{"start":0,"end":5}}}"#,
            r#"{"select":{"range":{"start":-1,"end":5}}}"#,
        ] {
            let read = serde_json::from_str::<GitPredicate>(json);
            assert!(read.is_err(), "{json}: {read:?}");
        }
        for json in [
            r#"{"select":{"at":{"number":-1,"rank":1}}}"#,
            r#"{"select":{"range":{"start":{"number":-1,"rank":1},"end":{"number":3,"rank":1}}}}"#,
        ] {
            let read = serde_json::from_str::<VersionPredicate>(json);
            assert!(read.is_err(), "{json}: {read:?}");
        }
    }

    #[test]
    fn an_empty_exact_tail_is_refused_when_read_from_json() {
        let read = serde_json::from_str::<TailRule>(r#"{"exact":""}"#);
        assert!(read.is_err(), "{read:?}");
        let read = serde_json::from_str::<VersionPredicate>(
            r#"{"select":{"at":{"number":1,"rank":1}},"tails":{"exact":""}}"#,
        );
        assert!(read.is_err(), "{read:?}");
    }

    #[test]
    fn an_empty_exact_tail_is_refused_at_construction() {
        assert_eq!(TailRule::exact(""), Err(AxisError::EmptyExactTail));
        assert_eq!(
            ExactTail::new(String::new()),
            Err(AxisError::EmptyExactTail)
        );
        assert_eq!(
            TailRule::exact("rc.1").unwrap(),
            TailRule::Exact(ExactTail::new("rc.1").unwrap())
        );
    }

    #[test]
    fn predicates_refuse_bounds_that_reach_the_none_values_at_construction() {
        let git = |bound| AxisError::ReservedBound {
            axis: Axis::Git,
            bound,
        };
        assert_eq!(GitPredicate::at(NO_GIT), Err(git(0)));
        assert_eq!(GitPredicate::at(-3), Err(git(-3)));
        assert_eq!(GitPredicate::range(NO_GIT, OPEN), Err(git(0)));
        assert_eq!(GitPredicate::range(-1, 5), Err(git(-1)));
        assert!(GitPredicate::at(1).is_ok());
        assert!(GitPredicate::range(1, OPEN).is_ok());
        let version = |bound| AxisError::ReservedBound {
            axis: Axis::Version,
            bound,
        };
        assert_eq!(VersionPredicate::at(VersionPoint::NONE), Err(version(-1)));
        assert_eq!(
            VersionPredicate::range(VersionPoint::NONE, VersionPoint::OPEN),
            Err(version(-1))
        );
        assert_eq!(
            VersionPredicate::range(VersionPoint::tail(-7), VersionPoint::release(3)),
            Err(version(-7))
        );
        assert!(VersionPredicate::at(VersionPoint::tail(0)).is_ok());
        assert!(VersionPredicate::range(VersionPoint::release(0), VersionPoint::OPEN).is_ok());
    }

    #[test]
    fn version_matches_row_judges_the_window_and_the_tail() {
        let pair = VersionPair::new(VersionPoint::tail(10), VersionPoint::release(20)).unwrap();
        let plain = VersionPredicate::at(VersionPoint::release(15)).unwrap();
        assert!(plain.matches_window(&pair));
        assert!(plain.matches_row(&pair, ""));
        assert!(
            !plain.matches_row(&pair, "rc.1"),
            "the default rule leaves tails out"
        );
        assert!(
            plain.matches_window(&pair),
            "the window alone ignores the tail rule"
        );
        let rc = plain.clone().with_tails(TailRule::exact("rc.1").unwrap());
        assert!(rc.matches_row(&pair, "rc.1"));
        assert!(!rc.matches_row(&pair, "rc.2"));
        assert!(!rc.matches_row(&pair, ""));
        let outside = VersionPredicate::at(VersionPoint::release(30))
            .unwrap()
            .with_tails(TailRule::Include);
        assert!(!outside.matches_row(&pair, ""), "the window must pass too");
        assert!(!outside.matches_row(&pair, "rc.1"));
    }
}
