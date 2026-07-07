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
    /// Constructs an `ArtifactRef`, rejecting empty `artifact_id` or `branch`.
    ///
    /// Both fields are required non-empty because the identity-triple key
    /// must be unambiguous: an empty `branch` cannot be silently treated as
    /// "any branch" (that ambiguity is exactly what produced Go-era
    /// `ErrArtifactNotFound` vs. zero-value bugs).
    pub fn new(
        artifact_id: impl Into<SmolStr>,
        branch: impl Into<SmolStr>,
    ) -> Result<Self, ModelError> {
        let artifact_id = artifact_id.into();
        let branch = branch.into();
        if artifact_id.is_empty() {
            return Err(ModelError::EmptyArtifactId);
        }
        if branch.is_empty() {
            return Err(ModelError::EmptyBranch);
        }
        Ok(Self {
            artifact_id,
            branch,
        })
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
}
