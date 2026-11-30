//! [`ManifestParser`] — reads one ecosystem's two dependency surfaces (the
//! manifest's declared requirements, the lockfile's resolved versions) into
//! plain data, so [`crate::drift::DriftChecker`] never has to know Cargo
//! TOML shape from npm JSON shape from Go's line-oriented `go.mod`/`go.sum`.
//!
//! Each parser is deliberately narrow: it extracts `(package, version)`
//! pairs and nothing else (no dependency graphs, no feature flags, no
//! transitive-vs-direct distinction beyond what each ecosystem's lockfile
//! already encodes) — that is exactly the surface the drift JOIN needs, and
//! anything richer would be speculative structure this unit was never asked
//! to build.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use thiserror::Error;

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
    /// Child version WHEN the lockfile disambiguates it — Cargo writes the
    /// version into a dependency entry only when several versions of the child
    /// are locked. `None` = "the single locked version of `to_package`",
    /// resolved by the caller against [`ManifestParser::parse_lock`] output so
    /// this parser never guesses a version the lockfile did not state.
    pub to_version: Option<String>,
}

/// Everything one lockfile yields in one read: its pins, its edges, and the
/// required dependencies it names but does not lock.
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
}

/// A required dependency of a locked package that the lock resolves to no
/// locked package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedDep {
    /// Name of the depending package.
    pub from_package: String,
    /// Locked version of the depending package.
    pub from_version: String,
    /// The dependency's name, as the depending package spells it.
    pub dependency: String,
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
    /// A lockfile declared a format version its reader does not read.
    #[error("{format} lockfileVersion {version} is not a version this reader reads")]
    UnsupportedLockVersion {
        /// The lockfile format, e.g. `"pnpm-lock.yaml"`.
        format: &'static str,
        /// The version the lockfile declared.
        version: String,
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
        })
    }
}

/// [`ManifestParser`] for `Cargo.toml` / `Cargo.lock`.
pub struct CargoManifestParser;

/// The `Cargo.toml` dependency tables scanned for declared requirements.
///
/// `dependencies` alone would miss real drift on a dev/build-only crate, so
/// all three standard tables are scanned; Cargo also allows
/// target-conditional `[target.'cfg(...)'.dependencies]` tables, which are
/// out of scope here (a speculative extension this unit was not asked to
/// build — see the crate doc's "deliberately narrow" note).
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

    fn parse_lock(&self, content: &str) -> Result<Vec<LockedDep>, ManifestError> {
        #[derive(Deserialize)]
        struct CargoLock {
            #[serde(default)]
            package: Vec<CargoLockPackage>,
        }
        #[derive(Deserialize)]
        struct CargoLockPackage {
            name: String,
            version: String,
        }

        let lock: CargoLock = toml::from_str(content)?;
        Ok(lock
            .package
            .into_iter()
            .map(|p| LockedDep {
                package: p.name,
                version: p.version,
            })
            .collect())
    }

    fn parse_lock_edges(&self, content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        // Re-parses with the `dependencies` array (absent from `parse_lock`'s
        // shape, which needs only name+version). Cargo writes a dependency as
        // `"name"` or `"name version"` — the version ONLY when several
        // versions of the child are locked and it must disambiguate; splitting
        // on the first whitespace token yields `(name, Some(version)?)`
        // exactly.
        #[derive(Deserialize)]
        struct CargoLock {
            #[serde(default)]
            package: Vec<CargoLockPackage>,
        }
        #[derive(Deserialize)]
        struct CargoLockPackage {
            name: String,
            version: String,
            #[serde(default)]
            dependencies: Vec<String>,
        }

        let lock: CargoLock = toml::from_str(content)?;
        let mut edges = Vec::new();
        for pkg in &lock.package {
            for dep in &pkg.dependencies {
                let mut parts = dep.split_whitespace();
                let Some(to_package) = parts.next() else {
                    continue;
                };
                edges.push(LockEdge {
                    from_package: pkg.name.clone(),
                    from_version: pkg.version.clone(),
                    to_package: to_package.to_string(),
                    to_version: parts.next().map(str::to_string),
                });
            }
        }
        Ok(edges)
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
        // keying on the pair keeps them all.
        let mut pins = BTreeSet::new();
        for (index, raw) in content.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let (Some(module), Some(version), Some(_hash)) =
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
            pins.insert((module.to_string(), version.to_string()));
        }
        Ok(pins
            .into_iter()
            .map(|(package, version)| LockedDep { package, version })
            .collect())
    }
}

/// [`ManifestParser`] for `package.json` / `yarn.lock`, both the classic v1
/// format and the berry (v2+) YAML format.
///
/// Yarn installs from the npm registry, so its packages share the `npm`
/// ecosystem: one package-version is one node whichever lockfile pinned it.
/// Both formats share one indentation grammar — a column-0 descriptor list,
/// fields at two spaces, dependency entries at four — so one line reader
/// serves both, which is why no YAML crate is needed.
pub struct YarnManifestParser;

/// One `yarn.lock` entry: every descriptor that resolved to it, the version it
/// resolved to, and its own dependency requests.
struct YarnEntry {
    package: String,
    version: String,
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
        Ok(parse_yarn_lock(content)?
            .entries
            .into_iter()
            .map(|e| LockedDep {
                package: e.package,
                version: e.version,
            })
            .collect())
    }

    fn parse_lock_edges(&self, content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        let lock = parse_yarn_lock(content)?;
        let mut edges = Vec::new();
        for entry in &lock.entries {
            for (name, range) in &entry.requests {
                let target = yarn_request_keys(name, range)
                    .iter()
                    .find_map(|key| lock.resolved.get(key));
                // An alias request names the alias; the edge keys on the package
                // it installs, so a join on the real name reaches it.
                let (to_package, to_version) = match target {
                    Some((package, version)) => (package.clone(), Some(version.clone())),
                    None => (yarn_alias_target(range).unwrap_or(name).to_owned(), None),
                };
                edges.push(LockEdge {
                    from_package: entry.package.clone(),
                    from_version: entry.version.clone(),
                    to_package,
                    to_version,
                });
            }
        }
        Ok(edges)
    }
}

/// Dependency blocks whose requests the entry itself resolves. Peer requests
/// are satisfied by the dependant's tree, never by this entry.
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
        resolution: Option<String>,
        tarball: Option<String>,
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
        // The header names what was ASKED for, and an alias sorts first; berry's
        // `resolution` and v1's registry tarball name what was installed.
        let package = open
            .resolution
            .as_deref()
            .and_then(yarn_descriptor_name)
            .map(str::to_owned)
            .or_else(|| open.tarball.as_deref().and_then(yarn_tarball_name))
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
            requests: open.requests,
        });
        Ok(())
    };

    let mut open: Option<Open> = None;
    let mut skipping_metadata = false;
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
                skipping_metadata = descriptors.iter().any(|d| d == "__metadata");
                if !skipping_metadata {
                    open = Some(Open {
                        header_line: line_no,
                        descriptors,
                        version: None,
                        resolution: None,
                        tarball: None,
                        requests: Vec::new(),
                    });
                }
            }
            _ if skipping_metadata => {}
            2 => {
                let current = open
                    .as_mut()
                    .ok_or_else(|| malformed(line_no, "field outside any entry"))?;
                let (key, value) = yarn_key_value(text);
                block = None;
                match (key.as_str(), value) {
                    ("version", Some(v)) => current.version = Some(v),
                    ("resolution", Some(v)) => current.resolution = Some(v),
                    ("resolved", Some(v)) => current.tarball = Some(v),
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

/// Splits a yarn field into key and optional value, for both `key "value"`
/// (v1) and `key: value` (berry), with either side optionally quoted. `None`
/// when the key opens a nested block.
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
fn yarn_descriptor_name(descriptor: &str) -> Option<&str> {
    let at = descriptor.get(1..)?.find('@')? + 1;
    Some(&descriptor[..at]).filter(|name| !name.is_empty())
}

/// The package an `npm:real@range` alias range installs, if `range` is one.
/// A plain berry range (`npm:^1.0.0`) names no package and is `None`.
fn yarn_alias_target(range: &str) -> Option<&str> {
    yarn_descriptor_name(range.strip_prefix("npm:")?)
}

/// The package a descriptor installs: the alias target for
/// `alias@npm:real@range`, else the name it opens with.
fn yarn_installed_name(descriptor: &str) -> Option<&str> {
    let name = yarn_descriptor_name(descriptor)?;
    Some(yarn_alias_target(&descriptor[name.len() + 1..]).unwrap_or(name))
}

/// Header descriptors one request can be keyed under. v1 and berry v8 key it
/// verbatim; berry before v8 prefixed a bare range with `npm:`; berry writes
/// an alias's inner range with `npm:` too.
fn yarn_request_keys(name: &str, range: &str) -> Vec<String> {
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
        Ok(poetry_packages(content)?
            .into_iter()
            .map(|p| LockedDep {
                package: pep503_normalize(&p.name),
                version: p.version,
            })
            .collect())
    }

    fn parse_lock_edges(&self, content: &str) -> Result<Vec<LockEdge>, ManifestError> {
        let mut edges = Vec::new();
        for pkg in poetry_packages(content)? {
            let from_package = pep503_normalize(&pkg.name);
            // A dependency's value is only a constraint; the child is the one
            // version this lock pins for that name.
            for child in pkg.dependencies.keys() {
                edges.push(LockEdge {
                    from_package: from_package.clone(),
                    from_version: pkg.version.clone(),
                    to_package: pep503_normalize(child),
                    to_version: None,
                });
            }
        }
        Ok(edges)
    }
}

#[derive(Deserialize)]
struct PoetryPackage {
    name: String,
    version: String,
    #[serde(default)]
    dependencies: BTreeMap<String, toml::Value>,
}

fn poetry_packages(content: &str) -> Result<Vec<PoetryPackage>, ManifestError> {
    #[derive(Deserialize)]
    struct PoetryLock {
        #[serde(default)]
        package: Vec<PoetryPackage>,
    }
    Ok(toml::from_str::<PoetryLock>(content)?.package)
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
            }]
        );
    }

    #[test]
    fn cargo_lock_edges_read_dependency_arrays_with_and_without_versions() {
        // `dep-a` depends on `shared` (no version → single locked version) and
        // on `dep-b`; `dep-b` disambiguates a second `shared 2.0.0`.
        let lock = r#"
[[package]]
name = "dep-a"
version = "1.0.0"
dependencies = ["shared", "dep-b 0.5.0"]

[[package]]
name = "dep-b"
version = "0.5.0"
dependencies = ["shared 2.0.0"]

[[package]]
name = "shared"
version = "1.1.0"

[[package]]
name = "shared"
version = "2.0.0"
"#;
        let mut edges = CargoManifestParser.parse_lock_edges(lock).unwrap();
        edges.sort_by(|a, b| {
            (a.from_package.as_str(), a.to_package.as_str())
                .cmp(&(b.from_package.as_str(), b.to_package.as_str()))
        });
        assert_eq!(
            edges,
            vec![
                LockEdge {
                    from_package: "dep-a".into(),
                    from_version: "1.0.0".into(),
                    to_package: "dep-b".into(),
                    to_version: Some("0.5.0".into()),
                },
                LockEdge {
                    from_package: "dep-a".into(),
                    from_version: "1.0.0".into(),
                    to_package: "shared".into(),
                    to_version: None,
                },
                LockEdge {
                    from_package: "dep-b".into(),
                    from_version: "0.5.0".into(),
                    to_package: "shared".into(),
                    to_version: Some("2.0.0".into()),
                },
            ]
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

    type Pin = (String, String);
    type Edge = (String, String, Option<String>);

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

    fn pin(p: &str, v: &str) -> Pin {
        (p.into(), v.into())
    }

    fn edge(from: &str, to: &str, v: &str) -> Edge {
        (from.into(), to.into(), Some(v.into()))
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

    /// An alias request that resolves to no entry still names the package it
    /// would install, never the alias.
    #[test]
    fn an_unresolved_alias_request_names_the_installed_package() {
        let lock =
            "a@^1.0.0:\n  version \"1.0.0\"\n  dependencies:\n    b-alias \"npm:b@^2.0.0\"\n";
        assert_eq!(
            edges_of(YarnManifestParser.parse_lock_edges(lock).unwrap()),
            vec![("a".into(), "b".into(), None)]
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
                ("click".into(), "colorama".into(), None),
                ("python-dateutil".into(), "six".into(), None),
            ]
        );
    }

    #[test]
    fn poetry_names_normalize_so_a_respelled_dependency_still_matches() {
        let lock = "[[package]]\nname = \"Foo_Bar\"\nversion = \"1.0\"\n\n[package.dependencies]\n\"Zope.Interface\" = \"*\"\n";
        assert_eq!(
            pins(PoetryManifestParser.parse_lock(lock).unwrap()),
            vec![pin("foo-bar", "1.0")]
        );
        assert_eq!(
            edges_of(PoetryManifestParser.parse_lock_edges(lock).unwrap()),
            vec![("foo-bar".into(), "zope-interface".into(), None)]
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
            }]
        );
    }
}
