//! `cargo xtask version-set`: sets every place that carries a version, so a bump is one command.
//!
//! `--shared` moves what [`version_bump::prove`] counts as a shared bump and nothing else: the
//! root's `[workspace.package] version`, the requirements of path dependencies on our crates that
//! inherit it, both locks' entries of those crates, and the top-level `version` of each file in
//! [`version_bump::SHARED_VERSION_JSON`]. A crate that declares its own version keeps it, even
//! when it equals the shared one. `--phone` moves the phone app's own version, the top-level
//! `version` of each file in [`PHONE_VERSION_JSON`].
//!
//! Only the version strings change; every other byte of each file stays. No file is written
//! unless every place of a version holds the same one, every place moved, and `version_bump`'s
//! own judge calls the shared edit a bump alone.

use std::collections::BTreeSet;
use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::version_bump::{self, APP_SHELL, Bump, LOCKS, ROOT_MANIFEST, SHARED_VERSION_JSON};

/// The JSON files that carry the phone app's own version in a top-level `version` field. The
/// phone's crate manifest and its Xcode project carry version strings of their own, which a phone
/// bump leaves as they are.
pub(crate) const PHONE_VERSION_JSON: [&str; 2] =
    ["mobile/package.json", "mobile/src-tauri/tauri.conf.json"];

const USAGE: &str = "usage: cargo xtask version-set [--shared <V>] [--phone <V>]

Sets every place that carries a version, in place, and prints each file it changed.
<V> is x.y.z, or `next`: the current version with its last number one higher.

  --shared <V>  the shared version: [workspace.package] version in Cargo.toml, the `=<version>`
                pins of path dependencies on our crates that inherit it, the entries of those
                crates in Cargo.lock and app/src-tauri/Cargo.lock, and the version of
                app/package.json and app/src-tauri/tauri.conf.json. A crate that declares its own
                version keeps it.
  --phone <V>   the phone app's version: mobile/package.json and mobile/src-tauri/tauri.conf.json.

It writes nothing when the places of one version disagree, or when the shared edit is not a bump
alone as xtask/src/version_bump.rs judges it.";

pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let args = match parse_args(args) {
        Ok(Some(args)) => args,
        Ok(None) => {
            println!("{USAGE}");
            return Ok(());
        }
        Err(why) => bail!("{why}\n{USAGE}"),
    };
    for line in set(root, &args).map_err(anyhow::Error::msg)? {
        println!("{line}");
    }
    Ok(())
}

/// A version as `x.y.z`, each a number with no leading zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Version([u64; 3]);

impl Version {
    fn parse(text: &str) -> Option<Version> {
        let mut parts = text.split('.');
        let mut out = [0; 3];
        for slot in &mut out {
            let part = parts.next()?;
            let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            if !digits || (part.len() > 1 && part.starts_with('0')) {
                return None;
            }
            *slot = part.parse().ok()?;
        }
        parts.next().is_none().then_some(Version(out))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [x, y, z] = self.0;
        write!(f, "{x}.{y}.{z}")
    }
}

/// What a flag asks for: a version, or the current one with its last number one higher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Exact(Version),
    Next,
}

impl Target {
    fn parse(text: &str) -> Result<Target, String> {
        if text == "next" {
            return Ok(Target::Next);
        }
        Version::parse(text)
            .map(Target::Exact)
            .ok_or_else(|| format!("{text} is no version of the form x.y.z, nor `next`"))
    }

    /// The version this target sets when `which` version is `current` now.
    fn resolve(self, which: &str, current: &str) -> Result<String, String> {
        let to = match self {
            Target::Exact(v) => v,
            Target::Next => {
                let Version([x, y, z]) = Version::parse(current).ok_or_else(|| {
                    format!("the {which} version {current} is not x.y.z, so it has no next")
                })?;
                let patch = z.checked_add(1).ok_or_else(|| {
                    format!("the {which} version {current} has no larger patch number")
                })?;
                Version([x, y, patch])
            }
        }
        .to_string();
        if to == current {
            return Err(format!(
                "the {which} version is {current} already, so nothing was written"
            ));
        }
        Ok(to)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    shared: Option<Target>,
    phone: Option<Target>,
}

/// The flags, or `None` when help is asked for.
fn parse_args(args: &[String]) -> Result<Option<Args>, String> {
    let mut out = Args::default();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let slot = match flag.as_str() {
            "-h" | "--help" => return Ok(None),
            "--shared" => &mut out.shared,
            "--phone" => &mut out.phone,
            other => return Err(format!("version-set does not take {other}")),
        };
        let value = it
            .next()
            .ok_or_else(|| format!("{flag} needs a version or `next`"))?;
        if slot.replace(Target::parse(value)?).is_some() {
            return Err(format!("{flag} is given twice"));
        }
    }
    if out.shared.is_none() && out.phone.is_none() {
        return Err("version-set needs --shared, --phone or both".to_owned());
    }
    Ok(Some(out))
}

/// One file's new text.
#[derive(Debug)]
struct Edit {
    path: String,
    old: String,
    new: String,
    from: String,
    to: String,
}

/// Sets the versions `args` asks for in the tree at `root`, and returns one line per file
/// changed. When a check refuses, nothing was written; when the file system refuses a write, the
/// error names each file already replaced.
fn set(root: &Path, args: &Args) -> Result<Vec<String>, String> {
    let mut edits = Vec::new();
    if let Some(target) = args.shared {
        edits.extend(shared(root, target)?);
    }
    if let Some(target) = args.phone {
        edits.extend(phone(root, target)?);
    }
    write(root, &edits)?;
    Ok(edits
        .iter()
        .map(|e| format!("{}: {} -> {}", e.path, e.from, e.to))
        .collect())
}

/// The kinds of file that carry the shared version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Root,
    Manifest,
    Lock,
    Json,
}

/// One place that carries a version: its file, what it is there, and what it holds.
#[derive(Debug)]
struct Place {
    file: String,
    what: String,
    holds: String,
}

fn read(root: &Path, path: &str) -> Result<String, String> {
    std::fs::read_to_string(root.join(path)).map_err(|e| format!("{path} cannot be read: {e}"))
}

/// The new texts that move the shared version as `target` asks.
fn shared(root: &Path, target: Target) -> Result<Vec<Edit>, String> {
    let members = version_bump::member_packages(root)?;
    let inherit: BTreeSet<String> = members
        .iter()
        .filter(|m| m.version == version_bump::Versioned::Shared)
        .map(|m| m.name.clone())
        .collect();
    let mut files = vec![(ROOT_MANIFEST.to_owned(), Kind::Root)];
    files.extend(members.iter().map(|m| (m.manifest.clone(), Kind::Manifest)));
    files.push((format!("{APP_SHELL}/Cargo.toml"), Kind::Manifest));
    files.extend(LOCKS.iter().map(|p| ((*p).to_owned(), Kind::Lock)));
    files.extend(
        SHARED_VERSION_JSON
            .iter()
            .map(|p| ((*p).to_owned(), Kind::Json)),
    );

    let mut texts = Vec::new();
    let mut before = Vec::new();
    for (path, kind) in files {
        let text = read(root, &path)?;
        before.extend(places(&path, kind, &text, &inherit)?);
        texts.push((path, kind, text));
    }
    let from = before
        .iter()
        .find(|p| p.file == ROOT_MANIFEST && p.what == WORKSPACE_VERSION)
        .map(|p| p.holds.clone())
        .ok_or_else(|| format!("the root {ROOT_MANIFEST} has no [workspace.package] version"))?;
    agree("shared", &before, &from)?;
    let to = target.resolve("shared", &from)?;

    let mut edits = Vec::new();
    let mut after = Vec::new();
    for (path, kind, old) in texts {
        let new = match kind {
            Kind::Root => edit_pins(&edit_root(&old, &from, &to), &inherit, &from, &to),
            Kind::Manifest => edit_pins(&old, &inherit, &from, &to),
            Kind::Lock => edit_lock(&old, &inherit, &from, &to),
            Kind::Json => edit_json(&old, &from, &to),
        };
        after.extend(places(&path, kind, &new, &inherit)?);
        if new != old {
            edits.push(Edit {
                path,
                old,
                new,
                from: from.clone(),
                to: to.clone(),
            });
        }
    }
    moved(&after, &to)?;

    let own = version_bump::own_version_packages(root)?;
    let changed: Vec<String> = edits.iter().map(|e| e.path.clone()).collect();
    let judged = version_bump::prove(&changed, &own, &|path: &str| {
        edits
            .iter()
            .find(|e| e.path == path)
            .map(|e| (e.old.clone(), e.new.clone()))
            .ok_or_else(|| format!("{path} is not in the edit"))
    });
    let want = Bump { from, to };
    match judged {
        Ok(bump) if bump == want => Ok(edits),
        Ok(bump) => Err(format!(
            "version_bump judges the edit a move from {} to {}, not from {} to {}, so nothing \
             was written",
            bump.from, bump.to, want.from, want.to
        )),
        Err(why) => Err(format!(
            "version_bump judges the edit no bump alone, so nothing was written: {why}"
        )),
    }
}

/// The new texts that move the phone app's version as `target` asks.
fn phone(root: &Path, target: Target) -> Result<Vec<Edit>, String> {
    let mut texts = Vec::new();
    let mut before = Vec::new();
    for path in PHONE_VERSION_JSON {
        let text = read(root, path)?;
        before.extend(places(path, Kind::Json, &text, &BTreeSet::new())?);
        texts.push((path, text));
    }
    let from = before[0].holds.clone();
    agree("phone", &before, &from)?;
    let to = target.resolve("phone", &from)?;
    let mut edits = Vec::new();
    let mut after = Vec::new();
    for (path, old) in texts {
        let new = edit_json(&old, &from, &to);
        after.extend(places(path, Kind::Json, &new, &BTreeSet::new())?);
        let bump = Bump {
            from: from.clone(),
            to: to.clone(),
        };
        version_bump::json(&old, &new, &bump)
            .map_err(|why| format!("{path}: {why}, so nothing was written"))?;
        edits.push(Edit {
            path: path.to_owned(),
            old,
            new,
            from: from.clone(),
            to: to.clone(),
        });
    }
    moved(&after, &to)?;
    Ok(edits)
}

/// What the root's own place of the shared version is called.
const WORKSPACE_VERSION: &str = "[workspace.package] version";

/// Every place that carries the shared version in one file, read from its parsed text. `inherit`
/// names the packages that take the shared version. The root carries it in its
/// `[workspace.package]` and in the pins of its `[workspace.dependencies]`.
fn places(
    path: &str,
    kind: Kind,
    text: &str,
    inherit: &BTreeSet<String>,
) -> Result<Vec<Place>, String> {
    let place = |what: &str, holds: &str| Place {
        file: path.to_owned(),
        what: what.to_owned(),
        holds: holds.to_owned(),
    };
    let mut out = Vec::new();
    match kind {
        Kind::Root => {
            let doc = version_bump::toml_table(text, path)?;
            let version = doc
                .get("workspace")
                .and_then(|w| w.get("package"))
                .and_then(|p| p.get("version"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("{path} has no [workspace.package] version"))?;
            out.push(place(WORKSPACE_VERSION, version));
            out.extend(places(path, Kind::Manifest, text, inherit)?);
        }
        Kind::Manifest => {
            let doc = version_bump::toml_table(text, path)?;
            for keys in version_bump::dependency_tables(&doc) {
                let Some(table) = version_bump::table_at(&doc, &keys) else {
                    continue;
                };
                for (key, spec) in table {
                    let Some(spec) = spec.as_table() else {
                        continue;
                    };
                    let package = spec.get("package").and_then(|p| p.as_str()).unwrap_or(key);
                    let requirement = spec.get("version").and_then(|v| v.as_str());
                    if let Some(requirement) = requirement
                        && spec.contains_key("path")
                        && inherit.contains(package)
                    {
                        out.push(place(&format!("{} {key}", keys.join(".")), requirement));
                    }
                }
            }
        }
        Kind::Lock => {
            let doc = version_bump::toml_table(text, path)?;
            let entries = doc.get("package").and_then(|p| p.as_array());
            for entry in entries.into_iter().flatten() {
                let s = |k: &str| entry.get(k).and_then(|v| v.as_str());
                if let (Some(name), Some(version), None) = (s("name"), s("version"), s("source"))
                    && inherit.contains(name)
                {
                    out.push(place(name, version));
                }
            }
        }
        Kind::Json => {
            let doc: serde_json::Value =
                serde_json::from_str(text).map_err(|e| format!("{path} does not parse: {e}"))?;
            let version = doc
                .get("version")
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("{path} has no top-level version"))?;
            out.push(place("version", version));
        }
    }
    Ok(out)
}

/// `Err`, naming each file and what it holds, unless every place holds `version`.
fn agree(which: &str, places: &[Place], version: &str) -> Result<(), String> {
    if places.iter().all(|p| version_bump::pins(&p.holds, version)) {
        return Ok(());
    }
    // Each file, and each value it holds with the places that hold it.
    type Held<'a> = Vec<(&'a str, Vec<&'a str>)>;
    let mut files: Vec<(&str, Held)> = Vec::new();
    for p in places {
        if files.last().is_none_or(|(file, _)| *file != p.file) {
            files.push((p.file.as_str(), Vec::new()));
        }
        let held = &mut files.last_mut().expect("pushed above").1;
        match held.iter_mut().find(|(holds, _)| *holds == p.holds) {
            Some((_, whats)) => whats.push(p.what.as_str()),
            None => held.push((p.holds.as_str(), vec![p.what.as_str()])),
        }
    }
    let mut out =
        format!("the {which} version is not the same in every place, so nothing was written:");
    for (file, held) in files {
        let held: Vec<String> = held
            .iter()
            .map(|(holds, whats)| format!("{holds} ({})", whats.join(", ")))
            .collect();
        out.push_str(&format!("\n  {file}: {}", held.join("; ")));
    }
    Err(out)
}

/// `Err` naming the first place an edit did not move to `to`.
fn moved(places: &[Place], to: &str) -> Result<(), String> {
    match places.iter().find(|p| !version_bump::pins(&p.holds, to)) {
        None => Ok(()),
        Some(p) => Err(format!(
            "{}: {} still holds {}; it is written in a form version-set does not edit, so \
             nothing was written",
            p.file, p.what, p.holds
        )),
    }
}

/// Writes every edit, each beside its file first and then moved over it, so a failed write
/// leaves no file half written.
fn write(root: &Path, edits: &[Edit]) -> Result<(), String> {
    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::new();
    let unstage = |staged: &[(PathBuf, PathBuf)]| {
        for (tmp, _) in staged {
            let _ = std::fs::remove_file(tmp);
        }
    };
    for e in edits {
        let target = root.join(&e.path);
        let name = target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let tmp = target.with_file_name(format!(".{name}.version-set"));
        let stage = std::fs::File::create_new(&tmp).and_then(|mut file| {
            use std::io::Write;
            staged.push((tmp, target.clone()));
            file.write_all(e.new.as_bytes())?;
            file.set_permissions(std::fs::metadata(target)?.permissions())
        });
        if let Err(err) = stage {
            unstage(&staged);
            return Err(format!(
                "{} cannot be written, so nothing was written: {err}",
                e.path
            ));
        }
    }
    for (at, (tmp, target)) in staged.iter().enumerate() {
        if let Err(err) = std::fs::rename(tmp, target) {
            unstage(&staged[at..]);
            let done: Vec<String> = edits[..at].iter().map(|e| e.path.clone()).collect();
            return Err(format!(
                "{} cannot be replaced: {err}; written before it: {}",
                edits[at].path,
                if done.is_empty() {
                    "none".to_owned()
                } else {
                    done.join(", ")
                }
            ));
        }
    }
    Ok(())
}

/// The byte range of the string value of `key` in one TOML line, `key = "value"`, where `key` is
/// a bare key of its own: at the line's start or after `{`, `,` or a blank. A comment is no part
/// of the line here.
fn toml_string(line: &str, key: &str) -> Option<Range<usize>> {
    let line = &line[..comment_start(line)];
    for (at, _) in line.match_indices(key) {
        let before = line[..at].chars().next_back();
        if !before.is_none_or(|c| c == '{' || c == ',' || c.is_whitespace()) {
            continue;
        }
        let Some(value) = line[at + key.len()..].trim_start().strip_prefix('=') else {
            continue;
        };
        let Some(inner) = value.trim_start().strip_prefix('"') else {
            continue;
        };
        let start = line.len() - inner.len();
        return Some(start..start + inner.find('"')?);
    }
    None
}

/// Where the comment of one TOML line starts: its first `#` outside a string, or the line's end.
fn comment_start(line: &str) -> usize {
    let b = line.as_bytes();
    let mut quote = None;
    let mut i = 0;
    while i < b.len() {
        match (quote, b[i]) {
            (None, b'#') => return i,
            (None, q @ (b'"' | b'\'')) => quote = Some(q),
            (Some(b'"'), b'\\') => i += 1,
            (Some(q), c) if c == q => quote = None,
            _ => {}
        }
        i += 1;
    }
    b.len()
}

/// The header of a TOML table line, `[a.b]` or `[[a]]`, without its brackets.
fn header(line: &str) -> Option<&str> {
    let line = line.trim();
    let inner = match line.strip_prefix("[[") {
        Some(rest) => &rest[..rest.rfind("]]")?],
        None => {
            let rest = line.strip_prefix('[')?;
            &rest[..rest.rfind(']')?]
        }
    };
    Some(inner.trim())
}

/// The text's lines, each with its line end, grouped by table: each table's header and the
/// range of the lines under it. The lines before the first header come first, with no header.
fn tables(lines: &[String]) -> Vec<(Option<String>, Range<usize>)> {
    let mut out = vec![(None, 0..0)];
    for (at, line) in lines.iter().enumerate() {
        match header(line) {
            Some(h) => out.push((Some(h.to_owned()), at + 1..at + 1)),
            None => out.last_mut().expect("starts with one").1.end = at + 1,
        }
    }
    out
}

fn lines_of(text: &str) -> Vec<String> {
    text.split_inclusive('\n').map(str::to_owned).collect()
}

/// Sets the value of `key` on line `line` to `to` when it is `from`.
fn set_value(line: &mut String, key: &str, from: &str, to: &str) {
    if let Some(range) = toml_string(line, key)
        && line[range.clone()] == *from
    {
        line.replace_range(range, to);
    }
}

/// The value of `key` on one of `lines`, as the first line that gives it says.
fn value_in<'a>(lines: &'a [String], key: &str) -> Option<(usize, &'a str)> {
    lines.iter().enumerate().find_map(|(at, line)| {
        if !line.trim_start().starts_with(key) {
            return None;
        }
        toml_string(line, key).map(|r| (at, &line[r]))
    })
}

/// The root manifest with its `[workspace.package] version` moved from `from` to `to`.
fn edit_root(text: &str, from: &str, to: &str) -> String {
    let mut lines = lines_of(text);
    for (header, range) in tables(&lines) {
        if header.as_deref() != Some("workspace.package") {
            continue;
        }
        if let Some((at, _)) = value_in(&lines[range.clone()], "version") {
            set_value(&mut lines[range.start + at], "version", from, to);
        }
    }
    lines.concat()
}

/// Whether the table header `h` names a dependency table.
fn dependency_table(h: &str) -> bool {
    h == "workspace.dependencies"
        || ["dependencies", "dev-dependencies", "build-dependencies"]
            .iter()
            .any(|k| h == *k || (h.starts_with("target.") && h.ends_with(&format!(".{k}"))))
}

/// A manifest with each path dependency on an `inherit` package that pins `from` moved to pin
/// `to`, written inline (`a = { path = "..", version = "=x" }`) or as its own table
/// (`[dependencies.a]`).
fn edit_pins(text: &str, inherit: &BTreeSet<String>, from: &str, to: &str) -> String {
    let mut lines = lines_of(text);
    let pin = |requirement: &str| {
        version_bump::pins(requirement, from).then(|| requirement.replacen(from, to, 1))
    };
    for (header, range) in tables(&lines) {
        let Some(header) = header else {
            continue;
        };
        if dependency_table(&header) {
            for line in &mut lines[range] {
                let Some((key, _)) = line.split_once('=') else {
                    continue;
                };
                let key = key.trim().trim_matches('"');
                let package = toml_string(line, "package").map_or(key, |r| &line[r]);
                if !inherit.contains(package) || toml_string(line, "path").is_none() {
                    continue;
                }
                if let Some(r) = toml_string(line, "version")
                    && let Some(new) = pin(&line[r.clone()])
                {
                    line.replace_range(r, &new);
                }
            }
        } else if let Some((table, key)) = header.rsplit_once('.')
            && dependency_table(table)
        {
            let block = &lines[range.clone()];
            let key = key.trim().trim_matches('"');
            let package = value_in(block, "package").map_or(key, |(_, p)| p);
            if !inherit.contains(package) || value_in(block, "path").is_none() {
                continue;
            }
            if let Some((at, requirement)) = value_in(block, "version")
                && let Some(new) = pin(requirement)
            {
                let line = &mut lines[range.start + at];
                let r = toml_string(line, "version").expect("found above");
                line.replace_range(r, &new);
            }
        }
    }
    lines.concat()
}

/// A lock with the entry of each `inherit` path package (no `source`) at `from` moved to `to`.
fn edit_lock(text: &str, inherit: &BTreeSet<String>, from: &str, to: &str) -> String {
    let mut lines = lines_of(text);
    for (header, range) in tables(&lines) {
        if header.as_deref() != Some("package") {
            continue;
        }
        let block = &lines[range.clone()];
        let ours = value_in(block, "source").is_none()
            && value_in(block, "name").is_some_and(|(_, n)| inherit.contains(n));
        if let (true, Some((at, _))) = (ours, value_in(block, "version")) {
            set_value(&mut lines[range.start + at], "version", from, to);
        }
    }
    lines.concat()
}

/// A JSON text with its top-level `version` moved from `from` to `to`.
fn edit_json(text: &str, from: &str, to: &str) -> String {
    match top_level_string(text, "version") {
        Some(r) if text[r.clone()] == *from => {
            let mut out = text.to_owned();
            out.replace_range(r, to);
            out
        }
        _ => text.to_owned(),
    }
}

/// The byte range of the string value of the top-level object's `key`, inside its quotes.
fn top_level_string(text: &str, key: &str) -> Option<Range<usize>> {
    let b = text.as_bytes();
    // The index of the quote that closes the string opened at `at`.
    let close = |at: usize| -> Option<usize> {
        let mut i = at + 1;
        while i < b.len() {
            match b[i] {
                b'\\' => i += 2,
                b'"' => return Some(i),
                _ => i += 1,
            }
        }
        None
    };
    let skip_blank = |mut i: usize| {
        while b.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        i
    };
    let (mut depth, mut at_key, mut i) = (0usize, false, 0);
    while i < b.len() {
        match b[i] {
            b'"' => {
                let end = close(i)?;
                if depth == 1 && at_key && text[i + 1..end] == *key {
                    let colon = skip_blank(end + 1);
                    if b.get(colon) != Some(&b':') {
                        return None;
                    }
                    let open = skip_blank(colon + 1);
                    if b.get(open) != Some(&b'"') {
                        return None;
                    }
                    return Some(open + 1..close(open)?);
                }
                at_key = false;
                i = end;
            }
            b'{' | b'[' => {
                depth += 1;
                at_key = depth == 1 && b[i] == b'{';
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            b',' => at_key = depth == 1,
            _ => {}
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHARED: &str = "0.0.5";
    const PHONE: &str = "0.0.3";

    /// A small tree with every kind of place, the shared version at `shared` and the phone's at
    /// `phone`. Beside them stand things that must never move: a crate with its own version equal
    /// to the shared one, a pin on it, a registry lock entry of one of our names at the shared
    /// version, a pin written in a comment, and nested JSON `version` fields.
    fn files(shared: &str, phone: &str) -> Vec<(&'static str, String)> {
        vec![
            (
                "Cargo.toml",
                format!(
                    "# The fixture workspace.\n[workspace]\nmembers = [\"crates/*\", \"tool\"]\n\
                     exclude = [\"app/src-tauri\"]\n\n[workspace.package]\nversion = \"{shared}\"\n\
                     edition = \"2024\"\nrust-version = \"1.99.0\"\n\n[workspace.dependencies]\n\
                     serde = {{ version = \"=1.0.0\" }}\n\
                     alpha = {{ path = \"crates/alpha\", version = \"={shared}\" }}\n"
                ),
            ),
            (
                "crates/alpha/Cargo.toml",
                "[package]\nname = \"alpha\"\nversion.workspace = true\n".to_owned(),
            ),
            (
                "crates/beta/Cargo.toml",
                format!(
                    "[package]\nname = \"beta\"\nversion = {{ workspace = true }}\n\n\
                     [dependencies]\nalpha = {{ version = \"={shared}\", path = \"../alpha\" }}\n\
                     own = {{ version = \"=0.0.5\", path = \"../own\" }}\n\
                     serde = {{ workspace = true }}\n\n[target.'cfg(unix)'.dependencies]\n\
                     renamed = {{ path = \"../alpha\", package = \"alpha\", version=\"={shared}\" }}\n\n\
                     [dev-dependencies.alpha-again]\npackage = \"alpha\"\npath = \"../alpha\"\n\
                     version = \"={shared}\"\n"
                ),
            ),
            (
                "crates/own/Cargo.toml",
                "[package]\nname = \"own\"\nversion = \"0.0.5\"\n".to_owned(),
            ),
            (
                "tool/Cargo.toml",
                "[package]\nname = \"tool\"\nversion = \"0.0.0\"\n\n[dependencies]\n\
                 own = { version = \"=0.0.5\", path = \"../crates/own\" }\n\
                 alpha = { path = \"../crates/alpha\" } # version = \"=0.0.5\"\n"
                    .to_owned(),
            ),
            (
                "Cargo.lock",
                format!(
                    "# This file is automatically @generated by Cargo.\nversion = 4\n\n\
                     [[package]]\nname = \"alpha\"\nversion = \"{shared}\"\n\n\
                     [[package]]\nname = \"alpha\"\nversion = \"0.0.5\"\n\
                     source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
                     checksum = \"abcd\"\n\n\
                     [[package]]\nname = \"beta\"\nversion = \"{shared}\"\n\
                     dependencies = [\n \"own\",\n \"serde\",\n]\n\n\
                     [[package]]\nname = \"own\"\nversion = \"0.0.5\"\n\n\
                     [[package]]\nname = \"serde\"\nversion = \"1.0.0\"\n\
                     source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n\
                     [[package]]\nname = \"tool\"\nversion = \"0.0.0\"\n"
                ),
            ),
            (
                "app/src-tauri/Cargo.toml",
                format!(
                    "[package]\nname = \"app\"\nversion = \"0.0.5\"\n\n[dependencies]\n\
                     alpha = {{ version = \"={shared}\", path = \"../../crates/alpha\" }}\n\
                     own = {{ version = \"=0.0.5\", path = \"../../crates/own\" }}\n"
                ),
            ),
            (
                "app/src-tauri/Cargo.lock",
                format!(
                    "version = 4\n\n[[package]]\nname = \"alpha\"\nversion = \"{shared}\"\n\n\
                     [[package]]\nname = \"app\"\nversion = \"0.0.5\"\n\n\
                     [[package]]\nname = \"own\"\nversion = \"0.0.5\"\n"
                ),
            ),
            (
                "app/package.json",
                format!(
                    "{{\n  \"name\": \"fixture\",\n  \"nested\": {{ \"version\": \"0.0.5\" }},\n  \
                     \"list\": [{{ \"version\": \"0.0.5\" }}],\n  \"version\": \"{shared}\",\n  \
                     \"private\": true\n}}\n"
                ),
            ),
            (
                "app/src-tauri/tauri.conf.json",
                format!(
                    "{{\"bundle\":{{\"version\":\"0.0.5\"}},\"note\":\"a \\\"version\\\"\",\
                     \"version\":\"{shared}\",\"identifier\":\"x\"}}"
                ),
            ),
            (
                "mobile/package.json",
                format!("{{\n\t\"name\": \"phone\",\n\t\"version\": \"{phone}\"\n}}\n"),
            ),
            (
                "mobile/src-tauri/tauri.conf.json",
                format!("{{\n  \"version\" : \"{phone}\",\n  \"identifier\": \"y\"\n}}\n"),
            ),
        ]
    }

    fn lay_out(root: &Path, files: &[(&str, String)]) {
        for (path, text) in files {
            let at = root.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
    }

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        lay_out(dir.path(), &files(SHARED, PHONE));
        dir
    }

    /// Each file's text in the tree at `root`, for the paths of the fixture.
    fn snapshot(root: &Path) -> Vec<(&'static str, String)> {
        files(SHARED, PHONE)
            .into_iter()
            .map(|(path, _)| (path, std::fs::read_to_string(root.join(path)).unwrap()))
            .collect()
    }

    fn exact(v: &str) -> Option<Target> {
        Some(Target::Exact(Version::parse(v).unwrap()))
    }

    const SHARED_FILES: [&str; 7] = [
        "Cargo.toml",
        "crates/beta/Cargo.toml",
        "app/src-tauri/Cargo.toml",
        "Cargo.lock",
        "app/src-tauri/Cargo.lock",
        "app/package.json",
        "app/src-tauri/tauri.conf.json",
    ];

    /// Each target sets exactly the places of its version: after the run every file is the
    /// fixture written at the new versions, byte for byte, so nothing else moved, and the
    /// version_bump judge calls the shared edit a bump.
    #[test]
    fn each_target_sets_every_place_and_keeps_every_other_byte() {
        // What a case is, its shared and phone targets, and the versions they set.
        type Case<'a> = (&'a str, Option<Target>, Option<Target>, &'a str, &'a str);
        let cases: [Case; 6] = [
            ("shared to a version", exact("0.1.0"), None, "0.1.0", PHONE),
            ("shared to next", Some(Target::Next), None, "0.0.6", PHONE),
            (
                "shared down for a reset",
                exact("0.0.1"),
                None,
                "0.0.1",
                PHONE,
            ),
            ("phone to next", None, Some(Target::Next), SHARED, "0.0.4"),
            ("phone to a version", None, exact("1.2.3"), SHARED, "1.2.3"),
            (
                "both to next",
                Some(Target::Next),
                Some(Target::Next),
                "0.0.6",
                "0.0.4",
            ),
        ];
        for (what, shared, phone, shared_to, phone_to) in cases {
            let dir = fixture();
            let lines = set(dir.path(), &Args { shared, phone }).expect(what);
            let mut want_lines = Vec::new();
            if shared.is_some() {
                want_lines.extend(SHARED_FILES.map(|p| format!("{p}: {SHARED} -> {shared_to}")));
            }
            if phone.is_some() {
                want_lines
                    .extend(PHONE_VERSION_JSON.map(|p| format!("{p}: {PHONE} -> {phone_to}")));
            }
            assert_eq!(lines, want_lines, "{what}");
            let got = snapshot(dir.path());
            for ((path, want), (_, got)) in files(shared_to, phone_to).iter().zip(&got) {
                assert_eq!(got, want, "{what}: {path}");
            }
            if shared.is_none() {
                continue;
            }
            let old = files(SHARED, PHONE);
            let changed: Vec<String> = SHARED_FILES.map(str::to_owned).to_vec();
            let own = version_bump::own_version_packages(dir.path()).unwrap();
            let judged = version_bump::prove(&changed, &own, &|path: &str| {
                let old = old.iter().find(|(p, _)| *p == path).unwrap().1.clone();
                let new = got.iter().find(|(p, _)| *p == path).unwrap().1.clone();
                Ok((old, new))
            });
            assert_eq!(
                judged,
                Ok(Bump {
                    from: SHARED.to_owned(),
                    to: shared_to.to_owned()
                }),
                "{what}"
            );
        }
    }

    /// When the places of a version disagree, or the target is the version already, the run
    /// says where and writes nothing, the other version's files too.
    #[test]
    fn a_disagreement_or_no_move_is_refused_and_nothing_is_written() {
        let next = Some(Target::Next);
        let cases: [(&str, &str, &str, &str, Args, &str); 6] = [
            (
                "a lock entry behind",
                "Cargo.lock",
                "name = \"beta\"\nversion = \"0.0.5\"",
                "name = \"beta\"\nversion = \"0.0.4\"",
                Args {
                    shared: next,
                    phone: None,
                },
                "\n  Cargo.lock: 0.0.5 (alpha); 0.0.4 (beta)\n",
            ),
            (
                "a pin behind",
                "crates/beta/Cargo.toml",
                "alpha = { version = \"=0.0.5\"",
                "alpha = { version = \"=0.0.4\"",
                Args {
                    shared: next,
                    phone: None,
                },
                "\n  crates/beta/Cargo.toml: =0.0.4 (dependencies alpha); \
                 =0.0.5 (target.cfg(unix).dependencies renamed, dev-dependencies alpha-again)\n",
            ),
            (
                "the app's version ahead",
                "app/package.json",
                "\"version\": \"0.0.5\",\n  \"private\"",
                "\"version\": \"0.0.6\",\n  \"private\"",
                Args {
                    shared: next,
                    phone: None,
                },
                "\n  app/package.json: 0.0.6 (version)\n",
            ),
            (
                "the phone's files apart, beside a good shared move",
                "mobile/package.json",
                "\"version\": \"0.0.3\"",
                "\"version\": \"0.0.2\"",
                Args {
                    shared: next,
                    phone: next,
                },
                "the phone version is not the same in every place, so nothing was written:\n  \
                 mobile/package.json: 0.0.2 (version)\n  mobile/src-tauri/tauri.conf.json: 0.0.3 \
                 (version)",
            ),
            (
                "the shared version already",
                "Cargo.toml",
                "",
                "",
                Args {
                    shared: exact(SHARED),
                    phone: None,
                },
                "the shared version is 0.0.5 already, so nothing was written",
            ),
            (
                "the phone version already",
                "Cargo.toml",
                "",
                "",
                Args {
                    shared: next,
                    phone: exact(PHONE),
                },
                "the phone version is 0.0.3 already, so nothing was written",
            ),
        ];
        for (what, path, from, to, args, want) in cases {
            let dir = fixture();
            let at = dir.path().join(path);
            let text = std::fs::read_to_string(&at).unwrap();
            assert!(text.contains(from), "{what}: the anchor moved");
            std::fs::write(&at, text.replacen(from, to, 1)).unwrap();
            let before = snapshot(dir.path());
            let got = set(dir.path(), &args).expect_err(what);
            assert!(got.contains(want), "{what}: {got}");
            assert_eq!(snapshot(dir.path()), before, "{what}: a file was written");
            let left: Vec<_> = std::fs::read_dir(at.parent().unwrap())
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().ends_with(".version-set"))
                .collect();
            assert!(left.is_empty(), "{what}: {left:?}");
        }
    }

    #[test]
    fn phone_updates_preserve_unrelated_sibling_files() {
        let dir = fixture();
        let sibling = dir
            .path()
            .join("mobile/src-tauri/.tauri.conf.json.version-set");
        std::fs::write(&sibling, "unrelated").unwrap();
        let before = snapshot(dir.path());
        let err = run(dir.path(), &["--phone".into(), "next".into()]).unwrap_err();
        assert!(err.to_string().contains("mobile/src-tauri/tauri.conf.json"));
        assert_eq!(std::fs::read_to_string(sibling).unwrap(), "unrelated");
        assert_eq!(snapshot(dir.path()), before);
        assert!(!dir.path().join("mobile/.package.json.version-set").exists());
    }

    #[test]
    fn unreadable_glob_member_prevents_shared_bump() {
        let dir = fixture();
        let before = snapshot(dir.path());
        let member = dir.path().join("crates/extra");
        std::fs::create_dir(&member).unwrap();
        std::fs::write(member.join("Cargo.toml"), [0xff]).unwrap();
        let err = run(dir.path(), &["--shared".into(), "next".into()]).unwrap_err();
        assert!(err.to_string().contains("crates/extra/Cargo.toml"));
        assert_eq!(snapshot(dir.path()), before);
    }

    #[test]
    fn next_refuses_patch_overflow_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        lay_out(dir.path(), &files(SHARED, "0.0.18446744073709551615"));
        let before = snapshot(dir.path());
        let err = run(dir.path(), &["--phone".into(), "next".into()]).unwrap_err();
        assert!(err.to_string().contains("0.0.18446744073709551615"));
        assert_eq!(snapshot(dir.path()), before);
    }

    /// A member that the root lists twice, or under a glob and by name in another spelling, is
    /// still one manifest: each file is edited once and nothing is left beside it.
    #[test]
    fn a_member_listed_twice_is_edited_once() {
        let dir = fixture();
        let at = dir.path().join("Cargo.toml");
        let text = std::fs::read_to_string(&at).unwrap();
        let listed = "members = [\"crates/*\", \"tool\"]";
        assert!(text.contains(listed), "the anchor moved");
        let twice = "members = [\"crates/*\", \"crates/beta\", \"./crates/beta/\", \"tool/\"]";
        std::fs::write(&at, text.replacen(listed, twice, 1)).unwrap();
        let args = Args {
            shared: Some(Target::Next),
            phone: None,
        };
        let lines = set(dir.path(), &args).unwrap();
        assert_eq!(
            lines,
            SHARED_FILES
                .map(|p| format!("{p}: {SHARED} -> 0.0.6"))
                .to_vec()
        );
        let beta = std::fs::read_to_string(dir.path().join("crates/beta/Cargo.toml")).unwrap();
        assert_eq!(beta, files("0.0.6", PHONE)[2].1);
        let left: Vec<_> = std::fs::read_dir(dir.path().join("crates/beta"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".version-set"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn arguments_and_versions_parse_or_are_refused() {
        let s = |args: &[&str]| args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        let ok: [(&str, &[&str], Option<Args>); 4] = [
            (
                "shared next",
                &["--shared", "next"],
                Some(Args {
                    shared: Some(Target::Next),
                    phone: None,
                }),
            ),
            (
                "both",
                &["--phone", "1.20.3", "--shared", "0.0.30"],
                Some(Args {
                    shared: exact("0.0.30"),
                    phone: exact("1.20.3"),
                }),
            ),
            ("help", &["--help"], None),
            ("help after a flag", &["--shared", "next", "-h"], None),
        ];
        for (what, args, want) in ok {
            assert_eq!(parse_args(&s(args)), Ok(want), "{what}");
        }
        let refused: [(&str, &[&str], &str); 8] = [
            ("no flag", &[], "needs --shared, --phone or both"),
            ("no value", &["--shared"], "--shared needs a version"),
            ("two numbers", &["--shared", "1.2"], "1.2 is no version"),
            (
                "four numbers",
                &["--shared", "1.2.3.4"],
                "1.2.3.4 is no version",
            ),
            (
                "a leading v",
                &["--phone", "v1.2.3"],
                "v1.2.3 is no version",
            ),
            (
                "a leading zero",
                &["--phone", "1.02.3"],
                "1.02.3 is no version",
            ),
            (
                "twice",
                &["--shared", "next", "--shared", "next"],
                "--shared is given twice",
            ),
            ("an unknown flag", &["--all", "next"], "does not take --all"),
        ];
        for (what, args, want) in refused {
            let got = parse_args(&s(args)).expect_err(what);
            assert!(got.contains(want), "{what}: {got}");
        }
        assert_eq!(
            Target::Next.resolve("shared", "0.0.22"),
            Ok("0.0.23".to_owned())
        );
        assert_eq!(
            Target::Next.resolve("shared", "0.9.99"),
            Ok("0.9.100".to_owned())
        );
    }

    /// On copies of this repository's own version files, a shared and a phone `next` change the
    /// version files and every manifest that pins an inheriting crate, and the version_bump judge
    /// accepts the shared edit.
    #[test]
    fn a_set_on_this_repositorys_files_is_a_bump_the_judge_accepts() {
        let real = crate::workspace_root().expect("the test binary runs inside the workspace");
        let members = version_bump::member_packages(&real).unwrap();
        let inherit: BTreeSet<String> = members
            .iter()
            .filter(|m| m.version == version_bump::Versioned::Shared)
            .map(|m| m.name.clone())
            .collect();
        let mut paths: Vec<String> = members.into_iter().map(|m| m.manifest).collect();
        paths.push(ROOT_MANIFEST.to_owned());
        paths.push(format!("{APP_SHELL}/Cargo.toml"));
        paths.extend(LOCKS.map(str::to_owned));
        paths.extend(SHARED_VERSION_JSON.map(str::to_owned));
        paths.extend(PHONE_VERSION_JSON.map(str::to_owned));
        let dir = tempfile::tempdir().unwrap();
        let old: Vec<(&str, String)> = paths
            .iter()
            .map(|p| (p.as_str(), std::fs::read_to_string(real.join(p)).unwrap()))
            .collect();
        lay_out(dir.path(), &old);
        let args = Args {
            shared: Some(Target::Next),
            phone: Some(Target::Next),
        };
        let lines = set(dir.path(), &args).unwrap();
        let changed: Vec<String> = lines
            .iter()
            .map(|l| l.split_once(": ").unwrap().0.to_owned())
            .collect();
        let mut want: Vec<String> = [ROOT_MANIFEST]
            .into_iter()
            .chain(LOCKS)
            .chain(SHARED_VERSION_JSON)
            .chain(PHONE_VERSION_JSON)
            .map(str::to_owned)
            .collect();
        want.extend(
            old.iter()
                .filter(|(p, text)| {
                    p.ends_with("/Cargo.toml")
                        && !places(p, Kind::Manifest, text, &inherit)
                            .unwrap()
                            .is_empty()
                })
                .map(|(p, _)| (*p).to_owned()),
        );
        for path in &want {
            assert!(changed.contains(path), "{path}: {lines:?}");
        }
        assert_eq!(changed.len(), want.len(), "{lines:?}");
        let shared: Vec<String> = changed
            .into_iter()
            .filter(|c| !PHONE_VERSION_JSON.contains(&c.as_str()))
            .collect();
        let old_text = |path: &str| old.iter().find(|(p, _)| *p == path).unwrap().1.clone();
        let own = version_bump::own_version_packages(dir.path()).unwrap();
        let judged = version_bump::prove(&shared, &own, &|path: &str| {
            Ok((
                old_text(path),
                std::fs::read_to_string(dir.path().join(path)).unwrap(),
            ))
        });
        let root = old_text(ROOT_MANIFEST);
        let from = places(ROOT_MANIFEST, Kind::Root, &root, &BTreeSet::new())
            .unwrap()
            .remove(0)
            .holds;
        let to = Target::Next.resolve("shared", &from).unwrap();
        assert_eq!(judged, Ok(Bump { from, to }));
    }
}
