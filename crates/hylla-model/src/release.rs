//! Release identity: [`Version`] = a bit-packed semver `(major, minor, patch)`
//! whose raw `i64` sort order IS release order, plus [`VersionInfo`] pairing it
//! with a human/prerelease [`label`](VersionInfo::label) that is CARRIED ONLY,
//! never packed.
//!
//! Distinct axis from [`crate::Snapshot`]: a snapshot =
//! the monotonic ingest/edit clock (internal ordering), a `Version` = the
//! project's DECLARED release identity (`v1.2.3`) recorded alongside a snapshot
//! in the `snapshot_versions` mapping (V1d) so time-travel deps-context can
//! answer "which dependency versions did release 1.2.3 actually ship". The two
//! never share a value; this module owns only the release axis.
//!
//! # Packed encoding
//! Three 21-bit fields in one `i64`: `major << 42 | minor << 21 | patch`. 21
//! bits ⇒ each component ∈ `0..2^21` (`0..2_097_152`); the top field peaks at
//! `(2^21-1) << 42 = i64::MAX - (2^42 - 1)`, so a packed version is ALWAYS
//! non-negative and never overflows `i64`, and lexicographic `(major,minor,
//! patch)` precedence collapses onto plain `i64` `Ord` — no hand-rolled
//! comparator. A component `>= 2^21` is a FAIL-LOUD [`ModelError::SemverOverflow`]
//! (never truncated/wrapped): 2^21 minor+patch headroom exceeds any real semver,
//! and silently masking would alias distinct releases onto one packed value.
//! Prerelease/build metadata (`-rc.1`, `+build`) has no numeric release order and
//! is kept out of the packed value entirely. [`ReleaseName`] parses a whole name
//! into the number, a [`ReleaseRank`] (whether a pre-release tail is present),
//! the tail text and the build part; the rank orders a tail below its release
//! on the version axis ([`crate::axes::VersionPoint`]), and the tail text is
//! what a read matches by [`crate::axes::TailRule`]. [`VersionInfo::label`]
//! carries the display label beside a [`Version`].

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::ModelError;
use crate::axes::VersionPoint;

/// Which semver component overflowed the 21-bit field — typed so callers branch
/// on the variant, never parse [`ModelError::SemverOverflow`]'s `Display` text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SemverComponent {
    /// `major` (packed at bit 42).
    Major,
    /// `minor` (packed at bit 21).
    Minor,
    /// `patch` (packed at bit 0).
    Patch,
}

/// Why a release-version STRING failed to parse into a [`Version`] — the
/// string-shape failures that [`Version::from_semver`]'s purely-numeric API
/// cannot itself express (arity, non-numeric text). Typed so every ingest
/// surface (CLI/MCP/fe-api) branches on the variant, never on `Display` text.
///
/// Exists so the ONE semver→identity encoding is truly single-sourced
/// ([`Version::parse_semver`]): before it, each surface parsed its own way and
/// the raw-`i64` surfaces (MCP/fe-api) wrote UN-packed values into the shared
/// `snapshot_versions.version` column, mis-ordering the V4 range resolver.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum SemverParseError {
    /// Not exactly three dot-separated components — a two-part `1.2`, an empty
    /// string, or a prerelease/build tail (`1.2.3-rc.1`). The tail rides a
    /// separate label column, so it is a loud reject here, never truncated onto
    /// a lossy `major.minor.patch`.
    #[error(
        "release version must be `major.minor.patch` (got {input:?}); \
         put any prerelease/build tail in a separate label"
    )]
    Shape {
        /// The offending input, quoted for the operator.
        input: String,
    },
    /// A component was not a canonical bare unsigned decimal: empty,
    /// non-numeric, signed (`+1`/`-1`), whitespace-padded (`3 `), carrying a
    /// redundant leading zero (`01`), or numerically `> u32::MAX`. A lone `0` is
    /// canonical and accepted. Rejected loudly because `u32::FromStr` leniently
    /// eats a leading `+`/zeros, so two spellings of one release would otherwise
    /// collide on a single packed value.
    #[error("release version {component} component {value:?} is not a canonical u32")]
    Component {
        /// Which of `major`/`minor`/`patch` failed.
        component: &'static str,
        /// The raw component text.
        value: String,
    },
    /// A component parsed as `u32` but `>= 2^21` — the packed-field overflow
    /// from [`Version::from_semver`], carried transparently so callers keep the
    /// typed [`SemverComponent`].
    #[error(transparent)]
    Overflow(#[from] ModelError),
}

/// A bit-packed release identity whose raw `i64` [`value`](Version::value) sorts
/// in release order (`major` dominates `minor` dominates `patch`).
///
/// Wire format = bare `i64` newtype (serde-transparent): the packed integer is
/// what persists in the `snapshot_versions.version` column, so serialization
/// must stay a plain integer, not an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Version(i64);

impl Version {
    /// Bits per semver component. 21 ⇒ three components fit in the 63 usable
    /// bits of a positive `i64` (`3 * 21 = 63`) with the sign bit clear.
    pub const COMPONENT_BITS: u32 = 21;

    /// One past the largest representable component (`2^21 = 2_097_152`); a
    /// component `>= MAX_COMPONENT` is a typed overflow, never truncated.
    pub const MAX_COMPONENT: u32 = 1 << Self::COMPONENT_BITS;

    /// Low-21-bit mask for decomposing a packed value back into components.
    const FIELD_MASK: i64 = (1 << Self::COMPONENT_BITS) - 1;

    /// Packs `(major, minor, patch)` into the release-ordered `i64`. Each
    /// component MUST be `< 2^21` — fail-loud on the first that isn't rather
    /// than masking, since truncation would alias distinct releases.
    ///
    /// # Errors
    /// [`ModelError::SemverOverflow`] carrying the offending
    /// [`SemverComponent`] + its value when any component `>= 2^21`
    /// ([`Version::MAX_COMPONENT`]). Checked major→minor→patch; the first
    /// out-of-range component is reported.
    pub fn from_semver(major: u32, minor: u32, patch: u32) -> Result<Self, ModelError> {
        for (component, value) in [
            (SemverComponent::Major, major),
            (SemverComponent::Minor, minor),
            (SemverComponent::Patch, patch),
        ] {
            if value >= Self::MAX_COMPONENT {
                return Err(ModelError::SemverOverflow { component, value });
            }
        }
        let packed = (i64::from(major) << (2 * Self::COMPONENT_BITS))
            | (i64::from(minor) << Self::COMPONENT_BITS)
            | i64::from(patch);
        Ok(Self(packed))
    }

    /// Parses a bare `major.minor.patch` release STRING into the bit-packed
    /// identity — the ONE semver→`Version` encoding every ingest surface shares
    /// (CLI `--release-version`, MCP `hylla_ingest`, fe-api `ingest_start`) so a
    /// single `snapshot_versions.version` column never mixes encodings. Mixing
    /// (raw caller `i64` vs bit-pack) mis-orders the V4 snapshot↔version range
    /// resolver; routing every surface through here makes the column one
    /// encoding by construction.
    ///
    /// Fail-loud: exactly three dot-separated CANONICAL `u32` components, each
    /// `< 2^21`. "Canonical" = bare unsigned decimal only — no sign, no
    /// whitespace, no redundant leading zero (`01`) — so one release has exactly
    /// one spelling and cannot alias another on the packed value; anything else
    /// is [`SemverParseError::Component`] (`u32::FromStr` would otherwise eat a
    /// leading `+`/zeros silently). A prerelease/build tail (`1.2.3-rc.1`) is a
    /// loud [`SemverParseError::Shape`] (four+ split parts), never silently
    /// dropped — the tail has no numeric release order and belongs on a separate
    /// label.
    ///
    /// # Errors
    /// [`SemverParseError::Shape`] (wrong component count),
    /// [`SemverParseError::Component`] (a component is not a `u32`), or
    /// [`SemverParseError::Overflow`] (a component `>= 2^21`, from
    /// [`Version::from_semver`]).
    pub fn parse_semver(input: &str) -> Result<Self, SemverParseError> {
        let parts: Vec<&str> = input.split('.').collect();
        let [major, minor, patch] = parts.as_slice() else {
            return Err(SemverParseError::Shape {
                input: input.to_owned(),
            });
        };
        let component = |component: &'static str, raw: &str| -> Result<u32, SemverParseError> {
            let err = || SemverParseError::Component {
                component,
                value: raw.to_owned(),
            };
            // Canonical bare unsigned decimal ONLY: non-empty, all ASCII digits
            // (rejects sign/whitespace/non-numeric), and no redundant leading
            // zero (lone "0" is fine). `u32::FromStr` leniently accepts a leading
            // '+' and leading zeros ("+1"/"01" both → 1), which would let two
            // spellings of one release map to the same packed value — guard here.
            let canonical = !raw.is_empty()
                && raw.bytes().all(|b| b.is_ascii_digit())
                && (raw.len() == 1 || raw.as_bytes()[0] != b'0');
            if !canonical {
                return Err(err());
            }
            // Still parse: canonical digits can exceed u32::MAX (loud Component).
            raw.parse::<u32>().map_err(|_| err())
        };
        Ok(Self::from_semver(
            component("major", major)?,
            component("minor", minor)?,
            component("patch", patch)?,
        )?)
    }

    /// Wraps a raw packed value read back from storage (`snapshot_versions.
    /// version` column). The value is trusted to have been produced by
    /// [`Version::from_semver`]; no re-validation (round-trip invariant owned
    /// by the write path).
    pub fn from_raw(value: i64) -> Self {
        Self(value)
    }

    /// The raw packed `i64` (release-ordered; the persisted column value).
    pub fn value(self) -> i64 {
        self.0
    }

    /// Unpacks the three semver components `(major, minor, patch)` — the exact
    /// inverse of [`Version::from_semver`], for display reconstruction and
    /// round-trip assertions.
    pub fn components(self) -> (u32, u32, u32) {
        let major = (self.0 >> (2 * Self::COMPONENT_BITS)) & Self::FIELD_MASK;
        let minor = (self.0 >> Self::COMPONENT_BITS) & Self::FIELD_MASK;
        let patch = self.0 & Self::FIELD_MASK;
        (major as u32, minor as u32, patch as u32)
    }
}

/// A [`Version`] paired with its optional display/prerelease [`label`](Self::label).
///
/// The packed `version` carries release ORDER; `label` carries the textual tail
/// (`-rc.1`, `+build.7`, or a full display string) that has no numeric ordering
/// and therefore MUST NOT influence the packed value. Two `VersionInfo` with the
/// same `version` but different labels are the same release position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionInfo {
    /// The release-ordered packed identity.
    pub version: Version,
    /// Prerelease/build/display tail, order-neutral; `None` when the release is
    /// a plain `major.minor.patch`.
    pub label: Option<String>,
}

impl VersionInfo {
    /// Pairs a `version` with an optional `label`.
    pub fn new(version: Version, label: Option<String>) -> Self {
        Self { version, label }
    }
}

/// Which encoding a persisted release-identity `i64` uses.
///
/// The shared `snapshot_versions.version` column holds TWO incomparable i64
/// encodings — bit-packed semver ([`VersionScheme::SemverBitpack`], huge i64)
/// and git first-parent ordinals ([`VersionScheme::GitOrdinal`], small dense
/// i64). Without a discriminator a range query would order an ordinal `3` below
/// EVERY packed semver, mis-ordering V4's resolver. This tag makes the column
/// homogeneous PER SCHEME so range resolution stays WITHIN one scheme, never
/// across — superseding the `version=NULL` interim by making ordinals
/// range-queryable AS versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionScheme {
    /// [`Version`]'s `major<<42|minor<<21|patch` packing — the raw `i64` sorts
    /// in semver release order.
    SemverBitpack,
    /// A git first-parent ordinal per `(artifact, branch)` — a small dense i64
    /// sorting in commit order, NEVER comparable against a `SemverBitpack`
    /// value (VD3 records these; VD1 lands the discriminator).
    GitOrdinal,
}

impl VersionScheme {
    /// The stable TEXT token persisted in `snapshot_versions.scheme` AND the
    /// serde wire name — single-sourced here so the DB column and JSON never
    /// diverge, and so the [`FromStr`](std::str::FromStr) impl round-trips it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SemverBitpack => "semver_bitpack",
            Self::GitOrdinal => "git_ordinal",
        }
    }
}

impl std::fmt::Display for VersionScheme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for VersionScheme {
    type Err = VersionSchemeParseError;

    /// Parses a stored/wire scheme token FAIL-LOUD: an unrecognized string is a
    /// typed [`VersionSchemeParseError`], NEVER a silent default variant — a
    /// corrupt/forward-incompatible `snapshot_versions.scheme` value must name
    /// itself, not masquerade as `semver_bitpack`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "semver_bitpack" => Ok(Self::SemverBitpack),
            "git_ordinal" => Ok(Self::GitOrdinal),
            other => Err(VersionSchemeParseError {
                value: other.to_owned(),
            }),
        }
    }
}

/// A stored scheme token did not name a known [`VersionScheme`] — typed so a
/// hydration path branches on the variant, never on `Display` text, and so an
/// unknown scheme (corrupt row / a forward scheme this build predates) fails
/// loud rather than defaulting.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown version scheme {value:?} (expected `semver_bitpack` or `git_ordinal`)")]
pub struct VersionSchemeParseError {
    /// The offending token, quoted for the operator.
    pub value: String,
}

/// A release-identity `i64` PAIRED with the [`VersionScheme`] that gives it
/// meaning. Replaces a bare `Option<i64>` release value on the
/// storage mapping so a value can NEVER exist without its scheme — the
/// version-without-scheme state is unrepresentable (fail-loud by construction
/// beats a runtime NULL-pairing invariant). Storage persists `value` opaquely
/// (F12, never interpreted); only V4 resolution decodes it per `scheme`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseStamp {
    /// How to interpret + order [`value`](Self::value).
    pub scheme: VersionScheme,
    /// The raw release-identity integer (packed semver OR git ordinal per
    /// `scheme`) — the persisted `snapshot_versions.version` column value.
    pub value: i64,
}

impl ReleaseStamp {
    /// Stamps a bit-packed [`Version`] as [`VersionScheme::SemverBitpack`] — the
    /// explicit-semver ingest path (CLI/MCP/fe-api).
    #[must_use]
    pub fn semver(version: Version) -> Self {
        Self {
            scheme: VersionScheme::SemverBitpack,
            value: version.value(),
        }
    }

    /// Stamps an ALREADY-packed semver `i64` as [`VersionScheme::SemverBitpack`]
    /// — for callers holding the packed value rather than a [`Version`].
    #[must_use]
    pub fn semver_bitpack(value: i64) -> Self {
        Self {
            scheme: VersionScheme::SemverBitpack,
            value,
        }
    }

    /// Stamps a git first-parent ordinal as [`VersionScheme::GitOrdinal`] (VD3).
    #[must_use]
    pub fn git_ordinal(ordinal: i64) -> Self {
        Self {
            scheme: VersionScheme::GitOrdinal,
            value: ordinal,
        }
    }
}

/// Where a release name sits among the names of its release number: a name
/// with a pre-release tail sorts below the plain release. There is no order
/// between two tails of one number (`1.2.3-rc.1` and `1.2.3-beta` share the
/// rank [`ReleaseRank::Tail`]); a reader tells them apart by the tail text.
///
/// Stored as a small integer beside the release number ([`Self::value`]):
/// `Tail` is 0 and `Release` is 1, so plain integer comparison of the stored
/// value keeps the order, and `(number, rank)` compared as a pair orders the
/// version axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "i64", try_from = "i64")]
pub enum ReleaseRank {
    /// A name with a pre-release tail (`1.2.3-rc.1`, `1.2.3-SNAPSHOT`).
    Tail,
    /// A plain release with no pre-release tail: the top rank of its number.
    Release,
}

impl ReleaseRank {
    /// The stored value of [`ReleaseRank::Tail`].
    pub const TAIL_VALUE: i64 = 0;
    /// The stored value of [`ReleaseRank::Release`].
    pub const RELEASE_VALUE: i64 = 1;

    /// The stored integer: [`Self::TAIL_VALUE`] or [`Self::RELEASE_VALUE`].
    #[must_use]
    pub const fn value(self) -> i64 {
        match self {
            Self::Tail => Self::TAIL_VALUE,
            Self::Release => Self::RELEASE_VALUE,
        }
    }

    /// The rank of a stored integer, or `None` for any other value.
    #[must_use]
    pub const fn from_value(value: i64) -> Option<Self> {
        match value {
            Self::TAIL_VALUE => Some(Self::Tail),
            Self::RELEASE_VALUE => Some(Self::Release),
            _ => None,
        }
    }
}

impl From<ReleaseRank> for i64 {
    fn from(rank: ReleaseRank) -> Self {
        rank.value()
    }
}

impl TryFrom<i64> for ReleaseRank {
    type Error = ReleaseRankValueError;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        Self::from_value(value).ok_or(ReleaseRankValueError { value })
    }
}

/// A stored rank integer that names no [`ReleaseRank`]. Refused rather than
/// read as a guess, so a corrupt value names itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("unknown release rank {value} (expected 0 for a tail or 1 for a release)")]
pub struct ReleaseRankValueError {
    /// The offending stored value.
    pub value: i64,
}

/// Why a release name failed to parse. Typed so callers branch on the variant.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReleaseNameParseError {
    /// The `x.y.z` part failed.
    #[error(transparent)]
    Core(#[from] SemverParseError),
    /// The pre-release or build tail was empty, or held an empty identifier
    /// or a character other than ASCII letters, digits and `-`.
    #[error("release name {input:?} has an empty or malformed pre-release or build tail")]
    Tail {
        /// The offending input, quoted for the operator.
        input: String,
    },
}

/// A release name `x.y.z[-<tail>][+<build>]`, split into its number, its rank,
/// its tail and its build part.
///
/// The tail is kept whole as text so a reader can leave tails out, take them
/// in, or match one by its text, at the same time as it filters by number.
/// The build part is kept and never orders.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReleaseName {
    version: Version,
    rank: ReleaseRank,
    tail: String,
    build: String,
}

impl ReleaseName {
    /// Parses `x.y.z[-<tail>][+<build>]`. The `x.y.z` part goes through
    /// [`Version::parse_semver`], so the number is the one every surface
    /// stores. The tail is everything after the first `-` up to the first
    /// `+`; the build part is everything after the first `+`. Each must be
    /// one or more dot-separated non-empty identifiers of ASCII letters,
    /// digits and `-`. Any such tail is accepted: no tail word has a meaning
    /// of its own.
    ///
    /// # Errors
    /// [`ReleaseNameParseError::Core`] when `x.y.z` fails and
    /// [`ReleaseNameParseError::Tail`] for an empty or malformed tail or
    /// build part.
    pub fn parse(input: &str) -> Result<Self, ReleaseNameParseError> {
        let (head, build) = match input.split_once('+') {
            Some((head, build)) => (head, Some(build)),
            None => (input, None),
        };
        let (core, tail) = match head.split_once('-') {
            Some((core, tail)) => (core, Some(tail)),
            None => (head, None),
        };
        let version = Version::parse_semver(core)?;
        if [tail, build]
            .into_iter()
            .flatten()
            .any(|part| !is_identifiers(part))
        {
            return Err(ReleaseNameParseError::Tail {
                input: input.to_owned(),
            });
        }
        let rank = if tail.is_some() {
            ReleaseRank::Tail
        } else {
            ReleaseRank::Release
        };
        Ok(Self {
            version,
            rank,
            tail: tail.unwrap_or_default().to_owned(),
            build: build.unwrap_or_default().to_owned(),
        })
    }

    /// The release number of `x.y.z`.
    #[must_use]
    pub const fn version(&self) -> Version {
        self.version
    }

    /// [`ReleaseRank::Tail`] when the name has a pre-release tail, else
    /// [`ReleaseRank::Release`].
    #[must_use]
    pub const fn rank(&self) -> ReleaseRank {
        self.rank
    }

    /// The pre-release tail without its leading `-` (`rc.1`, `SNAPSHOT`),
    /// byte for byte as given; empty for a plain release. Unlike
    /// [`VersionInfo::label`] (`-rc.1`), it has no dash; the stored tail
    /// column holds this form.
    #[must_use]
    pub fn tail(&self) -> &str {
        &self.tail
    }

    /// The build part without its leading `+`; empty when there is none.
    #[must_use]
    pub fn build(&self) -> &str {
        &self.build
    }

    /// The order of two names on the version axis: the number first, the
    /// rank second. Total on `(number, rank)`. Tails are not ordered: two
    /// different tails of one number compare `Equal` here and differ only by
    /// [`Self::tail`]. The build part never orders.
    #[must_use]
    pub fn release_order(&self, other: &Self) -> Ordering {
        self.point().cmp(&other.point())
    }

    /// The point of this name on the version axis.
    #[must_use]
    pub fn point(&self) -> VersionPoint {
        VersionPoint::new(self.version.value(), self.rank)
    }
}

/// True when `part` is one or more dot-separated non-empty identifiers of
/// ASCII letters, digits and `-`.
fn is_identifiers(part: &str) -> bool {
    part.split('.').all(|identifier| {
        !identifier.is_empty()
            && identifier
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn name(input: &str) -> ReleaseName {
        ReleaseName::parse(input).unwrap()
    }

    #[test]
    fn a_tail_sorts_below_its_release_and_above_the_number_below() {
        let chain = ["1.2.2", "1.2.3-anything", "1.2.3", "1.2.4-anything"];
        for pair in chain.windows(2) {
            let (a, b) = (name(pair[0]), name(pair[1]));
            let (sa, sb) = (pair[0], pair[1]);
            assert_eq!(a.release_order(&b), Ordering::Less, "{sa} < {sb}");
            assert_eq!(b.release_order(&a), Ordering::Greater, "{sb} > {sa}");
            assert!(a.point() < b.point(), "{sa} < {sb}");
        }
    }

    #[test]
    fn the_rank_has_two_values_and_release_is_above_tail() {
        assert!(ReleaseRank::Tail < ReleaseRank::Release);
        assert_eq!(ReleaseRank::Tail.value(), 0);
        assert_eq!(ReleaseRank::Release.value(), 1);
        assert!(ReleaseRank::Tail.value() < ReleaseRank::Release.value());
        for rank in [ReleaseRank::Tail, ReleaseRank::Release] {
            assert_eq!(ReleaseRank::from_value(rank.value()), Some(rank));
            let json = serde_json::to_string(&rank).unwrap();
            assert_eq!(json, rank.value().to_string());
            assert_eq!(serde_json::from_str::<ReleaseRank>(&json).unwrap(), rank);
        }
        for value in [-1, 2, i64::MAX] {
            assert_eq!(ReleaseRank::from_value(value), None);
            assert_eq!(
                ReleaseRank::try_from(value),
                Err(ReleaseRankValueError { value })
            );
        }
        assert!(serde_json::from_str::<ReleaseRank>("2").is_err());
        let release = name("1.2.3");
        assert_eq!(release.rank(), ReleaseRank::Release);
        assert_eq!(release.tail(), "");
        assert_eq!(
            release.point(),
            VersionPoint::release(release.version().value())
        );
        assert_eq!(name("1.2.3-rc.1").rank(), ReleaseRank::Tail);
    }

    #[test]
    fn two_tails_of_one_release_are_equal_on_the_axis_and_differ_by_text() {
        let rc = name("1.2.3-rc.1");
        let beta = name("1.2.3-beta");
        assert_eq!(rc.release_order(&beta), Ordering::Equal);
        assert_eq!(beta.release_order(&rc), Ordering::Equal);
        assert_eq!(rc.point(), beta.point());
        assert_ne!(rc.tail(), beta.tail());
        assert_ne!(rc, beta);
    }

    #[test]
    fn the_tail_text_round_trips_byte_for_byte() {
        for (input, tail, build) in [
            ("1.2.3-rc.1", "rc.1", ""),
            ("1.2.3-SNAPSHOT", "SNAPSHOT", ""),
            ("1.2.3-foo", "foo", ""),
            ("1.2.3-RC1", "RC1", ""),
            ("1.2.3-rc.01", "rc.01", ""),
            ("1.2.3-alpha-1+build", "alpha-1", "build"),
            ("1.2.3-x.7.y-z+sha.abc.0", "x.7.y-z", "sha.abc.0"),
        ] {
            let parsed = name(input);
            assert_eq!(parsed.tail(), tail, "{input}");
            assert_eq!(parsed.build(), build, "{input}");
            assert_eq!(parsed.rank(), ReleaseRank::Tail, "{input}");
            let rebuilt = if build.is_empty() {
                format!("1.2.3-{tail}")
            } else {
                format!("1.2.3-{tail}+{build}")
            };
            assert_eq!(rebuilt, input);
        }
    }

    #[test]
    fn build_metadata_is_kept_and_never_orders() {
        let plain = name("1.2.3");
        let built = name("1.2.3+build.7");
        assert_eq!(plain.build(), "");
        assert_eq!(built.build(), "build.7");
        assert_eq!(built.tail(), "");
        assert_eq!(built.rank(), ReleaseRank::Release);
        assert_eq!(plain.release_order(&built), Ordering::Equal);
        assert_eq!(plain.point(), built.point());
        let rc = name("1.2.3-rc.1+sha.abc");
        let rc_other = name("1.2.3-rc.1+sha.def");
        assert_eq!(rc.release_order(&rc_other), Ordering::Equal);
        assert_eq!(rc.tail(), "rc.1");
        assert_eq!(rc.build(), "sha.abc");
    }

    #[test]
    fn malformed_release_names_are_refused() {
        for input in [
            "1.2.3-",
            "1.2.3+",
            "1.2.3-rc..1",
            "1.2.3-.rc",
            "1.2.3-rc.",
            "1.2.3-rc.1+",
            "1.2.3-rc_1",
            "1.2.3+a+b",
            "1.2.3- rc",
            "1.2.3-ré",
        ] {
            let tail = ReleaseNameParseError::Tail {
                input: input.to_owned(),
            };
            assert_eq!(ReleaseName::parse(input), Err(tail), "{input}");
        }
        let shape = SemverParseError::Shape {
            input: "1.2".to_owned(),
        };
        let core = ReleaseNameParseError::Core(shape);
        assert_eq!(ReleaseName::parse("1.2-rc.1"), Err(core));
        assert!(matches!(
            ReleaseName::parse("01.2.3-rc"),
            Err(ReleaseNameParseError::Core(
                SemverParseError::Component { .. }
            ))
        ));
    }

    #[test]
    fn from_semver_packs_expected_bits() {
        // Acceptance: from_semver(1,2,3).value() == (1<<42)|(2<<21)|3.
        assert_eq!(
            Version::from_semver(1, 2, 3).unwrap().value(),
            (1_i64 << 42) | (2_i64 << 21) | 3
        );
        assert_eq!(Version::from_semver(0, 0, 0).unwrap().value(), 0);
    }

    #[test]
    fn components_round_trip_inverts_from_semver() {
        for (ma, mi, pa) in [(0, 0, 0), (1, 2, 3), (2_097_151, 2_097_151, 2_097_151)] {
            let v = Version::from_semver(ma, mi, pa).unwrap();
            assert_eq!(v.components(), (ma, mi, pa));
        }
    }

    #[test]
    fn component_at_2_pow_21_is_typed_overflow_per_field() {
        // Acceptance + boundary: 2^21 == MAX_COMPONENT is the first illegal
        // value; the reported component is the offending one (major checked
        // first).
        assert_eq!(Version::MAX_COMPONENT, 2_097_152);
        assert_eq!(
            Version::from_semver(2_097_152, 0, 0).unwrap_err(),
            ModelError::SemverOverflow {
                component: SemverComponent::Major,
                value: 2_097_152
            }
        );
        assert_eq!(
            Version::from_semver(0, 2_097_152, 0).unwrap_err(),
            ModelError::SemverOverflow {
                component: SemverComponent::Minor,
                value: 2_097_152
            }
        );
        assert_eq!(
            Version::from_semver(0, 0, 2_097_152).unwrap_err(),
            ModelError::SemverOverflow {
                component: SemverComponent::Patch,
                value: 2_097_152
            }
        );
    }

    #[test]
    fn max_component_minus_one_is_legal_boundary() {
        // Falsification: 2^21 - 1 is the largest legal component (off-by-one
        // guard at the boundary). Highest packed value stays positive i64.
        let top = Version::MAX_COMPONENT - 1; // 2_097_151
        let v = Version::from_semver(top, top, top).unwrap();
        assert!(v.value() > 0, "packed version must stay non-negative");
        // All-max components exactly saturate the 63 usable bits: i64::MAX.
        assert_eq!(v.value(), i64::MAX);
    }

    #[test]
    fn ordering_is_release_order() {
        // Acceptance: from_semver(1,10,0) > from_semver(1,9,9).
        assert!(Version::from_semver(1, 10, 0).unwrap() > Version::from_semver(1, 9, 9).unwrap());
        // major dominates minor dominates patch.
        assert!(
            Version::from_semver(2, 0, 0).unwrap() > Version::from_semver(1, 999, 999).unwrap()
        );
        assert!(Version::from_semver(1, 2, 4).unwrap() > Version::from_semver(1, 2, 3).unwrap());
    }

    #[test]
    fn serde_wire_is_bare_i64_newtype() {
        // Acceptance: serde round-trips as i64 (bare integer, not an object).
        let v = Version::from_semver(1, 2, 3).unwrap();
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(json, ((1_i64 << 42) | (2_i64 << 21) | 3).to_string());
        let back: Version = serde_json::from_str(&json).unwrap();
        assert_eq!(back, v);
    }

    #[test]
    fn parse_semver_matches_from_semver_bitpack() {
        // The shared string encoding produces the EXACT packed value the numeric
        // API does — the invariant every ingest surface relies on to keep one
        // encoding per column.
        for (s, ma, mi, pa) in [("0.0.0", 0, 0, 0), ("1.2.3", 1, 2, 3), ("1.10.0", 1, 10, 0)] {
            assert_eq!(
                Version::parse_semver(s).unwrap(),
                Version::from_semver(ma, mi, pa).unwrap()
            );
        }
    }

    #[test]
    fn parse_semver_rejects_wrong_arity_and_prerelease_tail() {
        // A prerelease tail splits to four parts (`1`,`2`,`3-rc`,`1`) ⇒ Shape;
        // a two-part `1.2` ⇒ Shape. Never truncated to a lossy triple.
        assert_eq!(
            Version::parse_semver("1.2.3-rc.1").unwrap_err(),
            SemverParseError::Shape {
                input: "1.2.3-rc.1".to_owned()
            }
        );
        assert_eq!(
            Version::parse_semver("1.2").unwrap_err(),
            SemverParseError::Shape {
                input: "1.2".to_owned()
            }
        );
    }

    #[test]
    fn parse_semver_reports_non_numeric_and_overflow_components() {
        assert_eq!(
            Version::parse_semver("1.x.3").unwrap_err(),
            SemverParseError::Component {
                component: "minor",
                value: "x".to_owned()
            }
        );
        // 2^21 overflows the packed field — carried transparently from from_semver.
        assert_eq!(
            Version::parse_semver("2097152.0.0").unwrap_err(),
            SemverParseError::Overflow(ModelError::SemverOverflow {
                component: SemverComponent::Major,
                value: 2_097_152
            })
        );
    }

    #[test]
    fn parse_semver_rejects_non_canonical_components() {
        // u32::FromStr leniently eats a leading '+' and leading zeros; the
        // canonical guard rejects those plus signs and trailing whitespace, so
        // one release has exactly one spelling → one packed value. Each is a
        // typed Component error carrying the offending raw text (never a lenient
        // accept, never a lossy coercion).
        for (input, component, value) in [
            ("+1.2.3", "major", "+1"),
            ("01.2.3", "major", "01"),
            ("-1.2.3", "major", "-1"),
            ("1.2.3 ", "patch", "3 "),
        ] {
            assert_eq!(
                Version::parse_semver(input).unwrap_err(),
                SemverParseError::Component {
                    component,
                    value: value.to_owned()
                },
                "input {input:?} must typed-reject its {component} component"
            );
        }
        // Canonical lone `0` is NOT a leading-zero violation — accepted, and
        // packs identically to the numeric API.
        assert_eq!(
            Version::parse_semver("0.2.3").unwrap(),
            Version::from_semver(0, 2, 3).unwrap()
        );
    }

    #[test]
    fn from_raw_round_trips_value() {
        let v = Version::from_semver(3, 4, 5).unwrap();
        assert_eq!(Version::from_raw(v.value()), v);
    }

    #[test]
    fn label_does_not_participate_in_packed_value() {
        // Acceptance: no prerelease field participates in the packed value —
        // same version, differing labels ⇒ identical release position.
        let v = Version::from_semver(1, 2, 3).unwrap();
        let plain = VersionInfo::new(v, None);
        let rc = VersionInfo::new(v, Some("-rc.1".to_string()));
        let build = VersionInfo::new(v, Some("+build.7".to_string()));
        assert_eq!(plain.version.value(), rc.version.value());
        assert_eq!(rc.version.value(), build.version.value());
        assert_eq!(plain.version, build.version);
        // The label is carried, not folded into the number.
        assert_ne!(plain, rc);
    }

    #[test]
    fn version_scheme_serde_wire_is_snake_case() {
        // Acceptance 1: serde wire names are snake_case tokens, matching the
        // TEXT persisted in `snapshot_versions.scheme`.
        assert_eq!(
            serde_json::to_string(&VersionScheme::SemverBitpack).unwrap(),
            "\"semver_bitpack\""
        );
        assert_eq!(
            serde_json::to_string(&VersionScheme::GitOrdinal).unwrap(),
            "\"git_ordinal\""
        );
        let back: VersionScheme = serde_json::from_str("\"git_ordinal\"").unwrap();
        assert_eq!(back, VersionScheme::GitOrdinal);
    }

    #[test]
    fn version_scheme_from_str_round_trips_as_str() {
        // as_str is the single source for both wire + storage token; FromStr
        // inverts it exactly.
        for s in [VersionScheme::SemverBitpack, VersionScheme::GitOrdinal] {
            assert_eq!(s.as_str().parse::<VersionScheme>().unwrap(), s);
            assert_eq!(s.to_string(), s.as_str());
        }
    }

    #[test]
    fn version_scheme_from_str_unknown_is_typed_fail_loud() {
        // Acceptance 1: an unknown token is a typed error, NEVER a default
        // variant — a corrupt/forward scheme names itself.
        assert_eq!(
            "calver".parse::<VersionScheme>().unwrap_err(),
            VersionSchemeParseError {
                value: "calver".to_owned()
            }
        );
        assert!("".parse::<VersionScheme>().is_err());
    }

    #[test]
    fn release_stamp_ctors_pin_scheme_and_value() {
        assert_eq!(
            ReleaseStamp::semver(Version::from_semver(1, 2, 3).unwrap()),
            ReleaseStamp {
                scheme: VersionScheme::SemverBitpack,
                value: (1_i64 << 42) | (2_i64 << 21) | 3
            }
        );
        assert_eq!(
            ReleaseStamp::semver_bitpack(42),
            ReleaseStamp {
                scheme: VersionScheme::SemverBitpack,
                value: 42
            }
        );
        assert_eq!(
            ReleaseStamp::git_ordinal(3),
            ReleaseStamp {
                scheme: VersionScheme::GitOrdinal,
                value: 3
            }
        );
    }

    #[test]
    fn release_stamp_serde_round_trips_object() {
        // ReleaseStamp is an object (scheme + value), distinct from Version's
        // bare-i64 wire — the paired discriminator must persist.
        for stamp in [
            ReleaseStamp::semver_bitpack(1_000),
            ReleaseStamp::git_ordinal(7),
        ] {
            let json = serde_json::to_string(&stamp).unwrap();
            let back: ReleaseStamp = serde_json::from_str(&json).unwrap();
            assert_eq!(back, stamp);
        }
    }
}
