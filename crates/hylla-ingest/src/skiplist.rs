//! Literal-only ingest skip-list (SPEC §6.6.5).
//!
//! Hylla's ingest scope is **all-minus-binary-skip-list**, not an allow-list:
//! everything is ingested by default except a hardcoded, literal (no
//! regex/globs) set of filenames/dir-components/extensions that are never
//! worth structurally parsing — lockfiles, vendored deps, build output,
//! tool caches, VCS metadata, and binaries/archives bage can't parse and
//! Hylla has no doc-loader for. Dependency **manifests** (`Cargo.toml`,
//! `package.json`, `go.mod`, ...) are deliberately absent from every list
//! below — Hylla ingests those, only their derived lockfiles are skipped.

use camino::Utf8Path;

/// Lockfiles and OS-generated noise: derived/machine-generated content
/// that's already redundant with the manifest it locks (or carries zero
/// ingest value), skipped by exact filename match.
const SKIPPED_FILENAMES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "go.sum",
    "poetry.lock",
    ".DS_Store",
    "Thumbs.db",
];

/// Directory-name components skipped wherever they occur in a path —
/// vendored third-party sources, build output, tool caches, and VCS
/// metadata that would otherwise flood ingest with content Hylla doesn't
/// own or can't usefully attribute.
const SKIPPED_DIRS: &[&str] = &[
    "node_modules",
    "vendor",
    "target",
    "dist",
    "build",
    ".git",
    ".cache",
    "__pycache__",
];

/// File-extension suffixes for binaries/archives/compiled images: bage
/// cannot parse these as source, and Hylla's byte-addressability router
/// (`crate::router`) has no doc-loader path for them either.
const SKIPPED_EXTENSIONS: &[&str] = &[
    "exe", "dll", "so", "dylib", "a", "o", "class", "pyc", "zip", "tar", "gz", "7z", "rar", "png",
    "jpg", "jpeg", "gif", "ico", "bmp",
];

/// Reports whether `path` matches the ingest skip-list.
///
/// Checked as three independent literal-only passes (exact filename, any
/// path-component directory name, extension suffix) — never a regex or
/// glob, per §6.6.5's "5-predicate literal-only grammar" (per-list
/// exact-match here plus the caller's own gitignore pass in
/// [`crate::walker`] make up the full predicate set).
pub fn is_skipped(path: &Utf8Path) -> bool {
    if let Some(name) = path.file_name()
        && SKIPPED_FILENAMES.contains(&name)
    {
        return true;
    }
    if path
        .components()
        .any(|component| SKIPPED_DIRS.iter().any(|skip| *skip == component.as_str()))
    {
        return true;
    }
    if let Some(ext) = path.extension()
        && SKIPPED_EXTENSIONS
            .iter()
            .any(|skip| skip.eq_ignore_ascii_case(ext))
    {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use camino::Utf8PathBuf;

    use super::*;

    /// Build-time fail-loud check (§6.6.5): no literal may appear twice
    /// across the three skip-list categories — a duplicate is dead weight
    /// that silently hides a copy/paste mistake and would never be caught
    /// by `is_skipped` itself (it's a set-membership check, not a count).
    #[test]
    fn test_skip_list_no_duplicates() {
        let mut seen = HashSet::new();
        for literal in SKIPPED_FILENAMES
            .iter()
            .chain(SKIPPED_DIRS)
            .chain(SKIPPED_EXTENSIONS)
        {
            assert!(
                seen.insert(*literal),
                "duplicate skip-list entry: {literal}"
            );
        }
    }

    #[test]
    fn skips_lockfiles_vendored_dirs_and_binaries() {
        assert!(is_skipped(&Utf8PathBuf::from("Cargo.lock")));
        assert!(is_skipped(&Utf8PathBuf::from(
            "frontend/node_modules/lib/index.js"
        )));
        assert!(is_skipped(&Utf8PathBuf::from("repo/.git/HEAD")));
        assert!(is_skipped(&Utf8PathBuf::from("assets/logo.PNG")));
    }

    #[test]
    fn manifests_are_not_skipped() {
        assert!(!is_skipped(&Utf8PathBuf::from("Cargo.toml")));
        assert!(!is_skipped(&Utf8PathBuf::from("package.json")));
        assert!(!is_skipped(&Utf8PathBuf::from("go.mod")));
    }
}
