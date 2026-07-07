//! `ConceptSlug` — the concept identity that doubles as `concept_id`
//! (SPEC §1.1.18, §4.10, §7).
//!
//! Concept slugs use the same lowercase-kebab normalization as document
//! section slugs (`hylla_model::slug::derive_slug`), but deliberately do
//! NOT go through the section-slug deduper: "this same-title
//! disambiguation rule does NOT apply to concept `slug`s ... concept names
//! are unique within the registry by design, so concept slugs never get a
//! disambiguation suffix" (SPEC §6.9 note). A name that collides with an
//! existing concept's slug is exactly the ONE-global-physical-node-per-slug
//! case (SPEC §1.1.18) — it must resolve to the SAME identity, not a
//! disambiguated new one.

use std::fmt;

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

/// A stable, corpus-unique concept identity — the exclusive cross-artifact
/// join key (`external_refs` are auxiliary navigation metadata only, never
/// join keys per SPEC §1.1.18).
///
/// Newtype over `SmolStr` (not `String`) to match the workspace's identity-
/// key conventions (e.g. `hylla_model::NodeId`) — concept slugs are short
/// and hot for map-key/equality use in the mint/upsert path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ConceptSlug(SmolStr);

impl ConceptSlug {
    /// Derives a `ConceptSlug` from a raw concept name using the same
    /// lowercase-kebab normalization as document section slugs
    /// (`hylla_model::derive_slug`), but WITHOUT the section-slug deduper:
    /// concept slugs never get a disambiguation suffix (SPEC §6.9 note) —
    /// two artifacts proposing "Binary Search" and "binary search" must
    /// collapse to the identical slug so the ONE-global-node-per-slug
    /// upsert (SPEC §1.1.18) can recognize them as the same concept.
    pub fn derive(name: &str) -> Self {
        Self(SmolStr::from(hylla_model::derive_slug(name)))
    }

    /// Wraps an already-normalized slug string verbatim, e.g. when reading
    /// a persisted slug back from storage rather than re-deriving it from a
    /// display name.
    pub fn from_raw(slug: impl Into<SmolStr>) -> Self {
        Self(slug.into())
    }

    /// Borrows the underlying string form.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Display for ConceptSlug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn derives_lowercase_kebab_slug() {
        assert_eq!(
            ConceptSlug::derive("Binary Search").as_str(),
            "binary-search"
        );
    }

    #[test]
    fn different_casing_and_spacing_collapse_to_the_same_slug() {
        // This is the whole point of §1.1.18's one-node-per-slug rule: two
        // artifacts proposing superficially different names for the same
        // concept must resolve to one identity.
        let a = ConceptSlug::derive("Binary Search");
        let b = ConceptSlug::derive("  BINARY   search  ");
        assert_eq!(a, b);
    }

    #[test]
    fn repeated_derivation_of_the_same_name_never_gets_a_disambiguation_suffix() {
        // Unlike `hylla_model::SlugDeduper`, concept slugs never accumulate
        // a `-2`/`-3` suffix on repeat derivation — repetition IS the
        // one-node-per-slug convergence case, not a collision to disambiguate.
        let a = ConceptSlug::derive("overview");
        let b = ConceptSlug::derive("overview");
        assert_eq!(a, b);
        assert_eq!(a.as_str(), "overview");
    }

    #[test]
    fn from_raw_wraps_without_re_normalizing() {
        let s = ConceptSlug::from_raw("already-a-slug");
        assert_eq!(s.as_str(), "already-a-slug");
    }

    #[test]
    fn display_matches_as_str() {
        let s = ConceptSlug::derive("Quick Sort");
        assert_eq!(s.to_string(), s.as_str());
    }
}
