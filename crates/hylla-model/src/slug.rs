//! Slug derivation for the hierarchical section-slug chain (SPEC §6.9).
//!
//! `derive_slug` turns a heading title into the deterministic, URL-safe
//! fragment used as a node-ID path segment: lowercase, spaces become
//! hyphens, non-alphanumeric characters are stripped, and leading/trailing
//! hyphens are removed (`## Quick Start` -> `quick-start`).
//!
//! [`SlugDeduper`] implements the intra-file same-title disambiguation rule:
//! when multiple sections share a title within the same parent container in
//! the same file, occurrences after the first get a positional suffix
//! (`overview`, `overview-2`, `overview-3`, ...). Cross-file collisions are
//! already disambiguated by the `<file-path>` node-ID component, so the
//! deduper is keyed by an explicit scope key (typically `file_path` +
//! parent-chain), not globally.

use std::collections::HashMap;

/// Derives a deterministic slug from a heading title per SPEC §6.9.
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
/// occurrences — a node-ID path segment that violates the SPEC §6.9
/// slug-chain contract (every segment must be a non-empty, non-hyphen-led
/// token).
const EMPTY_TITLE_FALLBACK: &str = "section";

/// This is a from-scratch reimplementation, not an import of any `ta`
/// module (§6.6.3 absolute discipline).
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
    counts: HashMap<(String, String), u32>,
}

impl SlugDeduper {
    /// Creates an empty deduper.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the next slug for `base_slug` within `scope_key`: the first
    /// call returns `base_slug` unchanged, subsequent calls append `-N` for
    /// the Nth occurrence (`overview`, `overview-2`, `overview-3`, ...).
    pub fn next(&mut self, scope_key: &str, base_slug: &str) -> String {
        let key = (scope_key.to_owned(), base_slug.to_owned());
        let count = self.counts.entry(key).or_insert(0);
        *count += 1;
        if *count == 1 {
            base_slug.to_owned()
        } else {
            format!("{base_slug}-{count}")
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
        // SPEC §6.9 slug-chain contract that every segment is non-empty and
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
