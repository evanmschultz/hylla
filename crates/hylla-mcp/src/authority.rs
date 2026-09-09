//! Authority binding — the shared wire/domain vocabulary the lagom-pinned
//! per-spawn scope tuple is expressed in (SPEC §3.1.3 `scope_binding.*`,
//! HYLLA.md §1/§14.1).
//!
//! This unit (G14-A) adds the CONTRACT ONLY: the joined [`AuthorityBinding`]
//! that pins one allowed artifact+branch, a concrete snapshot ceiling/base
//! ([`VersionPin`]), an optional fixed [`VersionRange`], and an optional fixed
//! shadow/session identity. Read/write tool schemas + their enforcement land
//! with the G14-B/C handlers — no tool accepts-and-ignores these fields yet.
//!
//! DESIGN (DF-2, `docs/archive/RUST_REWRITE_EVALUATION.md:685,770`): every authority
//! field is EXPLICIT TOP-LEVEL — never `serde(flatten)`, which is unsound with
//! `deny_unknown_fields`. `@LATEST` ([`VersionPin::Latest`]) is a bind-time
//! placeholder that a G14-B minting step resolves to a CONCRETE snapshot; it
//! never stays dynamic past bind.

use hylla_model::{ArtifactRef, ModelError, Snapshot, Version};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::error::McpError;

/// A per-artifact version pin (SPEC §3.1.3 `scope_binding.version_pin`): the
/// single point a bound spawn reads/writes at. Wire name `version_pin` (DF-1).
///
/// Adjacently tagged (`{"kind":..,"value":..}`) so the four incomparable pin
/// encodings never alias on a bare scalar. [`Self::Latest`] (`@LATEST`) is the
/// universal special value resolved to a concrete [`Self::Snapshot`] at bind
/// time — it MUST NOT survive into an enforced read (a dynamic ceiling would
/// defeat the authority pin).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum VersionPin {
    /// A concrete ingest-count snapshot ceiling (the resolved form).
    ///
    /// Carries any packed `i64` — the WORKING-band values are refused at the
    /// session-less read gate ([`crate::authority_gate::resolve_bounded_read`]),
    /// not here, because whether a working overlay is addressable depends on
    /// whether the CALLER holds the session that opened it, which a parse cannot
    /// see.
    Snapshot(Snapshot),
    /// A bit-packed release identity (§3.1.2.1) — resolved to its snapshot at
    /// bind time via the persisted `snapshot_versions` mapping.
    Release(Version),
    /// A git commit hash — resolved to its first-parent ordinal → snapshot at
    /// bind time; the raw hash is provenance only.
    GitHash(String),
    /// `@LATEST` — bind-time placeholder for the pinned artifact+branch HEAD
    /// snapshot; never a durable dynamic value.
    Latest,
}

impl std::str::FromStr for VersionPin {
    type Err = AuthorityParseError;

    /// Parses the CLI/wire spelling of a pin. Formats (fail-loud, one spelling
    /// each, matching the serde wire tags): `@LATEST`, `snapshot:<i64>`,
    /// `release:<major.minor.patch>`, `git_hash:<hash>`. An unknown scheme is a
    /// TYPED reject, never a silent guess — the whole authority model rests on
    /// the pin being exactly what the policy said.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s == "@LATEST" {
            return Ok(Self::Latest);
        }
        let (scheme, value) = s.split_once(':').ok_or_else(|| AuthorityParseError::Pin {
            input: s.to_owned(),
        })?;
        match scheme {
            "snapshot" => value
                .parse::<i64>()
                .map(|n| Self::Snapshot(Snapshot::new(n)))
                .map_err(|_| AuthorityParseError::Pin {
                    input: s.to_owned(),
                }),
            "release" => Version::parse_semver(value)
                .map(Self::Release)
                .map_err(|e| AuthorityParseError::Version {
                    input: value.to_owned(),
                    reason: e.to_string(),
                }),
            "git_hash" if !value.is_empty() => Ok(Self::GitHash(value.to_owned())),
            _ => Err(AuthorityParseError::Pin {
                input: s.to_owned(),
            }),
        }
    }
}

/// A per-artifact version RANGE (SPEC §3.1.3 `scope_binding.version_range`):
/// the optional two-sided window for version-diff reads. Wire name
/// `version_range` (DF-1). Each side is an optional [`VersionPin`] bound
/// (either side `None` = unbounded on that end); both `None` is a fail-loud
/// [`AuthorityParseError::EmptyRange`], never a silently-unbounded window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawVersionRange")]
pub struct VersionRange {
    /// Inclusive lower bound, or `None` for unbounded-below.
    pub lower: Option<VersionPin>,
    /// Inclusive upper bound, or `None` for unbounded-above.
    pub upper: Option<VersionPin>,
}

impl VersionRange {
    /// Builds a range, rejecting the both-unbounded case (a range that pins
    /// nothing is a caller error, not "the whole history").
    ///
    /// # Errors
    /// [`AuthorityParseError::EmptyRange`] when both bounds are `None`.
    pub fn new(
        lower: Option<VersionPin>,
        upper: Option<VersionPin>,
    ) -> Result<Self, AuthorityParseError> {
        if lower.is_none() && upper.is_none() {
            return Err(AuthorityParseError::EmptyRange);
        }
        Ok(Self { lower, upper })
    }
}

/// Deserialization-only shadow of [`VersionRange`]'s wire shape — routes
/// through [`VersionRange::new`] via `TryFrom` so `{}` (both bounds omitted)
/// hits the SAME [`AuthorityParseError::EmptyRange`] guard the constructor
/// enforces, never a silently-unbounded window (the exact hole the
/// [`VersionRange`] docstring rules out). `deny_unknown_fields` closes the
/// stray-field escape hatch too.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVersionRange {
    lower: Option<VersionPin>,
    upper: Option<VersionPin>,
}

impl TryFrom<RawVersionRange> for VersionRange {
    type Error = AuthorityParseError;

    fn try_from(raw: RawVersionRange) -> Result<Self, Self::Error> {
        Self::new(raw.lower, raw.upper)
    }
}

impl std::str::FromStr for VersionRange {
    type Err = AuthorityParseError;

    /// Parses `<lower>..<upper>` where each side is a [`VersionPin`] spelling
    /// and an empty side is unbounded (`a..`, `..b`, `a..b`). Missing `..` is a
    /// typed reject.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (lo, hi) = s
            .split_once("..")
            .ok_or_else(|| AuthorityParseError::Range {
                input: s.to_owned(),
            })?;
        let parse_side = |side: &str| -> Result<Option<VersionPin>, AuthorityParseError> {
            if side.is_empty() {
                Ok(None)
            } else {
                side.parse::<VersionPin>().map(Some)
            }
        };
        Self::new(parse_side(lo)?, parse_side(hi)?)
    }
}

/// A fixed shadow/session identity (SPEC §6.7 shadow discriminator, §6.7.6 GDD
/// session): the working-band identity a [`AuthorityClass::WgS`](crate::registry::AuthorityClass::WgS)
/// spawn is pinned to. The agent cannot forge another id — writes land only in
/// this session's/shadow's band. Both fields optional at the CONTRACT level;
/// the enforcing authority-write gate
/// ([`crate::authority_gate::enforce_write_authority`], G14-C/D4a) requires this
/// identity be PRESENT on a bound WgS write (absent → [`McpError::WriteIdentityRequired`]);
/// which of the two ids a given leg consumes is the leg's concern.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShadowSessionIdentity {
    /// The GDD edit-session id (working-band writes), if pinned.
    pub session_id: Option<String>,
    /// The shadow-workspace id (§6.7 discriminator), if pinned.
    pub shadow_id: Option<String>,
}

impl ShadowSessionIdentity {
    /// HOLLOW = carries NO discriminating id: both `session_id` and `shadow_id`
    /// absent OR blank/whitespace-only. A hollow identity pins nothing —
    /// structurally indistinguishable from an unpinned write — so the
    /// authority-write gate
    /// ([`crate::authority_gate::enforce_write_authority`], D4a) treats it as
    /// ABSENT and refuses ([`crate::error::McpError::WriteIdentityRequired`]).
    /// Non-hollow = at least one id pins a concrete, NON-BLANK session/shadow band
    /// the agent cannot forge. A blank/whitespace id (`Some("")`, `Some("  ")`) is
    /// treated as absent: it cannot discriminate a band, and two blank-id spawns
    /// would otherwise compare EQUAL and share a band — so it must FAIL the
    /// presence gate, never silently satisfy it (validate-at-bind reject).
    /// Single-sourced HERE so the gate never re-derives the predicate.
    pub fn is_hollow(&self) -> bool {
        let blank = |v: &Option<String>| v.as_deref().is_none_or(|s| s.trim().is_empty());
        blank(&self.session_id) && blank(&self.shadow_id)
    }
}

/// The joined AUTHORITY binding a lagom policy pins onto a spawn: ONE allowed
/// artifact+branch, its concrete snapshot ceiling/base, an optional fixed
/// range, and an optional fixed shadow/session identity. Carried as the
/// optional `authority` field of [`crate::scope::ScopeBinding`] — present iff
/// the spawn is bound (unbound/manual serving leaves it `None`).
///
/// Atomic by construction: [`Self::from_optional_parts`] is the ONLY builder
/// from loose optional inputs, and it accepts all-required-or-none — a partial
/// tuple fails LOUD before it can reach storage/server startup (AC5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorityBinding {
    /// The single artifact+branch this spawn may touch (required identity key).
    pub artifact: ArtifactRef,
    /// The snapshot ceiling/base — resolved concrete post-bind (§3.1.3).
    pub version_pin: VersionPin,
    /// Optional fixed version window for diff reads.
    pub version_range: Option<VersionRange>,
    /// Optional fixed shadow/session identity for GDD working-band writes.
    pub identity: Option<ShadowSessionIdentity>,
}

impl AuthorityBinding {
    /// Assembles a binding from LOOSE optional parts ATOMICALLY (AC5): the three
    /// identity/pin fields (`artifact_id`, `branch`, `version_pin`) are
    /// all-or-nothing.
    ///
    /// - all three `None` → `Ok(None)` (unbound / manual unrestricted serving);
    /// - all three `Some` → `Ok(Some(binding))` (artifact validated non-empty);
    /// - any partial subset → [`McpError::AuthorityMissing`] naming the gap.
    ///
    /// A `version_range` or `identity` supplied without the full required tuple
    /// is itself a partial tuple → fail-loud (a range/identity with no artifact
    /// to pin is meaningless).
    ///
    /// # Errors
    /// [`McpError::AuthorityMissing`] on any partial tuple; the ModelError from
    /// [`ArtifactRef::new`] (empty id/branch) is surfaced as `AuthorityMissing`.
    pub fn from_optional_parts(
        artifact_id: Option<String>,
        branch: Option<String>,
        version_pin: Option<VersionPin>,
        version_range: Option<VersionRange>,
        identity: Option<ShadowSessionIdentity>,
    ) -> Result<Option<Self>, McpError> {
        let present = [
            artifact_id.is_some(),
            branch.is_some(),
            version_pin.is_some(),
        ];
        let count = present.iter().filter(|p| **p).count();
        let extras = version_range.is_some() || identity.is_some();

        if count == 0 && !extras {
            return Ok(None);
        }
        if count != 3 {
            return Err(McpError::AuthorityMissing {
                detail: missing_detail(&present, extras),
            });
        }
        // `VersionRange`'s fields are pub (so callers can pattern-match), which
        // means the both-`None` state that `VersionRange::new`/the serde
        // boundary reject is STILL constructible via a struct literal — close
        // that path here too, or the authority tuple could carry a
        // silently-unbounded range.
        if let Some(range) = &version_range
            && range.lower.is_none()
            && range.upper.is_none()
        {
            return Err(McpError::AuthorityMissing {
                detail: AuthorityParseError::EmptyRange.to_string(),
            });
        }
        let artifact = ArtifactRef::new(
            artifact_id.expect("count==3 guarantees Some"),
            branch.expect("count==3 guarantees Some"),
        )
        .map_err(|e: ModelError| McpError::AuthorityMissing {
            detail: e.to_string(),
        })?;
        Ok(Some(Self {
            artifact,
            version_pin: version_pin.expect("count==3 guarantees Some"),
            version_range,
            identity,
        }))
    }
}

/// Names exactly which required fields are missing in a partial authority tuple
/// — a precise fail-loud message, never a generic "invalid".
fn missing_detail(present: &[bool; 3], extras: bool) -> String {
    let labels = ["artifact_id", "branch", "version_pin"];
    let missing: Vec<&str> = labels
        .iter()
        .zip(present)
        .filter(|(_, p)| !**p)
        .map(|(l, _)| *l)
        .collect();
    let base = format!("partial authority tuple: missing {}", missing.join(", "));
    if extras {
        format!("{base} (version_range/identity require the full required tuple)")
    } else {
        base
    }
}

/// Typed parse failures for the authority wire spellings — never a stringly
/// error an caller substring-matches.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum AuthorityParseError {
    /// A `version_pin` spelling was neither `@LATEST` nor a known
    /// `scheme:value` (snapshot/release/git_hash).
    #[error(
        "invalid version_pin `{input}`: expected @LATEST | snapshot:<i64> | release:<x.y.z> | git_hash:<hash>"
    )]
    Pin {
        /// The offending raw spelling.
        input: String,
    },
    /// A `version:` pin's semver body failed to parse.
    #[error("invalid version_pin semver `{input}`: {reason}")]
    Version {
        /// The offending semver body.
        input: String,
        /// The underlying semver-parse reason.
        reason: String,
    },
    /// A `version_range` spelling lacked the `..` separator.
    #[error("invalid version_range `{input}`: expected <lower>..<upper>")]
    Range {
        /// The offending raw spelling.
        input: String,
    },
    /// Both range bounds were empty — a range that pins nothing.
    #[error("invalid version_range: both bounds empty")]
    EmptyRange,
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn version_pin_parses_all_four_schemes() {
        assert_eq!("@LATEST".parse::<VersionPin>().unwrap(), VersionPin::Latest);
        assert_eq!(
            "snapshot:42".parse::<VersionPin>().unwrap(),
            VersionPin::Snapshot(Snapshot::new(42))
        );
        assert_eq!(
            "release:1.2.3".parse::<VersionPin>().unwrap(),
            VersionPin::Release(Version::parse_semver("1.2.3").unwrap())
        );
        assert_eq!(
            "git_hash:abc123".parse::<VersionPin>().unwrap(),
            VersionPin::GitHash("abc123".into())
        );
    }

    #[test]
    fn version_pin_rejects_unknown_and_empty_git() {
        assert_eq!(
            "wat".parse::<VersionPin>().unwrap_err(),
            AuthorityParseError::Pin {
                input: "wat".into()
            }
        );
        assert!(matches!(
            "git_hash:".parse::<VersionPin>().unwrap_err(),
            AuthorityParseError::Pin { .. }
        ));
        assert!(matches!(
            "release:1.2".parse::<VersionPin>().unwrap_err(),
            AuthorityParseError::Version { .. }
        ));
    }

    #[test]
    fn version_pin_round_trips_through_json_adjacently_tagged() {
        for pin in [
            VersionPin::Snapshot(Snapshot::new(7)),
            VersionPin::Release(Version::parse_semver("2.0.0").unwrap()),
            VersionPin::GitHash("deadbeef".into()),
            VersionPin::Latest,
        ] {
            let json = serde_json::to_string(&pin).unwrap();
            let back: VersionPin = serde_json::from_str(&json).unwrap();
            assert_eq!(pin, back);
        }
    }

    #[test]
    fn version_range_parses_both_open_and_closed() {
        let closed: VersionRange = "snapshot:1..snapshot:9".parse().unwrap();
        assert_eq!(
            closed,
            VersionRange {
                lower: Some(VersionPin::Snapshot(Snapshot::new(1))),
                upper: Some(VersionPin::Snapshot(Snapshot::new(9))),
            }
        );
        let open_lower: VersionRange = "..snapshot:9".parse().unwrap();
        assert_eq!(open_lower.lower, None);
        assert!(open_lower.upper.is_some());
    }

    #[test]
    fn version_range_rejects_empty_and_missing_separator() {
        assert_eq!(
            "..".parse::<VersionRange>().unwrap_err(),
            AuthorityParseError::EmptyRange
        );
        assert!(matches!(
            "snapshot:1".parse::<VersionRange>().unwrap_err(),
            AuthorityParseError::Range { .. }
        ));
        assert_eq!(
            VersionRange::new(None, None).unwrap_err(),
            AuthorityParseError::EmptyRange
        );
    }

    #[test]
    fn version_range_deserialize_rejects_both_bounds_empty() {
        let err = serde_json::from_str::<VersionRange>("{}").unwrap_err();
        assert!(
            err.to_string().contains("EmptyRange") || err.to_string().contains("both bounds empty"),
            "error names the empty-range guard: {err}"
        );
    }

    #[test]
    fn version_range_deserialize_round_trips_one_bound() {
        let range = VersionRange::new(Some(VersionPin::Snapshot(Snapshot::new(3))), None).unwrap();
        let json = serde_json::to_string(&range).unwrap();
        let back: VersionRange = serde_json::from_str(&json).unwrap();
        assert_eq!(range, back);
    }

    #[test]
    fn version_range_deserialize_rejects_unknown_field() {
        let err = serde_json::from_str::<VersionRange>(r#"{"lower":null,"upper":null,"extra":1}"#)
            .unwrap_err();
        assert!(
            err.to_string().contains("extra") || err.to_string().contains("unknown field"),
            "error names the unknown field: {err}"
        );
    }

    #[test]
    fn from_optional_parts_range_cannot_smuggle_unvalidated_range() {
        // `VersionRange`'s fields are pub, so a struct literal can still build
        // the both-`None` state `VersionRange::new` forbids, bypassing that
        // constructor entirely. `from_optional_parts` MUST re-validate rather
        // than trust the passed-in range.
        let bad = VersionRange {
            lower: None,
            upper: None,
        };
        let err = AuthorityBinding::from_optional_parts(
            Some("github.com/me/foo".into()),
            Some("main".into()),
            Some(VersionPin::Latest),
            Some(bad),
            None,
        )
        .unwrap_err();
        match err {
            McpError::AuthorityMissing { detail } => {
                assert!(
                    detail.contains("both bounds empty"),
                    "detail names the empty-range guard: {detail}"
                );
            }
            other => panic!("expected AuthorityMissing, got {other:?}"),
        }
    }

    #[test]
    fn from_optional_parts_all_none_is_unbound() {
        let got = AuthorityBinding::from_optional_parts(None, None, None, None, None).unwrap();
        assert_eq!(got, None);
    }

    #[test]
    fn from_optional_parts_full_tuple_binds() {
        let got = AuthorityBinding::from_optional_parts(
            Some("github.com/me/foo".into()),
            Some("main".into()),
            Some(VersionPin::Latest),
            None,
            None,
        )
        .unwrap()
        .expect("full tuple binds");
        assert_eq!(got.artifact.artifact_id.as_str(), "github.com/me/foo");
        assert_eq!(got.artifact.branch.as_str(), "main");
        assert_eq!(got.version_pin, VersionPin::Latest);
    }

    #[test]
    fn from_optional_parts_partial_tuple_fails_loud_naming_the_gap() {
        let err = AuthorityBinding::from_optional_parts(
            Some("github.com/me/foo".into()),
            None,
            None,
            None,
            None,
        )
        .unwrap_err();
        match err {
            McpError::AuthorityMissing { detail } => {
                assert!(detail.contains("branch"), "detail names branch: {detail}");
                assert!(
                    detail.contains("version_pin"),
                    "detail names version_pin: {detail}"
                );
            }
            other => panic!("expected AuthorityMissing, got {other:?}"),
        }
    }

    #[test]
    fn from_optional_parts_range_without_tuple_is_partial() {
        let err = AuthorityBinding::from_optional_parts(
            None,
            None,
            None,
            Some(VersionRange::new(Some(VersionPin::Latest), None).unwrap()),
            None,
        )
        .unwrap_err();
        assert!(matches!(err, McpError::AuthorityMissing { .. }));
    }

    #[test]
    fn from_optional_parts_empty_artifact_id_fails_loud() {
        let err = AuthorityBinding::from_optional_parts(
            Some(String::new()),
            Some("main".into()),
            Some(VersionPin::Latest),
            None,
            None,
        )
        .unwrap_err();
        assert!(matches!(err, McpError::AuthorityMissing { .. }));
    }
}
