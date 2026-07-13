//! Version/git-hash RANGE → snapshot-bound resolution — the MCP-layer half of
//! the typed temporal predicates (SPEC §3.1.2, F12).
//!
//! Storage stays snapshot-domain: it filters node/edge history by
//! [`hylla_model::SnapshotPredicate`] over the raw [`Snapshot`] axis and knows
//! nothing about release identities or commit hashes. This module is where a
//! caller-facing RELEASE range (`v1.2.0..=v2.0.0`) or a GIT-HASH range
//! (`abc..def`) is turned into concrete [`SnapshotBounds`] by walking the
//! persisted `snapshot_versions` mapping (`storage.snapshot_versions(r)`), so
//! the MCP tool can then issue an ordinary snapshot-predicate read. Keeping the
//! resolution HERE (never in storage) is the F12 layering: one place owns the
//! release↔snapshot join; storage owns only integers.
//!
//! Fail-loud, never silent: an empty mapping set, an out-of-range release
//! bound, or an unknown git hash is a TYPED [`ResolveError`] with zero result —
//! never a silently-unbounded read that would leak the whole history when the
//! caller asked for a window that does not exist.

use hylla_model::{Snapshot, SnapshotPredicate, Version};
use hylla_storage::SnapshotVersion;
use thiserror::Error;

/// The resolved snapshot window for a release/git-hash range — the pair of
/// bounds a two-sided range maps to (either side `None` = unbounded on that
/// end).
///
/// Each side is already the concrete committed [`Snapshot`] of the boundary
/// mapping row; [`SnapshotBounds::lower_predicate`]/[`upper_predicate`] turn a
/// side into the matching [`SnapshotPredicate`] for a storage read. A closed
/// two-sided range needs BOTH predicates (storage takes one comparator per
/// query), so a caller applies them as an intersection of two reads — this
/// type deliberately carries the raw bounds rather than pretending one
/// comparator covers a closed interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotBounds {
    /// Inclusive lower boundary snapshot, or `None` when the range is open
    /// below (no `min`). Reads as `version_start >= lower`
    /// ([`SnapshotPredicate::AtOrAfter`]).
    pub lower: Option<Snapshot>,
    /// Inclusive upper boundary snapshot, or `None` when the range is open
    /// above (no `max`). Reads as `version_start <= upper`
    /// ([`SnapshotPredicate::AtOrBefore`]).
    pub upper: Option<Snapshot>,
}

impl SnapshotBounds {
    /// The lower boundary as a [`SnapshotPredicate::AtOrAfter`], or `None` when
    /// the range is open below.
    #[must_use]
    pub fn lower_predicate(&self) -> Option<SnapshotPredicate> {
        self.lower.map(SnapshotPredicate::AtOrAfter)
    }

    /// The upper boundary as a [`SnapshotPredicate::AtOrBefore`], or `None`
    /// when the range is open above.
    #[must_use]
    pub fn upper_predicate(&self) -> Option<SnapshotPredicate> {
        self.upper.map(SnapshotPredicate::AtOrBefore)
    }
}

/// Why a range could not be resolved to snapshot bounds — typed so the MCP
/// tool branches on the variant, never on `Display` text (workspace error
/// policy).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ResolveError {
    /// The artifact has NO `snapshot_versions` mapping rows at all, yet a
    /// range was requested. Resolving a release/hash bound against nothing is
    /// a caller/state bug, not an empty read.
    #[error("no snapshot_versions mappings recorded for this artifact")]
    NoMappings,

    /// A requested release bound falls outside every recorded release: `min`
    /// exceeds the highest mapped `version`, or `max` is below the lowest.
    /// Fail-loud rather than returning an unbounded side that would silently
    /// widen the read.
    #[error("release bound {requested} is out of the recorded version range")]
    ReleaseOutOfRange {
        /// The offending packed release value (`Version::value`).
        requested: i64,
    },

    /// A requested git hash matches no recorded `snapshot_versions.git_hash`.
    #[error("git hash {git_hash:?} matches no recorded snapshot")]
    GitHashNotFound {
        /// The commit hash that had no mapping row.
        git_hash: String,
    },

    /// A two-sided range resolved to an EMPTY window: the resolved `lower`
    /// snapshot is strictly ABOVE the resolved `upper`. Happens on an inverted
    /// request (`min = v2.0.0, max = v1.0.0`) or a GAP where the floor snaps up
    /// past the ceiling (`min = v1.2.0, max = v1.3.0` with only v1.0.0 / v1.5.0
    /// recorded). Fail-loud rather than a silent `Ok` empty window: an empty
    /// intersection would read downstream as "no rows", masking the caller's
    /// inverted range and risking a lagom snapshot-bound pin resolving to
    /// nothing instead of erroring.
    #[error("resolved range is empty: lower snapshot {lower} is above upper {upper}")]
    EmptyWindow {
        /// The resolved lower-bound snapshot value.
        lower: i64,
        /// The resolved upper-bound snapshot value (`< lower`).
        upper: i64,
    },
}

/// Resolves a release-`Version` range `[min, max]` (inclusive, either side
/// `None` = unbounded) to [`SnapshotBounds`] by walking `mappings`.
///
/// - `lower` = the snapshot of the LOWEST-versioned mapping whose `version >=
///   min` (the first release at/after the floor). `min = None` ⇒ `lower =
///   None` (open below).
/// - `upper` = the snapshot of the HIGHEST-versioned mapping whose `version <=
///   max` (the last release at/before the ceiling). `max = None` ⇒ `upper =
///   None` (open above).
///
/// Rows with `version: None` (an artifact ingest carrying no release notion,
/// §3.1.2.1) are SKIPPED for version resolution — they participate only in
/// git-hash resolution. `mappings` need not be pre-sorted; bounds are folded by
/// min/max over the packed release value.
///
/// # Errors
/// - [`ResolveError::NoMappings`] if `mappings` has no version-bearing row and
///   a bound was requested.
/// - [`ResolveError::ReleaseOutOfRange`] if `min` exceeds every recorded
///   version, or `max` is below every recorded version — the requested window
///   is empty, surfaced loud rather than as a silent unbounded read.
/// - [`ResolveError::EmptyWindow`] if BOTH bounds resolve but `lower > upper`
///   (an inverted `min > max`, or a gap where the floor snaps up past the
///   ceiling) — a two-sided range that intersects nothing, surfaced loud rather
///   than as a silent empty read.
pub fn resolve_version_range(
    mappings: &[SnapshotVersion],
    min: Option<Version>,
    max: Option<Version>,
) -> Result<SnapshotBounds, ResolveError> {
    let lower = match min {
        None => None,
        Some(min) => Some(resolve_release_bound(mappings, min, Bound::Lower)?),
    };
    let upper = match max {
        None => None,
        Some(max) => Some(resolve_release_bound(mappings, max, Bound::Upper)?),
    };
    // Two-sided range: an inverted/gap request folds to lower > upper, which is
    // an EMPTY intersection — fail loud, never hand back a window that reads as
    // "no rows" downstream.
    if let (Some(lower), Some(upper)) = (lower, upper)
        && lower > upper
    {
        return Err(ResolveError::EmptyWindow {
            lower: lower.value(),
            upper: upper.value(),
        });
    }
    Ok(SnapshotBounds { lower, upper })
}

/// Resolves a git-hash range `[from, to]` (either side `None` = unbounded) to
/// [`SnapshotBounds`] by exact `git_hash` match against `mappings`.
///
/// Git hashes carry no numeric order (unlike a release `Version`), so each
/// endpoint is resolved by IDENTITY to its recorded snapshot; the caller is
/// responsible for supplying `from`/`to` in the intended lineage order (the
/// first-parent ordinal that IS ordered lives in the snapshot, not the hash).
///
/// The RESOLVED snapshots ARE ordered, though: an endpoint pair whose `from`
/// hash maps ABOVE its `to` hash (an inverted request — `from` is a later
/// commit than `to`) folds to `lower > upper`, an EMPTY intersection. This is
/// surfaced loud as [`ResolveError::EmptyWindow`] — the identical guard
/// [`resolve_version_range`] applies — rather than a silent `Ok` window that
/// reads downstream as "no rows", masking an inverted lagom snapshot-bound pin.
///
/// # Errors
/// - [`ResolveError::GitHashNotFound`] if either supplied hash matches no
///   recorded `snapshot_versions.git_hash`.
/// - [`ResolveError::EmptyWindow`] if BOTH hashes resolve but the `from`
///   snapshot is strictly above the `to` snapshot (an inverted two-sided range).
pub fn resolve_git_hash_range(
    mappings: &[SnapshotVersion],
    from: Option<&str>,
    to: Option<&str>,
) -> Result<SnapshotBounds, ResolveError> {
    let lower = from.map(|h| resolve_git_hash(mappings, h)).transpose()?;
    let upper = to.map(|h| resolve_git_hash(mappings, h)).transpose()?;
    // Two-sided range: an inverted request (from is a later commit than to)
    // folds to lower > upper, an EMPTY intersection — fail loud, mirroring
    // `resolve_version_range`, never hand back a window that reads as "no rows".
    if let (Some(lower), Some(upper)) = (lower, upper)
        && lower > upper
    {
        return Err(ResolveError::EmptyWindow {
            lower: lower.value(),
            upper: upper.value(),
        });
    }
    Ok(SnapshotBounds { lower, upper })
}

/// Which end of a release range a bound is being resolved for — a `Lower` bound
/// takes the smallest satisfying snapshot, an `Upper` the largest.
#[derive(Clone, Copy)]
enum Bound {
    Lower,
    Upper,
}

/// Folds `mappings`' version-bearing rows to the boundary snapshot for one
/// release `bound`, resolving by VERSION order (these are release-range
/// queries, F3): `Lower` = the snapshot of the row with the SMALLEST `version`
/// among `version >= target` (the first release at/after the floor); `Upper` =
/// the snapshot of the row with the LARGEST `version` among `version <= target`
/// (the last release at/before the ceiling). The chosen row's OWN snapshot is
/// returned — never a min/max fold over the snapshot axis, which would diverge
/// from the version axis on a NON-MONOTONIC version↔snapshot mapping (e.g. a
/// re-tagged release recorded at a later ingest).
fn resolve_release_bound(
    mappings: &[SnapshotVersion],
    target: Version,
    bound: Bound,
) -> Result<Snapshot, ResolveError> {
    let target = target.value();
    let mut any_versioned = false;
    // (chosen version, its snapshot) — folded on the VERSION axis, carrying the
    // snapshot of whichever row currently wins.
    let mut chosen: Option<(i64, Snapshot)> = None;

    for m in mappings {
        let Some(version) = m.version else { continue };
        any_versioned = true;
        let satisfies = match bound {
            Bound::Lower => version >= target,
            Bound::Upper => version <= target,
        };
        if !satisfies {
            continue;
        }
        // Lower keeps the SMALLEST satisfying version, Upper the LARGEST;
        // ties keep the first seen (order-insensitive on distinct versions).
        chosen = Some(match (bound, chosen) {
            (_, None) => (version, m.snapshot),
            (Bound::Lower, Some((cv, cs))) => {
                if version < cv {
                    (version, m.snapshot)
                } else {
                    (cv, cs)
                }
            }
            (Bound::Upper, Some((cv, cs))) => {
                if version > cv {
                    (version, m.snapshot)
                } else {
                    (cv, cs)
                }
            }
        });
    }

    if !any_versioned {
        return Err(ResolveError::NoMappings);
    }
    chosen
        .map(|(_, snapshot)| snapshot)
        .ok_or(ResolveError::ReleaseOutOfRange { requested: target })
}

/// The recorded snapshot of the mapping whose `git_hash` equals `git_hash`.
///
/// # Errors
/// [`ResolveError::GitHashNotFound`] when no row carries that hash.
fn resolve_git_hash(
    mappings: &[SnapshotVersion],
    git_hash: &str,
) -> Result<Snapshot, ResolveError> {
    mappings
        .iter()
        .find(|m| m.git_hash.as_deref() == Some(git_hash))
        .map(|m| m.snapshot)
        .ok_or_else(|| ResolveError::GitHashNotFound {
            git_hash: git_hash.to_string(),
        })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// A three-release fixture: committed snapshots 1/2/3 carrying releases
    /// v1.0.0 / v1.5.0 / v2.0.0, each with a distinct git hash. One extra
    /// version-less git ingest at snapshot 4 (§3.1.2.1) proves those rows are
    /// skipped for version resolution but usable for hash resolution.
    fn fixture() -> Vec<SnapshotVersion> {
        let row = |snap: i64, ver: Option<(u32, u32, u32)>, hash: &str| SnapshotVersion {
            snapshot: Snapshot::committed(snap).unwrap(),
            version: ver.map(|(a, b, c)| Version::from_semver(a, b, c).unwrap().value()),
            label: None,
            git_hash: Some(hash.to_string()),
        };
        vec![
            row(1, Some((1, 0, 0)), "aaa"),
            row(2, Some((1, 5, 0)), "bbb"),
            row(3, Some((2, 0, 0)), "ccc"),
            row(4, None, "ddd"),
        ]
    }

    fn v(a: u32, b: u32, c: u32) -> Version {
        Version::from_semver(a, b, c).unwrap()
    }

    #[test]
    fn version_range_resolves_both_bounds_to_snapshots() {
        // [v1.5.0, v2.0.0] → lower=snapshot 2, upper=snapshot 3.
        let bounds = resolve_version_range(&fixture(), Some(v(1, 5, 0)), Some(v(2, 0, 0))).unwrap();
        assert_eq!(bounds.lower, Some(Snapshot::committed(2).unwrap()));
        assert_eq!(bounds.upper, Some(Snapshot::committed(3).unwrap()));
        assert_eq!(
            bounds.lower_predicate(),
            Some(SnapshotPredicate::AtOrAfter(
                Snapshot::committed(2).unwrap()
            ))
        );
        assert_eq!(
            bounds.upper_predicate(),
            Some(SnapshotPredicate::AtOrBefore(
                Snapshot::committed(3).unwrap()
            ))
        );
    }

    #[test]
    fn version_min_snaps_up_to_first_release_at_or_after() {
        // min v1.2.0 (no exact match) → first release >= it is v1.5.0 @ snap 2.
        let bounds = resolve_version_range(&fixture(), Some(v(1, 2, 0)), None).unwrap();
        assert_eq!(bounds.lower, Some(Snapshot::committed(2).unwrap()));
        assert_eq!(bounds.upper, None);
    }

    #[test]
    fn version_max_snaps_down_to_last_release_at_or_before() {
        // max v1.9.0 → last release <= it is v1.5.0 @ snap 2.
        let bounds = resolve_version_range(&fixture(), None, Some(v(1, 9, 0))).unwrap();
        assert_eq!(bounds.lower, None);
        assert_eq!(bounds.upper, Some(Snapshot::committed(2).unwrap()));
    }

    #[test]
    fn open_range_is_all_none_bounds() {
        let bounds = resolve_version_range(&fixture(), None, None).unwrap();
        assert_eq!(
            bounds,
            SnapshotBounds {
                lower: None,
                upper: None
            }
        );
    }

    #[test]
    fn version_min_above_all_releases_is_typed_out_of_range() {
        // v3.0.0 exceeds every recorded release → typed error, never panic /
        // never a silent unbounded lower.
        let err = resolve_version_range(&fixture(), Some(v(3, 0, 0)), None).unwrap_err();
        assert_eq!(
            err,
            ResolveError::ReleaseOutOfRange {
                requested: v(3, 0, 0).value()
            }
        );
    }

    #[test]
    fn version_max_below_all_releases_is_typed_out_of_range() {
        let err = resolve_version_range(&fixture(), None, Some(v(0, 1, 0))).unwrap_err();
        assert_eq!(
            err,
            ResolveError::ReleaseOutOfRange {
                requested: v(0, 1, 0).value()
            }
        );
    }

    #[test]
    fn no_versioned_mappings_is_typed_not_panic() {
        // Only a version-less git ingest recorded: a version bound has nothing
        // to resolve against → NoMappings, not a panic / not out-of-range.
        let only_gitless = vec![SnapshotVersion {
            snapshot: Snapshot::committed(1).unwrap(),
            version: None,
            label: None,
            git_hash: Some("aaa".to_string()),
        }];
        let err = resolve_version_range(&only_gitless, Some(v(1, 0, 0)), None).unwrap_err();
        assert_eq!(err, ResolveError::NoMappings);
    }

    #[test]
    fn git_hash_range_resolves_endpoints_by_identity() {
        // hashes have no order; each endpoint resolves to its snapshot. Note
        // the version-less snap-4 row ("ddd") is resolvable by hash.
        let bounds = resolve_git_hash_range(&fixture(), Some("bbb"), Some("ddd")).unwrap();
        assert_eq!(bounds.lower, Some(Snapshot::committed(2).unwrap()));
        assert_eq!(bounds.upper, Some(Snapshot::committed(4).unwrap()));
    }

    #[test]
    fn inverted_two_sided_range_is_typed_empty_window() {
        // F1: min v2.0.0 > max v1.0.0 → lower snaps to snap 3, upper to snap 1,
        // an empty intersection. MUST be a typed error, never a silent Ok whose
        // (lower>upper) window reads downstream as "no rows".
        let err =
            resolve_version_range(&fixture(), Some(v(2, 0, 0)), Some(v(1, 0, 0))).unwrap_err();
        assert_eq!(
            err,
            ResolveError::EmptyWindow {
                lower: Snapshot::committed(3).unwrap().value(),
                upper: Snapshot::committed(1).unwrap().value(),
            }
        );
    }

    #[test]
    fn gap_range_with_no_release_between_is_typed_empty_window() {
        // F1: [v1.2.0, v1.3.0] — nothing recorded between v1.0.0 and v1.5.0. The
        // floor snaps UP to v1.5.0 @ snap 2, the ceiling DOWN to v1.0.0 @ snap 1
        // → lower(2) > upper(1), an empty window surfaced loud.
        let err =
            resolve_version_range(&fixture(), Some(v(1, 2, 0)), Some(v(1, 3, 0))).unwrap_err();
        assert_eq!(
            err,
            ResolveError::EmptyWindow {
                lower: Snapshot::committed(2).unwrap().value(),
                upper: Snapshot::committed(1).unwrap().value(),
            }
        );
    }

    #[test]
    fn release_bound_folds_by_version_not_snapshot_on_nonmonotonic_mapping() {
        // F3: a NON-MONOTONIC mapping — version DECREASES as snapshot increases
        // (e.g. an older release re-recorded at a later ingest). A by-snapshot
        // fold would pick the wrong row; by-VERSION resolution picks the release
        // boundary and returns ITS snapshot.
        let nonmono = vec![
            SnapshotVersion {
                snapshot: Snapshot::committed(1).unwrap(),
                version: Some(v(2, 0, 0).value()),
                label: None,
                git_hash: Some("aaa".to_string()),
            },
            SnapshotVersion {
                snapshot: Snapshot::committed(2).unwrap(),
                version: Some(v(1, 0, 0).value()),
                label: None,
                git_hash: Some("bbb".to_string()),
            },
        ];
        // Lower floor v1.0.0: both rows satisfy version >= v1.0.0; the SMALLEST
        // version is v1.0.0 @ snap 2 → snap 2 (by-snapshot fold would wrongly
        // give snap 1, the v2.0.0 row).
        let lower = resolve_version_range(&nonmono, Some(v(1, 0, 0)), None).unwrap();
        assert_eq!(lower.lower, Some(Snapshot::committed(2).unwrap()));
        // Upper ceiling v2.0.0: LARGEST version <= it is v2.0.0 @ snap 1 → snap 1
        // (by-snapshot fold would wrongly give snap 2, the v1.0.0 row).
        let upper = resolve_version_range(&nonmono, None, Some(v(2, 0, 0))).unwrap();
        assert_eq!(upper.upper, Some(Snapshot::committed(1).unwrap()));
    }

    #[test]
    fn inverted_git_hash_range_is_typed_empty_window() {
        // F-NEW-1: from "ccc" (snap 3) is a LATER commit than to "aaa" (snap 1)
        // → resolved lower(3) > upper(1), an empty intersection. MUST be a typed
        // EmptyWindow, never a silent Ok whose inverted window reads as "no rows"
        // — the SAME guard the version path already enforces.
        let err = resolve_git_hash_range(&fixture(), Some("ccc"), Some("aaa")).unwrap_err();
        assert_eq!(
            err,
            ResolveError::EmptyWindow {
                lower: Snapshot::committed(3).unwrap().value(),
                upper: Snapshot::committed(1).unwrap().value(),
            }
        );
    }

    #[test]
    fn git_hash_unknown_is_typed_not_found() {
        let err = resolve_git_hash_range(&fixture(), Some("zzz"), None).unwrap_err();
        assert_eq!(
            err,
            ResolveError::GitHashNotFound {
                git_hash: "zzz".to_string()
            }
        );
    }

    /// G-encoding (DL-22 F2/V4): a corpus MIXES explicit-semver rows with
    /// auto-git rows that carry `version: None` + a `git_hash` (the DL-22 F1
    /// homogeneous encoding — the raw first-parent ordinal is NEVER stored in the
    /// `version` column). A version-range resolves over ONLY the semver rows; the
    /// null-version auto-git rows are excluded — they can neither mis-order the
    /// result nor manufacture a false `EmptyWindow` from an ordinal — while the
    /// SAME auto-git rows stay resolvable by git-hash. This locks the invariant
    /// end-to-end for the two resolvers.
    #[test]
    fn version_range_excludes_null_auto_git_rows_yet_git_hash_still_resolves_them() {
        // snap1: v1.0.0 (explicit, hash "git1"), snap2: auto-git NULL (hash
        // "git2"), snap3: v2.0.0 (explicit, hash "git4"). The interleaved NULL
        // row (snap2) sits BETWEEN the two semver rows on the snapshot axis on
        // purpose: a by-snapshot fold that failed to skip it could pick a wrong
        // bound.
        let mixed = vec![
            SnapshotVersion {
                snapshot: Snapshot::committed(1).unwrap(),
                version: Some(v(1, 0, 0).value()),
                label: None,
                git_hash: Some("git1".to_string()),
            },
            SnapshotVersion {
                snapshot: Snapshot::committed(2).unwrap(),
                version: None,
                label: None,
                git_hash: Some("git2".to_string()),
            },
            SnapshotVersion {
                snapshot: Snapshot::committed(3).unwrap(),
                version: Some(v(2, 0, 0).value()),
                label: None,
                git_hash: Some("git4".to_string()),
            },
        ];

        // [v1.0.0, v2.0.0] resolves to the SEMVER rows' snapshots (1 and 3); the
        // interleaved NULL row at snap2 is neither a bound nor a false empty
        // window.
        let bounds = resolve_version_range(&mixed, Some(v(1, 0, 0)), Some(v(2, 0, 0))).unwrap();
        assert_eq!(bounds.lower, Some(Snapshot::committed(1).unwrap()));
        assert_eq!(bounds.upper, Some(Snapshot::committed(3).unwrap()));

        // An open-above floor at v1.5.0 snaps UP to the v2.0.0 row (snap 3),
        // never to the NULL row — the NULL row has no version to satisfy against.
        let floor = resolve_version_range(&mixed, Some(v(1, 5, 0)), None).unwrap();
        assert_eq!(floor.lower, Some(Snapshot::committed(3).unwrap()));

        // The SAME auto-git NULL row is still resolvable by git-hash → its
        // snapshot (hash→snapshot, per resolve_git_hash_range, unbroken).
        let by_hash = resolve_git_hash_range(&mixed, Some("git2"), None).unwrap();
        assert_eq!(by_hash.lower, Some(Snapshot::committed(2).unwrap()));
    }
}
