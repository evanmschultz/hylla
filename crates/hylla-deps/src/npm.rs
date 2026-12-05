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
//!
//! A project (the root or a workspace) that declares no version is no
//! package and starts no edge. A dependency it requires that the lock pins is
//! resolved; one the lock does not pin is unresolved, from the project with
//! an empty version.
//!
//! An optional dependency the lock does not pin is counted in
//! [`LockGraph::optional_not_locked`], never unresolved: npm installs one only
//! where it is wanted. A peer dependency the lock does not pin gives nothing.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use crate::manifest::{DeclaredDep, GraphBuilder, LockGraph, ManifestError, NpmManifestParser};
use crate::source::{LockSource, is_git_spec, npm_resolved};

/// The format every error of this reader names: `npm-shrinkwrap.json` has
/// `package-lock.json`'s shape, and the caller names the file itself.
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
    /// The root project's name: its `package.json` name, or npm's name for
    /// its folder when that has none.
    name: Option<String>,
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
    integrity: Option<String>,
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
    resolved: Option<String>,
    integrity: Option<String>,
    #[serde(default)]
    requires: BTreeMap<String, String>,
    #[serde(default)]
    dependencies: BTreeMap<String, RawV1Dep>,
}

/// How a package needs one dependency, by the block that names it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    /// `dependencies`, or a project's `devDependencies`: the lock must pin it.
    Required,
    /// `optionalDependencies`: installed only where it is wanted, so one the
    /// lock does not pin is counted apart.
    Optional,
    /// `peerDependencies`: met by the dependant's tree; one the lock does not
    /// pin gives nothing.
    Peer,
}

/// One dependency: how it is wanted, and the spec asked for.
type Need = (Want, String);

/// One folder of the lock.
enum Folder {
    /// A package or project. `version` is absent only for a project that
    /// declares none; such a folder is no package. An installed package's
    /// source is its `resolved` value; a project's is its own folder.
    Package {
        name: String,
        version: Option<String>,
        source: LockSource,
        checksums: Vec<String>,
        needs: BTreeMap<String, Need>,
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
                let folder = packages_folder(&path, package, raw.name.as_deref())?;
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

/// The folder at `path`. `lock_name` is the lock's own `name`, which npm
/// writes for the root project even when its `package.json` has none.
fn packages_folder(
    path: &str,
    package: RawPackage,
    lock_name: Option<&str>,
) -> Result<Folder, ManifestError> {
    if package.link {
        let target = package
            .resolved
            .ok_or_else(|| bad_entry(path, "a link has no `resolved` folder"))?;
        return Ok(Folder::Link(target));
    }
    let installed = is_installed(path);
    let source = if installed {
        npm_resolved(package.resolved.as_deref())
    } else if path.is_empty() {
        LockSource::Path(Some(".".to_owned()))
    } else {
        LockSource::Path(Some(path.to_owned()))
    };
    // An entry's own `name` wins: an alias is installed under the alias's
    // folder name but is the real package. npm names a project that has none
    // by its folder; the root's folder name is the lock's own `name`, and a
    // root with neither keeps an empty name, which pins nothing.
    let name = match package.name {
        Some(name) => name,
        None if installed => path
            .rsplit_once("node_modules/")
            .map(|(_, name)| name.to_owned())
            .unwrap_or_default(),
        None if path.is_empty() => lock_name.unwrap_or_default().to_owned(),
        None => path.rsplit('/').next().unwrap_or_default().to_owned(),
    };
    if installed && name.is_empty() {
        return Err(bad_entry(path, "names no package"));
    }
    if installed && package.version.is_none() {
        return Err(bad_entry(path, "has no `version`"));
    }
    // npm reads the blocks in this order, a later block's entry replacing an
    // earlier one's: peer, then required, then optional, then a project's dev
    // dependencies, which it installs. An installed package's dev dependencies
    // are not in the lock.
    let mut needs = BTreeMap::new();
    let mut blocks = vec![
        (package.peer_dependencies, Want::Peer),
        (package.dependencies, Want::Required),
        (package.optional_dependencies, Want::Optional),
    ];
    if !installed {
        blocks.push((package.dev_dependencies, Want::Required));
    }
    for (block, want) in blocks {
        needs.extend(block.into_iter().map(|(n, spec)| (n, (want, spec))));
    }
    let version = package.version.filter(|_| !name.is_empty());
    Ok(Folder::Package {
        name,
        version,
        source,
        checksums: package.integrity.into_iter().collect(),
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
                source: npm_resolved(
                    dep.resolved
                        .as_deref()
                        .or_else(|| is_git_spec(version).then_some(version)),
                ),
                checksums: dep.integrity.iter().cloned().collect(),
                needs: dep
                    .requires
                    .iter()
                    .map(|(n, spec)| (n.clone(), (Want::Required, spec.clone())))
                    .collect(),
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
    let mut graph = GraphBuilder::default();
    for (path, folder) in folders {
        let Folder::Package {
            name,
            version,
            source,
            checksums,
            needs,
        } = folder
        else {
            continue;
        };
        let Some(version) = version else {
            for (dep, (want, spec)) in needs {
                let target = resolve(folders, path, dep);
                match want {
                    Want::Required => graph.required(name, "", dep, spec, target),
                    Want::Optional if target.is_none() => {
                        graph.optional_not_locked(name, "", dep, spec);
                    }
                    Want::Optional | Want::Peer => {}
                }
            }
            continue;
        };
        graph.pin(name, version, source.clone(), checksums.clone());
        for (dep, (want, spec)) in needs {
            match (resolve(folders, path, dep), want) {
                (Some((to_name, to_version)), _) => graph.edge(name, version, to_name, to_version),
                (None, Want::Required) => graph.unresolved(name, version, dep, spec),
                (None, Want::Optional) => graph.optional_not_locked(name, version, dep, spec),
                (None, Want::Peer) => {}
            }
        }
    }
    graph.finish()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use crate::manifest::{
        DeclaredDep, LockEdge, LockedDep, ManifestError, ManifestParser, NpmManifestParser,
        UnresolvedDep,
    };
    use crate::source::LockSource;

    type Pin = (String, String);
    type Edge = (String, String, String, String);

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
        (from.into(), from_v.into(), to.into(), to_v.into())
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

    /// A version 1 git dependency with no `resolved` writes its source in
    /// its `version`.
    #[test]
    fn a_v1_git_dependency_with_no_resolved_is_named_by_its_version() {
        let lock = r#"{
          "name": "app",
          "version": "1.0.0",
          "lockfileVersion": 1,
          "dependencies": {
            "forked": { "version": "git+https://github.com/u/r.git#0123abc" },
            "short": { "version": "github:u/s#0456def" },
            "plain": { "version": "1.0.0" }
          }
        }"#;
        let mut got: Vec<(String, LockSource)> = NpmManifestParser
            .parse_lock(lock)
            .unwrap()
            .into_iter()
            .map(|d| (d.package, d.source))
            .collect();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        let git = |url: &str, commit: &str| LockSource::Git {
            url: url.to_owned(),
            commit: commit.to_owned(),
        };
        assert_eq!(
            got,
            vec![
                (
                    "forked".to_owned(),
                    git("https://github.com/u/r.git", "0123abc")
                ),
                ("plain".to_owned(), LockSource::ASSUMED),
                ("short".to_owned(), git("github:u/s", "0456def")),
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
    /// the graph; a missing optional one is counted apart, and a missing peer
    /// one gives nothing.
    #[test]
    fn a_missing_dependency_is_a_warning_a_count_or_nothing_by_its_block() {
        let missing = UnresolvedDep {
            from_package: "c".into(),
            from_version: "1.0.0".into(),
            dependency: "missing".into(),
            requested: "^1.0.0".into(),
        };
        let versionless = r#"{
          "lockfileVersion": 3,
          "packages": {
            "": { "optionalDependencies": { "gone": "^1.0.0" } }
          }
        }"#;
        // V3: the root's `gone` and `a`'s `fsevents` are optional and not
        // pinned; `a`'s peer `p` is not pinned either.
        let cases: [(&str, &str, Vec<UnresolvedDep>, u64); 3] = [
            ("v3", V3, vec![missing], 2),
            ("v1", V1, Vec::new(), 0),
            ("a project with no version", versionless, Vec::new(), 1),
        ];
        for (name, lock, unresolved, optional) in cases {
            let graph = NpmManifestParser.parse_lock_graph(lock).unwrap();
            assert_eq!(graph.unresolved, unresolved, "{name}");
            assert_eq!(graph.optional_not_locked, optional, "{name}");
        }
    }

    fn unresolved_of(lock: &str) -> Vec<(String, String, String, String)> {
        NpmManifestParser
            .parse_lock_graph(lock)
            .unwrap()
            .unresolved
            .into_iter()
            .map(|u| (u.from_package, u.from_version, u.dependency, u.requested))
            .collect()
    }

    /// npm writes no `name` on the root entry when `package.json` has none;
    /// the lock's own `name` names the root then.
    #[test]
    fn a_root_with_no_name_takes_the_locks_own_name() {
        let lock = r#"{
          "name": "my-folder",
          "version": "1.0.0",
          "lockfileVersion": 3,
          "packages": {
            "": { "version": "1.0.0", "dependencies": { "a": "^1.0.0" } },
            "node_modules/a": { "version": "1.0.0" }
          }
        }"#;
        assert_eq!(
            pins(NpmManifestParser.parse_lock(lock).unwrap()),
            vec![pin("a", "1.0.0"), pin("my-folder", "1.0.0")]
        );
        assert_eq!(
            edges_of(NpmManifestParser.parse_lock_edges(lock).unwrap()),
            vec![edge("my-folder", "1.0.0", "a", "1.0.0")]
        );
    }

    /// A project with no version, or no name anywhere, is read, never
    /// refused: it pins nothing and starts no edge. A dependency it requires
    /// that the lock pins is resolved; one the lock does not pin (here the
    /// workspace with no version) is unresolved from it with an empty version.
    #[test]
    fn a_project_with_no_version_or_no_name_is_read_and_only_its_unpinned_requests_are_unresolved()
    {
        let lock = r#"{
          "lockfileVersion": 3,
          "packages": {
            "": { "dependencies": { "a": "^1.0.0" }, "devDependencies": { "lib": "*" } },
            "node_modules/a": { "version": "1.0.0" },
            "node_modules/lib": { "resolved": "packages/lib", "link": true },
            "packages/lib": { "dependencies": { "a": "^1.0.0" } }
          }
        }"#;
        assert_eq!(
            pins(NpmManifestParser.parse_lock(lock).unwrap()),
            vec![pin("a", "1.0.0")]
        );
        assert!(NpmManifestParser.parse_lock_edges(lock).unwrap().is_empty());
        let req = |from: &str, dep: &str, spec: &str| {
            (
                from.to_owned(),
                String::new(),
                dep.to_owned(),
                spec.to_owned(),
            )
        };
        assert_eq!(unresolved_of(lock), vec![req("", "lib", "*")]);
    }

    /// npm reads peer, then required, then optional dependencies, a later
    /// block replacing an earlier one: a name both required and peer is
    /// required, and one both required and optional is optional.
    #[test]
    fn a_dependency_listed_twice_takes_the_block_npm_reads_last() {
        let lock = r#"{
          "lockfileVersion": 3,
          "packages": {
            "": { "name": "app", "version": "1.0.0" },
            "node_modules/a": {
              "version": "1.0.0",
              "dependencies": { "p": "^1.0.0", "o": "^1.0.0" },
              "peerDependencies": { "p": "^1.0.0" },
              "optionalDependencies": { "o": "^1.0.0" }
            }
          }
        }"#;
        assert_eq!(
            unresolved_of(lock),
            vec![("a".into(), "1.0.0".into(), "p".into(), "^1.0.0".into())]
        );
        assert_eq!(
            NpmManifestParser
                .parse_lock_graph(lock)
                .unwrap()
                .optional_not_locked,
            1,
            "o, counted apart"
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
