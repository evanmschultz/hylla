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
//! A recognized lockfile is owned the same way by [`super::lockfile`]: it is
//! dependency data, and parsing it as text too would mint a second node at
//! its id. Owning it here, rather than skipping it, keeps it out of the
//! user's skip list, where an override could otherwise drop it unread.

use camino::Utf8Path;

use super::dockerfile::is_dockerfile_name;
use super::gh_actions::is_workflow_yaml_ext;
use super::lockfile::is_lockfile_name;

/// True when root-relative `path` is owned by a build-surface walker and MUST
/// therefore be skipped by the main structural walk.
///
/// The workflow arm pins `path.parent()` to `.github/workflows` — the exact
/// directory [`super::gh_actions::GhActionsWalker`] scans — so the main-walk
/// EXCLUDE set matches that walker's INCLUDE set one-for-one. A deeper-nested
/// `.github/workflows` (which the walker does NOT claim) is left to the main
/// walk, minting a single ordinary node (no collision).
pub(crate) fn is_surface_owned(path: &Utf8Path) -> bool {
    if path
        .file_name()
        .is_some_and(|name| is_dockerfile_name(name) || is_lockfile_name(name))
    {
        return true;
    }
    path.parent() == Some(Utf8Path::new(".github/workflows")) && is_workflow_yaml_ext(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(path: &str) -> bool {
        is_surface_owned(Utf8Path::new(path))
    }

    #[test]
    fn dockerfiles_and_root_workflows_are_surface_owned() {
        assert!(owned("Dockerfile"));
        assert!(owned("frontend.Dockerfile"));
        assert!(owned(".github/workflows/ci.yml"));
        assert!(owned(".github/workflows/release.yaml"));
    }

    #[test]
    fn every_recognized_lockfile_is_surface_owned_at_any_depth() {
        for path in [
            "Cargo.lock",
            "web/package-lock.json",
            "pnpm-lock.yaml",
            "yarn.lock",
            "svc/go.sum",
            "py/poetry.lock",
        ] {
            assert!(owned(path), "{path}");
        }
        assert!(!owned("go.mod"));
    }

    #[test]
    fn plain_source_and_non_workflow_yaml_are_not_surface_owned() {
        assert!(!owned("src/lib.rs"));
        assert!(!owned("config.yml"));
        // A README next to a workflow is not YAML — not owned.
        assert!(!owned(".github/workflows/README.md"));
        // Deeper-nested workflows the surface walker does NOT scan stay on the
        // main walk (single ordinary node, no collision).
        assert!(!owned("sub/.github/workflows/ci.yml"));
    }
}
