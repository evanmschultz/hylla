//! Whether a change only moves the shared version, so a round runs only the tests of the code that
//! reads it.
//!
//! A bump moves the version of our own packages and nothing else: `[workspace.package] version`
//! in the root manifest, the `=<version>` requirements of path dependencies between our crates,
//! each lock's entries for our path packages, and the version field of the JSON files that carry
//! the shared version ([`SHARED_VERSION_JSON`]). The proof parses the old and the new file and
//! compares what they say, never their text lines: any other difference, in any file, or a file of
//! another kind, is a reason the change is not a bump alone. Then `ci-job changed` selects as it
//! would for any change. When it holds, `ci-job changed` runs the first steps (format and locked
//! reads), `deps-security`, the `build` job and the tests of the packages that compile the version
//! in, and no clippy or doc (`version_only_partition` in `xtask/src/ci_job.rs`).
//!
//! Only the packages that compile the version in (`version_readers` in `xtask/src/ci_job.rs`)
//! inherit the shared version. Every other member keeps its own fixed version, which no bump
//! moves: Cargo builds a package again when its version or a dependency's version changes, so a
//! bump rebuilds only the readers and the packages that depend on them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::Result;

use crate::ci_job;

/// The JSON files that carry the shared version in a top-level `version` field. The phone app's
/// files carry its own version, which moves only when it is built and uploaded, so a change to
/// them is not a shared bump.
pub const SHARED_VERSION_JSON: [&str; 2] = ["app/package.json", "app/src-tauri/tauri.conf.json"];

pub(crate) const ROOT_MANIFEST: &str = "Cargo.toml";

/// The desktop app's Tauri crate: outside the workspace, yet it carries the shared version in
/// its manifest and its own lock. The phone's Tauri crates carry the phone's version.
pub(crate) const APP_SHELL: &str = "app/src-tauri";

/// The locks whose entries for our path packages carry the shared version.
pub(crate) const LOCKS: [&str; 2] = ["Cargo.lock", "app/src-tauri/Cargo.lock"];

/// One changed file's text at the base and at the head, or why it cannot be read.
pub type Sides = Result<(String, String), String>;

/// A change that moves the shared version alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bump {
    pub from: String,
    pub to: String,
}

/// [`prove`] for the change since `base` in the checkout at `root`: each file at `base`
/// against the working tree. `Err` says why the change is not a bump alone.
pub fn prove_since(root: &Path, base: &str, changed: &[String]) -> Result<Bump, String> {
    let own = own_version_packages(root)?;
    prove(changed, &own, &|path: &str| {
        let old = ci_job::git(root, &["show", &format!("{base}:{path}")])
            .map_err(|e| format!("{path}: {e:#}"))?
            .ok_or_else(|| format!("{path} is absent at the base"))?;
        let new = std::fs::read_to_string(root.join(path))
            .map_err(|e| format!("{path} cannot be read in the tree: {e}"))?;
        Ok((old, new))
    })
}

/// The names of the packages that write their own `version` and so do not inherit the shared
/// one, read from the manifests in the tree at `root`: workspace members, and the desktop app's
/// Tauri crate, whose lock entry is a path package too.
pub(crate) fn own_version_packages(root: &Path) -> Result<BTreeSet<String>, String> {
    let mut own: BTreeSet<String> = member_packages(root)?
        .into_iter()
        .filter(|m| m.version == Versioned::Own)
        .map(|m| m.name)
        .collect();
    let shell = format!("{APP_SHELL}/Cargo.toml");
    if let Ok(text) = std::fs::read_to_string(root.join(&shell))
        && let Some(member) = package_of(shell, &text)?
        && member.version == Versioned::Own
    {
        own.insert(member.name);
    }
    Ok(own)
}

/// How a package's `[package] version` is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Versioned {
    /// A version of its own, which the shared version never moves.
    Own,
    /// `version.workspace = true`: the shared version.
    Shared,
    /// No version at all.
    Unset,
}

/// One package as its manifest declares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Member {
    /// The manifest's path from the root, as a change names it.
    pub(crate) manifest: String,
    pub(crate) name: String,
    pub(crate) version: Versioned,
}

/// The packages of the workspace members in the tree at `root`, by manifest path. A member folder
/// matched by a glob that has no manifest, or a manifest with no named package, is passed over.
/// An unreadable manifest stops the scan: it may contain a pin that must move.
pub(crate) fn member_packages(root: &Path) -> Result<Vec<Member>, String> {
    let text = std::fs::read_to_string(root.join(ROOT_MANIFEST))
        .map_err(|e| format!("the root {ROOT_MANIFEST} cannot be read in the tree: {e}"))?;
    let mut manifests = Vec::new();
    for member in members(&text)? {
        // Cargo takes `crates/a/` and `./crates/a` for `crates/a`, and a member listed twice or
        // under a glob too; each manifest must come once, or a caller edits one file twice.
        let member = member.trim_end_matches('/');
        let member = member.strip_prefix("./").unwrap_or(member);
        match member.strip_suffix("/*") {
            Some(parent) => {
                let entries = std::fs::read_dir(root.join(parent))
                    .map_err(|e| format!("{parent} cannot be listed: {e}"))?;
                for entry in entries {
                    let entry = entry.map_err(|e| format!("{parent} cannot be listed: {e}"))?;
                    let manifest = format!(
                        "{parent}/{}/Cargo.toml",
                        entry.file_name().to_string_lossy()
                    );
                    match std::fs::symlink_metadata(root.join(&manifest)) {
                        Ok(_) => manifests.push(manifest),
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                            ) => {}
                        Err(e) => return Err(format!("{manifest} cannot be inspected: {e}")),
                    }
                }
            }
            None => manifests.push(format!("{member}/Cargo.toml")),
        }
    }
    manifests.sort();
    manifests.dedup();
    let mut out = Vec::new();
    for manifest in manifests {
        let text = std::fs::read_to_string(root.join(&manifest))
            .map_err(|e| format!("{manifest} cannot be read: {e}"))?;
        out.extend(package_of(manifest, &text)?);
    }
    Ok(out)
}

/// The package the manifest `text` at `manifest` declares, if it names one.
fn package_of(manifest: String, text: &str) -> Result<Option<Member>, String> {
    let doc = toml_table(text, &format!("the manifest {manifest}"))?;
    let package = doc.get("package").and_then(|p| p.as_table());
    let Some(name) = package.and_then(|p| p.get("name")).and_then(|n| n.as_str()) else {
        return Ok(None);
    };
    let version = match package.and_then(|p| p.get("version")) {
        Some(v) if v.is_str() => Versioned::Own,
        Some(v) if v.get("workspace").and_then(|w| w.as_bool()) == Some(true) => Versioned::Shared,
        _ => Versioned::Unset,
    };
    Ok(Some(Member {
        manifest,
        name: name.to_owned(),
        version,
    }))
}

/// Whether the change of `changed` paths, each read as `(old, new)` by `read`, moves the
/// shared version and nothing else. `own` names the packages that write their own version, the
/// members' and the desktop app's Tauri crate's: neither their manifest's `[package] version` nor
/// their lock entries move with it. `Err` names the first thing that is not a bump.
pub fn prove(
    changed: &[String],
    own: &BTreeSet<String>,
    read: &dyn Fn(&str) -> Sides,
) -> Result<Bump, String> {
    if !changed.iter().any(|p| p == ROOT_MANIFEST) {
        return Err(format!(
            "the root {ROOT_MANIFEST} is not in the change, so no shared version moved"
        ));
    }
    let (old, new) = read(ROOT_MANIFEST)?;
    let version = |text: &str, which: &str| -> Result<String, String> {
        let doc = toml_table(text, &format!("the {which} root {ROOT_MANIFEST}"))?;
        doc.get("workspace")
            .and_then(|w| w.get("package"))
            .and_then(|p| p.get("version"))
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .ok_or_else(|| {
                format!("the {which} root {ROOT_MANIFEST} has no [workspace.package] version")
            })
    };
    let bump = Bump {
        from: version(&old, "base")?,
        to: version(&new, "head")?,
    };
    if bump.from == bump.to {
        return Err(format!(
            "the shared version stays {}, so this is no bump",
            bump.from
        ));
    }
    let members = members(&new)?;
    for path in changed {
        let (old, new) = read(path)?;
        let judged = if path == ROOT_MANIFEST
            || *path == format!("{APP_SHELL}/Cargo.toml")
            || members.iter().any(|m| member_manifest(m, path))
        {
            manifest(&old, &new, &bump, own)
        } else if LOCKS.contains(&path.as_str()) {
            lock(&old, &new, &bump, own)
        } else if SHARED_VERSION_JSON.contains(&path.as_str()) {
            json(&old, &new, &bump)
        } else {
            Err("it is no manifest, lock or file of the shared version".to_owned())
        };
        judged.map_err(|why| format!("{path}: {why}"))?;
    }
    if let Some(left) = SHARED_VERSION_JSON
        .iter()
        .find(|p| !changed.iter().any(|c| c == *p))
    {
        return Err(format!(
            "{left} is not in the change, so the app's version would stay {}",
            bump.from
        ));
    }
    Ok(bump)
}

/// The `[workspace] members` of the root manifest `text`.
fn members(text: &str) -> Result<Vec<String>, String> {
    let doc = toml_table(text, &format!("the head root {ROOT_MANIFEST}"))?;
    doc.get("workspace")
        .and_then(|w| w.get("members"))
        .and_then(|m| m.as_array())
        .ok_or_else(|| format!("the head root {ROOT_MANIFEST} has no [workspace] members"))?
        .iter()
        .map(|m| {
            m.as_str().map(str::to_owned).ok_or_else(|| {
                format!("the head root {ROOT_MANIFEST} has a member that is no string")
            })
        })
        .collect()
}

/// Whether `path` is the manifest of a member that `member` names: a folder, or a folder of
/// folders when it ends in `/*`. Any other glob names nothing here, so its manifest is no bump.
fn member_manifest(member: &str, path: &str) -> bool {
    let Some(dir) = path.strip_suffix("/Cargo.toml") else {
        return false;
    };
    match member.strip_suffix("/*") {
        Some(parent) => dir
            .strip_prefix(parent)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|name| !name.is_empty() && !name.contains('/')),
        None => !member.contains(['*', '?', '[']) && dir == member,
    }
}

pub(crate) fn toml_table(text: &str, what: &str) -> Result<toml::Table, String> {
    text.parse::<toml::Table>()
        .map_err(|e| format!("{what} does not parse: {e}"))
}

/// A version requirement that pins `version` exactly, as our path dependencies write it.
pub(crate) fn pins(requirement: &str, version: &str) -> bool {
    requirement == version || requirement.strip_prefix('=') == Some(version)
}

/// Sets `new[key]` back to `old[key]` when that is the shared version moving: `old` names
/// `from` and `new` names `to` in the same form.
fn restore(new: &mut toml::Table, old: &toml::Table, key: &str, bump: &Bump) {
    let (Some(o), Some(n)) = (
        old.get(key).and_then(|v| v.as_str()),
        new.get(key).and_then(|v| v.as_str()),
    ) else {
        return;
    };
    if pins(o, &bump.from) && n == o.replacen(&bump.from, &bump.to, 1) {
        new.insert(key.to_owned(), toml::Value::String(o.to_owned()));
    }
}

/// Every dependency table of a manifest, as a path of keys: the top level's, each target's, and
/// `[workspace.dependencies]`.
pub(crate) fn dependency_tables(doc: &toml::Table) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        out.push(vec![key.to_owned()]);
        for target in doc
            .get("target")
            .and_then(|t| t.as_table())
            .into_iter()
            .flat_map(|t| t.keys())
        {
            out.push(vec!["target".to_owned(), target.clone(), key.to_owned()]);
        }
    }
    out.push(vec!["workspace".to_owned(), "dependencies".to_owned()]);
    out
}

pub(crate) fn table_at<'a>(doc: &'a toml::Table, keys: &[String]) -> Option<&'a toml::Table> {
    keys.iter()
        .try_fold(doc, |t, k| t.get(k).and_then(|v| v.as_table()))
}

fn table_at_mut<'a>(doc: &'a mut toml::Table, keys: &[String]) -> Option<&'a mut toml::Table> {
    keys.iter()
        .try_fold(doc, |t, k| t.get_mut(k).and_then(|v| v.as_table_mut()))
}

/// A manifest may move only `[package] version`, `[workspace.package] version`, and the
/// `version` of a path dependency, each from the shared version to the new one. The `[package]
/// version` of an `own` package stays, as its lock entry does. Only the root's, a workspace
/// member's and the desktop app's Tauri crate's manifest are judged here.
fn manifest(old: &str, new: &str, bump: &Bump, own: &BTreeSet<String>) -> Result<(), String> {
    let old = toml_table(old, "the base manifest")?;
    let mut new = toml_table(new, "the head manifest")?;
    let own_package = table_at(&old, &["package".to_owned()])
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .is_some_and(|name| own.contains(name));
    for keys in [
        vec!["package".to_owned()],
        vec!["workspace".to_owned(), "package".to_owned()],
    ] {
        if keys == ["package"] && own_package {
            continue;
        }
        if let (Some(o), Some(n)) = (
            table_at(&old, &keys).cloned(),
            table_at_mut(&mut new, &keys),
        ) {
            restore(n, &o, "version", bump);
        }
    }
    for keys in dependency_tables(&old) {
        let (Some(o), Some(n)) = (
            table_at(&old, &keys).cloned(),
            table_at_mut(&mut new, &keys),
        ) else {
            continue;
        };
        for (name, spec) in n.iter_mut() {
            let (Some(n), Some(o)) = (spec.as_table_mut(), o.get(name).and_then(|s| s.as_table()))
            else {
                continue;
            };
            if n.contains_key("path") && o.contains_key("path") {
                restore(n, o, "version", bump);
            }
        }
    }
    if new != old {
        return Err(format!(
            "it changes {} beyond the shared version",
            first_difference(&old, &new)
        ));
    }
    Ok(())
}

/// The first top-level key whose value differs, as `[key]`.
fn first_difference(old: &toml::Table, new: &toml::Table) -> String {
    old.keys()
        .chain(new.keys())
        .find(|k| old.get(*k) != new.get(*k))
        .map_or_else(|| "nothing".to_owned(), |k| format!("[{k}]"))
}

/// A lock may move only the `version` of its path packages (no `source`), each from the shared
/// version to the new one; every path package at the shared version moves, except the `own` ones
/// that write their own version and stay as they are. Every other entry, and everything outside
/// the entries, stays the same.
fn lock(old: &str, new: &str, bump: &Bump, own: &BTreeSet<String>) -> Result<(), String> {
    let mut old = toml_table(old, "the base lock")?;
    let mut new = toml_table(new, "the head lock")?;
    let (old_pkgs, new_pkgs) = (packages(&mut old)?, packages(&mut new)?);
    if old != new {
        return Err(format!(
            "it changes {} outside its package entries",
            first_difference(&old, &new)
        ));
    }
    let (old_ours, old_theirs) = split(old_pkgs)?;
    let (new_ours, new_theirs) = split(new_pkgs)?;
    if old_theirs != new_theirs {
        let changed = old_theirs
            .keys()
            .chain(new_theirs.keys())
            .find(|k| old_theirs.get(*k) != new_theirs.get(*k))
            .map_or_else(String::new, |(n, v, _)| format!("{n} {v}"));
        return Err(format!(
            "it changes the entry of {changed}, which is no package of ours"
        ));
    }
    if old_ours.keys().ne(new_ours.keys()) {
        return Err("it adds or removes a path package".to_owned());
    }
    for (name, o) in &old_ours {
        let mut n = new_ours[name].clone();
        let was = o.get("version").and_then(|v| v.as_str()).unwrap_or("");
        if was == bump.from && !own.contains(name) {
            if n.get("version").and_then(|v| v.as_str()) != Some(bump.to.as_str()) {
                return Err(format!(
                    "{name} does not move from {} to {}",
                    bump.from, bump.to
                ));
            }
            n.insert("version".to_owned(), toml::Value::String(bump.from.clone()));
        }
        if n != *o {
            return Err(format!("it changes the entry of {name} beyond its version"));
        }
    }
    Ok(())
}

/// Takes the `[[package]]` entries out of a lock.
fn packages(doc: &mut toml::Table) -> Result<Vec<toml::Table>, String> {
    let Some(toml::Value::Array(entries)) = doc.remove("package") else {
        return Err("it has no [[package]] array".to_owned());
    };
    entries
        .into_iter()
        .map(|e| match e {
            toml::Value::Table(t) => Ok(t),
            _ => Err("a [[package]] entry is not a table".to_owned()),
        })
        .collect()
}

/// A registry or git entry's identity: name, version and source.
type Theirs = BTreeMap<(String, String, String), toml::Table>;

/// A lock's path packages by name, and every other entry by name, version and source.
fn split(entries: Vec<toml::Table>) -> Result<(BTreeMap<String, toml::Table>, Theirs), String> {
    let (mut ours, mut theirs) = (BTreeMap::new(), Theirs::new());
    for e in entries {
        let s = |k: &str| e.get(k).and_then(|v| v.as_str()).map(str::to_owned);
        let name = s("name").ok_or("an entry has no name")?;
        let twice = match s("source") {
            None => ours.insert(name.clone(), e).is_some(),
            Some(source) => {
                let version = s("version").ok_or_else(|| format!("{name} has no version"))?;
                theirs.insert((name.clone(), version, source), e).is_some()
            }
        };
        if twice {
            return Err(format!("it lists {name} twice"));
        }
    }
    Ok((ours, theirs))
}

/// A JSON file of the shared version may move only its top-level `version`. The phone's version
/// files are held to the same, with the phone's move as `bump`.
pub(crate) fn json(old: &str, new: &str, bump: &Bump) -> Result<(), String> {
    let parse =
        |text: &str, which: &str| -> Result<serde_json::Map<String, serde_json::Value>, String> {
            match serde_json::from_str(text) {
                Ok(serde_json::Value::Object(o)) => Ok(o),
                Ok(_) => Err(format!("the {which} file is no JSON object")),
                Err(e) => Err(format!("the {which} file does not parse: {e}")),
            }
        };
    let (mut old, mut new) = (parse(old, "base")?, parse(new, "head")?);
    let (was, now) = (old.remove("version"), new.remove("version"));
    if was.as_ref().and_then(|v| v.as_str()) != Some(bump.from.as_str())
        || now.as_ref().and_then(|v| v.as_str()) != Some(bump.to.as_str())
    {
        return Err(format!(
            "its version moves from {} to {}, not from {} to {}",
            was.unwrap_or_default(),
            now.unwrap_or_default(),
            bump.from,
            bump.to
        ));
    }
    if old != new {
        return Err("it changes more than its version".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three real bumps of the shared version, each one commit: 0.0.12 to 0.0.13 and on.
    const BUMPS: [(&str, &str, &str); 3] = [
        (
            "cb4e531c512c8b64c5cb6ff1ac32ca70f3c3613a",
            "0.0.12",
            "0.0.13",
        ),
        (
            "b556a29e9e46826af1d8793dae67bade5225e9cc",
            "0.0.13",
            "0.0.14",
        ),
        (
            "53f02c001be7b1347cb59cd93673b0257d324707",
            "0.0.14",
            "0.0.15",
        ),
    ];

    type Files = BTreeMap<String, (String, String)>;

    /// Each file `commit` changed, read before and after it.
    fn files_of(commit: &str) -> Files {
        let root = crate::workspace_root().expect("the test binary runs inside the workspace");
        let names = ci_job::git(
            &root,
            &["diff", "--name-only", &format!("{commit}^"), commit],
        )
        .unwrap()
        .expect("the bump commit is in this repository");
        let show = |rev: &str, path: &str| {
            ci_job::git(&root, &["show", &format!("{rev}:{path}")])
                .unwrap()
                .unwrap()
        };
        names
            .lines()
            .map(|path| {
                let old = show(&format!("{commit}^"), path);
                (path.to_owned(), (old, show(commit, path)))
            })
            .collect()
    }

    fn judge(files: &Files) -> Result<Bump, String> {
        judge_with(files, &BTreeSet::new())
    }

    fn judge_with(files: &Files, own: &BTreeSet<String>) -> Result<Bump, String> {
        let changed: Vec<String> = files.keys().cloned().collect();
        prove(&changed, own, &|path: &str| {
            files
                .get(path)
                .cloned()
                .ok_or_else(|| format!("{path} is not in the fixture"))
        })
    }

    /// The last bump with `path`'s new text edited by `edit`, which must change it.
    fn edited(path: &str, edit: impl Fn(&str) -> String) -> Files {
        let mut files = files_of(BUMPS[2].0);
        let (_, new) = files
            .get_mut(path)
            .unwrap_or_else(|| panic!("{path} is not in the bump"));
        let changed = edit(new);
        assert_ne!(changed, *new, "{path}: the anchor moved");
        *new = changed;
        files
    }

    #[test]
    fn each_real_bump_is_a_version_bump_alone() {
        for (commit, from, to) in BUMPS {
            let files = files_of(commit);
            assert!(files.len() > 3, "{commit}: {:?}", files.keys());
            assert_eq!(
                judge(&files),
                Ok(Bump {
                    from: from.to_owned(),
                    to: to.to_owned()
                }),
                "{commit}"
            );
        }
    }

    /// Each shape that is more than a bump is refused, and says where.
    #[test]
    fn anything_beside_the_shared_version_is_no_bump() {
        let cases: Vec<(&str, Files, &str)> = vec![
            (
                "a dependency's version sneaked into the root manifest",
                edited("Cargo.toml", |t| {
                    t.replacen("shlex = \"=2.0.1\"", "shlex = \"=2.0.2\"", 1)
                }),
                "Cargo.toml: it changes [workspace]",
            ),
            (
                "a lock checksum",
                edited("Cargo.lock", |t| {
                    let at = t.find("checksum = \"").unwrap() + "checksum = \"".len();
                    let mut out = t.to_owned();
                    out.replace_range(at..at + 4, "ffff");
                    out
                }),
                "Cargo.lock: it changes the entry of ",
            ),
            (
                "a new package",
                edited("Cargo.lock", |t| {
                    format!(
                        "{t}\n[[package]]\nname = \"zz-new\"\nversion = \"1.0.0\"\nsource = \
                         \"registry+https://github.com/rust-lang/crates.io-index\"\n"
                    )
                }),
                "Cargo.lock: it changes the entry of zz-new 1.0.0",
            ),
            (
                "a new path package",
                edited("Cargo.lock", |t| {
                    format!("{t}\n[[package]]\nname = \"zz-ours\"\nversion = \"0.0.15\"\n")
                }),
                "Cargo.lock: it adds or removes a path package",
            ),
            (
                "a path package's dependency list",
                edited("Cargo.lock", |t| {
                    t.replacen(
                        "name = \"hylla-model\"\nversion = \"0.0.15\"\ndependencies = [\n \"camino\",\n",
                        "name = \"hylla-model\"\nversion = \"0.0.15\"\ndependencies = [\n",
                        1,
                    )
                }),
                "Cargo.lock: it changes the entry of hylla-model beyond its version",
            ),
            (
                "a feature",
                edited("crates/hylla-ingest/Cargo.toml", |t| {
                    t.replacen(
                        "features = [\"revision\", \"status\", \"sha1\"]",
                        "features = [\"revision\", \"status\", \"sha1\", \"blocking-http-transport-reqwest\"]",
                        1,
                    )
                }),
                "crates/hylla-ingest/Cargo.toml: it changes [dependencies]",
            ),
            (
                "a path dependency at another version than the root's",
                edited("crates/hylla-concept/Cargo.toml", |t| {
                    t.replacen("\"=0.0.15\"", "\"=0.0.16\"", 1)
                }),
                "crates/hylla-concept/Cargo.toml: it changes [dependencies]",
            ),
            (
                "a lock entry at another version than the root's",
                edited("Cargo.lock", |t| {
                    t.replacen(
                        "name = \"hylla-model\"\nversion = \"0.0.15\"",
                        "name = \"hylla-model\"\nversion = \"0.0.16\"",
                        1,
                    )
                }),
                "Cargo.lock: hylla-model does not move from 0.0.14 to 0.0.15",
            ),
            (
                "a lock entry left at the old version",
                edited("Cargo.lock", |t| {
                    t.replacen(
                        "name = \"hylla-model\"\nversion = \"0.0.15\"",
                        "name = \"hylla-model\"\nversion = \"0.0.14\"",
                        1,
                    )
                }),
                "Cargo.lock: hylla-model does not move from 0.0.14 to 0.0.15",
            ),
            (
                "the app's version at another version than the root's",
                edited("app/package.json", |t| {
                    t.replacen("\"version\": \"0.0.15\"", "\"version\": \"0.0.16\"", 1)
                }),
                "app/package.json: its version moves from \"0.0.14\" to \"0.0.16\"",
            ),
            (
                "another field of a JSON file",
                edited("app/src-tauri/tauri.conf.json", |t| {
                    t.replacen(
                        "\"productName\": \"Hylla\"",
                        "\"productName\": \"Other\"",
                        1,
                    )
                }),
                "app/src-tauri/tauri.conf.json: it changes more than its version",
            ),
        ];
        for (what, files, want) in cases {
            let got = judge(&files).expect_err(what);
            assert!(got.starts_with(want), "{what}: {got}");
        }
    }

    /// Only the packages that compile the version in inherit the shared one, and each of them
    /// does: every other member writes its own fixed version, so a bump leaves its build, and the
    /// builds of the members below the readers, as they were.
    #[test]
    fn only_the_packages_that_read_the_version_inherit_it() {
        let root = crate::workspace_root().expect("the test binary runs inside the workspace");
        let readers = ci_job::version_readers(&root).unwrap();
        let members = member_packages(&root).unwrap();
        assert!(members.len() > 30, "{} members", members.len());
        let mut wrong = Vec::new();
        for member in &members {
            let dir = Path::new(&member.manifest).parent().unwrap();
            let reads = readers.iter().any(|r| Path::new(r).starts_with(dir));
            let expected = if reads {
                Versioned::Shared
            } else {
                Versioned::Own
            };
            if member.version != expected {
                wrong.push(format!(
                    "{} (reads the version: {reads}, expected {expected:?}, found {:?})",
                    member.name, member.version
                ));
            }
        }
        wrong.sort();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A bump from 0.0.1 to 0.0.2 with three members that write their own version `0.0.1`: the
    /// lock's entries of those stay, and only the members that inherit the shared version move.
    fn own_version_bump(inheriting_moves: bool) -> Files {
        let root = |v: &str| {
            format!(
                "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.package]\nversion = \"{v}\"\n"
            )
        };
        let lock = |a: &str| {
            let entry = |name: &str, v: &str| {
                format!("[[package]]\nname = \"{name}\"\nversion = \"{v}\"\n\n")
            };
            format!(
                "version = 4\n\n{}{}{}{}",
                entry("hylla-model", a),
                entry("hylla-recovery", "0.0.1"),
                entry("hylla-remote-link", "0.0.1"),
                entry("mapeq", "0.0.1"),
            )
        };
        let json = |v: &str| format!("{{\"version\": \"{v}\"}}");
        let pair = |a: String, b: String| (a, b);
        let moved = if inheriting_moves { "0.0.2" } else { "0.0.1" };
        BTreeMap::from([
            ("Cargo.toml".to_owned(), pair(root("0.0.1"), root("0.0.2"))),
            ("Cargo.lock".to_owned(), pair(lock("0.0.1"), lock(moved))),
            (
                "app/package.json".to_owned(),
                pair(json("0.0.1"), json("0.0.2")),
            ),
            (
                "app/src-tauri/tauri.conf.json".to_owned(),
                pair(json("0.0.1"), json("0.0.2")),
            ),
        ])
    }

    /// Members that write their own version do not move with the shared one; one that inherits
    /// it and stays behind is still refused.
    #[test]
    fn members_with_their_own_version_stay_while_inheriting_ones_move() {
        let own: BTreeSet<String> = ["hylla-recovery", "hylla-remote-link", "mapeq"]
            .map(str::to_owned)
            .into();
        let want = Bump {
            from: "0.0.1".to_owned(),
            to: "0.0.2".to_owned(),
        };
        assert_eq!(judge_with(&own_version_bump(true), &own), Ok(want));
        let got = judge_with(&own_version_bump(false), &own).unwrap_err();
        assert_eq!(
            got,
            "Cargo.lock: hylla-model does not move from 0.0.1 to 0.0.2"
        );
    }

    /// A package that writes its own version keeps it in its manifest too, as its lock entry does:
    /// a manifest that moves it is refused, whether it is a member or the desktop app's Tauri
    /// crate, and one that keeps it passes.
    #[test]
    fn an_own_version_moved_in_its_manifest_is_no_bump() {
        let own: BTreeSet<String> = ["hylla-recovery", "hylla-remote-link", "mapeq", "hylla-app"]
            .map(str::to_owned)
            .into();
        let manifest =
            |name: &str, v: &str| format!("[package]\nname = \"{name}\"\nversion = \"{v}\"\n");
        let cases = [
            (
                "the app shell moved",
                "app/src-tauri/Cargo.toml",
                "hylla-app",
                "0.0.2",
                false,
            ),
            (
                "a member moved",
                "crates/mapeq/Cargo.toml",
                "mapeq",
                "0.0.2",
                false,
            ),
            (
                "the app shell kept",
                "app/src-tauri/Cargo.toml",
                "hylla-app",
                "0.0.1",
                true,
            ),
        ];
        for (what, path, name, to, passes) in cases {
            let mut files = own_version_bump(true);
            files.insert(
                path.to_owned(),
                (manifest(name, "0.0.1"), manifest(name, to)),
            );
            let got = judge_with(&files, &own);
            if passes {
                assert!(got.is_ok(), "{what}: {got:?}");
            } else {
                assert_eq!(
                    got,
                    Err(format!(
                        "{path}: it changes [package] beyond the shared version"
                    )),
                    "{what}"
                );
            }
        }
    }

    /// A file outside the bump's own kinds, the phone's version files and a manifest of no
    /// workspace member among them, a change that leaves an app version file behind, or a change
    /// with no root manifest or an unmoved shared version, is no bump.
    #[test]
    fn a_file_outside_the_bump_or_no_moved_version_is_no_bump() {
        let mut files = files_of(BUMPS[2].0);
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        files.insert("src/lib.rs".to_owned(), pair("fn a() {}\n", "fn b() {}\n"));
        let got = judge(&files).unwrap_err();
        assert!(got.starts_with("src/lib.rs: it is no manifest"), "{got}");

        let mut files = files_of(BUMPS[2].0);
        files.insert(
            "mobile/package.json".to_owned(),
            pair("{\"version\": \"0.0.14\"}", "{\"version\": \"0.0.15\"}"),
        );
        let got = judge(&files).unwrap_err();
        assert!(
            got.starts_with("mobile/package.json: it is no manifest"),
            "{got}"
        );

        for (path, text) in [
            (
                "mobile/src-tauri/Cargo.toml",
                "[package]\nname = \"phone\"\nversion = \"0.0.14\"\n",
            ),
            (
                "crates/hylla-findings/fuzz/Cargo.toml",
                "[package]\nname = \"fuzz\"\nversion = \"0.0.14\"\n",
            ),
        ] {
            let mut files = files_of(BUMPS[2].0);
            files.insert(
                path.to_owned(),
                pair(text, &text.replace("0.0.14", "0.0.15")),
            );
            let got = judge(&files).unwrap_err();
            assert!(
                got.starts_with(&format!("{path}: it is no manifest")),
                "{got}"
            );
        }

        for left in SHARED_VERSION_JSON {
            let mut files = files_of(BUMPS[2].0);
            files.remove(left);
            let got = judge(&files).unwrap_err();
            assert_eq!(
                got,
                format!("{left} is not in the change, so the app's version would stay 0.0.14")
            );
        }

        let mut files = files_of(BUMPS[2].0);
        files.remove("Cargo.toml");
        assert!(
            judge(&files)
                .unwrap_err()
                .contains("root Cargo.toml is not in the change")
        );

        let mut files = files_of(BUMPS[2].0);
        let (old, new) = files.get_mut("Cargo.toml").unwrap();
        *new = old.clone();
        assert!(judge(&files).unwrap_err().contains("stays 0.0.14"));
    }
}
