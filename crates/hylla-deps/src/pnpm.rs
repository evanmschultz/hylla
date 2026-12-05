//! [`PnpmManifestParser`]: `package.json` / `pnpm-lock.yaml`.
//!
//! pnpm writes its lock as YAML. Hylla reads it with the YAML grammar bage
//! already ships, so no YAML crate is needed: [`crate::yaml`] turns bage's
//! syntax tree into a small value, refusing with a typed error each YAML
//! construct it does not read, and this module reads pnpm's shape from that
//! value.
//!
//! Two lock formats are read:
//! - `lockfileVersion: '9.0'`: the `packages` keys (`name@version`) are the
//!   pins; the `snapshots` keys add a peer suffix (`name@1.0.0(peer@2.0.0)`)
//!   and hold each pin's dependencies.
//! - `lockfileVersion: '6.0'`: the `packages` keys (`/name@version`, with the
//!   peer suffix) are the pins and hold the dependencies themselves; there is
//!   no `snapshots` section. A single-project lock keeps its declared
//!   dependencies at the top level instead of under `importers`.
//!
//! Every other version is refused with
//! [`ManifestError::UnsupportedLockVersion`]. In both formats the `importers`
//! hold each workspace project's declared dependencies.
//!
//! A dependency gives an edge only to a package the lock pins. One that
//! names no pinned package (a `link:` to a workspace project, a source the
//! lock has no entry for) is unresolved, with pnpm's own text as its request.

use std::collections::BTreeMap;

use crate::manifest::{
    DeclaredDep, GraphBuilder, LockEdge, LockGraph, LockedDep, ManifestError, ManifestParser,
    NpmManifestParser,
};
use crate::source::{LockSource, join_relative, npm_resolved};
use crate::yaml;

/// The lockfile name every error of this reader carries.
const FORMAT: &str = "pnpm-lock.yaml";

/// Dependency blocks a pin installs itself. Peer dependencies are installed by
/// the dependant, so they give no edge from this pin.
const EDGE_BLOCKS: [&str; 2] = ["dependencies", "optionalDependencies"];

/// Importer blocks and whether each one is a dev dependency.
const IMPORTER_BLOCKS: [(&str, bool); 3] = [
    ("dependencies", false),
    ("optionalDependencies", false),
    ("devDependencies", true),
];

/// [`ManifestParser`] for `package.json` / `pnpm-lock.yaml`.
///
/// pnpm installs from the npm registry, so its packages share the `npm`
/// ecosystem: one package-version is one node whichever lockfile pinned it.
pub struct PnpmManifestParser;

/// One dependency a workspace project declares, as the lock's `importers`
/// record it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PnpmImporterDep {
    /// The project's folder relative to the lock's folder (`.` for the root).
    pub importer: String,
    /// The name the project's `package.json` uses, with its `specifier`.
    pub declared: DeclaredDep,
    /// True for `devDependencies`; `dependencies` and
    /// `optionalDependencies` are prod.
    pub dev: bool,
    /// What pnpm installed for it, without the peer suffix. An alias gives its
    /// real package; a local target keeps pnpm's own text (`link:../lib`) as
    /// its version. Its source and checksums are the pin's; a `link:` or
    /// `file:` target the lock does not pin is that path.
    pub resolved: LockedDep,
}

impl ManifestParser for PnpmManifestParser {
    fn ecosystem(&self) -> &'static str {
        "npm"
    }

    fn parse_manifest(&self, content: &str) -> Result<Vec<DeclaredDep>, ManifestError> {
        NpmManifestParser.parse_manifest(content)
    }

    fn parse_lock(&self, content: &str) -> Result<Vec<LockedDep>, ManifestError> {
        Ok(read_lock(content)?.graph.packages)
    }

    fn parse_lock_edges(&self, content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        Ok(read_lock(content)?.graph.edges)
    }

    fn parse_lock_graph(&self, content: &str) -> Result<LockGraph, ManifestError> {
        Ok(read_lock(content)?.graph)
    }
}

impl PnpmManifestParser {
    /// Reads the lock's declared dependencies of every workspace project.
    ///
    /// # Errors
    ///
    /// The same as [`ManifestParser::parse_lock`]: invalid or unsupported YAML,
    /// an unread lock version, or a lock that breaks pnpm's shape.
    pub fn parse_importers(&self, content: &str) -> Result<Vec<PnpmImporterDep>, ManifestError> {
        Ok(read_lock(content)?.importers)
    }
}

/// The lock formats this reader reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    V6,
    V9,
}

/// Everything one lock yields.
struct PnpmLock {
    graph: LockGraph,
    importers: Vec<PnpmImporterDep>,
}

/// The pin each v6 package keyed by its source names in its fields, by that
/// key without its peer suffix: a dependency on it writes the key, not the
/// version.
type SourcePins = BTreeMap<String, (String, String)>;

fn malformed(line: usize, detail: impl Into<String>) -> ManifestError {
    ManifestError::MalformedLock {
        format: FORMAT,
        line,
        detail: detail.into(),
    }
}

fn read_lock(content: &str) -> Result<PnpmLock, ManifestError> {
    let documents = yaml::documents(content, FORMAT)?;
    let doc = project_document(&documents)?;
    let format = lock_format(doc)?;

    let packages = section(&doc.body, "packages")?;
    let mut graph = GraphBuilder::default();
    let mut sources = SourcePins::new();
    for entry in packages {
        let (name, version) = package_key(entry, format)?;
        if format == Format::V6 && !entry.key.starts_with('/') {
            sources.insert(
                strip_peers(&entry.key).to_owned(),
                (name.clone(), version.clone()),
            );
        }
        let (source, checksums) = resolution_source(entry);
        graph.pin(&name, &version, source, checksums);
    }
    let edge_entries = match format {
        Format::V6 => packages,
        Format::V9 => section(&doc.body, "snapshots")?,
    };
    for entry in edge_entries {
        let (name, version) = package_key(entry, format)?;
        read_edges(entry, &name, &version, format, &sources, &mut graph)?;
    }

    let graph = graph.finish();
    let origins: Origins = graph
        .packages
        .iter()
        .map(|p| {
            (
                (p.package.clone(), p.version.clone()),
                (p.source.clone(), p.checksums.clone()),
            )
        })
        .collect();
    let importers = read_importers(&doc.body, format, &sources, &origins)?;
    Ok(PnpmLock { graph, importers })
}

/// Each pin's source and checksums, by its name and version.
type Origins = BTreeMap<(String, String), (LockSource, Vec<String>)>;

/// The source and checksum a `packages` entry's `resolution` records. One
/// with only an `integrity` came from the registry the project's settings
/// name, which the lock does not.
fn resolution_source(entry: &yaml::Entry) -> (LockSource, Vec<String>) {
    let Some(resolution) = entry.value.get("resolution").map(|e| &e.value) else {
        return (LockSource::ASSUMED, Vec::new());
    };
    let field = |name: &str| resolution.get(name).and_then(|e| e.value.as_text());
    let checksums = field("integrity").map(str::to_owned).into_iter().collect();
    let source = match field("type") {
        Some("git") => match (field("repo"), field("commit")) {
            (Some(repo), Some(commit)) => LockSource::Git {
                url: repo.split(['?', '#']).next().unwrap_or_default().to_owned(),
                commit: commit.to_owned(),
            },
            (repo, _) => LockSource::Other(repo.unwrap_or_default().to_owned()),
        },
        Some("directory") => LockSource::Path(field("directory").map(str::to_owned)),
        _ => match field("tarball") {
            Some(tarball) => npm_resolved(Some(tarball)),
            None => LockSource::ASSUMED,
        },
    };
    (source, checksums)
}

/// The source of an importer's target: its pin's, else a `link:` or
/// `file:` path, which pnpm writes relative to the importer's own folder,
/// else none named.
fn importer_origin(
    importer: &str,
    package: &str,
    version: &str,
    written: &str,
    sources: &SourcePins,
    origins: &Origins,
) -> (LockSource, Vec<String>) {
    let pinned = sources
        .get(strip_peers(written))
        .cloned()
        .unwrap_or_else(|| (package.to_owned(), version.to_owned()));
    if let Some(origin) = origins.get(&pinned) {
        return origin.clone();
    }
    let local = version
        .strip_prefix("link:")
        .or_else(|| version.strip_prefix("file:"));
    match local {
        Some(folder) => (
            LockSource::Path(Some(join_relative(importer, folder))),
            Vec::new(),
        ),
        None => (LockSource::ASSUMED, Vec::new()),
    }
}

/// The document that describes the project.
///
/// Recent pnpm versions write two YAML documents: the first locks the pnpm
/// tool itself (its importer holds `packageManagerDependencies`), the second
/// locks the project. The tool's own pins are not the project's dependencies,
/// so the first document is skipped. A lock with one document is the project's,
/// unless that document is pnpm's own lock alone: it pins pnpm and no importer
/// declares a dependency of the project. Then, as when the project's document
/// is empty, the file pins nothing of the project and is refused with
/// [`ManifestError::ToolOnlyLock`]. Its `packages` are not a sign of the
/// project: pnpm's own lock lists pnpm and its platform binaries there.
fn project_document(documents: &[yaml::Document]) -> Result<&yaml::Document, ManifestError> {
    let is_tool_lock = |doc: &yaml::Document| -> Result<bool, ManifestError> {
        Ok(section(&doc.body, "importers")?
            .iter()
            .any(|importer| importer.value.get("packageManagerDependencies").is_some()))
    };
    let declares_project_dependencies = |doc: &yaml::Document| -> Result<bool, ManifestError> {
        for importer in section(&doc.body, "importers")? {
            for (block, _) in IMPORTER_BLOCKS {
                if !section(&importer.value, block)?.is_empty() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    };
    let tool_only = || ManifestError::ToolOnlyLock { format: FORMAT };
    match documents {
        [] => Err(malformed(1, "no YAML document")),
        [only] if is_tool_lock(only)? && !declares_project_dependencies(only)? => Err(tool_only()),
        [only] => Ok(only),
        [tool, project] => {
            if is_tool_lock(tool)? {
                if project.body == yaml::Yaml::Null {
                    return Err(tool_only());
                }
                Ok(project)
            } else {
                Err(malformed(
                    tool.line,
                    "the first of two documents is not pnpm's own lock (no `packageManagerDependencies`)",
                ))
            }
        }
        [_, _, third, ..] => Err(malformed(third.line, "more than two YAML documents")),
    }
}

fn lock_format(doc: &yaml::Document) -> Result<Format, ManifestError> {
    let entry = doc
        .body
        .get("lockfileVersion")
        .ok_or_else(|| malformed(doc.line, "no `lockfileVersion`"))?;
    match entry.value.as_text() {
        Some("9.0") => Ok(Format::V9),
        Some("6.0") => Ok(Format::V6),
        Some(other) => Err(ManifestError::UnsupportedLockVersion {
            format: FORMAT,
            version: other.to_owned(),
        }),
        None => Err(malformed(entry.line, "`lockfileVersion` is not text")),
    }
}

/// The entries of the mapping under `key`; none when the key is absent or empty.
fn section<'a>(map: &'a yaml::Yaml, key: &str) -> Result<&'a [yaml::Entry], ManifestError> {
    let Some(entry) = map.get(key) else {
        return Ok(&[]);
    };
    match &entry.value {
        yaml::Yaml::Map(entries) => Ok(entries),
        yaml::Yaml::Null => Ok(&[]),
        _ => Err(malformed(entry.line, format!("`{key}` is not a mapping"))),
    }
}

/// The `(package, version)` a `packages` or `snapshots` key names.
fn package_key(entry: &yaml::Entry, format: Format) -> Result<(String, String), ManifestError> {
    let key = match format {
        Format::V9 => Some(entry.key.as_str()),
        Format::V6 => entry.key.strip_prefix('/'),
    };
    if let Some((name, version)) = key.and_then(split_key) {
        return Ok((name.to_owned(), version.to_owned()));
    }
    // A v6 package from outside the registry (a tarball, a git commit) is keyed
    // by its source and names itself in its fields.
    if format == Format::V6 {
        let field = |name: &str| entry.value.get(name).and_then(|e| e.value.as_text());
        if let (Some(name), Some(version)) = (field("name"), field("version")) {
            return Ok((name.to_owned(), version.to_owned()));
        }
    }
    Err(malformed(
        entry.line,
        format!("package key {:?} is not `name@version`", entry.key),
    ))
}

/// Splits `name@version(peers)` into the name and the version without its peer
/// suffix. A scoped name's own leading `@` is not the separator.
fn split_key(key: &str) -> Option<(&str, &str)> {
    let at = key.get(1..)?.find('@')? + 1;
    let name = &key[..at];
    let version = strip_peers(&key[at + 1..]);
    (!version.is_empty()).then_some((name, version))
}

/// `text` without its peer suffix `(peer@1.0.0)`.
fn strip_peers(text: &str) -> &str {
    text.split('(').next().unwrap_or_default()
}

/// The package and version a dependency value installs. The value is a
/// version (`1.0.0`), maybe with a peer suffix, an alias of another package
/// (`real@1.0.0`, or `/real@1.0.0` in v6), or a local or remote source
/// (`link:../lib`), kept as pnpm wrote it.
fn resolve_dep(name: &str, value: &str, format: Format) -> (String, String) {
    let base = strip_peers(value);
    let alias = match format {
        Format::V6 => base.strip_prefix('/').and_then(split_key),
        Format::V9 => split_key(base).filter(|(real, _)| !real.contains(':')),
    };
    match alias {
        Some((real, version)) => (real.to_owned(), version.to_owned()),
        None => (name.to_owned(), base.to_owned()),
    }
}

/// Adds the edges of one pin. A v6 dependency that writes a source key goes
/// to the package that key pins; one whose target the lock does not pin is
/// given as unresolved by [`GraphBuilder::finish`].
fn read_edges(
    entry: &yaml::Entry,
    from_package: &str,
    from_version: &str,
    format: Format,
    sources: &SourcePins,
    graph: &mut GraphBuilder,
) -> Result<(), ManifestError> {
    for block in EDGE_BLOCKS {
        for dep in section(&entry.value, block)? {
            let value = dep
                .value
                .as_text()
                .ok_or_else(|| malformed(dep.line, "dependency has no version"))?;
            let (to_package, to_version) = match sources.get(strip_peers(value)) {
                Some(pinned) => pinned.clone(),
                None => resolve_dep(&dep.key, value, format),
            };
            graph.edge(from_package, from_version, &to_package, &to_version);
        }
    }
    Ok(())
}

fn read_importers(
    doc: &yaml::Yaml,
    format: Format,
    sources: &SourcePins,
    origins: &Origins,
) -> Result<Vec<PnpmImporterDep>, ManifestError> {
    let mut out = Vec::new();
    let mut read = |importer: &str, body: &yaml::Yaml| {
        read_importer(importer, body, format, sources, origins, &mut out)
    };
    if doc.get("importers").is_some() {
        for importer in section(doc, "importers")? {
            read(&importer.key, &importer.value)?;
        }
    } else if format == Format::V6 {
        read(".", doc)?;
    }
    Ok(out)
}

fn read_importer(
    importer: &str,
    body: &yaml::Yaml,
    format: Format,
    sources: &SourcePins,
    origins: &Origins,
    out: &mut Vec<PnpmImporterDep>,
) -> Result<(), ManifestError> {
    for (block, dev) in IMPORTER_BLOCKS {
        for dep in section(body, block)? {
            let field = |name: &str| dep.value.get(name).and_then(|e| e.value.as_text());
            let (Some(specifier), Some(version)) = (field("specifier"), field("version")) else {
                return Err(malformed(
                    dep.line,
                    "importer dependency lacks `specifier` or `version`",
                ));
            };
            let written = version;
            let (package, version) = resolve_dep(&dep.key, written, format);
            let (source, checksums) =
                importer_origin(importer, &package, &version, written, sources, origins);
            out.push(PnpmImporterDep {
                importer: importer.to_owned(),
                declared: DeclaredDep {
                    package: dep.key.clone(),
                    requirement: specifier.to_owned(),
                },
                dev,
                resolved: LockedDep {
                    package,
                    version,
                    source,
                    checksums,
                },
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use pretty_assertions::assert_eq;

    use super::*;

    fn pins(lock: &str) -> Vec<(String, String)> {
        PnpmManifestParser
            .parse_lock(lock)
            .unwrap()
            .into_iter()
            .map(|p| (p.package, p.version))
            .collect()
    }

    fn edges(lock: &str) -> Vec<(String, String, String, String)> {
        PnpmManifestParser
            .parse_lock_edges(lock)
            .unwrap()
            .into_iter()
            .map(|e| (e.from_package, e.from_version, e.to_package, e.to_version))
            .collect()
    }

    fn unresolved(lock: &str) -> Vec<(String, String, String, String)> {
        PnpmManifestParser
            .parse_lock_graph(lock)
            .unwrap()
            .unresolved
            .into_iter()
            .map(|u| (u.from_package, u.from_version, u.dependency, u.requested))
            .collect()
    }

    /// A v6 dependency on a git or `file:` package writes that package's
    /// source key, peer suffix and all; the edge goes to the pin the entry's own
    /// fields name. A source key the lock has no entry for is unresolved.
    #[test]
    fn v6_source_dependencies_go_to_the_pin_their_entry_names() {
        let lock = "lockfileVersion: '6.0'

packages:

  /app@1.0.0:
    resolution: {integrity: sha512-a}
    dependencies:
      tool: github.com/me/tool/abc123
      x: file:../x(react@19.0.0)
      gone: github.com/me/gone/def456

  github.com/me/tool/abc123:
    resolution: {tarball: https://codeload.github.com/me/tool/tar.gz/abc123}
    name: tool
    version: 0.1.0

  'file:../x(react@19.0.0)':
    resolution: {directory: ../x, type: directory}
    name: x
    version: 1.0.0
";
        assert_eq!(
            edges(lock),
            [
                (s("app"), s("1.0.0"), s("tool"), s("0.1.0")),
                (s("app"), s("1.0.0"), s("x"), s("1.0.0")),
            ]
        );
        assert_eq!(
            unresolved(lock),
            [(
                s("app"),
                s("1.0.0"),
                s("gone"),
                s("github.com/me/gone/def456")
            )]
        );
    }

    /// A dependency on a workspace project (`link:`) or on a version the lock
    /// does not pin gives no edge: it is unresolved, with pnpm's text.
    #[test]
    fn a_dependency_on_nothing_pinned_is_unresolved_with_pnpms_text() {
        let lock = "lockfileVersion: '9.0'

packages:

  a@1.0.0:
    resolution: {integrity: sha512-a}

snapshots:

  a@1.0.0:
    dependencies:
      lib: link:../lib
      b: 2.0.0
";
        assert!(edges(lock).is_empty());
        assert_eq!(
            unresolved(lock),
            [
                (s("a"), s("1.0.0"), s("b"), s("2.0.0")),
                (s("a"), s("1.0.0"), s("lib"), s("link:../lib")),
            ]
        );
    }

    type ImporterRow = (String, String, String, bool, String, String);

    fn importers(lock: &str) -> Vec<ImporterRow> {
        PnpmManifestParser
            .parse_importers(lock)
            .unwrap()
            .into_iter()
            .map(|d| {
                (
                    d.importer,
                    d.declared.package,
                    d.declared.requirement,
                    d.dev,
                    d.resolved.package,
                    d.resolved.version,
                )
            })
            .collect()
    }

    fn s(v: &str) -> String {
        v.to_owned()
    }

    fn row(importer: &str, name: &str, spec: &str, dev: bool, pkg: &str, ver: &str) -> ImporterRow {
        (s(importer), s(name), s(spec), dev, s(pkg), s(ver))
    }

    const V9: &str = "lockfileVersion: '9.0'

settings:
  autoInstallPeers: true

importers:

  .:
    dependencies:
      '@scope/app':
        specifier: ^1.0.0
        version: 1.2.0(react@19.0.0)
      str:
        specifier: npm:string-width@^4
        version: string-width@4.2.3
    optionalDependencies:
      fsevents:
        specifier: 2.3.3
        version: 2.3.3
    devDependencies:
      lib:
        specifier: workspace:*
        version: link:../lib

  packages/lib:
    devDependencies:
      react:
        specifier: 19.0.0
        version: 19.0.0

packages:

  '@scope/app@1.2.0':
    resolution: {integrity: sha512-a}
    peerDependencies:
      react: '*'

  fsevents@2.3.3:
    resolution: {integrity: sha512-b}
    os: [darwin]

  react@19.0.0:
    resolution: {integrity: sha512-c}

  string-width@4.2.3:
    resolution: {integrity: sha512-d}

snapshots:

  '@scope/app@1.2.0(react@19.0.0)':
    dependencies:
      react: 19.0.0
      sw: string-width@4.2.3
    optionalDependencies:
      fsevents: 2.3.3

  '@scope/app@1.2.0(react@18.0.0)':
    dependencies:
      react: 19.0.0
    transitivePeerDependencies:
      - supports-color

  fsevents@2.3.3: {}

  react@19.0.0: {}

  string-width@4.2.3: {}
";

    #[test]
    fn v9_pins_come_from_package_keys() {
        assert_eq!(
            pins(V9),
            [
                (s("@scope/app"), s("1.2.0")),
                (s("fsevents"), s("2.3.3")),
                (s("react"), s("19.0.0")),
                (s("string-width"), s("4.2.3")),
            ]
        );
    }

    #[test]
    fn v9_edges_come_from_snapshots_cut_peers_resolve_aliases_and_fold_variants() {
        // Two peer variants of @scope/app both depend on react 19.0.0: one edge.
        assert_eq!(
            edges(V9),
            [
                (s("@scope/app"), s("1.2.0"), s("fsevents"), s("2.3.3")),
                (s("@scope/app"), s("1.2.0"), s("react"), s("19.0.0")),
                (s("@scope/app"), s("1.2.0"), s("string-width"), s("4.2.3")),
            ]
        );
    }

    #[test]
    fn v9_importers_give_declared_dependencies_with_prod_or_dev() {
        assert_eq!(
            importers(V9),
            [
                row(".", "@scope/app", "^1.0.0", false, "@scope/app", "1.2.0"),
                row(
                    ".",
                    "str",
                    "npm:string-width@^4",
                    false,
                    "string-width",
                    "4.2.3"
                ),
                row(".", "fsevents", "2.3.3", false, "fsevents", "2.3.3"),
                row(".", "lib", "workspace:*", true, "lib", "link:../lib"),
                row("packages/lib", "react", "19.0.0", true, "react", "19.0.0"),
            ]
        );
    }

    /// A `link:` or `file:` target with no pin is written relative to its
    /// importer's own folder; its source is relative to the lock's folder.
    #[test]
    fn a_local_target_is_relative_to_its_importers_folder() {
        let lock = "lockfileVersion: '9.0'

importers:

  .:
    dependencies:
      lib:
        specifier: workspace:*
        version: link:packages/lib

  packages/app:
    dependencies:
      lib:
        specifier: workspace:*
        version: link:../lib
      outside:
        specifier: link:../../../ext
        version: link:../../../ext
      vendored:
        specifier: file:../../vendor/v
        version: file:../../vendor/v
";
        let got: Vec<(String, String, LockSource)> = PnpmManifestParser
            .parse_importers(lock)
            .unwrap()
            .into_iter()
            .map(|d| (d.importer, d.declared.package, d.resolved.source))
            .collect();
        let path = |folder: &str| LockSource::Path(Some(folder.to_owned()));
        assert_eq!(
            got,
            [
                (s("."), s("lib"), path("packages/lib")),
                (s("packages/app"), s("lib"), path("packages/lib")),
                (s("packages/app"), s("outside"), path("../ext")),
                (s("packages/app"), s("vendored"), path("vendor/v")),
            ]
        );
    }

    #[test]
    fn v9_skips_the_first_document_that_locks_pnpm_itself() {
        let tool = "---
lockfileVersion: '9.0'

importers:

  .:
    configDependencies: {}
    packageManagerDependencies:
      pnpm:
        specifier: 12.4.1
        version: 12.4.1

packages:

  pnpm@12.4.1:
    resolution: {integrity: sha512-e}

snapshots:

  pnpm@12.4.1: {}

---
";
        let lock = format!("{tool}{V9}");
        assert_eq!(pins(&lock), pins(V9));
        assert_eq!(edges(&lock), edges(V9));
        assert_eq!(importers(&lock), importers(V9));
    }

    /// A copy of the lock pnpm writes in a folder with no project: it holds
    /// only pnpm's own document, so it pins nothing of the project and the
    /// refusal says so, with or without the empty document after it.
    #[test]
    fn a_lock_of_pnpm_alone_pins_nothing_and_says_so() {
        let lock = include_str!("../tests/fixtures/lockfiles/pnpm-tool-only/lock.yaml");
        let one_document = lock
            .trim_end()
            .strip_suffix("---")
            .expect("the copy ends with an empty document");
        for text in [lock, one_document] {
            match PnpmManifestParser.parse_lock_graph(text) {
                Err(ManifestError::ToolOnlyLock {
                    format: "pnpm-lock.yaml",
                }) => {}
                other => panic!("{other:?}"),
            }
        }
    }

    /// One document whose importer pins pnpm beside the project's own
    /// dependencies is the project's lock: it is read, not refused.
    #[test]
    fn one_document_pinning_pnpm_beside_the_projects_dependencies_is_read() {
        let lock = V9.replacen(
            "  .:\n",
            "  .:\n    packageManagerDependencies:\n      pnpm:\n        specifier: 12.4.1\n        version: 12.4.1\n",
            1,
        );
        assert_ne!(lock, V9);
        assert_eq!(pins(&lock), pins(V9));
        assert_eq!(edges(&lock), edges(V9));
        assert_eq!(importers(&lock), importers(V9));
    }

    #[test]
    fn two_documents_whose_first_is_not_pnpms_own_lock_fail_loud() {
        let lock = format!("---\nlockfileVersion: '9.0'\n---\n{V9}");
        match PnpmManifestParser.parse_lock(&lock) {
            Err(ManifestError::MalformedLock { line: 1, .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn three_documents_fail_loud_naming_the_third() {
        let lock = "---\na: 1\n---\nb: 2\n---\nlockfileVersion: '9.0'\n";
        match PnpmManifestParser.parse_lock(lock) {
            Err(ManifestError::MalformedLock { line: 5, .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    /// Written by pnpm's documented v6 format (slash-prefixed keys, peer
    /// suffixes in parentheses, dependencies inside `packages`); no real v6
    /// lock is in this repository to check it against.
    const V6: &str = "lockfileVersion: '6.0'

settings:
  autoInstallPeers: true
  excludeLinksFromLockfile: false

importers:

  .:
    dependencies:
      '@scope/app':
        specifier: ^1.0.0
        version: 1.2.0(react@19.0.0)
      str:
        specifier: npm:string-width@^4
        version: /string-width@4.2.3
    devDependencies:
      react:
        specifier: 19.0.0
        version: 19.0.0

packages:

  /@scope/app@1.2.0(react@19.0.0):
    resolution: {integrity: sha512-a}
    peerDependencies:
      react: '*'
    dependencies:
      react: 19.0.0
      sw: /string-width@4.2.3
    dev: false

  /@scope/app@1.2.0(react@18.0.0):
    resolution: {integrity: sha512-a}
    dependencies:
      react: 19.0.0
    dev: false

  /react@19.0.0:
    resolution: {integrity: sha512-c}

  /string-width@4.2.3:
    resolution: {integrity: sha512-d}
    optionalDependencies:
      fsevents: 2.3.3

  github.com/me/tool/abc123:
    resolution: {tarball: https://codeload.github.com/me/tool/tar.gz/abc123}
    name: tool
    version: 0.1.0
";

    #[test]
    fn v6_pins_and_edges_come_from_slash_keys() {
        assert_eq!(
            pins(V6),
            [
                (s("@scope/app"), s("1.2.0")),
                (s("react"), s("19.0.0")),
                (s("string-width"), s("4.2.3")),
                (s("tool"), s("0.1.0")),
            ]
        );
        assert_eq!(
            edges(V6),
            [
                (s("@scope/app"), s("1.2.0"), s("react"), s("19.0.0")),
                (s("@scope/app"), s("1.2.0"), s("string-width"), s("4.2.3")),
            ]
        );
        // fsevents is not pinned, so that dependency gives no edge.
        assert_eq!(
            unresolved(V6),
            [(s("string-width"), s("4.2.3"), s("fsevents"), s("2.3.3"))]
        );
        assert_eq!(
            importers(V6),
            [
                row(".", "@scope/app", "^1.0.0", false, "@scope/app", "1.2.0"),
                row(
                    ".",
                    "str",
                    "npm:string-width@^4",
                    false,
                    "string-width",
                    "4.2.3"
                ),
                row(".", "react", "19.0.0", true, "react", "19.0.0"),
            ]
        );
    }

    #[test]
    fn v6_single_project_keeps_declared_dependencies_at_the_top() {
        let lock = "lockfileVersion: '6.0'

dependencies:
  react:
    specifier: ^19.0.0
    version: 19.0.0

devDependencies:
  vite:
    specifier: 8.0.0
    version: 8.0.0

packages:

  /react@19.0.0:
    resolution: {integrity: sha512-c}
    dev: false

  /vite@8.0.0:
    resolution: {integrity: sha512-v}
    dev: true
";
        assert_eq!(
            importers(lock),
            [
                row(".", "react", "^19.0.0", false, "react", "19.0.0"),
                row(".", "vite", "8.0.0", true, "vite", "8.0.0"),
            ]
        );
    }

    #[test]
    fn any_other_lock_version_is_refused_naming_it() {
        for version in ["5.4", "7.0", "9.1"] {
            let lock = format!("lockfileVersion: '{version}'\npackages: {{}}\n");
            match PnpmManifestParser.parse_lock(&lock) {
                Err(ManifestError::UnsupportedLockVersion { version: got, .. }) => {
                    assert_eq!(got, version);
                }
                other => panic!("{version}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_lock_without_a_version_fails_loud() {
        match PnpmManifestParser.parse_lock("packages: {}\n") {
            Err(ManifestError::MalformedLock { .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_bad_package_key_names_its_line() {
        let lock = "lockfileVersion: '9.0'\n\npackages:\n\n  no-version:\n    resolution: {integrity: x}\n";
        match PnpmManifestParser.parse_lock(lock) {
            Err(ManifestError::MalformedLock { line: 5, .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn yaml_errors_and_unread_constructs_reach_the_caller_with_their_line() {
        let broken = "lockfileVersion: '9.0'\npackages:\n  a@1.0.0: [x\n";
        match PnpmManifestParser.parse_lock(broken) {
            Err(ManifestError::InvalidYaml { line: 3, .. }) => {}
            other => panic!("{other:?}"),
        }
        let anchored = "lockfileVersion: '9.0'\npackages:\n  a@1.0.0: &p {}\n";
        assert!(matches!(
            PnpmManifestParser.parse_lock(anchored),
            Err(ManifestError::UnsupportedYaml {
                line: 3,
                construct: "anchor",
                ..
            })
        ));
    }

    #[test]
    fn the_manifest_side_reads_package_json() {
        let deps = PnpmManifestParser
            .parse_manifest(r#"{"dependencies": {"a": "^1"}, "devDependencies": {"b": "2"}}"#)
            .unwrap();
        assert_eq!(
            deps,
            [
                DeclaredDep {
                    package: s("a"),
                    requirement: s("^1"),
                },
                DeclaredDep {
                    package: s("b"),
                    requirement: s("2"),
                },
            ]
        );
    }

    /// What a plain line scan finds in a real pnpm v9 lock: the last
    /// document's package keys, snapshot dependency lines and importer
    /// dependency names. It shares no code with the reader.
    #[derive(Default)]
    struct LineScan {
        pins: BTreeSet<(String, String)>,
        edges: BTreeSet<(String, String, String, String)>,
        importer_deps: usize,
        dev_deps: usize,
    }

    fn unquote(t: &str) -> &str {
        t.trim_matches('\'')
    }

    /// `name@version` with any peer suffix: the name ends at the last `@` before
    /// the first `(`.
    fn scan_pin(key: &str) -> (String, String) {
        let bare = &key[..key.find('(').unwrap_or(key.len())];
        let at = bare.rfind('@').expect("pin key has an @");
        (s(&bare[..at]), s(&bare[at + 1..]))
    }

    fn line_scan(content: &str) -> LineScan {
        let last_doc = content.rsplit("\n---\n").next().unwrap();
        let mut scan = LineScan::default();
        let mut top = "";
        let mut owner = String::new();
        let mut block = "";
        for line in last_doc.lines() {
            let indent = line.len() - line.trim_start().len();
            let text = line.trim();
            if text.is_empty() {
                continue;
            }
            match indent {
                0 => top = text.trim_end_matches(':'),
                2 => owner = s(unquote(text.trim_end_matches(" {}").trim_end_matches(':'))),
                4 => block = text.trim_end_matches(':'),
                6 => {
                    let (name, value) = match text.strip_prefix('\'') {
                        Some(rest) => {
                            let (n, v) = rest.split_once("':").unwrap();
                            (n, v.trim())
                        }
                        None => match text.split_once(':') {
                            Some((n, v)) => (n, v.trim()),
                            None => (text, ""),
                        },
                    };
                    match (top, block) {
                        ("snapshots", "dependencies" | "optionalDependencies") => {
                            let (from, from_version) = scan_pin(&owner);
                            let value = value.split('(').next().unwrap();
                            let (to, to_version) = if value.contains('@')
                                && !value.starts_with(|c: char| c.is_ascii_digit())
                            {
                                scan_pin(value)
                            } else {
                                (s(name), s(value))
                            };
                            scan.edges.insert((from, from_version, to, to_version));
                        }
                        ("importers", "dependencies" | "optionalDependencies") => {
                            scan.importer_deps += 1;
                        }
                        ("importers", "devDependencies") => {
                            scan.importer_deps += 1;
                            scan.dev_deps += 1;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            if indent == 2 && top == "packages" {
                scan.pins.insert(scan_pin(&owner));
            }
        }
        scan
    }

    /// A frozen copy of the phone app's lock: two documents, peer suffixes,
    /// aliases, optional and dev dependencies, as pnpm writes them. The reader
    /// and the line scan agree on it; a copy, so a dependency bump never moves
    /// this test.
    #[test]
    fn a_real_lock_matches_an_independent_line_scan() {
        let content = include_str!("../tests/fixtures/lockfiles/pnpm-mobile/lock.yaml");
        let scan = line_scan(content);
        let got_pins: BTreeSet<(String, String)> = pins(content).into_iter().collect();
        let got_edges: BTreeSet<_> = edges(content).into_iter().collect();
        let got_unresolved: BTreeSet<_> = unresolved(content).into_iter().collect();
        let got_importers = PnpmManifestParser.parse_importers(content).unwrap();
        assert!(!scan.pins.is_empty() && !scan.edges.is_empty());
        assert_eq!(got_pins, scan.pins, "pins");
        // A scanned edge whose target the scan found no pin for is the
        // reader's unresolved request.
        let (to_pinned, to_nothing): (BTreeSet<_>, BTreeSet<_>) = scan
            .edges
            .into_iter()
            .partition(|(_, _, to, version)| scan.pins.contains(&(to.clone(), version.clone())));
        assert_eq!(got_edges, to_pinned, "edges");
        assert_eq!(got_unresolved, to_nothing, "unresolved");
        assert_eq!(got_importers.len(), scan.importer_deps, "importers");
        assert_eq!(
            got_importers.iter().filter(|d| d.dev).count(),
            scan.dev_deps,
            "dev"
        );
    }

    /// A package whose `deprecated:` message is a block scalar over several
    /// lines is read with every package after it, and the message ends where
    /// its indentation does.
    #[test]
    fn a_multi_line_deprecated_message_keeps_every_package_after_it() {
        let content = include_str!("../tests/fixtures/lockfiles/pnpm-deprecated/lock.yaml");
        let pin = |name: &str, version: &str| (name.to_owned(), version.to_owned());
        assert_eq!(
            pins(content),
            [
                pin("glob", "7.2.3"),
                pin("inflight", "1.0.6"),
                pin("left-pad", "1.3.0"),
                pin("once", "1.4.0"),
                pin("wrappy", "1.0.2"),
            ]
        );
        let edge = |from: &str, from_version: &str, to: &str, to_version: &str| {
            (
                from.to_owned(),
                from_version.to_owned(),
                to.to_owned(),
                to_version.to_owned(),
            )
        };
        let got: BTreeSet<_> = edges(content).into_iter().collect();
        let want: BTreeSet<_> = [
            edge("glob", "7.2.3", "inflight", "1.0.6"),
            edge("glob", "7.2.3", "once", "1.4.0"),
            edge("inflight", "1.0.6", "once", "1.4.0"),
            edge("inflight", "1.0.6", "wrappy", "1.0.2"),
            edge("once", "1.4.0", "wrappy", "1.0.2"),
        ]
        .into_iter()
        .collect();
        assert_eq!(got, want);
        assert_eq!(
            PnpmManifestParser.parse_importers(content).unwrap().len(),
            2
        );

        let documents = yaml::documents(content, FORMAT).unwrap();
        let packages = &documents[0].body.get("packages").unwrap().value;
        let deprecated = |key: &str| {
            packages
                .get(key)
                .and_then(|e| e.value.get("deprecated"))
                .and_then(|e| e.value.as_text())
                .map(str::to_owned)
        };
        assert_eq!(
            deprecated("glob@7.2.3").as_deref(),
            Some(
                "Glob versions prior to v9 are no longer supported.\n\nUpgrade to glob 9 or later."
            )
        );
        assert_eq!(
            deprecated("inflight@1.0.6").as_deref(),
            Some("This module is not supported, and leaks memory.")
        );
        assert_eq!(deprecated("once@1.4.0"), None);
    }
}
