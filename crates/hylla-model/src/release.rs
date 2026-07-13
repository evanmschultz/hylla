//! Release identity: [`Version`] = a bit-packed semver `(major, minor, patch)`
//! whose raw `i64` sort order IS release order, plus [`VersionInfo`] pairing it
//! with a human/prerelease [`label`](VersionInfo::label) that is CARRIED ONLY,
//! never packed.
//!
//! Distinct axis from [`crate::Snapshot`] (SPEC §3.1.2 / §3.1.2.1): a snapshot =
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
//! is kept out of the packed value entirely — it rides on `VersionInfo::label`.

use serde::{Deserialize, Serialize};

use crate::ModelError;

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

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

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
}
