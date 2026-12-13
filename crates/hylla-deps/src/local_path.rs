//! Resolve a dependency file against the project's locked packages, without file I/O.

use std::path::{Path, PathBuf};

use crate::LockedDep;

/// The exact source and the file relative to the package root.
#[derive(Debug, Eq, PartialEq)]
pub struct PackageFile {
    /// Registry pin or repository at a commit.
    pub identity: String,
    /// Path within the package.
    pub path: PathBuf,
}

/// One installed Python distribution in the environment containing the file.
pub struct InstalledDistribution {
    /// Distribution name from the install record, not the Python import name.
    pub name: String,
    /// Installed distribution version.
    pub version: String,
    /// Recorded files relative to the environment's site-packages directory.
    pub files: Vec<PathBuf>,
}

/// Resolve a local file only when the layout and lock identify one source.
pub fn map_package_file(
    path: &Path,
    ecosystem: &str,
    lock: &[LockedDep],
    installed: &[InstalledDistribution],
) -> Option<PackageFile> {
    use std::path::Component;

    if path.components().any(|part| part == Component::ParentDir) {
        return None;
    }
    if ecosystem == "pypi" {
        let site = path
            .ancestors()
            .find(|dir| dir.ends_with("site-packages"))?;
        let relative = path.strip_prefix(site).ok()?;
        let mut parts = relative.iter();
        let first = parts.next()?.to_str()?;
        let (name, version) = if let Some(metadata) = first.strip_suffix(".dist-info") {
            parts.next()?;
            metadata.rsplit_once('-')?
        } else {
            // Check ownership before filtering on the lock: even an unlocked second owner makes the file ambiguous.
            let mut owners = installed
                .iter()
                .filter(|record| record.files.iter().any(|file| file == relative));
            let owner = owners.next()?;
            if owners.next().is_some() {
                return None;
            }
            (owner.name.as_str(), owner.version.as_str())
        };
        let name = crate::source::pep503_name(name);
        let mut pins = lock.iter().filter(|pin| {
            crate::source::pep503_name(&pin.package) == name && pin.version == version
        });
        let identity = crate::source::registry_identity(ecosystem, pins.next()?)?;
        if pins
            .any(|pin| crate::source::registry_identity(ecosystem, pin).as_ref() != Some(&identity))
        {
            return None;
        }
        return Some(PackageFile {
            identity,
            path: relative.to_owned(),
        });
    }
    if ecosystem == "go" {
        let root = path.ancestors().skip(1).find(|dir| {
            dir.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.contains('@'))
        })?;
        let mut identities = lock.iter().filter_map(|pin| {
            let mut key = String::new();
            for c in format!("{}@{}", pin.package, pin.version).chars() {
                if c.is_ascii_uppercase() {
                    key.push('!');
                }
                key.push(c.to_ascii_lowercase());
            }
            if !root.ends_with(key) {
                return None;
            }
            crate::source::registry_identity("go", pin)
        });
        let identity = identities.next()?;
        if identities.any(|other| other != identity) {
            return None;
        }
        return Some(PackageFile {
            identity,
            path: path.strip_prefix(root).ok()?.to_owned(),
        });
    }
    if ecosystem == "npm" {
        return node_modules_file(path, lock);
    }
    if ecosystem != "cargo" {
        return None;
    }
    for package_root in path.ancestors().skip(1) {
        let registry = package_root.parent()?;
        if registry.parent()?.ends_with("git/checkouts") {
            let (name, hash) = registry.file_name()?.to_str()?.rsplit_once('-')?;
            let revision = package_root.file_name()?.to_str()?;
            if hash.len() != 16
                || !hash.bytes().all(|c| c.is_ascii_hexdigit())
                || revision.len() < 7
                || !revision.bytes().all(|c| c.is_ascii_hexdigit())
            {
                return None;
            }
            let mut candidates = lock.iter().filter_map(|pin| {
                let crate::LockSource::Git { url, commit } = &pin.source else {
                    return None;
                };
                if !commit.starts_with(revision) {
                    return None;
                }
                let (scheme, address) = url.split_once("://")?;
                if !matches!(scheme, "https" | "http" | "ssh" | "git") {
                    return None;
                }
                let (authority, repo) = address.trim_end_matches('/').split_once('/')?;
                let host = authority.rsplit('@').next()?;
                let repo = repo.strip_suffix(".git").unwrap_or(repo);
                (!host.is_empty() && repo.rsplit('/').next() == Some(name))
                    .then(|| format!("{host}/{repo}@{commit}"))
            });
            let identity = candidates.next()?;
            if candidates.any(|other| other != identity) {
                return None;
            }
            return Some(PackageFile {
                identity,
                path: path.strip_prefix(package_root).ok()?.to_owned(),
            });
        }
        if !registry.parent()?.ends_with("registry/src") {
            continue;
        }
        let (host, hash) = registry.file_name()?.to_str()?.rsplit_once('-')?;
        if hash.len() != 16 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let mut matches = lock.iter().filter_map(|pin| {
            let identity = crate::source::registry_identity(ecosystem, pin)?;
            let upstream = identity.split_once('/')?.0;
            let same_registry =
                host == upstream || (host == "index.crates.io" && upstream == "crates.io");
            (same_registry
                && package_root.file_name()?.to_str()?
                    == format!("{}-{}", pin.package, pin.version))
            .then_some(identity)
        });
        let identity = matches.next()?;
        if matches.any(|other| other != identity) {
            return None;
        }
        return Some(PackageFile {
            identity,
            path: path.strip_prefix(package_root).ok()?.to_owned(),
        });
    }
    None
}

fn node_modules_file(path: &Path, lock: &[LockedDep]) -> Option<PackageFile> {
    let modules = path.ancestors().find(|dir| dir.ends_with("node_modules"))?;
    let mut parts = path.strip_prefix(modules).ok()?.iter();
    let first = parts.next()?.to_str()?;
    let package = if first.starts_with('@') {
        format!("{first}/{}", parts.next()?.to_str()?)
    } else {
        first.to_owned()
    };
    let relative = parts.as_path();
    if relative.as_os_str().is_empty() || package.starts_with('.') {
        return None;
    }
    let store = modules
        .parent()
        .filter(|p| p.parent().is_some_and(|dir| dir.ends_with(".pnpm")));
    let mut pins = lock.iter().filter(|pin| {
        pin.package == package
            && store.is_none_or(|dir| {
                let key = format!("{}@{}", package.replace('/', "+"), pin.version);
                dir.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.strip_prefix(&key).is_some_and(|tail| {
                            tail.is_empty() || tail.starts_with('_') || tail.starts_with('(')
                        })
                    })
            })
    });
    let first = pins.next()?;
    let identity = crate::source::registry_identity("npm", first)?;
    if pins.any(|pin| crate::source::registry_identity("npm", pin).as_ref() != Some(&identity)) {
        return None;
    }
    Some(PackageFile {
        identity,
        path: relative.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CargoManifestParser, ManifestParser};

    fn check_lock_candidates(
        file: &str,
        ecosystem: &str,
        pin: &LockedDep,
        other: LockedDep,
        identity: &str,
        relative: &str,
    ) {
        for (second, expected) in [(pin.clone(), true), (other, false)] {
            for pins in [[pin.clone(), second.clone()], [second.clone(), pin.clone()]] {
                assert_eq!(
                    map_package_file(Path::new(file), ecosystem, &pins, &[]),
                    expected.then(|| PackageFile {
                        identity: identity.into(),
                        path: relative.into()
                    }),
                    "{file}: {pins:?}"
                );
            }
        }
    }

    #[test]
    fn maps_cargo_git_checkout_file() {
        let pins = CargoManifestParser
            .parse_lock(
                r#"
[[package]]
name = "widget-core"
version = "1.0.0"
source = "git+https://example.org/team/widgets.git#abcd1234567890abcdef1234567890abcdef1234"
"#,
            )
            .unwrap();
        let mut other = pins[0].clone();
        if let crate::LockSource::Git { url, .. } = &mut other.source {
            *url = "https://elsewhere.example/team/widgets.git".into();
        }
        check_lock_candidates(
            "/cache/git/checkouts/widgets-0123456789abcdef/abcd123/core/src/lib.rs",
            "cargo",
            &pins[0],
            other,
            "example.org/team/widgets@abcd1234567890abcdef1234567890abcdef1234",
            "core/src/lib.rs",
        );
        for (file, expected) in [
            (
                "/cache/git/checkouts/widgets-0123456789abcdef/abcd12/core/src/lib.rs",
                false,
            ),
            (
                "/cache/git/checkouts/widgets-0123456789abcdef/abcd1234/core/src/lib.rs",
                true,
            ),
            (
                "/cache/git/checkouts/widgets-0123456789abcde/abcd123/core/src/lib.rs",
                false,
            ),
            (
                "/cache/git/checkouts/widgets-0123456789abcdez/abcd123/core/src/lib.rs",
                false,
            ),
            (
                "/cache/git/checkouts/widgets-0123456789abcdef/abcd123/core/src/lib.rs",
                true,
            ),
            (
                "/cache/git/checkouts/widgets-0123456789abcdef/1234567/core/src/lib.rs",
                false,
            ),
            (
                "/cache/git/checkouts/other-0123456789abcdef/abcd123/core/src/lib.rs",
                false,
            ),
        ] {
            assert_eq!(
                map_package_file(Path::new(file), "cargo", &pins, &[]),
                expected.then(|| PackageFile {
                    identity: "example.org/team/widgets@abcd1234567890abcdef1234567890abcdef1234"
                        .into(),
                    path: "core/src/lib.rs".into(),
                }),
                "{file}"
            );
        }
    }

    #[test]
    fn maps_python_source_only_with_one_locked_owner() {
        let pins = crate::PoetryManifestParser
            .parse_lock("[[package]]\nname = \"pillow\"\nversion = \"10.0\"\n")
            .unwrap();
        let record = |name: &str, version: &str, file: &str| InstalledDistribution {
            name: name.into(),
            version: version.into(),
            files: vec![file.into()],
        };
        let source = "PIL/Image.py";
        let pillow = || record("Pillow", "10.0", source);
        for (label, records, expected) in [
            ("one locked owner", vec![pillow()], true),
            ("no records", vec![], false),
            (
                "conflicting owner",
                vec![pillow(), record("other", "1", source)],
                false,
            ),
            (
                "wrong version",
                vec![record("Pillow", "9.0", source)],
                false,
            ),
            (
                "unlisted file",
                vec![record("Pillow", "10.0", "PIL/Other.py")],
                false,
            ),
        ] {
            assert_eq!(
                map_package_file(
                    Path::new("/env/site-packages/PIL/Image.py"),
                    "pypi",
                    &pins,
                    &records
                ),
                expected.then(|| PackageFile {
                    identity: "pypi.org/pillow@10.0".into(),
                    path: source.into()
                }),
                "{label}"
            );
        }
    }

    #[test]
    fn maps_python_distribution_files() {
        use crate::PoetryManifestParser;
        let pins = PoetryManifestParser
            .parse_lock("[[package]]\nname = \"sample-project\"\nversion = \"2.0\"\n")
            .unwrap();
        let mut other = pins[0].clone();
        other.source =
            crate::LockSource::Registry(crate::RegistryId::Named("private.example".into()));
        check_lock_candidates(
            "/venv/lib/python3.12/site-packages/sample_project-2.0.dist-info/METADATA",
            "pypi",
            &pins[0],
            other,
            "pypi.org/sample-project@2.0",
            "sample_project-2.0.dist-info/METADATA",
        );
        for (file, expected) in [
            (
                "/venv/lib/python3.12/site-packages/sample_project-2.0.dist-info/METADATA",
                true,
            ),
            (
                "/venv/lib/python3.12/site-packages/sample_project-1.0.dist-info/METADATA",
                false,
            ),
        ] {
            assert_eq!(
                map_package_file(Path::new(file), "pypi", &pins, &[]),
                expected.then(|| PackageFile {
                    identity: "pypi.org/sample-project@2.0".into(),
                    path: "sample_project-2.0.dist-info/METADATA".into(),
                }),
                "{file}"
            );
        }
    }

    #[test]
    fn maps_go_module_cache_file() {
        use crate::GoManifestParser;
        let pins = GoManifestParser
            .parse_lock("github.com/BurntSushi/toml v1.4.0 h1:abc\n")
            .unwrap();
        let other = GoManifestParser
            .parse_lock("cache.example/github.com/BurntSushi/toml v1.4.0 h1:def\n")
            .unwrap()
            .remove(0);
        check_lock_candidates(
            "/custom-cache/cache.example/github.com/!burnt!sushi/toml@v1.4.0/internal/parser.go",
            "go",
            &pins[0],
            other,
            "go/github.com/BurntSushi/toml@v1.4.0",
            "internal/parser.go",
        );
        for (file, expected) in [
            (
                "/custom-cache/github.com/!burnt!sushi/toml@v1.4.0/internal/parser.go",
                true,
            ),
            (
                "/custom-cache/github.com/!burnt!sushi/toml@v1.3.0/internal/parser.go",
                false,
            ),
            (
                "/custom-cache/example.com/!burnt!sushi/toml@v1.4.0/internal/parser.go",
                false,
            ),
        ] {
            assert_eq!(
                map_package_file(Path::new(file), "go", &pins, &[]),
                expected.then(|| PackageFile {
                    identity: "go/github.com/BurntSushi/toml@v1.4.0".into(),
                    path: "internal/parser.go".into(),
                }),
                "{file}"
            );
        }
    }

    #[test]
    fn maps_node_modules_files() {
        use crate::NpmManifestParser;
        let pins = NpmManifestParser.parse_lock(r#"{"lockfileVersion":3,"packages":{"node_modules/@scope/widget":{"version":"2.1.0","resolved":"https://registry.npmjs.org/@scope/widget/-/widget-2.1.0.tgz"}}}"#).unwrap();
        let mut other = pins[0].clone();
        other.version = "2.2.0".into();
        check_lock_candidates(
            "/project/node_modules/@scope/widget/dist/index.js",
            "npm",
            &pins[0],
            other,
            "npmjs.org/@scope/widget@2.1.0",
            "dist/index.js",
        );
        for (file, expected) in [
            ("/project/node_modules/@scope/widget", false),
            (
                "/project/node_modules/.pnpm/@scope+widget@2.1.0_peer@1/node_modules/@scope/widget/dist/index.js",
                true,
            ),
            (
                "/project/node_modules/.pnpm/@scope+widget@2.1.0(peer@1)/node_modules/@scope/widget/dist/index.js",
                true,
            ),
            ("/project/node_modules/@scope/widget/dist/index.js", true),
            (
                "/project/node_modules/.pnpm/@scope+widget@2.1.0/node_modules/@scope/widget/dist/index.js",
                true,
            ),
            (
                "/project/node_modules/.pnpm/@scope+widget@1.0.0/node_modules/@scope/widget/dist/index.js",
                false,
            ),
            ("/project/node_modules/absent/dist/index.js", false),
            ("/project/@scope/widget/dist/index.js", false),
        ] {
            assert_eq!(
                map_package_file(Path::new(file), "npm", &pins, &[]),
                expected.then(|| PackageFile {
                    identity: "npmjs.org/@scope/widget@2.1.0".into(),
                    path: "dist/index.js".into(),
                }),
                "{file}"
            );
        }
    }

    #[test]
    fn maps_cargo_registry_file() {
        let pins = CargoManifestParser
            .parse_lock(
                r#"
[[package]]
name = "serde"
version = "1.0.228"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#,
            )
            .unwrap();
        let pin = &pins[0];
        for (dir, package, copies, matches) in [
            ("index.crates.io-1949cf8c6b5b557f", "serde-1.0.228", 1, true),
            ("crates.io-1949cf8c6b5b557f", "serde-1.0.228", 2, true),
            ("other.example-1949cf8c6b5b557f", "serde-1.0.228", 1, false),
            (
                "index.crates.io-1949cf8c6b5b557f",
                "serde-1.0.227",
                1,
                false,
            ),
            ("index.crates.io-1949cf8c6b5b557", "serde-1.0.228", 1, false),
            (
                "index.crates.io-1949cf8c6b5b557z",
                "serde-1.0.228",
                1,
                false,
            ),
        ] {
            let file = format!("/cache/registry/src/{dir}/{package}/src/lib.rs");
            assert_eq!(
                map_package_file(Path::new(&file), "cargo", &vec![pin.clone(); copies], &[]),
                matches.then(|| PackageFile {
                    identity: "crates.io/serde@1.0.228".into(),
                    path: "src/lib.rs".into()
                }),
                "{file}"
            );
        }
    }
}
