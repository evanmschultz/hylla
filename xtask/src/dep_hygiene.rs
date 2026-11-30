//! Unused and duplicate dependencies, in every Cargo graph we ship.
//!
//! These are what bloat actually is, so they fail where binary size is only reported.
//!
//! Unused: cargo-shear, which reads the source with rust-analyzer's parser and runs on stable.
//! cargo-udeps needs nightly to run, and cargo-machete matches text and misses unused
//! `[dev-dependencies]` and deps only tests use. `--deny-warnings` because cargo-shear reports
//! some findings (a source file no target reaches) as warnings and exits 0 on them, and a
//! finding that passes is one nobody reads.
//!
//! A dependency cargo-shear cannot see — one reached only through a macro expansion or a build
//! script — goes in that manifest's `[package.metadata.cargo-shear] ignored` (or the workspace
//! table), and a file it flags that is read as data goes in `ignored-paths`. Each entry's reason
//! goes in the same table's `reasons`, keyed by the ignored name or pattern. A comment is not a
//! reason: nothing can check one is there. cargo-shear ignores keys it does not know.
//!
//! Duplicates: cargo-deny `multiple-versions = "deny"`, one `deny-bans.toml` per graph beside its
//! manifest. One shared list would warn on every entry some other graph lacks, and a warning that
//! always fires hides the one that means a stale entry. Per graph, stale entries are denied
//! outright, so the skip list cannot outlive its reasons.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::ci_job::DENY_MANIFESTS;

/// The per-graph bans config, beside its manifest.
pub const BANS_FILE: &str = "deny-bans.toml";

/// cargo-deny codes for a skip entry the graph does not need. Denied, never warned: a skip nobody
/// needs is a reason nobody re-reads.
const STALE_SKIP_CODES: [&str; 2] = ["unmatched-skip", "unnecessary-skip"];

/// `[bans]` keys a bans file may set. `skip-tree`, `allow`, feature bans and the rest are refused:
/// a `skip-tree` silences a whole subtree with one reason, and anything else is a policy this
/// check does not reason about. `deny` only ever refuses more, so it is allowed.
const BANS_KEYS: [&str; 3] = ["multiple-versions", "skip", "deny"];

/// Keys a `deny` entry may set. `wrappers` and the rest are refused: a wrapper list lets the
/// banned crate back in under the crates it names.
const DENY_ENTRY_KEYS: [&str; 2] = ["crate", "reason"];

/// Crates every graph's bans file must deny: each one is, links or fronts a second SQLite engine,
/// and stock SQLite is the only one. cargo-deny reads only the list it is handed, so a
/// ban deleted from a file passes it in silence; this list is what notices.
const REQUIRED_BANS: [&str; 7] = [
    "libsql",
    "libsql-sys",
    "libsql-ffi",
    "libsql-rusqlite",
    "libsql-client",
    "turso",
    "turso_core",
];

/// The directory holding a manifest, as a path relative to the workspace root.
fn manifest_dir(manifest: &str) -> &str {
    match manifest.rsplit_once('/') {
        Some((dir, _)) => dir,
        None => ".",
    }
}

/// The bans config for `manifest`.
pub fn bans_file(manifest: &str) -> String {
    match manifest_dir(manifest) {
        "." => BANS_FILE.to_owned(),
        dir => format!("{dir}/{BANS_FILE}"),
    }
}

/// `cargo` argument lists for the unused-dependency check, one per graph.
pub fn unused_args() -> Vec<Vec<String>> {
    DENY_MANIFESTS
        .iter()
        .map(|m| {
            ["shear", "--locked", "--deny-warnings", manifest_dir(m)]
                .map(str::to_owned)
                .to_vec()
        })
        .collect()
}

/// `cargo` argument lists for the duplicate check, one per graph. `--locked`, `--manifest-path` and
/// `--config` are cargo-deny's own options and must precede `check`; `--locked` makes cargo-deny
/// judge the graph Cargo.lock commits, and fail if resolving would change it.
pub fn duplicate_args() -> Vec<Vec<String>> {
    DENY_MANIFESTS
        .iter()
        .map(|m| {
            let mut a: Vec<String> = [
                "deny",
                "--locked",
                "--manifest-path",
                m,
                "--config",
                &bans_file(m),
                "check",
                "bans",
            ]
            .map(str::to_owned)
            .to_vec();
            for code in STALE_SKIP_CODES {
                a.extend(["-D".to_owned(), code.to_owned()]);
            }
            a
        })
        .collect()
}

/// Problems in one bans file: a policy other than deny, a skip with no reason, or a key that can
/// silence a duplicate without naming it.
pub fn bans_file_problems(file: &str, src: &str) -> Result<Vec<String>> {
    let doc: toml::Table = src.parse().with_context(|| format!("parsing {file}"))?;
    let mut out = Vec::new();
    for (k, v) in &doc {
        match k.as_str() {
            "graph" => {
                let ok = v.as_table().is_some_and(|t| {
                    t.iter()
                        .all(|(gk, gv)| gk == "all-features" && gv.as_bool() == Some(true))
                });
                if !ok {
                    out.push(format!(
                        "{file}: `[graph]` may only set `all-features = true`; anything else can \
                         drop crates from the graph and hide their duplicates"
                    ));
                }
            }
            "bans" => {}
            other => out.push(format!(
                "{file}: top-level `{other}` does not belong in a bans file; advisories, licences \
                 and sources live in deny.toml"
            )),
        }
    }
    let Some(bans) = doc.get("bans").and_then(toml::Value::as_table) else {
        out.push(format!("{file}: no `[bans]` table"));
        return Ok(out);
    };
    for k in bans.keys() {
        if !BANS_KEYS.contains(&k.as_str()) {
            out.push(format!(
                "{file}: `[bans] {k}` is not one of {BANS_KEYS:?}; it can silence a duplicate \
                 without naming it"
            ));
        }
    }
    if bans.get("multiple-versions").and_then(toml::Value::as_str) != Some("deny") {
        out.push(format!(
            "{file}: `[bans] multiple-versions` must be \"deny\""
        ));
    }
    let skips = match bans.get("skip") {
        None => &Vec::new(),
        Some(toml::Value::Array(a)) => a,
        Some(other) => {
            out.push(format!(
                "{file}: `[bans] skip` is {}, not a list",
                other.type_str()
            ));
            return Ok(out);
        }
    };
    for s in skips {
        let Some(t) = s.as_table() else {
            out.push(format!(
                "{file}: skip entry `{s}` is a bare spec; write {{ crate = \"name@version\", \
                 reason = \"...\" }}"
            ));
            continue;
        };
        let spec = t.get("crate").and_then(toml::Value::as_str);
        let Some(spec) = spec else {
            out.push(format!("{file}: a skip entry names no `crate`"));
            continue;
        };
        match spec.split_once('@') {
            Some((name, ver)) if !name.is_empty() && ver.chars().next().is_some_and(|c| c.is_ascii_digit()) => {}
            _ => out.push(format!(
                "{file}: skip `{spec}` is not an exact `name@version`; a range keeps matching after \
                 the lock moves, so its reason goes stale unseen"
            )),
        }
        let reason = t.get("reason").and_then(toml::Value::as_str).unwrap_or("");
        if reason.trim().is_empty() {
            out.push(format!("{file}: skip `{spec}` carries no reason"));
        }
    }
    out.extend(deny_list_problems(file, bans.get("deny")));
    Ok(out)
}

/// Problems in a bans file's `deny` list: an entry that names no crate, gives no reason, or
/// carries a key that can let the banned crate back in.
fn deny_list_problems(file: &str, deny: Option<&toml::Value>) -> Vec<String> {
    let mut out = Vec::new();
    let entries = match deny {
        None => return out,
        Some(toml::Value::Array(a)) => a,
        Some(other) => {
            out.push(format!(
                "{file}: `[bans] deny` is {}, not a list",
                other.type_str()
            ));
            return out;
        }
    };
    for e in entries {
        let Some(t) = e.as_table() else {
            out.push(format!(
                "{file}: deny entry `{e}` is a bare spec; write {{ crate = \"name\", reason = \
                 \"...\" }}"
            ));
            continue;
        };
        let name = t.get("crate").and_then(toml::Value::as_str).unwrap_or("");
        if name.trim().is_empty() {
            out.push(format!("{file}: a deny entry names no `crate`"));
            continue;
        }
        for k in t.keys() {
            if !DENY_ENTRY_KEYS.contains(&k.as_str()) {
                out.push(format!(
                    "{file}: deny `{name}` sets `{k}`, which is not one of {DENY_ENTRY_KEYS:?}; it \
                     can let the banned crate back in"
                ));
            }
        }
        let reason = t.get("reason").and_then(toml::Value::as_str).unwrap_or("");
        if reason.trim().is_empty() {
            out.push(format!("{file}: deny `{name}` carries no reason"));
        }
    }
    out
}

/// The required bans one bans file does not carry. A name counts only as the bare crate name: a
/// spec such as `libsql@0.9.30` bans that one version and lets every other in.
pub fn missing_ban_problems(file: &str, src: &str) -> Result<Vec<String>> {
    let doc: toml::Table = src.parse().with_context(|| format!("parsing {file}"))?;
    let banned: Vec<&str> = doc
        .get("bans")
        .and_then(toml::Value::as_table)
        .and_then(|bans| bans.get("deny"))
        .and_then(toml::Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|e| e.as_table()?.get("crate")?.as_str())
                .collect()
        })
        .unwrap_or_default();
    Ok(REQUIRED_BANS
        .iter()
        .filter(|name| !banned.contains(name))
        .map(|name| {
            format!(
                "{file}: `[bans] deny` does not ban `{name}`; stock SQLite is the only storage \
                 engine, so add {{ crate = \"{name}\", reason = \"...\" }}"
            )
        })
        .collect())
}

/// Every bans file's problems, read from `root`.
pub fn bans_files_check(root: &Path) -> Result<()> {
    let mut problems = Vec::new();
    for m in DENY_MANIFESTS {
        let file = bans_file(m);
        let src = std::fs::read_to_string(root.join(&file))
            .with_context(|| format!("reading {file} (the bans config for {m})"))?;
        problems.extend(bans_file_problems(&file, &src)?);
        problems.extend(missing_ban_problems(&file, &src)?);
    }
    if problems.is_empty() {
        return Ok(());
    }
    bail!(
        "{} bans-file problem(s):\n  {}",
        problems.len(),
        problems.join("\n  ")
    )
}

/// Where cargo-shear reads silenced dependencies: a package's own, and the workspace's, which
/// silences the name in every member.
const SHEAR_TABLES: [[&str; 3]; 2] = [
    ["package", "metadata", "cargo-shear"],
    ["workspace", "metadata", "cargo-shear"],
];

/// The cargo-shear keys that silence a finding: dependency names, and file patterns for a source
/// file no target reaches. Both need a reason.
const IGNORE_KEYS: [&str; 2] = ["ignored", "ignored-paths"];

/// Problems in one manifest's cargo-shear ignores: an ignored dependency or path with no reason, or a
/// reason for a name nothing ignores, which outlives the ignore it once explained.
pub fn ignore_reason_problems(file: &str, src: &str) -> Result<Vec<String>> {
    let doc: toml::Table = src.parse().with_context(|| format!("parsing {file}"))?;
    let mut out = Vec::new();
    for path in SHEAR_TABLES {
        let mut at: Option<&toml::Table> = Some(&doc);
        for key in path {
            at = at.and_then(|t| t.get(key)).and_then(toml::Value::as_table);
        }
        let Some(shear) = at else { continue };
        let table = path.join(".");
        let mut ignored: Vec<&str> = Vec::new();
        let mut malformed = false;
        for key in IGNORE_KEYS {
            match shear.get(key) {
                None => {}
                Some(toml::Value::Array(a)) => {
                    let names: Vec<&str> = a.iter().filter_map(toml::Value::as_str).collect();
                    if names.len() != a.len() {
                        out.push(format!(
                            "{file}: `[{table}] {key}` holds a non-string entry"
                        ));
                    }
                    ignored.extend(names);
                }
                Some(other) => {
                    out.push(format!(
                        "{file}: `[{table}] {key}` is {}, not a list",
                        other.type_str()
                    ));
                    malformed = true;
                }
            }
        }
        if malformed {
            continue;
        }
        let empty = toml::Table::new();
        let reasons = match shear.get("reasons") {
            None => &empty,
            Some(toml::Value::Table(t)) => t,
            Some(other) => {
                out.push(format!(
                    "{file}: `[{table}] reasons` is {}, not a table of name = \"why\"",
                    other.type_str()
                ));
                continue;
            }
        };
        for name in &ignored {
            let why = reasons
                .get(*name)
                .and_then(toml::Value::as_str)
                .unwrap_or("");
            if why.trim().is_empty() {
                out.push(format!(
                    "{file}: `{name}` is ignored by cargo-shear with no reason; add \
                     `reasons.\"{name}\" = \"why\"` to `[{table}]`"
                ));
            }
        }
        for name in reasons.keys() {
            if !ignored.contains(&name.as_str()) {
                out.push(format!(
                    "{file}: `[{table}] reasons` explains `{name}`, which is not ignored"
                ));
            }
        }
    }
    Ok(out)
}

/// Every manifest's cargo-shear ignores, read from `root`. Needs no cargo-shear: the rule is about
/// what a manifest records, so it holds whether or not the tool runs.
pub fn ignore_reasons_check(root: &Path) -> Result<()> {
    let mut problems = Vec::new();
    for path in crate::exact_pins::manifests(root, "Cargo.toml")? {
        let file = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .display()
            .to_string();
        let src = std::fs::read_to_string(&path).with_context(|| format!("reading {file}"))?;
        problems.extend(ignore_reason_problems(&file, &src)?);
    }
    if problems.is_empty() {
        return Ok(());
    }
    bail!(
        "{} unused-dependency ignore(s) without a reason:\n  {}",
        problems.len(),
        problems.join("\n  ")
    )
}

/// Run each `cargo` argument list from `root`, reporting every failure rather than the first.
fn run_all(root: &Path, what: &str, runs: &[Vec<String>]) -> Result<()> {
    let mut failed = Vec::new();
    for args in runs {
        let label = format!("cargo {}", args.join(" "));
        println!("  {label}");
        let status = Command::new("cargo")
            .args(args)
            .current_dir(root)
            .status()
            .with_context(|| format!("failed to spawn `{label}`"))?;
        if !status.success() {
            failed.push(label);
        }
    }
    if failed.is_empty() {
        println!("{what}: none");
        return Ok(());
    }
    bail!(
        "{what} found in {} graph(s):\n  {}",
        failed.len(),
        failed.join("\n  ")
    )
}

/// `cargo xtask unused-deps`: every ignore's reason, then cargo-shear against each graph.
pub fn unused(root: &Path) -> Result<()> {
    ignore_reasons_check(root)?;
    run_all(root, "unused dependencies", &unused_args())
}

/// `cargo xtask duplicate-deps`: the bans files' own shape, then cargo-deny against each graph.
pub fn duplicates(root: &Path) -> Result<()> {
    bans_files_check(root)?;
    run_all(root, "duplicate crates", &duplicate_args())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn bans_paths(root: &Path) -> Vec<PathBuf> {
        DENY_MANIFESTS
            .iter()
            .map(|m| root.join(bans_file(m)))
            .collect()
    }

    fn root() -> PathBuf {
        Path::new(crate::test_package_dir())
            .parent()
            .unwrap()
            .to_path_buf()
    }

    fn problems(src: &str) -> Vec<String> {
        bans_file_problems("t.toml", src).unwrap()
    }

    const GOOD: &str = "[graph]\nall-features = true\n\n[bans]\nmultiple-versions = \"deny\"\n\
        skip = [\n    { crate = \"syn@1.0.109\", reason = \"held by a build-time macro\" },\n]\n";

    #[test]
    fn every_graph_has_a_bans_file_beside_its_manifest() {
        for (m, p) in DENY_MANIFESTS.iter().zip(bans_paths(&root())) {
            assert!(p.is_file(), "{m} has no {}", p.display());
            assert_eq!(p.parent().unwrap(), root().join(m).parent().unwrap());
        }
    }

    #[test]
    fn the_shipped_bans_files_are_clean() {
        bans_files_check(&root()).unwrap();
    }

    #[test]
    fn a_well_formed_file_has_no_problems() {
        assert_eq!(problems(GOOD), Vec::<String>::new());
    }

    #[test]
    fn a_skip_without_a_reason_is_refused() {
        let p = problems(&GOOD.replace("held by a build-time macro", " "));
        assert!(p.iter().any(|m| m.contains("carries no reason")), "{p:?}");
        let p = problems(&GOOD.replace(", reason = \"held by a build-time macro\"", ""));
        assert!(p.iter().any(|m| m.contains("carries no reason")), "{p:?}");
    }

    #[test]
    fn a_bare_or_ranged_skip_is_refused() {
        let p = problems(&GOOD.replace(
            "{ crate = \"syn@1.0.109\", reason = \"held by a build-time macro\" }",
            "\"syn@1.0.109\"",
        ));
        assert!(p.iter().any(|m| m.contains("bare spec")), "{p:?}");
        let p = problems(&GOOD.replace("syn@1.0.109", "syn"));
        assert!(
            p.iter().any(|m| m.contains("exact `name@version`")),
            "{p:?}"
        );
        let p = problems(&GOOD.replace("syn@1.0.109", "syn@<2"));
        assert!(
            p.iter().any(|m| m.contains("exact `name@version`")),
            "{p:?}"
        );
    }

    #[test]
    fn a_policy_other_than_deny_is_refused() {
        for v in ["warn", "allow"] {
            let p = problems(&GOOD.replace("\"deny\"", &format!("\"{v}\"")));
            assert!(
                p.iter().any(|m| m.contains("must be \"deny\"")),
                "{v}: {p:?}"
            );
        }
        let p = problems("[bans]\n");
        assert!(p.iter().any(|m| m.contains("must be \"deny\"")), "{p:?}");
    }

    #[test]
    fn a_key_that_silences_without_naming_is_refused() {
        let p = problems(&format!("{GOOD}skip-tree = [\"windows-sys\"]\n"));
        assert!(p.iter().any(|m| m.contains("`[bans] skip-tree`")), "{p:?}");
        let p = problems(&GOOD.replace("all-features = true", "exclude = [\"x\"]"));
        assert!(p.iter().any(|m| m.contains("`[graph]`")), "{p:?}");
        let p = problems(&format!("{GOOD}\n[advisories]\nversion = 2\n"));
        assert!(p.iter().any(|m| m.contains("`advisories`")), "{p:?}");
    }

    #[test]
    fn a_file_with_no_bans_table_is_refused() {
        let p = problems("[graph]\nall-features = true\n");
        assert!(p.iter().any(|m| m.contains("no `[bans]`")), "{p:?}");
    }

    const BAN: &str = "deny = [\n    { crate = \"foo\", reason = \"retired; use bar\" },\n]\n";

    #[test]
    fn a_ban_with_a_reason_passes() {
        assert_eq!(problems(&format!("{GOOD}{BAN}")), Vec::<String>::new());
    }

    #[test]
    fn a_ban_without_a_crate_or_a_reason_is_refused() {
        let p = problems(&format!("{GOOD}{}", BAN.replace("retired; use bar", " ")));
        assert!(
            p.iter().any(|m| m.contains("deny `foo` carries no reason")),
            "{p:?}"
        );
        let p = problems(&format!(
            "{GOOD}{}",
            BAN.replace(", reason = \"retired; use bar\"", "")
        ));
        assert!(
            p.iter().any(|m| m.contains("deny `foo` carries no reason")),
            "{p:?}"
        );
        let p = problems(&format!("{GOOD}{}", BAN.replace("crate = \"foo\", ", "")));
        assert!(p.iter().any(|m| m.contains("names no `crate`")), "{p:?}");
        let p = problems(&format!("{GOOD}deny = [\"foo\"]\n"));
        assert!(p.iter().any(|m| m.contains("bare spec")), "{p:?}");
        let p = problems(&format!("{GOOD}deny = \"foo\"\n"));
        assert!(p.iter().any(|m| m.contains("not a list")), "{p:?}");
    }

    /// A wrapper list is an exception to the ban, so a banned crate would pass under it.
    #[test]
    fn a_ban_that_names_an_exception_is_refused() {
        let p = problems(&format!(
            "{GOOD}{}",
            BAN.replace(" },", ", wrappers = [\"baz\"] },")
        ));
        assert!(
            p.iter().any(|m| m.contains("deny `foo` sets `wrappers`")),
            "{p:?}"
        );
    }

    fn missing(src: &str) -> Vec<String> {
        missing_ban_problems("t.toml", src).unwrap()
    }

    /// `src` with the one line banning `name` removed; panics unless exactly one line goes, so a
    /// reformatted file cannot turn the tests below into a comparison of a file with itself.
    fn without_ban(src: &str, name: &str) -> String {
        let entry = format!("{{ crate = \"{name}\", ");
        let kept: Vec<&str> = src.lines().filter(|l| !l.contains(&entry)).collect();
        assert_eq!(
            kept.len() + 1,
            src.lines().count(),
            "expected one line banning `{name}`"
        );
        kept.iter().map(|l| format!("{l}\n")).collect()
    }

    /// Run against the shipped bytes, one ban at a time: the failure this guards is a line
    /// deleted from a real file, which cargo-deny passes.
    #[test]
    fn deleting_any_required_ban_from_a_shipped_file_is_refused() {
        for path in bans_paths(&root()) {
            let src = std::fs::read_to_string(&path).unwrap();
            assert_eq!(missing(&src), Vec::<String>::new(), "{}", path.display());
            for name in REQUIRED_BANS {
                let p = missing(&without_ban(&src, name));
                assert_eq!(p.len(), 1, "{}: {p:?}", path.display());
                assert!(p[0].contains(&format!("does not ban `{name}`")), "{p:?}");
            }
        }
    }

    #[test]
    fn a_file_with_no_deny_list_is_missing_every_required_ban() {
        let p = missing(GOOD);
        assert_eq!(p.len(), REQUIRED_BANS.len(), "{p:?}");
        for name in REQUIRED_BANS {
            assert!(
                p.iter()
                    .any(|m| m.contains(&format!("does not ban `{name}`"))),
                "{name}: {p:?}"
            );
        }
    }

    /// A version spec bans that version only, so it must not stand in for the ban.
    #[test]
    fn a_ban_on_one_version_is_not_the_required_ban() {
        let all: String = REQUIRED_BANS
            .iter()
            .map(|n| format!("    {{ crate = \"{n}\", reason = \"stock SQLite only\" }},\n"))
            .collect();
        let full = format!("{GOOD}deny = [\n{all}]\n");
        assert_eq!(missing(&full), Vec::<String>::new());
        assert_eq!(problems(&full), Vec::<String>::new());
        let p = missing(&full.replace("crate = \"libsql\"", "crate = \"libsql@0.9.30\""));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("does not ban `libsql`"), "{p:?}");
    }

    /// The command and the lint tier both go through `bans_files_check`, so the refusal has to
    /// come out of it and not only out of the helper.
    #[test]
    fn the_check_fails_when_a_shipped_file_loses_a_ban() {
        let dir = tempfile::tempdir().unwrap();
        let (cut_at, name) = (DENY_MANIFESTS.len() - 1, "libsql-ffi");
        for (i, m) in DENY_MANIFESTS.iter().enumerate() {
            let file = bans_file(m);
            let src = std::fs::read_to_string(root().join(&file)).unwrap();
            let src = if i == cut_at {
                without_ban(&src, name)
            } else {
                src
            };
            let to = dir.path().join(&file);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(to, src).unwrap();
        }
        let err = bans_files_check(dir.path()).unwrap_err().to_string();
        assert!(err.starts_with("1 bans-file problem(s):"), "{err}");
        assert!(
            err.contains(&format!(
                "{}: `[bans] deny` does not ban `{name}`",
                bans_file(DENY_MANIFESTS[cut_at])
            )),
            "{err}"
        );
    }

    /// Order matters to cargo-deny: its own options before `check`, and the stale-skip codes
    /// denied, or a list entry nobody needs passes as a warning.
    #[test]
    fn every_graph_is_checked_with_its_own_file_and_stale_skips_denied() {
        let d = duplicate_args();
        assert_eq!(d.len(), DENY_MANIFESTS.len());
        for (m, a) in DENY_MANIFESTS.iter().zip(&d) {
            let s = a.join(" ");
            assert!(
                s.starts_with(&format!(
                    "deny --locked --manifest-path {m} --config {} check bans",
                    bans_file(m)
                )),
                "{s}"
            );
            for code in STALE_SKIP_CODES {
                assert!(s.contains(&format!("-D {code}")), "{s}");
            }
        }
    }

    #[test]
    fn every_graph_is_sheared_from_its_own_directory() {
        let u: Vec<String> = unused_args().iter().map(|a| a.join(" ")).collect();
        assert_eq!(
            u,
            [
                "shear --locked --deny-warnings .",
                "shear --locked --deny-warnings app/src-tauri",
                "shear --locked --deny-warnings mobile/src-tauri"
            ]
        );
    }

    const IGNORED_PATH: &str = "[package]\nname = \"p\"\n\n[package.metadata.cargo-shear]\n\
        ignored-paths = [\"tests/fixtures/**/*.rs\"]\n\
        reasons = { \"tests/fixtures/**/*.rs\" = \"ingest input read as data, never compiled\" }\n";

    /// An ignored path silences a finding exactly as an ignored dependency does.
    #[test]
    fn an_ignored_path_needs_a_reason_too() {
        assert_eq!(ignore_problems(IGNORED_PATH), Vec::<String>::new());
        let bare = IGNORED_PATH.replace(
            "reasons = { \"tests/fixtures/**/*.rs\" = \"ingest input read as data, never compiled\" }\n",
            "",
        );
        let p = ignore_problems(&bare);
        assert!(
            p.iter()
                .any(|m| m
                    .contains("`tests/fixtures/**/*.rs` is ignored by cargo-shear with no reason")),
            "{p:?}"
        );
        let p = ignore_problems(
            &IGNORED_PATH.replace("[\"tests/fixtures/**/*.rs\"]", "\"tests/fixtures/**/*.rs\""),
        );
        assert!(
            p.iter().any(|m| m
                .contains("`[package.metadata.cargo-shear] ignored-paths` is string, not a list")),
            "{p:?}"
        );
    }

    fn ignore_problems(src: &str) -> Vec<String> {
        ignore_reason_problems("Cargo.toml", src).unwrap()
    }

    const IGNORED: &str = "[package]\nname = \"p\"\n\n[package.metadata.cargo-shear]\n\
        ignored = [\"foo\"]\nreasons = { foo = \"reached only through bar!'s expansion\" }\n";

    #[test]
    fn the_shipped_manifests_give_every_ignore_a_reason() {
        ignore_reasons_check(&root()).unwrap();
    }

    #[test]
    fn an_ignore_with_a_reason_passes() {
        assert_eq!(ignore_problems(IGNORED), Vec::<String>::new());
        let ws = IGNORED.replace("[package.metadata", "[workspace.metadata");
        assert_eq!(ignore_problems(&ws), Vec::<String>::new());
    }

    #[test]
    fn an_ignore_without_a_reason_is_refused() {
        let missing = IGNORED.replace(
            "reasons = { foo = \"reached only through bar!'s expansion\" }\n",
            "",
        );
        let blank = IGNORED.replace("reached only through bar!'s expansion", "  ");
        let ws = missing.replace("[package.metadata", "[workspace.metadata");
        for src in [missing, blank, ws] {
            let p = ignore_problems(&src);
            assert!(
                p.iter()
                    .any(|m| m.contains("`foo` is ignored by cargo-shear with no reason")),
                "{src}\n{p:?}"
            );
        }
    }

    /// A comment beside the entry is not a checked reason; it must not count.
    #[test]
    fn a_comment_is_not_a_reason() {
        let src =
            "[package.metadata.cargo-shear]\n# reached only through bar!\nignored = [\"foo\"]\n";
        assert!(!ignore_problems(src).is_empty());
    }

    #[test]
    fn a_reason_for_nothing_ignored_is_refused() {
        let p = ignore_problems(&IGNORED.replace("ignored = [\"foo\"]", "ignored = []"));
        assert!(
            p.iter()
                .any(|m| m.contains("explains `foo`, which is not ignored")),
            "{p:?}"
        );
    }

    #[test]
    fn a_malformed_ignore_table_is_refused() {
        let p = ignore_problems(&IGNORED.replace("[\"foo\"]", "\"foo\""));
        assert!(p.iter().any(|m| m.contains("not a list")), "{p:?}");
        let p = ignore_problems(&IGNORED.replace("[\"foo\"]", "[\"foo\", 1]"));
        assert!(p.iter().any(|m| m.contains("non-string")), "{p:?}");
        let p = ignore_problems(&IGNORED.replace(
            "{ foo = \"reached only through bar!'s expansion\" }",
            "\"x\"",
        ));
        assert!(p.iter().any(|m| m.contains("not a table")), "{p:?}");
    }

    #[test]
    fn the_root_manifest_maps_to_the_root_bans_file() {
        assert_eq!(bans_file("Cargo.toml"), "deny-bans.toml");
        assert_eq!(
            bans_file("app/src-tauri/Cargo.toml"),
            "app/src-tauri/deny-bans.toml"
        );
    }
}
