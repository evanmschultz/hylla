//! The yarn berry `yarn.lock` reader behind [`YarnManifestParser`].
//!
//! Yarn 2 and later write the lock as YAML, read with [`crate::yaml`]. A
//! berry lock opens with a `__metadata` mapping, which yarn v1's format never
//! has; [`is_berry`] tells the two apart by that, never by the file's name.
//! Each other top-level key lists every descriptor (`pkg@npm:^1.0.0,
//! pkg@npm:^1.1.0`) that resolved to one entry; the entry's `resolution`
//! (`pkg@npm:1.2.3`) names the package installed and `version` its version.
//! Workspace, `link:` and `portal:` entries carry yarn's own version text
//! (`0.0.0-use.local`); a `patch:` entry is the patched package at its
//! version.
//!
//! A `dependencies` request resolves to the entry whose key lists its
//! descriptor; a request no key lists is unresolved. A `peerDependencies`
//! request is met by what each dependant itself depends on under that name,
//! or by the dependant's own peer, followed up; each package met that way is
//! one edge. A required peer no dependant meets is unresolved; an optional
//! one (`peerDependenciesMeta`) is skipped.
//!
//! Metadata versions 4 to 10 are read; every other is refused with
//! [`ManifestError::UnsupportedLockVersion`].
//!
//! [`YarnManifestParser`]: crate::manifest::YarnManifestParser

use std::collections::{BTreeSet, HashMap};

use crate::manifest::{
    GraphBuilder, LockGraph, ManifestError, yarn_alias_target, yarn_descriptor_name,
    yarn_installed_name, yarn_request_keys,
};
use crate::source::{LockSource, git_at_commit, join_relative};
use crate::yaml::{self, Yaml};

/// The lockfile name every error of this reader carries.
const FORMAT: &str = "yarn.lock";

/// The metadata versions this reader reads.
const VERSIONS: [&str; 7] = ["4", "5", "6", "7", "8", "9", "10"];

/// True when `content` is a berry lock: it has a top-level `__metadata` key.
pub(crate) fn is_berry(content: &str) -> bool {
    content
        .lines()
        .any(|line| matches!(line.trim_end(), "__metadata:" | "\"__metadata\":"))
}

/// One lock entry.
struct Entry {
    package: String,
    version: String,
    source: LockSource,
    checksum: Option<String>,
    requests: Vec<(String, String)>,
    /// Each peer's name and range.
    peers: Vec<(String, String)>,
    optional_peers: BTreeSet<String>,
}

fn malformed(line: usize, detail: impl Into<String>) -> ManifestError {
    ManifestError::MalformedLock {
        format: FORMAT,
        line,
        detail: detail.into(),
    }
}

/// Reads a berry lock into its graph.
pub(crate) fn read(content: &str) -> Result<LockGraph, ManifestError> {
    let documents = yaml::documents(content, FORMAT)?;
    let doc = match documents.as_slice() {
        [only] => only,
        [] => return Err(malformed(1, "no YAML document")),
        [_, second, ..] => return Err(malformed(second.line, "more than one YAML document")),
    };
    let Yaml::Map(top) = &doc.body else {
        return Err(malformed(doc.line, "the lock is not a mapping"));
    };
    check_version(&doc.body, doc.line)?;

    let mut entries = Vec::new();
    let mut by_descriptor: HashMap<&str, usize> = HashMap::new();
    for item in top.iter().filter(|e| e.key != "__metadata") {
        let index = entries.len();
        entries.push(entry(item)?);
        for descriptor in item.key.split(',').map(str::trim).filter(|d| !d.is_empty()) {
            by_descriptor.insert(descriptor, index);
        }
    }
    let resolve = |name: &str, range: &str| {
        yarn_request_keys(name, range)
            .iter()
            .find_map(|key| by_descriptor.get(key.as_str()).copied())
    };

    let mut graph = GraphBuilder::default();
    // For each entry, the entries that depend on it.
    let mut dependants: Vec<Vec<usize>> = vec![Vec::new(); entries.len()];
    for (index, e) in entries.iter().enumerate() {
        graph.pin(
            &e.package,
            &e.version,
            e.source.clone(),
            e.checksum.iter().cloned().collect(),
        );
        for (name, range) in &e.requests {
            match resolve(name, range) {
                Some(target) => {
                    let t = &entries[target];
                    graph.edge(&e.package, &e.version, &t.package, &t.version);
                    dependants[target].push(index);
                }
                None => graph.unresolved(
                    &e.package,
                    &e.version,
                    yarn_alias_target(range).unwrap_or(name),
                    range,
                ),
            }
        }
    }
    for (index, e) in entries.iter().enumerate() {
        for (peer, range) in &e.peers {
            let met = peer_providers(&entries, &dependants, index, peer, &resolve);
            for target in &met {
                let t = &entries[*target];
                graph.edge(&e.package, &e.version, &t.package, &t.version);
            }
            if met.is_empty() && !e.optional_peers.contains(peer) {
                graph.unresolved(&e.package, &e.version, peer, range);
            }
        }
    }
    Ok(graph.finish())
}

fn check_version(body: &Yaml, line: usize) -> Result<(), ManifestError> {
    let metadata = body
        .get("__metadata")
        .ok_or_else(|| malformed(line, "no `__metadata`"))?;
    let version = metadata
        .value
        .get("version")
        .and_then(|e| e.value.as_text())
        .ok_or_else(|| malformed(metadata.line, "`__metadata` has no `version`"))?;
    if VERSIONS.contains(&version) {
        Ok(())
    } else {
        Err(ManifestError::UnsupportedLockVersion {
            format: FORMAT,
            version: version.to_owned(),
        })
    }
}

fn entry(item: &yaml::Entry) -> Result<Entry, ManifestError> {
    let field = |name: &str| item.value.get(name).and_then(|e| e.value.as_text());
    let version = field("version").ok_or_else(|| malformed(item.line, "entry has no `version`"))?;
    // The key names what was asked for, and an alias sorts first; `resolution`
    // names what was installed.
    let package = field("resolution")
        .and_then(yarn_descriptor_name)
        .or_else(|| {
            item.key
                .split(',')
                .next()
                .and_then(|d| yarn_installed_name(d.trim()))
        })
        .ok_or_else(|| malformed(item.line, "entry names no package"))?;
    let mut requests = Vec::new();
    for dep in section(&item.value, "dependencies")? {
        let range = dep
            .value
            .as_text()
            .ok_or_else(|| malformed(dep.line, "dependency has no range"))?;
        requests.push((dep.key.clone(), range.to_owned()));
    }
    let peers = section(&item.value, "peerDependencies")?
        .iter()
        .map(|p| {
            (
                p.key.clone(),
                p.value.as_text().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    let optional_peers = section(&item.value, "peerDependenciesMeta")?
        .iter()
        .filter(|meta| meta.value.get("optional").and_then(|e| e.value.as_text()) == Some("true"))
        .map(|meta| meta.key.clone())
        .collect();
    Ok(Entry {
        package: package.to_owned(),
        version: version.to_owned(),
        source: field("resolution").map_or(LockSource::ASSUMED, resolution_source),
        checksum: field("checksum").map(str::to_owned),
        requests,
        peers,
        optional_peers,
    })
}

/// The source a `resolution` (`name@<protocol>...`) names. The `npm:`
/// protocol installs from the registry the project's settings name, which
/// the lock does not; a git source carries `#commit=`; a `workspace:`
/// names its folder. A `link:`, `portal:` or `file:` path is relative to
/// the workspace its `::locator=` names; one whose workspace cannot be told
/// is kept as written.
fn resolution_source(resolution: &str) -> LockSource {
    let Some(name) = yarn_descriptor_name(resolution) else {
        return LockSource::Other(resolution.to_owned());
    };
    let rest = &resolution[name.len() + 1..];
    if rest.starts_with("npm:") {
        return LockSource::ASSUMED;
    }
    if let Some(folder) = rest.strip_prefix("workspace:") {
        let folder = folder.split("::").next().unwrap_or_default();
        return LockSource::Path(Some(folder.to_owned()));
    }
    let local = ["link:", "portal:", "file:"]
        .iter()
        .find_map(|protocol| rest.strip_prefix(protocol));
    if let Some(written) = local {
        let (folder, params) = written.split_once("::").unwrap_or((written, ""));
        return locator_workspace(params).map_or_else(
            || LockSource::Other(rest.to_owned()),
            |workspace| LockSource::Path(Some(join_relative(&workspace, folder))),
        );
    }
    git_at_commit(rest)
        .filter(|_| rest.contains("#commit="))
        .unwrap_or_else(|| LockSource::Other(rest.to_owned()))
}

/// The folder of the workspace a `locator=` parameter names
/// (`app%40workspace%3A.` is `.`). `None` when no locator is written or it
/// names no workspace.
fn locator_workspace(params: &str) -> Option<String> {
    let encoded = params
        .split('&')
        .find_map(|param| param.strip_prefix("locator="))?;
    let locator = percent_decoded(encoded)?;
    let name = yarn_descriptor_name(&locator)?;
    locator[name.len() + 1..]
        .strip_prefix("workspace:")
        .map(str::to_owned)
}

/// `text` with each `%XX` escape decoded; `None` when the bytes are not
/// UTF-8. A `%` with no two hex digits after it is kept as written.
fn percent_decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escape = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escape {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The entries of the mapping under `key`; none when the key is absent or empty.
fn section<'a>(map: &'a Yaml, key: &str) -> Result<&'a [yaml::Entry], ManifestError> {
    let Some(entry) = map.get(key) else {
        return Ok(&[]);
    };
    match &entry.value {
        Yaml::Map(entries) => Ok(entries),
        Yaml::Null => Ok(&[]),
        _ => Err(malformed(entry.line, format!("`{key}` is not a mapping"))),
    }
}

/// Every entry that meets `peer` for entry `index`: what each dependant
/// requests under that name, or, when the dependant has the same peer, what
/// meets it there. A worklist with a visited set, so a long or cyclic chain of
/// peers costs no stack.
fn peer_providers(
    entries: &[Entry],
    dependants: &[Vec<usize>],
    index: usize,
    peer: &str,
    resolve: &dyn Fn(&str, &str) -> Option<usize>,
) -> BTreeSet<usize> {
    let mut met = BTreeSet::new();
    let mut seen = BTreeSet::from([index]);
    let mut todo = vec![index];
    while let Some(current) = todo.pop() {
        for &dependant in &dependants[current] {
            let d = &entries[dependant];
            if let Some((name, range)) = d.requests.iter().find(|(name, _)| name == peer) {
                if let Some(target) = resolve(name, range) {
                    met.insert(target);
                }
            } else if d.peers.iter().any(|(p, _)| p == peer) && seen.insert(dependant) {
                todo.push(dependant);
            }
        }
    }
    met
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::manifest::UnresolvedDep;

    type Edge = (String, String, String);

    fn edges(graph: &LockGraph) -> Vec<Edge> {
        let mut out: Vec<_> = graph
            .edges
            .iter()
            .map(|e| {
                (
                    e.from_package.clone(),
                    e.to_package.clone(),
                    e.to_version.clone(),
                )
            })
            .collect();
        out.sort();
        out
    }

    fn edge(from: &str, to: &str, version: &str) -> Edge {
        (from.into(), to.into(), version.into())
    }

    fn unresolved(graph: &LockGraph) -> Vec<(&str, &str)> {
        graph
            .unresolved
            .iter()
            .map(
                |UnresolvedDep {
                     from_package,
                     dependency,
                     ..
                 }| { (from_package.as_str(), dependency.as_str()) },
            )
            .collect()
    }

    /// A lock in berry's documented shape: a root workspace and a member
    /// asked for as `workspace:^`, a scoped package keyed by two
    /// descriptors, an alias, `portal:`, `link:` and `patch:` entries, and
    /// peers met directly, met through a dependant's own peer, left optional
    /// and left unmet.
    const LOCK: &str = r##"# This file is generated by running "yarn install" inside your project.
# Manual changes might be lost - proceed with caution!

__metadata:
  version: 8
  cacheKey: 10c0

"@scope/core@npm:2.0.0":
  version: 2.0.0
  resolution: "@scope/core@npm:2.0.0"
  peerDependencies:
    react: "*"
  languageName: node
  linkType: hard

"@scope/ui@npm:^1.0.0, @scope/ui@npm:^1.1.0":
  version: 1.2.0
  resolution: "@scope/ui@npm:1.2.0"
  dependencies:
    "@scope/core": "npm:2.0.0"
  peerDependencies:
    react: ">=17"
    react-dom: ">=17"
    vue: "*"
  peerDependenciesMeta:
    vue:
      optional: true
  languageName: node
  linkType: hard

"app@workspace:.":
  version: 0.0.0-use.local
  resolution: "app@workspace:."
  dependencies:
    "@scope/ui": "npm:^1.0.0"
    gone: "npm:^9.0.0"
    lib: "workspace:^"
    linked: "link:./linked::locator=app%40workspace%3A."
    local: "portal:./local::locator=app%40workspace%3A."
    react: "npm:^18.2.0"
    resolve: "patch:resolve@npm%3A^1.22.1#optional!builtin<compat/resolve>"
    string-width-cjs: "npm:string-width@^4.2.0"
  languageName: unknown
  linkType: soft

"lib@workspace:^, lib@workspace:packages/lib":
  version: 0.0.0-use.local
  resolution: "lib@workspace:packages/lib"
  dependencies:
    "@scope/ui": "npm:^1.1.0"
  languageName: unknown
  linkType: soft

"linked@link:./linked::locator=app%40workspace%3A.":
  version: 0.0.0-use.local
  resolution: "linked@link:./linked::locator=app%40workspace%3A."
  languageName: node
  linkType: soft

"local@portal:./local::locator=app%40workspace%3A.":
  version: 0.0.0-use.local
  resolution: "local@portal:./local::locator=app%40workspace%3A."
  languageName: node
  linkType: soft

"loose-envify@npm:^1.1.0":
  version: 1.4.0
  resolution: "loose-envify@npm:1.4.0"
  bin:
    loose-envify: cli.js
  languageName: node
  linkType: hard

"path-parse@npm:^1.0.7":
  version: 1.0.7
  resolution: "path-parse@npm:1.0.7"
  languageName: node
  linkType: hard

"react@npm:^18.2.0":
  version: 18.2.0
  resolution: "react@npm:18.2.0"
  dependencies:
    loose-envify: "npm:^1.1.0"
  languageName: node
  linkType: hard

"resolve@npm:^1.22.1":
  version: 1.22.8
  resolution: "resolve@npm:1.22.8"
  dependencies:
    path-parse: "npm:^1.0.7"
  languageName: node
  linkType: hard

"resolve@patch:resolve@npm%3A^1.22.1#optional!builtin<compat/resolve>":
  version: 1.22.8
  resolution: "resolve@patch:resolve@npm%3A1.22.8#optional!builtin<compat/resolve>::version=1.22.8&hash=c3c19d"
  dependencies:
    path-parse: "npm:^1.0.7"
  languageName: node
  linkType: hard

"string-width-cjs@npm:string-width@npm:^4.2.0":
  version: 4.2.3
  resolution: "string-width@npm:4.2.3"
  languageName: node
  linkType: hard
"##;

    #[test]
    fn a_berry_lock_reads_pins_by_resolution() {
        let graph = read(LOCK).unwrap();
        let mut pins: Vec<(&str, &str)> = graph
            .packages
            .iter()
            .map(|p| (p.package.as_str(), p.version.as_str()))
            .collect();
        pins.sort_unstable();
        assert_eq!(
            pins,
            vec![
                ("@scope/core", "2.0.0"),
                ("@scope/ui", "1.2.0"),
                ("app", "0.0.0-use.local"),
                ("lib", "0.0.0-use.local"),
                ("linked", "0.0.0-use.local"),
                ("local", "0.0.0-use.local"),
                ("loose-envify", "1.4.0"),
                ("path-parse", "1.0.7"),
                ("react", "18.2.0"),
                ("resolve", "1.22.8"),
                ("string-width", "4.2.3"),
            ]
        );
    }

    /// A `link:`, `portal:` or `file:` path is relative to the workspace its
    /// `::locator=` names; the source is relative to the lock's folder. A path
    /// whose workspace cannot be told is kept as written.
    #[test]
    fn a_local_resolution_is_relative_to_its_locators_workspace() {
        let path = |folder: &str| LockSource::Path(Some(folder.to_owned()));
        let other = |text: &str| LockSource::Other(text.to_owned());
        let cases = [
            (
                "linked@link:./linked::locator=app%40workspace%3A.",
                path("linked"),
            ),
            (
                "shared@link:../shared::locator=lib%40workspace%3Apackages%2Flib",
                path("packages/shared"),
            ),
            (
                "local@portal:./local::locator=app%40workspace%3A.",
                path("local"),
            ),
            (
                "v@file:./v.tgz::locator=%40scope%2Flib%40workspace%3Apackages%2Flib",
                path("packages/lib/v.tgz"),
            ),
            (
                "x@link:./x::locator=dep%40npm%3A1.0.0",
                other("link:./x::locator=dep%40npm%3A1.0.0"),
            ),
            ("y@link:./y", other("link:./y")),
            ("lib@workspace:packages/lib", path("packages/lib")),
        ];
        for (resolution, want) in cases {
            assert_eq!(resolution_source(resolution), want, "{resolution}");
        }
    }

    /// Every edge names the entry its descriptor lists; a peer goes to what
    /// the dependants give under its name, through a dependant's own peer
    /// too. A request no key lists and a required peer nobody meets are
    /// unresolved; an optional peer nobody meets is skipped.
    #[test]
    fn berry_edges_go_to_the_exact_entry_and_peers_to_what_dependants_give() {
        let graph = read(LOCK).unwrap();
        assert_eq!(
            edges(&graph),
            vec![
                edge("@scope/core", "react", "18.2.0"),
                edge("@scope/ui", "@scope/core", "2.0.0"),
                edge("@scope/ui", "react", "18.2.0"),
                edge("app", "@scope/ui", "1.2.0"),
                edge("app", "lib", "0.0.0-use.local"),
                edge("app", "linked", "0.0.0-use.local"),
                edge("app", "local", "0.0.0-use.local"),
                edge("app", "react", "18.2.0"),
                edge("app", "resolve", "1.22.8"),
                edge("app", "string-width", "4.2.3"),
                edge("lib", "@scope/ui", "1.2.0"),
                edge("react", "loose-envify", "1.4.0"),
                edge("resolve", "path-parse", "1.0.7"),
            ]
        );
        assert_eq!(
            unresolved(&graph),
            vec![("@scope/ui", "react-dom"), ("app", "gone")]
        );
    }

    /// A trimmed real berry lock: entries copied whole from
    /// https://github.com/yarnpkg/berry/blob/master/yarn.lock (metadata
    /// version 10), closed under their dependencies, with two `patch:`
    /// entries and the plain entries they patch. The one peer the trim cut
    /// away (`postcss`, met in the full lock by the workspaces) is unresolved.
    #[test]
    fn a_real_berry_lock_reads_every_pin_and_exact_edge() {
        let graph = read(include_str!(
            "../tests/fixtures/lockfiles/yarn-berry-real/yarn.lock"
        ))
        .unwrap();
        assert_eq!(
            graph.packages.len(),
            10,
            "twelve entries, two of them patches"
        );
        assert_eq!(graph.edges.len(), 10);
        let edges = edges(&graph);
        assert!(
            edges.contains(&edge("fdir", "picomatch", "4.0.3")),
            "a peer met by tinyglobby"
        );
        assert!(edges.contains(&edge("resolve", "path-parse", "1.0.7")));
        assert_eq!(
            unresolved(&graph),
            vec![("@csstools/postcss-exponential-functions", "postcss")]
        );
    }

    /// A peer passed up a long chain of dependants that each have it too is
    /// met by what the top of the chain requests, for every link.
    #[test]
    fn a_peer_passed_up_a_long_chain_is_met_at_its_top() {
        const LINKS: usize = 2000;
        let mut lock = String::from(
            "__metadata:\n  version: 8\n\n\"x@npm:1.0.0\":\n  version: 1.0.0\n  resolution: \"x@npm:1.0.0\"\n",
        );
        for i in 0..LINKS {
            lock.push_str(&format!(
                "\n\"p{i}@npm:1.0.0\":\n  version: 1.0.0\n  resolution: \"p{i}@npm:1.0.0\"\n  dependencies:\n"
            ));
            if i == 0 {
                lock.push_str("    x: \"npm:1.0.0\"\n");
            }
            if i + 1 < LINKS {
                lock.push_str(&format!("    p{}: \"npm:1.0.0\"\n", i + 1));
            }
            if i > 0 {
                lock.push_str("  peerDependencies:\n    x: \"*\"\n");
            }
        }
        let graph = read(&lock).unwrap();
        let to_x = graph.edges.iter().filter(|e| e.to_package == "x").count();
        assert_eq!(
            to_x, LINKS,
            "p0 requests x, and every other link's peer is met by it"
        );
        assert!(graph.unresolved.is_empty(), "{:?}", graph.unresolved);
    }

    #[test]
    fn the_format_is_told_by_content_not_by_name() {
        assert!(is_berry(LOCK));
        let v1 = include_str!("../tests/fixtures/lockfiles/yarn-v1/yarn.lock");
        assert!(!is_berry(v1));
    }

    #[test]
    fn an_unknown_metadata_version_is_refused_naming_it() {
        let lock = "__metadata:\n  version: 3\n\n\"a@npm:1.0.0\":\n  version: 1.0.0\n  resolution: \"a@npm:1.0.0\"\n";
        let err = read(lock).unwrap_err();
        assert!(
            matches!(
                &err,
                ManifestError::UnsupportedLockVersion { format: "yarn.lock", version }
                    if version == "3"
            ),
            "{err:?}"
        );
    }

    #[test]
    fn an_entry_without_a_version_fails_naming_its_line() {
        let lock = "__metadata:\n  version: 8\n\n\"a@npm:1.0.0\":\n  resolution: \"a@npm:1.0.0\"\n";
        let err = read(lock).unwrap_err();
        assert!(
            matches!(
                err,
                ManifestError::MalformedLock {
                    format: "yarn.lock",
                    line: 4,
                    ..
                }
            ),
            "{err:?}"
        );
    }
}
