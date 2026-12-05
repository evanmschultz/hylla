//! [`PdmManifestParser`]: `pyproject.toml` / `pdm.lock`.
//!
//! `pdm.lock` is TOML, read with serde as the poetry reader does. Each
//! `[[package]]` has a name, a version and its dependencies as PEP 508 strings
//! (`"idna<4,>=2.5"`, `"Brotli; implementation_name == 'cpython'"`). A package
//! locked with extras is written again under the same name and version, with
//! the extras' dependencies and a dependency on itself.
//!
//! pdm installs a dependency as the package its lock holds under that name,
//! so a dependency goes to the one version locked for its name. A name locked
//! at several versions, or at none, leaves the dependency unresolved.
//!
//! Lock format 4 (`[metadata] lock_version = "4.x"`) is read; every other is
//! refused with [`ManifestError::UnsupportedLockVersion`].

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::manifest::{
    DeclaredDep, GraphBuilder, LockEdge, LockFileHash, LockGraph, LockedDep, ManifestError,
    ManifestParser, PoetryManifestParser, pep503_normalize,
};
use crate::source::LockSource;

/// The lockfile name every error of this reader carries.
const FORMAT: &str = "pdm.lock";

/// [`ManifestParser`] for `pyproject.toml` / `pdm.lock`.
///
/// pdm installs from PyPI, so its packages share the `pypi` ecosystem with
/// poetry's, under the same PEP 503 names.
pub struct PdmManifestParser;

#[derive(Deserialize)]
struct PdmLock {
    metadata: Option<PdmMetadata>,
    #[serde(default)]
    package: Vec<PdmPackage>,
}

#[derive(Deserialize)]
struct PdmMetadata {
    lock_version: Option<toml::Value>,
}

#[derive(Deserialize)]
struct PdmPackage {
    name: String,
    version: String,
    #[serde(default)]
    dependencies: Vec<String>,
    git: Option<String>,
    revision: Option<String>,
    path: Option<String>,
    url: Option<String>,
    #[serde(default)]
    files: Vec<LockFileHash>,
}

impl PdmPackage {
    /// pdm names no index in the lock: a package with no `git`, `path` or
    /// `url` came from the index the project's settings name.
    fn lock_source(&self) -> LockSource {
        match (&self.git, &self.revision, &self.path, &self.url) {
            (Some(git), Some(commit), _, _) => LockSource::Git {
                url: git.split(['?', '#']).next().unwrap_or_default().to_owned(),
                commit: commit.clone(),
            },
            (Some(git), None, _, _) => LockSource::Other(git.clone()),
            (None, _, Some(path), _) => LockSource::Path(Some(path.clone())),
            (None, _, None, Some(url)) => LockSource::Other(url.clone()),
            (None, _, None, None) => LockSource::ASSUMED,
        }
    }
}

impl ManifestParser for PdmManifestParser {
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
        let lock: PdmLock = toml::from_str(content)?;
        check_version(lock.metadata.as_ref())?;
        let mut versions: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for package in &lock.package {
            let locked = versions.entry(pep503_normalize(&package.name)).or_default();
            if !locked.contains(&package.version.as_str()) {
                locked.push(&package.version);
            }
        }
        let mut graph = GraphBuilder::default();
        for package in &lock.package {
            let name = pep503_normalize(&package.name);
            graph.pin(
                &name,
                &package.version,
                package.lock_source(),
                package
                    .files
                    .iter()
                    .filter_map(|f| f.hash.clone())
                    .collect(),
            );
            for spec in &package.dependencies {
                let child = pep503_normalize(pep508_name(spec));
                // An extras entry depends on its own base package.
                if child.is_empty() || child == name {
                    continue;
                }
                match versions.get(&child).map(Vec::as_slice) {
                    Some([only]) => graph.edge(&name, &package.version, &child, only),
                    _ => graph.unresolved(&name, &package.version, &child, spec),
                }
            }
        }
        Ok(graph.finish())
    }
}

/// Refuses a lock whose `lock_version` is absent or not 4.x.
fn check_version(metadata: Option<&PdmMetadata>) -> Result<(), ManifestError> {
    let version = metadata.and_then(|m| m.lock_version.as_ref());
    match version.and_then(toml::Value::as_str) {
        Some(text) if text.split('.').next() == Some("4") => Ok(()),
        _ => Err(ManifestError::UnsupportedLockVersion {
            format: FORMAT,
            version: version.map_or_else(
                || "absent".to_owned(),
                |v| match v.as_str() {
                    Some(text) => text.to_owned(),
                    None => v.to_string(),
                },
            ),
        }),
    }
}

/// The project name a PEP 508 requirement opens with.
fn pep508_name(spec: &str) -> &str {
    let spec = spec.trim_start();
    let end = spec
        .find(|c: char| "<>=!~[(;@ ".contains(c))
        .unwrap_or(spec.len());
    &spec[..end]
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// A lock in pdm's documented shape, with an extras entry.
    const LOCK: &str = r#"# This file is @generated by PDM.
[metadata]
groups = ["default"]
strategy = ["inherit_metadata"]
lock_version = "4.5.0"
content_hash = "sha256:0000"

[[package]]
name = "requests"
version = "2.32.3"
requires_python = ">=3.8"
summary = "Python HTTP for Humans."
groups = ["default"]
dependencies = [
    "certifi>=2017.4.17",
    "charset-normalizer<4,>=2",
    "idna<4,>=2.5",
    "urllib3<3,>=1.21.1",
]
files = [
    {file = "requests-2.32.3.tar.gz", hash = "sha256:0000"},
]

[[package]]
name = "requests"
version = "2.32.3"
extras = ["socks"]
groups = ["default"]
dependencies = [
    "PySocks!=1.5.7,>=1.5.6",
    "requests==2.32.3",
]

[[package]]
name = "pysocks"
version = "1.7.1"

[[package]]
name = "certifi"
version = "2024.8.30"

[[package]]
name = "charset-normalizer"
version = "3.4.0"

[[package]]
name = "idna"
version = "3.10"

[[package]]
name = "urllib3"
version = "2.2.3"
dependencies = [
    "brotli>=1.0.9; platform_python_implementation == \"CPython\"",
]
"#;

    #[test]
    fn pdm_lock_reads_each_package_once() {
        let pins: Vec<_> = PdmManifestParser
            .parse_lock(LOCK)
            .unwrap()
            .into_iter()
            .map(|d| (d.package, d.version))
            .collect();
        let want: Vec<(String, String)> = [
            ("certifi", "2024.8.30"),
            ("charset-normalizer", "3.4.0"),
            ("idna", "3.10"),
            ("pysocks", "1.7.1"),
            ("requests", "2.32.3"),
            ("urllib3", "2.2.3"),
        ]
        .into_iter()
        .map(|(p, v)| (p.into(), v.into()))
        .collect();
        assert_eq!(pins, want);
    }

    /// Each requirement string names its child, which is the one version
    /// locked for that name; the extras entry's own base is no edge. A child
    /// the lock does not hold is unresolved, with its requirement string.
    #[test]
    fn pdm_lock_edges_go_to_the_one_version_locked_for_each_name() {
        let graph = PdmManifestParser.parse_lock_graph(LOCK).unwrap();
        let edges: Vec<_> = graph
            .edges
            .into_iter()
            .map(|e| (e.from_package, e.to_package, e.to_version))
            .collect();
        let want: Vec<(String, String, String)> = [
            ("requests", "certifi", "2024.8.30"),
            ("requests", "charset-normalizer", "3.4.0"),
            ("requests", "idna", "3.10"),
            ("requests", "pysocks", "1.7.1"),
            ("requests", "urllib3", "2.2.3"),
        ]
        .into_iter()
        .map(|(f, t, v)| (f.into(), t.into(), v.into()))
        .collect();
        assert_eq!(edges, want);
        let unresolved: Vec<_> = graph
            .unresolved
            .into_iter()
            .map(|u| (u.from_package, u.dependency, u.requested))
            .collect();
        assert_eq!(
            unresolved,
            vec![(
                "urllib3".to_owned(),
                "brotli".to_owned(),
                "brotli>=1.0.9; platform_python_implementation == \"CPython\"".to_owned()
            )]
        );
    }

    /// A name locked at two versions does not settle which one a range means.
    #[test]
    fn a_name_locked_at_two_versions_leaves_the_dependency_unresolved() {
        let lock = "[metadata]\nlock_version = \"4.5.0\"\n\n[[package]]\nname = \"app\"\nversion = \"1.0\"\ndependencies = [\"numpy>=1\"]\n\n[[package]]\nname = \"numpy\"\nversion = \"1.26.4\"\nmarker = \"python_version < '3.13'\"\n\n[[package]]\nname = \"numpy\"\nversion = \"2.1.0\"\nmarker = \"python_version >= '3.13'\"\n";
        let graph = PdmManifestParser.parse_lock_graph(lock).unwrap();
        assert!(graph.edges.is_empty(), "{:?}", graph.edges);
        assert_eq!(graph.unresolved.len(), 1, "{:?}", graph.unresolved);
        assert_eq!(graph.unresolved[0].requested, "numpy>=1");
    }

    #[test]
    fn a_lock_version_other_than_4_is_refused_naming_it() {
        for (lock, want) in [
            ("[metadata]\nlock_version = \"3.1\"\n", "3.1"),
            ("[metadata]\ngroups = [\"default\"]\n", "absent"),
            ("[[package]]\nname = \"a\"\nversion = \"1\"\n", "absent"),
        ] {
            let err = PdmManifestParser.parse_lock(lock).unwrap_err();
            assert!(
                matches!(
                    &err,
                    ManifestError::UnsupportedLockVersion { format: "pdm.lock", version }
                        if version == want
                ),
                "{lock}: {err:?}"
            );
        }
    }

    #[test]
    fn a_requirement_names_its_project() {
        for (spec, want) in [
            ("idna<4,>=2.5", "idna"),
            ("requests[socks]==2.32.3", "requests"),
            ("Brotli; implementation_name == 'cpython'", "Brotli"),
            ("pkg @ https://example.com/pkg.whl", "pkg"),
            ("plain", "plain"),
        ] {
            assert_eq!(pep508_name(spec), want, "{spec}");
        }
    }
}
