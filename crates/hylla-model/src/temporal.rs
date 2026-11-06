//! Independent release, git and full-ingest clocks.
//!
//! These types do not reinterpret the scaled GDD edit clock in [`crate::Snapshot`].
//! An ingest count advances only for a full ingest; working edits need their own
//! position until publication. Open ends reserve `i64::MAX` on every axis.

use serde::{Deserialize, Serialize};

use crate::{ArtifactRef, Version};

/// Infinity is not a usable position on any axis.
pub const OPEN_END: i64 = i64::MAX;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemporalError {
    #[error("{axis:?} position {value} is outside 0..i64::MAX")]
    InvalidPosition { axis: TemporalAxis, value: i64 },
    #[error("{axis:?} window is reversed: {start} > {end}")]
    ReversedWindow {
        axis: TemporalAxis,
        start: i64,
        end: i64,
    },
    #[error("{axis:?} axis moved backward: {prior} -> {next}")]
    Backward {
        axis: TemporalAxis,
        prior: i64,
        next: i64,
    },
    #[error("the full-ingest count must advance: {prior} -> {next}")]
    IngestNotForward { prior: i64, next: i64 },
    #[error("{axis:?} axis has no remaining position")]
    Exhausted { axis: TemporalAxis },
    #[error("release_draft requires release and draft < 2^21; release zero requires a draft")]
    InvalidReleaseDraft,
    #[error("scope {artifact:?} has no git axis")]
    NoGitAxis { artifact: ArtifactRef },
    #[error("the selected scopes use different version schemes")]
    MixedVersionSchemes,
    #[error("the requested version scheme does not match the selected scopes")]
    VersionSchemeMismatch,
    #[error("a temporal query requires a nonempty resolved scope set")]
    EmptyScopeSet,
    #[error("row start positions disagree with the batch position")]
    BatchPositionMismatch,
    #[error("a row window is already closed")]
    AlreadyClosed,
    #[error("git availability changed within a row window")]
    GitAvailabilityChanged,
    #[error("a closed snapshot requires finite version and git ends")]
    UnclosedAxisEnds,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemporalAxis {
    Version,
    Git,
    Snapshot,
}

fn position(axis: TemporalAxis, value: i64) -> Result<i64, TemporalError> {
    if !(0..OPEN_END).contains(&value) {
        return Err(TemporalError::InvalidPosition { axis, value });
    }
    Ok(value)
}

/// The number of full ingests, not a scaled GDD working-band value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "i64")]
pub struct IngestCount(i64);

impl TryFrom<i64> for IngestCount {
    type Error = TemporalError;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        position(TemporalAxis::Snapshot, value).map(Self)
    }
}

impl From<IngestCount> for i64 {
    fn from(value: IngestCount) -> Self {
        value.0
    }
}

impl IngestCount {
    pub fn value(self) -> i64 {
        self.0
    }

    pub fn next(self) -> Result<Self, TemporalError> {
        self.0
            .checked_add(1)
            .filter(|next| *next < OPEN_END)
            .map(Self)
            .ok_or(TemporalError::Exhausted {
                axis: TemporalAxis::Snapshot,
            })
    }
}

/// The git ordinal belongs to another axis, never to a version scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseAxisScheme {
    SemverBitpack,
    ReleaseDraft,
}

/// A packed release position and an explicit indication that it is a draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleasePosition {
    pub scheme: ReleaseAxisScheme,
    pub value: i64,
    pub draft: bool,
}

impl ReleasePosition {
    pub fn validate(self) -> Result<(), TemporalError> {
        position(TemporalAxis::Version, self.value)?;
        if self.scheme == ReleaseAxisScheme::ReleaseDraft {
            let (release, minor, draft) = Version::from_raw(self.value).components();
            if (release == 0 && draft == 0) || minor != 0 || self.draft != (draft != 0) {
                return Err(TemporalError::InvalidReleaseDraft);
            }
        }
        Ok(())
    }

    /// Equal release values still produce a draft when no new release is declared.
    pub fn code(
        last_release: Option<Version>,
        declared: Option<Version>,
    ) -> Result<Self, TemporalError> {
        let prior = last_release.map(Version::value);
        if let Some(prior) = prior {
            position(TemporalAxis::Version, prior)?;
        }
        let (value, draft) = match declared {
            Some(release) => {
                let next = position(TemporalAxis::Version, release.value())?;
                if let Some(prior) = prior
                    && next < prior
                {
                    return Err(TemporalError::Backward {
                        axis: TemporalAxis::Version,
                        prior,
                        next,
                    });
                }
                if prior == Some(next) {
                    let draft = next
                        .checked_add(1)
                        .filter(|value| *value < OPEN_END)
                        .ok_or(TemporalError::Exhausted {
                            axis: TemporalAxis::Version,
                        })?;
                    (draft, true)
                } else {
                    (next, false)
                }
            }
            None => {
                let value = match prior {
                    Some(prior) => prior.checked_add(1).filter(|next| *next < OPEN_END).ok_or(
                        TemporalError::Exhausted {
                            axis: TemporalAxis::Version,
                        },
                    )?,
                    None => 0,
                };
                (value, true)
            }
        };
        Ok(Self {
            scheme: ReleaseAxisScheme::SemverBitpack,
            value,
            draft,
        })
    }

    /// Advances the draft within its release without carrying into a new release.
    pub fn next_release_draft(self) -> Result<Self, TemporalError> {
        if self.scheme != ReleaseAxisScheme::ReleaseDraft {
            return Err(TemporalError::VersionSchemeMismatch);
        }
        self.validate()?;
        let version = Version::from_raw(self.value);
        let (release, minor, draft) = version.components();
        if minor != 0 {
            return Err(TemporalError::InvalidReleaseDraft);
        }
        let next = draft
            .checked_add(1)
            .filter(|draft| *draft < Version::MAX_COMPONENT)
            .ok_or(TemporalError::Exhausted {
                axis: TemporalAxis::Version,
            })?;
        Self::release_draft(release, next)
    }

    pub fn release_draft(release: u32, draft: u32) -> Result<Self, TemporalError> {
        if (release == 0 && draft == 0)
            || release >= Version::MAX_COMPONENT
            || draft >= Version::MAX_COMPONENT
        {
            return Err(TemporalError::InvalidReleaseDraft);
        }
        let value = (i64::from(release) << (2 * Version::COMPONENT_BITS)) | i64::from(draft);
        position(TemporalAxis::Version, value)?;
        Ok(Self {
            scheme: ReleaseAxisScheme::ReleaseDraft,
            value,
            draft: draft != 0,
        })
    }
}

/// The producer must resolve the ingested git tip to its first-parent ordinal.
/// `None` means gitless; a missing mapping in a git repository is not gitless.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestPosition {
    pub release: ReleasePosition,
    pub git: Option<i64>,
    pub snapshot: IngestCount,
}

impl IngestPosition {
    pub fn validate(self) -> Result<(), TemporalError> {
        self.release.validate()?;
        if let Some(git) = self.git {
            position(TemporalAxis::Git, git)?;
        }
        Ok(())
    }
}

/// A WORK mutation uses its existing edit clock, not corpus provenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkEditPosition {
    pub edit: crate::Snapshot,
}

/// The operation declares how the six physical endpoint columns are interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "domain", content = "position", rename_all = "snake_case")]
pub enum OperationPosition {
    Corpus(IngestPosition),
    WorkEdit(WorkEditPosition),
}

impl From<IngestPosition> for OperationPosition {
    fn from(value: IngestPosition) -> Self {
        Self::Corpus(value)
    }
}

impl From<WorkEditPosition> for OperationPosition {
    fn from(value: WorkEditPosition) -> Self {
        Self::WorkEdit(value)
    }
}

impl OperationPosition {
    pub fn validate(self) -> Result<(), TemporalError> {
        match self {
            Self::Corpus(at) => at.validate(),
            Self::WorkEdit(at) => position(TemporalAxis::Snapshot, at.edit.value()).map(|_| ()),
        }
    }

    /// WORK has one edit clock. Its unused version/git columns are explicitly zero.
    pub fn starts(self) -> Result<(i64, i64, i64), TemporalError> {
        self.validate()?;
        Ok(match self {
            Self::Corpus(at) => (at.release.value, at.git.unwrap_or(0), at.snapshot.value()),
            Self::WorkEdit(at) => (0, 0, at.edit.value()),
        })
    }
}

impl WorkEditPosition {
    pub fn windows(window: crate::SnapshotWindow) -> Result<AxisWindows, TemporalError> {
        let start = Self {
            edit: window.version_start,
        };
        OperationPosition::from(start).validate()?;
        if let Some(end) = window.version_end {
            OperationPosition::from(Self { edit: end }).validate()?;
        }
        WindowEndpoints {
            version_start: 0,
            version_end: if window.version_end.is_some() {
                0
            } else {
                OPEN_END
            },
            git_start: 0,
            git_end: if window.version_end.is_some() {
                0
            } else {
                OPEN_END
            },
            snapshot_start: start.edit.value(),
            snapshot_end: window.version_end.map_or(OPEN_END, |end| end.value()),
        }
        .try_into()
    }
}

/// Six corpus endpoints. Any axis may have an empty interval when an edit
/// retires content without a full ingest. The edit window preserves row history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "WindowEndpoints", into = "WindowEndpoints")]
pub struct AxisWindows {
    endpoints: WindowEndpoints,
}

/// SQL adapters can bind these fields directly without an optional-end encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowEndpoints {
    pub version_start: i64,
    pub version_end: i64,
    pub git_start: i64,
    pub git_end: i64,
    pub snapshot_start: i64,
    pub snapshot_end: i64,
}

impl TryFrom<WindowEndpoints> for AxisWindows {
    type Error = TemporalError;

    fn try_from(endpoints: WindowEndpoints) -> Result<Self, Self::Error> {
        for (axis, start, end) in [
            (
                TemporalAxis::Version,
                endpoints.version_start,
                endpoints.version_end,
            ),
            (TemporalAxis::Git, endpoints.git_start, endpoints.git_end),
            (
                TemporalAxis::Snapshot,
                endpoints.snapshot_start,
                endpoints.snapshot_end,
            ),
        ] {
            position(axis, start)?;
            if end < 0 {
                return Err(TemporalError::InvalidPosition { axis, value: end });
            }
            if start > end {
                return Err(TemporalError::ReversedWindow { axis, start, end });
            }
        }
        if endpoints.snapshot_end != OPEN_END
            && (endpoints.version_end == OPEN_END || endpoints.git_end == OPEN_END)
        {
            return Err(TemporalError::UnclosedAxisEnds);
        }
        Ok(Self { endpoints })
    }
}

impl From<AxisWindows> for WindowEndpoints {
    fn from(value: AxisWindows) -> Self {
        value.endpoints
    }
}

impl AxisWindows {
    pub fn open(at: IngestPosition) -> Result<Self, TemporalError> {
        at.validate()?;
        WindowEndpoints {
            version_start: at.release.value,
            version_end: OPEN_END,
            git_start: at.git.unwrap_or(0),
            git_end: OPEN_END,
            snapshot_start: at.snapshot.value(),
            snapshot_end: OPEN_END,
        }
        .try_into()
    }

    pub fn endpoints(self) -> WindowEndpoints {
        self.endpoints
    }

    pub fn is_open(self) -> bool {
        self.endpoints.snapshot_end == OPEN_END
    }

    /// Closure is pure so an adapter can validate the whole batch before SQL.
    /// Git availability comes from the scope, since ordinal zero is valid too.
    pub fn close(self, at: IngestPosition, has_git: bool) -> Result<Self, TemporalError> {
        at.validate()?;
        if !self.is_open() {
            return Err(TemporalError::AlreadyClosed);
        }
        if has_git != at.git.is_some() {
            return Err(TemporalError::GitAvailabilityChanged);
        }
        let prior = self.endpoints;
        if at.snapshot.value() < prior.snapshot_start {
            return Err(TemporalError::Backward {
                axis: TemporalAxis::Snapshot,
                prior: prior.snapshot_start,
                next: at.snapshot.value(),
            });
        }
        for (axis, prior, next) in [
            (TemporalAxis::Version, prior.version_start, at.release.value),
            (TemporalAxis::Git, prior.git_start, at.git.unwrap_or(0)),
        ] {
            if next < prior {
                return Err(TemporalError::Backward { axis, prior, next });
            }
        }
        WindowEndpoints {
            version_end: at.release.value,
            git_end: at.git.unwrap_or(0),
            snapshot_end: at.snapshot.value(),
            ..prior
        }
        .try_into()
    }
}

/// A node payload and its independent persisted endpoints. The payload's
/// `version` remains the explicit GDD edit clock, not an ingest count.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemporalNode {
    pub node: crate::Node,
    #[serde(flatten)]
    pub axes: AxisWindows,
}

/// An edge payload and its independent persisted endpoints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemporalEdge {
    pub edge: crate::Edge,
    #[serde(flatten)]
    pub axes: AxisWindows,
}

/// Comparisons apply directly to the named endpoint, not to a mapped snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisComparison {
    Before(i64),
    AtOrBefore(i64),
    Equal(i64),
    AtOrAfter(i64),
    After(i64),
}

impl AxisComparison {
    fn value(self) -> i64 {
        match self {
            Self::Before(value)
            | Self::AtOrBefore(value)
            | Self::Equal(value)
            | Self::AtOrAfter(value)
            | Self::After(value) => value,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisEndpoint {
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxisFilter {
    pub axis: TemporalAxis,
    pub endpoint: AxisEndpoint,
    pub comparison: AxisComparison,
}

/// Resolved metadata for every scope selected by a query, not only its first row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeAxes {
    pub artifact: ArtifactRef,
    pub scheme: ReleaseAxisScheme,
    pub has_git: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseQueryWarning {
    /// The mandatory reconciler must establish earliest-tag windows before a
    /// recorded-tip answer can claim to describe a release's first commit.
    RecordedIngestedTipsOnly,
}

/// A storage read plan cannot be constructed until every selected scope agrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedAxisQuery {
    filters: Vec<AxisFilter>,
    warning: Option<ReleaseQueryWarning>,
}

impl ValidatedAxisQuery {
    pub fn new(
        filters: Vec<AxisFilter>,
        version_scheme: Option<ReleaseAxisScheme>,
        scopes: &[ScopeAxes],
    ) -> Result<Self, TemporalError> {
        if scopes.is_empty() {
            return Err(TemporalError::EmptyScopeSet);
        }
        let version_query = filters
            .iter()
            .any(|filter| filter.axis == TemporalAxis::Version);
        if version_query {
            let scheme = scopes[0].scheme;
            if scopes.iter().any(|scope| scope.scheme != scheme) {
                return Err(TemporalError::MixedVersionSchemes);
            }
            if version_scheme != Some(scheme) {
                return Err(TemporalError::VersionSchemeMismatch);
            }
        }
        for filter in &filters {
            let value = filter.comparison.value();
            // End comparisons may name infinity explicitly; starts never can.
            if !(filter.endpoint == AxisEndpoint::End && value == OPEN_END) {
                position(filter.axis, value)?;
            }
            if filter.axis == TemporalAxis::Git
                && let Some(scope) = scopes.iter().find(|scope| !scope.has_git)
            {
                return Err(TemporalError::NoGitAxis {
                    artifact: scope.artifact.clone(),
                });
            }
        }
        Ok(Self {
            filters,
            warning: version_query.then_some(ReleaseQueryWarning::RecordedIngestedTipsOnly),
        })
    }

    pub fn filters(&self) -> &[AxisFilter] {
        &self.filters
    }

    /// An unpinned read selects only rows with `snapshot_end = OPEN_END`.
    pub fn open_only(&self) -> bool {
        self.filters.is_empty()
    }

    pub fn warning(&self) -> Option<ReleaseQueryWarning> {
        self.warning
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(version: i64, git: Option<i64>, snapshot: i64) -> IngestPosition {
        IngestPosition {
            release: ReleasePosition {
                scheme: ReleaseAxisScheme::SemverBitpack,
                value: version,
                draft: false,
            },
            git,
            snapshot: IngestCount::try_from(snapshot).unwrap(),
        }
    }

    fn scope(name: &str, scheme: ReleaseAxisScheme, has_git: bool) -> ScopeAxes {
        ScopeAxes {
            artifact: ArtifactRef::new(name, "main").unwrap(),
            scheme,
            has_git,
        }
    }

    fn filter(axis: TemporalAxis) -> AxisFilter {
        AxisFilter {
            axis,
            endpoint: AxisEndpoint::Start,
            comparison: AxisComparison::Equal(1),
        }
    }

    #[test]
    fn work_windows_preserve_the_edit_clock_without_corpus_coordinates() {
        let start = crate::Snapshot::committed(2).unwrap();
        let end = crate::Snapshot::committed(3).unwrap();
        let edit = crate::SnapshotWindow::open(start);
        let open = WorkEditPosition::windows(edit).unwrap();
        assert_eq!(open.endpoints().snapshot_start, start.value());
        assert_eq!(open.endpoints().version_start, 0);
        assert_eq!(open.endpoints().git_start, 0);
        let closed = WorkEditPosition::windows(edit.close(end).unwrap()).unwrap();
        assert_eq!(closed.endpoints().snapshot_end, end.value());
        assert_eq!(closed.endpoints().version_end, 0);
        assert_eq!(closed.endpoints().git_end, 0);
        let at = OperationPosition::WorkEdit(WorkEditPosition { edit: end });
        let wire = serde_json::to_value(at).unwrap();
        assert_eq!(wire["domain"], "work_edit");
        assert_eq!(
            serde_json::from_value::<OperationPosition>(wire).unwrap(),
            at
        );
    }

    #[test]
    fn independent_axes_close_without_turning_release_into_an_ingest_count() {
        let open = AxisWindows::open(at(1 << 42, Some(45), 2)).unwrap();
        assert_eq!(open.endpoints().version_end, OPEN_END);
        assert_eq!(open.endpoints().git_end, OPEN_END);
        assert_eq!(open.endpoints().snapshot_end, OPEN_END);
        let closed = open.close(at(1 << 42, Some(47), 3), true).unwrap();
        assert_eq!(closed.endpoints().version_end, 1 << 42);
        assert_eq!(closed.endpoints().git_end, 47);
        assert_eq!(closed.endpoints().snapshot_end, 3);
        assert!(!closed.is_open());
    }

    #[test]
    fn code_release_and_draft_positions_preserve_the_equal_flag() {
        let release = Version::from_semver(1, 2, 3).unwrap();
        assert!(!ReleasePosition::code(None, Some(release)).unwrap().draft);
        let draft = ReleasePosition::code(Some(release), None).unwrap();
        assert_eq!(draft.value, release.value() + 1);
        assert!(draft.draft);
        let equal_release = ReleasePosition::code(Some(release), Some(release)).unwrap();
        assert!(equal_release.draft);
        assert_eq!(equal_release.value, release.value() + 1);
        assert_eq!(ReleasePosition::code(None, None).unwrap().value, 0);
    }

    #[test]
    fn code_backward_and_reserved_infinity_are_typed_refusals() {
        assert!(matches!(
            ReleasePosition::code(Some(Version::from_raw(10)), Some(Version::from_raw(9))),
            Err(TemporalError::Backward {
                axis: TemporalAxis::Version,
                ..
            })
        ));
        assert!(matches!(
            ReleasePosition::code(None, Some(Version::from_raw(OPEN_END))),
            Err(TemporalError::InvalidPosition {
                axis: TemporalAxis::Version,
                ..
            })
        ));
        assert!(matches!(
            ReleasePosition::code(Some(Version::from_raw(OPEN_END - 1)), None),
            Err(TemporalError::Exhausted {
                axis: TemporalAxis::Version
            })
        ));
    }

    #[test]
    fn noncode_release_draft_packs_release_and_draft_separately() {
        let release = ReleasePosition::release_draft(3, 0).unwrap();
        let draft = ReleasePosition::release_draft(3, 7).unwrap();
        assert_eq!(release.value, 3 << 42);
        assert!(!release.draft);
        assert_eq!(draft.value, (3 << 42) | 7);
        assert!(draft.draft);
        assert_eq!(release.next_release_draft().unwrap().value, (3 << 42) | 1);
        let unreleased = ReleasePosition::release_draft(0, 1).unwrap();
        assert!(unreleased.draft);
        assert_eq!(unreleased.value, 1);
        assert_eq!(unreleased.next_release_draft().unwrap().value, 2);
        assert!(matches!(
            ReleasePosition::release_draft(0, Version::MAX_COMPONENT - 1)
                .unwrap()
                .next_release_draft(),
            Err(TemporalError::Exhausted {
                axis: TemporalAxis::Version
            })
        ));
        assert_eq!(draft.next_release_draft().unwrap().value, (3 << 42) | 8);
        assert!(matches!(
            ReleasePosition::release_draft(3, Version::MAX_COMPONENT - 1)
                .unwrap()
                .next_release_draft(),
            Err(TemporalError::Exhausted {
                axis: TemporalAxis::Version
            })
        ));
        for (release, draft) in [
            (0, 0),
            (Version::MAX_COMPONENT, 0),
            (1, Version::MAX_COMPONENT),
        ] {
            assert_eq!(
                ReleasePosition::release_draft(release, draft),
                Err(TemporalError::InvalidReleaseDraft)
            );
        }
    }

    #[test]
    fn gitless_windows_close_to_zero_and_git_queries_refuse_the_whole_scope() {
        let open = AxisWindows::open(at(0, None, 0)).unwrap();
        assert_eq!(open.endpoints().git_start, 0);
        assert_eq!(open.endpoints().git_end, OPEN_END);
        assert_eq!(
            open.close(at(0, None, 1), false)
                .unwrap()
                .endpoints()
                .git_end,
            0
        );
        let scopes = [
            scope("code", ReleaseAxisScheme::SemverBitpack, true),
            scope("paper", ReleaseAxisScheme::SemverBitpack, false),
        ];
        assert!(
            matches!(ValidatedAxisQuery::new(vec![filter(TemporalAxis::Git)], None, &scopes), Err(TemporalError::NoGitAxis { artifact }) if artifact == scopes[1].artifact)
        );
    }

    #[test]
    fn full_ingest_count_is_not_a_scaled_working_band() {
        let count = IngestCount::try_from(1).unwrap().next().unwrap();
        assert_eq!(count.value(), 2);
        assert_ne!(
            count.value(),
            crate::Snapshot::committed(2).unwrap().value()
        );
        assert!(IngestCount::try_from(-1).is_err());
        assert!(IngestCount::try_from(OPEN_END).is_err());
        assert!(matches!(
            IngestCount::try_from(OPEN_END - 1).unwrap().next(),
            Err(TemporalError::Exhausted {
                axis: TemporalAxis::Snapshot
            })
        ));
        let open = AxisWindows::open(at(0, Some(2), 2)).unwrap();
        let retired = open.close(at(0, Some(2), 2), true).unwrap();
        assert_eq!(retired.endpoints().snapshot_start, 2);
        assert_eq!(retired.endpoints().snapshot_end, 2);
        assert!(!retired.is_open());
        assert!(matches!(
            open.close(at(0, Some(2), 1), true),
            Err(TemporalError::Backward {
                axis: TemporalAxis::Snapshot,
                ..
            })
        ));
        assert!(matches!(
            open.close(at(0, Some(1), 3), true),
            Err(TemporalError::Backward {
                axis: TemporalAxis::Git,
                ..
            })
        ));
    }

    #[test]
    fn all_selected_schemes_are_validated_and_release_queries_carry_a_warning() {
        let code = scope("code", ReleaseAxisScheme::SemverBitpack, true);
        let paper = scope("paper", ReleaseAxisScheme::ReleaseDraft, false);
        assert_eq!(
            ValidatedAxisQuery::new(
                vec![filter(TemporalAxis::Version)],
                Some(code.scheme),
                &[code.clone(), paper]
            ),
            Err(TemporalError::MixedVersionSchemes)
        );
        assert_eq!(
            ValidatedAxisQuery::new(vec![filter(TemporalAxis::Version)], None, &[code.clone()]),
            Err(TemporalError::VersionSchemeMismatch)
        );
        let query = ValidatedAxisQuery::new(
            vec![filter(TemporalAxis::Version)],
            Some(code.scheme),
            &[code.clone()],
        )
        .unwrap();
        assert_eq!(
            query.warning(),
            Some(ReleaseQueryWarning::RecordedIngestedTipsOnly)
        );
        assert!(!query.open_only());
        let current = ValidatedAxisQuery::new(vec![], None, &[code]).unwrap();
        assert!(current.open_only());
        assert_eq!(current.warning(), None);
        assert_eq!(
            ValidatedAxisQuery::new(vec![], None, &[]),
            Err(TemporalError::EmptyScopeSet)
        );
    }

    #[test]
    fn serde_closed_snapshot_cannot_leave_other_axis_ends_open() {
        let open = AxisWindows::open(at(10, Some(7), 2)).unwrap();
        let closed = open.close(at(12, Some(9), 3), true).unwrap();
        let gitless_open = AxisWindows::open(at(0, None, 0)).unwrap();
        let gitless_closed = gitless_open.close(at(0, None, 1), false).unwrap();
        for valid in [open, closed, gitless_open, gitless_closed] {
            let wire = serde_json::to_value(valid).unwrap();
            assert_eq!(serde_json::from_value::<AxisWindows>(wire).unwrap(), valid);
        }

        // Snapshot liveness must not conflate the independent axis bounds.
        for (version_end, git_end) in [(12, OPEN_END), (OPEN_END, 9), (12, 9)] {
            let mut wire = serde_json::to_value(open).unwrap();
            wire["version_end"] = version_end.into();
            wire["git_end"] = git_end.into();
            let decoded = serde_json::from_value::<AxisWindows>(wire).unwrap();
            assert!(decoded.is_open());
            assert_eq!(decoded.endpoints().version_end, version_end);
            assert_eq!(decoded.endpoints().git_end, git_end);
        }

        let mut accepted = Vec::new();
        for (label, valid, axis) in [
            ("git-backed version", closed, "version_end"),
            ("git-backed git", closed, "git_end"),
            ("gitless version", gitless_closed, "version_end"),
            ("gitless git", gitless_closed, "git_end"),
        ] {
            let mut wire = serde_json::to_value(valid).unwrap();
            wire[axis] = OPEN_END.into();
            if serde_json::from_value::<AxisWindows>(wire).is_ok() {
                accepted.push(label);
            }
        }
        assert!(
            accepted.is_empty(),
            "closed snapshot accepted unclosed axis endpoints: {accepted:?}"
        );
    }

    #[test]
    fn serde_cannot_admit_reversed_or_negative_endpoints() {
        let open = AxisWindows::open(at(0, Some(0), 0)).unwrap();
        let wire = serde_json::to_value(open).unwrap();
        assert_eq!(wire["snapshot_end"], OPEN_END);
        assert_eq!(
            serde_json::from_value::<AxisWindows>(wire.clone()).unwrap(),
            open
        );
        for axis in ["version", "git", "snapshot"] {
            let mut reversed = wire.clone();
            reversed[format!("{axis}_start")] = 2.into();
            reversed[format!("{axis}_end")] = 1.into();
            assert!(serde_json::from_value::<AxisWindows>(reversed).is_err());
            let mut negative = wire.clone();
            negative[format!("{axis}_end")] = (-1).into();
            assert!(serde_json::from_value::<AxisWindows>(negative).is_err());
        }
    }
}
