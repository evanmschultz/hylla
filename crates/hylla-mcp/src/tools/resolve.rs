//! Version/git-hash RANGE → snapshot-bound resolution — the MCP-layer half of
//! the typed temporal predicates (SPEC §3.1.2, F12).
//!
//! Storage stays snapshot-domain: it filters node/edge history by
//! [`hylla_model::SnapshotPredicate`] over the raw [`Snapshot`](hylla_model::Snapshot) axis and knows
//! nothing about release identities or commit hashes. This module is where a
//! caller-facing RELEASE range (`v1.2.0..=v2.0.0`) or a GIT-HASH range
//! (`abc..def`) is turned into concrete [`SnapshotBounds`](crate::tools::resolve::SnapshotBounds) by walking the
//! persisted `snapshot_versions` mapping (`storage.snapshot_versions(r)`), so
//! the MCP tool can then issue an ordinary snapshot-predicate read. Keeping the
//! resolution HERE (never in storage) is the F12 layering: one place owns the
//! release↔snapshot join; storage owns only integers.
//!
//! Fail-loud, never silent: an empty mapping set, an out-of-range release
//! bound, or an unknown git hash is a TYPED [`ResolveError`](crate::tools::resolve::ResolveError) with zero result —
//! never a silently-unbounded read that would leak the whole history when the
//! caller asked for a window that does not exist.

use hylla_model::{Snapshot, SnapshotPredicate, Version, VersionScheme};
use hylla_storage::SnapshotVersion;
use thiserror::Error;

/// A caller-facing release-range endpoint PAIRED with its encoding (DL-25 AC5).
///
/// The `snapshot_versions.version` column holds two INCOMPARABLE i64 encodings
/// (bit-packed semver vs git first-parent ordinal, [`VersionScheme`]). A bare
/// `i64`/`Version` bound could be silently reinterpreted against the wrong axis
/// — an ordinal `3` compared as a packed semver mis-orders every release. This
/// enum makes the endpoint's scheme EXPLICIT so it is checked against the query
/// scheme ([`ReleaseBound::value_for_scheme`]) and a cross-scheme bound is a
/// TYPED reject, never a silent reinterpretation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseBound {
    /// A bit-packed semver bound — valid only against a
    /// [`VersionScheme::SemverBitpack`] query.
    Semver(Version),
    /// A git first-parent ordinal bound — valid only against a
    /// [`VersionScheme::GitOrdinal`] query.
    Ordinal(i64),
}

impl ReleaseBound {
    /// The [`VersionScheme`] this bound is expressed in.
    #[must_use]
    fn scheme(self) -> VersionScheme {
        match self {
            Self::Semver(_) => VersionScheme::SemverBitpack,
            Self::Ordinal(_) => VersionScheme::GitOrdinal,
        }
    }

    /// The raw `i64` target IFF this bound's scheme matches the resolved query
    /// `scheme`; otherwise a fail-loud [`ResolveError::SchemeMismatch`]. Gates a
    /// semver bound from ever ordering against a git-ordinal query axis (or vice
    /// versa) — the DL-25 AC5 no-silent-reinterpretation guard.
    ///
    /// # Errors
    /// [`ResolveError::SchemeMismatch`] when `self.scheme() != scheme`.
    fn value_for_scheme(self, scheme: VersionScheme) -> Result<i64, ResolveError> {
        match (self, scheme) {
            (Self::Semver(v), VersionScheme::SemverBitpack) => Ok(v.value()),
            (Self::Ordinal(n), VersionScheme::GitOrdinal) => Ok(n),
            (bound, query_scheme) => Err(ResolveError::SchemeMismatch {
                bound_scheme: bound.scheme(),
                query_scheme,
            }),
        }
    }
}

/// The resolved snapshot window for a release/git-hash range — the pair of
/// bounds a two-sided range maps to (either side `None` = unbounded on that
/// end).
///
/// Each side is already the concrete committed [`Snapshot`] of the boundary
/// mapping row; [`SnapshotBounds::lower_predicate`]/[`upper_predicate`](SnapshotBounds::upper_predicate) turn a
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
    /// widen the read. Carries `scheme` because the raw `requested` i64 is
    /// AMBIGUOUS across schemes (ordinal `3` vs packed semver) — an
    /// operator-facing Display/log needs the axis to read the value (DL-25 NIT).
    #[error("release bound {requested} (scheme {scheme}) is out of the recorded version range")]
    ReleaseOutOfRange {
        /// The offending release value (`ReleaseStamp::value`) in `scheme`.
        requested: i64,
        /// The query scheme `requested` was checked against — disambiguates the
        /// raw i64 (ordinal vs bit-packed semver) for operator-facing errors.
        scheme: VersionScheme,
    },

    /// A requested git hash matches no recorded `snapshot_versions.git_hash`.
    #[error("git hash {git_hash:?} matches no recorded snapshot")]
    GitHashNotFound {
        /// The commit hash that had no mapping row.
        git_hash: String,
    },

    /// `scheme: None` (auto-infer) was requested but the version-bearing rows
    /// carry MORE THAN ONE [`VersionScheme`] — a range cannot span the two
    /// incomparable encodings, and picking one silently would mis-order the
    /// other. Caller must name the scheme explicitly (DL-25 AC2). Lists the
    /// present schemes so the operator sees the choices.
    #[error("ambiguous version scheme: version-bearing rows carry multiple schemes {schemes:?}")]
    AmbiguousScheme {
        /// The distinct schemes present among version-bearing rows, in
        /// first-seen order.
        schemes: Vec<VersionScheme>,
    },

    /// A scheme was requested (explicitly or auto-inferred) but ZERO
    /// version-bearing rows carry it — distinct from [`NoMappings`](Self::NoMappings)
    /// (which is zero version-bearing rows of ANY scheme): here other schemes
    /// may exist, just not the one asked for. Fail-loud rather than an empty
    /// read (DL-25 AC3).
    #[error("no version-bearing mappings recorded for scheme {scheme}")]
    NoMappingsForScheme {
        /// The requested scheme that had no version-bearing rows.
        scheme: VersionScheme,
    },

    /// A [`ReleaseBound`]'s own scheme does not match the query scheme — a
    /// semver bound on a git-ordinal query (or vice versa). Rejected loud rather
    /// than silently reinterpreting the bound's `i64` against the wrong axis
    /// (DL-25 AC5).
    #[error("release bound scheme {bound_scheme} does not match query scheme {query_scheme}")]
    SchemeMismatch {
        /// The scheme the supplied bound was expressed in.
        bound_scheme: VersionScheme,
        /// The scheme the range query resolves against.
        query_scheme: VersionScheme,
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

/// Resolves a release range `[min, max]` (inclusive, either side `None` =
/// unbounded) WITHIN ONE [`VersionScheme`] to [`SnapshotBounds`] by walking
/// `mappings` (DL-25 VD2 — per-scheme resolution).
///
/// `scheme` picks the ONE encoding the range resolves against: only rows whose
/// `version.scheme` matches are folded, so a git-ordinal row can never affect a
/// semver query and vice versa (cross-scheme comparison is structurally
/// impossible — DL-22 F1 mis-order gone). `scheme: None` AUTO-INFERS iff exactly
/// one scheme is present among version-bearing rows; more than one is
/// [`ResolveError::AmbiguousScheme`] (a range cannot span incomparable axes).
///
/// - `lower` = the snapshot of the LOWEST-valued in-scheme mapping whose value
///   `>= min` (first release at/after the floor). `min = None` ⇒ `lower = None`.
/// - `upper` = the snapshot of the HIGHEST-valued in-scheme mapping whose value
///   `<= max` (last release at/before the ceiling). `max = None` ⇒ `upper =
///   None`.
///
/// Each bound is a scheme-tagged [`ReleaseBound`] checked against the resolved
/// `scheme` — a cross-scheme bound is [`ResolveError::SchemeMismatch`], never a
/// silent reinterpretation. Rows with `version: None` (§3.1.2.1) are SKIPPED for
/// version resolution (git-hash only). `mappings` need not be pre-sorted. A
/// fully-open range (`min` and `max` both `None`) has nothing to order: with
/// `scheme: None` it returns unbounded without inspecting `mappings` (no
/// inference needed); with an EXPLICIT `scheme` it STILL validates that scheme
/// is present ([`ResolveError::NoMappingsForScheme`]) so an inert scheme arg is
/// never accepted silently (DL-25 AC3 strict reading — NIT).
///
/// # Errors
/// - [`ResolveError::NoMappings`] — `scheme: None` and NO version-bearing row
///   exists to infer from (a bound was requested).
/// - [`ResolveError::AmbiguousScheme`] — `scheme: None` but >1 scheme present.
/// - [`ResolveError::NoMappingsForScheme`] — the resolved scheme has zero
///   version-bearing rows.
/// - [`ResolveError::SchemeMismatch`] — a bound's scheme ≠ the query scheme.
/// - [`ResolveError::ReleaseOutOfRange`] — `min` exceeds every in-scheme value,
///   or `max` is below every in-scheme value.
/// - [`ResolveError::EmptyWindow`] — BOTH bounds resolve but `lower > upper`
///   (inverted `min > max`, or a gap where the floor snaps past the ceiling).
pub fn resolve_version_range(
    mappings: &[SnapshotVersion],
    scheme: Option<VersionScheme>,
    min: Option<ReleaseBound>,
    max: Option<ReleaseBound>,
) -> Result<SnapshotBounds, ResolveError> {
    // Fully-open range: nothing to order. With scheme: None there is nothing to
    // infer, so return unbounded without inspecting rows. With an EXPLICIT
    // scheme, still validate presence (AC3 strict): a fully-open query naming a
    // scheme with zero version-bearing rows is a caller/state bug, surfaced as
    // NoMappingsForScheme, never a silently-accepted inert scheme arg.
    if min.is_none() && max.is_none() {
        if let Some(requested) = scheme
            && !scheme_present(mappings, requested)
        {
            return Err(ResolveError::NoMappingsForScheme { scheme: requested });
        }
        return Ok(SnapshotBounds {
            lower: None,
            upper: None,
        });
    }
    let scheme = resolve_scheme(mappings, scheme)?;
    let lower = match min {
        None => None,
        Some(min) => Some(resolve_release_bound(mappings, scheme, min, Bound::Lower)?),
    };
    let upper = match max {
        None => None,
        Some(max) => Some(resolve_release_bound(mappings, scheme, max, Bound::Upper)?),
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

/// Determines the ONE [`VersionScheme`] a range resolves against.
///
/// `requested: Some(s)` is taken verbatim — per-scheme presence is enforced
/// downstream ([`ResolveError::NoMappingsForScheme`]) so an explicit scheme with
/// zero rows stays DISTINCT from the auto-infer no-rows case. `requested: None`
/// AUTO-INFERS from the distinct schemes among version-bearing rows: exactly one
/// ⇒ that one; zero ⇒ [`ResolveError::NoMappings`] (nothing to infer from,
/// preserving the pre-VD2 semantics); more than one ⇒
/// [`ResolveError::AmbiguousScheme`] (incomparable axes, caller must choose).
///
/// # Errors
/// [`ResolveError::NoMappings`] / [`ResolveError::AmbiguousScheme`] per above.
fn resolve_scheme(
    mappings: &[SnapshotVersion],
    requested: Option<VersionScheme>,
) -> Result<VersionScheme, ResolveError> {
    if let Some(s) = requested {
        return Ok(s);
    }
    // Distinct schemes in first-seen order — a small Vec (≤2 variants today)
    // dedups clearer than a set and keeps a deterministic AmbiguousScheme list.
    let mut schemes: Vec<VersionScheme> = Vec::new();
    for m in mappings {
        if let Some(stamp) = m.version
            && !schemes.contains(&stamp.scheme)
        {
            schemes.push(stamp.scheme);
        }
    }
    match schemes.as_slice() {
        [] => Err(ResolveError::NoMappings),
        [one] => Ok(*one),
        _ => Err(ResolveError::AmbiguousScheme { schemes }),
    }
}

/// Folds `mappings`' IN-SCHEME version-bearing rows to the boundary snapshot for
/// one release `bound`, resolving by VERSION order (these are release-range
/// queries, F3): `Lower` = the snapshot of the row with the SMALLEST `value`
/// among `value >= target` (the first release at/after the floor); `Upper` =
/// the snapshot of the row with the LARGEST `value` among `value <= target`
/// (the last release at/before the ceiling). The chosen row's OWN snapshot is
/// returned — never a min/max fold over the snapshot axis, which would diverge
/// from the version axis on a NON-MONOTONIC version↔snapshot mapping (e.g. a
/// re-tagged release recorded at a later ingest).
///
/// Rows whose `version.scheme` differs from `scheme` are SKIPPED entirely: a
/// git-ordinal row cannot order against a semver query, so cross-scheme rows are
/// invisible here — the structural guarantee that DL-22 F1 cross-scheme
/// mis-ordering cannot recur.
///
/// # Errors
/// - [`ResolveError::SchemeMismatch`] if `target_bound`'s scheme ≠ `scheme`.
/// - [`ResolveError::NoMappingsForScheme`] if no in-scheme version-bearing row
///   exists.
/// - [`ResolveError::ReleaseOutOfRange`] if in-scheme rows exist but none
///   satisfies the bound.
fn resolve_release_bound(
    mappings: &[SnapshotVersion],
    scheme: VersionScheme,
    target_bound: ReleaseBound,
    bound: Bound,
) -> Result<Snapshot, ResolveError> {
    // Scheme-check the bound BEFORE scanning: a cross-scheme bound is malformed
    // regardless of what rows exist, so it fails loud ahead of presence checks.
    let target = target_bound.value_for_scheme(scheme)?;
    let mut any_in_scheme = false;
    // (chosen version, its snapshot) — folded on the VERSION axis, carrying the
    // snapshot of whichever row currently wins.
    let mut chosen: Option<(i64, Snapshot)> = None;

    for m in mappings {
        // Per-scheme filter (VD2): `SnapshotVersion.version` is a scheme-bearing
        // `ReleaseStamp`; only rows in the RESOLVED scheme participate. A raw
        // `value` fold across schemes would order a git ordinal against a packed
        // semver — the DL-22 F1 mis-order. Skipping out-of-scheme rows makes
        // that structurally impossible.
        let Some(stamp) = m.version else {
            continue;
        };
        if stamp.scheme != scheme {
            continue;
        }
        let version = stamp.value;
        any_in_scheme = true;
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

    if !any_in_scheme {
        return Err(ResolveError::NoMappingsForScheme { scheme });
    }
    chosen
        .map(|(_, snapshot)| snapshot)
        .ok_or(ResolveError::ReleaseOutOfRange {
            requested: target,
            scheme,
        })
}

/// Whether any version-bearing row carries `scheme`. Backs the fully-open +
/// EXPLICIT-scheme presence check (AC3): an inert scheme arg must fail loud
/// ([`ResolveError::NoMappingsForScheme`]), never be accepted silently.
fn scheme_present(mappings: &[SnapshotVersion], scheme: VersionScheme) -> bool {
    mappings
        .iter()
        .any(|m| m.version.is_some_and(|stamp| stamp.scheme == scheme))
}

/// The recorded snapshot of the mapping whose `git_hash` equals `git_hash`.
///
/// First-match is UNIQUE-match by construction: the hash->ordinal mapping is
/// INJECTIVE (write-once per hash, DL-82(3)), enforced at every write door
/// ([`hylla_storage::StorageError::DuplicateGitHash`] +
/// [`GddToolError::NoOpSession`](crate::tools::gdd::GddToolError::NoOpSession) on the GDD-commit path), so no two rows can
/// share a hash. A `debug_assert` locks that invariant here — a second match
/// would mean a corrupt/non-injective mapping that first-match would silently
/// mask, so it panics loud in test/dev rather than resolving ambiguously.
///
/// # Errors
/// [`ResolveError::GitHashNotFound`] when no row carries that hash.
fn resolve_git_hash(
    mappings: &[SnapshotVersion],
    git_hash: &str,
) -> Result<Snapshot, ResolveError> {
    debug_assert!(
        mappings
            .iter()
            .filter(|m| m.git_hash.as_deref() == Some(git_hash))
            .count()
            <= 1,
        "non-injective git_hash->snapshot mapping for {git_hash} — write-once invariant violated"
    );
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
    use hylla_model::ReleaseStamp;
    use pretty_assertions::assert_eq;

    use super::*;

    /// A three-release fixture: committed snapshots 1/2/3 carrying releases
    /// v1.0.0 / v1.5.0 / v2.0.0, each with a distinct git hash. One extra
    /// version-less git ingest at snapshot 4 (§3.1.2.1) proves those rows are
    /// skipped for version resolution but usable for hash resolution.
    fn fixture() -> Vec<SnapshotVersion> {
        let row = |snap: i64, ver: Option<(u32, u32, u32)>, hash: &str| SnapshotVersion {
            snapshot: Snapshot::committed(snap).unwrap(),
            version: ver
                .map(|(a, b, c)| ReleaseStamp::semver(Version::from_semver(a, b, c).unwrap())),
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

    /// A semver range bound `ReleaseBound::Semver(v(a,b,c))`.
    fn sem(a: u32, b: u32, c: u32) -> ReleaseBound {
        ReleaseBound::Semver(v(a, b, c))
    }

    /// A git-ordinal range bound `ReleaseBound::Ordinal(n)`.
    fn ord(n: i64) -> ReleaseBound {
        ReleaseBound::Ordinal(n)
    }

    /// Git-ordinal fixture (VD2/VD3): snapshots 10..=13 carrying ordinals
    /// 1/2/5/8 (a GAP at 3/4/6/7) each with a distinct git hash — so an ordinal
    /// version-range and the equivalent git-hash range resolve over the SAME
    /// rows (AC4). Single-scheme (all `GitOrdinal`) so `scheme: None` auto-infers.
    fn ord_fixture() -> Vec<SnapshotVersion> {
        let row = |snap: i64, ordn: i64, hash: &str| SnapshotVersion {
            snapshot: Snapshot::committed(snap).unwrap(),
            version: Some(ReleaseStamp::git_ordinal(ordn)),
            label: None,
            git_hash: Some(hash.to_string()),
        };
        vec![
            row(10, 1, "c1"),
            row(11, 2, "c2"),
            row(12, 5, "c5"),
            row(13, 8, "c8"),
        ]
    }

    /// A MIXED-scheme fixture (first reachable VD3): a semver row (v1.2.3 @
    /// snap 1) AND a git-ordinal row (ordinal 3 @ snap 2). Semver row is FIRST
    /// so `AmbiguousScheme` lists `[SemverBitpack, GitOrdinal]` in first-seen
    /// order. Locks that a per-scheme query touches only its own rows.
    fn mixed_fixture() -> Vec<SnapshotVersion> {
        vec![
            SnapshotVersion {
                snapshot: Snapshot::committed(1).unwrap(),
                version: Some(ReleaseStamp::semver(v(1, 2, 3))),
                label: None,
                git_hash: Some("s1".to_string()),
            },
            SnapshotVersion {
                snapshot: Snapshot::committed(2).unwrap(),
                version: Some(ReleaseStamp::git_ordinal(3)),
                label: None,
                git_hash: Some("o3".to_string()),
            },
        ]
    }

    #[test]
    fn version_range_resolves_both_bounds_to_snapshots() {
        // [v1.5.0, v2.0.0] → lower=snapshot 2, upper=snapshot 3. scheme=None
        // auto-infers SemverBitpack (fixture is single-scheme).
        let bounds =
            resolve_version_range(&fixture(), None, Some(sem(1, 5, 0)), Some(sem(2, 0, 0)))
                .unwrap();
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
        let bounds = resolve_version_range(&fixture(), None, Some(sem(1, 2, 0)), None).unwrap();
        assert_eq!(bounds.lower, Some(Snapshot::committed(2).unwrap()));
        assert_eq!(bounds.upper, None);
    }

    #[test]
    fn version_max_snaps_down_to_last_release_at_or_before() {
        // max v1.9.0 → last release <= it is v1.5.0 @ snap 2.
        let bounds = resolve_version_range(&fixture(), None, None, Some(sem(1, 9, 0))).unwrap();
        assert_eq!(bounds.lower, None);
        assert_eq!(bounds.upper, Some(Snapshot::committed(2).unwrap()));
    }

    #[test]
    fn open_range_is_all_none_bounds() {
        // Fully-open needs no scheme — returns unbounded without inspecting rows.
        let bounds = resolve_version_range(&fixture(), None, None, None).unwrap();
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
        let err = resolve_version_range(&fixture(), None, Some(sem(3, 0, 0)), None).unwrap_err();
        assert_eq!(
            err,
            ResolveError::ReleaseOutOfRange {
                requested: v(3, 0, 0).value(),
                scheme: VersionScheme::SemverBitpack,
            }
        );
    }

    #[test]
    fn version_max_below_all_releases_is_typed_out_of_range() {
        let err = resolve_version_range(&fixture(), None, None, Some(sem(0, 1, 0))).unwrap_err();
        assert_eq!(
            err,
            ResolveError::ReleaseOutOfRange {
                requested: v(0, 1, 0).value(),
                scheme: VersionScheme::SemverBitpack,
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
        // scheme=None + zero version-bearing rows ⇒ nothing to infer ⇒ NoMappings
        // (NOT NoMappingsForScheme — no scheme was requested).
        let err = resolve_version_range(&only_gitless, None, Some(sem(1, 0, 0)), None).unwrap_err();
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
        let err = resolve_version_range(&fixture(), None, Some(sem(2, 0, 0)), Some(sem(1, 0, 0)))
            .unwrap_err();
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
        let err = resolve_version_range(&fixture(), None, Some(sem(1, 2, 0)), Some(sem(1, 3, 0)))
            .unwrap_err();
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
                version: Some(ReleaseStamp::semver(v(2, 0, 0))),
                label: None,
                git_hash: Some("aaa".to_string()),
            },
            SnapshotVersion {
                snapshot: Snapshot::committed(2).unwrap(),
                version: Some(ReleaseStamp::semver(v(1, 0, 0))),
                label: None,
                git_hash: Some("bbb".to_string()),
            },
        ];
        // Lower floor v1.0.0: both rows satisfy version >= v1.0.0; the SMALLEST
        // version is v1.0.0 @ snap 2 → snap 2 (by-snapshot fold would wrongly
        // give snap 1, the v2.0.0 row).
        let lower = resolve_version_range(&nonmono, None, Some(sem(1, 0, 0)), None).unwrap();
        assert_eq!(lower.lower, Some(Snapshot::committed(2).unwrap()));
        // Upper ceiling v2.0.0: LARGEST version <= it is v2.0.0 @ snap 1 → snap 1
        // (by-snapshot fold would wrongly give snap 2, the v1.0.0 row).
        let upper = resolve_version_range(&nonmono, None, None, Some(sem(2, 0, 0))).unwrap();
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

    /// LEGACY-ROW compat (DL-22 → DL-24): a corpus MIXES explicit-semver rows
    /// with PRE-DL-24 auto-git rows that carry `version: None` + a `git_hash` —
    /// the retired DL-22 F1 `version=NULL` interim. VD3 REVERSED that (new auto-
    /// git ingests now stamp a `GitOrdinal` version, git.rs `build_release_mapping`),
    /// but rows written under the interim persist as null, so the resolver must
    /// still tolerate them: a version-range resolves over ONLY the semver rows;
    /// the null-version legacy rows are excluded — they can neither mis-order the
    /// result nor manufacture a false `EmptyWindow` — while the SAME rows stay
    /// resolvable by git-hash. This locks that forward-compat handling of legacy
    /// null-version rows end-to-end for the two resolvers.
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
                version: Some(ReleaseStamp::semver(v(1, 0, 0))),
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
                version: Some(ReleaseStamp::semver(v(2, 0, 0))),
                label: None,
                git_hash: Some("git4".to_string()),
            },
        ];

        // [v1.0.0, v2.0.0] resolves to the SEMVER rows' snapshots (1 and 3); the
        // interleaved NULL row at snap2 is neither a bound nor a false empty
        // window.
        let bounds =
            resolve_version_range(&mixed, None, Some(sem(1, 0, 0)), Some(sem(2, 0, 0))).unwrap();
        assert_eq!(bounds.lower, Some(Snapshot::committed(1).unwrap()));
        assert_eq!(bounds.upper, Some(Snapshot::committed(3).unwrap()));

        // An open-above floor at v1.5.0 snaps UP to the v2.0.0 row (snap 3),
        // never to the NULL row — the NULL row has no version to satisfy against.
        let floor = resolve_version_range(&mixed, None, Some(sem(1, 5, 0)), None).unwrap();
        assert_eq!(floor.lower, Some(Snapshot::committed(3).unwrap()));

        // The SAME auto-git NULL row is still resolvable by git-hash → its
        // snapshot (hash→snapshot, per resolve_git_hash_range, unbroken).
        let by_hash = resolve_git_hash_range(&mixed, Some("git2"), None).unwrap();
        assert_eq!(by_hash.lower, Some(Snapshot::committed(2).unwrap()));
    }

    /// D5c: a GRAPH-ONLY promote records a `git_hash: None` mapping row (a
    /// mode-2-only session mints no commit). Such a row is INERT to git-hash
    /// resolution: a real hash still resolves to its own row, and NO hash query
    /// (including one that does not exist) can ever match the hashless row —
    /// `as_of git_hash` is unaffected by graph-only version boundaries.
    #[test]
    fn git_hash_resolution_ignores_hashless_graph_only_rows() {
        // committed(2) is a D5c graph-only boundary (version + git_hash both
        // None), sandwiched between two file-backed hashed commits.
        let mixed = vec![
            SnapshotVersion {
                snapshot: Snapshot::committed(1).unwrap(),
                version: None,
                label: None,
                git_hash: Some("filehash1".to_string()),
            },
            SnapshotVersion {
                snapshot: Snapshot::committed(2).unwrap(),
                version: None,
                label: None,
                git_hash: None,
            },
            SnapshotVersion {
                snapshot: Snapshot::committed(3).unwrap(),
                version: None,
                label: None,
                git_hash: Some("filehash3".to_string()),
            },
        ];
        // The hashed rows resolve to their own snapshots — the interleaved
        // hashless row neither shadows nor mis-orders them.
        assert_eq!(
            resolve_git_hash(&mixed, "filehash1").unwrap(),
            Snapshot::committed(1).unwrap()
        );
        assert_eq!(
            resolve_git_hash(&mixed, "filehash3").unwrap(),
            Snapshot::committed(3).unwrap()
        );
        // A hash that matches nothing is GitHashNotFound — the None row is never
        // a spurious match (`git_hash.as_deref() == Some(q)` can't equal a None).
        assert_eq!(
            resolve_git_hash(&mixed, "missing").unwrap_err(),
            ResolveError::GitHashNotFound {
                git_hash: "missing".to_string()
            }
        );
    }

    #[test]
    fn mixed_scheme_semver_query_ignores_ordinal_rows_and_vice_versa() {
        // AC1: over a fixture MIXING ordinal 3 + bitpack v1.2.3, a per-scheme
        // query touches ONLY its own rows — the DL-22 F1 cross-scheme mis-order
        // is structurally impossible.
        // SemverBitpack query: resolves to the semver row (snap 1); the ordinal
        // row cannot mis-order it nor manufacture a false EmptyWindow.
        let sem_bounds = resolve_version_range(
            &mixed_fixture(),
            Some(VersionScheme::SemverBitpack),
            Some(sem(1, 2, 3)),
            Some(sem(1, 2, 3)),
        )
        .unwrap();
        assert_eq!(sem_bounds.lower, Some(Snapshot::committed(1).unwrap()));
        assert_eq!(sem_bounds.upper, Some(Snapshot::committed(1).unwrap()));

        // GitOrdinal query over the SAME fixture: resolves to the ordinal row
        // (snap 2); the semver row is invisible.
        let ord_bounds = resolve_version_range(
            &mixed_fixture(),
            Some(VersionScheme::GitOrdinal),
            Some(ord(3)),
            Some(ord(3)),
        )
        .unwrap();
        assert_eq!(ord_bounds.lower, Some(Snapshot::committed(2).unwrap()));
        assert_eq!(ord_bounds.upper, Some(Snapshot::committed(2).unwrap()));
    }

    #[test]
    fn scheme_none_on_mixed_set_is_typed_ambiguous_listing_schemes() {
        // AC2: auto-infer cannot pick between incomparable axes → AmbiguousScheme
        // listing present schemes in first-seen order (semver row first).
        let err =
            resolve_version_range(&mixed_fixture(), None, Some(sem(1, 2, 3)), None).unwrap_err();
        assert_eq!(
            err,
            ResolveError::AmbiguousScheme {
                schemes: vec![VersionScheme::SemverBitpack, VersionScheme::GitOrdinal],
            }
        );
    }

    #[test]
    fn scheme_none_on_single_scheme_ordinal_set_auto_infers() {
        // AC2: single-scheme set auto-infers (GitOrdinal here) and resolves.
        let bounds =
            resolve_version_range(&ord_fixture(), None, Some(ord(2)), Some(ord(5))).unwrap();
        assert_eq!(bounds.lower, Some(Snapshot::committed(11).unwrap()));
        assert_eq!(bounds.upper, Some(Snapshot::committed(12).unwrap()));
    }

    #[test]
    fn requested_scheme_with_zero_rows_of_it_is_typed_no_mappings_for_scheme() {
        // AC3: GitOrdinal requested against a SEMVER-only fixture → distinct
        // NoMappingsForScheme (NOT NoMappings — semver rows DO exist).
        let err = resolve_version_range(
            &fixture(),
            Some(VersionScheme::GitOrdinal),
            Some(ord(2)),
            None,
        )
        .unwrap_err();
        assert_eq!(
            err,
            ResolveError::NoMappingsForScheme {
                scheme: VersionScheme::GitOrdinal,
            }
        );
    }

    #[test]
    fn ordinal_version_range_equals_git_hash_range_over_same_fixture() {
        // AC4: an ordinal version-range [2,5] resolves to the SAME SnapshotBounds
        // as the equivalent git-hash range over the same rows — ordinals are
        // range-queryable AS versions, consistent with the hash endpoints.
        let by_version = resolve_version_range(
            &ord_fixture(),
            Some(VersionScheme::GitOrdinal),
            Some(ord(2)),
            Some(ord(5)),
        )
        .unwrap();
        let by_hash = resolve_git_hash_range(&ord_fixture(), Some("c2"), Some("c5")).unwrap();
        assert_eq!(by_version, by_hash);
        assert_eq!(by_version.lower, Some(Snapshot::committed(11).unwrap()));
        assert_eq!(by_version.upper, Some(Snapshot::committed(12).unwrap()));
    }

    #[test]
    fn inverted_ordinal_range_is_typed_empty_window() {
        // AC/TESTS: ordinal min 5 > max 2 → lower(snap12) > upper(snap11), an
        // empty intersection surfaced loud (same guard as the semver path).
        let err = resolve_version_range(
            &ord_fixture(),
            Some(VersionScheme::GitOrdinal),
            Some(ord(5)),
            Some(ord(2)),
        )
        .unwrap_err();
        assert_eq!(
            err,
            ResolveError::EmptyWindow {
                lower: Snapshot::committed(12).unwrap().value(),
                upper: Snapshot::committed(11).unwrap().value(),
            }
        );
    }

    #[test]
    fn open_range_with_explicit_absent_scheme_is_typed_no_mappings_for_scheme() {
        // NIT (AC3 strict): a FULLY-OPEN range naming an EXPLICIT scheme with
        // zero version-bearing rows must NOT short-circuit to a silent unbounded
        // Ok — the inert scheme arg fails loud as NoMappingsForScheme. Fixture
        // is semver-only; GitOrdinal has no rows.
        let err = resolve_version_range(&fixture(), Some(VersionScheme::GitOrdinal), None, None)
            .unwrap_err();
        assert_eq!(
            err,
            ResolveError::NoMappingsForScheme {
                scheme: VersionScheme::GitOrdinal,
            }
        );
    }

    #[test]
    fn open_range_with_explicit_present_scheme_resolves_unbounded() {
        // NIT complement: a fully-open range naming an EXPLICIT scheme that IS
        // present resolves to unbounded (presence validated, no bound to order).
        let bounds =
            resolve_version_range(&fixture(), Some(VersionScheme::SemverBitpack), None, None)
                .unwrap();
        assert_eq!(
            bounds,
            SnapshotBounds {
                lower: None,
                upper: None
            }
        );
    }

    #[test]
    fn ordinal_out_of_range_carries_git_ordinal_scheme() {
        // NIT: ReleaseOutOfRange now names the scheme so the raw `requested` i64
        // is unambiguous. Ordinal min 99 exceeds every recorded ordinal (max 8)
        // → out-of-range tagged GitOrdinal, not a bare (semver-ambiguous) i64.
        let err = resolve_version_range(
            &ord_fixture(),
            Some(VersionScheme::GitOrdinal),
            Some(ord(99)),
            None,
        )
        .unwrap_err();
        assert_eq!(
            err,
            ResolveError::ReleaseOutOfRange {
                requested: 99,
                scheme: VersionScheme::GitOrdinal,
            }
        );
    }

    #[test]
    fn semver_bound_on_ordinal_query_is_typed_scheme_mismatch() {
        // AC5: a Semver bound against a GitOrdinal query is rejected loud, never
        // silently reinterpreted as an ordinal `i64`.
        let err = resolve_version_range(
            &ord_fixture(),
            Some(VersionScheme::GitOrdinal),
            Some(sem(1, 0, 0)),
            None,
        )
        .unwrap_err();
        assert_eq!(
            err,
            ResolveError::SchemeMismatch {
                bound_scheme: VersionScheme::SemverBitpack,
                query_scheme: VersionScheme::GitOrdinal,
            }
        );
    }
}
