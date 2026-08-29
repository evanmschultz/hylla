//! `ArtifactRef` — the identity-triple foundation key `(artifact_id, branch)`.
//!
//! Every node/edge/query in Hylla is scoped to an artifact (or the corpus,
//! see [`crate::scope::Scope`]). The Go MVP's `ArtifactRef` allowed an empty
//! `Branch` to mean "any branch" in some call sites and "the zero value" in
//! others — a stringly ambiguity that produced `ErrArtifactNotFound` vs.
//! `(zero-value, nil)` bugs. Here both fields are validated non-empty at
//! construction so the type itself rules out the ambiguous state.

use std::fmt;

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

use crate::ModelError;

/// The `(artifact_id, branch)` identity-triple foundation key.
///
/// `artifact_id` is typically a repo/paper/dataset identifier (e.g.
/// `github.com/me/foo`); `branch` is part of the key, never a wildcard —
/// missing-artifact lookups must return a typed not-found error, never a
/// silent zero-value (SPEC identity-triple round-trip contract).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ArtifactRef {
    /// Stable identifier for the artifact (repo URL, DOI, dataset slug, ...).
    pub artifact_id: SmolStr,
    /// The branch/edition/revision line this ref pins to. Never empty —
    /// required as part of the foundation key, not an optional filter.
    pub branch: SmolStr,
}

impl ArtifactRef {
    /// Constructs an `ArtifactRef`, rejecting empty or control-character
    /// `artifact_id` / `branch`.
    ///
    /// Both fields are required non-empty because the identity-triple key
    /// must be unambiguous: an empty `branch` cannot be silently treated as
    /// "any branch" (that ambiguity is exactly what produced Go-era
    /// `ErrArtifactNotFound` vs. zero-value bugs).
    pub fn new(
        artifact_id: impl Into<SmolStr>,
        branch: impl Into<SmolStr>,
    ) -> Result<Self, ModelError> {
        let this = Self {
            artifact_id: artifact_id.into(),
            branch: branch.into(),
        };
        this.validate()?;
        Ok(this)
    }

    /// Re-checks both fields non-empty and free of control characters — the
    /// WRITE-PATH guard mirroring [`Self::new`]'s construction check, for the
    /// struct-literal / serde bypass class.
    ///
    /// WHY it exists separately from `new`: `artifact_id`/`branch` are `pub`
    /// and the type `#[derive(Deserialize)]`s, so a struct literal or a JSON
    /// deserialize builds an invalid `ArtifactRef` WITHOUT going through
    /// `new`'s guard. The node AF8 id↔scope check only inspects the RENDERED
    /// prefix (`ArtifactRef{artifact_id:"", branch:"main"}` still renders
    /// `@main`, and an id `@main/x` sits coherently under it), so an
    /// empty-field scope ref rode `NodeCore`/`Edge::validate` → `apply`
    /// undetected. Wiring this into scope validation on both write items closes
    /// the class at the write boundary — same typed
    /// [`ModelError::EmptyArtifactId`]/[`ModelError::EmptyBranch`]/
    /// [`ModelError::ControlCharacter`] `new` returns, so callers branch on one
    /// variant regardless of construction path.
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.artifact_id.is_empty() {
            return Err(ModelError::EmptyArtifactId);
        }
        if self.branch.is_empty() {
            return Err(ModelError::EmptyBranch);
        }
        for (field, value) in [("artifact_id", &self.artifact_id), ("branch", &self.branch)] {
            // Byte scan is sound over UTF-8: continuation bytes are all >= 0x80.
            if value.bytes().any(|b| b < 0x20 || b == 0x7f) {
                return Err(ModelError::ControlCharacter { field });
            }
        }
        Ok(())
    }
}

impl fmt::Display for ArtifactRef {
    /// Renders as `artifact_id@branch` — the canonical prefix used by
    /// [`crate::ids::NodeIdBuilder`] when composing hierarchical node IDs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.artifact_id, self.branch)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// Every rejected byte class, so a test never has to embed a raw control
    /// character in source.
    fn ctrl(byte: u8) -> char {
        char::from(byte)
    }

    #[test]
    fn both_fields_non_empty_succeeds() {
        let r = ArtifactRef::new("github.com/me/foo", "main").expect("valid ref");
        assert_eq!(r.artifact_id.as_str(), "github.com/me/foo");
        assert_eq!(r.branch.as_str(), "main");
    }

    #[test]
    fn empty_artifact_id_is_error() {
        let err = ArtifactRef::new("", "main").unwrap_err();
        assert_eq!(err, ModelError::EmptyArtifactId);
    }

    #[test]
    fn empty_branch_is_error() {
        let err = ArtifactRef::new("github.com/me/foo", "").unwrap_err();
        assert_eq!(err, ModelError::EmptyBranch);
    }

    #[test]
    fn both_empty_reports_artifact_id_first() {
        // Deterministic ordering: artifact_id is checked before branch, so a
        // caller gets one clear typed error even when both are missing.
        let err = ArtifactRef::new("", "").unwrap_err();
        assert_eq!(err, ModelError::EmptyArtifactId);
    }

    #[test]
    fn display_is_id_at_branch() {
        let r = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        assert_eq!(r.to_string(), "github.com/me/foo@main");
    }

    #[test]
    fn validate_rejects_struct_literal_empty_artifact_id() {
        // `pub` fields bypass `new`; `validate` is the write-path guard.
        let r = ArtifactRef {
            artifact_id: SmolStr::default(),
            branch: SmolStr::from("main"),
        };
        assert_eq!(r.validate().unwrap_err(), ModelError::EmptyArtifactId);
    }

    #[test]
    fn validate_rejects_struct_literal_empty_branch() {
        let r = ArtifactRef {
            artifact_id: SmolStr::from("github.com/me/foo"),
            branch: SmolStr::default(),
        };
        assert_eq!(r.validate().unwrap_err(), ModelError::EmptyBranch);
    }

    #[test]
    fn validate_rejects_serde_deserialized_empty_field() {
        // `#[derive(Deserialize)]` is the other `new`-bypass: an empty-field
        // ref parses fine, then fails loud at `validate`.
        let r: ArtifactRef =
            serde_json::from_str(r#"{"artifact_id":"","branch":"main"}"#).expect("parses");
        assert_eq!(r.validate().unwrap_err(), ModelError::EmptyArtifactId);
    }

    #[test]
    fn validate_accepts_both_non_empty() {
        let r = ArtifactRef {
            artifact_id: SmolStr::from("a"),
            branch: SmolStr::from("b"),
        };
        assert!(r.validate().is_ok());
    }

    #[test]
    fn artifact_ref_rejects_control_chars_via_new() {
        for byte in (0x00u8..=0x1f).chain(std::iter::once(0x7f)) {
            let bad = format!("github.com/me/foo{}", ctrl(byte));
            assert_eq!(
                ArtifactRef::new(bad.as_str(), "main").unwrap_err(),
                ModelError::ControlCharacter {
                    field: "artifact_id"
                },
                "artifact_id byte {byte:#04x}"
            );
            let bad_branch = format!("ma{}in", ctrl(byte));
            assert_eq!(
                ArtifactRef::new("github.com/me/foo", bad_branch.as_str()).unwrap_err(),
                ModelError::ControlCharacter { field: "branch" },
                "branch byte {byte:#04x}"
            );
        }
    }

    #[test]
    fn artifact_ref_rejects_tab_like_every_other_c0_byte() {
        // shlex admits tab; an artifact id has no legitimate tab.
        let id = format!("github.com/me{}foo", ctrl(0x09));
        assert_eq!(
            ArtifactRef::new(id.as_str(), "main").unwrap_err(),
            ModelError::ControlCharacter {
                field: "artifact_id"
            }
        );
        let branch = format!("ma{}in", ctrl(0x09));
        assert_eq!(
            ArtifactRef::new("github.com/me/foo", branch.as_str()).unwrap_err(),
            ModelError::ControlCharacter { field: "branch" }
        );
    }

    #[test]
    fn artifact_ref_rejects_control_chars_via_struct_literal() {
        // Public fields are a construction route of their own.
        let r = ArtifactRef {
            artifact_id: SmolStr::from(format!("github.com/me/foo{}", ctrl(0x00))),
            branch: SmolStr::from("main"),
        };
        assert_eq!(
            r.validate().unwrap_err(),
            ModelError::ControlCharacter {
                field: "artifact_id"
            }
        );
        let r = ArtifactRef {
            artifact_id: SmolStr::from("github.com/me/foo"),
            branch: SmolStr::from(format!("main{}", ctrl(0x7f))),
        };
        assert_eq!(
            r.validate().unwrap_err(),
            ModelError::ControlCharacter { field: "branch" }
        );
    }

    #[test]
    fn artifact_ref_rejects_control_chars_via_deserialize() {
        // Derived `Deserialize` walks past `new`; JSON carries the byte as an
        // escape, so the hostile value never has to appear raw in a payload.
        let r: ArtifactRef =
            serde_json::from_str("{\"artifact_id\":\"a\\u0000b\",\"branch\":\"main\"}")
                .expect("parses");
        assert_eq!(
            r.validate().unwrap_err(),
            ModelError::ControlCharacter {
                field: "artifact_id"
            }
        );
        let r: ArtifactRef =
            serde_json::from_str("{\"artifact_id\":\"a\",\"branch\":\"ma\\u001bin\"}")
                .expect("parses");
        assert_eq!(
            r.validate().unwrap_err(),
            ModelError::ControlCharacter { field: "branch" }
        );
    }

    #[test]
    fn artifact_ref_rejection_never_echoes_the_value() {
        let id = format!("s3cret-token{}", ctrl(0x01));
        let err = ArtifactRef::new(id.as_str(), "main").unwrap_err();
        assert!(!err.to_string().contains("s3cret-token"));
    }

    #[test]
    fn artifact_ref_accepts_benign_ids() {
        for (id, branch) in [
            ("github.com/me/foo", "main"),
            ("/tmp/local.path-v1.2", "feature/x_y"),
            ("10.1000/journal.pone.0001", "ed.2"),
            ("проект/κώδικας", "ветка"),
            ("emoji-crab-repo", "main"),
        ] {
            assert!(
                ArtifactRef::new(id, branch).is_ok(),
                "benign ref {id}@{branch}"
            );
        }
    }
}
