//! `Scope` — the typed replacement for the Go MVP's "corpus-scope-as-magic-
//! `ArtifactRef`-sentinel" encoding.
//!
//! Concept nodes live at corpus scope (shared across every ingested
//! artifact); everything else is scoped to a single `(artifact_id, branch)`.
//! The Go MVP encoded corpus scope as a reserved `ArtifactRef` sentinel plus
//! a fixed version, which is a stringly encoding of a real domain concept —
//! any query could accidentally write a concept node under a per-artifact
//! scope. Making `Scope` a real enum makes that mistake unrepresentable at
//! the type level (`RUST_REWRITE_EVALUATION.md` "CHANGE" list).

use serde::{Deserialize, Serialize};

use crate::artifact::ArtifactRef;

/// Where a node/edge lives: bound to one artifact, or shared corpus-wide.
///
/// Concept nodes are corpus-scoped (one global physical node per slug); the
/// `expresses`-style edges that link an artifact's local nodes to a concept
/// are artifact-scoped. See SPEC §4.10 / §1.1.18 for the concept-identity
/// contract this split supports.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Scope {
    /// Scoped to a single artifact snapshot lineage.
    Artifact(ArtifactRef),
    /// Shared across every ingested artifact (concept nodes only).
    Corpus,
}

impl Scope {
    /// Returns the [`ArtifactRef`] if this is an artifact-scoped value, or
    /// `None` for [`Scope::Corpus`]. Named (not a `TryFrom`) because callers
    /// generally want a fallible-but-common accessor, not a conversion.
    pub fn artifact(&self) -> Option<&ArtifactRef> {
        match self {
            Scope::Artifact(r) => Some(r),
            Scope::Corpus => None,
        }
    }

    /// True for [`Scope::Corpus`].
    pub fn is_corpus(&self) -> bool {
        matches!(self, Scope::Corpus)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn artifact_scope_returns_the_ref() {
        let r = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let scope = Scope::Artifact(r.clone());
        assert_eq!(scope.artifact(), Some(&r));
        assert!(!scope.is_corpus());
    }

    #[test]
    fn corpus_scope_has_no_artifact() {
        let scope = Scope::Corpus;
        assert_eq!(scope.artifact(), None);
        assert!(scope.is_corpus());
    }

    #[test]
    fn distinct_artifacts_are_distinct_scopes() {
        let a = Scope::Artifact(ArtifactRef::new("a", "main").unwrap());
        let b = Scope::Artifact(ArtifactRef::new("b", "main").unwrap());
        assert_ne!(a, b);
        assert_ne!(a, Scope::Corpus);
    }
}
