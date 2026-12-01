//! What a change to the root `Cargo.lock` or `Cargo.toml` reaches.
//!
//! The lock IS the workspace's resolve graph: one entry per resolved package, each with the exact
//! list of packages it depends on, over every target and platform. Comparing the base's lock with
//! the head's names the nodes that changed; a workspace member is reached when its dependency
//! closure in the head's graph holds one of them. Reading the lock rather than `cargo metadata`
//! needs no checkout of the base and no download; `the_lock_graph_holds_every_edge_cargo_resolves`
//! holds the lock's edges to cargo's own resolve.
//!
//! The manifest narrows only inside `[workspace.dependencies]`: a changed entry reaches the
//! members that inherit it. Any other difference (`[profile]`, `[workspace.lints]`, members,
//! `[patch]`, `[workspace.package]`) reaches everything, and so does anything this cannot read.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use anyhow::{Context, Result, bail};

/// One resolved package: `(name, version, source)`; a path package has no source.
type Id = (String, String, Option<String>);

struct Entry {
    /// Everything but the identity, normalised, so two entries compare by what they resolve.
    body: String,
    deps: Vec<String>,
}

fn parse_lock(text: &str) -> Result<BTreeMap<Id, Entry>> {
    let doc: toml::Table = text.parse().context("parsing Cargo.lock")?;
    let pkgs = doc
        .get("package")
        .and_then(|p| p.as_array())
        .context("Cargo.lock has no [[package]] array")?;
    let mut out = BTreeMap::new();
    for p in pkgs {
        let t = p.as_table().context("a [[package]] entry is not a table")?;
        let s = |k: &str| t.get(k).and_then(|v| v.as_str()).map(str::to_owned);
        let name = s("name").context("a lock entry without a name")?;
        let version = s("version").with_context(|| format!("lock entry {name} has no version"))?;
        let mut deps: Vec<String> = t
            .get("dependencies")
            .and_then(|d| d.as_array())
            .into_iter()
            .flatten()
            .map(|d| d.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .with_context(|| format!("lock entry {name}: a dependency is not a string"))?;
        deps.sort();
        let mut rest = t.clone();
        rest.remove("dependencies");
        let body = format!("{rest}\n{}", deps.join("\n"));
        let id = (name, version, s("source"));
        if out.insert(id.clone(), Entry { body, deps }).is_some() {
            bail!("Cargo.lock lists {} {} twice", id.0, id.1);
        }
    }
    Ok(out)
}

/// The package a lock dependency string names: `name`, `name version` or
/// `name version (source)`, the shortest spelling that is unique in the lock.
fn resolve<'a>(lock: &'a BTreeMap<Id, Entry>, dep: &str) -> Result<&'a Id> {
    let (head, source) = match dep.split_once(" (") {
        Some((h, s)) => (h, Some(s.trim_end_matches(')'))),
        None => (dep, None),
    };
    let mut words = head.split(' ');
    let name = words.next().unwrap_or("");
    let version = words.next();
    let hits: Vec<&Id> = lock
        .keys()
        .filter(|(n, v, s)| {
            n == name
                && version.is_none_or(|w| v == w)
                && source.is_none_or(|w| s.as_deref() == Some(w))
        })
        .collect();
    match hits.as_slice() {
        [one] => Ok(one),
        [] => bail!("Cargo.lock names dependency `{dep}`, which no entry is"),
        _ => bail!(
            "Cargo.lock's dependency `{dep}` matches {} entries",
            hits.len()
        ),
    }
}

/// The path packages of `head` (workspace members and path dependencies) whose dependency
/// closure reaches a package that differs from `base`, by name. Errors when either lock cannot be
/// read: the caller then selects everything.
pub fn lock_reaches(base: &str, head: &str) -> Result<BTreeSet<String>> {
    let base = parse_lock(base).context("the base's Cargo.lock")?;
    let head = parse_lock(head).context("the head's Cargo.lock")?;
    let changed: BTreeSet<&Id> = head
        .iter()
        .filter(|(id, e)| base.get(*id).is_none_or(|b| b.body != e.body))
        .map(|(id, _)| id)
        .collect();
    let mut edges: BTreeMap<&Id, Vec<&Id>> = BTreeMap::new();
    for (id, e) in &head {
        let mut to = Vec::new();
        for d in &e.deps {
            to.push(resolve(&head, d)?);
        }
        edges.insert(id, to);
    }
    let mut out = BTreeSet::new();
    for id in head.keys().filter(|(_, _, s)| s.is_none()) {
        let mut seen: BTreeSet<&Id> = BTreeSet::from([id]);
        let mut queue = VecDeque::from([id]);
        while let Some(at) = queue.pop_front() {
            if changed.contains(at) {
                out.insert(id.0.clone());
                break;
            }
            for next in &edges[at] {
                if seen.insert(next) {
                    queue.push_back(next);
                }
            }
        }
    }
    Ok(out)
}

/// The workspace dependency names a member manifest inherits with `{ workspace = true }`, in any
/// dependency table, platform-specific ones included.
pub fn inherited(manifest: &str) -> Result<BTreeSet<String>> {
    let doc: toml::Table = manifest.parse().context("parsing a member Cargo.toml")?;
    let mut tables: Vec<&toml::Table> = vec![&doc];
    if let Some(targets) = doc.get("target").and_then(|t| t.as_table()) {
        tables.extend(targets.values().filter_map(|v| v.as_table()));
    }
    let mut out = BTreeSet::new();
    for t in tables {
        for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
            for (name, spec) in t.get(key).and_then(|d| d.as_table()).into_iter().flatten() {
                if spec.get("workspace").and_then(|w| w.as_bool()) == Some(true) {
                    out.insert(name.clone());
                }
            }
        }
    }
    Ok(out)
}

/// The `[workspace.dependencies]` keys that differ between the two root manifests. `Err` names
/// the first other difference, which reaches every package.
pub fn manifest_changed_deps(base: &str, head: &str) -> Result<BTreeSet<String>, String> {
    let parse = |which: &str, text: &str| -> Result<toml::Table, String> {
        text.parse::<toml::Table>()
            .map_err(|e| format!("the {which} root Cargo.toml does not parse: {e}"))
    };
    let (mut b, mut h) = (parse("base", base)?, parse("head", head)?);
    let take = |t: &mut toml::Table| -> toml::Table {
        t.get_mut("workspace")
            .and_then(|w| w.as_table_mut())
            .and_then(|w| w.remove("dependencies"))
            .and_then(|d| d.as_table().cloned())
            .unwrap_or_default()
    };
    let (bd, hd) = (take(&mut b), take(&mut h));
    if b != h {
        return Err(format!(
            "the root Cargo.toml changes {}, which reaches every package",
            first_difference(&b, &h, "")
        ));
    }
    Ok(bd
        .keys()
        .chain(hd.keys())
        .filter(|k| bd.get(*k) != hd.get(*k))
        .cloned()
        .collect())
}

/// The first table the two differ in, as `[key]`, one level deep inside `[workspace]`.
fn first_difference(b: &toml::Table, h: &toml::Table, prefix: &str) -> String {
    let keys: BTreeSet<&String> = b.keys().chain(h.keys()).collect();
    let Some(k) = keys.into_iter().find(|k| b.get(*k) != h.get(*k)) else {
        return format!("[{}]", prefix.trim_end_matches('.'));
    };
    match (
        b.get(k).and_then(|v| v.as_table()),
        h.get(k).and_then(|v| v.as_table()),
    ) {
        (Some(bt), Some(ht)) if prefix.is_empty() && k == "workspace" => {
            first_difference(bt, ht, "workspace.")
        }
        _ => format!("[{prefix}{k}]"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    fn root() -> PathBuf {
        crate::workspace_root().expect("the test binary runs inside the workspace")
    }

    fn real_lock() -> String {
        std::fs::read_to_string(root().join("Cargo.lock")).unwrap()
    }

    /// The real lock with one registry package's version string moved, as `cargo update -p`
    /// writes it: the entry's version and checksum change, and the dependency strings naming it
    /// stay bare because the name is still unique.
    fn bumped(lock: &str, name: &str) -> String {
        let at = lock
            .find(&format!("\nname = \"{name}\"\nversion = \""))
            .unwrap_or_else(|| panic!("{name} is not in the lock"));
        let vstart = lock[at..].find("version = \"").unwrap() + at + "version = \"".len();
        let vend = lock[vstart..].find('"').unwrap() + vstart;
        let mut out = lock.to_owned();
        out.replace_range(vstart..vend, &format!("{}-bumped", &lock[vstart..vend]));
        if let Some(c) = out[vend..].find("checksum = \"") {
            let cs = vend + c + "checksum = \"".len();
            out.replace_range(cs..cs + 4, "ffff");
        }
        out
    }

    /// Cargo's own resolve of the workspace for this host, read from one `cargo metadata` run: the
    /// oracle the lock walk is held to. It needs every package of the lock on disk, so on a cold
    /// cargo home it downloads them; only the test that holds the lock to it reads it.
    struct CargoResolve {
        doc: serde_json::Value,
    }

    impl CargoResolve {
        fn read() -> Self {
            let o = Command::new("cargo")
                .args(["metadata", "--format-version", "1", "--locked"])
                .current_dir(root())
                .output()
                .expect("cargo metadata runs");
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            Self {
                doc: serde_json::from_slice(&o.stdout).unwrap(),
            }
        }

        fn packages(&self) -> &Vec<serde_json::Value> {
            self.doc["packages"].as_array().unwrap()
        }

        fn nodes(&self) -> &Vec<serde_json::Value> {
            self.doc["resolve"]["nodes"].as_array().unwrap()
        }

        /// Workspace members whose own manifests reach `dep` through any path or registry edge.
        fn reaching(&self, dep: &str) -> BTreeSet<String> {
            let name_of: BTreeMap<&str, &str> = self
                .packages()
                .iter()
                .map(|p| (p["id"].as_str().unwrap(), p["name"].as_str().unwrap()))
                .collect();
            let deps_of: BTreeMap<&str, Vec<&str>> = self
                .nodes()
                .iter()
                .map(|n| {
                    (
                        n["id"].as_str().unwrap(),
                        n["dependencies"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|d| d.as_str().unwrap())
                            .collect(),
                    )
                })
                .collect();
            let mut out = BTreeSet::new();
            for m in self.doc["workspace_members"].as_array().unwrap() {
                let m = m.as_str().unwrap();
                let mut seen = BTreeSet::from([m]);
                let mut queue = VecDeque::from([m]);
                while let Some(at) = queue.pop_front() {
                    if name_of[at] == dep {
                        out.insert(name_of[m].to_owned());
                        break;
                    }
                    for &d in &deps_of[at] {
                        if seen.insert(d) {
                            queue.push_back(d);
                        }
                    }
                }
            }
            out
        }
    }

    /// The registry packages whose bump the tests below follow: each reaches some members and not
    /// others.
    const BUMPED: [&str; 3] = ["rusqlite", "xxhash-rust", "smol_str"];

    #[test]
    fn an_unchanged_lock_reaches_nothing() {
        let l = real_lock();
        assert_eq!(lock_reaches(&l, &l).unwrap(), BTreeSet::new());
    }

    /// One crate bumped reaches some members and fewer than all of them: the narrowing this module
    /// exists for. That it reaches every member cargo resolves onto it is
    /// `the_lock_graph_holds_every_edge_cargo_resolves`.
    #[test]
    fn a_one_crate_bump_reaches_some_members_and_not_all() {
        let lock = real_lock();
        let all = lock_reaches(&lock, &bumped(&lock, "serde")).unwrap();
        for dep in BUMPED {
            let got = lock_reaches(&lock, &bumped(&lock, dep)).unwrap();
            assert!(
                !got.is_empty() && got.len() < all.len(),
                "{dep}: {got:?} vs {all:?}"
            );
        }
    }

    /// A changed dependency list marks its holder, so a member that drops or gains an edge is
    /// reached even when every package it names is unchanged.
    #[test]
    fn a_changed_dependency_list_reaches_its_holder() {
        let lock = real_lock();
        let packages = parse_lock(&lock).unwrap();
        let version = &resolve(&packages, "hylla-model").unwrap().1;
        let prefix = format!("name = \"hylla-model\"\nversion = \"{version}\"\ndependencies = [\n");
        let head = lock.replacen(&format!("{prefix} \"camino\",\n"), &prefix, 1);
        assert_ne!(head, lock, "the anchor moved");
        let got = lock_reaches(&lock, &head).unwrap();
        assert!(got.contains("hylla-model"), "{got:?}");
        assert!(got.contains("hylla-storage"), "{got:?}");
        assert!(!got.contains("mapeq"), "{got:?}");
    }

    #[test]
    fn an_unreadable_lock_is_an_error_never_an_empty_set() {
        let l = real_lock();
        assert!(lock_reaches("not toml [[", &l).is_err());
        assert!(lock_reaches(&l, "version = 4\n").is_err());
        let dangling = l.replacen(" \"camino\",\n", " \"no-such-crate\",\n", 1);
        assert!(lock_reaches(&l, &dangling).is_err());
    }

    /// Every edge cargo's resolve holds for this host is an edge of the lock walk, so the lock
    /// never reaches fewer members than cargo would; and a bumped crate reaches every member cargo
    /// resolves onto it. The one test that reads cargo's resolve, once.
    #[test]
    fn the_lock_graph_holds_every_edge_cargo_resolves() {
        let cargo = CargoResolve::read();
        let text = real_lock();
        let lock = parse_lock(&text).unwrap();
        let key = |id: &str| -> (String, String) {
            let p = cargo.packages().iter().find(|p| p["id"] == id).unwrap();
            (
                p["name"].as_str().unwrap().to_owned(),
                p["version"].as_str().unwrap().to_owned(),
            )
        };
        let mut n = 0;
        for node in cargo.nodes() {
            let (name, version) = key(node["id"].as_str().unwrap());
            let (id, e) = lock
                .iter()
                .find(|((n, v, _), _)| *n == name && *v == version)
                .unwrap_or_else(|| panic!("{name} {version} is not in the lock"));
            let targets: BTreeSet<&Id> =
                e.deps.iter().map(|d| resolve(&lock, d).unwrap()).collect();
            for d in node["dependencies"].as_array().unwrap() {
                let (dn, dv) = key(d.as_str().unwrap());
                n += 1;
                assert!(
                    targets.iter().any(|(tn, tv, _)| *tn == dn && *tv == dv),
                    "cargo resolves {} -> {dn} {dv}; the lock does not",
                    id.0
                );
            }
        }
        assert!(n > 1000, "only {n} edges checked");
        for dep in BUMPED {
            let got = lock_reaches(&text, &bumped(&text, dep)).unwrap();
            let want = cargo.reaching(dep);
            assert!(!want.is_empty(), "{dep}: no member depends on it");
            // The lock spans every platform and cargo's resolve only this host's, so the lock may
            // reach more members; it may never reach fewer.
            assert!(
                got.is_superset(&want),
                "{dep}: lock {got:?} misses {want:?}"
            );
        }
    }

    fn real_manifest() -> String {
        std::fs::read_to_string(root().join("Cargo.toml")).unwrap()
    }

    #[test]
    fn a_workspace_dependency_change_names_only_that_dependency() {
        let base = real_manifest();
        let head = base.replacen("shlex = \"=2.0.1\"", "shlex = \"=2.0.2\"", 1);
        assert_ne!(head, base, "the anchor moved");
        assert_eq!(
            manifest_changed_deps(&base, &head).unwrap(),
            BTreeSet::from(["shlex".to_owned()])
        );
        // A comment changes no table.
        let commented = base.replacen(
            "[workspace.dependencies]",
            "[workspace.dependencies]\n# x",
            1,
        );
        assert_eq!(
            manifest_changed_deps(&base, &commented).unwrap(),
            BTreeSet::new()
        );
    }

    #[test]
    fn any_other_root_manifest_change_reaches_everything() {
        let base = real_manifest();
        for (from, to, names) in [
            ("[profile.test]", "[profile.test]\ndebug = 1", "[profile"),
            (
                "members = [\"crates/*\", \"xtask\", \".hylla/launcher\", \".hylla/build-clean\", \".hylla/lane\"]",
                "members = [\"crates/*\"]",
                "[workspace.members]",
            ),
            (
                "edition = \"2024\"",
                "edition = \"2021\"",
                "[workspace.package]",
            ),
            (
                "[workspace.lints.clippy]",
                "[workspace.lints.clippy]\ntodo = \"deny\"",
                "[workspace.lints]",
            ),
        ] {
            let head = base.replacen(from, to, 1);
            assert_ne!(head, base, "anchor {from} moved");
            let e = manifest_changed_deps(&base, &head).unwrap_err();
            assert!(e.contains(names), "{from}: {e}");
        }
        let patched = format!("{base}\n[patch.crates-io]\nshlex = {{ path = \"x\" }}\n");
        assert!(
            manifest_changed_deps(&base, &patched)
                .unwrap_err()
                .contains("[patch]")
        );
        assert!(manifest_changed_deps(&base, "[[").is_err());
    }

    #[test]
    fn inherited_reads_every_dependency_table() {
        let m = "[dependencies]\na = { workspace = true }\nb = \"1\"\n[dev-dependencies]\nc.workspace = true\n\
                 [target.'cfg(unix)'.build-dependencies]\nd = { workspace = true, features = [\"x\"] }\n";
        assert_eq!(
            inherited(m).unwrap(),
            BTreeSet::from(["a".to_owned(), "c".to_owned(), "d".to_owned()])
        );
    }
}
