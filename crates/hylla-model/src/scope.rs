//! `Scope` — the typed replacement for the Go MVP's "corpus-scope-as-magic-
//! `ArtifactRef`-sentinel" encoding.
//!
//! Concept nodes live at corpus scope (shared across every ingested
//! artifact); everything else is scoped to a single `(artifact_id, branch)`.
//! The Go MVP encoded corpus scope as a reserved `ArtifactRef` sentinel plus
//! a fixed version, which is a stringly encoding of a real domain concept —
//! any query could accidentally write a concept node under a per-artifact
//! scope. Making `Scope` a real enum makes that mistake unrepresentable at
//! the type level (`docs/archive/RUST_REWRITE_EVALUATION.md` "CHANGE" list).

use std::ops::Range;

use camino::Utf8Path;
use serde::{Deserialize, Serialize};

use crate::artifact::ArtifactRef;
use crate::ids::{NodeId, NodeIdBuilder};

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

/// The identity namespace every corpus-scoped ([`Scope::Corpus`]) node's id is
/// built under: the sentinel `ArtifactRef` `__corpus__@concepts` (renders
/// `__corpus__@concepts`). Concept nodes — the ONLY production corpus-scoped
/// NODES — get their ids from `NodeIdBuilder::new(&corpus_concept_namespace())`,
/// so every corpus node id shares this prefix.
///
/// **Single source of truth (unit U2, moved here in D2):** this fn body is the
/// ONLY place the two corpus-concept namespace segments are paired. Lives in
/// this leaf crate (not `hylla-concept`) because [`crate::node::NodeCore`]'s
/// AF8 id↔scope coherence check validates a corpus node's id against exactly
/// this prefix — the validator and the constructor MUST agree, so they share
/// one definition. `hylla-concept` re-exports it (`pub use
/// hylla_model::corpus_concept_namespace`) so its existing
/// `hylla_concept::handlers::corpus_concept_namespace` call sites and every
/// downstream fixture keep compiling unchanged. Two crates once hardcoded the
/// pair with the segments SWAPPED — drift this constructor makes impossible.
///
/// The sentinel plays NO part in scoping (that is carried entirely by
/// [`Scope::Corpus`] on the node); it exists only to give every concept id a
/// stable, coherence-checkable string prefix.
#[must_use]
pub fn corpus_concept_namespace() -> ArtifactRef {
    ArtifactRef::new("__corpus__", "concepts").expect("static valid ArtifactRef")
}

/// The id bounds an eviction of one relative path retires under one artifact.
///
/// Ranges are half-open (`start` inclusive, `end` exclusive) over raw id
/// strings. Typed, never a SQL fragment: this leaf data crate stays ignorant of
/// the adapter's dialect, so the adapter binds these as parameters.
///
/// Two id families, because a path's rows are rooted twice. Primary ids nest
/// the path directly under the artifact; content-anchor ids nest it under a
/// distinct `#content:` root, so one family's bounds can never reach the other's
/// rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvictIdBounds {
    /// The path's own primary id.
    pub exact_primary: NodeId,
    /// Ids nested under [`Self::exact_primary`].
    pub primary_children: Range<String>,
    /// The path's own content-anchor id.
    pub exact_content_anchor: NodeId,
    /// Ids nested under [`Self::exact_content_anchor`].
    pub content_anchor_children: Range<String>,
}

/// Composes the four [`EvictIdBounds`] arms for `rel_path` under `artifact`.
///
/// **Single source of truth:** the ONLY place the primary and content-anchor
/// prefix families are paired. Id construction and the eviction predicate must
/// agree byte for byte, and a second hand-concatenated bound elsewhere would let
/// them drift back into a stringly contract.
///
/// Eviction reaches rows a locator-keyed close cannot: locator-less ids carry no
/// `file_path` to match on, and that set spans both families.
///
/// Bound bytes are LOAD-BEARING. Lower bound is prefix-plus-`/`; upper is
/// prefix-plus-`0`, the byte immediately above `/`. Together they select exactly
/// the `/`-children. A bare-prefix lower bound instead cross-hits a sibling that
/// merely extends the prefix — `src/a.rs` under an eviction of `src/a` — because
/// `.` and every other legal path byte below `0` sorts under `/`.
#[must_use]
pub fn evict_id_bounds(artifact: &ArtifactRef, rel_path: &Utf8Path) -> EvictIdBounds {
    const CHILD_SEP: char = '/';
    const ABOVE_CHILD_SEP: char = '0';

    let child_range = |id: &NodeId| {
        let base = id.as_str();
        format!("{base}{CHILD_SEP}")..format!("{base}{ABOVE_CHILD_SEP}")
    };

    let exact_primary = NodeIdBuilder::new(artifact)
        .segment(rel_path.as_str())
        .build();
    let exact_content_anchor = NodeIdBuilder::new(artifact)
        .segment(format!("#content:{rel_path}"))
        .build();

    EvictIdBounds {
        primary_children: child_range(&exact_primary),
        content_anchor_children: child_range(&exact_content_anchor),
        exact_primary,
        exact_content_anchor,
    }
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
    fn corpus_concept_namespace_is_the_fixed_sentinel() {
        // U2 single-source: segments paired ONE way, never swapped.
        let ns = corpus_concept_namespace();
        assert_eq!(ns.artifact_id.as_str(), "__corpus__");
        assert_eq!(ns.branch.as_str(), "concepts");
        assert_eq!(ns.to_string(), "__corpus__@concepts");
    }

    fn art() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn bounds(rel: &str) -> EvictIdBounds {
        evict_id_bounds(&art(), Utf8Path::new(rel))
    }

    fn holds(range: &Range<String>, id: &str) -> bool {
        range.contains(&id.to_string())
    }

    #[test]
    fn four_arms_pair_both_prefix_families() {
        let b = bounds("src/a");
        assert_eq!(b.exact_primary.as_str(), "github.com/me/foo@main/src/a");
        assert_eq!(
            b.primary_children,
            "github.com/me/foo@main/src/a/".to_string()
                .."github.com/me/foo@main/src/a0".to_string()
        );
        assert_eq!(
            b.exact_content_anchor.as_str(),
            "github.com/me/foo@main/#content:src/a"
        );
        assert_eq!(
            b.content_anchor_children,
            "github.com/me/foo@main/#content:src/a/".to_string()
                .."github.com/me/foo@main/#content:src/a0".to_string()
        );
    }

    #[test]
    fn child_range_excludes_the_sibling_that_extends_the_prefix() {
        let b = bounds("src/a");
        assert!(!holds(
            &b.primary_children,
            "github.com/me/foo@main/src/a.rs"
        ));
        assert!(!holds(
            &b.primary_children,
            "github.com/me/foo@main/src/a.rs/thing"
        ));
        assert!(!holds(
            &b.content_anchor_children,
            "github.com/me/foo@main/#content:src/a.rs/function_item:ef46db3751d8e999:0"
        ));
        assert_ne!(b.exact_primary.as_str(), "github.com/me/foo@main/src/a.rs");
        assert!(holds(
            &b.primary_children,
            "github.com/me/foo@main/src/a/mod.rs"
        ));
    }

    #[test]
    fn child_range_is_half_open_at_both_ends() {
        let b = bounds("src/a");
        let r = b.primary_children.clone();
        assert!(holds(&r, &r.start));
        assert!(!holds(&r, &r.end));
        assert!(holds(&r, &format!("{}\u{0}", r.start)));
        let below_start = format!("{}.", b.exact_primary.as_str());
        assert!(!holds(&r, &below_start));
        let at_upper_byte = format!("{}0", b.exact_primary.as_str());
        assert!(!holds(&r, &at_upper_byte));
        assert!(!holds(&r, &format!("{}1", b.exact_primary.as_str())));
    }

    #[test]
    fn single_segment_path_brackets_its_own_children_only() {
        let b = bounds("a");
        assert_eq!(b.exact_primary.as_str(), "github.com/me/foo@main/a");
        assert!(holds(&b.primary_children, "github.com/me/foo@main/a/b"));
        assert!(!holds(&b.primary_children, "github.com/me/foo@main/ab"));
        assert!(!holds(&b.primary_children, "github.com/me/foo@main/b"));
    }

    #[test]
    fn empty_path_bounds_cannot_widen_to_the_artifact_root() {
        let b = bounds("");
        let root = NodeIdBuilder::new(&art()).build();
        assert!(!holds(&b.primary_children, root.as_str()));
        assert!(!holds(&b.primary_children, "github.com/me/foo@main/src/a"));
        assert!(!holds(&b.content_anchor_children, root.as_str()));
        assert!(b.primary_children.start > format!("{}/", root.as_str()));
    }

    #[test]
    fn node_id_builder_compositions_bracket_inside_and_outside() {
        let a = art();
        let b = bounds("src/a");

        let root = NodeIdBuilder::new(&a).build();
        assert_ne!(root, b.exact_primary);
        assert!(!holds(&b.primary_children, root.as_str()));

        let own = NodeIdBuilder::new(&a).segment("src/a").build();
        assert_eq!(own, b.exact_primary);
        let sibling = NodeIdBuilder::new(&a).segment("src/b").build();
        assert_ne!(sibling, b.exact_primary);
        assert!(!holds(&b.primary_children, sibling.as_str()));

        let child = NodeIdBuilder::new(&a)
            .segment("src/a")
            .segment("foo")
            .build();
        assert!(holds(&b.primary_children, child.as_str()));
        let sibling_child = NodeIdBuilder::new(&a)
            .segment("src/b")
            .segment("foo")
            .build();
        assert!(!holds(&b.primary_children, sibling_child.as_str()));

        let anchor_child = NodeIdBuilder::new(&a)
            .segment("#content:src/a/function_item:ef46db3751d8e999:0")
            .build();
        assert!(holds(&b.content_anchor_children, anchor_child.as_str()));
        let sibling_anchor = NodeIdBuilder::new(&a)
            .segment("#content:src/b/function_item:ef46db3751d8e999:0")
            .build();
        assert!(!holds(&b.content_anchor_children, sibling_anchor.as_str()));
        assert!(!holds(&b.primary_children, anchor_child.as_str()));
    }

    #[test]
    fn distinct_artifacts_are_distinct_scopes() {
        let a = Scope::Artifact(ArtifactRef::new("a", "main").unwrap());
        let b = Scope::Artifact(ArtifactRef::new("b", "main").unwrap());
        assert_ne!(a, b);
        assert_ne!(a, Scope::Corpus);
    }
}
