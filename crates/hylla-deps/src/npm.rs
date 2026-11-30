//! The `package-lock.json` / `npm-shrinkwrap.json` reader behind
//! [`NpmManifestParser`].
//!
//! Two lock shapes are read, both as JSON with serde:
//! - `lockfileVersion` 2 and 3: the `packages` map. Each key is the folder a
//!   package sits in, relative to the lock's folder: `""` is the root project,
//!   `node_modules/a` a package, `node_modules/a/node_modules/b` a copy nested
//!   under `a`, and a key with no `node_modules` segment a workspace folder. A
//!   `"link": true` entry points at the folder it links to. Version 2 also keeps
//!   version 1's `dependencies` map, which is not read.
//! - `lockfileVersion` 1: the nested `dependencies` map, each package's
//!   `requires` naming what it needs. It is turned into the same folder keys.
//!
//! A dependency resolves as npm resolves it: the nearest `node_modules` folder
//! up from the dependant that holds it wins. Every other lock version is
//! refused with [`ManifestError::UnsupportedLockVersion`].

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;

use crate::manifest::{
    DeclaredDep, LockEdge, LockGraph, LockedDep, ManifestError, NpmManifestParser, UnresolvedDep,
};

/// The lockfile name every error of this reader carries; `npm-shrinkwrap.json`
/// has the same shape.
const FORMAT: &str = "package-lock.json";

impl NpmManifestParser {
    /// Reads the root project's declared `dependencies` and
    /// `devDependencies` from a version 2 or 3 lock. A version 1 lock records
    /// no root project, so it gives none.
    ///
    /// # Errors
    ///
    /// The same as [`crate::manifest::ManifestParser::parse_lock`].
    pub fn parse_lock_declared(&self, content: &str) -> Result<Vec<DeclaredDep>, ManifestError> {
        Ok(read(content)?.declared)
    }
}

/// Everything one lock yields.
pub(crate) struct NpmLock {
    pub(crate) graph: LockGraph,
    declared: Vec<DeclaredDep>,
}

#[derive(Deserialize)]
struct RawLock {
    #[serde(rename = "lockfileVersion")]
    lockfile_version: Option<Value>,
    #[serde(default)]
    packages: BTreeMap<String, RawPackage>,
    #[serde(default)]
    dependencies: BTreeMap<String, RawV1Dep>,
}

#[derive(Deserialize)]
struct RawPackage {
    name: Option<String>,
    version: Option<String>,
    #[serde(default)]
    link: bool,
    resolved: Option<String>,
    #[serde(default)]
    dependencies: BTreeMap<String, String>,
    #[serde(default, rename = "optionalDependencies")]
    optional_dependencies: BTreeMap<String, String>,
    #[serde(default, rename = "peerDependencies")]
    peer_dependencies: BTreeMap<String, String>,
    #[serde(default, rename = "devDependencies")]
    dev_dependencies: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct RawV1Dep {
    version: Option<String>,
    #[serde(default)]
    requires: BTreeMap<String, String>,
    #[serde(default)]
    dependencies: BTreeMap<String, RawV1Dep>,
}

/// One folder of the lock.
enum Folder {
    /// A package or project. `version` is absent only for a project that
    /// declares none; such a folder is no package.
    Package {
        name: String,
        version: Option<String>,
        /// Each dependency, true when it is required: an optional or peer
        /// dependency may be absent from the tree.
        needs: BTreeMap<String, bool>,
    },
    /// A link to the folder named.
    Link(String),
}

fn bad_entry(entry: &str, detail: &str) -> ManifestError {
    ManifestError::InvalidLockEntry {
        format: FORMAT,
        entry: entry.to_owned(),
        detail: detail.to_owned(),
    }
}

pub(crate) fn read(content: &str) -> Result<NpmLock, ManifestError> {
    let raw: RawLock = serde_json::from_str(content)?;
    let version = match &raw.lockfile_version {
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
        None => "absent".to_owned(),
    };
    let mut folders = BTreeMap::new();
    let mut declared = Vec::new();
    match version.as_str() {
        "1" => flatten_v1("", &raw.dependencies, &mut folders)?,
        "2" | "3" => {
            for (path, package) in raw.packages {
                if path.is_empty() {
                    declared = root_declared(&package);
                }
                let folder = packages_folder(&path, package)?;
                folders.insert(path, folder);
            }
        }
        _ => {
            return Err(ManifestError::UnsupportedLockVersion {
                format: FORMAT,
                version,
            });
        }
    }
    Ok(NpmLock {
        graph: graph(&folders),
        declared,
    })
}

fn root_declared(root: &RawPackage) -> Vec<DeclaredDep> {
    root.dependencies
        .iter()
        .chain(&root.dev_dependencies)
        .map(|(package, requirement)| DeclaredDep {
            package: package.clone(),
            requirement: requirement.clone(),
        })
        .collect()
}

/// True for a folder npm installed into, false for the root and a workspace.
fn is_installed(path: &str) -> bool {
    path.starts_with("node_modules/") || path.contains("/node_modules/")
}

fn packages_folder(path: &str, package: RawPackage) -> Result<Folder, ManifestError> {
    if package.link {
        let target = package
            .resolved
            .ok_or_else(|| bad_entry(path, "a link has no `resolved` folder"))?;
        return Ok(Folder::Link(target));
    }
    let installed = is_installed(path);
    // An entry's own `name` wins: an alias is installed under the alias's
    // folder name but is the real package.
    let name = match package.name {
        Some(name) => name,
        None if installed => path
            .rsplit_once("node_modules/")
            .map(|(_, name)| name.to_owned())
            .unwrap_or_default(),
        None => path.rsplit('/').next().unwrap_or_default().to_owned(),
    };
    if name.is_empty() {
        return Err(bad_entry(path, "names no package"));
    }
    if installed && package.version.is_none() {
        return Err(bad_entry(path, "has no `version`"));
    }
    let mut needs = BTreeMap::new();
    let required = package.dependencies.into_keys().map(|n| (n, true));
    // A project's dev dependencies are installed; an installed package's are not
    // in the lock.
    let dev = package
        .dev_dependencies
        .into_keys()
        .map(|n| (n, !installed));
    needs.extend(required.chain(dev));
    let optional = package
        .optional_dependencies
        .into_keys()
        .chain(package.peer_dependencies.into_keys());
    needs.extend(optional.map(|n| (n, false)));
    Ok(Folder::Package {
        name,
        version: package.version,
        needs,
    })
}

fn flatten_v1(
    parent: &str,
    deps: &BTreeMap<String, RawV1Dep>,
    folders: &mut BTreeMap<String, Folder>,
) -> Result<(), ManifestError> {
    for (key, dep) in deps {
        let path = folder_of(parent, key);
        let version = dep
            .version
            .as_deref()
            .ok_or_else(|| bad_entry(&path, "has no `version`"))?;
        // An alias records the real package in its version: `npm:real@1.0.0`.
        let (name, version) = version
            .strip_prefix("npm:")
            .and_then(split_name_version)
            .unwrap_or((key.as_str(), version));
        folders.insert(
            path.clone(),
            Folder::Package {
                name: name.to_owned(),
                version: Some(version.to_owned()),
                needs: dep.requires.keys().map(|n| (n.clone(), true)).collect(),
            },
        );
        flatten_v1(&path, &dep.dependencies, folders)?;
    }
    Ok(())
}

/// The folder `name` is installed in under `parent`.
fn folder_of(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        format!("node_modules/{name}")
    } else {
        format!("{parent}/node_modules/{name}")
    }
}

/// Splits `name@version`; a scoped name's own leading `@` is not the separator.
fn split_name_version(text: &str) -> Option<(&str, &str)> {
    let at = text.get(1..)?.find('@')? + 1;
    let (name, version) = (&text[..at], &text[at + 1..]);
    (!version.is_empty()).then_some((name, version))
}

/// The package `from`'s dependency `name` resolves to, as `(name, version)`:
/// the nearest `node_modules` up from `from`, a link followed to its folder.
fn resolve<'a>(
    folders: &'a BTreeMap<String, Folder>,
    from: &str,
    name: &str,
) -> Option<(&'a str, &'a str)> {
    let mut dir = from;
    let found = loop {
        if let Some(found) = folders.get(&folder_of(dir, name)) {
            break found;
        }
        if dir.is_empty() {
            return None;
        }
        dir = dir.rsplit_once('/').map_or("", |(up, _)| up);
    };
    let package = match found {
        Folder::Link(target) => folders.get(target)?,
        package => package,
    };
    match package {
        Folder::Package {
            name,
            version: Some(version),
            ..
        } => Some((name, version)),
        _ => None,
    }
}

fn graph(folders: &BTreeMap<String, Folder>) -> LockGraph {
    let mut packages = BTreeSet::new();
    let mut edges = BTreeSet::new();
    let mut unresolved = BTreeSet::new();
    for (path, folder) in folders {
        let Folder::Package {
            name,
            version: Some(version),
            needs,
        } = folder
        else {
            continue;
        };
        packages.insert((name.clone(), version.clone()));
        for (dep, required) in needs {
            match resolve(folders, path, dep) {
                Some((to_name, to_version)) => {
                    edges.insert((
                        name.clone(),
                        version.clone(),
                        to_name.to_owned(),
                        to_version.to_owned(),
                    ));
                }
                None if *required => {
                    unresolved.insert((name.clone(), version.clone(), dep.clone()));
                }
                None => {}
            }
        }
    }
    LockGraph {
        packages: packages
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
                    to_version: Some(to_version),
                },
            )
            .collect(),
        unresolved: unresolved
            .into_iter()
            .map(|(from_package, from_version, dependency)| UnresolvedDep {
                from_package,
                from_version,
                dependency,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use crate::manifest::{
        DeclaredDep, LockEdge, LockedDep, ManifestError, ManifestParser, NpmManifestParser,
        UnresolvedDep,
    };

    type Pin = (String, String);
    type Edge = (String, String, String, Option<String>);

    fn pins(deps: Vec<LockedDep>) -> Vec<Pin> {
        let mut out: Vec<_> = deps.into_iter().map(|d| (d.package, d.version)).collect();
        out.sort();
        out
    }

    fn edges_of(edges: Vec<LockEdge>) -> Vec<Edge> {
        let mut out: Vec<_> = edges
            .into_iter()
            .map(|e| (e.from_package, e.from_version, e.to_package, e.to_version))
            .collect();
        out.sort();
        out
    }

    fn pin(p: &str, v: &str) -> Pin {
        (p.into(), v.into())
    }

    fn edge(from: &str, from_v: &str, to: &str, to_v: &str) -> Edge {
        (from.into(), from_v.into(), to.into(), Some(to_v.into()))
    }

    /// A version 3 lock in the documented shape: a root project with a
    /// workspace, a nested copy of `b`, a scoped dev package, an alias, a
    /// workspace link, and dependencies left out of the tree.
    const V3: &str = r#"{
      "name": "app",
      "version": "1.0.0",
      "lockfileVersion": 3,
      "requires": true,
      "packages": {
        "": {
          "name": "app",
          "version": "1.0.0",
          "workspaces": ["packages/*"],
          "dependencies": { "a": "^1.0.0", "ws-lib": "*" },
          "devDependencies": { "@s/d": "^2.0.0" },
          "optionalDependencies": { "gone": "^1.0.0" }
        },
        "node_modules/a": {
          "version": "1.0.0",
          "resolved": "https://registry.npmjs.org/a/-/a-1.0.0.tgz",
          "dependencies": { "b": "^1.0.0", "c": "^1.0.0" },
          "optionalDependencies": { "fsevents": "^2.0.0" },
          "peerDependencies": { "p": "*" }
        },
        "node_modules/a/node_modules/b": {
          "version": "1.5.0",
          "dependencies": { "c": "^1.0.0" }
        },
        "node_modules/b": { "version": "2.0.0" },
        "node_modules/c": {
          "version": "1.0.0",
          "dependencies": { "missing": "^1.0.0" }
        },
        "node_modules/@s/d": {
          "version": "2.1.0",
          "dev": true,
          "dependencies": { "b": "^2.0.0" }
        },
        "node_modules/str-alias": { "name": "string-width", "version": "4.2.3" },
        "node_modules/ws-lib": { "resolved": "packages/lib", "link": true },
        "packages/lib": {
          "name": "ws-lib",
          "version": "0.1.0",
          "dependencies": { "str-alias": "npm:string-width@^4.2.0" }
        }
      }
    }"#;

    #[test]
    fn v3_lock_reads_every_package_by_its_installed_name() {
        assert_eq!(
            pins(NpmManifestParser.parse_lock(V3).unwrap()),
            vec![
                pin("@s/d", "2.1.0"),
                pin("a", "1.0.0"),
                pin("app", "1.0.0"),
                pin("b", "1.5.0"),
                pin("b", "2.0.0"),
                pin("c", "1.0.0"),
                pin("string-width", "4.2.3"),
                pin("ws-lib", "0.1.0"),
            ]
        );
    }

    /// Each dependency resolves as npm resolves it: the nearest
    /// `node_modules` folder up from the dependant wins, and a link leads to
    /// its workspace folder.
    #[test]
    fn v3_lock_edges_follow_npm_resolution() {
        assert_eq!(
            edges_of(NpmManifestParser.parse_lock_edges(V3).unwrap()),
            vec![
                edge("@s/d", "2.1.0", "b", "2.0.0"),
                edge("a", "1.0.0", "b", "1.5.0"),
                edge("a", "1.0.0", "c", "1.0.0"),
                edge("app", "1.0.0", "@s/d", "2.1.0"),
                edge("app", "1.0.0", "a", "1.0.0"),
                edge("app", "1.0.0", "ws-lib", "0.1.0"),
                edge("b", "1.5.0", "c", "1.0.0"),
                edge("ws-lib", "0.1.0", "string-width", "4.2.3"),
            ]
        );
    }

    /// Version 2 keeps the old `dependencies` map beside `packages`; the
    /// `packages` map is the one read.
    #[test]
    fn v2_lock_reads_the_packages_map() {
        let lock = r#"{
          "lockfileVersion": 2,
          "packages": {
            "": { "name": "app", "version": "1.0.0", "dependencies": { "a": "^1.0.0" } },
            "node_modules/a": { "version": "1.2.0" }
          },
          "dependencies": { "a": { "version": "0.0.1" } }
        }"#;
        assert_eq!(
            pins(NpmManifestParser.parse_lock(lock).unwrap()),
            vec![pin("a", "1.2.0"), pin("app", "1.0.0")]
        );
        assert_eq!(
            edges_of(NpmManifestParser.parse_lock_edges(lock).unwrap()),
            vec![edge("app", "1.0.0", "a", "1.2.0")]
        );
    }

    /// Version 1 nests a package's own copies under its `dependencies` and
    /// names what it needs in `requires`.
    const V1: &str = r#"{
      "name": "app",
      "version": "1.0.0",
      "lockfileVersion": 1,
      "requires": true,
      "dependencies": {
        "a": {
          "version": "1.0.0",
          "requires": { "b": "^1.0.0" },
          "dependencies": {
            "b": { "version": "1.5.0", "requires": { "c": "^1.0.0" } }
          }
        },
        "b": { "version": "2.0.0" },
        "c": { "version": "1.0.0" },
        "x-alias": { "version": "npm:x@3.0.0" }
      }
    }"#;

    #[test]
    fn v1_lock_reads_nested_packages_and_requires_edges() {
        assert_eq!(
            pins(NpmManifestParser.parse_lock(V1).unwrap()),
            vec![
                pin("a", "1.0.0"),
                pin("b", "1.5.0"),
                pin("b", "2.0.0"),
                pin("c", "1.0.0"),
                pin("x", "3.0.0"),
            ]
        );
        assert_eq!(
            edges_of(NpmManifestParser.parse_lock_edges(V1).unwrap()),
            vec![
                edge("a", "1.0.0", "b", "1.5.0"),
                edge("b", "1.5.0", "c", "1.0.0"),
            ]
        );
    }

    #[test]
    fn an_unknown_lock_version_is_refused_naming_it() {
        for (lock, want) in [
            (r#"{ "lockfileVersion": 4, "packages": {} }"#, "4"),
            (r#"{ "packages": {} }"#, "absent"),
        ] {
            let err = NpmManifestParser.parse_lock(lock).unwrap_err();
            assert!(
                matches!(
                    &err,
                    ManifestError::UnsupportedLockVersion {
                        format: "package-lock.json",
                        version,
                    } if version == want
                ),
                "{lock}: {err:?}"
            );
        }
    }

    /// A required dependency the tree does not hold is a warning listed with
    /// the graph; a missing optional or peer one is nothing.
    #[test]
    fn an_unresolved_required_dependency_is_a_warning_not_a_failure() {
        let graph = NpmManifestParser.parse_lock_graph(V3).unwrap();
        assert_eq!(
            graph.unresolved,
            vec![UnresolvedDep {
                from_package: "c".into(),
                from_version: "1.0.0".into(),
                dependency: "missing".into(),
            }]
        );
    }

    /// One read gives what the two reads give.
    #[test]
    fn the_one_read_graph_matches_the_two_reads() {
        for lock in [V1, V3] {
            let graph = NpmManifestParser.parse_lock_graph(lock).unwrap();
            assert_eq!(graph.packages, NpmManifestParser.parse_lock(lock).unwrap());
            assert_eq!(
                graph.edges,
                NpmManifestParser.parse_lock_edges(lock).unwrap()
            );
        }
    }

    #[test]
    fn the_root_project_gives_the_declared_dependencies() {
        let mut declared = NpmManifestParser.parse_lock_declared(V3).unwrap();
        declared.sort_by(|a, b| a.package.cmp(&b.package));
        let dep = |package: &str, requirement: &str| DeclaredDep {
            package: package.into(),
            requirement: requirement.into(),
        };
        assert_eq!(
            declared,
            vec![
                dep("@s/d", "^2.0.0"),
                dep("a", "^1.0.0"),
                dep("ws-lib", "*")
            ]
        );
        assert!(
            NpmManifestParser
                .parse_lock_declared(V1)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn an_installed_package_with_no_version_is_refused_naming_it() {
        let lock = r#"{ "lockfileVersion": 3, "packages": { "node_modules/a": {} } }"#;
        let err = NpmManifestParser.parse_lock(lock).unwrap_err();
        assert!(
            matches!(
                &err,
                ManifestError::InvalidLockEntry { format: "package-lock.json", entry, .. }
                    if entry == "node_modules/a"
            ),
            "{err:?}"
        );
    }
}
