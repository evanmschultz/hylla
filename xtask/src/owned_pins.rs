//! Gate: a git dependency we OWN may not be pinned behind its own newest release tag.
//!
//! WHY: a fix authored from this repo, released upstream, and never consumed here is
//! invisible — the build is green, the pin is stale, and nothing says so. Only an
//! executable check closes that gap.
//!
//! The owned SET is derived from the manifests, never hardcoded: any git dependency whose
//! URL org is [`OWNED_ORG`] is in scope, so a package added later is covered the day it
//! lands. Only the org is a constant, because the org is what "we own it" MEANS.
//!
//! FAIL CLOSED. An unreachable remote, an unparseable pin, a `rev`/`branch` pin, or an
//! upstream with no comparable release tag is an UNKNOWN, and an unknown must never read
//! as "up to date" — every one of them fails the gate with a named reason.
//!
//! Not wired into `cargo xtask ci`: it needs network, and a gate step that fails on an
//! offline machine is a separate decision.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

/// The org that marks a git dependency as ours to keep current.
pub(crate) const OWNED_ORG: &str = "hylla-io";

/// How a git dependency selects its upstream commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinSpec {
    Tag(String),
    Rev(String),
    Branch(String),
    /// No selector at all — tracks the default branch.
    Unpinned,
}

/// One owned git dependency found in a manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitDep {
    pub name: String,
    pub url: String,
    pub pin: PinSpec,
    pub manifest: PathBuf,
}

/// The result of comparing one pin against its upstream tag list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Pinned at the newest release of its tag series.
    Current { pinned: String },
    /// A newer release exists upstream.
    Stale { pinned: String, newest: String },
    /// Not decidable — treated as a failure, never as a pass.
    Unknown { reason: String },
}

impl Verdict {
    /// Only `Current` clears the gate; an undecided pin is a failure by construction.
    pub fn is_pass(&self) -> bool {
        matches!(self, Verdict::Current { .. })
    }
}

/// Runs the gate against the real workspace and its upstreams.
pub fn check(workspace_root: &Path) -> Result<()> {
    let deps = collect_owned_deps(workspace_root)?;
    if deps.is_empty() {
        // An owned dep that vanished from the manifests is a change worth noticing, not a
        // silent pass: this guard's whole value is that the set is never empty by accident.
        bail!(
            "owned-pins: no git dependency under org `{OWNED_ORG}` found in the workspace \
             manifests — either the org moved or the manifests were not parsed; refusing to \
             report green on an empty set"
        );
    }

    let mut failures = Vec::new();
    for dep in &deps {
        let verdict = match fetch_tags(&dep.url) {
            Ok(tags) => evaluate(&dep.pin, &tags),
            Err(e) => Verdict::Unknown {
                reason: format!("could not read upstream tags: {e:#}"),
            },
        };
        match &verdict {
            Verdict::Current { pinned } => {
                println!(
                    "owned-pins: {} @ {pinned} — current ({})",
                    dep.name, dep.url
                );
            }
            Verdict::Stale { pinned, newest } => {
                eprintln!(
                    "\x1b[31mowned-pins: {} is pinned at {pinned} but {newest} is released \
                     upstream ({})\x1b[0m\n  fix: set `tag = \"{newest}\"` for `{}` in {} \
                     (keep every pin to the same repo on the SAME tag), then \
                     `cargo update -p {}` and re-run the gate",
                    dep.name,
                    dep.url,
                    dep.name,
                    dep.manifest.display(),
                    dep.name,
                );
            }
            Verdict::Unknown { reason } => {
                eprintln!(
                    "\x1b[31mowned-pins: {} could not be checked: {reason}\x1b[0m\n  \
                     fix: pin `{}` in {} to a release tag (`tag = \"vX.Y.Z\"`) and make \
                     {} reachable; an unverified pin is treated as stale",
                    dep.name,
                    dep.name,
                    dep.manifest.display(),
                    dep.url,
                );
            }
        }
        // One place decides pass/fail, so a new verdict variant cannot default to green.
        if !verdict.is_pass() {
            failures.push(dep.name.clone());
        }
    }

    if failures.is_empty() {
        println!(
            "owned-pins: all {} owned git pin(s) are current",
            deps.len()
        );
        return Ok(());
    }
    bail!(
        "owned-pins: {} owned git pin(s) not proven current: {}",
        failures.len(),
        failures.join(", ")
    );
}

// ---------------------------------------------------------------------------
// comparison — a pure function, so every branch is testable without network
// ---------------------------------------------------------------------------

/// Decides one pin against the upstream tag list.
///
/// `available` is raw `refs/tags/` names. Tags are grouped into SERIES by their path
/// prefix: `go/v0.1.1` and `v0.1.1` are different release lines for different languages
/// in one repo, so comparing across them would report a phantom upgrade.
pub fn evaluate(pin: &PinSpec, available: &[String]) -> Verdict {
    let pinned = match pin {
        PinSpec::Tag(t) => t.clone(),
        PinSpec::Rev(r) => {
            return Verdict::Unknown {
                reason: format!("pinned to rev `{r}`, which carries no release ordering"),
            };
        }
        PinSpec::Branch(b) => {
            return Verdict::Unknown {
                reason: format!("pinned to branch `{b}`, a moving target with no release ordering"),
            };
        }
        PinSpec::Unpinned => {
            return Verdict::Unknown {
                reason: "no tag/rev/branch: tracks the default branch".to_string(),
            };
        }
    };

    let Some(pinned_ver) = parse_version(&pinned) else {
        return Verdict::Unknown {
            reason: format!("pinned tag `{pinned}` is not a semver release tag"),
        };
    };
    let want_series = series(&pinned);

    let mut newest: Option<(Version, String)> = None;
    for tag in available {
        if series(tag) != want_series {
            continue;
        }
        let Some(v) = parse_version(tag) else {
            // A non-release tag in the same series is not an error: repos carry `nightly`,
            // `latest` and the like. Only a total absence of comparable tags is fatal.
            continue;
        };
        if newest.as_ref().is_none_or(|(best, _)| v > *best) {
            newest = Some((v, tag.clone()));
        }
    }

    match newest {
        None => Verdict::Unknown {
            reason: format!(
                "upstream exposed no semver release tag in the `{}` series",
                if want_series.is_empty() {
                    "<root>"
                } else {
                    want_series
                }
            ),
        },
        Some((best, best_tag)) if best > pinned_ver => Verdict::Stale {
            pinned,
            newest: best_tag,
        },
        Some(_) => Verdict::Current { pinned },
    }
}

/// The tag's series: everything before the last `/`, empty for a bare `v1.2.3`.
fn series(tag: &str) -> &str {
    match tag.rsplit_once('/') {
        Some((prefix, _)) => prefix,
        None => "",
    }
}

/// A semver release, ordered per the spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    /// Empty = a final release, which outranks every prerelease of the same core.
    pre: Vec<String>,
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => cmp_prerelease(&self.pre, &other.pre),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Semver prerelease ordering: numeric fields compare numerically and rank below
/// alphanumeric ones; a shorter prefix ranks lower.
fn cmp_prerelease(a: &[String], b: &[String]) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    for (x, y) in a.iter().zip(b.iter()) {
        let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(nx), Ok(ny)) => nx.cmp(&ny),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => x.as_str().cmp(y.as_str()),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

/// Parses `[series/]vX.Y.Z[-pre][+build]`. Returns `None` for anything that is not a
/// three-part semver core, which is what makes an unparseable pin an UNKNOWN.
pub fn parse_version(tag: &str) -> Option<Version> {
    let bare = tag.rsplit('/').next()?;
    let bare = bare
        .strip_prefix('v')
        .or_else(|| bare.strip_prefix('V'))
        .unwrap_or(bare);
    let bare = bare.split('+').next()?;
    let (core, pre) = match bare.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (bare, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let pre = match pre {
        None => Vec::new(),
        Some(p) => {
            let fields: Vec<String> = p.split('.').map(str::to_string).collect();
            if fields
                .iter()
                .any(|f| f.is_empty() || !f.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            {
                return None;
            }
            fields
        }
    };
    Some(Version {
        major,
        minor,
        patch,
        pre,
    })
}

// ---------------------------------------------------------------------------
// manifest scan
// ---------------------------------------------------------------------------

/// Every owned git dependency across the workspace manifest and its member manifests.
pub fn collect_owned_deps(workspace_root: &Path) -> Result<Vec<GitDep>> {
    let mut out = Vec::new();
    for manifest in manifests(workspace_root) {
        let Ok(text) = std::fs::read_to_string(&manifest) else {
            continue;
        };
        out.extend(
            owned_deps_in_manifest(&text)
                .with_context(|| format!("parse {}", manifest.display()))?
                .into_iter()
                .map(|(name, url, pin)| GitDep {
                    name,
                    url,
                    pin,
                    manifest: manifest.clone(),
                }),
        );
    }
    // Two crates from one repo share an upstream; dedupe by name keeps the report one
    // line per dependency while still checking each pin.
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name && a.pin == b.pin && a.url == b.url);
    Ok(out)
}

/// The manifests worth scanning: the workspace root, every member crate, and both
/// workspace-EXCLUDED Tauri shells — they ship the same owned code and no workspace
/// command reaches them.
fn manifests(workspace_root: &Path) -> Vec<PathBuf> {
    let mut out = vec![workspace_root.join("Cargo.toml")];
    if let Ok(entries) = std::fs::read_dir(workspace_root.join("crates")) {
        let mut members: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("Cargo.toml"))
            .filter(|p| p.is_file())
            .collect();
        members.sort();
        out.extend(members);
    }
    out.push(workspace_root.join("xtask").join("Cargo.toml"));
    out.extend(
        crate::ci_job::TAURI_MANIFESTS
            .iter()
            .map(|(m, _)| workspace_root.join(m)),
    );
    out
}

/// Extracts `(name, url, pin)` for every owned git dependency declared in one manifest.
pub fn owned_deps_in_manifest(text: &str) -> Result<Vec<(String, String, PinSpec)>> {
    let doc: toml::Table = text.parse().context("invalid TOML")?;
    let mut out = Vec::new();
    for table in dep_tables(&doc) {
        for (name, value) in table {
            let Some(entry) = value.as_table() else {
                continue;
            };
            let Some(url) = entry.get("git").and_then(toml::Value::as_str) else {
                continue;
            };
            if url_org(url).is_none_or(|org| !org.eq_ignore_ascii_case(OWNED_ORG)) {
                continue;
            }
            let pin = if let Some(t) = entry.get("tag").and_then(toml::Value::as_str) {
                PinSpec::Tag(t.to_string())
            } else if let Some(r) = entry.get("rev").and_then(toml::Value::as_str) {
                PinSpec::Rev(r.to_string())
            } else if let Some(b) = entry.get("branch").and_then(toml::Value::as_str) {
                PinSpec::Branch(b.to_string())
            } else {
                PinSpec::Unpinned
            };
            out.push((name.clone(), url.to_string(), pin));
        }
    }
    Ok(out)
}

/// Every table that can hold a dependency entry: the kinds at the document root, under
/// `[workspace]`, and under each `[target.*]`.
fn dep_tables(doc: &toml::Table) -> Vec<&toml::Table> {
    let mut out = Vec::new();
    push_dep_kinds(doc, &mut out);
    if let Some(ws) = doc.get("workspace").and_then(toml::Value::as_table) {
        push_dep_kinds(ws, &mut out);
    }
    if let Some(targets) = doc.get("target").and_then(toml::Value::as_table) {
        for cfg in targets.values().filter_map(toml::Value::as_table) {
            push_dep_kinds(cfg, &mut out);
        }
    }
    out
}

/// The dependency-table kinds, taken from one enclosing table. A dev-only stale pin still
/// ships a stale fix into the test suite, so no kind is exempt.
fn push_dep_kinds<'a>(table: &'a toml::Table, out: &mut Vec<&'a toml::Table>) {
    const KINDS: &[&str] = &["dependencies", "dev-dependencies", "build-dependencies"];
    for kind in KINDS {
        if let Some(sub) = table.get(*kind).and_then(toml::Value::as_table) {
            out.push(sub);
        }
    }
}

/// The org segment of a git URL, for `https://`, `ssh://` and scp-style `git@host:org/repo`.
pub(crate) fn url_org(url: &str) -> Option<&str> {
    let rest = url
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(url)
        .trim_start_matches("git@");
    let after_host = match rest.split_once(['/', ':']) {
        Some((_, r)) => r,
        None => return None,
    };
    let org = after_host.split(['/', ':']).next()?;
    (!org.is_empty()).then_some(org)
}

// ---------------------------------------------------------------------------
// upstream
// ---------------------------------------------------------------------------

/// Reads upstream release tags via `git ls-remote`, deduped and stripped of the `^{}`
/// peel suffix annotated tags produce.
///
/// `GIT_TERMINAL_PROMPT=0`: a credential prompt on a private remote would hang the gate
/// forever instead of failing it, and a hang is indistinguishable from slow.
fn fetch_tags(url: &str) -> Result<Vec<String>> {
    let out = Command::new("git")
        .args(["ls-remote", "--tags", url])
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .with_context(|| format!("failed to spawn `git ls-remote --tags {url}`"))?;
    if !out.status.success() {
        bail!(
            "`git ls-remote --tags {url}` exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(parse_ls_remote(&String::from_utf8_lossy(&out.stdout)))
}

/// Parses `git ls-remote --tags` output into a deduped tag-name list.
pub fn parse_ls_remote(stdout: &str) -> Vec<String> {
    let mut set = BTreeSet::new();
    for line in stdout.lines() {
        let Some((_, refname)) = line.split_once('\t') else {
            continue;
        };
        let Some(tag) = refname.trim().strip_prefix("refs/tags/") else {
            continue;
        };
        set.insert(tag.strip_suffix("^{}").unwrap_or(tag).to_string());
    }
    set.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A workspace-excluded shell reaches the owned packages through its own manifest, and no
    /// `--workspace` command reads one.
    #[test]
    fn the_scan_names_every_workspace_excluded_manifest() {
        let root = crate::workspace_root().unwrap();
        let scanned = manifests(&root);
        for (m, _) in crate::ci_job::TAURI_MANIFESTS {
            let want = root.join(m);
            assert!(want.is_file(), "{m}");
            assert!(scanned.contains(&want), "{m}: {scanned:?}");
        }
    }

    /// The real lagom tag list, which mixes two series and a prerelease.
    fn lagom_tags() -> Vec<String> {
        ["go/v0.1.0", "go/v0.1.1", "v0.1.0", "v0.1.0-rc.1", "v0.1.1"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    #[test]
    fn fires_on_a_stale_pin() {
        let v = evaluate(&PinSpec::Tag("v0.1.0".into()), &lagom_tags());
        assert_eq!(
            v,
            Verdict::Stale {
                pinned: "v0.1.0".into(),
                newest: "v0.1.1".into()
            }
        );
        assert!(!v.is_pass());
    }

    #[test]
    fn passes_on_the_newest_pin() {
        let v = evaluate(&PinSpec::Tag("v0.1.1".into()), &lagom_tags());
        assert_eq!(
            v,
            Verdict::Current {
                pinned: "v0.1.1".into()
            }
        );
        assert!(v.is_pass());
    }

    #[test]
    fn a_foreign_tag_series_is_not_an_upgrade() {
        // `go/v0.9.0` must not make a current Rust pin look stale.
        let mut tags = lagom_tags();
        tags.push("go/v0.9.0".into());
        assert!(evaluate(&PinSpec::Tag("v0.1.1".into()), &tags).is_pass());
    }

    #[test]
    fn a_pin_inside_a_prefixed_series_compares_within_that_series() {
        assert_eq!(
            evaluate(&PinSpec::Tag("go/v0.1.0".into()), &lagom_tags()),
            Verdict::Stale {
                pinned: "go/v0.1.0".into(),
                newest: "go/v0.1.1".into()
            }
        );
    }

    #[test]
    fn an_unparseable_pin_is_unknown_not_a_pass() {
        let v = evaluate(&PinSpec::Tag("release-candidate".into()), &lagom_tags());
        assert!(matches!(v, Verdict::Unknown { .. }), "{v:?}");
        assert!(!v.is_pass());
    }

    #[test]
    fn an_empty_upstream_tag_list_is_unknown_not_a_pass() {
        let v = evaluate(&PinSpec::Tag("v0.1.0".into()), &[]);
        assert!(matches!(v, Verdict::Unknown { .. }), "{v:?}");
    }

    #[test]
    fn an_upstream_with_no_semver_tag_in_the_series_is_unknown() {
        let tags = vec!["nightly".to_string(), "latest".to_string()];
        let v = evaluate(&PinSpec::Tag("v0.1.0".into()), &tags);
        assert!(matches!(v, Verdict::Unknown { .. }), "{v:?}");
    }

    #[test]
    fn rev_and_branch_pins_are_unknown_not_a_pass() {
        assert!(!evaluate(&PinSpec::Rev("deadbeef".into()), &lagom_tags()).is_pass());
        assert!(!evaluate(&PinSpec::Branch("main".into()), &lagom_tags()).is_pass());
        assert!(!evaluate(&PinSpec::Unpinned, &lagom_tags()).is_pass());
    }

    #[test]
    fn ordering_is_semver_not_lexical() {
        let tags = vec!["v0.9.0".to_string(), "v0.10.0".to_string()];
        assert_eq!(
            evaluate(&PinSpec::Tag("v0.9.0".into()), &tags),
            Verdict::Stale {
                pinned: "v0.9.0".into(),
                newest: "v0.10.0".into()
            }
        );
        // The reverse direction is the one a lexical compare gets wrong.
        assert!(evaluate(&PinSpec::Tag("v0.10.0".into()), &tags).is_pass());
    }

    #[test]
    fn a_prerelease_never_outranks_its_final_release() {
        let tags = vec!["v0.1.0".to_string(), "v0.1.0-rc.1".to_string()];
        assert!(evaluate(&PinSpec::Tag("v0.1.0".into()), &tags).is_pass());
        assert_eq!(
            evaluate(&PinSpec::Tag("v0.1.0-rc.1".into()), &tags),
            Verdict::Stale {
                pinned: "v0.1.0-rc.1".into(),
                newest: "v0.1.0".into()
            }
        );
    }

    #[test]
    fn numeric_prerelease_fields_compare_numerically() {
        let a = parse_version("v1.0.0-rc.2").unwrap();
        let b = parse_version("v1.0.0-rc.10").unwrap();
        assert!(b > a);
    }

    #[test]
    fn build_metadata_is_ignored() {
        assert_eq!(parse_version("v1.2.3+abc"), parse_version("1.2.3"));
    }

    #[test]
    fn four_part_and_empty_prerelease_tags_do_not_parse() {
        assert!(parse_version("v1.2.3.4").is_none());
        assert!(parse_version("v1.2.3-").is_none());
        assert!(parse_version("v1.2").is_none());
    }

    #[test]
    fn the_owned_set_is_derived_from_the_manifest() {
        let manifest = r#"
[workspace.dependencies]
serde = "1.0"
bage = { git = "https://github.com/hylla-io/bage", tag = "v0.8.6" }
lagom-core = { git = "https://github.com/hylla-io/lagom", tag = "v0.1.0" }
someone-else = { git = "https://github.com/other-org/thing", tag = "v9.9.9" }

[dev-dependencies]
future-owned = { git = "git@github.com:hylla-io/notyetbuilt.git", branch = "main" }
"#;
        let mut found = owned_deps_in_manifest(manifest).unwrap();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            found,
            vec![
                (
                    "bage".to_string(),
                    "https://github.com/hylla-io/bage".to_string(),
                    PinSpec::Tag("v0.8.6".into())
                ),
                (
                    "future-owned".to_string(),
                    "git@github.com:hylla-io/notyetbuilt.git".to_string(),
                    PinSpec::Branch("main".into())
                ),
                (
                    "lagom-core".to_string(),
                    "https://github.com/hylla-io/lagom".to_string(),
                    PinSpec::Tag("v0.1.0".into())
                ),
            ]
        );
    }

    #[test]
    fn url_org_handles_every_git_url_shape() {
        assert_eq!(
            url_org("https://github.com/hylla-io/lagom"),
            Some("hylla-io")
        );
        assert_eq!(
            url_org("ssh://git@github.com/hylla-io/lagom"),
            Some("hylla-io")
        );
        assert_eq!(
            url_org("git@github.com:hylla-io/lagom.git"),
            Some("hylla-io")
        );
        assert_eq!(url_org("https://github.com/other/lagom"), Some("other"));
        assert_eq!(url_org("https://github.com"), None);
    }

    #[test]
    fn ls_remote_peel_suffixes_collapse_to_one_tag() {
        let stdout = "9221c59\trefs/tags/v0.1.0\nbdc00f0\trefs/tags/v0.1.1\n5c7ac1a\trefs/tags/v0.1.1^{}\nabc1234\trefs/heads/main\n";
        assert_eq!(parse_ls_remote(stdout), vec!["v0.1.0", "v0.1.1"]);
    }

    #[test]
    fn the_real_workspace_declares_owned_git_deps() {
        // The guard must find the set on the real tree; an empty set would make every
        // other assertion here vacuous.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let deps = collect_owned_deps(root).unwrap();
        assert!(!deps.is_empty(), "no owned git deps found in {root:?}");
        assert!(deps.iter().all(|d| d.url.contains(OWNED_ORG)));
    }
}
