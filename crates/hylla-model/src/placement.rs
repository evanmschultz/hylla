//! Placement is independent of node content and whole-file hashes.
//!
//! These in-memory types define no storage or wire encoding. Source UUIDs refer
//! to existing `file.Source` history, where source bytes and hashes remain.

use camino::Utf8PathBuf;
use thiserror::Error;

use crate::{ModelError, Node, Snapshot, SnapshotWindow};

/// Canonical UUID text preserves identity with existing history rows.
/// Private storage and no deserializer keep construction on the checked path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GenerationId(String);

impl GenerationId {
    /// Aliases must not create distinct spellings for the same history identity.
    pub fn parse(value: impl Into<String>) -> Result<Self, PlacementError> {
        let value = value.into();
        if value.len() != 36
            || !value.bytes().enumerate().all(|(index, byte)| {
                if matches!(index, 8 | 13 | 18 | 23) {
                    byte == b'-'
                } else {
                    matches!(byte, b'0'..=b'9' | b'a'..=b'f')
                }
            })
        {
            return Err(PlacementError::InvalidGenerationId);
        }
        Ok(Self(value))
    }

    /// History readers can use the exact stored identity without decoding it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Each additional axis needs its own typed bounds, not snapshot conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlacementAxis {
    /// The ingest/edit clock, not a version or git ordinal.
    Snapshot,
}

/// A validated effective point. The infinity sentinel is never a real point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacementPoint(Snapshot);

impl PlacementPoint {
    /// Raw snapshots need validation before they become placement points.
    pub fn snapshot(point: Snapshot) -> Result<Self, PlacementError> {
        if point.value() < 0 {
            return Err(PlacementError::NegativeSnapshot);
        }
        if point.value() == i64::MAX {
            return Err(PlacementError::InfinitySnapshot);
        }
        Ok(Self(point))
    }

    /// The axis is part of the effective pin.
    pub fn axis(self) -> PlacementAxis {
        PlacementAxis::Snapshot
    }

    /// This vocabulary currently supports only the snapshot clock.
    pub fn as_snapshot(self) -> Snapshot {
        self.0
    }
}

/// Validated half-open bounds. Only `None` denotes infinity.
/// Private bounds and no deserializer keep construction on the checked path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacementWindow(SnapshotWindow);

impl PlacementWindow {
    /// Rejects malformed bounds and finite uses of the infinity sentinel.
    pub fn snapshot(window: SnapshotWindow) -> Result<Self, PlacementError> {
        window.validate()?;
        PlacementPoint::snapshot(window.version_start)?;
        if let Some(end) = window.version_end {
            PlacementPoint::snapshot(end)?;
        }
        Ok(Self(window))
    }

    /// The axis belongs to the bounds, not to an inferred current-state pin.
    pub fn axis(self) -> PlacementAxis {
        PlacementAxis::Snapshot
    }

    /// A copy cannot mutate the validated bounds.
    pub fn as_snapshot(self) -> SnapshotWindow {
        self.0
    }

    /// Empty intersections need no predecessor arithmetic on packed snapshots.
    pub fn intersection(self, other: Self) -> Option<Self> {
        let start = self.0.version_start.max(other.0.version_start);
        let end = match (self.0.version_end, other.0.version_end) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if end.is_some_and(|end| start >= end) {
            return None;
        }
        Some(Self(SnapshotWindow {
            version_start: start,
            version_end: end,
        }))
    }
}

/// Original request bounds remain separate from the effective selection point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlacementSelector {
    /// Raw caller input is checked even for a non-addressable node.
    SnapshotAt(Snapshot),
    /// Select the last nonempty joint segment overlapping these bounds.
    SnapshotDuring(PlacementWindow),
}

/// Byte geometry belongs to content, not to a fixed whole-file revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementGeometry {
    /// UUID of the node content generation these coordinates describe.
    pub content_generation: GenerationId,
    /// Artifact-root-relative source path.
    pub file_path: Utf8PathBuf,
    /// Authoritative UTF-8 byte start.
    pub start_byte: u64,
    /// Exclusive byte end; an empty range is permitted.
    pub end_byte: u64,
    /// One-based line number.
    pub start_line: u32,
    /// Zero-based UTF-8 byte column.
    pub start_col: u32,
    /// One-based line number.
    pub end_line: u32,
    /// Zero-based UTF-8 byte column.
    pub end_col: u32,
}

fn validate_path(path: &camino::Utf8Path) -> Result<(), PlacementError> {
    if path.as_str().is_empty()
        || path.is_absolute()
        || path.components().any(|part| {
            matches!(
                part,
                camino::Utf8Component::ParentDir | camino::Utf8Component::CurDir
            )
        })
    {
        return Err(PlacementError::InvalidPath);
    }
    Ok(())
}

impl PlacementGeometry {
    /// Invalid coordinates must not masquerade as missing history.
    pub fn validate(&self) -> Result<(), PlacementError> {
        validate_path(&self.file_path)?;
        if self.end_byte < self.start_byte {
            return Err(PlacementError::InvertedBytes);
        }
        if self.start_line == 0 || self.end_line == 0 {
            return Err(PlacementError::ZeroLine);
        }
        if (self.end_line, self.end_col) < (self.start_line, self.start_col) {
            return Err(PlacementError::InvertedPosition);
        }
        Ok(())
    }
}

/// Placement history is separate from the unchanged content row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    /// Coordinates belong to the named content generation.
    pub geometry: PlacementGeometry,
    /// The interval in which these coordinates apply.
    pub valid_during: PlacementWindow,
}

/// A reference to an existing `file.Source` history row in the caller's scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRevision {
    /// UUID of the source row, where hashes remain authoritative.
    pub generation: GenerationId,
    /// Path association is required when a placement history changes files.
    pub file_path: Utf8PathBuf,
    /// Source history validity on the same axis.
    pub valid_during: PlacementWindow,
}

/// One exact historical join, with no current locator fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedPlacement {
    /// Geometry remains independent of the selected whole-file revision.
    pub geometry: PlacementGeometry,
    /// Actual point inside the selected joint segment, including its axis.
    pub selected_at: PlacementPoint,
    /// Original caller request, not an effective point.
    pub requested: PlacementSelector,
    /// Joint segment clipped by content and, for range requests, request bounds.
    pub valid_during: PlacementWindow,
    /// Existing source history UUID; resolve hashes there, never at HEAD.
    pub source_generation: GenerationId,
}

/// Missing addressability and missing overlap are distinct facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlacementSelection {
    /// A historical joint segment satisfies the request.
    Selected(SelectedPlacement),
    /// This node has no byte-addressable placement history.
    NonAddressable,
    /// No joint content, placement and source segment satisfies the request.
    EmptyOverlap,
}

/// A read projection does not change the stored node shape.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeProjection {
    /// The node read from content history.
    pub node: Node,
    /// Explicit historical result.
    pub placement: PlacementSelection,
}

/// Invalid history fails loud before any selection.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PlacementError {
    /// History identity uses one lowercase, hyphenated UUID spelling.
    #[error("generation id must be a canonical lowercase hyphenated UUID")]
    InvalidGenerationId,
    /// Malformed bounds are not empty history.
    #[error("invalid placement window: {0}")]
    InvalidWindow(#[from] ModelError),
    /// Paths must stay relative to the artifact root.
    #[error("placement path must be non-empty and artifact-root-relative")]
    InvalidPath,
    /// Bytes cannot run backwards.
    #[error("placement byte range is inverted")]
    InvertedBytes,
    /// Lines use the locator's one-based convention.
    #[error("placement line numbers must be non-zero")]
    ZeroLine,
    /// Derived positions cannot run backwards.
    #[error("placement line/column range is inverted")]
    InvertedPosition,
    /// Negative points precede the clock.
    #[error("placement snapshot must not be negative")]
    NegativeSnapshot,
    /// Open bounds must not alias real points or finite bounds.
    #[error("maximum i64 is reserved for infinity, not a placement snapshot")]
    InfinitySnapshot,
    /// One content generation must have one geometry at each point.
    #[error("placement geometry histories overlap")]
    AmbiguousGeometry,
    /// Caller identity must agree with every placement row.
    #[error("placement belongs to a different content generation")]
    ContentGenerationMismatch,
    /// A source path must have one revision at each point.
    #[error("source revisions overlap for the same path")]
    AmbiguousSource,
}

/// Selects across all geometry and source history for one content generation.
///
/// The caller supplies the correct content UUID/window and source rows from
/// the same artifact/branch and clock. Paths are joined here; UUID ownership,
/// history completeness and byte/line agreement require the history reader.
pub fn select_placement(
    content_generation: GenerationId,
    content_window: PlacementWindow,
    placements: &[Placement],
    source_revisions: &[SourceRevision],
    selector: PlacementSelector,
) -> Result<PlacementSelection, PlacementError> {
    if let PlacementSelector::SnapshotAt(point) = selector {
        PlacementPoint::snapshot(point)?;
    }
    for (index, placement) in placements.iter().enumerate() {
        placement.geometry.validate()?;
        if placement.geometry.content_generation != content_generation {
            return Err(PlacementError::ContentGenerationMismatch);
        }
        if placements[..index].iter().any(|prior| {
            prior
                .valid_during
                .intersection(placement.valid_during)
                .is_some()
        }) {
            return Err(PlacementError::AmbiguousGeometry);
        }
    }
    for (index, source) in source_revisions.iter().enumerate() {
        validate_path(&source.file_path)?;
        if source_revisions[..index].iter().any(|prior| {
            prior.file_path == source.file_path
                && prior
                    .valid_during
                    .intersection(source.valid_during)
                    .is_some()
        }) {
            return Err(PlacementError::AmbiguousSource);
        }
    }
    if placements.is_empty() {
        return Ok(PlacementSelection::NonAddressable);
    }
    let mut selected: Option<SelectedPlacement> = None;
    for placement in placements {
        let Some(content_placement) = content_window.intersection(placement.valid_during) else {
            continue;
        };
        for source in source_revisions {
            if source.file_path != placement.geometry.file_path {
                continue;
            }
            let Some(joint) = content_placement.intersection(source.valid_during) else {
                continue;
            };
            let (joint, effective) = match selector {
                PlacementSelector::SnapshotAt(point) => {
                    let effective = PlacementPoint::snapshot(point)?;
                    if !joint.0.contains(effective.0) {
                        continue;
                    }
                    (joint, effective)
                }
                PlacementSelector::SnapshotDuring(request) => {
                    let Some(overlap) = joint.intersection(request) else {
                        continue;
                    };
                    (overlap, PlacementPoint(overlap.0.version_start))
                }
            };
            if selected
                .as_ref()
                .is_none_or(|prior| joint.0.version_start > prior.valid_during.0.version_start)
            {
                selected = Some(SelectedPlacement {
                    geometry: placement.geometry.clone(),
                    selected_at: effective,
                    requested: selector,
                    valid_during: joint,
                    source_generation: source.generation.clone(),
                });
            }
        }
    }
    Ok(selected.map_or(
        PlacementSelection::EmptyOverlap,
        PlacementSelection::Selected,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content() -> GenerationId {
        GenerationId::parse("12345678-9abc-4def-8123-456789abcdef").unwrap()
    }

    fn generation(id: u8) -> GenerationId {
        GenerationId::parse(match id {
            2 => "23456789-abcd-4ef0-9234-56789abcdef0",
            3 => "3456789a-bcde-4f01-a345-6789abcdef01",
            4 => "456789ab-cdef-4012-b456-789abcdef012",
            9 => "9abcdef0-1234-4567-89ab-cdef01234567",
            _ => panic!("unknown generation fixture: {id}"),
        })
        .unwrap()
    }

    #[test]
    fn generation_id_preserves_canonical_sqlite_uuid_text_and_owned_identity() {
        let text = String::from("12345678-9abc-4def-8123-456789abcdef");
        let id = GenerationId::parse(text).unwrap();
        assert_eq!(id.as_str(), "12345678-9abc-4def-8123-456789abcdef");
        assert_eq!(id.clone(), content());
        assert_ne!(id, generation(2));
        for text in [
            "00000000-0000-4000-8000-000000000000",
            "ffffffff-ffff-4fff-bfff-ffffffffffff",
            "01234567-89ab-4cde-9012-3456789abcde",
            "abcdef01-2345-4678-a9ab-cdef01234567",
        ] {
            assert_eq!(GenerationId::parse(text).unwrap().as_str(), text);
        }
    }

    #[test]
    fn generation_id_rejects_malformed_and_noncanonical_text() {
        for text in [
            "",
            "12345678-9abc-4def-8123-456789abcde",
            "12345678-9abc-4def-8123-456789abcdef0",
            "123456789abc4def8123456789abcdef",
            "12345678_9abc-4def-8123-456789abcdef",
            "12345678-9abc_4def-8123-456789abcdef",
            "12345678-9abc-4def_8123-456789abcdef",
            "12345678-9abc-4def-8123_456789abcdef",
            "-2345678-9abc-4def-8123-456789abcdef",
            "g2345678-9abc-4def-8123-456789abcdef",
            "12345678-9abc-4def-8123-456789abcdeg",
            "12345678-9Abc-4def-8123-456789abcdef",
            "12345678-9ABC-4DEF-8123-456789ABCDEF",
            "{12345678-9abc-4def-8123-456789abcdef}",
            "urn:uuid:12345678-9abc-4def-8123-456789abcdef",
            " 12345678-9abc-4def-8123-456789abcdef",
            "12345678-9abc-4def-8123-456789abcdef\n",
            "é234567-9abc-4def-8123-456789abcdef",
        ] {
            assert_eq!(
                GenerationId::parse(text),
                Err(PlacementError::InvalidGenerationId),
                "accepted invalid generation: {text:?}"
            );
        }
    }

    fn window(start: i64, end: Option<i64>) -> PlacementWindow {
        PlacementWindow::snapshot(SnapshotWindow {
            version_start: Snapshot::new(start),
            version_end: end.map(Snapshot::new),
        })
        .unwrap()
    }

    fn placement(start: i64, end: Option<i64>, byte: u64) -> Placement {
        Placement {
            geometry: PlacementGeometry {
                content_generation: content(),
                file_path: "src/lib.rs".into(),
                start_byte: byte,
                end_byte: byte + 10,
                start_line: 2,
                start_col: 0,
                end_line: 2,
                end_col: 10,
            },
            valid_during: window(start, end),
        }
    }

    fn source(id: u8, start: i64, end: Option<i64>) -> SourceRevision {
        SourceRevision {
            generation: generation(id),
            file_path: "src/lib.rs".into(),
            valid_during: window(start, end),
        }
    }

    fn selected(result: PlacementSelection) -> SelectedPlacement {
        let PlacementSelection::Selected(selected) = result else {
            panic!("expected selected placement, got {result:?}");
        };
        selected
    }

    #[test]
    fn born_before_range_uses_actual_point_and_preserves_request() {
        let request = PlacementSelector::SnapshotDuring(window(7, Some(9)));
        let result = selected(
            select_placement(
                content(),
                window(1, Some(30)),
                &[placement(2, Some(20), 10)],
                &[source(2, 3, Some(12))],
                request,
            )
            .unwrap(),
        );
        assert_eq!(result.requested, request);
        assert_eq!(result.selected_at.axis(), PlacementAxis::Snapshot);
        assert_eq!(result.selected_at.as_snapshot(), Snapshot::new(7));
        assert_eq!(result.valid_during, window(7, Some(9)));
        assert_eq!(result.source_generation, generation(2));
    }

    #[test]
    fn last_joint_segment_across_all_histories_wins_in_any_order() {
        for geometries in [
            [placement(12, Some(20), 30), placement(2, Some(12), 10)],
            [placement(2, Some(12), 10), placement(12, Some(20), 30)],
        ] {
            for revisions in [
                [source(3, 8, Some(15)), source(2, 1, Some(8))],
                [source(2, 1, Some(8)), source(3, 8, Some(15))],
            ] {
                let result = selected(
                    select_placement(
                        content(),
                        window(1, Some(30)),
                        &geometries,
                        &revisions,
                        PlacementSelector::SnapshotDuring(window(5, Some(14))),
                    )
                    .unwrap(),
                );
                assert_eq!(result.source_generation, generation(3));
                assert_eq!(result.geometry.start_byte, 30);
                assert_eq!(result.selected_at.as_snapshot(), Snapshot::new(12));
                assert_eq!(result.valid_during, window(12, Some(14)));
            }
        }
    }

    #[test]
    fn geometries_outside_request_or_after_closed_content_do_not_win() {
        let geometries = [
            placement(1, Some(4), 10),
            placement(4, Some(10), 20),
            placement(10, Some(20), 30),
            placement(20, None, 40),
        ];
        for (content_end, request_end, expected_end) in [(Some(8), 25, 8), (None, 7, 7)] {
            let result = selected(
                select_placement(
                    content(),
                    window(1, content_end),
                    &geometries,
                    &[source(2, 1, None)],
                    PlacementSelector::SnapshotDuring(window(5, Some(request_end))),
                )
                .unwrap(),
            );
            assert_eq!(result.geometry.start_byte, 20);
            assert_eq!(result.selected_at.as_snapshot(), Snapshot::new(5));
            assert_eq!(result.valid_during, window(5, Some(expected_end)));
        }
    }

    #[test]
    fn exclusive_source_boundary_and_point_are_exact() {
        let geometries = [placement(2, Some(20), 10)];
        let revisions = [source(2, 1, Some(8)), source(3, 8, None)];
        let before = selected(
            select_placement(
                content(),
                window(1, Some(30)),
                &geometries,
                &revisions,
                PlacementSelector::SnapshotDuring(window(5, Some(8))),
            )
            .unwrap(),
        );
        let after = selected(
            select_placement(
                content(),
                window(1, Some(30)),
                &geometries,
                &revisions,
                PlacementSelector::SnapshotAt(Snapshot::new(8)),
            )
            .unwrap(),
        );
        assert_eq!(before.source_generation, generation(2));
        assert_eq!(before.valid_during, window(5, Some(8)));
        assert_eq!(before.selected_at.as_snapshot(), Snapshot::new(5));
        assert_eq!(after.source_generation, generation(3));
        assert_eq!(after.selected_at.as_snapshot(), Snapshot::new(8));
        assert_eq!(before.geometry, after.geometry);
    }

    #[test]
    fn empty_intersections_and_nonaddressability_are_explicit() {
        let geometries = [placement(2, Some(20), 10)];
        let revisions = [source(2, 1, None)];
        for (content_window, sources, request) in [
            (
                window(1, Some(2)),
                revisions.as_slice(),
                PlacementSelector::SnapshotAt(Snapshot::new(8)),
            ),
            (
                window(1, None),
                &[][..],
                PlacementSelector::SnapshotAt(Snapshot::new(8)),
            ),
            (
                window(1, None),
                revisions.as_slice(),
                PlacementSelector::SnapshotDuring(window(20, Some(21))),
            ),
            (
                window(1, Some(8)),
                revisions.as_slice(),
                PlacementSelector::SnapshotDuring(window(8, None)),
            ),
        ] {
            assert_eq!(
                select_placement(content(), content_window, &geometries, sources, request).unwrap(),
                PlacementSelection::EmptyOverlap
            );
        }
        assert_eq!(
            select_placement(
                content(),
                window(1, None),
                &[],
                &revisions,
                PlacementSelector::SnapshotAt(Snapshot::new(8))
            )
            .unwrap(),
            PlacementSelection::NonAddressable
        );
    }

    #[test]
    fn infinity_is_not_a_real_start_point_or_finite_end() {
        for (start, end) in [(i64::MAX, None), (1, Some(i64::MAX))] {
            assert_eq!(
                PlacementWindow::snapshot(SnapshotWindow {
                    version_start: Snapshot::new(start),
                    version_end: end.map(Snapshot::new),
                })
                .unwrap_err(),
                PlacementError::InfinitySnapshot
            );
        }
        assert_eq!(
            PlacementPoint::snapshot(Snapshot::new(i64::MAX)).unwrap_err(),
            PlacementError::InfinitySnapshot
        );
        assert_eq!(
            select_placement(
                content(),
                window(1, None),
                &[],
                &[],
                PlacementSelector::SnapshotAt(Snapshot::new(i64::MAX))
            )
            .unwrap_err(),
            PlacementError::InfinitySnapshot
        );
        assert_eq!(
            select_placement(
                content(),
                window(1, None),
                &[],
                &[],
                PlacementSelector::SnapshotAt(Snapshot::new(-1))
            )
            .unwrap_err(),
            PlacementError::NegativeSnapshot
        );
        let result = selected(
            select_placement(
                content(),
                window(1, None),
                &[placement(i64::MAX - 1, None, 10)],
                &[source(2, 1, None)],
                PlacementSelector::SnapshotDuring(window(1, None)),
            )
            .unwrap(),
        );
        assert_eq!(
            result.selected_at.as_snapshot(),
            Snapshot::new(i64::MAX - 1)
        );
        assert_eq!(result.valid_during, window(i64::MAX - 1, None));
    }

    #[test]
    fn checked_windows_keep_open_and_touching_bounds_distinct() {
        assert_eq!(
            window(2, None).intersection(window(9, None)),
            Some(window(9, None))
        );
        assert_eq!(window(2, Some(9)).intersection(window(9, None)), None);
        assert!(matches!(
            PlacementWindow::snapshot(SnapshotWindow {
                version_start: Snapshot::new(8),
                version_end: Some(Snapshot::new(8)),
            }),
            Err(PlacementError::InvalidWindow(
                ModelError::NonForwardVersion { start: 8, end: 8 }
            ))
        ));
        assert!(PlacementWindow::snapshot(SnapshotWindow::open(Snapshot::new(-1))).is_err());
    }

    #[test]
    fn ambiguous_histories_and_wrong_content_identity_fail_loud() {
        let request = PlacementSelector::SnapshotAt(Snapshot::new(9));
        assert_eq!(
            select_placement(
                content(),
                window(1, None),
                &[placement(2, Some(10), 10), placement(8, None, 20)],
                &[source(2, 1, None)],
                request
            )
            .unwrap_err(),
            PlacementError::AmbiguousGeometry
        );
        assert_eq!(
            select_placement(
                content(),
                window(1, None),
                &[placement(2, None, 10)],
                &[source(2, 1, Some(10)), source(3, 8, None)],
                request
            )
            .unwrap_err(),
            PlacementError::AmbiguousSource
        );
        assert_eq!(
            select_placement(
                generation(9),
                window(1, None),
                &[placement(2, None, 10)],
                &[],
                request
            )
            .unwrap_err(),
            PlacementError::ContentGenerationMismatch
        );
    }

    #[test]
    fn source_path_association_survives_geometry_file_changes() {
        let first = placement(1, Some(8), 10);
        let mut moved = placement(8, None, 30);
        moved.geometry.file_path = "src/moved.rs".into();
        let old_source = source(2, 1, None);
        let mut new_source = source(3, 1, None);
        new_source.file_path = "src/moved.rs".into();
        let result = selected(
            select_placement(
                content(),
                window(1, None),
                &[first, moved],
                &[old_source, new_source],
                PlacementSelector::SnapshotDuring(window(1, None)),
            )
            .unwrap(),
        );
        assert_eq!(result.source_generation, generation(3));
        assert_eq!(result.selected_at.as_snapshot(), Snapshot::new(8));
        assert_eq!(result.geometry.file_path.as_str(), "src/moved.rs");
        let mut unrelated = source(4, 1, None);
        unrelated.file_path = "src/other.rs".into();
        assert_eq!(
            select_placement(
                content(),
                window(1, None),
                &[placement(1, None, 10)],
                &[unrelated],
                PlacementSelector::SnapshotAt(Snapshot::new(8))
            )
            .unwrap(),
            PlacementSelection::EmptyOverlap
        );
    }

    #[test]
    fn zero_snapshot_and_empty_geometry_are_valid_boundaries() {
        assert_eq!(
            PlacementPoint::snapshot(Snapshot::new(0))
                .unwrap()
                .as_snapshot(),
            Snapshot::new(0)
        );
        assert_eq!(
            PlacementPoint::snapshot(Snapshot::new(-1)).unwrap_err(),
            PlacementError::NegativeSnapshot
        );
        let mut value = placement(0, None, 10);
        value.geometry.end_byte = value.geometry.start_byte;
        value.geometry.end_line = value.geometry.start_line;
        value.geometry.end_col = value.geometry.start_col;
        assert_eq!(value.geometry.validate(), Ok(()));
        value.geometry.end_byte = value.geometry.start_byte - 1;
        assert_eq!(
            value.geometry.validate(),
            Err(PlacementError::InvertedBytes)
        );
        value.geometry.end_byte = value.geometry.start_byte;
        value.geometry.start_col = 1;
        assert_eq!(
            value.geometry.validate(),
            Err(PlacementError::InvertedPosition)
        );
    }

    #[test]
    fn invalid_geometry_is_not_an_empty_selection() {
        let mut value = placement(2, None, 10);
        for path in ["", "/src/lib.rs", "../lib.rs"] {
            value.geometry.file_path = path.into();
            assert_eq!(
                value.geometry.validate().unwrap_err(),
                PlacementError::InvalidPath
            );
        }
        value.geometry.file_path = "src/lib.rs".into();
        value.geometry.end_byte = 9;
        assert_eq!(
            value.geometry.validate().unwrap_err(),
            PlacementError::InvertedBytes
        );
        value.geometry.end_byte = 20;
        value.geometry.start_line = 0;
        assert_eq!(
            value.geometry.validate().unwrap_err(),
            PlacementError::ZeroLine
        );
        value.geometry.start_line = 2;
        value.geometry.end_col = 0;
        value.geometry.start_col = 1;
        assert_eq!(
            value.geometry.validate().unwrap_err(),
            PlacementError::InvertedPosition
        );
    }
}
