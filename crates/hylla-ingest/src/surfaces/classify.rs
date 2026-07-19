//! Single source of truth for "does a build-surface walker OWN this path?"
//! (S4 seal — EXCLUSIVE routing).
//!
//! A `Dockerfile` or a `.github/workflows/*.yml` is minted by its surface
//! walker ([`super::dockerfile`], [`super::gh_actions`]) ONLY. Without this
//! the main structural walk ([`crate::walker`]) ALSO mints a bage text/code
//! node at the SAME `(artifact, path)` id, and the two silently
//! last-wins-clobber inside one `ChangeSet` (orphaned content blob, flipped
//! kind, no report line — a fail-loud violation, HYLLA.md §3). ONE matcher
//! decides routing here: the walkers INCLUDE via [`is_dockerfile_name`] /
//! [`is_workflow_yaml_ext`] and [`crate::walker`] EXCLUDES via the SAME
//! predicates through [`is_surface_owned`], so include/exclude agree
//! one-for-one — no drift, no double-mint, no silent drop.
//!
//! Lockfiles are deliberately NOT handled here: they are already exclusively
//! routed by [`crate::skiplist`] (a superset of the surfaced lockfile set —
//! derived machine noise the main walk drops outright), so no bage node is
//! ever minted at a lockfile id. Dockerfiles/workflows are otherwise ordinary
//! text bage WOULD parse, which is exactly why they need explicit routing.

use camino::Utf8Path;

use super::dockerfile::is_dockerfile_name;
use super::gh_actions::is_workflow_yaml_ext;

/// True when `path` (under repo `root`) is owned by a build-surface walker
/// and MUST therefore be skipped by the main structural walk.
///
/// The workflow arm pins `path.parent()` to `<root>/.github/workflows` — the
/// exact directory [`super::gh_actions::GhActionsWalker`] scans — so the
/// main-walk EXCLUDE set matches that walker's INCLUDE set one-for-one. A
/// deeper-nested `.github/workflows` (which the walker does NOT claim) is left
/// to the main walk, minting a single ordinary node (no collision).
pub(crate) fn is_surface_owned(root: &Utf8Path, path: &Utf8Path) -> bool {
    if path.file_name().is_some_and(is_dockerfile_name) {
        return true;
    }
    let workflows_dir = root.join(".github").join("workflows");
    path.parent() == Some(workflows_dir.as_path()) && is_workflow_yaml_ext(path)
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;

    use super::*;

    #[test]
    fn dockerfiles_and_root_workflows_are_surface_owned() {
        let root = Utf8PathBuf::from("/repo");
        assert!(is_surface_owned(&root, &root.join("Dockerfile")));
        assert!(is_surface_owned(&root, &root.join("frontend.Dockerfile")));
        assert!(is_surface_owned(
            &root,
            &root.join(".github/workflows/ci.yml")
        ));
        assert!(is_surface_owned(
            &root,
            &root.join(".github/workflows/release.yaml")
        ));
    }

    #[test]
    fn plain_source_and_non_workflow_yaml_are_not_surface_owned() {
        let root = Utf8PathBuf::from("/repo");
        assert!(!is_surface_owned(&root, &root.join("src/lib.rs")));
        assert!(!is_surface_owned(&root, &root.join("config.yml")));
        // A README next to a workflow is not YAML — not owned.
        assert!(!is_surface_owned(
            &root,
            &root.join(".github/workflows/README.md")
        ));
        // Deeper-nested workflows the surface walker does NOT scan stay on the
        // main walk (single ordinary node, no collision).
        assert!(!is_surface_owned(
            &root,
            &root.join("sub/.github/workflows/ci.yml")
        ));
    }
}
