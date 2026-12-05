//! [`BunManifestParser`]: `package.json` / `bun.lock`.
//!
//! `bun.lock` is JSON with comments and trailing commas (JSONC). No grammar
//! bage ships reads that, so [`strip_jsonc`] blanks the comments and drops
//! the trailing commas, and serde reads the rest as JSON. The format, as bun's
//! own writer and reader (`src/install/lockfile/bun.lock.rs` in
//! oven-sh/bun) define it:
//! - `lockfileVersion`: 0 to 3 are read; every other is refused with
//!   [`ManifestError::UnsupportedLockVersion`].
//! - `workspaces`: each workspace folder (`""` for the root) with its
//!   `name`, maybe its `version`, and the dependencies it declares.
//! - `packages`: each key is the path a package is placed at: `a`, or
//!   `a/b` for a copy of `b` placed under `a`, a scoped name being two
//!   segments. Each value is an array whose first item is `name@resolution`
//!   (`a@1.0.0`, `a@workspace:packages/a`, `a@github:user/repo#sha`, a
//!   tarball, `link:` or `file:` source) and whose first object, when
//!   there is one, holds the package's dependencies.
//!
//! The pin is the name and the resolution: the version for a registry package,
//! bun's own source text for the rest. A dependency resolves as bun resolves
//! it: the nearest path up from the dependant that holds its name. A required
//! dependency with no such path is unresolved; an optional one is counted in
//! [`LockGraph::optional_not_locked`].
//! bun binds a peer by version range before its path, which needs a semver
//! check this reader does not make, so a peer gives no edge; a required peer
//! with no copy of its name on that path is unresolved, with its range.
//!
//! The binary `bun.lockb` is refused with [`ManifestError::BinaryLock`].

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use crate::manifest::{
    DeclaredDep, GraphBuilder, LockEdge, LockGraph, LockedDep, ManifestError, ManifestParser,
    NpmManifestParser,
};
use crate::source::{LockSource, git_at_commit, npm_resolved, registry_id};

/// The lockfile name every error of this reader carries.
const FORMAT: &str = "bun.lock";

/// What opens every binary `bun.lockb`.
const BINARY_MAGIC: &str = "bun-lockfile-format-v";

/// [`ManifestParser`] for `package.json` / `bun.lock`.
///
/// bun installs from the npm registry, so its packages share the `npm`
/// ecosystem: one package-version is one node whichever lockfile pinned it.
pub struct BunManifestParser;

impl ManifestParser for BunManifestParser {
    fn ecosystem(&self) -> &'static str {
        "npm"
    }

    fn parse_manifest(&self, content: &str) -> Result<Vec<DeclaredDep>, ManifestError> {
        NpmManifestParser.parse_manifest(content)
    }

    fn parse_lock(&self, content: &str) -> Result<Vec<LockedDep>, ManifestError> {
        Ok(self.parse_lock_graph(content)?.packages)
    }

    fn parse_lock_edges(&self, content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        Ok(self.parse_lock_graph(content)?.edges)
    }

    fn parse_lock_graph(&self, content: &str) -> Result<LockGraph, ManifestError> {
        read(content)
    }
}

#[derive(Deserialize)]
struct RawLock {
    #[serde(rename = "lockfileVersion")]
    lockfile_version: Option<Value>,
    #[serde(default)]
    workspaces: BTreeMap<String, Needs>,
    #[serde(default)]
    packages: BTreeMap<String, Vec<Value>>,
}

/// The dependency maps of a workspace or a package; a workspace adds its
/// `name` and `version`.
#[derive(Deserialize, Default)]
struct Needs {
    name: Option<String>,
    version: Option<String>,
    #[serde(default)]
    dependencies: BTreeMap<String, String>,
    #[serde(default, rename = "devDependencies")]
    dev_dependencies: BTreeMap<String, String>,
    #[serde(default, rename = "optionalDependencies")]
    optional_dependencies: BTreeMap<String, String>,
    #[serde(default, rename = "peerDependencies")]
    peer_dependencies: BTreeMap<String, String>,
    #[serde(default, rename = "optionalPeers")]
    optional_peers: Vec<String>,
}

impl Needs {
    /// The peers bun must find installed, each with its range.
    fn required_peers(&self) -> Vec<(String, String)> {
        self.peer_dependencies
            .iter()
            .filter(|(name, _)| !self.optional_peers.contains(name))
            .map(|(name, range)| (name.clone(), range.clone()))
            .collect()
    }
}

/// One placed package: its name, its resolution, its source and checksum,
/// what it needs, and the peers it requires.
struct Placed {
    name: String,
    resolution: String,
    source: LockSource,
    checksums: Vec<String>,
    needs: BTreeMap<String, Need>,
    peers: Vec<(String, String)>,
}

/// One dependency: true when it is required, and the range asked for.
type Need = (bool, String);

fn bad_entry(entry: &str, detail: &str) -> ManifestError {
    ManifestError::InvalidLockEntry {
        format: FORMAT,
        entry: entry.to_owned(),
        detail: detail.to_owned(),
    }
}

fn read(content: &str) -> Result<LockGraph, ManifestError> {
    if content.get(..64).unwrap_or(content).contains(BINARY_MAGIC) {
        return Err(ManifestError::BinaryLock {
            format: "bun.lockb",
            remedy: "run `bun install --save-text-lockfile --frozen-lockfile --lockfile-only` to write a bun.lock",
        });
    }
    let raw: RawLock = serde_json::from_str(&strip_jsonc(content))?;
    match &raw.lockfile_version {
        Some(Value::Number(n)) if n.as_u64().is_some_and(|v| v <= 3) => {}
        other => {
            return Err(ManifestError::UnsupportedLockVersion {
                format: FORMAT,
                version: other
                    .as_ref()
                    .map_or_else(|| "absent".to_owned(), Value::to_string),
            });
        }
    }

    // Each path's package; a workspace member's dependencies live under
    // `workspaces`, keyed by its folder.
    let members: BTreeMap<&str, &Needs> = raw
        .workspaces
        .iter()
        .map(|(folder, needs)| (folder.as_str(), needs))
        .collect();
    let mut placed: BTreeMap<&str, Placed> = BTreeMap::new();
    for (path, items) in &raw.packages {
        let ident = items
            .first()
            .and_then(Value::as_str)
            .ok_or_else(|| bad_entry(path, "does not open with `name@resolution`"))?;
        let (name, resolution) = split_name(ident)
            .ok_or_else(|| bad_entry(path, "does not open with `name@resolution`"))?;
        let (needs, peers) = match resolution.strip_prefix("workspace:") {
            Some(folder) => {
                let member = members.get(folder).copied();
                (
                    workspace_needs(member),
                    member.map(Needs::required_peers).unwrap_or_default(),
                )
            }
            None => {
                let info = items.iter().skip(1).find(|v| v.is_object());
                let info: Needs = match info {
                    Some(v) => serde_json::from_value(v.clone())?,
                    None => Needs::default(),
                };
                (package_needs(&info), info.required_peers())
            }
        };
        placed.insert(
            path,
            Placed {
                name: name.to_owned(),
                resolution: resolution.to_owned(),
                source: source(resolution, items),
                checksums: checksum(resolution, items),
                needs,
                peers,
            },
        );
    }

    let mut graph = GraphBuilder::default();
    for (path, package) in &placed {
        graph.pin(
            &package.name,
            &package.resolution,
            package.source.clone(),
            package.checksums.clone(),
        );
        add_edges(
            &mut graph,
            &placed,
            path,
            &package.name,
            &package.resolution,
            &package.needs,
        );
        for (peer, range) in &package.peers {
            if resolve(&placed, path, peer).is_none() {
                graph.unresolved(&package.name, &package.resolution, peer, range);
            }
        }
    }
    // The root project is a package only when it declares a name and a
    // version; without both it starts no edge, and only a required request
    // the lock does not pin is unresolved.
    if let Some(root) = members.get("") {
        let needs = workspace_needs(Some(root));
        match (&root.name, &root.version) {
            (Some(name), Some(version)) => {
                graph.pin(
                    name,
                    version,
                    LockSource::Path(Some(".".to_owned())),
                    Vec::new(),
                );
                add_edges(&mut graph, &placed, "", name, version, &needs);
            }
            (name, _) => {
                let name = name.as_deref().unwrap_or_default();
                for (dep, (required, range)) in &needs {
                    if *required {
                        let target = resolve(&placed, "", dep)
                            .map(|t| (t.name.as_str(), t.resolution.as_str()));
                        graph.required(name, "", dep, range, target);
                    }
                }
            }
        }
    }
    Ok(graph.finish())
}

/// True for a resolution that is a registry version: one that names no
/// protocol and no URL.
fn is_registry_version(resolution: &str) -> bool {
    !resolution.contains(':')
}

/// The source a package's resolution names. A registry package's array
/// holds its registry at index 1, empty for the default one.
fn source(resolution: &str, items: &[Value]) -> LockSource {
    if is_registry_version(resolution) {
        return match items
            .get(1)
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty())
        {
            Some(registry) => LockSource::Registry(registry_id(registry)),
            None => LockSource::ASSUMED,
        };
    }
    let local = ["workspace:", "link:", "file:"]
        .iter()
        .find_map(|prefix| resolution.strip_prefix(prefix));
    if let Some(folder) = local {
        return LockSource::Path(Some(folder.to_owned()));
    }
    if resolution.starts_with("github:") || resolution.starts_with("git") {
        return git_at_commit(resolution)
            .unwrap_or_else(|| LockSource::Other(resolution.to_owned()));
    }
    npm_resolved(Some(resolution))
}

/// A registry package's checksum, at index 3 of its array.
fn checksum(resolution: &str, items: &[Value]) -> Vec<String> {
    if !is_registry_version(resolution) {
        return Vec::new();
    }
    items
        .get(3)
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
        .map(str::to_owned)
        .into_iter()
        .collect()
}

/// A workspace's dependencies: its dev dependencies are installed too.
fn workspace_needs(needs: Option<&Needs>) -> BTreeMap<String, Need> {
    let Some(needs) = needs else {
        return BTreeMap::new();
    };
    let mut out = package_needs(needs);
    out.extend(
        needs
            .dev_dependencies
            .iter()
            .map(|(n, range)| (n.clone(), (true, range.clone()))),
    );
    out
}

/// A package's dependencies: required, then optional.
fn package_needs(needs: &Needs) -> BTreeMap<String, Need> {
    let mut out: BTreeMap<String, Need> = needs
        .optional_dependencies
        .iter()
        .map(|(n, range)| (n.clone(), (false, range.clone())))
        .collect();
    out.extend(
        needs
            .dependencies
            .iter()
            .map(|(n, range)| (n.clone(), (true, range.clone()))),
    );
    out
}

fn add_edges(
    graph: &mut GraphBuilder,
    placed: &BTreeMap<&str, Placed>,
    path: &str,
    name: &str,
    version: &str,
    needs: &BTreeMap<String, Need>,
) {
    for (dep, (required, range)) in needs {
        match resolve(placed, path, dep) {
            Some(target) => graph.edge(name, version, &target.name, &target.resolution),
            None if *required => graph.unresolved(name, version, dep, range),
            None => graph.optional_not_locked(name, version, dep, range),
        }
    }
}

/// The package `dep` resolves to from the package placed at `path`: the
/// nearest of `path/dep`, then each shorter prefix of `path` with `/dep`,
/// then `dep` itself.
fn resolve<'a>(placed: &'a BTreeMap<&str, Placed>, path: &str, dep: &str) -> Option<&'a Placed> {
    let segments = path_segments(path);
    (0..=segments.len()).rev().find_map(|depth| {
        let prefix = &segments[..depth];
        let key = if prefix.is_empty() {
            dep.to_owned()
        } else {
            format!("{}/{dep}", prefix.join("/"))
        };
        placed.get(key.as_str())
    })
}

/// The package names a path is made of; a scoped name is its two segments.
fn path_segments(path: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = path;
    while !rest.is_empty() {
        let mut end = rest.find('/').unwrap_or(rest.len());
        if rest.starts_with('@') && end < rest.len() {
            end += 1 + rest[end + 1..].find('/').unwrap_or(rest.len() - end - 1);
        }
        out.push(&rest[..end]);
        rest = rest.get(end + 1..).unwrap_or_default();
    }
    out
}

/// Splits `name@resolution`; a scoped name's own leading `@` is not the
/// separator.
fn split_name(text: &str) -> Option<(&str, &str)> {
    let at = text.get(1..)?.find('@')? + 1;
    let (name, resolution) = (&text[..at], &text[at + 1..]);
    (!resolution.is_empty()).then_some((name, resolution))
}

/// JSON text from JSONC: each comment becomes spaces, keeping its line
/// breaks so serde's line numbers stay true, and a comma before a closing
/// bracket or brace is dropped.
fn strip_jsonc(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for skipped in chars.by_ref() {
                    if skipped == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for skipped in chars.by_ref() {
                    if last == '*' && skipped == '/' {
                        break;
                    }
                    out.push(if skipped == '\n' { '\n' } else { ' ' });
                    last = skipped;
                }
            }
            _ => out.push(c),
        }
    }
    drop_trailing_commas(&out)
}

/// Drops each comma outside a string whose next non-space character closes
/// an array or object.
fn drop_trailing_commas(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut in_string = false;
    let mut escaped = false;
    for (i, c) in src.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
        } else if c == ',' {
            let next = bytes[i + 1..].iter().find(|b| !b.is_ascii_whitespace());
            if matches!(next, Some(b']' | b'}')) {
                out.push(' ');
                continue;
            }
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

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

    /// A lock in bun's documented shape, with comments and trailing commas: a
    /// versioned root and a member workspace, a copy of `ms` placed under
    /// `debug` beside the hoisted one, a scoped copy placed under a scoped
    /// package, an alias key, git and tarball sources, a missing optional and
    /// a missing required dependency, and a peer.
    const LOCK: &str = r##"{
  // written by bun
  "lockfileVersion": 1,
  "workspaces": {
    "": {
      "name": "app",
      "version": "1.0.0",
      "dependencies": {
        "debug": "^4.3.4",
        "@s/a": "^1.0.0",
        "lib": "workspace:*",
        "sw": "npm:string-width@4.2.3",
      },
      "devDependencies": {
        "tool": "github:me/tool",
      },
    },
    "packages/lib": {
      "name": "lib",
      "dependencies": {
        "ms": "^2.0.0",
        "gone": "^1.0.0",
      },
    },
  },
  "packages": {
    "@s/a": ["@s/a@1.0.0", "", { "dependencies": { "@s/b": "^2.0.0" } }, "sha512-a"],
    "@s/a/@s/b": ["@s/b@2.0.0", "", {}, "sha512-b2"],
    "@s/b": ["@s/b@1.0.0", "", {}, "sha512-b1"],
    "debug": ["debug@4.3.4", "", { "dependencies": { "ms": "2.1.2" }, "optionalDependencies": { "fsevents": "^2.0.0" }, "peerDependencies": { "supports-color": "*", "sc-maybe": "*" }, "optionalPeers": ["sc-maybe"] }, "sha512-d"],
    "debug/ms": ["ms@2.1.2", "", {}, "sha512-m1"],
    /* the hoisted ms */
    "ms": ["ms@2.1.3", "", {}, "sha512-m2"],
    "lib": ["lib@workspace:packages/lib"],
    "sw": ["string-width@4.2.3", "", {}, "sha512-s"],
    "tool": ["tool@github:me/tool#abc1234", { "dependencies": { "tar": "https://example.com/tar.tgz" } }, "me-tool-abc1234"],
    "tar": ["tar@https://example.com/tar.tgz", {}],
  },
}
"##;

    #[test]
    fn a_bun_lock_reads_pins_with_their_resolution() {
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
                ("@s/a", "1.0.0"),
                ("@s/b", "1.0.0"),
                ("@s/b", "2.0.0"),
                ("app", "1.0.0"),
                ("debug", "4.3.4"),
                ("lib", "workspace:packages/lib"),
                ("ms", "2.1.2"),
                ("ms", "2.1.3"),
                ("string-width", "4.2.3"),
                ("tar", "https://example.com/tar.tgz"),
                ("tool", "github:me/tool#abc1234"),
            ]
        );
    }

    /// Each dependency goes to the nearest placed copy up from its dependant.
    /// A missing required dependency and a required peer with no placed copy
    /// are unresolved; a missing optional dependency is counted apart, and an
    /// optional peer gives nothing.
    #[test]
    fn bun_edges_go_to_the_nearest_placed_copy() {
        let graph = read(LOCK).unwrap();
        assert_eq!(
            edges(&graph),
            vec![
                edge("@s/a", "@s/b", "2.0.0"),
                edge("app", "@s/a", "1.0.0"),
                edge("app", "debug", "4.3.4"),
                edge("app", "lib", "workspace:packages/lib"),
                edge("app", "string-width", "4.2.3"),
                edge("app", "tool", "github:me/tool#abc1234"),
                edge("debug", "ms", "2.1.2"),
                edge("lib", "ms", "2.1.3"),
                edge("tool", "tar", "https://example.com/tar.tgz"),
            ]
        );
        let unresolved: Vec<_> = graph
            .unresolved
            .iter()
            .map(|u| (u.from_package.as_str(), u.dependency.as_str()))
            .collect();
        assert_eq!(
            unresolved,
            vec![("debug", "supports-color"), ("lib", "gone")]
        );
        assert_eq!(graph.optional_not_locked, 1, "debug's fsevents");
    }

    /// bun's own lock, whole, from https://github.com/oven-sh/bun/blob/main/bun.lock.
    /// Its root declares no version, so its requests give no edge; the lock
    /// pins each of them, so none is unresolved.
    #[test]
    fn a_real_bun_lock_reads_every_pin_and_exact_edge() {
        let graph = read(include_str!("../tests/fixtures/lockfiles/bun/bun.lock")).unwrap();
        assert_eq!(graph.packages.len(), 43);
        assert_eq!(graph.edges.len(), 38);
        assert!(graph.unresolved.is_empty(), "{:?}", graph.unresolved);
        let edges = edges(&graph);
        assert!(edges.contains(&edge("bun-types", "@types/node", "26.2.0")));
        assert!(edges.contains(&edge("esbuild", "@esbuild/linux-x64", "0.21.5")));
    }

    #[test]
    fn an_unknown_lock_version_is_refused_naming_it() {
        for (lock, want) in [
            ("{\"lockfileVersion\": 4}", "4"),
            ("{\"packages\": {}}", "absent"),
        ] {
            let err = read(lock).unwrap_err();
            assert!(
                matches!(
                    &err,
                    ManifestError::UnsupportedLockVersion { format: "bun.lock", version }
                        if version == want
                ),
                "{lock}: {err:?}"
            );
        }
    }

    #[test]
    fn a_binary_lockb_is_refused_naming_the_text_lockfile_flag() {
        let lockb = "#!/usr/bin/env bun\nbun-lockfile-format-v0\n\u{0}\u{0}";
        let err = read(lockb).unwrap_err();
        assert!(
            matches!(
                &err,
                ManifestError::BinaryLock {
                    format: "bun.lockb",
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(
            err.to_string().contains("bun install --save-text-lockfile"),
            "{err}"
        );
    }

    #[test]
    fn jsonc_comments_and_trailing_commas_go_and_strings_stay() {
        let src = "{\"a\": \"// not a comment, \\\" ]\", /* gone */ \"b\": [1, 2,], // gone\n}";
        let value: Value = serde_json::from_str(&strip_jsonc(src)).unwrap();
        assert_eq!(
            value,
            serde_json::json!({"a": "// not a comment, \" ]", "b": [1, 2]})
        );
    }

    #[test]
    fn a_scoped_path_splits_into_package_names() {
        assert_eq!(path_segments("@s/a/@s/b/c"), vec!["@s/a", "@s/b", "c"]);
        assert_eq!(path_segments("a"), vec!["a"]);
        assert!(path_segments("").is_empty());
    }
}
