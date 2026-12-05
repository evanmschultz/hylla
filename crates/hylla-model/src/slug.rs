//! Slug derivation for the hierarchical section-slug chain.
//!
//! `derive_slug` turns a heading title into the deterministic, URL-safe
//! fragment used as a node-ID path segment: lowercase, spaces become
//! hyphens, non-alphanumeric characters are stripped, and leading/trailing
//! hyphens are removed (`## Quick Start` -> `quick-start`).
//!
//! [`SlugDeduper`] implements the intra-file same-title disambiguation rule:
//! when multiple sections share a title within the same parent container in
//! the same file, occurrences after the first get a positional suffix
//! (`overview`, `overview-2`, `overview-3`, ...), and a suffix never lands
//! on a slug a sibling already holds (`foo`, `foo`, `foo-2` mint `foo`,
//! `foo-2`, `foo-2-2`). Cross-file collisions are
//! already disambiguated by the `<file-path>` node-ID component, so the
//! deduper is keyed by an explicit scope key (typically `file_path` +
//! parent-chain), not globally.

use std::collections::{HashMap, HashSet};

/// Derives a deterministic slug from a heading title.
///
/// Algorithm: strip every character that is neither alphanumeric nor
/// whitespace (this removes markdown heading markers like `##` and any other
/// punctuation), lowercase what remains, then collapse whitespace runs into
/// single hyphens. `str::split_whitespace` handles the "collapse + trim"
/// step in one pass, so leading/trailing/duplicate separators never survive.
///
/// A stable fallback base slug used when a title has no alphanumeric
/// content at all (e.g. `"---"` or `"!!!"`). Without this, `derive_slug`
/// would return `""`, and [`SlugDeduper::next`] would then mint
/// leading-hyphen segments (`""`, `"-2"`, `"-3"`, ...) for repeat
/// occurrences — a node-ID path segment that violates the
/// slug-chain contract (every segment must be a non-empty, non-hyphen-led
/// token).
const EMPTY_TITLE_FALLBACK: &str = "section";

/// This is a from-scratch reimplementation, not an import of any `ta`
/// module.
pub fn derive_slug(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect();
    let slug = cleaned
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        EMPTY_TITLE_FALLBACK.to_owned()
    } else {
        slug
    }
}

/// Tracks slug occurrence counts per scope key to apply the intra-file
/// same-title disambiguation rule (`overview`, `overview-2`, ...).
///
/// A "scope key" identifies "the same parent container in the same file" —
/// callers typically pass something like `format!("{file_path}#{parent_id}")`.
/// This type does not itself know about files or parents; it is pure
/// counting logic so `hylla-ingest` can wire it to whatever scope
/// representation the builder uses.
#[derive(Debug, Default)]
pub struct SlugDeduper {
    /// What each scope key has handed out.
    scopes: HashMap<String, ScopeSlugs>,
}

/// The slugs one scope key has handed out.
#[derive(Debug, Default)]
struct ScopeSlugs {
    /// Every slug handed out in the scope.
    taken: HashSet<String>,
    /// Per base slug, the lowest suffix not yet tried: every lower one is
    /// taken, so a search starts here and a run of one name costs one step
    /// per sibling.
    next_suffix: HashMap<String, u32>,
}

impl SlugDeduper {
    /// Creates an empty deduper.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the next slug for `base_slug` within `scope_key`:
    /// `base_slug` itself while no earlier call in that scope took it, else
    /// `base_slug-N` for the lowest `N >= 2` no earlier call took
    /// (`overview`, `overview-2`, `overview-3`, ...). No two calls in one
    /// scope return the same slug.
    pub fn next(&mut self, scope_key: &str, base_slug: &str) -> String {
        let scope = match self.scopes.get_mut(scope_key) {
            Some(scope) => scope,
            None => self.scopes.entry(scope_key.to_owned()).or_default(),
        };
        if !scope.taken.contains(base_slug) {
            scope.taken.insert(base_slug.to_owned());
            return base_slug.to_owned();
        }
        let n = match scope.next_suffix.get_mut(base_slug) {
            Some(n) => n,
            None => scope.next_suffix.entry(base_slug.to_owned()).or_insert(2),
        };
        loop {
            let slug = format!("{base_slug}-{n}");
            *n += 1;
            if scope.taken.insert(slug.clone()) {
                return slug;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn heading_markdown_becomes_kebab_slug() {
        assert_eq!(derive_slug("## Quick Start"), "quick-start");
    }

    #[test]
    fn plain_title_becomes_kebab_slug() {
        assert_eq!(derive_slug("Installation"), "installation");
    }

    #[test]
    fn punctuation_is_stripped_not_hyphenated() {
        assert_eq!(derive_slug("What's New?!"), "whats-new");
    }

    #[test]
    fn extra_whitespace_collapses_to_single_hyphens() {
        assert_eq!(derive_slug("  Quick   Start  "), "quick-start");
    }

    #[test]
    fn intra_file_dedup_appends_positional_suffix() {
        let mut dedup = SlugDeduper::new();
        let scope = "README.md#root";
        assert_eq!(dedup.next(scope, "overview"), "overview");
        assert_eq!(dedup.next(scope, "overview"), "overview-2");
        assert_eq!(dedup.next(scope, "overview"), "overview-3");
    }

    #[test]
    fn title_with_no_alphanumeric_content_falls_back_to_a_stable_non_empty_slug() {
        // A title like "---" or "!!!" strips down to "" — without a
        // fallback this would later make `SlugDeduper::next` mint
        // leading-hyphen segments ("", "-2", "-3", ...), which violates the
        // slug-chain contract that every segment is non-empty and
        // not hyphen-led.
        assert_eq!(derive_slug("---"), "section");
        assert_eq!(derive_slug("!!!"), "section");
        assert_eq!(derive_slug(""), "section");
    }

    #[test]
    fn dedup_of_repeated_empty_base_slugs_never_mints_leading_hyphen_segments() {
        let mut dedup = SlugDeduper::new();
        let scope = "README.md#root";
        let base = derive_slug("---");
        assert_eq!(dedup.next(scope, &base), "section");
        assert_eq!(dedup.next(scope, &base), "section-2");
    }

    /// A stepped suffix never lands on a slug a sibling holds literally, in
    /// either order: `foo, foo, foo-2` and `foo-2, foo, foo` mint three
    /// distinct slugs.
    #[test]
    fn a_stepped_suffix_never_takes_a_literal_sibling_slug() {
        for (bases, expected) in [
            (["foo", "foo", "foo-2"], ["foo", "foo-2", "foo-2-2"]),
            (["foo-2", "foo", "foo"], ["foo-2", "foo", "foo-3"]),
        ] {
            let mut dedup = SlugDeduper::new();
            let got: Vec<String> = bases.iter().map(|b| dedup.next("README.md", b)).collect();
            assert_eq!(got, expected, "{bases:?}");
        }
    }

    #[test]
    fn dedup_is_scoped_per_key() {
        let mut dedup = SlugDeduper::new();
        // Same title under two different parents (different scope keys)
        // must NOT collide — cross-scope collisions are handled by the
        // node-ID's own file-path/parent-chain components, not the deduper.
        assert_eq!(dedup.next("README.md#root", "overview"), "overview");
        assert_eq!(dedup.next("README.md#installation", "overview"), "overview");
    }
}
