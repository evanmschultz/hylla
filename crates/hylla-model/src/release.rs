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
