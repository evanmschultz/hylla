//! Gate: every dependency this repository declares names ONE version, in both
//! trees. A range hands the choice of what gets built to a package manager and
//! a resolution date; an exact pin keeps it here, where a bump is a decision
//! someone made and the freshness rules of the shared rule "dependency authority
//! remains explicit" can bite.
//!
//! The test is "does this requirement admit exactly one version", never "does
//! this string carry a caret". `^1.2.3`, `~1.2`, `>=1.0, <2.0`, `1.*`, `*`, a
//! bare `1` and an empty requirement all admit more than one and all fail —
//! a spelling-keyed check passes most of them.
//!
//! EVERY PLACE THAT CHOOSES A VERSION IS READ. On the Cargo side: every
//! dependency table, in both the hyphen and the underscore spelling, under
//! `target`, under `workspace`, and in `[patch.*]` and `[replace]`, which
//! substitute what gets built — and the `[patch]` and `paths` of every
//! `.cargo/config.toml` beside a directory the walk enters, since a config
//! patch wins over a manifest's. On the npm side: the four dependency fields,
//! `overrides`, `pnpm.overrides` and `resolutions`, and every
//! `pnpm-workspace.yaml` the walk reaches — its `overrides`, `catalog` and
//! `catalogs`, which a `catalog:` specifier resolves through.
//!
//! WHAT IS NOT A VERSION IS HANDLED, NOT LET THROUGH. A path dependency, a git
//! dependency on a tag or a full commit id, and a `workspace = true` inheritance
//! name no requirement to be exact about: the first two are pinned by their own
//! mechanism and the third is pinned where the workspace table states it, which
//! this gate reads. A git `branch`, and a `rev` that is not a full commit id,
//! name a ref that moves, whatever `version` sits beside them. Each case is an
//! explicit arm, so none can pass by falling off the end of a match.
//!
//! THE UNDECIDABLE CASE FAILS. A manifest the reader refuses, a requirement
//! standing where Cargo requires a string, a `package.json` that is not an
//! object of string maps, a field written twice, a `catalog:` that names no
//! readable entry, a YAML shape outside what this reader parses — none of those
//! tell this gate what would be built, and an unknown edge is not a pinned one
//! (`reports_an_unparsable_manifest`, `reports_an_unparsable_package_json`,
//! `reports_a_non_string_requirement`, `refuses_a_workspace_yaml_it_cannot_read`).
//!
//! The Cargo grammar is Cargo's own: manifests are read with [`DeTable::parse`]
//! from the `toml` release cargo parses manifests with, so a spelling Cargo
//! BUILDS is a spelling this reads.
//!
//! [`EXEMPT`] names the entries that CANNOT be exact, each with the measured
//! reason. It is a RATCHET: an exemption whose entry has become exact, or whose
//! entry no longer exists, FAILS — so the list can only shrink, and it cannot
//! quietly outlive the condition that justified it
//! (`reports_an_exemption_whose_entry_is_now_exact`,
//! `reports_an_exemption_naming_no_entry`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use toml::de::{DeTable, DeValue};

/// The Cargo tables whose entries name a dependency requirement. The
/// underscore spellings are aliases Cargo still BUILDS below edition 2024, and
/// both Tauri shells are edition 2021.
const CARGO_KINDS: [&str; 5] = [
    "dependencies",
    "dev-dependencies",
    "build-dependencies",
    "dev_dependencies",
    "build_dependencies",
];

/// The `package.json` fields whose entries name a dependency requirement.
const NPM_FIELDS: [&str; 4] = [
    "dependencies",
    "devDependencies",
    "optionalDependencies",
    "peerDependencies",
];

/// The workspace file pnpm reads overrides and catalogs from.
const PNPM_WORKSPACE: &str = "pnpm-workspace.yaml";

/// Directories holding manifests nobody builds from: vendored JS, build output,
/// retained probe evidence, and test inputs whose bytes are asserted on. A pin
/// inside one of those governs nothing this repo ships, and rewriting it would
/// corrupt the evidence or the fixture it belongs to.
const SKIPPED_DIRS: [&str; 4] = ["node_modules", "evidence", "fixtures", "target"];

/// Entries that cannot be exact, each with the measured reason. Empty: every
/// entry in this repository names one version.
///
/// A row belongs here only when an `=` pin would stop something resolving —
/// for example a root pin a Tauri shell inherits through a path crate while
/// that shell's own lock resolves another version. Closing such a row means
/// making the lockfiles agree, which moves a version and is a decision.
const EXEMPT: &[Exemption] = &[];

/// One exempted entry: the manifest it lives in, the table and dependency it
/// names, the exact requirement string it tolerates, and why it cannot be exact.
///
/// `table` and `req` are part of the key because a row keyed on less excuses
/// more than was measured: the same name in another table is a different edge,
/// and `"1.52"` loosened to `"*"` would pass under a reason measured against
/// `"1.52"`.
#[derive(Debug, Clone, Copy)]
pub struct Exemption {
    pub file: &'static str,
    pub table: &'static str,
    pub dep: &'static str,
    pub req: &'static str,
    pub why: &'static str,
}

impl Exemption {
    /// Does this row excuse `v`? Only a range on the same entry of the same
    /// table, spelled exactly as the row recorded it.
    fn excuses(&self, v: &Violation) -> bool {
        v.file == Path::new(self.file)
            && v.table == self.table
            && v.dep == self.dep
            && matches!(&v.reason, Reason::NotExact(req) if req == self.req)
    }
}

/// Why one entry failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// A requirement that admits more than one version.
    NotExact(String),
    /// Bytes this gate could not read as a requirement — so what they would
    /// build is unknown, which is not the same as pinned.
    Unreadable(String),
    /// An [`EXEMPT`] row the tree no longer needs.
    StaleExemption(&'static str),
}

/// One entry that is not an exact pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub file: PathBuf,
    pub line: usize,
    pub table: String,
    pub dep: String,
    pub reason: Reason,
}

impl Violation {
    fn render(&self) -> String {
        let what = match &self.reason {
            Reason::NotExact(req) => format!("`{}` is not an exact version", req),
            Reason::Unreadable(why) => format!("unreadable: {why}"),
            Reason::StaleExemption(why) => {
                format!("EXEMPT row is stale (recorded reason: {why})")
            }
        };
        format!(
            "  {}:{}: [{}] {}: {what}",
            self.file.display(),
            self.line,
            self.table,
            self.dep
        )
    }
}

/// Runs the gate over both trees. A sweep that read no manifest of either kind
/// is REFUSED rather than reported green: a gate that scanned nothing has
/// proved nothing about the tree it was pointed at.
pub fn check(workspace_root: &Path) -> Result<()> {
    check_with(workspace_root, EXEMPT)
}

/// [`check`] against a given exemption list, so the ratchet is provable on a
/// synthetic tree without leaning on this repository's own rows.
fn check_with(workspace_root: &Path, exempt: &[Exemption]) -> Result<()> {
    let cargo = manifests(workspace_root, "Cargo.toml")?;
    let npm = manifests(workspace_root, "package.json")?;
    let pnpm = manifests(workspace_root, PNPM_WORKSPACE)?;
    let configs = cargo_configs(workspace_root)?;
    anyhow::ensure!(
        !cargo.is_empty(),
        "exact-pins found no Cargo.toml under {}",
        workspace_root.display()
    );
    anyhow::ensure!(
        !npm.is_empty(),
        "exact-pins found no package.json under {}",
        workspace_root.display()
    );

    let sets = Manifests {
        cargo: &cargo,
        configs: &configs,
        npm: &npm,
        pnpm: &pnpm,
    };
    let violations = apply_exemptions(scan(workspace_root, sets, exempt)?, exempt);
    if violations.is_empty() {
        println!(
            "exact-pins: every dependency names one version ({} Cargo.toml, {} .cargo config, \
             {} package.json, {} {PNPM_WORKSPACE} swept; {} declared exemption(s))",
            cargo.len(),
            configs.len(),
            npm.len(),
            pnpm.len(),
            exempt.len()
        );
        return Ok(());
    }
    eprintln!(
        "\x1b[31mexact-pins: {} dependency entr(ies) do not name exactly one version:\x1b[0m",
        violations.len()
    );
    for v in &violations {
        eprintln!("{}", v.render());
    }
    anyhow::bail!(
        "a dependency range lets a resolver pick the version: write `=X.Y.Z` (Cargo) or `X.Y.Z` \
         (package.json), taking the version the lockfile already resolves so nothing moves"
    );
}

/// Every file the sweep reads, by kind.
#[derive(Debug, Clone, Copy)]
pub struct Manifests<'a> {
    pub cargo: &'a [PathBuf],
    /// `.cargo/config.toml` and legacy `.cargo/config` files.
    pub configs: &'a [PathBuf],
    pub npm: &'a [PathBuf],
    pub pnpm: &'a [PathBuf],
}

/// Sweeps every manifest set and returns every violation (empty = clean).
pub fn scan(root: &Path, sets: Manifests<'_>, exempt: &[Exemption]) -> Result<Vec<Violation>> {
    let mut workspaces = Workspaces::new();
    for m in sets.pnpm {
        let src = std::fs::read_to_string(m).with_context(|| format!("read {}", m.display()))?;
        workspaces.insert(relative(root, m), pnpm_ws::parse(&src));
    }

    let mut out = Vec::new();
    for m in sets.cargo {
        out.extend(scan_cargo(root, m)?);
    }
    for m in sets.configs {
        out.extend(scan_cargo_config(root, m)?);
    }
    for m in sets.npm {
        out.extend(scan_npm(root, m, &workspaces)?);
    }
    for (file, parsed) in &workspaces {
        out.extend(scan_pnpm_workspace(file, parsed));
    }
    let present: Vec<PathBuf> = sets
        .cargo
        .iter()
        .chain(sets.configs)
        .chain(sets.npm)
        .chain(sets.pnpm)
        .map(|p| relative(root, p))
        .collect();
    out.extend(stale_exemptions(&out, &present, exempt));
    Ok(out)
}

// ---------------------------------------------------------------- the grammar

/// Does a Cargo requirement admit exactly ONE version?
///
/// Cargo's grammar is a comma-separated comparator set, so a set naming more
/// than one comparator cannot be exact however its parts are spelled, and only
/// the `=` operator over a complete `major.minor.patch` fixes a single version.
/// `=1.2` does NOT: Cargo reads a missing component as "any", so it admits every
/// 1.2.x. Pre-release and build metadata ride along; a wildcard anywhere does not.
fn is_exact_cargo(req: &str) -> bool {
    let req = req.trim();
    if req.split(',').count() != 1 {
        return false;
    }
    match req.strip_prefix('=') {
        Some(rest) => is_full_semver(rest.trim()),
        None => false,
    }
}

/// Does a `package.json` requirement name exactly ONE version? npm's exact form
/// is the bare version with no operator at all; every operator form, every
/// wildcard, every range and every dist-tag admits more.
fn is_exact_npm(req: &str) -> bool {
    is_full_semver(req.trim())
}

/// One SemVer 2.0.0 version: `major.minor.patch`, then an optional
/// `-prerelease` and an optional `+build`, each a dot-separated list of
/// non-empty `[0-9A-Za-z-]` identifiers.
///
/// The labels are held to that grammar, not merely required to be non-empty:
/// a label accepted as "anything after the `-`" lets a whole range ride behind
/// it — node-semver reads `1.0.0-rc.1 || >=0.0.0` as `*`. A leading zero on a
/// numeric component or a numeric pre-release identifier is outside the
/// grammar in both Cargo's `semver` and node-semver, so it is refused rather
/// than guessed at.
fn is_full_semver(v: &str) -> bool {
    let (rest, build) = match v.split_once('+') {
        Some((rest, build)) => (rest, Some(build)),
        None => (v, None),
    };
    let (core, pre) = match rest.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (rest, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|p| is_numeric_identifier(p))
        && pre.is_none_or(|p| {
            p.split('.').all(|id| {
                is_label_identifier(id)
                    && (!id.bytes().all(|b| b.is_ascii_digit()) || is_numeric_identifier(id))
            })
        })
        && build.is_none_or(|b| b.split('.').all(is_label_identifier))
}

/// `0`, or digits with no leading zero.
fn is_numeric_identifier(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'))
}

/// A non-empty run of `[0-9A-Za-z-]`: no space, operator or `|` can sit in one.
fn is_label_identifier(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Where an npm-side spec stands, which decides the forms it may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// An entry of a dependency field.
    Dependency,
    /// A value that forces a version onto a package anywhere in the tree:
    /// `overrides`, `pnpm.overrides`, `resolutions`, or a workspace override.
    Override,
    /// An entry of a `pnpm-workspace.yaml` catalog, which `catalog:` specs
    /// resolve to.
    Catalog,
}

/// Classifies one npm-side spec; `None` = acceptably pinned.
///
/// `link:` and `file:` are pinned by their own mechanism — a directory — and
/// are decided by this explicit arm. `workspace:` links a sibling package, but
/// pnpm rewrites it on publish into whatever it names: `workspace:*` (and the
/// bare `workspace:`, which pnpm reads as `*`) becomes the sibling's exact
/// version, and so does an exact `workspace:1.2.3`; `workspace:^` and
/// `workspace:~` become a caret or tilde RANGE, so they fail like one. A
/// `git:`, `http:` or bare-URL spec is NOT pinned: those carry a version only
/// if the remote chooses to, which is the freedom this gate exists to remove.
/// A catalog entry takes none of `link:`, `file:` or `workspace:`: a catalog
/// is where a version is named once for every `catalog:` spec that points at
/// it, so an entry must BE a version.
///
/// `catalog:` is pinned only by the catalog entry it names, so it passes only
/// when `catalog` holds that entry; the entry's own exactness is ruled where
/// the workspace file is swept. `-` removes a package in a pnpm override and so
/// admits no version. A `$` reference and a `catalog:` override are resolved by
/// pnpm against state this gate does not model, so they are refused loudly
/// rather than guessed at.
fn classify_npm(spec: &str, dep: &str, role: Role, catalog: Catalog<'_>) -> Option<Reason> {
    if is_exact_npm(spec) {
        return None;
    }
    if role != Role::Catalog {
        if ["link:", "file:"].iter().any(|p| spec.starts_with(p)) {
            return None;
        }
        if let Some(target) = spec.strip_prefix("workspace:") {
            return (!(target.is_empty() || target == "*" || is_exact_npm(target)))
                .then(|| Reason::NotExact(spec.to_string()));
        }
    }
    if role == Role::Override && spec == "-" {
        return None;
    }
    if spec.starts_with('$') {
        return Some(Reason::Unreadable(format!(
            "`{spec}` is a reference this gate does not resolve: write the exact version it names"
        )));
    }
    if let Some(name) = spec.strip_prefix("catalog:") {
        if role != Role::Dependency {
            return Some(Reason::Unreadable(format!(
                "`{spec}` outside a dependency field is not resolved by this gate: write the \
                 exact version"
            )));
        }
        let name = if name.is_empty() { "default" } else { name };
        return match catalog {
            None => Some(Reason::Unreadable(format!(
                "`{spec}` with no {PNPM_WORKSPACE} at or above this manifest"
            ))),
            Some(Err(err)) => Some(Reason::Unreadable(format!(
                "`{spec}` resolves through a {PNPM_WORKSPACE} this gate cannot read ({})",
                err.why
            ))),
            Some(Ok(ws)) if ws.has_catalog_entry(name, dep) => None,
            Some(Ok(_)) => Some(Reason::Unreadable(format!(
                "catalog `{name}` has no `{dep}` entry"
            ))),
        };
    }
    Some(Reason::NotExact(spec.to_string()))
}

// ------------------------------------------------------------------ the cargo side

/// Scans one `Cargo.toml`. Walks every dependency table Cargo reads, including
/// the `[target.'cfg(..)'.dependencies]` forms and `[workspace.dependencies]`,
/// and classifies each entry's requirement.
fn scan_cargo(root: &Path, path: &Path) -> Result<Vec<Violation>> {
    let src = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let file = relative(root, path);

    let doc = match DeTable::parse(&src) {
        Ok(doc) => doc,
        Err(err) => {
            return Ok(vec![Violation {
                file,
                line: line_at(&src, err.span().map_or(0, |s| s.start)),
                table: "<unparsed>".into(),
                dep: "<manifest>".into(),
                reason: Reason::Unreadable(err.message().to_string()),
            }]);
        }
    };

    let mut out = Vec::new();
    visit_cargo(doc.get_ref(), &src, &file, &mut Vec::new(), &mut out);
    out.sort_by_key(|v| v.line);
    Ok(out)
}

/// Scans one Cargo configuration file for the two keys that substitute what
/// gets built: `[patch]`, which Cargo applies from config with the manifest's
/// format and lets WIN over the manifest's own patch, and `paths`, which swaps
/// a registry crate for a local directory. Every other config key chooses no
/// version, and reading it as a manifest would take a key that merely shares a
/// dependency table's name for one.
fn scan_cargo_config(root: &Path, path: &Path) -> Result<Vec<Violation>> {
    let src = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let file = relative(root, path);
    let doc = match DeTable::parse(&src) {
        Ok(doc) => doc,
        Err(err) => {
            return Ok(vec![Violation {
                file,
                line: line_at(&src, err.span().map_or(0, |s| s.start)),
                table: "<unparsed>".into(),
                dep: "<manifest>".into(),
                reason: Reason::Unreadable(err.message().to_string()),
            }]);
        }
    };

    let mut out = Vec::new();
    let unreadable = |value: &toml::Spanned<DeValue<'_>>, table: &str, why: String| Violation {
        file: file.clone(),
        line: line_at(&src, value.span().start),
        table: table.into(),
        dep: "<table>".into(),
        reason: Reason::Unreadable(why),
    };
    for (key, value) in doc.get_ref().iter() {
        match (&**key.get_ref(), value.get_ref()) {
            ("patch", DeValue::Table(sources)) => {
                visit_cargo(sources, &src, &file, &mut vec!["patch".into()], &mut out);
            }
            ("patch", other) => out.push(unreadable(
                value,
                "patch",
                format!("`patch` is {}, not a table", shape(other)),
            )),
            // A path override names a directory, pinned by its own bytes as a
            // `path` dependency is; only a shape Cargo would not read fails.
            ("paths", DeValue::Array(dirs))
                if dirs
                    .iter()
                    .all(|d| matches!(d.get_ref(), DeValue::String(_))) => {}
            ("paths", other) => out.push(unreadable(
                value,
                "paths",
                format!("`paths` is {}, not an array of strings", shape(other)),
            )),
            _ => {}
        }
    }
    out.sort_by_key(|v| v.line);
    Ok(out)
}

/// Walks the document carrying the key path, so a dependency table written
/// inside a VALUE is reached by the same rule as one a header named.
fn visit_cargo(
    table: &DeTable<'_>,
    src: &str,
    file: &Path,
    stack: &mut Vec<String>,
    out: &mut Vec<Violation>,
) {
    for (key, value) in table.iter() {
        stack.push(key.get_ref().to_string());
        // `[package.metadata]`/`[workspace.metadata]` are free-form by Cargo's
        // own definition, so a `dependencies` key below one is a tool's data.
        let opaque = stack.len() >= 2
            && matches!(stack[0].as_str(), "package" | "workspace")
            && stack[1] == "metadata";
        if opaque {
            stack.pop();
            continue;
        }
        let entry = entry_index(stack);
        match (entry, value.get_ref()) {
            // The path ends on an entry's name: this value IS a dependency entry.
            (Some(at), v) if at + 1 == stack.len() => {
                if let Some(reason) = classify_cargo(v) {
                    out.push(Violation {
                        file: file.to_path_buf(),
                        line: line_at(src, value.span().start),
                        table: stack[..at].join("."),
                        dep: stack[at].clone(),
                        reason,
                    });
                }
            }
            (_, DeValue::Table(nested)) => visit_cargo(nested, src, file, stack, out),
            // A dependency table, or a `[patch]` source, that is not a table:
            // Cargo refuses it, and this gate cannot say what it would build.
            (Some(_), other) if names_a_dependency_table(stack) => out.push(Violation {
                file: file.to_path_buf(),
                line: line_at(src, value.span().start),
                table: stack.join("."),
                dep: "<table>".into(),
                reason: Reason::Unreadable(format!(
                    "a dependency table is {}, not a table",
                    shape(other)
                )),
            }),
            _ => {}
        }
        stack.pop();
    }
}

/// Is this key path exactly where Cargo expects a table of dependency entries?
/// Only there does a non-table value mean an unreadable dependency table; a
/// feature that happens to be named `dev_dependencies` is not one.
fn names_a_dependency_table(parts: &[String]) -> bool {
    let p: Vec<&str> = parts.iter().map(String::as_str).collect();
    match p.as_slice() {
        ["patch"] | ["patch", _] | ["replace"] | ["workspace", "dependencies"] => true,
        [kind] | ["target", _, kind] => CARGO_KINDS.contains(kind),
        _ => false,
    }
}

/// The index at which a key path names ONE dependency entry, when the path
/// runs through a table of entries.
///
/// `[patch.<source>]` holds entries one level below its source, and
/// `[replace]` keys each entry by a package id; both are top-level only and
/// both substitute what gets built, so a moving source there is as unpinned as
/// one in `[dependencies]`. Everywhere else the OUTERMOST kind component
/// decides, and everything below it is a dependency NAME — Cargo lets a crate
/// be called `dependencies`, with `package` supplying the real name.
fn entry_index(parts: &[String]) -> Option<usize> {
    match parts.first().map(String::as_str) {
        Some("patch") => Some(2),
        Some("replace") => Some(1),
        _ => parts
            .iter()
            .position(|p| CARGO_KINDS.contains(&p.as_str()))
            .map(|at| at + 1),
    }
}

/// Classifies one dependency entry's value; `None` = acceptably pinned.
fn classify_cargo(value: &DeValue<'_>) -> Option<Reason> {
    match value {
        // The short form: the value IS the requirement.
        DeValue::String(req) => (!is_exact_cargo(req)).then(|| Reason::NotExact(req.to_string())),
        DeValue::Table(t) => {
            // Inherited: the requirement lives in `[workspace.dependencies]`,
            // which this same sweep reads in the root manifest.
            if matches!(
                t.get("workspace").map(|v| v.get_ref()),
                Some(DeValue::Boolean(true))
            ) {
                return None;
            }
            // A git source is decided by its ref BEFORE any `version`: an exact
            // version beside a moving branch still builds whichever commit the
            // branch names next, because the crate's version string need not
            // change when its commit does.
            if t.contains_key("git")
                && let Some(reason) = classify_git_ref(t)
            {
                return Some(reason);
            }
            match t.get("version").map(|v| v.get_ref()) {
                Some(DeValue::String(req)) => {
                    (!is_exact_cargo(req)).then(|| Reason::NotExact(req.to_string()))
                }
                // A requirement standing where Cargo demands a string.
                Some(other) => Some(Reason::Unreadable(format!(
                    "`version` is {}, not a string",
                    shape(other)
                ))),
                // No `version`: pinned by its own mechanism, or by nothing.
                None if t.contains_key("git") || t.contains_key("path") => None,
                None => Some(Reason::Unreadable(
                    "entry names neither a version, a git ref, nor a path".into(),
                )),
            }
        }
        other => Some(Reason::Unreadable(format!(
            "dependency entry is {}, not a string or table",
            shape(other)
        ))),
    }
}

/// Classifies a git dependency's ref; `None` = pinned to one commit.
///
/// A `tag` is accepted as the release pin this repository declares its owned
/// packages by. A `rev` is pinned only when it IS a commit id, spelled in full:
/// Cargo hands `rev` to git as any revision, so `rev = "main"` follows a branch
/// exactly as `branch = "main"` does, and a short hex string can name a branch
/// of the same spelling.
fn classify_git_ref(t: &DeTable<'_>) -> Option<Reason> {
    if t.contains_key("branch") {
        return Some(Reason::NotExact(
            "git dependency on a `branch`, which moves".into(),
        ));
    }
    match (
        t.get("tag").map(|v| v.get_ref()),
        t.get("rev").map(|v| v.get_ref()),
    ) {
        (Some(_), Some(_)) => Some(Reason::Unreadable(
            "git dependency names both `tag` and `rev`".into(),
        )),
        (Some(DeValue::String(_)), None) => None,
        (None, Some(DeValue::String(rev))) if is_commit_id(rev) => None,
        (None, Some(DeValue::String(rev))) => Some(Reason::NotExact(format!(
            "git `rev = \"{rev}\"` is not a full commit id, so it can name a ref that moves"
        ))),
        (Some(other), None) | (None, Some(other)) => Some(Reason::Unreadable(format!(
            "git ref is {}, not a string",
            shape(other)
        ))),
        (None, None) => Some(Reason::NotExact(
            "git dependency with no `tag` or `rev` follows the default branch, which moves".into(),
        )),
    }
}

/// A full git object id: 40 hex digits (SHA-1) or 64 (SHA-256).
fn is_commit_id(rev: &str) -> bool {
    matches!(rev.len(), 40 | 64) && rev.bytes().all(|b| b.is_ascii_hexdigit())
}

fn shape(v: &DeValue<'_>) -> &'static str {
    match v {
        DeValue::String(_) => "a string",
        DeValue::Integer(_) => "an integer",
        DeValue::Float(_) => "a float",
        DeValue::Boolean(_) => "a boolean",
        DeValue::Datetime(_) => "a datetime",
        DeValue::Array(_) => "an array",
        DeValue::Table(_) => "a table",
    }
}

// -------------------------------------------------------------------- the npm side

/// Every `pnpm-workspace.yaml` the walk reached, keyed by its path relative to
/// the swept root, with what its reader made of it.
type Workspaces = BTreeMap<PathBuf, Parsed>;
type Parsed = std::result::Result<pnpm_ws::Workspace, pnpm_ws::Error>;

/// The workspace file a `catalog:` spec resolves through, if any governs.
type Catalog<'a> = Option<&'a Parsed>;

/// The `pnpm-workspace.yaml` governing a `package.json`: the nearest one at or
/// above its directory, which is where pnpm finds the workspace a package
/// belongs to. Only files inside the swept root count.
fn governing_workspace<'w>(file: &Path, workspaces: &'w Workspaces) -> Catalog<'w> {
    file.ancestors()
        .skip(1)
        .find_map(|dir| workspaces.get(&dir.join(PNPM_WORKSPACE)))
}

/// Scans one `package.json`. Anything that is not an object of string maps at
/// a field that chooses a version is reported: the gate cannot say what it
/// would install.
fn scan_npm(root: &Path, path: &Path, workspaces: &Workspaces) -> Result<Vec<Violation>> {
    let src = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let file = relative(root, path);
    let catalog = governing_workspace(&file, workspaces);

    let doc = match json::parse(&src) {
        Ok(doc) => doc,
        Err(err) => {
            return Ok(vec![Violation {
                file,
                line: line_at(&src, err.at),
                table: "<unparsed>".into(),
                dep: "<manifest>".into(),
                reason: Reason::Unreadable(err.why),
            }]);
        }
    };

    let json::Value::Object(root_obj, _) = &doc else {
        return Ok(vec![Violation {
            file,
            line: 1,
            table: "<unparsed>".into(),
            dep: "<manifest>".into(),
            reason: Reason::Unreadable("top level is not an object".into()),
        }]);
    };

    let mut sink = NpmSink {
        file: &file,
        src: &src,
        catalog,
        out: Vec::new(),
    };
    for field in NPM_FIELDS {
        if let Some(value) = sink.field(root_obj, field, field) {
            sink.entries(value, field, Role::Dependency, false);
        }
    }
    // npm's `overrides` nests: an object value scopes overrides below a package.
    if let Some(value) = sink.field(root_obj, "overrides", "overrides") {
        sink.entries(value, "overrides", Role::Override, true);
    }
    if let Some(value) = sink.field(root_obj, "resolutions", "resolutions") {
        sink.entries(value, "resolutions", Role::Override, false);
    }
    if let Some(pnpm) = sink.field(root_obj, "pnpm", "pnpm") {
        match pnpm {
            json::Value::Object(fields, _) => {
                if let Some(value) = sink.field(fields, "overrides", "pnpm.overrides") {
                    sink.entries(value, "pnpm.overrides", Role::Override, false);
                }
                if let Some(value) =
                    sink.field(fields, "packageExtensions", "pnpm.packageExtensions")
                {
                    sink.push(
                        value.at(),
                        "pnpm.packageExtensions",
                        "<field>",
                        Reason::Unreadable(
                            "adds dependency ranges to other packages, which this gate does not \
                             rule on"
                                .into(),
                        ),
                    );
                }
            }
            other => sink.push(
                other.at(),
                "pnpm",
                "<field>",
                Reason::Unreadable("`pnpm` is not an object".into()),
            ),
        }
    }
    let mut out = sink.out;
    out.sort_by_key(|v| v.line);
    Ok(out)
}

/// Collects one `package.json`'s violations.
struct NpmSink<'a> {
    file: &'a Path,
    src: &'a str,
    catalog: Catalog<'a>,
    out: Vec<Violation>,
}

impl NpmSink<'_> {
    fn push(&mut self, at: usize, table: &str, dep: &str, reason: Reason) {
        self.out.push(Violation {
            file: self.file.to_path_buf(),
            line: line_at(self.src, at),
            table: table.into(),
            dep: dep.into(),
            reason,
        });
    }

    /// The ONE value of `key` in `obj`. A key written twice is reported and
    /// read as absent: npm and pnpm (`JSON.parse`) keep the LAST copy, so a
    /// reader that picks either copy can rule on bytes that are not installed.
    fn field<'v>(
        &mut self,
        obj: &'v [(String, json::Value)],
        key: &str,
        table: &str,
    ) -> Option<&'v json::Value> {
        let mut copies = obj.iter().filter(|(k, _)| k == key).map(|(_, v)| v);
        let first = copies.next()?;
        match copies.next_back() {
            None => Some(first),
            Some(last) => {
                self.push(
                    last.at(),
                    table,
                    "<field>",
                    Reason::Unreadable(format!("`{key}` is written more than once")),
                );
                None
            }
        }
    }

    /// Rules on every entry of a field that maps package names to specs.
    /// `nested` admits npm's object-valued overrides, walked to every leaf.
    fn entries(&mut self, value: &json::Value, table: &str, role: Role, nested: bool) {
        let json::Value::Object(entries, _) = value else {
            self.push(
                value.at(),
                table,
                "<field>",
                Reason::Unreadable("dependency field is not an object".into()),
            );
            return;
        };
        for (i, (dep, spec)) in entries.iter().enumerate() {
            if entries[..i].iter().any(|(k, _)| k == dep) {
                self.push(
                    spec.at(),
                    table,
                    dep,
                    Reason::Unreadable("named more than once in this field".into()),
                );
                continue;
            }
            match spec {
                json::Value::String(req, at) => {
                    if let Some(reason) = classify_npm(req, dep, role, self.catalog) {
                        self.push(*at, table, dep, reason);
                    }
                }
                json::Value::Object(..) if nested => {
                    self.entries(spec, &format!("{table}.{dep}"), role, true);
                }
                _ => self.push(
                    spec.at(),
                    table,
                    dep,
                    Reason::Unreadable("requirement is not a string".into()),
                ),
            }
        }
    }
}

// ------------------------------------------------------------ the pnpm workspace

/// Rules on one `pnpm-workspace.yaml`: an unreadable file is ONE violation, and
/// every override and catalog entry of a readable one is classified.
fn scan_pnpm_workspace(file: &Path, parsed: &Parsed) -> Vec<Violation> {
    let ws = match parsed {
        Ok(ws) => ws,
        Err(err) => {
            return vec![Violation {
                file: file.to_path_buf(),
                line: err.line,
                table: "<unparsed>".into(),
                dep: "<manifest>".into(),
                reason: Reason::Unreadable(err.why.clone()),
            }];
        }
    };
    ws.entries
        .iter()
        .filter_map(|e| {
            let role = if e.catalog.is_some() {
                Role::Catalog
            } else {
                Role::Override
            };
            classify_npm(&e.value, &e.name, role, None).map(|reason| Violation {
                file: file.to_path_buf(),
                line: e.line,
                table: e.table.clone(),
                dep: e.name.clone(),
                reason,
            })
        })
        .collect()
}

// ----------------------------------------------------------------- the ratchet

/// An exemption row the tree no longer needs: its entry became exact, or the
/// entry is gone. Either way the row now excuses nothing and must be deleted,
/// so the list can only ever shrink.
fn stale_exemptions(
    found: &[Violation],
    present: &[PathBuf],
    exempt: &[Exemption],
) -> Vec<Violation> {
    let mut out = Vec::new();
    for ex in exempt {
        let file = PathBuf::from(ex.file);
        if found.iter().any(|v| ex.excuses(v)) {
            continue;
        }
        out.push(Violation {
            file,
            line: 1,
            table: if present.contains(&PathBuf::from(ex.file)) {
                "<exempt>".into()
            } else {
                "<exempt: manifest absent>".into()
            },
            dep: ex.dep.into(),
            reason: Reason::StaleExemption(ex.why),
        });
    }
    out
}

/// Drops the entries `exempt` excuses, leaving what the gate must report.
fn apply_exemptions(violations: Vec<Violation>, exempt: &[Exemption]) -> Vec<Violation> {
    violations
        .into_iter()
        .filter(|v| !exempt.iter().any(|ex| ex.excuses(v)))
        .collect()
}

// -------------------------------------------------------------------- the walk

/// Every manifest of one filename the walk reaches, sorted. "Every" is bounded
/// by [`SKIPPED_DIRS`] and by the tree: this descends, it never resolves
/// `members`, so a member declared outside the root is not reached. An entry's
/// OWN `file_type` decides, so a symlinked directory is not descended and a link
/// back up cannot loop the walk.
pub(crate) fn manifests(root: &Path, name: &str) -> Result<Vec<PathBuf>> {
    Ok(walk(root, name)?.1)
}

/// The Cargo configuration files a build in any directory the walk reaches
/// would load: `.cargo/config.toml`, and the legacy `.cargo/config` Cargo
/// still reads. The walk never enters a dot directory, so these are looked up
/// by name beside every directory it does enter.
fn cargo_configs(root: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for dir in walk(root, "Cargo.toml")?.0 {
        for name in ["config.toml", "config"] {
            let path = dir.join(".cargo").join(name);
            if path.is_file() {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The walk behind [`manifests`]: every directory it enters, and every file
/// named `name` in one.
fn walk(root: &Path, name: &str) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut dirs = Vec::new();
    let mut out = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        dirs.push(dir.clone());
        let entries =
            std::fs::read_dir(&dir).with_context(|| format!("read_dir {}", dir.display()))?;
        for entry in entries {
            let entry = entry.with_context(|| format!("read_dir {}", dir.display()))?;
            let path = entry.path();
            let kind = entry
                .file_type()
                .with_context(|| format!("file_type {}", path.display()))?;
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            if kind.is_dir() {
                if !is_skipped_dir(file_name) {
                    pending.push(path);
                }
            } else if file_name == name {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok((dirs, out))
}

/// A directory the walk does not enter.
///
/// A DOT directory is tool state, not a manifest location of this repository
/// — the one build input inside one, Cargo's `.cargo/config.toml`, is looked
/// up by name by [`cargo_configs`] instead of by descending: `.git`
/// is an object store and `.codex`/`.claude` are caches that hold third-party
/// plugin manifests with ranges nobody here may rewrite. Measured — a walk
/// without this rule swept nine `.codex` plugin manifests and reported their
/// pins as this repository's debt.
///
/// `target-*` siblings are the same build output as `target` under another name,
/// so both are matched by rule rather than by a list of spellings seen so far.
fn is_skipped_dir(name: &str) -> bool {
    name.starts_with('.') || SKIPPED_DIRS.contains(&name) || name.starts_with("target-")
}

fn relative(root: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(root).unwrap_or(path).to_path_buf()
}

/// The 1-based line a byte offset falls on.
fn line_at(src: &str, at: usize) -> usize {
    src[..at.min(src.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1
}

/// A reader for the part of `pnpm-workspace.yaml` that chooses versions:
/// `overrides`, `catalog` and `catalogs`.
///
/// It is NOT a YAML parser, and it does not pretend to be one. It reads the
/// block-mapping shape those three keys take — `name: version` lines at one
/// indent, plain or simply quoted — and REFUSES everything else it meets: a
/// flow collection, an anchor, an alias, a merge key (as a key or through an
/// alias), a tag, an escape, a
/// multi-line scalar, a document marker, a duplicate key, a tab in the
/// indentation. A refusal names the line. That is the trade: a subset reader
/// that fails loud on the rest is sound, where a subset reader that skips what
/// it does not understand reports the rest as clean.
///
/// Other top-level keys are stepped over, but only by shapes this reader can
/// bound — so no bytes that belong to a ruled key can hide inside one.
mod pnpm_ws {
    /// One `name: version` entry of a ruled key.
    pub struct Entry {
        /// The key path it sits under, as a violation names it.
        pub table: String,
        /// The catalog it belongs to (`default` for `catalog`), or `None` for
        /// an override.
        pub catalog: Option<String>,
        pub name: String,
        pub value: String,
        pub line: usize,
    }

    pub struct Workspace {
        pub entries: Vec<Entry>,
    }

    impl Workspace {
        pub fn has_catalog_entry(&self, catalog: &str, name: &str) -> bool {
            self.entries
                .iter()
                .any(|e| e.catalog.as_deref() == Some(catalog) && e.name == name)
        }
    }

    /// Where a read was refused, and why.
    pub struct Error {
        pub line: usize,
        pub why: String,
    }

    /// The top-level keys whose entries choose a version.
    const RULED: [&str; 3] = ["overrides", "catalog", "catalogs"];

    /// A top-level key that injects dependency ranges into other packages,
    /// which this gate does not rule on — refused rather than stepped over.
    const REFUSED: [&str; 1] = ["packageExtensions"];

    /// Characters that open a YAML construct other than a plain scalar.
    const INDICATORS: [char; 19] = [
        '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@',
        '`',
    ];

    pub fn parse(src: &str) -> Result<Workspace, Error> {
        let src = src.strip_prefix('\u{feff}').unwrap_or(src);
        let mut entries: Vec<Entry> = Vec::new();
        let mut top_keys: Vec<String> = Vec::new();
        let mut catalogs: Vec<String> = Vec::new();
        let mut section: Option<String> = None;
        let mut outer: Option<usize> = None;
        let mut inner: Option<usize> = None;
        let mut current_catalog: Option<String> = None;

        for (i, raw) in lines(src).enumerate() {
            let line = i + 1;
            let fail = |why: String| Error { line, why };
            let body = raw.trim_start_matches(' ');
            let indent = raw.len() - body.len();
            if body.is_empty() || body.starts_with('#') {
                continue;
            }
            if body.starts_with('\t') {
                return Err(fail("a tab in the indentation".into()));
            }
            let is_item = body == "-" || body.starts_with("- ");

            if indent == 0 {
                if is_item {
                    // A sequence written at the key's own column belongs to it.
                    match section.as_deref() {
                        Some(key) if !RULED.contains(&key) => continue,
                        _ => {
                            return Err(fail(
                                "a sequence item where no stepped-over key owns it".into(),
                            ));
                        }
                    }
                }
                let (key, rest) = key_line(body)
                    .ok_or_else(|| fail("a top-level line that is not `key: value`".into()))?;
                if top_keys.contains(&key) {
                    return Err(fail(format!("`{key}` is written more than once")));
                }
                top_keys.push(key.clone());
                // pnpm merges a `<<` block into the document, so a ruled key
                // written beneath one is live; stepping over it would read
                // that key's entries as absent.
                if key == "<<" {
                    return Err(fail(
                        "a `<<` merge key, which can carry a ruled key in from its block".into(),
                    ));
                }
                if REFUSED.contains(&key.as_str()) {
                    return Err(fail(format!(
                        "`{key}` adds dependency ranges to other packages, which this gate does \
                         not rule on"
                    )));
                }
                if RULED.contains(&key.as_str()) {
                    if scalar(rest).map_err(fail)?.is_some() {
                        return Err(fail(format!(
                            "`{key}` must be a block mapping of `name: version` lines"
                        )));
                    }
                    if key == "catalog" {
                        claim_catalog(&mut catalogs, "default").map_err(fail)?;
                    }
                } else {
                    stepped_over_value(rest).map_err(fail)?;
                }
                section = Some(key);
                outer = None;
                inner = None;
                current_catalog = None;
                continue;
            }

            let Some(key) = section.as_deref() else {
                return Err(fail("an indented line before any key".into()));
            };
            if !RULED.contains(&key) {
                continue;
            }
            if is_item {
                return Err(fail(
                    "a sequence where a mapping of versions belongs".into(),
                ));
            }
            let (name, rest) = key_line(body)
                .ok_or_else(|| fail("an entry that is not `name: version`".into()))?;
            let value = scalar(rest).map_err(fail)?;
            let outer_indent = *outer.get_or_insert(indent);

            let (table, catalog) = if key == "catalogs" {
                if indent == outer_indent {
                    if value.is_some() {
                        return Err(fail(format!(
                            "catalog `{name}` must be a block mapping of `name: version` lines"
                        )));
                    }
                    claim_catalog(&mut catalogs, &name).map_err(fail)?;
                    current_catalog = Some(name);
                    inner = None;
                    continue;
                }
                let Some(cat) = current_catalog.clone() else {
                    return Err(fail("a catalog entry before any catalog name".into()));
                };
                if indent < outer_indent || indent != *inner.get_or_insert(indent) {
                    return Err(fail("indentation this reader cannot place".into()));
                }
                (format!("catalogs.{cat}"), Some(cat))
            } else {
                if indent != outer_indent {
                    return Err(fail("a line nested below a `name: version` entry".into()));
                }
                let catalog = (key == "catalog").then(|| "default".to_string());
                (key.to_string(), catalog)
            };

            let Some(value) = value else {
                return Err(fail(format!("`{name}` names no version")));
            };
            if entries.iter().any(|e| e.table == table && e.name == name) {
                return Err(fail(format!(
                    "`{name}` is written more than once in `{table}`"
                )));
            }
            entries.push(Entry {
                table,
                catalog,
                name,
                value,
                line,
            });
        }
        Ok(Workspace { entries })
    }

    /// The document's lines, split on every YAML line break: CRLF, LF and a
    /// lone CR. `str::lines` knows only the first two, so a lone CR would join
    /// lines pnpm reads apart, and a ruled key could ride inside another
    /// key's value unseen.
    fn lines(src: &str) -> impl Iterator<Item = &str> {
        let mut rest = Some(src).filter(|s| !s.is_empty());
        std::iter::from_fn(move || {
            let s = rest?;
            let Some(at) = s.find(['\r', '\n']) else {
                rest = None;
                return Some(s);
            };
            let width = if s[at..].starts_with("\r\n") { 2 } else { 1 };
            rest = Some(&s[at + width..]).filter(|r| !r.is_empty());
            Some(&s[..at])
        })
    }

    /// pnpm refuses a catalog named twice — `catalog` IS `catalogs.default` —
    /// and so does this reader.
    fn claim_catalog(seen: &mut Vec<String>, name: &str) -> Result<(), String> {
        if seen.iter().any(|s| s == name) {
            return Err(format!("catalog `{name}` is declared more than once"));
        }
        seen.push(name.to_string());
        Ok(())
    }

    /// Splits `key: rest`, where the key is plain or simply quoted. `None` for
    /// any other shape.
    fn key_line(s: &str) -> Option<(String, &str)> {
        let (key, after) = if let Some(q) = s.strip_prefix('"') {
            let end = q.find('"')?;
            if q[..end].contains('\\') {
                return None;
            }
            (q[..end].to_string(), &q[end + 1..])
        } else if let Some(q) = s.strip_prefix('\'') {
            let end = q.find('\'')?;
            if q[end + 1..].starts_with('\'') {
                return None;
            }
            (q[..end].to_string(), &q[end + 1..])
        } else {
            if s.starts_with(INDICATORS) {
                return None;
            }
            let end = s
                .find(": ")
                .or_else(|| s.ends_with(':').then(|| s.len() - 1))?;
            let key = s[..end].trim_end();
            if key.is_empty() || key.contains(" #") {
                return None;
            }
            (key.to_string(), &s[end..])
        };
        let rest = after.trim_start_matches(' ').strip_prefix(':')?;
        (rest.is_empty() || rest.starts_with(' ')).then_some((key, rest))
    }

    /// The scalar after a key's colon: `None` when the line opens a block, the
    /// value when it is plain or simply quoted, a refusal for anything else.
    fn scalar(rest: &str) -> Result<Option<String>, String> {
        let s = rest.trim_start_matches(' ');
        if s.is_empty() || s.starts_with('#') {
            return Ok(None);
        }
        let (value, tail) = if let Some(q) = s.strip_prefix('"') {
            let end = q
                .find('"')
                .ok_or("a double-quoted value that does not close on its line")?;
            if q[..end].contains('\\') {
                return Err("an escape in a double-quoted value".into());
            }
            (q[..end].to_string(), &q[end + 1..])
        } else if let Some(q) = s.strip_prefix('\'') {
            let end = q
                .find('\'')
                .ok_or("a single-quoted value that does not close on its line")?;
            if q[end + 1..].starts_with('\'') {
                return Err("a `''` escape in a single-quoted value".into());
            }
            (q[..end].to_string(), &q[end + 1..])
        } else {
            if s.starts_with(INDICATORS) {
                return Err(format!(
                    "a value opening with `{}`, which this reader does not read",
                    s.chars().next().unwrap_or(' ')
                ));
            }
            let v = s.find(" #").map_or(s, |at| &s[..at]).trim_end();
            if v.contains(": ") || v.ends_with(':') {
                return Err("a plain value holding `: `".into());
            }
            (v.to_string(), "")
        };
        let tail = tail.trim_start_matches(' ');
        if !(tail.is_empty() || tail.starts_with('#')) {
            return Err("bytes after a quoted value".into());
        }
        Ok(Some(value))
    }

    /// A stepped-over key's value is accepted only in a shape whose extent this
    /// reader knows: a scalar on its own line, a block (its lines are indented,
    /// so the next column-0 line ends it), or a flow collection that closes on
    /// the same line. An anchor, alias, tag or merge could carry a ruled key's
    /// content in from elsewhere, so each is refused.
    fn stepped_over_value(rest: &str) -> Result<(), String> {
        let s = rest.trim_start_matches(' ');
        let s = s.find(" #").map_or(s, |at| &s[..at]).trim_end();
        if s.starts_with(['[', '{']) {
            return flow_closes(s)
                .then_some(())
                .ok_or_else(|| "a flow collection that does not close on its line".into());
        }
        let block_header =
            s.starts_with(['|', '>']) && s[1..].chars().all(|c| matches!(c, '+' | '-' | '1'..='9'));
        if block_header {
            return Ok(());
        }
        scalar(rest).map(|_| ())
    }

    /// Does a flow collection close on this line, outside quotes, with nothing
    /// after it?
    fn flow_closes(s: &str) -> bool {
        let mut depth = 0usize;
        let mut quote: Option<char> = None;
        for (i, c) in s.char_indices() {
            match (quote, c) {
                (Some(q), c) if c == q => quote = None,
                (Some(_), '\\') => return false,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '&' | '*' | '!') => return false,
                (None, '[' | '{') => depth += 1,
                (None, ']' | '}') => {
                    depth = match depth.checked_sub(1) {
                        Some(d) => d,
                        None => return false,
                    };
                    if depth == 0 {
                        return s[i + 1..].trim().is_empty();
                    }
                }
                (None, _) => {}
            }
        }
        false
    }
}

/// A complete JSON reader, written here because `xtask` carries `anyhow` and
/// `toml` only and acquiring a dependency is not a builder's to do. Complete
/// rather than a `package.json`-shaped subset: a reader that understands part of
/// the grammar reports the rest as clean, which is the failure mode this gate
/// exists to prevent.
mod json {
    /// Where a read failed, and why.
    pub struct Error {
        pub at: usize,
        pub why: String,
    }

    /// A JSON value, each carrying the byte offset it starts at so a violation
    /// can name the line a reader will find it on.
    ///
    /// The shapes this gate rules on keep their contents; the rest keep only
    /// their offset, because a `package.json` field that is a number or an array
    /// where a requirement belongs is reported by its POSITION and its shape. It
    /// is still fully PARSED — skipping the parse is how a reader mistakes the
    /// bytes after a malformed value for the document.
    pub enum Value {
        Scalar(usize),
        String(String, usize),
        Array(usize),
        Object(Vec<(String, Value)>, usize),
    }

    impl Value {
        pub fn at(&self) -> usize {
            match self {
                Value::Scalar(at)
                | Value::String(_, at)
                | Value::Array(at)
                | Value::Object(_, at) => *at,
            }
        }
    }

    pub fn parse(src: &str) -> Result<Value, Error> {
        let b = src.as_bytes();
        let mut i = 0;
        let v = value(b, &mut i)?;
        ws(b, &mut i);
        if i != b.len() {
            return Err(Error {
                at: i,
                why: "trailing bytes after the top-level value".into(),
            });
        }
        Ok(v)
    }

    fn ws(b: &[u8], i: &mut usize) {
        while *i < b.len() && matches!(b[*i], b' ' | b'\t' | b'\n' | b'\r') {
            *i += 1;
        }
    }

    fn value(b: &[u8], i: &mut usize) -> Result<Value, Error> {
        ws(b, i);
        let at = *i;
        match b.get(*i) {
            Some(b'{') => object(b, i, at),
            Some(b'[') => array(b, i, at),
            Some(b'"') => Ok(Value::String(string(b, i)?, at)),
            Some(b't') => lit(b, i, b"true").map(|_| Value::Scalar(at)),
            Some(b'f') => lit(b, i, b"false").map(|_| Value::Scalar(at)),
            Some(b'n') => lit(b, i, b"null").map(|_| Value::Scalar(at)),
            Some(c) if *c == b'-' || c.is_ascii_digit() => number(b, i).map(|_| Value::Scalar(at)),
            Some(_) => Err(Error {
                at,
                why: "not a JSON value".into(),
            }),
            None => Err(Error {
                at,
                why: "input ended where a value was expected".into(),
            }),
        }
    }

    fn lit(b: &[u8], i: &mut usize, want: &[u8]) -> Result<(), Error> {
        if b[*i..].starts_with(want) {
            *i += want.len();
            Ok(())
        } else {
            Err(Error {
                at: *i,
                why: "malformed literal".into(),
            })
        }
    }

    fn number(b: &[u8], i: &mut usize) -> Result<(), Error> {
        let start = *i;
        if b.get(*i) == Some(&b'-') {
            *i += 1;
        }
        let digits = |b: &[u8], i: &mut usize| {
            let s = *i;
            while *i < b.len() && b[*i].is_ascii_digit() {
                *i += 1;
            }
            *i > s
        };
        if !digits(b, i) {
            return Err(Error {
                at: start,
                why: "number has no integer part".into(),
            });
        }
        if b.get(*i) == Some(&b'.') {
            *i += 1;
            if !digits(b, i) {
                return Err(Error {
                    at: start,
                    why: "number has no fractional digits".into(),
                });
            }
        }
        if matches!(b.get(*i), Some(b'e' | b'E')) {
            *i += 1;
            if matches!(b.get(*i), Some(b'+' | b'-')) {
                *i += 1;
            }
            if !digits(b, i) {
                return Err(Error {
                    at: start,
                    why: "number has no exponent digits".into(),
                });
            }
        }
        Ok(())
    }

    fn string(b: &[u8], i: &mut usize) -> Result<String, Error> {
        let at = *i;
        *i += 1; // opening quote
        let mut out = String::new();
        loop {
            match b.get(*i) {
                None => {
                    return Err(Error {
                        at,
                        why: "string is not closed".into(),
                    });
                }
                Some(b'"') => {
                    *i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    *i += 1;
                    let c = b.get(*i).copied().ok_or(Error {
                        at,
                        why: "escape at end of input".into(),
                    })?;
                    *i += 1;
                    match c {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hex = b.get(*i..*i + 4).ok_or(Error {
                                at,
                                why: "truncated \\u escape".into(),
                            })?;
                            let s = std::str::from_utf8(hex).map_err(|_| Error {
                                at,
                                why: "\\u escape is not ascii".into(),
                            })?;
                            let n = u32::from_str_radix(s, 16).map_err(|_| Error {
                                at,
                                why: "\\u escape is not hex".into(),
                            })?;
                            *i += 4;
                            // A lone surrogate cannot become a char; it is not a
                            // version either, so the manifest reads as unreadable.
                            out.push(char::from_u32(n).ok_or(Error {
                                at,
                                why: "\\u escape names no character".into(),
                            })?);
                        }
                        _ => {
                            return Err(Error {
                                at,
                                why: "unknown escape".into(),
                            });
                        }
                    }
                }
                Some(_) => {
                    // Copy one whole UTF-8 scalar, so a multi-byte character is
                    // not split into invalid halves.
                    let rest = std::str::from_utf8(&b[*i..]).map_err(|_| Error {
                        at,
                        why: "string holds invalid utf-8".into(),
                    })?;
                    let c = rest.chars().next().expect("non-empty");
                    out.push(c);
                    *i += c.len_utf8();
                }
            }
        }
    }

    fn array(b: &[u8], i: &mut usize, at: usize) -> Result<Value, Error> {
        *i += 1;
        ws(b, i);
        if b.get(*i) == Some(&b']') {
            *i += 1;
            return Ok(Value::Array(at));
        }
        loop {
            // Parsed and dropped: no dependency field is an array, but the bytes
            // must still be consumed by the grammar or the document is misread.
            value(b, i)?;
            ws(b, i);
            match b.get(*i) {
                Some(b',') => *i += 1,
                Some(b']') => {
                    *i += 1;
                    return Ok(Value::Array(at));
                }
                _ => {
                    return Err(Error {
                        at: *i,
                        why: "expected `,` or `]`".into(),
                    });
                }
            }
        }
    }

    fn object(b: &[u8], i: &mut usize, at: usize) -> Result<Value, Error> {
        *i += 1;
        let mut out = Vec::new();
        ws(b, i);
        if b.get(*i) == Some(&b'}') {
            *i += 1;
            return Ok(Value::Object(out, at));
        }
        loop {
            ws(b, i);
            if b.get(*i) != Some(&b'"') {
                return Err(Error {
                    at: *i,
                    why: "object key is not a string".into(),
                });
            }
            let key = string(b, i)?;
            ws(b, i);
            if b.get(*i) != Some(&b':') {
                return Err(Error {
                    at: *i,
                    why: "expected `:` after an object key".into(),
                });
            }
            *i += 1;
            out.push((key, value(b, i)?));
            ws(b, i);
            match b.get(*i) {
                Some(b',') => *i += 1,
                Some(b'}') => {
                    *i += 1;
                    return Ok(Value::Object(out, at));
                }
                _ => {
                    return Err(Error {
                        at: *i,
                        why: "expected `,` or `}`".into(),
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    // ------------------------------------------------------------ the grammar

    /// The whole point: the test RANGES over the grammar. Every one of these
    /// admits more than one version, and a check keyed on `^` passes most.
    #[test]
    fn every_inexact_cargo_spelling_fails() {
        for req in [
            "1.2.3",
            "^1.2.3",
            "~1.2.3",
            "~1.2",
            ">=1.0, <2.0",
            ">1.2.3",
            "<=1.2.3",
            "1.*",
            "1.2.*",
            "*",
            "",
            "1",
            "1.2",
            "=1",
            "=1.2",
            "=1.*",
            "=1.2.x",
            "latest",
            "=1.2.3, =1.2.3",
            "= 1.2.3, <2",
            "=1.2.3-",
            "=a.b.c",
        ] {
            assert!(!is_exact_cargo(req), "{req:?} must not read as exact");
        }
    }

    /// …and the forms that DO name one version are accepted, or the gate is
    /// just a refusal machine.
    #[test]
    fn exact_cargo_spellings_pass() {
        for req in [
            "=1.2.3",
            "= 1.2.3",
            " =1.2.3 ",
            "=0.0.1",
            "=1.2.3-rc.1",
            "=1.1.2+spec-1.1.0",
            "=1.2.3-alpha+build.5",
        ] {
            assert!(is_exact_cargo(req), "{req:?} must read as exact");
        }
    }

    /// The npm grammar, same treatment — exact is the BARE version, so every
    /// operator, range, wildcard, dist-tag and url form fails.
    #[test]
    fn every_inexact_npm_spelling_fails() {
        for req in [
            "^1.2.3",
            "~1.2.3",
            ">=1.2.3",
            ">=1.0.0 <2.0.0",
            "1.2.x",
            "1.x",
            "*",
            "",
            "1",
            "1.2",
            "latest",
            "next",
            "1.2.3 || 2.0.0",
            "1.2.3 - 2.0.0",
            "=1.2.3",
            "v1.2.3",
            "github:foo/bar",
            "https://example.test/x.tgz",
            "npm:other@^1.2.3",
        ] {
            assert!(!is_exact_npm(req), "{req:?} must not read as exact");
        }
    }

    #[test]
    fn exact_npm_spellings_pass() {
        for req in ["1.2.3", "0.0.1", "19.2.7", "1.2.3-rc.1", "1.2.3+build.5"] {
            assert!(is_exact_npm(req), "{req:?} must read as exact");
        }
    }

    // -------------------------------------------------------------- the cargo side

    /// The oracle: a caret dependency is flagged, naming its table and line.
    #[test]
    fn flags_a_caret_cargo_dependency() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[dependencies]\nserde = \"1.0\"\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].line, 2);
        assert_eq!(v[0].table, "dependencies");
        assert_eq!(v[0].dep, "serde");
        assert_eq!(v[0].reason, Reason::NotExact("1.0".into()));
    }

    /// The exact form stays silent, in both the short and the table spelling.
    #[test]
    fn does_not_flag_an_exact_cargo_dependency() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[dependencies]\nserde = \"=1.0.229\"\ntokio = { version = \"=1.52.3\", features = [\"fs\"] }\n",
        );
        write_npm(dir.path());

        assert_eq!(sweep(dir.path()), vec![]);
    }

    /// The root manifest's own tokio spelling — an inline table in
    /// `[workspace.dependencies]` whose `version` is a two-component caret —
    /// is a range the grammar reports.
    #[test]
    fn flags_an_inline_table_workspace_range() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[workspace.dependencies]\ntokio = { version = \"1.52\", features = [\"rt-multi-thread\", \"macros\"] }\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].line, 2);
        assert_eq!(v[0].table, "workspace.dependencies");
        assert_eq!(v[0].dep, "tokio");
        assert_eq!(v[0].reason, Reason::NotExact("1.52".into()));
    }

    /// Dev and build tables are dependency tables too — a test-only range still
    /// lets a resolver pick what the suite runs against.
    #[test]
    fn flags_dev_and_build_dependencies() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[dev-dependencies]\ntempfile = \"3\"\n\n[build-dependencies]\ncc = \"^1\"\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 2, "{v:?}");
        assert_eq!(v[0].table, "dev-dependencies");
        assert_eq!(v[1].table, "build-dependencies");
    }

    /// A platform-gated table splits on the kind, not on the `cfg`'s own dots.
    #[test]
    fn flags_a_target_gated_dependency() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[target.'cfg(unix)'.dependencies]\nlibc = \"0.2\"\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].dep, "libc");
    }

    /// `[workspace.dependencies]` is where the inherited pins live, so a range
    /// there reaches every member.
    #[test]
    fn flags_a_workspace_dependency() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[workspace]\nmembers = []\n\n[workspace.dependencies]\nserde = \"1.0.228\"\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].table, "workspace.dependencies");
    }

    /// Inheritance names no requirement of its own; the root table is what this
    /// gate holds to the rule.
    #[test]
    fn does_not_flag_a_workspace_inheritance() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[dependencies]\nserde = { workspace = true, features = [\"derive\"] }\n",
        );
        write_npm(dir.path());

        assert_eq!(sweep(dir.path()), vec![]);
    }

    /// A path dependency is pinned by a directory, and a git dependency by an
    /// immutable ref — both decided by an explicit arm.
    #[test]
    fn does_not_flag_a_path_or_tagged_git_dependency() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[dependencies]\na = { path = \"../a\" }\nb = { git = \"https://x.test/b\", tag = \"v1\" }\nc = { git = \"https://x.test/c\", rev = \"0123456789abcdef0123456789abcdef01234567\" }\n",
        );
        write_npm(dir.path());

        assert_eq!(sweep(dir.path()), vec![]);
    }

    /// A git dependency with no immutable ref tracks a BRANCH, so what it
    /// builds moves — the one shape the git arm must still refuse.
    #[test]
    fn flags_a_branch_tracking_git_dependency() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[dependencies]\nb = { git = \"https://x.test/b\", branch = \"main\" }\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(matches!(v[0].reason, Reason::NotExact(_)));
    }

    /// A manifest the reader refuses is REPORTED: an edge this gate cannot read
    /// is not a pinned one, and staying silent would let a manifest be written
    /// so as to silence the gate.
    #[test]
    fn reports_an_unparsable_manifest() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[dependencies\nserde = \"=1.0.0\"\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(matches!(v[0].reason, Reason::Unreadable(_)));
        assert!(check_with(dir.path(), &[]).is_err());
    }

    /// A requirement standing where Cargo demands a string is unreadable, not
    /// absent — the shape Cargo refuses is the shape this gate cannot classify.
    #[test]
    fn reports_a_non_string_requirement() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[dependencies]\na = { version = 1 }\nb = 2\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|x| matches!(x.reason, Reason::Unreadable(_))));
    }

    /// An entry naming no version, no git ref and no path pins nothing at all.
    #[test]
    fn reports_an_entry_naming_no_source() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[dependencies]\na = { features = [\"x\"] }\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(matches!(v[0].reason, Reason::Unreadable(_)));
    }

    /// `[package.metadata]` is free-form by Cargo's definition, so a
    /// `dependencies` key below one is a tool's own data, not an edge.
    #[test]
    fn does_not_read_a_metadata_subtree_as_a_dependency_table() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[package.metadata.mytool.dependencies]\nanything = \"^1\"\n",
        );
        write_npm(dir.path());

        assert_eq!(sweep(dir.path()), vec![]);
    }

    /// A dependency NAMED for a table is a dependency: the OUTERMOST kind
    /// component decides, and everything below it is a name.
    #[test]
    fn reads_a_kind_named_dependency_as_a_dependency() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[dependencies]\ndev-dependencies = { package = \"x\", version = \"^1\" }\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].table, "dependencies");
        assert_eq!(v[0].dep, "dev-dependencies");
    }

    /// Every inexact spelling is caught in EVERY table Cargo reads a
    /// requirement from, in both the short and the table form: a spelling
    /// proved in one table says nothing about the others.
    #[test]
    fn every_inexact_spelling_is_caught_in_every_dependency_table() {
        let tables = [
            "dependencies",
            "dev-dependencies",
            "build-dependencies",
            "target.'cfg(unix)'.dependencies",
            "target.'cfg(unix)'.dev-dependencies",
            "target.x86_64-unknown-linux-gnu.build-dependencies",
            "workspace.dependencies",
        ];
        let spellings = [
            "~1.2.3",
            "~1",
            ">=1.0.0",
            ">=1.0, <2.0",
            "*",
            "1",
            "1.2.3",
            "^1.2.3",
            "=1.2",
        ];
        for table in tables {
            for req in spellings {
                let dir = tempfile::tempdir().unwrap();
                write(
                    &dir.path().join("Cargo.toml"),
                    &format!(
                        "[{table}]\na = \"{req}\"\nb = {{ version = \"{req}\", default-features = false }}\n"
                    ),
                );
                write_npm(dir.path());

                let v = sweep(dir.path());
                assert_eq!(v.len(), 2, "[{table}] {req:?}: {v:?}");
                assert!(
                    v.iter().all(|x| x.reason == Reason::NotExact(req.into())),
                    "[{table}] {req:?}: {v:?}"
                );
            }
        }
    }

    /// The same entry written through each TOML spelling of a key path is the
    /// same entry: a dotted key, a sub-table header and a top-level dotted
    /// table all reach the requirement.
    #[test]
    fn every_toml_spelling_of_an_entry_is_read() {
        for src in [
            "[dependencies]\na.version = \"~1\"\n",
            "[dependencies.a]\nversion = \"~1\"\n",
            "dependencies.a = \"~1\"\n",
            "dependencies = { a = \"~1\" }\n",
            "[target.'cfg(unix)'.dev-dependencies.a]\nversion = \"~1\"\n",
            "target.'cfg(unix)'.build-dependencies.a = \"~1\"\n",
        ] {
            let dir = tempfile::tempdir().unwrap();
            write(&dir.path().join("Cargo.toml"), src);
            write_npm(dir.path());

            let v = sweep(dir.path());
            assert_eq!(v.len(), 1, "{src:?}: {v:?}");
            assert_eq!(v[0].dep, "a", "{src:?}");
            assert_eq!(v[0].reason, Reason::NotExact("~1".into()), "{src:?}");
        }
    }

    /// Inheritance moves the requirement to the root; it does not hide it. A
    /// member inheriting in every table kind stays silent while the root range
    /// is still reported, and a `workspace` key that is not the boolean `true`
    /// is not inheritance at all.
    #[test]
    fn workspace_inheritance_does_not_hide_the_root_range() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[workspace]\nmembers = [\"m\"]\n\n[workspace.dependencies]\na = \"1\"\n",
        );
        write(
            &dir.path().join("m/Cargo.toml"),
            "[dependencies]\na = { workspace = true }\n\n[dev-dependencies]\na.workspace = true\n\n[target.'cfg(unix)'.build-dependencies]\na = { workspace = true, optional = true }\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].file, PathBuf::from("Cargo.toml"));
        assert_eq!(v[0].table, "workspace.dependencies");
        assert_eq!(v[0].reason, Reason::NotExact("1".into()));

        let not_bool = tempfile::tempdir().unwrap();
        write(
            &not_bool.path().join("Cargo.toml"),
            "[dependencies]\na = { workspace = \"true\" }\n",
        );
        write_npm(not_bool.path());
        let v = sweep(not_bool.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(matches!(v[0].reason, Reason::Unreadable(_)), "{v:?}");
    }

    /// Cargo still BUILDS the pre-hyphen `dev_dependencies` and
    /// `build_dependencies` spellings below edition 2024, and both Tauri shells
    /// are edition 2021. Measured with `cargo metadata --no-deps` on an edition
    /// 2021 probe: each entry below is reported as a `dev`/`build` dependency
    /// with its range intact (`^1`, `*`, `^0.2`).
    #[test]
    fn flags_the_underscore_dependency_table_spellings() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[package]\nname = \"p\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dev_dependencies]\nserde = \"1\"\n\n[build_dependencies]\ncc = \"*\"\n\n[target.'cfg(unix)'.dev_dependencies]\nlibc = \"0.2\"\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 3, "{v:?}");
        assert!(v.iter().all(|x| matches!(x.reason, Reason::NotExact(_))));
    }

    /// `rev` takes any git revision, not only a commit id: Cargo records
    /// `rev = "main"` as `?rev=main` and resolves whatever that branch points
    /// at, so it moves exactly as `branch = "main"` does.
    #[test]
    fn flags_a_git_rev_that_names_a_branch() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[dependencies]\na = { git = \"https://x.test/a\", rev = \"main\" }\nb = { git = \"https://x.test/b\", rev = \"refs/heads/main\" }\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 2, "{v:?}");
    }

    /// An exact `version` beside a git `branch` does not stop the branch
    /// moving: the commit changes while the crate's version string does not.
    /// Cargo accepts the pair (probe: `req "=1.0.0"`, source `?branch=main`).
    #[test]
    fn flags_a_branch_tracking_git_dependency_with_an_exact_version() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[dependencies]\na = { git = \"https://x.test/a\", branch = \"main\", version = \"=1.0.0\" }\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
    }

    /// A row's reason was measured for ONE entry. The same name and spelling in
    /// another table of the same manifest is a different edge, and the row
    /// must not excuse it.
    #[test]
    fn an_exemption_does_not_excuse_the_same_name_in_another_table() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[workspace.dependencies]\nloose = \"0.9.3\"\n\n[dev-dependencies]\nloose = \"0.9.3\"\n",
        );
        write_npm(dir.path());

        let v = sweep_with(dir.path(), &[LOOSE]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].table, "dev-dependencies");
    }

    /// A `rev` pins only when it is a whole commit id; a short hex string can
    /// be a branch of the same name, and naming both refs is refused as Cargo
    /// refuses it.
    #[test]
    fn a_git_rev_pins_only_as_a_full_commit_id() {
        let full40 = "0123456789abcdef0123456789ABCDEF01234567";
        let full64 = "0123456789abcdef".repeat(4);
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            &format!(
                "[dependencies]\na = {{ git = \"https://x.test/a\", rev = \"{full40}\" }}\nb = {{ git = \"https://x.test/b\", rev = \"{full64}\" }}\nc = {{ git = \"https://x.test/c\", rev = \"0123abc\" }}\nd = {{ git = \"https://x.test/d\", rev = \"{full40}0\" }}\ne = {{ git = \"https://x.test/e\", tag = \"v1\", rev = \"{full40}\" }}\n"
            ),
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        let deps: Vec<&str> = v.iter().map(|x| x.dep.as_str()).collect();
        assert_eq!(deps, ["c", "d", "e"], "{v:?}");
        assert!(matches!(v[0].reason, Reason::NotExact(_)));
        assert!(matches!(v[1].reason, Reason::NotExact(_)));
        assert!(matches!(v[2].reason, Reason::Unreadable(_)));
    }

    /// `[patch.*]` and `[replace]` substitute what gets built, so a moving
    /// source there is read by the same rule as one in `[dependencies]`, and
    /// a pinned one stays silent.
    #[test]
    fn flags_a_moving_source_in_patch_and_replace() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[patch.crates-io]\na = { git = \"https://x.test/a\", branch = \"main\" }\nok1 = { path = \"../ok1\" }\n\n[patch.\"https://x.test/src\"]\nb = { version = \"1\" }\nok2 = { git = \"https://x.test/ok2\", tag = \"v2\" }\n\n[replace]\n\"c:0.1.0\" = { git = \"https://x.test/c\", branch = \"dev\" }\n\"ok3:0.1.0\" = { path = \"../ok3\" }\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        let got: Vec<(&str, &str)> = v
            .iter()
            .map(|x| (x.table.as_str(), x.dep.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("patch.crates-io", "a"),
                ("patch.https://x.test/src", "b"),
                ("replace", "c:0.1.0"),
            ],
            "{v:?}"
        );
        assert!(v.iter().all(|x| matches!(x.reason, Reason::NotExact(_))));
    }

    /// A dependency table that is not a table cannot say what it builds, so it
    /// is reported — but a FEATURE that happens to share a table's name is a
    /// feature, and stays silent.
    #[test]
    fn reports_a_dependency_table_that_is_not_a_table() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "dev_dependencies = \"x\"\npatch = [1]\n\n[features]\ndev_dependencies = []\n",
        );
        write_npm(dir.path());

        let v = sweep(dir.path());
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|x| matches!(x.reason, Reason::Unreadable(_))));
    }

    // ---------------------------------------------------------------- the npm side

    /// The oracle on the other tree — a Rust-only guard leaves this one open.
    #[test]
    fn flags_a_caret_npm_dependency() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join("package.json"),
            "{\n  \"dependencies\": {\n    \"react\": \"^19.2.7\"\n  }\n}\n",
        );

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].line, 3);
        assert_eq!(v[0].table, "dependencies");
        assert_eq!(v[0].dep, "react");
    }

    /// All four dependency fields are swept — a range in `peerDependencies`
    /// picks a version just as freely.
    #[test]
    fn flags_every_npm_dependency_field() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join("package.json"),
            "{\n \"dependencies\": {\"a\": \"^1.0.0\"},\n \"devDependencies\": {\"b\": \"~1.0.0\"},\n \"optionalDependencies\": {\"c\": \"1.x\"},\n \"peerDependencies\": {\"d\": \">=1.0.0\"}\n}\n",
        );

        let v = sweep(dir.path());
        assert_eq!(v.len(), 4, "{v:?}");
    }

    /// Exact specs pass, and the non-version protocols are let through by an
    /// explicit arm rather than by falling off the end.
    #[test]
    fn does_not_flag_exact_or_non_version_npm_specs() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(&dir.path().join(PNPM_WORKSPACE), "catalog:\n  e: 1.0.0\n");
        write(
            &dir.path().join("package.json"),
            "{\n \"dependencies\": {\n  \"a\": \"1.2.3\",\n  \"b\": \"workspace:*\",\n  \"c\": \"link:../c\",\n  \"d\": \"file:./d.tgz\",\n  \"e\": \"catalog:\"\n }\n}\n",
        );

        assert_eq!(sweep(dir.path()), vec![]);
    }

    /// Fields this gate does not rule on stay untouched, so `scripts` and
    /// `engines` are not read as dependency ranges.
    #[test]
    fn does_not_read_scripts_or_engines_as_dependencies() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join("package.json"),
            "{\n \"engines\": {\"node\": \">=22\"},\n \"scripts\": {\"dev\": \"vite\"},\n \"packageManager\": \"pnpm@12.4.1\"\n}\n",
        );

        assert_eq!(sweep(dir.path()), vec![]);
    }

    /// A `package.json` the reader refuses is reported for the same reason a
    /// Cargo one is.
    #[test]
    fn reports_an_unparsable_package_json() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join("package.json"),
            "{ \"dependencies\": { \"a\": }\n",
        );

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(matches!(v[0].reason, Reason::Unreadable(_)));
        assert!(check_with(dir.path(), &[]).is_err());
    }

    /// A dependency field that is not an object, and a requirement that is not
    /// a string, are both unreadable rather than silently clean.
    #[test]
    fn reports_malformed_npm_dependency_shapes() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join("package.json"),
            "{\n \"dependencies\": [\"a\"],\n \"devDependencies\": {\"b\": 1}\n}\n",
        );

        let v = sweep(dir.path());
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|x| matches!(x.reason, Reason::Unreadable(_))));
    }

    /// The JSON reader is complete, not `package.json`-shaped: a manifest whose
    /// unrelated fields exercise the rest of the grammar still reads, so a
    /// nested array, an escape and a number do not read as a parse failure.
    #[test]
    fn reads_the_whole_json_grammar_around_the_fields_it_rules_on() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join("package.json"),
            "{\n \"a\": [1, -2.5e3, true, false, null, {\"k\": [[]]}],\n \"b\": \"quote \\\" brace } bracket ] \\u00e9 \\\\\",\n \"dependencies\": {\"x\": \"^1.0.0\"}\n}\n",
        );

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].dep, "x");
        assert!(matches!(v[0].reason, Reason::NotExact(_)));
    }

    /// A field named twice is read by npm and pnpm through `JSON.parse`, where
    /// the LAST occurrence wins; a reader that takes the first sees the exact
    /// copy and misses the range that is actually installed.
    #[test]
    fn a_repeated_dependency_field_is_not_read_from_its_first_copy() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join("package.json"),
            "{\n \"dependencies\": {\"a\": \"1.0.0\"},\n \"dependencies\": {\"a\": \"^1.0.0\"}\n}\n",
        );

        let v = sweep(dir.path());
        assert!(!v.is_empty(), "the range in the last copy went unread");
    }

    /// A `}` inside a STRING must not close the object — a reader that scans
    /// for braces outside the grammar ends the object early and every later
    /// dependency goes silent.
    #[test]
    fn a_brace_inside_a_string_does_not_end_the_object() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join("package.json"),
            "{\n \"scripts\": {\"x\": \"echo }{\"},\n \"dependencies\": {\"late\": \"^1.0.0\"}\n}\n",
        );

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].dep, "late");
    }

    /// A package named twice inside one field is refused for the same reason
    /// a field named twice is: only one copy installs.
    #[test]
    fn a_package_named_twice_in_one_field_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join("package.json"),
            "{\"dependencies\": {\"a\": \"1.0.0\", \"a\": \"1.0.0\"}}\n",
        );

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(matches!(v[0].reason, Reason::Unreadable(_)));
    }

    /// Every field that forces a version onto a package anywhere in the tree
    /// is swept, npm's nested `overrides` down to each leaf; exact values and
    /// pnpm's `-` removal stay silent.
    #[test]
    fn flags_a_range_in_every_override_field() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join("package.json"),
            "{\n \"overrides\": {\"a\": \"^1.0.0\", \"b\": {\".\": \"~1.0.0\", \"c\": \"1.x\"}, \"ok1\": \"1.0.0\"},\n \"resolutions\": {\"d\": \"*\", \"ok2\": \"2.0.0\"},\n \"pnpm\": {\"overrides\": {\"e\": \">=1.0.0\", \"ok3\": \"-\"}}\n}\n",
        );

        let v = sweep(dir.path());
        let got: Vec<(&str, &str)> = v
            .iter()
            .map(|x| (x.table.as_str(), x.dep.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("overrides", "a"),
                ("overrides.b", "."),
                ("overrides.b", "c"),
                ("resolutions", "d"),
                ("pnpm.overrides", "e"),
            ],
            "{v:?}"
        );
        assert!(v.iter().all(|x| matches!(x.reason, Reason::NotExact(_))));
    }

    /// Forms pnpm resolves against state this gate does not model are refused
    /// loudly, never guessed at: a `$` reference, a `catalog:` override, and
    /// `packageExtensions`, which adds ranges to other packages.
    #[test]
    fn refuses_override_forms_it_does_not_resolve() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(&dir.path().join(PNPM_WORKSPACE), "catalog:\n  b: 1.0.0\n");
        write(
            &dir.path().join("package.json"),
            "{\n \"overrides\": {\"a\": \"$a\"},\n \"pnpm\": {\"overrides\": {\"b\": \"catalog:\"},\n \"packageExtensions\": {\"x\": {\"dependencies\": {\"y\": \"^1\"}}}}\n}\n",
        );

        let v = sweep(dir.path());
        assert_eq!(v.len(), 3, "{v:?}");
        assert!(v.iter().all(|x| matches!(x.reason, Reason::Unreadable(_))));
    }

    /// Workspace overrides and every catalog are swept by the same rule as a
    /// dependency field, whatever quoting or comments sit around an entry.
    #[test]
    fn flags_a_range_in_a_workspace_override_or_catalog() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write_npm(dir.path());
        write(
            &dir.path().join("sub").join(PNPM_WORKSPACE),
            "minimumReleaseAge: 4320\noverrides:\n  # a comment\n  a: ^1.0.0\n  \"@s/ok1\": 1.0.0 # trailing\n  'ok2': '2.0.0'\ncatalog:\n  b: ~1.0.0\n  ok3: \"3.0.0\"\ncatalogs:\n  next:\n    c: 1.x\n    ok4: 4.0.0\n  old:\n    d: latest\n",
        );

        let v = sweep(dir.path());
        let got: Vec<(&str, &str, usize)> = v
            .iter()
            .map(|x| (x.table.as_str(), x.dep.as_str(), x.line))
            .collect();
        assert_eq!(
            got,
            [
                ("overrides", "a", 4),
                ("catalog", "b", 8),
                ("catalogs.next", "c", 12),
                ("catalogs.old", "d", 15),
            ],
            "{v:?}"
        );
        assert!(
            v.iter()
                .all(|x| x.file == Path::new("sub").join(PNPM_WORKSPACE))
        );
        assert!(v.iter().all(|x| matches!(x.reason, Reason::NotExact(_))));
    }

    /// A catalog entry must be a version: `workspace:` in every form, `link:`
    /// and `file:` are refused there, in both `catalog` and `catalogs`, while
    /// an exact version beside them passes.
    #[test]
    fn a_catalog_entry_refuses_workspace_link_and_file() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write_npm(dir.path());
        write(
            &dir.path().join(PNPM_WORKSPACE),
            "catalog:\n  a: 'workspace:*'\n  b: \"workspace:\"\n  c: workspace:1.2.3\n  d: link:../d\n  ok1: 1.0.0\ncatalogs:\n  next:\n    e: file:./e.tgz\n    f: workspace:*\n    ok2: 2.0.0\n",
        );

        let v = sweep(dir.path());
        let got: Vec<(&str, &str)> = v
            .iter()
            .map(|x| (x.table.as_str(), x.dep.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("catalog", "a"),
                ("catalog", "b"),
                ("catalog", "c"),
                ("catalog", "d"),
                ("catalogs.next", "e"),
                ("catalogs.next", "f"),
            ],
            "{v:?}"
        );
        assert!(v.iter().all(|x| matches!(x.reason, Reason::NotExact(_))));
    }

    /// `catalog:` is pinned only by the entry it resolves to: in the nearest
    /// workspace file at or above the manifest, in the named catalog. No file,
    /// no catalog, no entry and an unreadable file are each reported.
    #[test]
    fn a_catalog_spec_passes_only_through_a_catalog_entry() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join("ws").join(PNPM_WORKSPACE),
            "catalog:\n  a: 1.0.0\ncatalogs:\n  next:\n    b: 2.0.0\n",
        );
        write(
            &dir.path().join("ws").join("pkg").join("package.json"),
            "{\"dependencies\": {\"a\": \"catalog:\", \"b\": \"catalog:next\", \"missing\": \"catalog:\", \"b2\": \"catalog:absent\"},\n \"devDependencies\": {\"a\": \"catalog:default\"}}\n",
        );
        write(
            &dir.path().join("package.json"),
            "{\"dependencies\": {\"a\": \"catalog:\"}}\n",
        );
        write(
            &dir.path().join("bad").join(PNPM_WORKSPACE),
            "catalog: {a: 1.0.0}\n",
        );
        write(
            &dir.path().join("bad").join("package.json"),
            "{\"dependencies\": {\"a\": \"catalog:\"}}\n",
        );

        let v = sweep(dir.path());
        let got: Vec<(String, &str)> = v
            .iter()
            .map(|x| (x.file.display().to_string(), x.dep.as_str()))
            .collect();
        assert_eq!(v.len(), 5, "{got:?}");
        assert!(v.iter().all(|x| matches!(x.reason, Reason::Unreadable(_))));
        for want in [
            ("package.json", "a"),
            ("bad/package.json", "a"),
            ("bad/pnpm-workspace.yaml", "<manifest>"),
            ("ws/pkg/package.json", "missing"),
            ("ws/pkg/package.json", "b2"),
        ] {
            assert!(
                got.iter().any(|(f, d)| f == want.0 && *d == want.1),
                "{want:?} missing from {got:?}"
            );
        }
    }

    /// The workspace reader is a SUBSET reader, so everything outside the
    /// subset is refused with a line, never skipped: a flow mapping, an
    /// anchor, an alias or merge, a nested value, a tab, a duplicate, an
    /// escape, a multi-line flow, a document marker, `packageExtensions`, a
    /// sequence of versions, a catalog declared twice, a ragged indent, an
    /// unclosed quote, and an entry with no version.
    #[test]
    fn refuses_a_workspace_yaml_it_cannot_read() {
        for src in [
            "overrides: {a: ^1.0.0}\n",
            "overrides: &x\n  a: 1.0.0\n",
            "base: &x\n  a: 1.0.0\n",
            "<<: *x\n",
            "overrides:\n  a:\n    b: 1.0.0\n",
            "overrides:\n\ta: 1.0.0\n",
            "overrides:\n  a: 1.0.0\noverrides:\n  a: ^1.0.0\n",
            "overrides:\n  a: 1.0.0\n  a: ^1.0.0\n",
            "overrides:\n  a: \"1.0.0\\u0020\"\n",
            "packages: [\n  a]\n",
            "---\noverrides:\n  a: 1.0.0\n",
            "packageExtensions:\n  x:\n    dependencies:\n      y: ^1\n",
            "overrides:\n  - a\n",
            "catalog:\n  a: 1.0.0\ncatalogs:\n  default:\n    b: 1.0.0\n",
            "catalogs:\n  next:\n    a: 1.0.0\n     b: 1.0.0\n",
            "overrides:\n  a: \"1.0.0\n",
            "overrides:\n  a:\n",
            "catalogs:\n    a: 1.0.0\n  b: 1.0.0\n",
            "overrides: !!map\n  a: 1.0.0\n",
        ] {
            let dir = tempfile::tempdir().unwrap();
            write_cargo(dir.path());
            write_npm(dir.path());
            write(&dir.path().join(PNPM_WORKSPACE), src);

            let v = sweep(dir.path());
            assert_eq!(v.len(), 1, "{src:?}: {v:?}");
            assert!(
                matches!(v[0].reason, Reason::Unreadable(_)),
                "{src:?}: {v:?}"
            );
            assert_eq!(v[0].table, "<unparsed>", "{src:?}: {v:?}");
        }
    }

    /// The shapes a real workspace file uses for keys this gate does not rule
    /// on are stepped over — a block sequence, a closed flow sequence, a block
    /// scalar whose text LOOKS like a ruled key, a nested mapping — so the
    /// subset reader is not a refusal machine.
    #[test]
    fn steps_over_the_keys_it_does_not_rule_on() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write_npm(dir.path());
        write(
            &dir.path().join(PNPM_WORKSPACE),
            "packages:\n- app\n- 'mobile'\nonlyBuiltDependencies: [esbuild, \"msw\"]\nnote: |\n  overrides: ^1\nallowBuilds:\n  esbuild: true\nminimumReleaseAgeStrict: true\noverrides:\n  a: 1.0.0\n",
        );

        assert_eq!(sweep(dir.path()), vec![]);
    }

    // ------------------------------------- ranges behind a label, config, merge

    /// Cargo ACCEPTS `=1.2.3-rc, >=0.0.0` (probe: `cargo metadata` records the
    /// req verbatim), and it admits every version. The pre-release label
    /// swallows the whole comparator set, so the comma count is the only thing
    /// that refuses it.
    #[test]
    fn a_comparator_set_behind_a_prerelease_label_is_not_exact() {
        assert!(!is_exact_cargo("=1.2.3-rc, >=0.0.0"));
    }

    /// A pre-release or build label must not carry a range behind it.
    /// node-semver 7.8.5 reads `1.0.0-rc.1 || >=0.0.0` as the range `*`
    /// (probe: `validRange` returns "*"), so a label accepted as "anything
    /// after the `-`" reads a range as one version, in a dependency field and
    /// in a catalog alike.
    #[test]
    fn a_prerelease_label_does_not_smuggle_an_npm_range() {
        for req in [
            "1.0.0-rc.1 || >=0.0.0",
            "1.2.3-a - 9.9.9",
            "1.2.3+b || 2.0.0",
        ] {
            assert!(!is_exact_npm(req), "{req:?} must not read as exact");
        }
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join(PNPM_WORKSPACE),
            "catalog:\n  b: 1.0.0-rc.1 || >=0.0.0\n",
        );
        write(
            &dir.path().join("package.json"),
            "{\"dependencies\": {\"a\": \"1.0.0-rc.1 || >=0.0.0\"}}\n",
        );

        let v = sweep(dir.path());
        assert_eq!(v.len(), 2, "{v:?}");
    }

    /// Cargo applies `[patch]` from `.cargo/config.toml` as well, and a config
    /// patch WINS over the manifest's (Cargo reference, config.md `[patch]`),
    /// so a branch-tracking patch there is as unpinned as one in a manifest.
    /// This repository tracks two such config files.
    #[test]
    fn a_cargo_config_patch_is_read() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write_npm(dir.path());
        write(
            &dir.path().join(".cargo").join("config.toml"),
            "[patch.crates-io]\na = { git = \"https://x.test/a\", branch = \"main\" }\n",
        );

        let v = sweep(dir.path());
        assert!(
            !v.is_empty(),
            "a moving [patch] in .cargo/config.toml went unread"
        );
    }

    /// pnpm merges a top-level `<<` block into the document, so an override
    /// beneath one is live. Probe, pnpm 12.6.0, `install --lockfile-only`:
    /// this exact file wrote `overrides: foo: ^1.0.0` into the lockfile.
    #[test]
    fn a_merge_key_block_carrying_an_override_is_not_skipped() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write_npm(dir.path());
        write(
            &dir.path().join(PNPM_WORKSPACE),
            "packages:\n  - .\n<<:\n  overrides:\n    foo: ^1.0.0\n",
        );

        let v = sweep(dir.path());
        assert!(
            !v.is_empty(),
            "an override merged in through `<<` went unread"
        );
    }

    /// The merge key is refused whatever its value or quoting, and the
    /// refusal is the loud one, never a clean read of the file.
    #[test]
    fn every_top_level_merge_key_is_refused() {
        for src in [
            "packages:\n  - .\n<<:\n  overrides:\n    foo: 1.0.0\n",
            "\"<<\":\n  overrides:\n    foo: 1.0.0\n",
            "'<<': {}\n",
        ] {
            let dir = tempfile::tempdir().unwrap();
            write_cargo(dir.path());
            write_npm(dir.path());
            write(&dir.path().join(PNPM_WORKSPACE), src);

            let v = sweep(dir.path());
            assert_eq!(v.len(), 1, "{src:?}: {v:?}");
            assert_eq!(v[0].table, "<unparsed>", "{src:?}: {v:?}");
            assert!(
                matches!(&v[0].reason, Reason::Unreadable(why) if why.contains("merge")),
                "{src:?}: {v:?}"
            );
        }
    }

    /// YAML, and pnpm with it, reads a lone CR as a line break, so pnpm takes
    /// the override in both files below. The first is one CR-only document; in
    /// the second a tab after the colon keeps `: ` out of the stepped-over
    /// value that would otherwise swallow the override.
    #[test]
    fn a_lone_cr_line_break_does_not_hide_an_override() {
        let unread: Vec<&str> = [
            "packages:\r  - .\roverrides:\r  lodash: ^4.0.0\r",
            "packages:\n  - .\nfoo: bar\roverrides:\r  lodash:\t^4.0.0\n",
        ]
        .into_iter()
        .filter(|src| {
            let dir = tempfile::tempdir().unwrap();
            write_cargo(dir.path());
            write_npm(dir.path());
            write(&dir.path().join(PNPM_WORKSPACE), src);
            sweep(dir.path()).is_empty()
        })
        .collect();
        assert!(
            unread.is_empty(),
            "an override behind a lone CR went unread in: {unread:?}"
        );
    }

    /// Every line-break spelling reads the same entries on the same lines, so
    /// a file saved on Windows or classic Mac is ruled exactly as a Unix one.
    #[test]
    fn every_yaml_line_break_reads_the_same_entries() {
        let lf = "packages:\n  - .\n\noverrides:\n  a: 1.0.0\n  b: ^2.0.0\ncatalog:\n  c: 3.0.0";
        for (label, sep) in [("LF", "\n"), ("CRLF", "\r\n"), ("CR", "\r")] {
            for trailing in ["", sep] {
                let src = format!("{}{trailing}", lf.replace('\n', sep));
                let Ok(ws) = pnpm_ws::parse(&src) else {
                    panic!("{label}: refused {src:?}");
                };
                let got: Vec<(&str, &str, usize)> = ws
                    .entries
                    .iter()
                    .map(|e| (e.name.as_str(), e.value.as_str(), e.line))
                    .collect();
                assert_eq!(
                    got,
                    [("a", "1.0.0", 5), ("b", "^2.0.0", 6), ("c", "3.0.0", 8)],
                    "{label}, trailing break {:?}",
                    !trailing.is_empty()
                );
            }
        }
    }

    /// A refusal names the line a reader of the file sees, whatever break the
    /// file was saved with; a CRLF counts once, not twice.
    #[test]
    fn a_refusal_names_the_line_under_every_line_break() {
        for (label, sep) in [("LF", "\n"), ("CRLF", "\r\n"), ("CR", "\r")] {
            let src = ["packages:", "  - .", "overrides:", "  a: [1.0.0]"].join(sep);
            match pnpm_ws::parse(&src) {
                Ok(_) => panic!("{label}: a flow value was read, not refused"),
                Err(e) => assert_eq!(e.line, 4, "{label}: {}", e.why),
            }
        }
    }

    /// The label grammar is SemVer's, on both sides: an identifier is
    /// `[0-9A-Za-z-]`, never empty, and a numeric one has no leading zero.
    #[test]
    fn a_version_label_is_held_to_the_semver_grammar() {
        for req in [
            "1.2.3-",
            "1.2.3+",
            "1.2.3-a..b",
            "1.2.3-.a",
            "1.2.3-a.",
            "1.2.3-01",
            "1.2.3+a+b",
            "1.2.3-a b",
            "1.2.3-a|b",
            "1.2.3-a>b",
            "01.2.3",
            "1.02.3",
            "1.2.03",
            "1.2.3-rc.1 || 2.0.0",
        ] {
            assert!(!is_exact_npm(req), "{req:?} must not read as exact");
            assert!(
                !is_exact_cargo(&format!("={req}")),
                "={req:?} must not read as exact"
            );
        }
        for req in [
            "0.0.0",
            "10.20.30",
            "1.2.3-0",
            "1.2.3-0a",
            "1.2.3-x-y-z.--",
            "1.2.3-alpha.1.beta",
            "1.2.3+001",
            "1.2.3-rc.1+build.01-x",
        ] {
            assert!(is_exact_npm(req), "{req:?} must read as exact");
            assert!(
                is_exact_cargo(&format!("={req}")),
                "={req:?} must read as exact"
            );
        }
    }

    /// Every Cargo config beside a walked directory is read — the legacy
    /// `config` name, and one below the root — and its `[patch]` is ruled by
    /// the manifest's rules: an exact or tagged patch passes, a moving one
    /// fails, and a patch source that is not a table is unreadable.
    #[test]
    fn every_cargo_config_patch_is_ruled_like_a_manifest_patch() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write_npm(dir.path());
        write(
            &dir.path().join(".cargo").join("config"),
            "[patch.crates-io]\na = \"1.0\"\nok = { git = \"https://x.test/ok\", tag = \"v1.0.0\" }\n",
        );
        write(
            &dir.path().join("sub").join(".cargo").join("config.toml"),
            "[build]\nincremental = false\n[alias]\ndependencies = \"tree\"\n[patch]\nbroken = 1\n[patch.crates-io]\nb = { git = \"https://x.test/b\", rev = \"main\" }\nc = \"=1.0.0\"\n",
        );

        let v = sweep(dir.path());
        let got: Vec<(String, &str, &str)> = v
            .iter()
            .map(|x| {
                (
                    x.file.display().to_string(),
                    x.table.as_str(),
                    x.dep.as_str(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (".cargo/config".into(), "patch.crates-io", "a"),
                ("sub/.cargo/config.toml".into(), "patch.broken", "<table>"),
                ("sub/.cargo/config.toml".into(), "patch.crates-io", "b"),
            ],
            "{v:?}"
        );
        assert!(matches!(v[0].reason, Reason::NotExact(_)));
        assert!(matches!(v[1].reason, Reason::Unreadable(_)));
        assert!(matches!(v[2].reason, Reason::NotExact(_)));
    }

    /// A config `paths` override names directories, pinned by their bytes as
    /// a `path` dependency is; a `paths` or `patch` Cargo could not read is
    /// reported, and an unparsable config is refused like a manifest.
    #[test]
    fn a_cargo_config_paths_override_and_bad_shapes() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write_npm(dir.path());
        write(
            &dir.path().join(".cargo").join("config.toml"),
            "paths = [\"../uuid\"]\n",
        );
        assert_eq!(sweep(dir.path()), vec![]);

        for src in [
            "paths = \"../uuid\"\n",
            "paths = [1]\n",
            "patch = 1\n",
            "[patch\n",
        ] {
            write(&dir.path().join(".cargo").join("config.toml"), src);
            let v = sweep(dir.path());
            assert_eq!(v.len(), 1, "{src:?}: {v:?}");
            assert!(
                matches!(v[0].reason, Reason::Unreadable(_)),
                "{src:?}: {v:?}"
            );
        }
    }

    /// `workspace:^` and `workspace:~` become a caret or tilde
    /// RANGE on publish, so they fail like one; `workspace:*`, the bare
    /// `workspace:` pnpm reads as `*`, and an exact `workspace:X.Y.Z` all
    /// publish as one version and pass.
    #[test]
    fn a_workspace_range_is_refused_and_workspace_star_passes() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write(
            &dir.path().join("package.json"),
            "{\"dependencies\": {\"a\": \"workspace:*\", \"b\": \"workspace:\", \"c\": \"workspace:1.2.3\", \"d\": \"workspace:^\", \"e\": \"workspace:~\", \"f\": \"workspace:^1.2.3\", \"g\": \"workspace:>=1.0.0\"},\n \"pnpm\": {\"overrides\": {\"h\": \"workspace:^\", \"i\": \"workspace:*\"}}}\n",
        );

        let v = sweep(dir.path());
        let got: Vec<(&str, &str)> = v
            .iter()
            .map(|x| (x.dep.as_str(), x.table.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("d", "dependencies"),
                ("e", "dependencies"),
                ("f", "dependencies"),
                ("g", "dependencies"),
                ("h", "pnpm.overrides"),
            ],
            "{v:?}"
        );
        assert_eq!(v[0].reason, Reason::NotExact("workspace:^".into()));
        assert_eq!(v[1].reason, Reason::NotExact("workspace:~".into()));
    }

    // ---------------------------------------------------------------- the walk

    /// Build output, vendored JS, retained evidence, test fixtures and tool
    /// caches hold manifests nobody builds from; rewriting one would corrupt
    /// what it is, and a third-party plugin's ranges are not this repo's debt.
    #[test]
    fn skips_build_output_vendored_js_evidence_fixtures_and_tool_caches() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write_npm(dir.path());
        for sub in [
            "target",
            "target-tauri",
            "node_modules",
            "docs/evidence/probe",
            "fixtures/sample",
            "crates/x/tests/fixtures/y",
            ".git",
            ".codex/.tmp/plugins/shopify",
        ] {
            let d = dir.path().join(sub);
            std::fs::create_dir_all(&d).unwrap();
            write(&d.join("Cargo.toml"), "[dependencies]\na = \"^1\"\n");
            write(
                &d.join("package.json"),
                "{\"dependencies\":{\"a\":\"^1\"}}\n",
            );
        }

        assert_eq!(sweep(dir.path()), vec![]);
    }

    /// …and the skip is the DIRECTORY, never the tree: a real member beside one
    /// is still swept, so the exclusions cannot silence the repository.
    #[test]
    fn a_skipped_directory_does_not_silence_a_real_member() {
        let dir = tempfile::tempdir().unwrap();
        write_cargo(dir.path());
        write_npm(dir.path());
        let evidence = dir.path().join("docs/evidence/probe");
        std::fs::create_dir_all(&evidence).unwrap();
        write(&evidence.join("Cargo.toml"), "[dependencies]\na = \"^1\"\n");
        let member = dir.path().join("crates/real");
        std::fs::create_dir_all(&member).unwrap();
        write(&member.join("Cargo.toml"), "[dependencies]\nb = \"^1\"\n");

        let v = sweep(dir.path());
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].file, PathBuf::from("crates/real/Cargo.toml"));
    }

    /// A sweep that read NOTHING of either kind is refused: a gate that scanned
    /// no manifest has proved nothing, and a green line there is a lie.
    #[test]
    fn refuses_a_sweep_that_read_no_manifest_of_either_kind() {
        let dir = tempfile::tempdir().unwrap();
        assert!(check_with(dir.path(), &[]).is_err());

        let only_cargo = tempfile::tempdir().unwrap();
        write_cargo(only_cargo.path());
        assert!(
            check_with(only_cargo.path(), &[]).is_err(),
            "a Cargo-only sweep leaves the FE tree unguarded"
        );

        let only_npm = tempfile::tempdir().unwrap();
        write_npm(only_npm.path());
        assert!(check_with(only_npm.path(), &[]).is_err());

        let both = tempfile::tempdir().unwrap();
        write_cargo(both.path());
        write_npm(both.path());
        check_with(both.path(), &[]).unwrap();
    }

    // ------------------------------------------------------------- the ratchet

    /// A synthetic tree's own exemption, so the ratchet is proved without
    /// depending on which rows this repository happens to carry.
    const LOOSE: Exemption = Exemption {
        file: "Cargo.toml",
        table: "workspace.dependencies",
        dep: "loose",
        req: "0.9.3",
        why: "synthetic",
    };

    /// A row excuses the requirement it recorded and no looser one: an entry
    /// widened after the row was written is reported, and the row goes stale.
    #[test]
    fn an_exemption_does_not_excuse_a_loosened_requirement() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[workspace.dependencies]\nloose = \"*\"\n",
        );
        write_npm(dir.path());

        let v = sweep_with(dir.path(), &[LOOSE]);
        assert_eq!(v.len(), 2, "{v:?}");
        assert_eq!(v[0].reason, Reason::NotExact("*".into()));
        assert_eq!(v[1].reason, Reason::StaleExemption("synthetic"));
        assert!(check_with(dir.path(), &[LOOSE]).is_err());
    }

    /// An exemption excuses its own entry and nothing else.
    #[test]
    fn an_exemption_excuses_only_its_own_entry() {
        let dir = tempfile::tempdir().unwrap();
        // `loose` is exempt; `image` beside it is not.
        write(
            &dir.path().join("Cargo.toml"),
            "[workspace.dependencies]\nloose = \"0.9.3\"\nimage = \"0.25\"\n",
        );
        write_npm(dir.path());

        let unexempt = sweep_with(dir.path(), &[]);
        assert_eq!(unexempt.len(), 2, "both are ranges: {unexempt:?}");

        let v = sweep_with(dir.path(), &[LOOSE]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].dep, "image");
        assert!(matches!(v[0].reason, Reason::NotExact(_)));
        assert!(check_with(dir.path(), &[LOOSE]).is_err());
    }

    /// An exempt range, alone, passes the whole gate.
    #[test]
    fn an_exempt_range_alone_passes() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[workspace.dependencies]\nloose = \"0.9.3\"\n",
        );
        write_npm(dir.path());

        check_with(dir.path(), &[LOOSE]).unwrap();
        assert!(check_with(dir.path(), &[]).is_err());
    }

    /// The ratchet: an exemption whose entry became exact FAILS, so the list
    /// cannot outlive the condition it records.
    #[test]
    fn reports_an_exemption_whose_entry_is_now_exact() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("Cargo.toml"),
            "[workspace.dependencies]\nloose = \"=0.9.4\"\n",
        );
        write_npm(dir.path());

        let v = sweep_with(dir.path(), &[LOOSE]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].dep, "loose");
        assert_eq!(v[0].table, "<exempt>");
        assert_eq!(v[0].reason, Reason::StaleExemption("synthetic"));
        assert!(check_with(dir.path(), &[LOOSE]).is_err());
        check_with(dir.path(), &[]).unwrap();
    }

    /// …and so does one naming an entry that is gone.
    #[test]
    fn reports_an_exemption_naming_no_entry() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("Cargo.toml"), "[dependencies]\n");
        write_npm(dir.path());

        let v = sweep_with(dir.path(), &[LOOSE]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].dep, "loose");
        assert_eq!(v[0].reason, Reason::StaleExemption("synthetic"));
        assert!(check_with(dir.path(), &[LOOSE]).is_err());
    }

    /// The real tree is the gate's subject, so its exemptions must all be LIVE
    /// there — this is what turns the list red the day one is fixed.
    #[test]
    fn every_exemption_names_a_live_entry_in_this_repository() {
        let root = Path::new(crate::test_package_dir()).parent().unwrap();
        let raw = sweep(root);
        for ex in EXEMPT {
            assert!(
                raw.iter().any(|v| ex.excuses(v)),
                "EXEMPT names {}:[{}] {} = {:?}, which is not a live range — delete the row",
                ex.file,
                ex.table,
                ex.dep,
                ex.req
            );
        }
    }

    /// The positive control on the workspace reader: this repository's own
    /// `pnpm-workspace.yaml` is READ, not merely parsed without error — a reader
    /// that saw no entries would also report it clean.
    #[test]
    fn reads_this_repositorys_workspace_overrides() {
        let root = Path::new(crate::test_package_dir()).parent().unwrap();
        let src = std::fs::read_to_string(root.join("app").join(PNPM_WORKSPACE)).unwrap();
        let Ok(ws) = pnpm_ws::parse(&src) else {
            panic!("app/{PNPM_WORKSPACE} must be readable");
        };
        let names: Vec<(&str, &str)> = ws
            .entries
            .iter()
            .map(|e| (e.table.as_str(), e.name.as_str()))
            .collect();
        assert!(
            names.contains(&("overrides", "@ai-sdk/provider-utils")),
            "{names:?}"
        );
        assert!(ws.entries.iter().all(|e| is_exact_npm(&e.value)));
    }

    /// The gate is GREEN on this repository. The load-bearing assertion: it is
    /// what a later caret has to turn red.
    #[test]
    fn this_repository_is_exactly_pinned() {
        let root = Path::new(crate::test_package_dir()).parent().unwrap();
        check(root).unwrap();
    }

    // ------------------------------------------------------------------ helpers

    /// The gate as `check_with` runs it: exemptions applied, ratchet included.
    fn sweep_with(root: &Path, exempt: &[Exemption]) -> Vec<Violation> {
        let cargo = manifests(root, "Cargo.toml").unwrap();
        let npm = manifests(root, "package.json").unwrap();
        let pnpm = manifests(root, PNPM_WORKSPACE).unwrap();
        let configs = cargo_configs(root).unwrap();
        let sets = Manifests {
            cargo: &cargo,
            configs: &configs,
            npm: &npm,
            pnpm: &pnpm,
        };
        apply_exemptions(scan(root, sets, exempt).unwrap(), exempt)
    }

    /// The sweep with NO exemptions. [`EXEMPT`] names entries of THIS
    /// repository, so in a synthetic tree every row would be stale and would
    /// drown the behaviour under test.
    fn sweep(root: &Path) -> Vec<Violation> {
        sweep_with(root, &[])
    }

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(content.as_bytes()).unwrap();
    }

    /// A clean manifest of the other kind, so the non-empty floor is met and a
    /// test about one tree is not decided by the other's absence.
    fn write_cargo(root: &Path) {
        write(&root.join("Cargo.toml"), "[dependencies]\nz = \"=1.0.0\"\n");
    }

    fn write_npm(root: &Path) {
        write(
            &root.join("package.json"),
            "{\"dependencies\":{\"z\":\"1.0.0\"}}\n",
        );
    }
}
