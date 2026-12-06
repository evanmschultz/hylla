//! Where a lock says each pinned package came from: [`LockSource`], and the
//! rule that names a registry by its upstream identity, never by the URL a
//! package was downloaded from.

/// Where a lockfile says one pinned package came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockSource {
    /// A package registry.
    Registry(RegistryId),
    /// A git repository at one commit.
    Git {
        /// The repository's URL as the lock writes it, without a source-kind
        /// prefix (`git+`), a query or a fragment.
        url: String,
        /// The commit the lock pins.
        commit: String,
    },
    /// A folder or a local file, as the lock writes it, relative to the
    /// lock's folder (`.` for the lock's own project). `None` when the lock
    /// does not record which: `Cargo.lock` writes no source for a path or
    /// workspace package.
    Path(Option<String>),
    /// A source of a kind none of the others holds (a remote tarball, a yarn
    /// `patch:` or `exec:`), as the lock writes it.
    Other(String),
}

/// The registry a pin came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryId {
    /// The registry the lock names: a known public registry or mirror by its
    /// upstream's name (`crates.io`, `npmjs.org`, `pypi.org`), any other
    /// registry by its host.
    Named(String),
    /// The lock names no registry, so the package manager's configured or
    /// default one is assumed.
    Assumed,
}

impl LockSource {
    /// The source of a pin whose lock names no registry.
    pub(crate) const ASSUMED: Self = Self::Registry(RegistryId::Assumed);
}

/// Hosts that serve a public registry, each with the upstream's name.
const KNOWN_UPSTREAMS: [(&str, &str); 8] = [
    ("crates.io", "crates.io"),
    ("index.crates.io", "crates.io"),
    ("static.crates.io", "crates.io"),
    ("registry.npmjs.org", "npmjs.org"),
    ("registry.yarnpkg.com", "npmjs.org"),
    ("pypi.org", "pypi.org"),
    ("pypi.python.org", "pypi.org"),
    ("files.pythonhosted.org", "pypi.org"),
];

/// crates.io's git index: it sits on `github.com` beside other
/// repositories, so its host alone does not name it.
const CRATES_IO_GIT_INDEX: &str = "github.com/rust-lang/crates.io-index";

/// A Python package name in PEP 503 normal form: each run of `-`, `_` and
/// `.` becomes one `-`, and every letter is lower case. Every Python index
/// serves a project under this name, so two spellings of one project share it.
pub fn pep503_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut in_run = false;
    for c in name.chars() {
        if matches!(c, '-' | '_' | '.') {
            if !in_run {
                out.push('-');
            }
            in_run = true;
        } else {
            out.extend(c.to_lowercase());
            in_run = false;
        }
    }
    out
}

/// The registry identity of one pin, `<registry>/<name>@<version>`: the same
/// string in every project that locks it. A pin from a named registry is under
/// that registry's name (`crates.io`, `npmjs.org`, `pypi.org`, or a private
/// registry's host). A pin whose lock names no registry is under its
/// ecosystem's default upstream; no package manager setting (`.npmrc` and the
/// like) is read. A Python name is in PEP 503 normal form. A Go module is
/// under `go/`, since its path names it and its lock names no registry.
///
/// `None` for a pin with no registry identity: a git, path or other source,
/// and an unnamed registry of an ecosystem with no default upstream.
pub fn registry_identity(ecosystem: &str, dep: &crate::manifest::LockedDep) -> Option<String> {
    let LockSource::Registry(registry) = &dep.source else {
        return None;
    };
    let registry = match (ecosystem, registry) {
        ("go", _) => "go",
        (_, RegistryId::Named(name)) => name.as_str(),
        (_, RegistryId::Assumed) => default_upstream(ecosystem)?,
    };
    let name = if ecosystem == "pypi" {
        pep503_name(&dep.package)
    } else {
        dep.package.clone()
    };
    Some(format!("{registry}/{name}@{}", dep.version))
}

/// The public registry a package manager uses when nothing names another.
fn default_upstream(ecosystem: &str) -> Option<&'static str> {
    match ecosystem {
        "cargo" => Some("crates.io"),
        "npm" => Some("npmjs.org"),
        "pypi" => Some("pypi.org"),
        _ => None,
    }
}

/// The registry a registry or download URL belongs to: a known host's
/// upstream, else the host itself, without user info. A URL with no host
/// names none.
pub(crate) fn registry_id(url: &str) -> RegistryId {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if host.is_empty() {
        return RegistryId::Assumed;
    }
    let path = path.trim_end_matches('/').trim_end_matches(".git");
    if format!("{host}/{path}") == CRATES_IO_GIT_INDEX {
        return RegistryId::Named("crates.io".to_owned());
    }
    let name = KNOWN_UPSTREAMS
        .iter()
        .find(|(known, _)| *known == host)
        .map_or(host.as_str(), |(_, upstream)| upstream);
    RegistryId::Named(name.to_owned())
}

/// A git source written `[git+]<url>[?query]#<commit>`, or with yarn
/// berry's `#commit=<commit>`. `None` when no commit is written.
pub(crate) fn git_at_commit(text: &str) -> Option<LockSource> {
    let text = text.strip_prefix("git+").unwrap_or(text);
    let (head, fragment) = text.split_once('#')?;
    let commit = fragment.strip_prefix("commit=").unwrap_or(fragment);
    let commit = commit.split('&').next().unwrap_or_default();
    let url = head.split('?').next().unwrap_or_default();
    (!url.is_empty() && !commit.is_empty()).then(|| LockSource::Git {
        url: url.to_owned(),
        commit: commit.to_owned(),
    })
}

/// True when an npm-family value names a git source (`git+…`, `git://…`,
/// `github:…`).
pub(crate) fn is_git_spec(text: &str) -> bool {
    ["git+", "git://", "github:"]
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

/// `relative` read from the folder `base`, both relative to the lock's
/// folder, as one normal path from the lock's folder: `.` and empty parts
/// dropped, each `..` taking off the part before it, `.` for the lock's own
/// folder.
pub(crate) fn join_relative(base: &str, relative: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in base.split('/').chain(relative.split('/')) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

/// The source of an npm-family `resolved` or `tarball` value: a git URL at
/// a commit, a `file:` path, a registry tarball (`<registry>/<name>/-/<file>`)
/// by its registry, or any other URL as written. No value names no registry.
pub(crate) fn npm_resolved(resolved: Option<&str>) -> LockSource {
    let Some(resolved) = resolved.filter(|r| !r.is_empty()) else {
        return LockSource::ASSUMED;
    };
    if let Some(path) = resolved.strip_prefix("file:") {
        return LockSource::Path(Some(path.to_owned()));
    }
    if is_git_spec(resolved) {
        return git_at_commit(resolved).unwrap_or_else(|| LockSource::Other(resolved.to_owned()));
    }
    let is_http = resolved.starts_with("https://") || resolved.starts_with("http://");
    if is_http && resolved.contains("/-/") {
        return LockSource::Registry(registry_id(resolved));
    }
    LockSource::Other(resolved.to_owned())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::manifest::{LockGraph, LockedDep, ManifestParser};
    use crate::{
        BunManifestParser, CargoManifestParser, GoManifestParser, NpmManifestParser,
        PdmManifestParser, PipenvManifestParser, PnpmManifestParser, PoetryManifestParser,
        UvManifestParser, YarnManifestParser,
    };

    fn named(name: &str) -> LockSource {
        LockSource::Registry(RegistryId::Named(name.to_owned()))
    }

    fn git(url: &str, commit: &str) -> LockSource {
        LockSource::Git {
            url: url.to_owned(),
            commit: commit.to_owned(),
        }
    }

    fn path(folder: &str) -> LockSource {
        LockSource::Path(Some(folder.to_owned()))
    }

    #[test]
    fn a_registry_is_named_by_its_upstream_not_its_download_host() {
        let cases = [
            ("https://github.com/rust-lang/crates.io-index", "crates.io"),
            ("https://index.crates.io/", "crates.io"),
            ("https://registry.npmjs.org/a/-/a-1.0.0.tgz", "npmjs.org"),
            ("https://registry.yarnpkg.com/a/-/a-1.0.0.tgz", "npmjs.org"),
            ("https://pypi.org/simple", "pypi.org"),
            ("https://files.pythonhosted.org/packages/a.whl", "pypi.org"),
            (
                "https://user:token@NPM.corp.example:8443/a/-/a-1.0.0.tgz",
                "npm.corp.example:8443",
            ),
            ("https://github.com/someone/other-index", "github.com"),
        ];
        for (url, want) in cases {
            assert_eq!(
                registry_id(url),
                RegistryId::Named(want.to_owned()),
                "{url}"
            );
        }
        assert_eq!(registry_id(""), RegistryId::Assumed);
    }

    #[test]
    fn a_python_name_is_in_pep_503_normal_form() {
        let cases = [
            ("requests", "requests"),
            ("Foo_Bar", "foo-bar"),
            ("Foo.Bar", "foo-bar"),
            ("foo--_.bar", "foo-bar"),
            ("Django", "django"),
            ("zope.interface", "zope-interface"),
        ];
        for (name, want) in cases {
            assert_eq!(pep503_name(name), want, "{name}");
        }
    }

    #[test]
    fn a_pin_is_named_by_its_registry_identity() {
        let dep = |package: &str, version: &str, source: LockSource| LockedDep {
            package: package.to_owned(),
            version: version.to_owned(),
            source,
            checksums: Vec::new(),
        };
        let cases = [
            (
                "cargo crates.io",
                "cargo",
                dep("serde", "1.0.228", named("crates.io")),
                Some("crates.io/serde@1.0.228"),
            ),
            (
                "cargo private registry",
                "cargo",
                dep("inhouse", "0.3.0", named("cargo.corp.example")),
                Some("cargo.corp.example/inhouse@0.3.0"),
            ),
            (
                "npm",
                "npm",
                dep("left-pad", "1.3.0", named("npmjs.org")),
                Some("npmjs.org/left-pad@1.3.0"),
            ),
            (
                "npm scoped",
                "npm",
                dep("@types/node", "20.1.0", named("npmjs.org")),
                Some("npmjs.org/@types/node@20.1.0"),
            ),
            (
                "pypi in PEP 503 form",
                "pypi",
                dep("Foo_Bar", "2.0", named("pypi.org")),
                Some("pypi.org/foo-bar@2.0"),
            ),
            (
                "pypi private index in PEP 503 form",
                "pypi",
                dep("Zope.Interface", "6.0", named("pypi.corp.example")),
                Some("pypi.corp.example/zope-interface@6.0"),
            ),
            (
                "go module",
                "go",
                dep("github.com/google/go-cmp", "v0.6.0", LockSource::ASSUMED),
                Some("go/github.com/google/go-cmp@v0.6.0"),
            ),
            (
                "git",
                "cargo",
                dep("forked", "0.1.0", git("https://github.com/u/forked", "abc")),
                None,
            ),
            (
                "path",
                "cargo",
                dep("app", "0.1.0", LockSource::Path(None)),
                None,
            ),
            (
                "other",
                "npm",
                dep(
                    "t",
                    "1.0.0",
                    LockSource::Other("https://x/t.tgz".to_owned()),
                ),
                None,
            ),
            (
                "cargo, no registry named",
                "cargo",
                dep("serde", "1.0.228", LockSource::ASSUMED),
                Some("crates.io/serde@1.0.228"),
            ),
            (
                "npm, no registry named",
                "npm",
                dep("a", "1.0.0", LockSource::ASSUMED),
                Some("npmjs.org/a@1.0.0"),
            ),
            (
                "pypi, no registry named, in PEP 503 form",
                "pypi",
                dep("Foo_Bar", "2.0", LockSource::ASSUMED),
                Some("pypi.org/foo-bar@2.0"),
            ),
            (
                "an ecosystem with no default registry",
                "maven",
                dep("a", "1.0.0", LockSource::ASSUMED),
                None,
            ),
        ];
        for (label, ecosystem, pin, want) in cases {
            assert_eq!(
                registry_identity(ecosystem, &pin).as_deref(),
                want,
                "{label}"
            );
        }
    }

    #[test]
    fn a_git_source_keeps_its_url_and_commit() {
        let cases = [
            (
                "git+https://github.com/u/r?branch=main#abc123",
                Some(git("https://github.com/u/r", "abc123")),
            ),
            (
                "git+ssh://git@github.com/u/r.git#abc123",
                Some(git("ssh://git@github.com/u/r.git", "abc123")),
            ),
            (
                "https://github.com/u/r.git#commit=abc123",
                Some(git("https://github.com/u/r.git", "abc123")),
            ),
            ("git+https://github.com/u/r", None),
        ];
        for (text, want) in cases {
            assert_eq!(git_at_commit(text), want, "{text}");
        }
    }

    /// One pin of one lock: the source and the checksums its reader keeps.
    struct Case {
        lock: &'static str,
        graph: LockGraph,
        package: &'static str,
        version: &'static str,
        source: LockSource,
        checksums: &'static [&'static str],
    }

    fn pin<'a>(graph: &'a LockGraph, package: &str, version: &str) -> Option<&'a LockedDep> {
        graph
            .packages
            .iter()
            .find(|p| p.package == package && p.version == version)
    }

    macro_rules! fixture {
        ($path:literal) => {
            include_str!(concat!("../tests/fixtures/lockfiles/", $path))
        };
    }

    #[test]
    fn every_reader_keeps_each_pins_source_and_checksum() {
        let go = |text: &str| LockGraph {
            packages: GoManifestParser.parse_lock(text).unwrap(),
            ..LockGraph::default()
        };
        let cargo = CargoManifestParser
            .parse_lock_graph(fixture!("cargo/lock.toml"))
            .unwrap();
        let cargo_sources = CargoManifestParser
            .parse_lock_graph(fixture!("cargo-sources/lock.toml"))
            .unwrap();
        let npm = NpmManifestParser
            .parse_lock_graph(fixture!("npm/package-lock.json"))
            .unwrap();
        let pnpm = PnpmManifestParser
            .parse_lock_graph(fixture!("pnpm-deprecated/lock.yaml"))
            .unwrap();
        let pnpm_sources = PnpmManifestParser
            .parse_lock_graph(fixture!("pnpm-sources/lock.yaml"))
            .unwrap();
        let bun = BunManifestParser
            .parse_lock_graph(fixture!("bun/bun.lock"))
            .unwrap();
        let yarn_v1 = YarnManifestParser
            .parse_lock_graph(fixture!("yarn-v1/yarn.lock"))
            .unwrap();
        let yarn_alias_v1 = YarnManifestParser
            .parse_lock_graph(fixture!("yarn-alias-v1/yarn.lock"))
            .unwrap();
        let yarn_berry = YarnManifestParser
            .parse_lock_graph(fixture!("yarn-berry/yarn.lock"))
            .unwrap();
        let poetry = PoetryManifestParser
            .parse_lock_graph(fixture!("poetry/poetry.lock"))
            .unwrap();
        let uv = UvManifestParser
            .parse_lock_graph(fixture!("uv/uv.lock"))
            .unwrap();
        let pdm = PdmManifestParser
            .parse_lock_graph(fixture!("pdm/pdm.lock"))
            .unwrap();
        let pipenv = PipenvManifestParser
            .parse_lock_graph(fixture!("pipenv/Pipfile.lock"))
            .unwrap();
        let go_sum = go(fixture!("go/go.sum"));

        const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
        const PNPM_GIT: &str =
            "git+https://github.com/someone/forked.git#0123456789abcdef0123456789abcdef01234567";
        let cases = [
            Case {
                lock: "cargo",
                graph: cargo.clone(),
                package: "aead",
                version: "0.5.2",
                source: named("crates.io"),
                checksums: &["d122413f284cf2d62fb1b7db97e02edb8cda96d769b16e443a4f6195e35662b0"],
            },
            Case {
                lock: "cargo sparse",
                graph: cargo_sources.clone(),
                package: "serde",
                version: "1.0.228",
                source: named("crates.io"),
                checksums: &["9a8e94ea7f378bd32cbbd37198a4a91436180c5bb472411e48b5ec2e2124ae9e"],
            },
            Case {
                lock: "cargo private registry",
                graph: cargo_sources.clone(),
                package: "inhouse",
                version: "0.3.0",
                source: named("cargo.corp.example"),
                checksums: &[],
            },
            Case {
                lock: "cargo git",
                graph: cargo_sources.clone(),
                package: "forked",
                version: "0.1.0",
                source: git("https://github.com/someone/forked", SHA),
                checksums: &[],
            },
            Case {
                lock: "cargo path",
                graph: cargo_sources.clone(),
                package: "app",
                version: "0.1.0",
                source: LockSource::Path(None),
                checksums: &[],
            },
            Case {
                lock: "go.sum",
                graph: go_sum.clone(),
                package: "github.com/google/go-cmp",
                version: "v0.6.0",
                source: LockSource::ASSUMED,
                checksums: &["h1:ofyhxvXcZhMsU5ulbFiLKl/XBFqE1GSq7atu8tAmTRI="],
            },
            Case {
                lock: "npm registry",
                graph: npm.clone(),
                package: "left-pad",
                version: "1.3.0",
                source: named("npmjs.org"),
                checksums: &["sha512-left-pad"],
            },
            Case {
                lock: "npm private registry",
                graph: npm.clone(),
                package: "@corp/tool",
                version: "2.0.0",
                source: named("npm.corp.example"),
                checksums: &["sha512-corp"],
            },
            Case {
                lock: "npm git",
                graph: npm.clone(),
                package: "forked",
                version: "1.0.0",
                source: git("ssh://git@github.com/someone/forked.git", SHA),
                checksums: &[],
            },
            Case {
                lock: "npm file",
                graph: npm.clone(),
                package: "vendored",
                version: "0.1.0",
                source: path("vendor/vendored-0.1.0.tgz"),
                checksums: &["sha512-vendored"],
            },
            Case {
                lock: "npm remote tarball",
                graph: npm.clone(),
                package: "tarred",
                version: "1.0.0",
                source: LockSource::Other("https://example.com/tarred.tgz".to_owned()),
                checksums: &[],
            },
            Case {
                lock: "npm workspace",
                graph: npm.clone(),
                package: "lib",
                version: "0.2.0",
                source: path("packages/lib"),
                checksums: &[],
            },
            Case {
                lock: "npm root",
                graph: npm.clone(),
                package: "app",
                version: "1.0.0",
                source: path("."),
                checksums: &[],
            },
            Case {
                lock: "pnpm",
                graph: pnpm.clone(),
                package: "glob",
                version: "7.2.3",
                source: LockSource::ASSUMED,
                checksums: &["sha512-glob"],
            },
            Case {
                lock: "pnpm git",
                graph: pnpm_sources.clone(),
                package: "forked",
                version: PNPM_GIT,
                source: git("https://github.com/someone/forked.git", SHA),
                checksums: &[],
            },
            Case {
                lock: "pnpm directory",
                graph: pnpm_sources.clone(),
                package: "local",
                version: "file:../local",
                source: path("../local"),
                checksums: &[],
            },
            Case {
                lock: "pnpm private registry",
                graph: pnpm_sources.clone(),
                package: "@corp/tool",
                version: "2.0.0",
                source: named("npm.corp.example"),
                checksums: &["sha512-corp"],
            },
            Case {
                lock: "bun registry",
                graph: bun.clone(),
                package: "react",
                version: "18.3.1",
                source: LockSource::ASSUMED,
                checksums: &[
                    "sha512-wS+hAgJShR0KhEvPJArfuPVN1+Hz1t0Y6n5jLrGQbkb4urgPE/0Rve+1kMB1v/oWgHgm4WIcV+i7F2pTVj+2iQ==",
                ],
            },
            Case {
                lock: "bun workspace",
                graph: bun.clone(),
                package: "bun-types",
                version: "workspace:packages/bun-types",
                source: path("packages/bun-types"),
                checksums: &[],
            },
            Case {
                lock: "yarn v1",
                graph: yarn_v1.clone(),
                package: "ansi-styles",
                version: "3.2.1",
                source: named("npmjs.org"),
                checksums: &[
                    "sha512-VT0ZI6kZRdTh8YyJw3SMbYm/u+NqfsAxEpWO0Pf9sq8/e94WxxOpPKx9FR1FlyCtOVDNOQ+8ntlqFxiRc+r5qA==",
                ],
            },
            Case {
                lock: "yarn v1 no integrity",
                graph: yarn_alias_v1.clone(),
                package: "string-width",
                version: "4.2.3",
                source: named("npmjs.org"),
                checksums: &[],
            },
            Case {
                lock: "yarn berry",
                graph: yarn_berry.clone(),
                package: "ansi-styles",
                version: "3.2.1",
                source: LockSource::ASSUMED,
                checksums: &[
                    "10c0/ece5a8ef069fcc5298f67e3f4771a663129abd174ea2dfa87923a2be2abf6cd367ef72ac87942da00ce85bd1d651d4cd8595aebdb1b385889b89b205860e977b",
                ],
            },
            Case {
                lock: "poetry",
                graph: poetry.clone(),
                package: "click",
                version: "8.1.7",
                source: LockSource::ASSUMED,
                checksums: &[
                    "sha256:ae74fb96c20a0277a1d615f1e4d73c8414f5a98db8b799a7931d1582f3390c28",
                    "sha256:ca9853ad459e787e2192211578cc907e7594e294c7ccc834310722b41b9ca6de",
                ],
            },
            Case {
                lock: "uv registry",
                graph: uv.clone(),
                package: "idna",
                version: "3.10",
                source: named("pypi.org"),
                checksums: &["sha256:sdist-idna", "sha256:wheel-idna"],
            },
            Case {
                lock: "uv git",
                graph: uv.clone(),
                package: "forked",
                version: "0.1.0",
                source: git("https://github.com/someone/forked", SHA),
                checksums: &[],
            },
            Case {
                lock: "uv path",
                graph: uv.clone(),
                package: "local",
                version: "0.2.0",
                source: path("../local"),
                checksums: &[],
            },
            Case {
                lock: "uv root",
                graph: uv.clone(),
                package: "app",
                version: "1.0.0",
                source: path("."),
                checksums: &[],
            },
            Case {
                lock: "pdm registry",
                graph: pdm.clone(),
                package: "idna",
                version: "3.10",
                source: LockSource::ASSUMED,
                checksums: &["sha256:sdist-idna", "sha256:wheel-idna"],
            },
            Case {
                lock: "pdm git",
                graph: pdm.clone(),
                package: "forked",
                version: "0.1.0",
                source: git("https://github.com/someone/forked.git", SHA),
                checksums: &[],
            },
            Case {
                lock: "pdm path",
                graph: pdm.clone(),
                package: "local",
                version: "0.2.0",
                source: path("../local"),
                checksums: &[],
            },
            Case {
                lock: "pipenv named index",
                graph: pipenv.clone(),
                package: "filelock",
                version: "4.2.4",
                source: named("pypi.org"),
                checksums: &[
                    "sha256:301241438c57936ef93f4243a94f2559022268bfcf9b375a9a72eb0f8db8358e",
                    "sha256:c6d8663535e1650ee430507b4ffbac7b464dd64b7647ea0112a9f406499d163d",
                ],
            },
            Case {
                lock: "pipenv no index",
                graph: pipenv.clone(),
                package: "distlib",
                version: "0.4.4",
                source: LockSource::ASSUMED,
                checksums: &[
                    "sha256:ca4175b4ac7f71223cc30ed7248c45d2b38c2439d8ee6e498ab67ed63cf3508d",
                    "sha256:cf09d55b1e85a89576b036aeb71550bfd68320f3f21761ca329eadadad918638",
                ],
            },
        ];
        let mut failures = Vec::new();
        for case in &cases {
            let Some(found) = pin(&case.graph, case.package, case.version) else {
                failures.push(format!(
                    "{}: {}@{} is not pinned",
                    case.lock, case.package, case.version
                ));
                continue;
            };
            let checksums: Vec<String> = case.checksums.iter().map(|c| (*c).to_owned()).collect();
            if found.source != case.source || found.checksums != checksums {
                failures.push(format!(
                    "{}: {}@{} has {:?} {:?}, want {:?} {:?}",
                    case.lock,
                    case.package,
                    case.version,
                    found.source,
                    found.checksums,
                    case.source,
                    checksums
                ));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// One pair locked twice keeps one pin, with the source read first.
    #[test]
    fn a_pair_locked_twice_keeps_one_pin_with_the_first_source() {
        let lock = format!(
            "version = 4\n\n[[package]]\nname = \"dup\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n[[package]]\nname = \"dup\"\nversion = \"1.0.0\"\nsource = \"git+https://github.com/u/dup#{}\"\n",
            "abc"
        );
        let graph = CargoManifestParser.parse_lock_graph(&lock).unwrap();
        assert_eq!(graph.packages.len(), 1);
        assert_eq!(graph.packages[0].source, named("crates.io"));
        let listed = CargoManifestParser.parse_lock(&lock).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].source, named("crates.io"));
    }
}
