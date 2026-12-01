//! [`DriftChecker`] — the client-side JOIN between a manifest's declared
//! dependencies and a lockfile's resolved versions.
//!
//! This is deliberately a QUERY-TIME comparison of two independently-parsed
//! surfaces, not a graph edge materialized at ingest time: keeping ingest
//! pure (a manifest node and a lock node, no cross-surface edge between
//! them) means the JOIN can be recomputed at any time without re-ingesting,
//! and a drift finding is always derived from the CURRENT state of both
//! files rather than a stale edge nobody invalidated.

use std::collections::BTreeSet;

use crate::manifest::{DeclaredDep, LockedDep};

/// The three ways a manifest's declared requirement and a lockfile's
/// resolved version can disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DriftKind {
    /// The package is declared in the manifest but the lockfile has no
    /// resolved version for it — the lockfile is stale relative to the
    /// manifest (e.g. a dependency was added but the lockfile was never
    /// regenerated).
    ManifestOnly,
    /// The package has a resolved version in the lockfile but is not
    /// declared in the manifest — e.g. a dependency was removed from the
    /// manifest without regenerating the lockfile, leaving an orphaned
    /// entry.
    LockOnly,
    /// The package is present on both surfaces, but the locked version does
    /// not satisfy the manifest's requirement.
    VersionMismatch,
}

/// One dependency-drift observation: a single package, on one ecosystem,
/// where the manifest and lockfile surfaces disagree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepDrift {
    /// Package/module name.
    pub package: String,
    /// Ecosystem the package belongs to (`"cargo"`, `"npm"`, `"go"`) — kept
    /// on every finding so a cross-ecosystem JOIN never conflates two
    /// same-named packages from different registries.
    pub ecosystem: String,
    /// Which of the three drift kinds this is.
    pub kind: DriftKind,
    /// The manifest's declared requirement, when the package appears there
    /// (`None` for [`DriftKind::LockOnly`]).
    pub manifest_version: Option<String>,
    /// The lockfile's resolved version, when the package appears there
    /// (`None` for [`DriftKind::ManifestOnly`]).
    pub locked_version: Option<String>,
}

/// Computes [`DepDrift`]s by joining a manifest's declared dependencies
/// against a lockfile's resolved versions, keyed by package name.
pub struct DriftChecker;

impl DriftChecker {
    /// Runs the manifest-vs-lock JOIN for one ecosystem.
    ///
    /// Output is sorted by package name (via the `BTreeSet` union of both
    /// surfaces' names) so two runs over the same input always produce the
    /// same order — load-bearing for deterministic tests and for a caller
    /// diffing two runs.
    pub fn check(ecosystem: &str, manifest: &[DeclaredDep], lock: &[LockedDep]) -> Vec<DepDrift> {
        // A package name maps to a `Vec` of declared entries, not a single
        // one: `ManifestParser` implementations deliberately scan every
        // dependency table for an ecosystem (Cargo's `dependencies` +
        // `dev-dependencies` + `build-dependencies`; npm's `dependencies` +
        // `devDependencies`), so the SAME package can legitimately appear
        // more than once with DIFFERENT requirements (e.g. a workspace
        // pinning a stricter `dependencies` requirement than its
        // `dev-dependencies` entry). Collapsing that into a single
        // `BTreeMap<&str, &DeclaredDep>` keyed by name (the prior shape)
        // silently kept only the last-inserted entry per name and could
        // hide a real version-mismatch on the entry that got overwritten —
        // exactly the false negative this module's own doc comment says is
        // unacceptable. Keeping the full `Vec` per name and checking every
        // entry against the lock means no declared requirement is ever
        // silently dropped from the comparison.
        let mut manifest_by_name: std::collections::BTreeMap<&str, Vec<&DeclaredDep>> =
            std::collections::BTreeMap::new();
        for declared in manifest {
            manifest_by_name
                .entry(declared.package.as_str())
                .or_default()
                .push(declared);
        }
        let mut pins_by_name: std::collections::BTreeMap<&str, Vec<&str>> =
            std::collections::BTreeMap::new();
        for pin in lock {
            let versions = pins_by_name.entry(pin.package.as_str()).or_default();
            if !versions.contains(&pin.version.as_str()) {
                versions.push(pin.version.as_str());
            }
        }
        let lock_by_name: std::collections::BTreeMap<&str, Vec<&str>> = pins_by_name
            .into_iter()
            .map(|(name, versions)| (name, compared_pins(versions)))
            .collect();

        let all_names: BTreeSet<&str> = manifest_by_name
            .keys()
            .chain(lock_by_name.keys())
            .copied()
            .collect();

        let mut drifts = Vec::new();
        for name in all_names {
            match (manifest_by_name.get(name), lock_by_name.get(name)) {
                (Some(declared_list), None) => {
                    // No lock entry at all: every distinct declared
                    // requirement is equally "manifest only". Dedup by
                    // requirement TEXT (not by table) so declaring the
                    // identical requirement in two tables doesn't produce
                    // two redundant findings, while two genuinely different
                    // requirements both surface.
                    let mut seen_requirements = BTreeSet::new();
                    for declared in declared_list {
                        if seen_requirements.insert(declared.requirement.as_str()) {
                            drifts.push(DepDrift {
                                package: name.to_string(),
                                ecosystem: ecosystem.to_string(),
                                kind: DriftKind::ManifestOnly,
                                manifest_version: Some(declared.requirement.clone()),
                                locked_version: None,
                            });
                        }
                    }
                }
                (None, Some(locked)) => {
                    for version in locked {
                        drifts.push(DepDrift {
                            package: name.to_string(),
                            ecosystem: ecosystem.to_string(),
                            kind: DriftKind::LockOnly,
                            manifest_version: None,
                            locked_version: Some((*version).to_string()),
                        });
                    }
                }
                (Some(declared_list), Some(locked)) => {
                    // Check EVERY declared requirement against the locked
                    // version, not just one — a package declared in two
                    // tables with two different requirements can have one
                    // requirement satisfied and the other genuinely
                    // mismatched, and both outcomes must be visible. With
                    // several pins kept, a requirement one of them meets is
                    // met; one none meets is named against each.
                    let mut seen_requirements = BTreeSet::new();
                    for declared in declared_list {
                        if locked
                            .iter()
                            .any(|version| requirement_matches(&declared.requirement, version))
                            || !seen_requirements.insert(declared.requirement.as_str())
                        {
                            continue;
                        }
                        for version in locked {
                            drifts.push(DepDrift {
                                package: name.to_string(),
                                ecosystem: ecosystem.to_string(),
                                kind: DriftKind::VersionMismatch,
                                manifest_version: Some(declared.requirement.clone()),
                                locked_version: Some((*version).to_string()),
                            });
                        }
                    }
                }
                (None, None) => unreachable!("name came from the union of both surfaces' keys"),
            }
        }
        drifts
    }
}

/// The pins of one name the manifest is compared with. A lock may pin a name
/// at several versions; when every one is a plain release (dot-separated
/// numbers, an optional leading `v`), the newest, compared number by number,
/// stands for the name, whatever order the lock wrote them in. When one is not
/// (a pre-release, a local or git source), no order is assumed: every pin
/// is kept, and each finding names the pin it is about.
fn compared_pins(versions: Vec<&str>) -> Vec<&str> {
    if versions.len() < 2 {
        return versions;
    }
    let releases: Option<Vec<(Vec<u64>, &str)>> = versions
        .iter()
        .map(|v| release_numbers(v).map(|numbers| (numbers, *v)))
        .collect();
    match releases {
        Some(releases) => releases
            .into_iter()
            .max_by(|(a, _), (b, _)| compare_releases(a, b))
            .map(|(_, v)| vec![v])
            .unwrap_or_default(),
        None => versions,
    }
}

/// The numbers of a plain release version, or `None` for any other text.
fn release_numbers(version: &str) -> Option<Vec<u64>> {
    let version = version.trim();
    let version = version.strip_prefix('v').unwrap_or(version);
    version
        .split('.')
        .map(|part| {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                None
            } else {
                part.parse().ok()
            }
        })
        .collect()
}

/// Release numbers compared one by one, a missing number counting as zero
/// (`1.0` equals `1.0.0`).
fn compare_releases(a: &[u64], b: &[u64]) -> std::cmp::Ordering {
    let len = a.len().max(b.len());
    (0..len)
        .map(|i| {
            a.get(i)
                .copied()
                .unwrap_or(0)
                .cmp(&b.get(i).copied().unwrap_or(0))
        })
        .find(|o| o.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// Checks whether a manifest requirement is satisfied by a locked version.
///
/// This is intentionally NOT a full semver range evaluator: it strips the
/// common leading range operators (`^`, `~`, `=`, `>=`, `<=`, `>`, `<`) and
/// compares the remainder to the locked version verbatim. That is exact for
/// the common case this crate's fixtures and real-world exact-pin manifests
/// use (`"1.2.3"` requiring locked `"1.2.3"`), and a range that genuinely
/// needs evaluating (`"^1.2"` against locked `"1.5.0"`) is reported as a
/// mismatch rather than silently assumed satisfied — a false-positive drift
/// finding is a much smaller cost than a false negative that hides a real
/// disagreement, and adding a semver-range crate to evaluate this precisely
/// is a fast-follow, not something this unit's scope calls for.
fn requirement_matches(requirement: &str, locked: &str) -> bool {
    let stripped = requirement
        .trim_start_matches(['^', '~', '=', '>', '<'])
        .trim();
    stripped == locked.trim()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn declared(package: &str, requirement: &str) -> DeclaredDep {
        DeclaredDep {
            package: package.to_string(),
            requirement: requirement.to_string(),
        }
    }

    fn locked(package: &str, version: &str) -> LockedDep {
        LockedDep {
            package: package.to_string(),
            version: version.to_string(),
        }
    }

    #[test]
    fn matching_versions_produce_no_drift() {
        let manifest = vec![declared("tokio", "1.40.0")];
        let lock = vec![locked("tokio", "1.40.0")];
        assert!(DriftChecker::check("cargo", &manifest, &lock).is_empty());
    }

    #[test]
    fn manifest_only_when_lock_has_no_entry() {
        let manifest = vec![declared("tokio", "1.40.0")];
        let lock = vec![];
        let drifts = DriftChecker::check("cargo", &manifest, &lock);
        assert_eq!(
            drifts,
            vec![DepDrift {
                package: "tokio".into(),
                ecosystem: "cargo".into(),
                kind: DriftKind::ManifestOnly,
                manifest_version: Some("1.40.0".into()),
                locked_version: None,
            }]
        );
    }

    #[test]
    fn lock_only_when_manifest_has_no_entry() {
        let manifest = vec![];
        let lock = vec![locked("cfg-if", "1.0.0")];
        let drifts = DriftChecker::check("cargo", &manifest, &lock);
        assert_eq!(
            drifts,
            vec![DepDrift {
                package: "cfg-if".into(),
                ecosystem: "cargo".into(),
                kind: DriftKind::LockOnly,
                manifest_version: None,
                locked_version: Some("1.0.0".into()),
            }]
        );
    }

    #[test]
    fn version_mismatch_when_locked_version_differs() {
        let manifest = vec![declared("tokio", "1.40.0")];
        let lock = vec![locked("tokio", "1.41.2")];
        let drifts = DriftChecker::check("cargo", &manifest, &lock);
        assert_eq!(
            drifts,
            vec![DepDrift {
                package: "tokio".into(),
                ecosystem: "cargo".into(),
                kind: DriftKind::VersionMismatch,
                manifest_version: Some("1.40.0".into()),
                locked_version: Some("1.41.2".into()),
            }]
        );
    }

    #[test]
    fn range_operators_are_stripped_before_comparison() {
        let manifest = vec![declared("left-pad", "^1.3.0")];
        let lock = vec![locked("left-pad", "1.3.0")];
        assert!(DriftChecker::check("npm", &manifest, &lock).is_empty());
    }

    #[test]
    fn all_three_drift_kinds_can_be_produced_in_one_run() {
        let manifest = vec![
            declared("only-in-manifest", "1.0.0"),
            declared("mismatched", "1.0.0"),
            declared("matching", "2.0.0"),
        ];
        let lock = vec![
            locked("only-in-lock", "0.1.0"),
            locked("mismatched", "1.1.0"),
            locked("matching", "2.0.0"),
        ];

        let drifts = DriftChecker::check("cargo", &manifest, &lock);
        let kinds: BTreeSet<DriftKind> = drifts.iter().map(|d| d.kind).collect();
        assert_eq!(
            kinds,
            BTreeSet::from([
                DriftKind::ManifestOnly,
                DriftKind::LockOnly,
                DriftKind::VersionMismatch,
            ])
        );
        assert_eq!(drifts.len(), 3, "matching package produces no drift");
    }

    #[test]
    fn package_declared_in_two_tables_with_differing_requirements_is_not_silently_dropped() {
        // Reproduces the exact scenario from the fix-round finding: `serde`
        // declared in [dependencies] with a mismatched requirement AND in
        // [dev-dependencies] with a matching one. The mismatched entry must
        // still surface as a `VersionMismatch` — it must never be silently
        // overwritten by the matching entry from the other table.
        let manifest = vec![declared("serde", "9.9.9"), declared("serde", "1.0.0")];
        let lock = vec![locked("serde", "1.0.0")];
        let drifts = DriftChecker::check("cargo", &manifest, &lock);
        assert_eq!(
            drifts,
            vec![DepDrift {
                package: "serde".into(),
                ecosystem: "cargo".into(),
                kind: DriftKind::VersionMismatch,
                manifest_version: Some("9.9.9".into()),
                locked_version: Some("1.0.0".into()),
            }]
        );
    }

    #[test]
    fn package_declared_in_two_tables_with_identical_requirement_produces_no_duplicate() {
        let manifest = vec![declared("tokio", "1.40.0"), declared("tokio", "1.40.0")];
        let lock = vec![locked("tokio", "1.40.0")];
        assert!(DriftChecker::check("cargo", &manifest, &lock).is_empty());
    }

    #[test]
    fn package_declared_in_two_tables_with_no_lock_entry_dedups_identical_requirements() {
        let manifest = vec![
            declared("only-declared", "1.0.0"),
            declared("only-declared", "1.0.0"),
        ];
        let lock: Vec<LockedDep> = vec![];
        let drifts = DriftChecker::check("cargo", &manifest, &lock);
        assert_eq!(
            drifts,
            vec![DepDrift {
                package: "only-declared".into(),
                ecosystem: "cargo".into(),
                kind: DriftKind::ManifestOnly,
                manifest_version: Some("1.0.0".into()),
                locked_version: None,
            }]
        );
    }

    /// Two pins of one name: the newer, compared as numbers, is the locked
    /// version, whichever order the lock wrote them in.
    #[test]
    fn of_two_pinned_releases_the_newer_by_number_is_compared() {
        for ecosystem in ["npm", "pypi"] {
            for lock in [
                vec![locked("a", "9.0.0"), locked("a", "10.0.0")],
                vec![locked("a", "10.0.0"), locked("a", "9.0.0")],
            ] {
                let manifest = vec![declared("a", "10.0.0")];
                assert!(
                    DriftChecker::check(ecosystem, &manifest, &lock).is_empty(),
                    "{ecosystem} {lock:?}"
                );
                let manifest = vec![declared("a", "9.0.0")];
                let drifts = DriftChecker::check(ecosystem, &manifest, &lock);
                let found: Vec<_> = drifts
                    .iter()
                    .map(|d| (d.kind, d.locked_version.as_deref()))
                    .collect();
                assert_eq!(
                    found,
                    [(DriftKind::VersionMismatch, Some("10.0.0"))],
                    "{ecosystem} {lock:?}"
                );
            }
        }
    }

    /// Pins that are not all plain releases are not ordered: every one is
    /// kept, a requirement one meets is met, and a finding names each pin.
    #[test]
    fn pins_that_cannot_be_ordered_are_all_kept_and_named() {
        let lock = vec![locked("a", "2.0.0-beta.1"), locked("a", "1.0.0")];
        let met = vec![declared("a", "1.0.0")];
        assert!(DriftChecker::check("npm", &met, &lock).is_empty());
        let unmet = vec![declared("a", "3.0.0")];
        let found: Vec<_> = DriftChecker::check("npm", &unmet, &lock)
            .into_iter()
            .map(|d| d.locked_version)
            .collect();
        assert_eq!(
            found,
            [Some("2.0.0-beta.1".to_string()), Some("1.0.0".to_string())]
        );
        let lock_only: Vec<_> = DriftChecker::check("npm", &[], &lock)
            .into_iter()
            .map(|d| (d.kind, d.locked_version))
            .collect();
        assert_eq!(
            lock_only,
            [
                (DriftKind::LockOnly, Some("2.0.0-beta.1".to_string())),
                (DriftKind::LockOnly, Some("1.0.0".to_string())),
            ]
        );
    }

    #[test]
    fn results_are_sorted_by_package_name() {
        let manifest = vec![declared("zeta", "1.0.0"), declared("alpha", "1.0.0")];
        let lock = vec![];
        let drifts = DriftChecker::check("cargo", &manifest, &lock);
        let names: Vec<&str> = drifts.iter().map(|d| d.package.as_str()).collect();
        assert_eq!(names, vec!["alpha", "zeta"]);
    }
}
