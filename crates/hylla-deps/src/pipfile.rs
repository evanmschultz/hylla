//! [`PipenvManifestParser`]: `Pipfile.lock`.
//!
//! `Pipfile.lock` is JSON: `_meta` holds `pipfile-spec`, and `default`
//! and `develop` each map a package name to its entry, whose `version` is
//! `==` and the pinned version. A package from git or a local path has no
//! `version` and pins nothing.
//!
//! The format records no dependency graph: it lists which packages are
//! installed, never which one needs which. So this reader gives packages and
//! no edge, as `go.sum`'s does, and nothing unresolved.
//!
//! `pipfile-spec` 6 is read; every other is refused with
//! [`ManifestError::UnsupportedLockVersion`].

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use crate::manifest::{
    DeclaredDep, GraphBuilder, LockGraph, LockedDep, ManifestError, ManifestParser,
    pep503_normalize,
};
use crate::source::{LockSource, registry_id};

/// The lockfile name every error of this reader carries.
const FORMAT: &str = "Pipfile.lock";

/// [`ManifestParser`] for `Pipfile.lock`: packages only, since the format
/// records no edges.
///
/// pipenv installs from PyPI, so its packages share the `pypi` ecosystem
/// with poetry's, under the same PEP 503 names. Its manifest, the `Pipfile`,
/// is not read.
pub struct PipenvManifestParser;

#[derive(Deserialize)]
struct RawLock {
    #[serde(rename = "_meta", default)]
    meta: Option<RawMeta>,
    #[serde(default)]
    default: BTreeMap<String, RawPackage>,
    #[serde(default)]
    develop: BTreeMap<String, RawPackage>,
}

#[derive(Deserialize)]
struct RawMeta {
    #[serde(rename = "pipfile-spec")]
    pipfile_spec: Option<Value>,
    #[serde(default)]
    sources: Vec<RawSource>,
}

/// One package index the lock names.
#[derive(Deserialize)]
struct RawSource {
    name: String,
    url: String,
}

#[derive(Deserialize)]
struct RawPackage {
    version: Option<String>,
    #[serde(default)]
    hashes: Vec<String>,
    /// The name of the index in `_meta.sources` the package came from.
    index: Option<String>,
}

/// The registry of the index a package names; one that names none, or an
/// index the lock does not list, names no registry.
fn index_source(index: Option<&str>, sources: &[RawSource]) -> LockSource {
    index
        .and_then(|name| sources.iter().find(|s| s.name == name))
        .map_or(LockSource::ASSUMED, |s| {
            LockSource::Registry(registry_id(&s.url))
        })
}

impl ManifestParser for PipenvManifestParser {
    fn ecosystem(&self) -> &'static str {
        "pypi"
    }

    /// A `Pipfile` is not read: it declares nothing here.
    fn parse_manifest(&self, _content: &str) -> Result<Vec<DeclaredDep>, ManifestError> {
        Ok(Vec::new())
    }

    fn parse_lock(&self, content: &str) -> Result<Vec<LockedDep>, ManifestError> {
        Ok(self.parse_lock_graph(content)?.packages)
    }

    fn parse_lock_graph(&self, content: &str) -> Result<LockGraph, ManifestError> {
        let raw: RawLock = serde_json::from_str(content)?;
        let (spec, sources) = raw
            .meta
            .map_or((None, Vec::new()), |m| (m.pipfile_spec, m.sources));
        if spec.as_ref().and_then(Value::as_u64) != Some(6) {
            return Err(ManifestError::UnsupportedLockVersion {
                format: FORMAT,
                version: spec.map_or_else(|| "absent".to_owned(), |v| v.to_string()),
            });
        }
        let mut graph = GraphBuilder::default();
        for (name, package) in raw.default.iter().chain(&raw.develop) {
            let Some(version) = &package.version else {
                continue;
            };
            let version =
                version
                    .strip_prefix("==")
                    .ok_or_else(|| ManifestError::InvalidLockEntry {
                        format: FORMAT,
                        entry: name.clone(),
                        detail: format!("version {version:?} is not `==` and a version"),
                    })?;
            graph.pin(
                &pep503_normalize(name),
                version,
                index_source(package.index.as_deref(), &sources),
                package.hashes.clone(),
            );
        }
        Ok(graph.finish())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn pins(lock: &str) -> Vec<(String, String)> {
        PipenvManifestParser
            .parse_lock(lock)
            .unwrap()
            .into_iter()
            .map(|p| (p.package, p.version))
            .collect()
    }

    /// A lock in pipenv's documented shape: both groups, a git package and an
    /// editable local one with no version, and a name to normalize.
    const LOCK: &str = r#"{
    "_meta": {
        "hash": {"sha256": "0f"},
        "pipfile-spec": 6,
        "requires": {"python_version": "3.12"},
        "sources": [{"name": "pypi", "url": "https://pypi.org/simple", "verify_ssl": true}]
    },
    "default": {
        "Requests": {"hashes": ["sha256:aa"], "index": "pypi", "markers": "python_version >= '3.8'", "version": "==2.32.3"},
        "idna": {"hashes": ["sha256:bb"], "version": "==3.10"},
        "mylib": {"editable": true, "path": "."},
        "tool": {"git": "https://github.com/me/tool.git", "ref": "abc1234"}
    },
    "develop": {
        "pytest": {"hashes": ["sha256:cc"], "version": "==8.3.3"},
        "idna": {"hashes": ["sha256:bb"], "version": "==3.10"}
    }
}"#;

    #[test]
    fn a_pipfile_lock_pins_both_groups_and_gives_no_edge() {
        assert_eq!(
            pins(LOCK),
            vec![
                ("idna".into(), "3.10".into()),
                ("pytest".into(), "8.3.3".into()),
                ("requests".into(), "2.32.3".into()),
            ]
        );
        let graph = PipenvManifestParser.parse_lock_graph(LOCK).unwrap();
        assert!(graph.edges.is_empty());
        assert!(graph.unresolved.is_empty());
    }

    /// pipenv's own lock, trimmed, from
    /// https://github.com/pypa/pipenv/blob/main/Pipfile.lock: all eight
    /// `default` entries, the first six `develop` ones, two hashes each.
    #[test]
    fn a_real_pipfile_lock_pins_every_package() {
        let lock = include_str!("../tests/fixtures/lockfiles/pipenv/Pipfile.lock");
        let graph = PipenvManifestParser.parse_lock_graph(lock).unwrap();
        assert_eq!(graph.packages.len(), 14);
        assert!(graph.edges.is_empty());
        assert!(
            graph
                .packages
                .iter()
                .any(|p| p.package == "python-discovery" && p.version == "1.6.7")
        );
    }

    #[test]
    fn an_unknown_pipfile_spec_is_refused_naming_it() {
        for (lock, want) in [
            ("{\"_meta\": {\"pipfile-spec\": 7}}", "7"),
            ("{\"default\": {}}", "absent"),
        ] {
            let err = PipenvManifestParser.parse_lock(lock).unwrap_err();
            assert!(
                matches!(
                    &err,
                    ManifestError::UnsupportedLockVersion { format: "Pipfile.lock", version }
                        if version == want
                ),
                "{lock}: {err:?}"
            );
        }
    }

    #[test]
    fn a_version_that_is_not_pinned_exactly_is_refused() {
        let lock =
            "{\"_meta\": {\"pipfile-spec\": 6}, \"default\": {\"a\": {\"version\": \">=1\"}}}";
        let err = PipenvManifestParser.parse_lock(lock).unwrap_err();
        assert!(
            matches!(
                &err,
                ManifestError::InvalidLockEntry {
                    format: "Pipfile.lock",
                    ..
                }
            ),
            "{err:?}"
        );
    }
}
