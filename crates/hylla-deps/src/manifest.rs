//! [`ManifestParser`] — reads one ecosystem's two dependency surfaces (the
//! manifest's declared requirements, the lockfile's resolved versions) into
//! plain data, so [`crate::drift::DriftChecker`] never has to know Cargo
//! TOML shape from npm JSON shape from Go's line-oriented `go.mod`/`go.sum`.
//!
//! Each parser is deliberately narrow: it extracts `(package, version)`
//! pairs and nothing else (no dependency graphs, no feature flags, no
//! transitive-vs-direct distinction beyond what each ecosystem's lockfile
//! already encodes) — that is exactly the surface the drift JOIN needs, and
//! anything richer would be speculative structure this unit was never asked
//! to build.

use std::collections::BTreeMap;

use serde::Deserialize;
use thiserror::Error;

/// One package as declared in a manifest (`Cargo.toml`, `package.json`,
/// `go.mod`), before lock resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredDep {
    /// Package/module name exactly as the manifest spells it.
    pub package: String,
    /// The manifest's version requirement string, verbatim (e.g. `"^1.2.3"`,
    /// `"1.2"`, `"v1.4.0"`) — kept as the ecosystem's own syntax rather than
    /// parsed into a semver range type, since [`crate::drift::DriftChecker`]
    /// only needs to compare it against a locked exact version, not evaluate
    /// arbitrary range satisfaction.
    pub requirement: String,
}

/// One package as resolved in a lockfile (`Cargo.lock`, `package-lock.json`,
/// `go.sum`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedDep {
    /// Package/module name exactly as the lockfile spells it.
    pub package: String,
    /// The exact version the lockfile pinned.
    pub version: String,
}

/// One INTRA-lockfile dependency edge: a resolved package that names another
/// resolved package among its own dependencies.
///
/// This is the WITHIN-CORPUS transitive graph the lockfile ALREADY encodes
/// (Cargo.lock's per-`[[package]]` `dependencies` array) — no registry fetch,
/// no dependency-repo clone (RM9 stays deferred): every endpoint is a package
/// the SAME lockfile pins. Feeds the `depends_on` materialization in
/// [`crate::nav`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockEdge {
    /// Name of the depending (parent) package.
    pub from_package: String,
    /// Exact locked version of the depending package (disambiguates a package
    /// locked at several versions).
    pub from_version: String,
    /// Name of the depended-on (child) package.
    pub to_package: String,
    /// Child version WHEN the lockfile disambiguates it — Cargo writes the
    /// version into a dependency entry only when several versions of the child
    /// are locked. `None` = "the single locked version of `to_package`",
    /// resolved by the caller against [`ManifestParser::parse_lock`] output so
    /// this parser never guesses a version the lockfile did not state.
    pub to_version: Option<String>,
}

/// Errors a [`ManifestParser`] can fail with.
///
/// Typed per the workspace error policy: a caller ingesting many manifests
/// across ecosystems branches on the variant (malformed input vs. a shape
/// this parser does not understand), never on `Display` text.
#[derive(Debug, Error)]
pub enum ManifestError {
    /// The manifest/lockfile was not well-formed TOML.
    #[error("manifest is not valid TOML: {0}")]
    InvalidToml(#[from] toml::de::Error),
    /// The manifest/lockfile was not well-formed JSON.
    #[error("manifest is not valid JSON: {0}")]
    InvalidJson(#[from] serde_json::Error),
}

/// Parses one ecosystem's manifest and lockfile into the plain
/// `(package, version)` surfaces [`crate::drift::DriftChecker`] compares.
///
/// A trait (rather than three free functions) so a caller iterating every
/// configured ecosystem can hold a `Vec<Box<dyn ManifestParser>>` and stay
/// ecosystem-agnostic — the same shape `hylla-storage`'s `Storage` port and
/// `hylla-checks`' `GraphCheck` trait use for their own multi-implementation
/// surfaces.
pub trait ManifestParser: Send + Sync {
    /// The ecosystem name this parser handles (e.g. `"cargo"`, `"npm"`,
    /// `"go"`), stamped onto every [`crate::drift::DepDrift`] it produces so
    /// a cross-ecosystem JOIN never conflates two same-named packages from
    /// different registries.
    fn ecosystem(&self) -> &'static str;

    /// Parses a manifest's declared dependencies (direct, non-dev and dev,
    /// since drift on a dev-only dependency is just as real a finding).
    fn parse_manifest(&self, content: &str) -> Result<Vec<DeclaredDep>, ManifestError>;

    /// Parses a lockfile's resolved dependency versions.
    fn parse_lock(&self, content: &str) -> Result<Vec<LockedDep>, ManifestError>;

    /// Parses the lockfile's INTERNAL dependency edges — which locked package
    /// lists which other locked package — for the within-corpus `depends_on`
    /// graph ([`crate::nav`], S4).
    ///
    /// Default is EMPTY, never fabricated: an ecosystem whose lockfile shape
    /// this crate does not yet walk for edges (npm/go — their resolved
    /// per-package dependency lists live in shapes this unit was not asked to
    /// parse) reports ZERO edges, and adding one is a per-ecosystem override,
    /// not a new code path (same "deliberately narrow" stance as the version
    /// parsers). Zero edges is a truthful "no within-corpus graph extracted",
    /// never a silent cap.
    fn parse_lock_edges(&self, _content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        Ok(Vec::new())
    }
}

/// [`ManifestParser`] for `Cargo.toml` / `Cargo.lock`.
pub struct CargoManifestParser;

/// The `Cargo.toml` dependency tables scanned for declared requirements.
///
/// `dependencies` alone would miss real drift on a dev/build-only crate, so
/// all three standard tables are scanned; Cargo also allows
/// target-conditional `[target.'cfg(...)'.dependencies]` tables, which are
/// out of scope here (a speculative extension this unit was not asked to
/// build — see the crate doc's "deliberately narrow" note).
const CARGO_DEP_TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

impl ManifestParser for CargoManifestParser {
    fn ecosystem(&self) -> &'static str {
        "cargo"
    }

    fn parse_manifest(&self, content: &str) -> Result<Vec<DeclaredDep>, ManifestError> {
        let doc: toml::Value = toml::from_str(content)?;
        let mut deps = Vec::new();
        for table_name in CARGO_DEP_TABLES {
            let Some(table) = doc.get(table_name).and_then(toml::Value::as_table) else {
                continue;
            };
            for (name, value) in table {
                if let Some(requirement) = cargo_dep_requirement(value) {
                    deps.push(DeclaredDep {
                        package: name.clone(),
                        requirement,
                    });
                }
            }
        }
        Ok(deps)
    }

    fn parse_lock(&self, content: &str) -> Result<Vec<LockedDep>, ManifestError> {
        #[derive(Deserialize)]
        struct CargoLock {
            #[serde(default)]
            package: Vec<CargoLockPackage>,
        }
        #[derive(Deserialize)]
        struct CargoLockPackage {
            name: String,
            version: String,
        }

        let lock: CargoLock = toml::from_str(content)?;
        Ok(lock
            .package
            .into_iter()
            .map(|p| LockedDep {
                package: p.name,
                version: p.version,
            })
            .collect())
    }

    fn parse_lock_edges(&self, content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        // Re-parses with the `dependencies` array (absent from `parse_lock`'s
        // shape, which needs only name+version). Cargo writes a dependency as
        // `"name"` or `"name version"` — the version ONLY when several
        // versions of the child are locked and it must disambiguate; splitting
        // on the first whitespace token yields `(name, Some(version)?)`
        // exactly.
        #[derive(Deserialize)]
        struct CargoLock {
            #[serde(default)]
            package: Vec<CargoLockPackage>,
        }
        #[derive(Deserialize)]
        struct CargoLockPackage {
            name: String,
            version: String,
            #[serde(default)]
            dependencies: Vec<String>,
        }

        let lock: CargoLock = toml::from_str(content)?;
        let mut edges = Vec::new();
        for pkg in &lock.package {
            for dep in &pkg.dependencies {
                let mut parts = dep.split_whitespace();
                let Some(to_package) = parts.next() else {
                    continue;
                };
                edges.push(LockEdge {
                    from_package: pkg.name.clone(),
                    from_version: pkg.version.clone(),
                    to_package: to_package.to_string(),
                    to_version: parts.next().map(str::to_string),
                });
            }
        }
        Ok(edges)
    }
}

/// Extracts a Cargo dependency's version requirement from either shape
/// `Cargo.toml` allows: a bare string (`foo = "1.2.3"`) or an inline table
/// (`foo = { version = "1.2.3", features = [...] }`).
///
/// Returns `None` for a path/git dependency with no `version` key — those
/// carry no registry version to drift-check against, so they are skipped
/// rather than fabricating a requirement.
fn cargo_dep_requirement(value: &toml::Value) -> Option<String> {
    match value {
        toml::Value::String(s) => Some(s.clone()),
        toml::Value::Table(t) => t.get("version")?.as_str().map(str::to_string),
        _ => None,
    }
}

/// [`ManifestParser`] for `package.json` / `package-lock.json`.
pub struct NpmManifestParser;

impl ManifestParser for NpmManifestParser {
    fn ecosystem(&self) -> &'static str {
        "npm"
    }

    fn parse_manifest(&self, content: &str) -> Result<Vec<DeclaredDep>, ManifestError> {
        #[derive(Deserialize, Default)]
        struct PackageJson {
            #[serde(default)]
            dependencies: BTreeMap<String, String>,
            #[serde(default, rename = "devDependencies")]
            dev_dependencies: BTreeMap<String, String>,
        }

        let pkg: PackageJson = serde_json::from_str(content)?;
        let mut deps: Vec<DeclaredDep> = pkg
            .dependencies
            .into_iter()
            .map(|(package, requirement)| DeclaredDep {
                package,
                requirement,
            })
            .collect();
        deps.extend(
            pkg.dev_dependencies
                .into_iter()
                .map(|(package, requirement)| DeclaredDep {
                    package,
                    requirement,
                }),
        );
        Ok(deps)
    }

    fn parse_lock(&self, content: &str) -> Result<Vec<LockedDep>, ManifestError> {
        // The `dependencies` map is the one shape stable across
        // `package-lock.json` `lockfileVersion`s 1-3 (v2/v3 add a `packages`
        // map keyed by node_modules path, but keep `dependencies` for
        // backward compatibility) — parsing it alone is sufficient for the
        // `(package, locked version)` surface this crate needs.
        #[derive(Deserialize, Default)]
        struct PackageLock {
            #[serde(default)]
            dependencies: BTreeMap<String, LockEntry>,
        }
        #[derive(Deserialize)]
        struct LockEntry {
            version: String,
        }

        let lock: PackageLock = serde_json::from_str(content)?;
        Ok(lock
            .dependencies
            .into_iter()
            .map(|(package, entry)| LockedDep {
                package,
                version: entry.version,
            })
            .collect())
    }
}

/// [`ManifestParser`] for `go.mod` / `go.sum`.
///
/// Both files are line-oriented, not TOML/JSON, so this hand-parses them
/// rather than pulling in a dedicated Go-modules crate — the grammar needed
/// (a `require` block or single-line `require` directives; `module version
/// hash` triples) is small and stable.
pub struct GoManifestParser;

impl ManifestParser for GoManifestParser {
    fn ecosystem(&self) -> &'static str {
        "go"
    }

    fn parse_manifest(&self, content: &str) -> Result<Vec<DeclaredDep>, ManifestError> {
        let mut deps = Vec::new();
        let mut in_require_block = false;

        for raw_line in content.lines() {
            let line = strip_go_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            if line == "require (" {
                in_require_block = true;
                continue;
            }
            if in_require_block && line == ")" {
                in_require_block = false;
                continue;
            }
            let entry = if let Some(rest) = line.strip_prefix("require ") {
                Some(rest)
            } else if in_require_block {
                Some(line)
            } else {
                None
            };
            if let Some((module, version)) = entry.and_then(parse_go_module_version) {
                deps.push(DeclaredDep {
                    package: module.to_string(),
                    requirement: version.to_string(),
                });
            }
        }
        Ok(deps)
    }

    fn parse_lock(&self, content: &str) -> Result<Vec<LockedDep>, ManifestError> {
        // go.sum carries one line per (module, version) AND one more per
        // (module, version, "/go.mod") for the module file hash alone — the
        // latter is deduplication noise for a drift check that only cares
        // about "which version is locked", so it is skipped. A `BTreeMap`
        // dedupes the two remaining lines (module zip hash + h1: hash
        // variants) that share one version.
        let mut by_module = BTreeMap::new();
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let (Some(module), Some(version)) = (parts.next(), parts.next()) else {
                continue;
            };
            if version.ends_with("/go.mod") {
                continue;
            }
            by_module.insert(module.to_string(), version.to_string());
        }
        Ok(by_module
            .into_iter()
            .map(|(package, version)| LockedDep { package, version })
            .collect())
    }
}

/// Strips a Go-style `//` line comment, if present, leaving the code part
/// (including a trailing `// indirect` annotation, which this treats as pure
/// comment — indirect-ness is not part of the version surface being
/// compared).
fn strip_go_comment(line: &str) -> &str {
    line.split("//").next().unwrap_or("")
}

/// Splits a `require` entry (`module version`) into its two whitespace-
/// separated tokens.
fn parse_go_module_version(entry: &str) -> Option<(&str, &str)> {
    let mut parts = entry.split_whitespace();
    let module = parts.next()?;
    let version = parts.next()?;
    Some((module, version))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn cargo_manifest_reads_bare_string_and_table_requirements() {
        let toml = r#"
[dependencies]
tokio = "1.40.0"
serde = { version = "1.0.200", features = ["derive"] }

[dev-dependencies]
pretty_assertions = "1.4.0"
"#;
        let mut deps = CargoManifestParser.parse_manifest(toml).unwrap();
        deps.sort_by(|a, b| a.package.cmp(&b.package));
        assert_eq!(
            deps,
            vec![
                DeclaredDep {
                    package: "pretty_assertions".into(),
                    requirement: "1.4.0".into(),
                },
                DeclaredDep {
                    package: "serde".into(),
                    requirement: "1.0.200".into(),
                },
                DeclaredDep {
                    package: "tokio".into(),
                    requirement: "1.40.0".into(),
                },
            ]
        );
    }

    #[test]
    fn cargo_manifest_skips_path_dependencies_with_no_version() {
        let toml = r#"
[dependencies]
local = { path = "../local" }
"#;
        let deps = CargoManifestParser.parse_manifest(toml).unwrap();
        assert!(deps.is_empty());
    }

    #[test]
    fn cargo_lock_reads_package_versions() {
        let lock = r#"
version = 4

[[package]]
name = "tokio"
version = "1.40.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let deps = CargoManifestParser.parse_lock(lock).unwrap();
        assert_eq!(
            deps,
            vec![LockedDep {
                package: "tokio".into(),
                version: "1.40.0".into(),
            }]
        );
    }

    #[test]
    fn cargo_lock_edges_read_dependency_arrays_with_and_without_versions() {
        // `dep-a` depends on `shared` (no version → single locked version) and
        // on `dep-b`; `dep-b` disambiguates a second `shared 2.0.0`.
        let lock = r#"
[[package]]
name = "dep-a"
version = "1.0.0"
dependencies = ["shared", "dep-b 0.5.0"]

[[package]]
name = "dep-b"
version = "0.5.0"
dependencies = ["shared 2.0.0"]

[[package]]
name = "shared"
version = "1.1.0"

[[package]]
name = "shared"
version = "2.0.0"
"#;
        let mut edges = CargoManifestParser.parse_lock_edges(lock).unwrap();
        edges.sort_by(|a, b| {
            (a.from_package.as_str(), a.to_package.as_str())
                .cmp(&(b.from_package.as_str(), b.to_package.as_str()))
        });
        assert_eq!(
            edges,
            vec![
                LockEdge {
                    from_package: "dep-a".into(),
                    from_version: "1.0.0".into(),
                    to_package: "dep-b".into(),
                    to_version: Some("0.5.0".into()),
                },
                LockEdge {
                    from_package: "dep-a".into(),
                    from_version: "1.0.0".into(),
                    to_package: "shared".into(),
                    to_version: None,
                },
                LockEdge {
                    from_package: "dep-b".into(),
                    from_version: "0.5.0".into(),
                    to_package: "shared".into(),
                    to_version: Some("2.0.0".into()),
                },
            ]
        );
    }

    #[test]
    fn npm_parse_lock_edges_defaults_to_empty_never_fabricated() {
        // The default trait method: an ecosystem this unit does not walk for
        // intra-lock edges reports ZERO, never a guessed edge.
        let json = r#"{ "dependencies": { "left-pad": { "version": "1.3.0" } } }"#;
        assert!(NpmManifestParser.parse_lock_edges(json).unwrap().is_empty());
    }

    #[test]
    fn cargo_lock_with_no_packages_parses_to_empty() {
        let lock = "version = 4\n";
        let deps = CargoManifestParser.parse_lock(lock).unwrap();
        assert!(deps.is_empty());
    }

    #[test]
    fn npm_manifest_reads_dependencies_and_dev_dependencies() {
        let json = r#"{
            "dependencies": { "left-pad": "^1.3.0" },
            "devDependencies": { "vite": "^5.0.0" }
        }"#;
        let mut deps = NpmManifestParser.parse_manifest(json).unwrap();
        deps.sort_by(|a, b| a.package.cmp(&b.package));
        assert_eq!(
            deps,
            vec![
                DeclaredDep {
                    package: "left-pad".into(),
                    requirement: "^1.3.0".into(),
                },
                DeclaredDep {
                    package: "vite".into(),
                    requirement: "^5.0.0".into(),
                },
            ]
        );
    }

    #[test]
    fn npm_lock_reads_locked_versions() {
        let json = r#"{
            "dependencies": { "left-pad": { "version": "1.3.0" } }
        }"#;
        let deps = NpmManifestParser.parse_lock(json).unwrap();
        assert_eq!(
            deps,
            vec![LockedDep {
                package: "left-pad".into(),
                version: "1.3.0".into(),
            }]
        );
    }

    #[test]
    fn go_manifest_reads_single_line_and_block_requires() {
        let go_mod = r#"
module github.com/hylla-io/example

go 1.23

require github.com/single/dep v1.2.3

require (
	github.com/block/one v0.9.0
	github.com/block/two v2.0.0 // indirect
)
"#;
        let mut deps = GoManifestParser.parse_manifest(go_mod).unwrap();
        deps.sort_by(|a, b| a.package.cmp(&b.package));
        assert_eq!(
            deps,
            vec![
                DeclaredDep {
                    package: "github.com/block/one".into(),
                    requirement: "v0.9.0".into(),
                },
                DeclaredDep {
                    package: "github.com/block/two".into(),
                    requirement: "v2.0.0".into(),
                },
                DeclaredDep {
                    package: "github.com/single/dep".into(),
                    requirement: "v1.2.3".into(),
                },
            ]
        );
    }

    #[test]
    fn go_sum_dedupes_module_and_go_mod_hash_lines() {
        let go_sum = "github.com/single/dep v1.2.3 h1:abc=\n\
                       github.com/single/dep v1.2.3/go.mod h1:def=\n";
        let deps = GoManifestParser.parse_lock(go_sum).unwrap();
        assert_eq!(
            deps,
            vec![LockedDep {
                package: "github.com/single/dep".into(),
                version: "v1.2.3".into(),
            }]
        );
    }
}
