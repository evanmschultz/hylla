//! [`UvManifestParser`]: `pyproject.toml` / `uv.lock`.
//!
//! `uv.lock` is TOML, read with serde as the poetry reader does. Each
//! `[[package]]` has a name, a version, a source and its dependencies, each a
//! table `{ name, version?, marker? }`, in `dependencies` and in the groups of
//! `optional-dependencies` and `dev-dependencies`. The root project is the
//! package whose source is `{ editable = "." }` or `{ virtual = "." }`; its
//! `[package.metadata]` records what it declares. A package with no version
//! (a project whose version is dynamic) pins nothing and starts no edge; a
//! dependency it requires that the lock pins is resolved.
//!
//! uv writes a dependency's `version` only when several versions of that
//! name are locked; with none written, the dependency is the one version
//! locked. A dependency the lock does not settle so is unresolved.
//!
//! Lock version 1 is read; every other version is refused with
//! [`ManifestError::UnsupportedLockVersion`].

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::manifest::{
    DeclaredDep, GraphBuilder, LockEdge, LockFileHash, LockGraph, LockedDep, ManifestError,
    ManifestParser, PoetryManifestParser, pep503_normalize,
};
use crate::source::{LockSource, git_at_commit, registry_id};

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
    #[serde(default)]
    dependencies: Vec<UvDep>,
    #[serde(default, rename = "optional-dependencies")]
    optional_dependencies: BTreeMap<String, Vec<UvDep>>,
    #[serde(default, rename = "dev-dependencies")]
    dev_dependencies: BTreeMap<String, Vec<UvDep>>,
    #[serde(default)]
    metadata: UvMetadata,
    sdist: Option<LockFileHash>,
    #[serde(default)]
    wheels: Vec<LockFileHash>,
}

impl UvPackage {
    /// The source table's one key: `registry` (an index URL, or a folder
    /// of files), `git` (`<url>?<ref>#<commit>`), a local `path`,
    /// `directory`, `editable` or `virtual`, or a remote `url`.
    fn lock_source(&self) -> LockSource {
        let get = |key: &str| self.source.get(key).and_then(toml::Value::as_str);
        if let Some(registry) = get("registry") {
            return if registry.contains("://") {
                LockSource::Registry(registry_id(registry))
            } else {
                LockSource::Path(Some(registry.to_owned()))
            };
        }
        if let Some(git) = get("git") {
            return git_at_commit(git).unwrap_or_else(|| LockSource::Other(git.to_owned()));
        }
        let local = ["path", "directory", "editable", "virtual"]
            .iter()
            .find_map(|key| get(key));
        if let Some(folder) = local {
            return LockSource::Path(Some(folder.to_owned()));
        }
        match get("url") {
            Some(url) => LockSource::Other(url.to_owned()),
            None => LockSource::ASSUMED,
        }
    }

    /// The hash of the source archive, then of each wheel.
    fn checksums(&self) -> Vec<String> {
        self.sdist
            .iter()
            .chain(&self.wheels)
            .filter_map(|file| file.hash.clone())
            .collect()
    }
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
        let mut by_name: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for package in &packages {
            if let Some(version) = &package.version {
                by_name
                    .entry(pep503_normalize(&package.name))
                    .or_default()
                    .push(version);
            }
        }
        let mut graph = GraphBuilder::default();
        for package in &packages {
            let name = pep503_normalize(&package.name);
            let version = package.version.as_deref().unwrap_or_default();
            if !version.is_empty() {
                graph.pin(&name, version, package.lock_source(), package.checksums());
            }
            let groups = package
                .optional_dependencies
                .values()
                .chain(package.dev_dependencies.values());
            for dep in package.dependencies.iter().chain(groups.flatten()) {
                let to_package = pep503_normalize(&dep.name);
                let locked = by_name
                    .get(&to_package)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let to_version = match (&dep.version, locked) {
                    (Some(stated), _) => {
                        locked.contains(&stated.as_str()).then_some(stated.as_str())
                    }
                    (None, [only]) => Some(*only),
                    (None, _) => None,
                };
                let target = to_version.map(|v| (to_package.as_str(), v));
                graph.required(&name, version, &to_package, &requested(dep), target);
            }
        }
        Ok(graph.finish())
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

/// A dependency's request as uv writes it: its version, then its marker.
fn requested(dep: &UvDep) -> String {
    match (&dep.version, &dep.marker) {
        (Some(version), Some(marker)) => format!("{version}; {marker}"),
        (Some(version), None) => version.clone(),
        (None, Some(marker)) => format!("; {marker}"),
        (None, None) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    type Pin = (String, String);
    type Edge = (String, String, String);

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

    fn edge(from: &str, to: &str, v: &str) -> Edge {
        (from.into(), to.into(), v.into())
    }

    fn unresolved(lock: &str) -> Vec<(String, String, String, String)> {
        UvManifestParser
            .parse_lock_graph(lock)
            .unwrap()
            .unresolved
            .into_iter()
            .map(|u| (u.from_package, u.from_version, u.dependency, u.requested))
            .collect()
    }

    /// A lock in uv's documented shape: an editable root with optional and dev
    /// groups, a package forked across two Python versions, and dependencies
    /// that name the fork only by a marker, or not at all.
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
    /// name. With several locked and no version written, a marker does not
    /// settle it: the dependency is unresolved, with its request.
    #[test]
    fn uv_lock_edges_resolve_by_version_or_the_one_package_of_the_name() {
        assert_eq!(
            edges(LOCK),
            vec![
                edge("app", "click", "8.1.7"),
                edge("app", "numpy", "1.26.4"),
                edge("app", "numpy", "2.1.0"),
                edge("app", "pytest", "8.3.3"),
                edge("app", "requests", "2.32.3"),
                edge("requests", "charset-normalizer", "3.4.0"),
                edge("requests", "idna", "3.10"),
            ]
        );
        let scipy = |requested: &str| {
            (
                "scipy".to_owned(),
                "1.14.0".to_owned(),
                "numpy".to_owned(),
                requested.to_owned(),
            )
        };
        assert_eq!(
            unresolved(LOCK),
            vec![scipy(""), scipy("; python_full_version < '3.13'")]
        );
    }

    /// A version written that the lock does not pin gives no edge.
    #[test]
    fn a_stated_version_the_lock_does_not_pin_is_unresolved() {
        let lock = "version = 1\n\n[[package]]\nname = \"a\"\nversion = \"1.0.0\"\nsource = { registry = \"https://pypi.org/simple\" }\ndependencies = [{ name = \"b\", version = \"2.0.0\" }]\n\n[[package]]\nname = \"b\"\nversion = \"1.0.0\"\nsource = { registry = \"https://pypi.org/simple\" }\n";
        assert!(edges(lock).is_empty());
        assert_eq!(
            unresolved(lock),
            vec![("a".into(), "1.0.0".into(), "b".into(), "2.0.0".into())]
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

    /// A root with no version pins nothing and starts no edge, yet it
    /// declares, and a dependency it requires that the lock pins is resolved.
    #[test]
    fn a_root_with_no_version_pins_nothing_and_its_pinned_requests_are_resolved() {
        let lock = "version = 1\n\n[[package]]\nname = \"ws\"\nsource = { virtual = \".\" }\ndependencies = [{ name = \"Six\" }]\n\n[package.metadata]\nrequires-dist = [{ name = \"Six\", specifier = \"==1.17.0\" }]\n\n[[package]]\nname = \"six\"\nversion = \"1.17.0\"\nsource = { registry = \"https://pypi.org/simple\" }\n";
        assert_eq!(pins(lock), vec![pin("six", "1.17.0")]);
        assert!(edges(lock).is_empty());
        assert!(unresolved(lock).is_empty(), "{:?}", unresolved(lock));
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
