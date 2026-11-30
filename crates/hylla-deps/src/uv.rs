//! [`UvManifestParser`]: `pyproject.toml` / `uv.lock`.
//!
//! `uv.lock` is TOML, read with serde as the poetry reader does. Each
//! `[[package]]` has a name, a version, a source and its dependencies, each a
//! table `{ name, version?, marker? }`, in `dependencies` and in the groups of
//! `optional-dependencies` and `dev-dependencies`. The root project is the
//! package whose source is `{ editable = "." }` or `{ virtual = "." }`; its
//! `[package.metadata]` records what it declares. A package with no version
//! (a virtual root) pins nothing and gives no edge.
//!
//! Lock version 1 is read; every other version is refused with
//! [`ManifestError::UnsupportedLockVersion`].

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::manifest::{
    DeclaredDep, LockEdge, LockGraph, LockedDep, ManifestError, ManifestParser,
    PoetryManifestParser, pep503_normalize,
};

/// The lockfile name every error of this reader carries.
const FORMAT: &str = "uv.lock";

/// [`ManifestParser`] for `pyproject.toml` / `uv.lock`.
///
/// uv installs from PyPI, so its packages share the `pypi` ecosystem with
/// poetry's, under the same PEP 503 names.
pub struct UvManifestParser;

#[derive(Deserialize)]
struct UvLock {
    version: Option<toml::Value>,
    #[serde(default)]
    package: Vec<UvPackage>,
}

#[derive(Deserialize)]
struct UvPackage {
    name: String,
    version: Option<String>,
    #[serde(default)]
    source: BTreeMap<String, toml::Value>,
    #[serde(default, rename = "resolution-markers")]
    resolution_markers: Vec<String>,
    #[serde(default)]
    dependencies: Vec<UvDep>,
    #[serde(default, rename = "optional-dependencies")]
    optional_dependencies: BTreeMap<String, Vec<UvDep>>,
    #[serde(default, rename = "dev-dependencies")]
    dev_dependencies: BTreeMap<String, Vec<UvDep>>,
    #[serde(default)]
    metadata: UvMetadata,
}

#[derive(Deserialize)]
struct UvDep {
    name: String,
    version: Option<String>,
    marker: Option<String>,
}

#[derive(Deserialize, Default)]
struct UvMetadata {
    #[serde(default, rename = "requires-dist")]
    requires_dist: Vec<UvRequirement>,
    #[serde(default, rename = "requires-dev")]
    requires_dev: BTreeMap<String, Vec<UvRequirement>>,
}

#[derive(Deserialize)]
struct UvRequirement {
    name: String,
    specifier: Option<String>,
}

impl ManifestParser for UvManifestParser {
    fn ecosystem(&self) -> &'static str {
        "pypi"
    }

    fn parse_manifest(&self, content: &str) -> Result<Vec<DeclaredDep>, ManifestError> {
        PoetryManifestParser.parse_manifest(content)
    }

    fn parse_lock(&self, content: &str) -> Result<Vec<LockedDep>, ManifestError> {
        Ok(self.parse_lock_graph(content)?.packages)
    }

    fn parse_lock_edges(&self, content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        Ok(self.parse_lock_graph(content)?.edges)
    }

    fn parse_lock_graph(&self, content: &str) -> Result<LockGraph, ManifestError> {
        let packages = read(content)?;
        let mut by_name: BTreeMap<String, Vec<&UvPackage>> = BTreeMap::new();
        for package in packages.iter().filter(|p| p.version.is_some()) {
            by_name
                .entry(pep503_normalize(&package.name))
                .or_default()
                .push(package);
        }
        let mut pins = BTreeSet::new();
        let mut edges = BTreeSet::new();
        for package in &packages {
            let Some(version) = &package.version else {
                continue;
            };
            let name = pep503_normalize(&package.name);
            pins.insert((name.clone(), version.clone()));
            let groups = package
                .optional_dependencies
                .values()
                .chain(package.dev_dependencies.values());
            for dep in package.dependencies.iter().chain(groups.flatten()) {
                let to_package = pep503_normalize(&dep.name);
                let to_version = resolve(&by_name, &to_package, dep);
                edges.insert((name.clone(), version.clone(), to_package, to_version));
            }
        }
        Ok(LockGraph {
            packages: pins
                .into_iter()
                .map(|(package, version)| LockedDep { package, version })
                .collect(),
            edges: edges
                .into_iter()
                .map(
                    |(from_package, from_version, to_package, to_version)| LockEdge {
                        from_package,
                        from_version,
                        to_package,
                        to_version,
                    },
                )
                .collect(),
            unresolved: Vec::new(),
        })
    }
}

impl UvManifestParser {
    /// Reads the root project's declared dependencies and dev dependencies
    /// from its `[package.metadata]`. A requirement with no specifier is
    /// declared as `""`.
    ///
    /// # Errors
    ///
    /// The same as [`ManifestParser::parse_lock`].
    pub fn parse_lock_declared(&self, content: &str) -> Result<Vec<DeclaredDep>, ManifestError> {
        let packages = read(content)?;
        let mut declared = Vec::new();
        for root in packages.iter().filter(|p| is_root(p)) {
            let dev = root.metadata.requires_dev.values().flatten();
            for requirement in root.metadata.requires_dist.iter().chain(dev) {
                declared.push(DeclaredDep {
                    package: pep503_normalize(&requirement.name),
                    requirement: requirement.specifier.clone().unwrap_or_default(),
                });
            }
        }
        Ok(declared)
    }
}

fn read(content: &str) -> Result<Vec<UvPackage>, ManifestError> {
    let lock: UvLock = toml::from_str(content)?;
    match lock.version {
        Some(toml::Value::Integer(1)) => Ok(lock.package),
        other => Err(ManifestError::UnsupportedLockVersion {
            format: FORMAT,
            version: other.map_or_else(|| "absent".to_owned(), |v| v.to_string()),
        }),
    }
}

fn is_root(package: &UvPackage) -> bool {
    ["editable", "virtual"]
        .iter()
        .any(|kind| package.source.get(*kind).and_then(toml::Value::as_str) == Some("."))
}

/// The locked version a dependency names: its own `version` when uv wrote one,
/// else the one package of that name, else the one whose resolution markers
/// hold the dependency's marker. `None` when no package or several match, so
/// the graph reports it unresolved rather than guess.
fn resolve(by_name: &BTreeMap<String, Vec<&UvPackage>>, name: &str, dep: &UvDep) -> Option<String> {
    if let Some(version) = &dep.version {
        return Some(version.clone());
    }
    let candidates = by_name.get(name)?;
    let chosen = match candidates.as_slice() {
        [only] => only,
        many => {
            let marker = dep.marker.as_deref()?;
            let mut hits = many
                .iter()
                .filter(|p| p.resolution_markers.iter().any(|m| m == marker));
            match (hits.next(), hits.next()) {
                (Some(one), None) => one,
                _ => return None,
            }
        }
    };
    chosen.version.clone()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    type Pin = (String, String);
    type Edge = (String, String, Option<String>);

    fn pins(lock: &str) -> Vec<Pin> {
        let mut out: Vec<_> = UvManifestParser
            .parse_lock(lock)
            .unwrap()
            .into_iter()
            .map(|d| (d.package, d.version))
            .collect();
        out.sort();
        out
    }

    fn edges(lock: &str) -> Vec<Edge> {
        let mut out: Vec<_> = UvManifestParser
            .parse_lock_edges(lock)
            .unwrap()
            .into_iter()
            .map(|e| (e.from_package, e.to_package, e.to_version))
            .collect();
        out.sort();
        out
    }

    fn pin(p: &str, v: &str) -> Pin {
        (p.into(), v.into())
    }

    fn edge(from: &str, to: &str, v: Option<&str>) -> Edge {
        (from.into(), to.into(), v.map(Into::into))
    }

    /// A lock in uv's documented shape: an editable root with optional and dev
    /// groups, a package forked across two Python versions, and a dependency
    /// that names the fork only by its marker.
    const LOCK: &str = r#"version = 1
requires-python = ">=3.12"
resolution-markers = [
    "python_full_version >= '3.13'",
    "python_full_version < '3.13'",
]

[[package]]
name = "app"
version = "0.1.0"
source = { editable = "." }
dependencies = [
    { name = "requests" },
    { name = "numpy", version = "2.1.0", source = { registry = "https://pypi.org/simple" }, marker = "python_full_version >= '3.13'" },
    { name = "numpy", version = "1.26.4", source = { registry = "https://pypi.org/simple" }, marker = "python_full_version < '3.13'" },
]

[package.optional-dependencies]
cli = [
    { name = "click" },
]

[package.dev-dependencies]
dev = [
    { name = "pytest" },
]

[package.metadata]
requires-dist = [
    { name = "requests", specifier = ">=2.31" },
    { name = "numpy" },
    { name = "click", marker = "extra == 'cli'", specifier = ">=8" },
]

[package.metadata.requires-dev]
dev = [{ name = "pytest", specifier = ">=8" }]

[[package]]
name = "requests"
version = "2.32.3"
source = { registry = "https://pypi.org/simple" }
dependencies = [
    { name = "charset-normalizer" },
    { name = "idna" },
]

[[package]]
name = "charset-normalizer"
version = "3.4.0"
source = { registry = "https://pypi.org/simple" }

[[package]]
name = "idna"
version = "3.10"
source = { registry = "https://pypi.org/simple" }

[[package]]
name = "numpy"
version = "2.1.0"
source = { registry = "https://pypi.org/simple" }
resolution-markers = ["python_full_version >= '3.13'"]

[[package]]
name = "numpy"
version = "1.26.4"
source = { registry = "https://pypi.org/simple" }
resolution-markers = ["python_full_version < '3.13'"]

[[package]]
name = "scipy"
version = "1.14.0"
source = { registry = "https://pypi.org/simple" }
dependencies = [
    { name = "numpy", marker = "python_full_version < '3.13'" },
    { name = "numpy" },
]

[[package]]
name = "click"
version = "8.1.7"
source = { registry = "https://pypi.org/simple" }

[[package]]
name = "pytest"
version = "8.3.3"
source = { registry = "https://pypi.org/simple" }
"#;

    #[test]
    fn uv_lock_reads_every_package() {
        assert_eq!(
            pins(LOCK),
            vec![
                pin("app", "0.1.0"),
                pin("charset-normalizer", "3.4.0"),
                pin("click", "8.1.7"),
                pin("idna", "3.10"),
                pin("numpy", "1.26.4"),
                pin("numpy", "2.1.0"),
                pin("pytest", "8.3.3"),
                pin("requests", "2.32.3"),
                pin("scipy", "1.14.0"),
            ]
        );
    }

    /// A dependency resolves by its own version, else by the one package of its
    /// name, else by the fork its marker names; with neither it stays open.
    #[test]
    fn uv_lock_edges_resolve_by_version_name_or_marker() {
        assert_eq!(
            edges(LOCK),
            vec![
                edge("app", "click", Some("8.1.7")),
                edge("app", "numpy", Some("1.26.4")),
                edge("app", "numpy", Some("2.1.0")),
                edge("app", "pytest", Some("8.3.3")),
                edge("app", "requests", Some("2.32.3")),
                edge("requests", "charset-normalizer", Some("3.4.0")),
                edge("requests", "idna", Some("3.10")),
                edge("scipy", "numpy", None),
                edge("scipy", "numpy", Some("1.26.4")),
            ]
        );
    }

    #[test]
    fn the_root_project_gives_the_declared_dependencies() {
        let mut declared = UvManifestParser.parse_lock_declared(LOCK).unwrap();
        declared.sort_by(|a, b| a.package.cmp(&b.package));
        let dep = |package: &str, requirement: &str| DeclaredDep {
            package: package.into(),
            requirement: requirement.into(),
        };
        assert_eq!(
            declared,
            vec![
                dep("click", ">=8"),
                dep("numpy", ""),
                dep("pytest", ">=8"),
                dep("requests", ">=2.31"),
            ]
        );
    }

    /// A virtual root has no version: it pins nothing, yet it declares.
    #[test]
    fn a_virtual_root_pins_nothing_and_still_declares() {
        let lock = "version = 1\n\n[[package]]\nname = \"ws\"\nsource = { virtual = \".\" }\ndependencies = [{ name = \"Six\" }]\n\n[package.metadata]\nrequires-dist = [{ name = \"Six\", specifier = \"==1.17.0\" }]\n\n[[package]]\nname = \"six\"\nversion = \"1.17.0\"\nsource = { registry = \"https://pypi.org/simple\" }\n";
        assert_eq!(pins(lock), vec![pin("six", "1.17.0")]);
        assert!(edges(lock).is_empty());
        assert_eq!(
            UvManifestParser.parse_lock_declared(lock).unwrap(),
            vec![DeclaredDep {
                package: "six".into(),
                requirement: "==1.17.0".into(),
            }]
        );
    }

    #[test]
    fn an_unknown_lock_version_is_refused_naming_it() {
        for (lock, want) in [
            ("version = 2\n", "2"),
            ("requires-python = \">=3.12\"\n", "absent"),
        ] {
            let err = UvManifestParser.parse_lock(lock).unwrap_err();
            assert!(
                matches!(
                    &err,
                    ManifestError::UnsupportedLockVersion { format: "uv.lock", version }
                        if version == want
                ),
                "{lock}: {err:?}"
            );
        }
    }
}
