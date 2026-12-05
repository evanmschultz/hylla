//! [`ManifestParser`] reads one ecosystem's two dependency surfaces into
//! plain data: the manifest's declared requirements, and the lockfile's
//! resolved packages with the dependency edges the lock records between them.
//! [`crate::drift::DriftChecker`] and [`crate::nav`] read that data and never
//! need to know Cargo's TOML from npm's JSON from Go's line-oriented
//! `go.mod`/`go.sum`.
//!
//! An edge goes to the exact version the lock resolves the dependency to. A
//! required dependency the lock does not settle gives no edge: it is an
//! [`UnresolvedDep`] the caller counts. Feature flags and target-conditional
//! tables are not read.
//!
//! This module holds the readers for Cargo, Go, yarn v1 and poetry, and npm's
//! manifest; each other lock format has its own module.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use thiserror::Error;

use crate::source::{LockSource, git_at_commit, npm_resolved, registry_id};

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
    /// Where the lock says the package came from.
    pub source: LockSource,
    /// Every checksum the lock records for this pin, as the lock writes it
    /// and in its order; empty when it records none. A Python lock records
    /// one for each file of the release.
    pub checksums: Vec<String>,
}

/// One INTRA-lockfile dependency edge: a resolved package that names another
/// resolved package among its own dependencies.
///
/// This is the WITHIN-CORPUS transitive graph the lockfile ALREADY encodes
/// (Cargo.lock's per-`[[package]]` `dependencies` array) — no registry fetch,
/// no dependency-repo clone: every endpoint is a package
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
    /// The child's locked version: each reader settles it as its format
    /// defines, so the edge goes to one exact locked package.
    pub to_version: String,
}

/// Everything one lockfile yields in one read: its pins, its edges, the
/// required dependencies it names but does not lock, and how many optional
/// ones it names but does not lock.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LockGraph {
    /// The resolved packages, as [`ManifestParser::parse_lock`] gives them.
    pub packages: Vec<LockedDep>,
    /// The edges between them, as [`ManifestParser::parse_lock_edges`] gives
    /// them.
    pub edges: Vec<LockEdge>,
    /// Required dependencies the lock resolves to no locked package. A warning
    /// for the caller to report, not a failure: the rest of the graph stands.
    pub unresolved: Vec<UnresolvedDep>,
    /// Optional dependencies the lock names but does not pin: a package
    /// manager installs an optional dependency only where it is wanted (an
    /// extra, a platform), so one left out is no fault and gives no edge.
    /// Counted apart from [`Self::unresolved`], each request once.
    pub optional_not_locked: u64,
}

/// A required dependency the lock resolves to no locked package, or an edge
/// a reader named with an end the lock does not pin. A dependency the lock
/// pins is resolved whatever the version of the project that requests it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnresolvedDep {
    /// Name of the depending package.
    pub from_package: String,
    /// Locked version of the depending package; empty for a project that
    /// declares none.
    pub from_version: String,
    /// The dependency's name, as the depending package spells it.
    pub dependency: String,
    /// The request as the lock writes it: a range, a version or a source;
    /// empty when the lock writes none.
    pub requested: String,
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
    /// A line-oriented lockfile broke its own grammar at `line` (1-based).
    #[error("{format} is malformed at line {line}: {detail}")]
    MalformedLock {
        /// The lockfile format, e.g. `"yarn.lock"`.
        format: &'static str,
        /// 1-based line number.
        line: usize,
        /// What the line lacked.
        detail: String,
    },
    /// A YAML lockfile broke YAML's own grammar at `line` (1-based).
    #[error("{format} is not valid YAML at line {line}: {detail}")]
    InvalidYaml {
        /// The lockfile format, e.g. `"pnpm-lock.yaml"`.
        format: &'static str,
        /// 1-based line number.
        line: usize,
        /// What was wrong there.
        detail: String,
    },
    /// A YAML lockfile used a YAML construct the reader does not read (an
    /// anchor, an alias, a tag, a block scalar), at `line` (1-based).
    #[error("{format} uses a YAML {construct} at line {line}, which is not read")]
    UnsupportedYaml {
        /// The lockfile format, e.g. `"pnpm-lock.yaml"`.
        format: &'static str,
        /// 1-based line number.
        line: usize,
        /// The construct, e.g. `"anchor"`.
        construct: &'static str,
    },
    /// A lockfile entry, named by its key, breaks the format's shape.
    #[error("{format} entry {entry:?} {detail}")]
    InvalidLockEntry {
        /// The lockfile format, e.g. `"package-lock.json"`.
        format: &'static str,
        /// The entry's key.
        entry: String,
        /// What is wrong with it.
        detail: String,
    },
    /// A lockfile declared a format version its reader does not read. The
    /// message names the key the format writes its version under.
    #[error(
        "{format} {} {version} is not a version this reader reads",
        lock_version_key(format)
    )]
    UnsupportedLockVersion {
        /// The lockfile format, e.g. `"pnpm-lock.yaml"`.
        format: &'static str,
        /// The version the lockfile declared.
        version: String,
    },
    /// A lockfile in a binary format no reader reads.
    #[error("{format} is binary and is not read: {remedy}")]
    BinaryLock {
        /// The lockfile format, e.g. `"bun.lockb"`.
        format: &'static str,
        /// What writes a lockfile that is read.
        remedy: &'static str,
    },
    /// A lock that holds only the package manager's own pins
    /// (`packageManagerDependencies`) and nothing of the project.
    #[error(
        "{format} holds only the package manager's own lock, so it pins nothing of the project"
    )]
    ToolOnlyLock {
        /// The lockfile format, e.g. `"pnpm-lock.yaml"`.
        format: &'static str,
    },
    /// bage's YAML parser returned no tree.
    #[error("YAML parser failed: {0}")]
    YamlParser(#[from] bage::parser::ParseError),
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
    /// graph ([`crate::nav`]).
    ///
    /// Default is EMPTY, never fabricated: a lockfile that records no
    /// dependency graph (`go.sum`) reports ZERO edges. Zero edges is a
    /// truthful "no within-corpus graph extracted", never a silent cap.
    fn parse_lock_edges(&self, _content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        Ok(Vec::new())
    }

    /// Reads the packages, the edges and the unresolved required dependencies
    /// in one call.
    ///
    /// The default calls [`Self::parse_lock`] and [`Self::parse_lock_edges`]
    /// and reports nothing unresolved; a reader that can parse the file once
    /// overrides it.
    fn parse_lock_graph(&self, content: &str) -> Result<LockGraph, ManifestError> {
        Ok(LockGraph {
            packages: self.parse_lock(content)?,
            edges: self.parse_lock_edges(content)?,
            unresolved: Vec::new(),
            optional_not_locked: 0,
        })
    }
}

/// [`ManifestParser`] for `Cargo.toml` / `Cargo.lock`.
pub struct CargoManifestParser;

/// The `Cargo.toml` dependency tables scanned for declared requirements.
///
/// `dependencies` alone would miss real drift on a dev/build-only crate, so
/// all three standard tables are scanned. Target-conditional
/// `[target.'cfg(...)'.dependencies]` tables are not read.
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

    /// The pins in the lock's own order, each once, with the source read
    /// first.
    fn parse_lock(&self, content: &str) -> Result<Vec<LockedDep>, ManifestError> {
        let mut seen = std::collections::HashSet::new();
        Ok(cargo_lock_packages(content)?
            .into_iter()
            .filter(|p| seen.insert((p.name.clone(), p.version.clone())))
            .map(|p| LockedDep {
                source: cargo_source(p.source.as_deref()),
                checksums: p.checksum.into_iter().collect(),
                package: p.name,
                version: p.version,
            })
            .collect())
    }

    fn parse_lock_edges(&self, content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        Ok(self.parse_lock_graph(content)?.edges)
    }

    /// Cargo writes a dependency as `name`, `name version` or `name version
    /// (source)`: the version only when several versions of the child are
    /// locked, the source only when one version comes from two sources.
    fn parse_lock_graph(&self, content: &str) -> Result<LockGraph, ManifestError> {
        let packages = cargo_lock_packages(content)?;
        let mut versions: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for p in &packages {
            versions.entry(&p.name).or_default().push(&p.version);
        }
        let mut graph = GraphBuilder::default();
        for p in &packages {
            graph.pin(
                &p.name,
                &p.version,
                cargo_source(p.source.as_deref()),
                p.checksum.iter().cloned().collect(),
            );
            for dep in &p.dependencies {
                let mut parts = dep.split_whitespace();
                let Some(name) = parts.next() else {
                    continue;
                };
                let locked = versions.get(name).map(Vec::as_slice).unwrap_or_default();
                let to_version = match parts.next() {
                    Some(stated) => locked.contains(&stated).then_some(stated),
                    None => match locked {
                        [only] => Some(*only),
                        _ => None,
                    },
                };
                match to_version {
                    Some(v) => graph.edge(&p.name, &p.version, name, v),
                    None => graph.unresolved(&p.name, &p.version, name, dep),
                }
            }
        }
        Ok(graph.finish())
    }
}

#[derive(Deserialize)]
struct CargoLockPackage {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
    #[serde(default)]
    dependencies: Vec<String>,
}

/// A `Cargo.lock` source: `registry+<index>` or `sparse+<index>`, or
/// `git+<url>#<commit>`. A path or workspace package has none.
fn cargo_source(source: Option<&str>) -> LockSource {
    let Some(source) = source else {
        return LockSource::Path(None);
    };
    if let Some(index) = source
        .strip_prefix("registry+")
        .or_else(|| source.strip_prefix("sparse+"))
    {
        return LockSource::Registry(registry_id(index));
    }
    source
        .starts_with("git+")
        .then(|| git_at_commit(source))
        .flatten()
        .unwrap_or_else(|| LockSource::Other(source.to_owned()))
}

/// The packages of a `Cargo.lock`. Versions 1 and 2 write no `version` key;
/// 3 and 4 are read; any other is refused.
fn cargo_lock_packages(content: &str) -> Result<Vec<CargoLockPackage>, ManifestError> {
    #[derive(Deserialize)]
    struct CargoLock {
        version: Option<toml::Value>,
        #[serde(default)]
        package: Vec<CargoLockPackage>,
    }

    let lock: CargoLock = toml::from_str(content)?;
    match lock.version {
        None | Some(toml::Value::Integer(3 | 4)) => Ok(lock.package),
        Some(other) => Err(ManifestError::UnsupportedLockVersion {
            format: "Cargo.lock",
            version: other.to_string(),
        }),
    }
}

/// The key `format` writes its lock format version under, for an error
/// message; a format with no such key known here reads "lock format version".
fn lock_version_key(format: &str) -> &'static str {
    match format {
        "package-lock.json" | "pnpm-lock.yaml" | "bun.lock" => "lockfileVersion",
        "Cargo.lock" | "uv.lock" => "version",
        "poetry.lock" => "lock-version",
        "pdm.lock" => "lock_version",
        "Pipfile.lock" => "_meta.pipfile-spec",
        "yarn.lock" => "__metadata.version",
        _ => "lock format version",
    }
}

/// Gathers one lock's pins, edges and unresolved requests, each free of
/// repeats, into a [`LockGraph`]. A pin is one name and version: when the
/// lock pins the pair again, the source and checksums read first stay. An
/// edge it gives runs between two packages it pinned; an edge with an end it
/// did not pin is given as unresolved, its requested text the child version
/// the reader named.
#[derive(Default)]
pub(crate) struct GraphBuilder {
    packages: BTreeMap<(String, String), (LockSource, Vec<String>)>,
    edges: BTreeSet<(String, String, String, String)>,
    unresolved: BTreeSet<UnresolvedDep>,
    optional_not_locked: BTreeSet<UnresolvedDep>,
}

impl GraphBuilder {
    pub(crate) fn pin(
        &mut self,
        package: &str,
        version: &str,
        source: LockSource,
        checksums: Vec<String>,
    ) {
        self.packages
            .entry((package.to_owned(), version.to_owned()))
            .or_insert((source, checksums));
    }

    pub(crate) fn edge(&mut self, from: &str, from_version: &str, to: &str, to_version: &str) {
        self.edges.insert((
            from.to_owned(),
            from_version.to_owned(),
            to.to_owned(),
            to_version.to_owned(),
        ));
    }

    pub(crate) fn unresolved(
        &mut self,
        from: &str,
        from_version: &str,
        dependency: &str,
        requested: &str,
    ) {
        self.unresolved.insert(UnresolvedDep {
            from_package: from.to_owned(),
            from_version: from_version.to_owned(),
            dependency: dependency.to_owned(),
            requested: requested.to_owned(),
        });
    }

    /// A required dependency of `from`, resolved to `target` when the lock
    /// pins it. A package (`from_version` not empty) gets its edge. A project
    /// that declares no version is no package, so it starts no edge, yet a
    /// dependency the lock pins is still resolved: only a missing `target` is
    /// unresolved.
    pub(crate) fn required(
        &mut self,
        from: &str,
        from_version: &str,
        dependency: &str,
        requested: &str,
        target: Option<(&str, &str)>,
    ) {
        match target {
            Some((to, to_version)) if !from_version.is_empty() => {
                self.edge(from, from_version, to, to_version);
            }
            Some(_) => {}
            None => self.unresolved(from, from_version, dependency, requested),
        }
    }

    /// An optional dependency the lock does not pin: counted, never an edge
    /// and never unresolved.
    pub(crate) fn optional_not_locked(
        &mut self,
        from: &str,
        from_version: &str,
        dependency: &str,
        requested: &str,
    ) {
        self.optional_not_locked.insert(UnresolvedDep {
            from_package: from.to_owned(),
            from_version: from_version.to_owned(),
            dependency: dependency.to_owned(),
            requested: requested.to_owned(),
        });
    }

    pub(crate) fn finish(mut self) -> LockGraph {
        let mut edges = Vec::with_capacity(self.edges.len());
        for (from_package, from_version, to_package, to_version) in self.edges {
            let pinned = |package: &String, version: &String| {
                self.packages
                    .contains_key(&(package.clone(), version.clone()))
            };
            if pinned(&from_package, &from_version) && pinned(&to_package, &to_version) {
                edges.push(LockEdge {
                    from_package,
                    from_version,
                    to_package,
                    to_version,
                });
            } else {
                self.unresolved.insert(UnresolvedDep {
                    from_package,
                    from_version,
                    dependency: to_package,
                    requested: to_version,
                });
            }
        }
        LockGraph {
            packages: self
                .packages
                .into_iter()
                .map(|((package, version), (source, checksums))| LockedDep {
                    package,
                    version,
                    source,
                    checksums,
                })
                .collect(),
            edges,
            unresolved: self.unresolved.into_iter().collect(),
            optional_not_locked: self.optional_not_locked.len() as u64,
        }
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

/// [`ManifestParser`] for `package.json` / `package-lock.json` and
/// `npm-shrinkwrap.json`; the lock reader is [`crate::npm`].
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
        Ok(crate::npm::read(content)?.graph.packages)
    }

    fn parse_lock_edges(&self, content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        Ok(crate::npm::read(content)?.graph.edges)
    }

    fn parse_lock_graph(&self, content: &str) -> Result<LockGraph, ManifestError> {
        Ok(crate::npm::read(content)?.graph)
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
        // A `/go.mod`-only line hashes a module file consulted for version
        // selection whose code the build never fetches, so it pins nothing.
        // One module can appear at several versions and each is a real pin;
        // keying on the pair keeps them all. go.sum names no registry.
        let mut pins = BTreeMap::new();
        for (index, raw) in content.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let (Some(module), Some(version), Some(hash)) =
                (parts.next(), parts.next(), parts.next())
            else {
                return Err(ManifestError::MalformedLock {
                    format: "go.sum",
                    line: index + 1,
                    detail: "expected `module version hash`".to_owned(),
                });
            };
            if version.ends_with("/go.mod") {
                continue;
            }
            pins.entry((module.to_string(), version.to_string()))
                .or_insert_with(|| hash.to_owned());
        }
        Ok(pins
            .into_iter()
            .map(|((package, version), hash)| LockedDep {
                package,
                version,
                source: LockSource::ASSUMED,
                checksums: vec![hash],
            })
            .collect())
    }
}

/// [`ManifestParser`] for `package.json` / `yarn.lock`, both the classic v1
/// format and the berry (v2+) YAML format.
///
/// Yarn installs from the npm registry, so its packages share the `npm`
/// ecosystem: one package-version is one node whichever lockfile pinned it.
/// The content tells the two formats apart: a berry lock is read by
/// [`crate::yarn_berry`], and a v1 lock by the line reader here, since v1 is
/// not YAML: a column-0 descriptor list, fields at two spaces, dependency
/// entries at four.
pub struct YarnManifestParser;

/// One `yarn.lock` entry: every descriptor that resolved to it, the version it
/// resolved to, and its own dependency requests.
struct YarnEntry {
    package: String,
    version: String,
    source: LockSource,
    integrity: Option<String>,
    requests: Vec<(String, String)>,
}

/// `descriptor → (package, version)` plus the entries, as read from one
/// `yarn.lock`.
struct YarnLock {
    entries: Vec<YarnEntry>,
    resolved: std::collections::HashMap<String, (String, String)>,
}

impl ManifestParser for YarnManifestParser {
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

    /// A request resolves to the entry whose header lists its descriptor; a
    /// request no header lists is unresolved.
    fn parse_lock_graph(&self, content: &str) -> Result<LockGraph, ManifestError> {
        if crate::yarn_berry::is_berry(content) {
            return crate::yarn_berry::read(content);
        }
        let lock = parse_yarn_lock(content)?;
        let mut graph = GraphBuilder::default();
        for entry in &lock.entries {
            graph.pin(
                &entry.package,
                &entry.version,
                entry.source.clone(),
                entry.integrity.iter().cloned().collect(),
            );
            for (name, range) in &entry.requests {
                let target = yarn_request_keys(name, range)
                    .iter()
                    .find_map(|key| lock.resolved.get(key));
                match target {
                    Some((package, version)) => {
                        graph.edge(&entry.package, &entry.version, package, version);
                    }
                    // An alias request names the alias; the package it would
                    // install is the one to report.
                    None => graph.unresolved(
                        &entry.package,
                        &entry.version,
                        yarn_alias_target(range).unwrap_or(name),
                        range,
                    ),
                }
            }
        }
        Ok(graph.finish())
    }
}

/// v1 dependency blocks whose requests the entry itself resolves. Peer
/// requests are met by the dependant's tree, never by this entry.
const YARN_EDGE_BLOCKS: [&str; 2] = ["dependencies", "optionalDependencies"];

fn parse_yarn_lock(content: &str) -> Result<YarnLock, ManifestError> {
    let malformed = |line: usize, detail: &str| ManifestError::MalformedLock {
        format: "yarn.lock",
        line,
        detail: detail.to_owned(),
    };

    struct Open {
        header_line: usize,
        descriptors: Vec<String>,
        version: Option<String>,
        tarball: Option<String>,
        integrity: Option<String>,
        requests: Vec<(String, String)>,
    }

    let mut lock = YarnLock {
        entries: Vec::new(),
        resolved: std::collections::HashMap::new(),
    };
    let close = |open: Open, lock: &mut YarnLock| -> Result<(), ManifestError> {
        let version = open
            .version
            .ok_or_else(|| malformed(open.header_line, "entry has no `version`"))?;
        // The header names what was ASKED for, and an alias sorts first; the
        // registry tarball names what was installed.
        let package = open
            .tarball
            .as_deref()
            .and_then(yarn_tarball_name)
            .or_else(|| {
                open.descriptors
                    .first()
                    .and_then(|d| yarn_installed_name(d))
                    .map(str::to_owned)
            })
            .ok_or_else(|| malformed(open.header_line, "descriptor names no package"))?;
        for descriptor in open.descriptors {
            lock.resolved
                .insert(descriptor, (package.clone(), version.clone()));
        }
        lock.entries.push(YarnEntry {
            package,
            version,
            source: npm_resolved(open.tarball.as_deref()),
            integrity: open.integrity,
            requests: open.requests,
        });
        Ok(())
    };

    let mut open: Option<Open> = None;
    let mut block: Option<String> = None;
    for (index, raw) in content.lines().enumerate() {
        let line_no = index + 1;
        if raw.trim().is_empty() || raw.trim_start().starts_with('#') {
            continue;
        }
        let indent = raw.len() - raw.trim_start_matches(' ').len();
        let text = raw.trim();
        match indent {
            0 => {
                if let Some(done) = open.take() {
                    close(done, &mut lock)?;
                }
                block = None;
                let header = text
                    .strip_suffix(':')
                    .ok_or_else(|| malformed(line_no, "entry header does not end in `:`"))?;
                let descriptors: Vec<String> = header
                    .split(',')
                    .map(|d| d.trim().trim_matches('"').to_owned())
                    .filter(|d| !d.is_empty())
                    .collect();
                open = Some(Open {
                    header_line: line_no,
                    descriptors,
                    version: None,
                    tarball: None,
                    integrity: None,
                    requests: Vec::new(),
                });
            }
            2 => {
                let current = open
                    .as_mut()
                    .ok_or_else(|| malformed(line_no, "field outside any entry"))?;
                let (key, value) = yarn_key_value(text);
                block = None;
                match (key.as_str(), value) {
                    ("version", Some(v)) => current.version = Some(v),
                    ("resolved", Some(v)) => current.tarball = Some(v),
                    ("integrity", Some(v)) => current.integrity = Some(v),
                    (name, None) => block = Some(name.to_owned()),
                    _ => {}
                }
            }
            4 => {
                let current = open
                    .as_mut()
                    .ok_or_else(|| malformed(line_no, "dependency outside any entry"))?;
                if block
                    .as_deref()
                    .is_some_and(|b| YARN_EDGE_BLOCKS.contains(&b))
                {
                    let (name, range) = yarn_key_value(text);
                    let range =
                        range.ok_or_else(|| malformed(line_no, "dependency has no range"))?;
                    current.requests.push((name, range));
                }
            }
            _ => {}
        }
    }
    if let Some(done) = open.take() {
        close(done, &mut lock)?;
    }
    Ok(lock)
}

/// Splits a v1 field into key and optional value: `key "value"`, with either
/// side optionally quoted, or `key:`, which opens a nested block and has
/// `None`.
fn yarn_key_value(text: &str) -> (String, Option<String>) {
    let (key, rest) = match text.strip_prefix('"') {
        Some(quoted) => match quoted.split_once('"') {
            Some((key, rest)) => (key, rest),
            None => (quoted, ""),
        },
        None => {
            let end = text
                .find(|c: char| c == ':' || c.is_whitespace())
                .unwrap_or(text.len());
            text.split_at(end)
        }
    };
    let value = rest.trim_start_matches(':').trim().trim_matches('"');
    (
        key.to_owned(),
        (!value.is_empty()).then(|| value.to_owned()),
    )
}

/// The package a descriptor names: everything before the `@` that opens its
/// range. A scoped name's own leading `@` is not that one.
pub(crate) fn yarn_descriptor_name(descriptor: &str) -> Option<&str> {
    let at = descriptor.get(1..)?.find('@')? + 1;
    Some(&descriptor[..at]).filter(|name| !name.is_empty())
}

/// The package an `npm:real@range` alias range installs, if `range` is one.
/// A plain berry range (`npm:^1.0.0`) names no package and is `None`.
pub(crate) fn yarn_alias_target(range: &str) -> Option<&str> {
    yarn_descriptor_name(range.strip_prefix("npm:")?)
}

/// The package a descriptor installs: the alias target for
/// `alias@npm:real@range`, else the name it opens with.
pub(crate) fn yarn_installed_name(descriptor: &str) -> Option<&str> {
    let name = yarn_descriptor_name(descriptor)?;
    Some(yarn_alias_target(&descriptor[name.len() + 1..]).unwrap_or(name))
}

/// Header descriptors one request can be keyed under. v1 and berry v8 key it
/// verbatim; berry before v8 prefixed a bare range with `npm:`; berry writes
/// an alias's inner range with `npm:` too.
pub(crate) fn yarn_request_keys(name: &str, range: &str) -> Vec<String> {
    let mut keys = vec![format!("{name}@{range}"), format!("{name}@npm:{range}")];
    if let Some(real) = yarn_alias_target(range) {
        let inner = &range["npm:".len() + real.len() + 1..];
        keys.push(format!("{name}@npm:{real}@npm:{inner}"));
    }
    keys
}

/// The package a registry tarball URL serves: the path segment before `/-/`,
/// with its scope when the one before it is `@scope`, or when the scope is
/// percent-encoded into the same segment. `None` for anything else, such as a
/// git or file source.
fn yarn_tarball_name(url: &str) -> Option<String> {
    let path = url.split('#').next()?;
    let (package_path, file) = path.rsplit_once("/-/")?;
    let mut segments = package_path.rsplit('/');
    let last = segments.next()?.replace("%2f", "/").replace("%2F", "/");
    let name = match segments.next() {
        Some(scope) if scope.starts_with('@') && !last.starts_with('@') => {
            format!("{scope}/{last}")
        }
        _ => last,
    };
    let unscoped = name.rsplit('/').next()?;
    (!unscoped.is_empty() && file.starts_with(&format!("{unscoped}-"))).then_some(name)
}

/// [`ManifestParser`] for `pyproject.toml` / `poetry.lock`.
///
/// Names are PEP 503-normalized on both surfaces: Python treats `Foo_Bar` and
/// `foo-bar` as one project, and a lockfile may spell a dependency differently
/// from the package entry it resolves to.
pub struct PoetryManifestParser;

impl ManifestParser for PoetryManifestParser {
    fn ecosystem(&self) -> &'static str {
        "pypi"
    }

    fn parse_manifest(&self, content: &str) -> Result<Vec<DeclaredDep>, ManifestError> {
        let doc: toml::Value = toml::from_str(content)?;
        let mut deps = Vec::new();
        let poetry = doc.get("tool").and_then(|t| t.get("poetry"));
        let mut tables: Vec<&toml::Value> = ["dependencies", "dev-dependencies"]
            .iter()
            .filter_map(|name| poetry.and_then(|p| p.get(*name)))
            .collect();
        if let Some(groups) = poetry
            .and_then(|p| p.get("group"))
            .and_then(toml::Value::as_table)
        {
            tables.extend(groups.values().filter_map(|g| g.get("dependencies")));
        }
        for table in tables.into_iter().filter_map(toml::Value::as_table) {
            for (name, value) in table {
                // The interpreter constraint, not a package.
                if name == "python" {
                    continue;
                }
                if let Some(requirement) = cargo_dep_requirement(value) {
                    deps.push(DeclaredDep {
                        package: pep503_normalize(name),
                        requirement,
                    });
                }
            }
        }
        let pep621 = doc
            .get("project")
            .and_then(|p| p.get("dependencies"))
            .and_then(toml::Value::as_array);
        for spec in pep621.into_iter().flatten().filter_map(toml::Value::as_str) {
            let spec = spec.split(';').next().unwrap_or_default().trim();
            let end = spec
                .find(|c: char| "<>=!~[( ".contains(c))
                .unwrap_or(spec.len());
            let (name, requirement) = spec.split_at(end);
            if !name.is_empty() {
                deps.push(DeclaredDep {
                    package: pep503_normalize(name),
                    requirement: requirement.trim().to_owned(),
                });
            }
        }
        Ok(deps)
    }

    fn parse_lock(&self, content: &str) -> Result<Vec<LockedDep>, ManifestError> {
        Ok(self.parse_lock_graph(content)?.packages)
    }

    fn parse_lock_edges(&self, content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        Ok(self.parse_lock_graph(content)?.edges)
    }

    /// A dependency's value is a constraint, an inline table, or a list of
    /// tables that each hold one. The child is the one version this lock pins
    /// for that name; with several pinned, the one a constraint names exactly.
    /// A marker-bound dependency the lock does not pin is no edge and not
    /// unresolved: poetry leaves those out when no install of the project
    /// needs them. An optional one the lock does not pin is counted in
    /// [`LockGraph::optional_not_locked`]: poetry lists every package's
    /// extras and pins only those an install asked for.
    fn parse_lock_graph(&self, content: &str) -> Result<LockGraph, ManifestError> {
        let packages = poetry_packages(content)?;
        let mut versions: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for p in &packages {
            versions
                .entry(pep503_normalize(&p.name))
                .or_default()
                .push(&p.version);
        }
        let mut graph = GraphBuilder::default();
        for p in &packages {
            let from = pep503_normalize(&p.name);
            graph.pin(
                &from,
                &p.version,
                p.lock_source(),
                p.files.iter().filter_map(|f| f.hash.clone()).collect(),
            );
            for (child, value) in &p.dependencies {
                let child = pep503_normalize(child);
                let locked = versions.get(&child).map(Vec::as_slice).unwrap_or_default();
                for constraint in poetry_constraints(value) {
                    let to_version = match locked {
                        [only] => Some(*only),
                        many => constraint.version.and_then(|c| {
                            let exact = c.trim().trim_start_matches("==").trim();
                            many.iter().copied().find(|v| *v == exact)
                        }),
                    };
                    match to_version {
                        Some(v) => graph.edge(&from, &p.version, &child, v),
                        None if locked.is_empty() && constraint.optional => graph
                            .optional_not_locked(
                                &from,
                                &p.version,
                                &child,
                                constraint.version.unwrap_or_default(),
                            ),
                        None if locked.is_empty() && constraint.marker_bound => {}
                        None => graph.unresolved(
                            &from,
                            &p.version,
                            &child,
                            constraint.version.unwrap_or_default(),
                        ),
                    }
                }
            }
        }
        Ok(graph.finish())
    }
}

#[derive(Deserialize)]
struct PoetryPackage {
    name: String,
    version: String,
    #[serde(default)]
    dependencies: BTreeMap<String, toml::Value>,
    source: Option<PoetrySource>,
    #[serde(default)]
    files: Vec<LockFileHash>,
}

/// A `poetry.lock` package's `source` table, written for every package not
/// from PyPI.
#[derive(Deserialize)]
struct PoetrySource {
    #[serde(rename = "type")]
    kind: String,
    url: Option<String>,
    resolved_reference: Option<String>,
}

/// One file of a Python lock entry, with its hash.
#[derive(Deserialize)]
pub(crate) struct LockFileHash {
    pub(crate) hash: Option<String>,
}

impl PoetryPackage {
    /// A package with no `source` table names no registry.
    fn lock_source(&self) -> LockSource {
        let Some(source) = &self.source else {
            return LockSource::ASSUMED;
        };
        let url = source.url.clone().unwrap_or_default();
        match source.kind.as_str() {
            "git" => match source.resolved_reference.clone() {
                Some(commit) => LockSource::Git {
                    url: url.split(['?', '#']).next().unwrap_or_default().to_owned(),
                    commit,
                },
                None => LockSource::Other(url),
            },
            "directory" | "file" => LockSource::Path(Some(url)),
            "legacy" => LockSource::Registry(registry_id(&url)),
            _ => LockSource::Other(url),
        }
    }
}

/// One constraint of a poetry dependency: its version requirement, whether
/// it is optional, and true when it is bound to markers and not optional.
struct PoetryConstraint<'a> {
    version: Option<&'a str>,
    optional: bool,
    marker_bound: bool,
}

fn poetry_constraints(value: &toml::Value) -> Vec<PoetryConstraint<'_>> {
    fn of_table(t: &toml::Table) -> PoetryConstraint<'_> {
        let optional = t.get("optional").and_then(toml::Value::as_bool) == Some(true);
        PoetryConstraint {
            version: t.get("version").and_then(toml::Value::as_str),
            optional,
            marker_bound: !optional && t.contains_key("markers"),
        }
    }
    match value {
        toml::Value::String(s) => vec![PoetryConstraint {
            version: Some(s),
            optional: false,
            marker_bound: false,
        }],
        toml::Value::Table(t) => vec![of_table(t)],
        toml::Value::Array(items) => items
            .iter()
            .filter_map(toml::Value::as_table)
            .map(of_table)
            .collect(),
        _ => vec![PoetryConstraint {
            version: None,
            optional: false,
            marker_bound: false,
        }],
    }
}

/// The packages of a `poetry.lock`. Lock versions 1.0, 1.1, 2.0 and 2.1 are
/// read, and a lock that names none (written before poetry 1.0); any other is
/// refused.
fn poetry_packages(content: &str) -> Result<Vec<PoetryPackage>, ManifestError> {
    #[derive(Deserialize)]
    struct PoetryLock {
        #[serde(default)]
        package: Vec<PoetryPackage>,
        #[serde(default)]
        metadata: Option<toml::Table>,
    }
    let lock: PoetryLock = toml::from_str(content)?;
    let version = lock
        .metadata
        .as_ref()
        .and_then(|m| m.get("lock-version"))
        .and_then(toml::Value::as_str);
    match version {
        None | Some("1.0" | "1.1" | "2.0" | "2.1") => Ok(lock.package),
        Some(other) => Err(ManifestError::UnsupportedLockVersion {
            format: "poetry.lock",
            version: other.to_owned(),
        }),
    }
}

/// PEP 503: lowercase, with every run of `-`, `_` and `.` collapsed to `-`.
pub(crate) fn pep503_normalize(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut in_run = false;
    for c in name.chars() {
        if matches!(c, '-' | '_' | '.') {
            if !in_run {
                out.push('-');
            }
            in_run = true;
        } else {
            out.push(c.to_ascii_lowercase());
            in_run = false;
        }
    }
    out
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
                source: LockSource::Registry(crate::RegistryId::Named("crates.io".into())),
                checksums: Vec::new(),
            }]
        );
    }

    /// `dep-a` names `shared` with no version while two are locked, which
    /// Cargo never writes: the lock does not settle it, so it is unresolved.
    /// `dep-b` names `shared 2.0.0`, and `dep-c` the source form.
    #[test]
    fn cargo_lock_edges_go_to_the_exact_version_or_stay_unresolved() {
        let lock = r#"
[[package]]
name = "dep-a"
version = "1.0.0"
dependencies = ["shared", "dep-b 0.5.0"]

[[package]]
name = "dep-b"
version = "0.5.0"
dependencies = ["shared 2.0.0", "missing"]

[[package]]
name = "dep-c"
version = "0.1.0"
dependencies = ["shared 1.1.0 (registry+https://github.com/rust-lang/crates.io-index)", "dep-a"]

[[package]]
name = "shared"
version = "1.1.0"

[[package]]
name = "shared"
version = "2.0.0"
"#;
        let graph = CargoManifestParser.parse_lock_graph(lock).unwrap();
        assert_eq!(
            edges_of(graph.edges),
            vec![
                edge("dep-a", "dep-b", "0.5.0"),
                edge("dep-b", "shared", "2.0.0"),
                edge("dep-c", "dep-a", "1.0.0"),
                edge("dep-c", "shared", "1.1.0"),
            ]
        );
        assert_eq!(
            unresolved_of(graph.unresolved),
            vec![
                ("dep-a".into(), "shared".into()),
                ("dep-b".into(), "missing".into())
            ]
        );
    }

    /// A trimmed real `Cargo.lock`: entries copied whole from this
    /// repository's own lock, closed under their dependencies, with
    /// `windows-sys` locked at two versions so `errno` names its version.
    #[test]
    fn a_real_cargo_lock_reads_every_pin_and_exact_edge() {
        let graph = CargoManifestParser.parse_lock_graph(CARGO_REAL).unwrap();
        assert_eq!(graph.packages.len(), 19);
        assert_eq!(graph.edges.len(), 18);
        assert!(graph.unresolved.is_empty(), "{:?}", graph.unresolved);
        let edges = edges_of(graph.edges);
        assert!(edges.contains(&edge("errno", "windows-sys", "0.61.2")));
        assert!(edges.contains(&edge("windows-sys", "windows-targets", "0.52.6")));
    }

    /// The refusal names the key each format writes its version under.
    #[test]
    fn an_unread_lock_version_names_the_formats_own_key() {
        let cases = [
            ("Cargo.lock", "Cargo.lock version 9 is"),
            ("poetry.lock", "poetry.lock lock-version 9 is"),
            ("pnpm-lock.yaml", "pnpm-lock.yaml lockfileVersion 9 is"),
            ("unknown.lock", "unknown.lock lock format version 9 is"),
        ];
        for (format, want) in cases {
            let message = ManifestError::UnsupportedLockVersion {
                format,
                version: "9".into(),
            }
            .to_string();
            assert!(message.starts_with(want), "{format}: {message}");
        }
    }

    #[test]
    fn an_unknown_cargo_lock_version_is_refused_naming_it() {
        let err = CargoManifestParser
            .parse_lock(
                "version = 9
",
            )
            .unwrap_err();
        assert!(
            matches!(
                &err,
                ManifestError::UnsupportedLockVersion { format: "Cargo.lock", version }
                    if version == "9"
            ),
            "{err:?}"
        );
    }

    #[test]
    fn parse_lock_edges_defaults_to_empty_never_fabricated() {
        // The default trait method: a lockfile that records no graph reports
        // ZERO edges, never a guessed one.
        let go_sum = "github.com/single/dep v1.2.3 h1:abc=\n";
        assert!(
            GoManifestParser
                .parse_lock_edges(go_sum)
                .unwrap()
                .is_empty()
        );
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
            "lockfileVersion": 1,
            "dependencies": { "left-pad": { "version": "1.3.0" } }
        }"#;
        let deps = NpmManifestParser.parse_lock(json).unwrap();
        assert_eq!(
            deps,
            vec![LockedDep {
                package: "left-pad".into(),
                version: "1.3.0".into(),
                source: LockSource::ASSUMED,
                checksums: Vec::new(),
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

    const YARN_V1: &str = include_str!("../tests/fixtures/lockfiles/yarn-v1/yarn.lock");
    const YARN_BERRY: &str = include_str!("../tests/fixtures/lockfiles/yarn-berry/yarn.lock");
    const POETRY: &str = include_str!("../tests/fixtures/lockfiles/poetry/poetry.lock");
    const GO_SUM: &str = include_str!("../tests/fixtures/lockfiles/go/go.sum");
    const CARGO_REAL: &str = include_str!("../tests/fixtures/lockfiles/cargo/lock.toml");

    type Pin = (String, String);
    type Edge = (String, String, String);

    fn pins(deps: Vec<LockedDep>) -> Vec<Pin> {
        let mut out: Vec<_> = deps.into_iter().map(|d| (d.package, d.version)).collect();
        out.sort();
        out
    }

    fn edges_of(edges: Vec<LockEdge>) -> Vec<Edge> {
        let mut out: Vec<_> = edges
            .into_iter()
            .map(|e| (e.from_package, e.to_package, e.to_version))
            .collect();
        out.sort();
        out
    }

    fn unresolved_of(unresolved: Vec<UnresolvedDep>) -> Vec<(String, String)> {
        let mut out: Vec<_> = unresolved
            .into_iter()
            .map(|u| (u.from_package, u.dependency))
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

    /// The rule each reader applies to a required request: an edge from a
    /// package, nothing from a project with no version, unresolved only when
    /// the lock pins no target.
    #[test]
    fn a_required_request_is_an_edge_nothing_or_unresolved() {
        type Target<'a> = Option<(&'a str, &'a str)>;
        let cases: [(&str, Target, (usize, usize), &str); 4] = [
            ("1.0.0", Some(("a", "1.0.0")), (1, 0), "package, pinned"),
            ("", Some(("a", "1.0.0")), (0, 0), "no version, pinned"),
            ("1.0.0", None, (0, 1), "package, not pinned"),
            ("", None, (0, 1), "no version, not pinned"),
        ];
        for (from_version, target, want, why) in cases {
            let mut graph = GraphBuilder::default();
            graph.pin("a", "1.0.0", LockSource::ASSUMED, Vec::new());
            if !from_version.is_empty() {
                graph.pin("app", from_version, LockSource::ASSUMED, Vec::new());
            }
            graph.required("app", from_version, "a", "^1.0.0", target);
            let lock = graph.finish();
            assert_eq!((lock.edges.len(), lock.unresolved.len()), want, "{why}");
        }
    }

    /// A required dependency the lock pins is resolved whatever the version
    /// of the project that requests it; only one the lock does not pin is
    /// unresolved. Each reader, with the root's version and without it.
    #[test]
    fn a_pinned_requirement_is_resolved_whatever_the_root_version() {
        let bun = |version: &str| {
            format!(
                r#"{{ "lockfileVersion": 1, "workspaces": {{ "": {{ "name": "app", {version} "dependencies": {{ "a": "^1.0.0", "gone": "^1.0.0" }} }} }}, "packages": {{ "a": ["a@1.0.0"] }} }}"#
            )
        };
        let npm = |version: &str| {
            format!(
                r#"{{ "lockfileVersion": 3, "packages": {{ "": {{ "name": "app", {version} "dependencies": {{ "a": "^1.0.0", "gone": "^1.0.0" }} }}, "node_modules/a": {{ "version": "1.0.0" }} }} }}"#
            )
        };
        let uv = |version: &str| {
            format!(
                "version = 1\n\n[[package]]\nname = \"app\"\n{version}source = {{ virtual = \".\" }}\ndependencies = [{{ name = \"a\" }}, {{ name = \"gone\" }}]\n\n[[package]]\nname = \"a\"\nversion = \"1.0.0\"\nsource = {{ registry = \"https://pypi.org/simple\" }}\n"
            )
        };
        type Lock<'a> = &'a dyn Fn(&str) -> String;
        let readers: [(&str, &dyn ManifestParser, Lock, &str); 3] = [
            (
                "bun",
                &crate::BunManifestParser,
                &bun,
                r#""version": "1.0.0","#,
            ),
            ("npm", &NpmManifestParser, &npm, r#""version": "1.0.0","#),
            ("uv", &crate::UvManifestParser, &uv, "version = \"1.0.0\"\n"),
        ];
        for (reader, parser, lock, version) in readers {
            for (root, stated) in [("with a version", version), ("with no version", "")] {
                let graph = parser.parse_lock_graph(&lock(stated)).unwrap();
                assert_eq!(
                    unresolved_of(graph.unresolved),
                    vec![("app".to_owned(), "gone".to_owned())],
                    "{reader}, root {root}"
                );
            }
        }
    }

    /// The nine packages both real yarn fixtures lock, and the seven requests
    /// between them, each resolved to the exact version its descriptor named.
    fn yarn_graph() -> (Vec<Pin>, Vec<Edge>) {
        (
            vec![
                pin("ansi-styles", "3.2.1"),
                pin("chalk", "2.4.2"),
                pin("color-convert", "1.9.3"),
                pin("color-name", "1.1.3"),
                pin("debug", "4.3.4"),
                pin("escape-string-regexp", "1.0.5"),
                pin("has-flag", "3.0.0"),
                pin("ms", "2.1.2"),
                pin("supports-color", "5.5.0"),
            ],
            vec![
                edge("ansi-styles", "color-convert", "1.9.3"),
                edge("chalk", "ansi-styles", "3.2.1"),
                edge("chalk", "escape-string-regexp", "1.0.5"),
                edge("chalk", "supports-color", "5.5.0"),
                edge("color-convert", "color-name", "1.1.3"),
                edge("debug", "ms", "2.1.2"),
                edge("supports-color", "has-flag", "3.0.0"),
            ],
        )
    }

    #[test]
    fn yarn_v1_lock_reads_pins_and_resolved_edges() {
        let (packages, edges) = yarn_graph();
        assert_eq!(
            pins(YarnManifestParser.parse_lock(YARN_V1).unwrap()),
            packages
        );
        assert_eq!(
            edges_of(YarnManifestParser.parse_lock_edges(YARN_V1).unwrap()),
            edges
        );
    }

    /// Berry adds the workspace itself as an entry, with the project's own
    /// requests as its edges; the peer-meta block under `debug` is not one.
    #[test]
    fn yarn_berry_lock_reads_pins_workspace_and_resolved_edges() {
        let (mut packages, mut edges) = yarn_graph();
        packages.push(pin("fixture-yarn-berry", "0.0.0-use.local"));
        packages.sort();
        edges.push(edge("fixture-yarn-berry", "chalk", "2.4.2"));
        edges.push(edge("fixture-yarn-berry", "debug", "4.3.4"));
        edges.sort();
        assert_eq!(
            pins(YarnManifestParser.parse_lock(YARN_BERRY).unwrap()),
            packages
        );
        assert_eq!(
            edges_of(YarnManifestParser.parse_lock_edges(YARN_BERRY).unwrap()),
            edges
        );
    }

    /// Berry before lockfile v8 wrote a bare range and keyed its descriptor
    /// `name@npm:range`.
    #[test]
    fn yarn_berry_bare_range_resolves_through_the_npm_protocol_key() {
        let lock = "__metadata:\n  version: 6\n\n\"a@npm:^1.0.0\":\n  version: 1.0.0\n  dependencies:\n    b: ^2.0.0\n\n\"b@npm:^2.0.0\":\n  version: 2.1.0\n";
        assert_eq!(
            edges_of(YarnManifestParser.parse_lock_edges(lock).unwrap()),
            vec![edge("a", "b", "2.1.0")]
        );
    }

    #[test]
    fn yarn_scoped_names_and_shared_descriptors_resolve() {
        let lock = "\"@scope/x@^1.0.0\", \"@scope/x@^1.1.0\":\n  version \"1.2.0\"\n  dependencies:\n    \"@scope/y\" \"~3.0.0\"\n\n\"@scope/y@~3.0.0\":\n  version \"3.0.4\"\n";
        assert_eq!(
            pins(YarnManifestParser.parse_lock(lock).unwrap()),
            vec![pin("@scope/x", "1.2.0"), pin("@scope/y", "3.0.4")]
        );
        assert_eq!(
            edges_of(YarnManifestParser.parse_lock_edges(lock).unwrap()),
            vec![edge("@scope/x", "@scope/y", "3.0.4")]
        );
    }

    const YARN_ALIAS_V1: &str = include_str!("../tests/fixtures/lockfiles/yarn-alias-v1/yarn.lock");
    const YARN_ALIAS_BERRY: &str =
        include_str!("../tests/fixtures/lockfiles/yarn-alias-berry/yarn.lock");

    /// An alias descriptor sorts first in its header, yet the entry is the real
    /// package, and the alias request's edge keys on the real name too — else a
    /// vulnerability join on `string-width 4.2.3` misses it. v1's optional
    /// block is an edge the entry itself resolves.
    #[test]
    fn yarn_alias_entries_and_requests_key_on_the_installed_package() {
        for (format, lock) in [("v1", YARN_ALIAS_V1), ("berry", YARN_ALIAS_BERRY)] {
            assert_eq!(
                pins(YarnManifestParser.parse_lock(lock).unwrap()),
                vec![
                    pin("@isaacs/cliui", "8.0.2"),
                    pin("fsevents", "2.3.3"),
                    pin("string-width", "4.2.3"),
                    pin("string-width", "5.1.2"),
                ],
                "{format}"
            );
            assert_eq!(
                edges_of(YarnManifestParser.parse_lock_edges(lock).unwrap()),
                vec![
                    edge("@isaacs/cliui", "fsevents", "2.3.3"),
                    edge("@isaacs/cliui", "string-width", "4.2.3"),
                    edge("@isaacs/cliui", "string-width", "5.1.2"),
                ],
                "{format}"
            );
        }
    }

    /// A request no header lists gives no edge, even when its name is locked
    /// at one version: it is unresolved, and an alias request names the
    /// package it would install, never the alias.
    #[test]
    fn an_unlisted_request_is_unresolved_naming_the_installed_package() {
        let lock = "a@^1.0.0:\n  version \"1.0.0\"\n  dependencies:\n    b-alias \"npm:b@^2.0.0\"\n    c \"^3.0.0\"\n\nc@^2.0.0:\n  version \"2.0.0\"\n";
        let graph = YarnManifestParser.parse_lock_graph(lock).unwrap();
        assert!(graph.edges.is_empty(), "{:?}", graph.edges);
        assert_eq!(
            unresolved_of(graph.unresolved),
            vec![("a".into(), "b".into()), ("a".into(), "c".into())]
        );
    }

    /// The installed name comes from a registry tarball, scoped or not, and
    /// never from a source that is not one.
    #[test]
    fn a_registry_tarball_names_its_package() {
        for (url, want) in [
            (
                "https://registry.yarnpkg.com/string-width/-/string-width-4.2.3.tgz#26",
                Some("string-width"),
            ),
            (
                "https://registry.yarnpkg.com/@isaacs/cliui/-/cliui-8.0.2.tgz#b3",
                Some("@isaacs/cliui"),
            ),
            (
                "https://npm.example/api/npm/@types%2fnode/-/node-20.1.0.tgz",
                Some("@types/node"),
            ),
            ("https://codeload.github.com/a/b/tar.gz/abc", None),
            ("https://registry.yarnpkg.com/ms/-/other-2.1.3.tgz", None),
        ] {
            assert_eq!(yarn_tarball_name(url).as_deref(), want, "{url}");
        }
    }

    /// A v1 entry installed from a registry is named by its tarball even when
    /// every descriptor in its header is an alias.
    #[test]
    fn a_v1_entry_is_named_by_its_tarball() {
        let lock = "\"x-alias@npm:x@^1.0.0\":\n  version \"1.0.0\"\n  resolved \"https://registry.yarnpkg.com/x/-/x-1.0.0.tgz\"\n";
        assert_eq!(
            pins(YarnManifestParser.parse_lock(lock).unwrap()),
            vec![pin("x", "1.0.0")]
        );
    }

    #[test]
    fn yarn_entry_without_a_version_fails_loud_naming_the_line() {
        let lock = "# yarn lockfile v1\n\nleft-pad@^1.0.0:\n  resolved \"x\"\n";
        let err = YarnManifestParser.parse_lock(lock).unwrap_err();
        assert!(
            matches!(
                err,
                ManifestError::MalformedLock {
                    format: "yarn.lock",
                    line: 3,
                    ..
                }
            ),
            "{err:?}"
        );
    }

    #[test]
    fn poetry_lock_reads_pins_and_edges_from_both_dependency_shapes() {
        assert_eq!(
            pins(PoetryManifestParser.parse_lock(POETRY).unwrap()),
            vec![
                pin("click", "8.1.7"),
                pin("colorama", "0.4.6"),
                pin("python-dateutil", "2.9.0.post0"),
                pin("six", "1.17.0"),
            ]
        );
        // `colorama` is the inline-table form, `six` the bare-string form.
        assert_eq!(
            edges_of(PoetryManifestParser.parse_lock_edges(POETRY).unwrap()),
            vec![
                edge("click", "colorama", "0.4.6"),
                edge("python-dateutil", "six", "1.17.0"),
            ]
        );
    }

    /// A git pin names a commit only when the lock resolved one; a branch or
    /// tag alone is no commit.
    #[test]
    fn a_poetry_git_pin_names_a_commit_only_when_the_lock_resolved_one() {
        let lock = "[[package]]\nname = \"a\"\nversion = \"1.0\"\n\n[package.source]\ntype = \"git\"\nurl = \"https://github.com/u/a.git\"\nreference = \"main\"\nresolved_reference = \"0123abc\"\n\n[[package]]\nname = \"b\"\nversion = \"2.0\"\n\n[package.source]\ntype = \"git\"\nurl = \"https://github.com/u/b.git\"\nreference = \"main\"\n";
        let got: Vec<(String, LockSource)> = PoetryManifestParser
            .parse_lock(lock)
            .unwrap()
            .into_iter()
            .map(|d| (d.package, d.source))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "a".to_owned(),
                    LockSource::Git {
                        url: "https://github.com/u/a.git".to_owned(),
                        commit: "0123abc".to_owned(),
                    }
                ),
                (
                    "b".to_owned(),
                    LockSource::Other("https://github.com/u/b.git".to_owned())
                ),
            ]
        );
    }

    #[test]
    fn poetry_names_normalize_so_a_respelled_dependency_still_matches() {
        let lock = "[[package]]\nname = \"Foo_Bar\"\nversion = \"1.0\"\n\n[package.dependencies]\n\"Zope.Interface\" = \"*\"\n\n[[package]]\nname = \"zope.interface\"\nversion = \"7.2\"\n";
        assert_eq!(
            pins(PoetryManifestParser.parse_lock(lock).unwrap()),
            vec![pin("foo-bar", "1.0"), pin("zope-interface", "7.2")]
        );
        assert_eq!(
            edges_of(PoetryManifestParser.parse_lock_edges(lock).unwrap()),
            vec![edge("foo-bar", "zope-interface", "7.2")]
        );
    }

    /// With two versions locked, the edge goes to the one a constraint names
    /// exactly, one per constraint of a multi-constraint dependency; a range
    /// does not settle it. A required dependency the lock does not pin is
    /// unresolved; an optional one is counted apart, and a marker-bound one
    /// is skipped.
    #[test]
    fn poetry_edges_go_to_the_exact_version_or_stay_unresolved() {
        let lock = r#"
[[package]]
name = "app"
version = "1.0"

[package.dependencies]
numpy = [
    {version = "1.26.4", markers = "python_version < \"3.13\""},
    {version = "==2.1.0", markers = "python_version >= \"3.13\""},
]
scipy = ">=1"
pysocks = {version = ">=1.5", optional = true}
tomli = {version = ">=1", markers = "python_version < \"3.11\""}
gone = "^1"

[[package]]
name = "scipy"
version = "1.14.0"

[package.dependencies]
numpy = ">=1.23"

[[package]]
name = "numpy"
version = "1.26.4"

[[package]]
name = "numpy"
version = "2.1.0"

[metadata]
lock-version = "2.1"
"#;
        let graph = PoetryManifestParser.parse_lock_graph(lock).unwrap();
        assert_eq!(
            edges_of(graph.edges),
            vec![
                edge("app", "numpy", "1.26.4"),
                edge("app", "numpy", "2.1.0"),
                edge("app", "scipy", "1.14.0"),
            ]
        );
        assert_eq!(
            unresolved_of(graph.unresolved.clone()),
            vec![
                ("app".into(), "gone".into()),
                ("scipy".into(), "numpy".into())
            ]
        );
        assert_eq!(graph.optional_not_locked, 1, "pysocks, counted apart");
    }

    /// Two locked versions of one name come out in the lock's own order, and
    /// a requirement either pin meets is no drift.
    #[test]
    fn cargo_pins_keep_the_lock_order_and_either_pin_meets_a_requirement() {
        let lock = "version = 4\n\n\
[[package]]\nname = \"itoa\"\nversion = \"0.9.0\"\n\n\
[[package]]\nname = \"itoa\"\nversion = \"0.10.0\"\n";
        let pins = CargoManifestParser.parse_lock(lock).unwrap();
        let versions: Vec<&str> = pins.iter().map(|p| p.version.as_str()).collect();
        assert_eq!(versions, ["0.9.0", "0.10.0"]);
        for requirement in ["0.9.0", "0.10.0"] {
            let manifest = [DeclaredDep {
                package: "itoa".into(),
                requirement: requirement.into(),
            }];
            let drift = crate::drift::DriftChecker::check("cargo", &manifest, &pins);
            assert!(drift.is_empty(), "{requirement} is pinned: {drift:?}");
        }
    }

    #[test]
    fn an_unknown_poetry_lock_version_is_refused_naming_it() {
        let lock = "[metadata]\nlock-version = \"3.0\"\n";
        let err = PoetryManifestParser.parse_lock(lock).unwrap_err();
        assert!(
            matches!(
                &err,
                ManifestError::UnsupportedLockVersion { format: "poetry.lock", version }
                    if version == "3.0"
            ),
            "{err:?}"
        );
    }

    #[test]
    fn poetry_manifest_reads_poetry_tables_and_pep621_skipping_python() {
        let pyproject = include_str!("../tests/fixtures/lockfiles/poetry/pyproject.toml");
        let mut deps = PoetryManifestParser.parse_manifest(pyproject).unwrap();
        deps.sort_by(|a, b| a.package.cmp(&b.package));
        assert_eq!(
            deps,
            vec![
                DeclaredDep {
                    package: "click".into(),
                    requirement: "8.1.7".into(),
                },
                DeclaredDep {
                    package: "python-dateutil".into(),
                    requirement: "2.9.0.post0".into(),
                },
            ]
        );
        let pep621 = "[project]\ndependencies = [\"Requests>=2.31 ; python_version > '3.8'\"]\n";
        assert_eq!(
            PoetryManifestParser.parse_manifest(pep621).unwrap(),
            vec![DeclaredDep {
                package: "requests".into(),
                requirement: ">=2.31".into(),
            }]
        );
    }

    #[test]
    fn go_sum_fixture_pins_every_module_zip_line() {
        assert_eq!(
            pins(GoManifestParser.parse_lock(GO_SUM).unwrap()),
            vec![
                pin("github.com/google/go-cmp", "v0.6.0"),
                pin("golang.org/x/mod", "v0.41.0"),
                pin("golang.org/x/sync", "v0.23.0"),
                pin("golang.org/x/tools", "v0.49.0"),
            ]
        );
    }

    /// A module selected at two versions keeps both pins, and a module seen
    /// only through its `/go.mod` hash pins nothing.
    #[test]
    fn go_sum_keeps_every_version_and_drops_go_mod_only_modules() {
        let go_sum =
            "a v1.0.0 h1:x=\na v1.0.0/go.mod h1:y=\na v1.2.0 h1:z=\nb v0.1.0/go.mod h1:w=\n";
        assert_eq!(
            pins(GoManifestParser.parse_lock(go_sum).unwrap()),
            vec![pin("a", "v1.0.0"), pin("a", "v1.2.0")]
        );
    }

    #[test]
    fn go_sum_line_missing_its_hash_fails_loud() {
        let err = GoManifestParser.parse_lock("a v1.0.0\n").unwrap_err();
        assert!(
            matches!(
                err,
                ManifestError::MalformedLock {
                    format: "go.sum",
                    line: 1,
                    ..
                }
            ),
            "{err:?}"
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
                source: LockSource::ASSUMED,
                checksums: vec!["h1:abc=".into()],
            }]
        );
    }
}
