//! Gate: every dependency this repository declares names ONE version, in both
//! trees. A range hands the choice of what gets built to a package manager and
//! a resolution date; an exact pin keeps it here, where a bump is a decision
//! someone made and the §2 freshness rules can bite.
//!
//! The test is "does this requirement admit exactly one version", never "does
//! this string carry a caret". `^1.2.3`, `~1.2`, `>=1.0, <2.0`, `1.*`, `*`, a
//! bare `1` and an empty requirement all admit more than one and all fail —
//! a spelling-keyed check passes most of them.
//!
//! WHAT IS NOT A VERSION IS HANDLED, NOT LET THROUGH. A git, path or registry
//! dependency carrying no `version`, and a `workspace = true` inheritance, name
//! no requirement to be exact about: the first two are pinned by their own
//! mechanism (a tag, a directory) and the third is pinned where the workspace
//! table states it, which this gate reads. Each is decided by an explicit arm,
//! so neither can pass by falling off the end of a match.
//!
//! THE UNDECIDABLE CASE FAILS. A manifest the reader refuses, a requirement
//! standing where Cargo requires a string, a `package.json` that is not an
//! object of string maps — none of those tell this gate what would be built, and
//! an unknown edge is not a pinned one (`reports_an_unparsable_manifest`,
//! `reports_an_unparsable_package_json`, `reports_a_non_string_requirement`).
//!
//! The Cargo grammar is Cargo's own: manifests are read with [`DeTable::parse`]
//! from the `toml` release cargo parses manifests with, so a spelling Cargo
//! BUILDS is a spelling this reads.
//!
//! [`EXEMPT`] names the entries that CANNOT be exact today, each with the
//! measured reason. It is a RATCHET: an exemption whose entry has become exact,
//! or whose entry no longer exists, FAILS — so the list can only shrink, and it
//! cannot quietly outlive the condition that justified it
//! (`reports_an_exemption_whose_entry_is_now_exact`,
//! `reports_an_exemption_naming_no_entry`).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use toml::de::{DeTable, DeValue};

/// The Cargo tables whose entries name a dependency requirement.
const CARGO_KINDS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

/// The `package.json` fields whose entries name a dependency requirement.
const NPM_FIELDS: [&str; 4] = [
    "dependencies",
    "devDependencies",
    "optionalDependencies",
    "peerDependencies",
];

/// Directories holding manifests nobody builds from: vendored JS, build output,
/// retained probe evidence, and test inputs whose bytes are asserted on. A pin
/// inside one of those governs nothing this repo ships, and rewriting it would
/// corrupt the evidence or the fixture it belongs to.
const SKIPPED_DIRS: [&str; 4] = ["node_modules", "evidence", "fixtures", "target"];

/// Entries that cannot be exact today, each with the measured reason.
///
/// Every one is a root `[workspace.dependencies]` pin that a Tauri shell
/// inherits through a path crate, where that shell's OWN lockfile resolves a
/// different version. An `=` pin there makes the two irreconcilable and the
/// shell stops resolving. Closing one means making the three lockfiles agree,
/// which MOVES a version and is a decision, not a transcription.
const EXEMPT: &[Exemption] = &[
    Exemption {
        file: "Cargo.toml",
        dep: "tokio",
        why: "mobile/src-tauri's lock resolves 1.53.1 through hylla-remote-link",
    },
    Exemption {
        file: "Cargo.toml",
        dep: "futures",
        why: "mobile/src-tauri's lock resolves 0.3.34 through hylla-remote-link",
    },
    Exemption {
        file: "Cargo.toml",
        dep: "uuid",
        why: "both Tauri locks resolve 1.26.1 through hylla-concept/harness/runtime/work",
    },
    Exemption {
        file: "Cargo.toml",
        dep: "ignore",
        why: "app/src-tauri's lock resolves 0.4.28 through hylla-ingest",
    },
    Exemption {
        file: "Cargo.toml",
        dep: "rquickjs",
        why: "app/src-tauri's lock resolves 0.12.2 through hylla-workflow",
    },
];

/// One exempted entry: the manifest it lives in, the dependency it names, and
/// why it cannot be exact.
#[derive(Debug, Clone, Copy)]
pub struct Exemption {
    pub file: &'static str,
    pub dep: &'static str,
    pub why: &'static str,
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

    let violations = apply_exemptions(scan(workspace_root, &cargo, &npm, exempt)?, exempt);
    if violations.is_empty() {
        println!(
            "exact-pins: every dependency names one version ({} Cargo.toml, {} package.json swept; \
             {} declared exemption(s))",
            cargo.len(),
            npm.len(),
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

/// Sweeps both manifest sets and returns every violation (empty = clean).
pub fn scan(
    root: &Path,
    cargo: &[PathBuf],
    npm: &[PathBuf],
    exempt: &[Exemption],
) -> Result<Vec<Violation>> {
    let mut out = Vec::new();
    for m in cargo {
        out.extend(scan_cargo(root, m)?);
    }
    for m in npm {
        out.extend(scan_npm(root, m)?);
    }
    out.extend(stale_exemptions(&out, root, cargo, npm, exempt)?);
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

/// A complete `major.minor.patch`, with optional `-prerelease` and `+build`.
/// All three numeric components must be present and numeric: that is what makes
/// the requirement name one version rather than a family.
fn is_full_semver(v: &str) -> bool {
    if v.is_empty() {
        return false;
    }
    let core = v.split(['-', '+']).next().unwrap_or("");
    // A `-`/`+` must introduce a NON-EMPTY label; `1.2.3-` names nothing.
    if v.len() > core.len() && v.len() == core.len() + 1 {
        return false;
    }
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// A `package.json` spec that names no version at all, decided EXPLICITLY so it
/// cannot pass by accident. `workspace:`, `link:`, `file:` and `catalog:` are
/// pinned by their own mechanism — a sibling package, a directory, or the
/// workspace catalog, which is itself a manifest this gate can read. A `git:`,
/// `http:` or bare-URL spec is NOT here: those carry a version only if the
/// remote chooses to, which is the freedom this gate exists to remove.
fn npm_non_version(spec: &str) -> bool {
    ["workspace:", "link:", "file:", "catalog:"]
        .iter()
        .any(|p| spec.starts_with(p))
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
        match kind_index(stack) {
            // Exactly one component below a kind: this value IS a dependency entry.
            Some(at) if at + 2 == stack.len() => {
                let dep = stack[at + 1].clone();
                let table_name = stack[..=at].join(".");
                if let Some(reason) = classify_cargo(value.get_ref()) {
                    out.push(Violation {
                        file: file.to_path_buf(),
                        line: line_at(src, value.span().start),
                        table: table_name,
                        dep,
                        reason,
                    });
                }
            }
            _ => {
                if let DeValue::Table(nested) = value.get_ref() {
                    visit_cargo(nested, src, file, stack, out);
                }
            }
        }
        stack.pop();
    }
}

/// The index of the OUTERMOST component naming a dependency table. Everything
/// below a kind position is a dependency NAME — Cargo lets a crate be called
/// `dependencies`, with `package` supplying the real name.
fn kind_index(parts: &[String]) -> Option<usize> {
    parts.iter().position(|p| CARGO_KINDS.contains(&p.as_str()))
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
                None => {
                    let by_git = t.contains_key("git");
                    let by_path = t.contains_key("path");
                    if by_git {
                        // A git dep is pinned only by an immutable ref.
                        let pinned = ["tag", "rev"].iter().any(|k| t.contains_key(*k));
                        return (!pinned).then(|| {
                            Reason::NotExact(
                                "git dependency with no `tag` or `rev` — a branch moves".into(),
                            )
                        });
                    }
                    if by_path {
                        return None;
                    }
                    Some(Reason::Unreadable(
                        "entry names neither a version, a git ref, nor a path".into(),
                    ))
                }
            }
        }
        other => Some(Reason::Unreadable(format!(
            "dependency entry is {}, not a string or table",
            shape(other)
        ))),
    }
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

/// Scans one `package.json`. Anything that is not an object of string maps at
/// the dependency fields is reported: the gate cannot say what it would install.
fn scan_npm(root: &Path, path: &Path) -> Result<Vec<Violation>> {
    let src = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let file = relative(root, path);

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

    let mut out = Vec::new();
    for field in NPM_FIELDS {
        let Some(value) = root_obj.iter().find(|(k, _)| k == field).map(|(_, v)| v) else {
            continue;
        };
        let json::Value::Object(entries, _) = value else {
            out.push(Violation {
                file: file.clone(),
                line: line_at(&src, value.at()),
                table: field.into(),
                dep: "<field>".into(),
                reason: Reason::Unreadable("dependency field is not an object".into()),
            });
            continue;
        };
        for (dep, spec) in entries {
            let json::Value::String(req, at) = spec else {
                out.push(Violation {
                    file: file.clone(),
                    line: line_at(&src, spec.at()),
                    table: field.into(),
                    dep: dep.clone(),
                    reason: Reason::Unreadable("requirement is not a string".into()),
                });
                continue;
            };
            if npm_non_version(req) || is_exact_npm(req) {
                continue;
            }
            out.push(Violation {
                file: file.clone(),
                line: line_at(&src, *at),
                table: field.into(),
                dep: dep.clone(),
                reason: Reason::NotExact(req.clone()),
            });
        }
    }
    out.sort_by_key(|v| v.line);
    Ok(out)
}

// ----------------------------------------------------------------- the ratchet

/// An exemption row the tree no longer needs: its entry became exact, or the
/// entry is gone. Either way the row now excuses nothing and must be deleted,
/// so the list can only ever shrink.
fn stale_exemptions(
    found: &[Violation],
    root: &Path,
    cargo: &[PathBuf],
    npm: &[PathBuf],
    exempt: &[Exemption],
) -> Result<Vec<Violation>> {
    let present: Vec<PathBuf> = cargo.iter().chain(npm).map(|p| relative(root, p)).collect();
    let mut out = Vec::new();
    for ex in exempt {
        let file = PathBuf::from(ex.file);
        let excuses = found
            .iter()
            .any(|v| v.file == file && v.dep == ex.dep && matches!(v.reason, Reason::NotExact(_)));
        if excuses {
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
    Ok(out)
}

/// Drops the entries `exempt` excuses, leaving what the gate must report.
fn apply_exemptions(violations: Vec<Violation>, exempt: &[Exemption]) -> Vec<Violation> {
    violations
        .into_iter()
        .filter(|v| {
            !matches!(v.reason, Reason::NotExact(_))
                || !exempt
                    .iter()
                    .any(|ex| v.file == Path::new(ex.file) && v.dep == ex.dep)
        })
        .collect()
}

// -------------------------------------------------------------------- the walk

/// Every manifest of one filename the walk reaches, sorted. "Every" is bounded
/// by [`SKIPPED_DIRS`] and by the tree: this descends, it never resolves
/// `members`, so a member declared outside the root is not reached. An entry's
/// OWN `file_type` decides, so a symlinked directory is not descended and a link
/// back up cannot loop the walk.
pub(crate) fn manifests(root: &Path, name: &str) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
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
    Ok(out)
}

/// A directory the walk does not enter.
///
/// A DOT directory is tool state, never a build input of this repository: `.git`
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
            "[dependencies]\na = { path = \"../a\" }\nb = { git = \"https://x.test/b\", tag = \"v1\" }\nc = { git = \"https://x.test/c\", rev = \"abc123\" }\n",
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
        dep: "loose",
        why: "synthetic",
    };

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
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let cargo = manifests(root, "Cargo.toml").unwrap();
        let npm = manifests(root, "package.json").unwrap();
        let raw = {
            let mut out = Vec::new();
            for m in &cargo {
                out.extend(scan_cargo(root, m).unwrap());
            }
            for m in &npm {
                out.extend(scan_npm(root, m).unwrap());
            }
            out
        };
        for ex in EXEMPT {
            assert!(
                raw.iter().any(|v| v.file == Path::new(ex.file)
                    && v.dep == ex.dep
                    && matches!(v.reason, Reason::NotExact(_))),
                "EXEMPT names {}:{} which is not a live range — delete the row",
                ex.file,
                ex.dep
            );
        }
    }

    /// The gate is GREEN on this repository. The load-bearing assertion: it is
    /// what a later caret has to turn red.
    #[test]
    fn this_repository_is_exactly_pinned() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        check(root).unwrap();
    }

    // ------------------------------------------------------------------ helpers

    /// The gate as `check_with` runs it: exemptions applied, ratchet included.
    fn sweep_with(root: &Path, exempt: &[Exemption]) -> Vec<Violation> {
        let cargo = manifests(root, "Cargo.toml").unwrap();
        let npm = manifests(root, "package.json").unwrap();
        apply_exemptions(scan(root, &cargo, &npm, exempt).unwrap(), exempt)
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
