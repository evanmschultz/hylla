//! `cargo xtask licences [--check]`: the open-source licences the About page shows.
//!
//! Generated, never hand-kept, so a dependency change cannot leave the page behind. Two files:
//!
//! - `licences.json`, one package per line: name, version, SPDX licence, link, and which texts are
//!   its own.
//! - `licence-texts.json`, every licence and NOTICE text those packages ship, stored once however
//!   many packages share it. MIT and Apache-2.0 attribution in a binary needs the texts, not only
//!   their names.
//!
//! A package's texts are every licence, notice, copying, patents or third-party file anywhere in
//! it, and every file inside a licence-named folder: code a package took from someone else keeps
//! that author's notice, often beside the code it covers (ring's `third_party/fiat/LICENSE`) or
//! under a name no root-level rule would see (faster-hex's `LICENSE-THIRD-PARTY/`). Its
//! attribution files at the root (`AUTHORS`, `CONTRIBUTORS`, `COPYRIGHT`, any case) ship too: they
//! are often the only place a package names its copyright holders (r-efi's `AUTHORS`).
//!
//! The Rust list walks both apps' graphs (`cargo metadata` on `app/src-tauri` and
//! `mobile/src-tauri`) and names every crate either one links, once. One list rather than one per
//! build: the same page ships in both apps, a crate named that one build leaves out costs a line,
//! and a crate a build ships but the page never names is a missing attribution. Normal edges only,
//! because build and dev dependencies never reach a shipped binary, and every target, so the file
//! is the same whichever host generates it. The npm list is `pnpm licenses list
//! --prod`, plus every package the app's CSS imports: the bundler inlines that CSS whatever the
//! manifest calls the package, and every package whose code the app keeps a copy of
//! ([`VENDORED_NPM`]). Our own crates (path deps, and git deps from our organisation) are
//! credited by hand on the page and left out here.
//!
//! Every licence a package's SPDX expression names is shown, whether it is joined by `AND` or
//! offered by `OR`: its own file where one holds that licence's words, and the standard text,
//! labelled as such, where none does. One file never stands in for a licence it does not hold: a
//! `LICENSE` that only says "licensed under Apache-2.0" is not the Apache text, and
//! `LICENSE-MIT` is not the NCSA text an `AND` also requires. A notice names terms without
//! granting them, so it never counts. A licence with no file of its own and no standard text
//! fails loud.
//!
//! The standard texts are `xtask/licence-texts/<SPDX id>.txt`, from SPDX license-list-data
//! v3.27.0 `text/<id>.txt`. They stay whole, how-to-apply sections and their sample notices
//! included, because those are part of the licence as published. The one change is the holder
//! line above the terms, which is left out: a placeholder there (`Copyright (c) <year>
//! <holders>`, NCSA's `Developed by: <Name ...>` block) would read as our bug, and ISC's two lines
//! name the Internet Systems and Internet Software Consortiums, never the package's holder. The
//! page names the package's declared authors and attribution files in that place instead,
//! labelled as such. Whitespace aside (MIT's paragraphs are one line each, so the page can wrap
//! them), the rest is SPDX's text.
//!
//! A blank inside the terms stays: NCSA's clause 3 reads `<Name of Development Group, Name of
//! Institution>` in the published licence, and filling it in would write words its licensor
//! never wrote. Each such blank is declared in [`ANGLED`], and the page says beside the text that
//! it is part of the licence as published.
//!
//! `--check` exists so a lockfile bump cannot leave the page's lists behind.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::owned_pins::{OWNED_ORG, url_org};

/// Where the page reads the package lists from, relative to the workspace root.
pub const OUTPUT: &str = "app/src/settings/licences.json";
/// Where the page reads the texts from. Its own file, fetched only when someone opens a text.
pub const TEXTS_OUTPUT: &str = "app/src/settings/licence-texts.json";
/// Standard licence texts, one `<SPDX id>.txt` each, for packages that ship none.
const STANDARD_DIR: &str = "xtask/licence-texts";
/// Each shipped app binary's own manifest, desktop then phone; both are outside the workspace and
/// each keeps its own lockfile.
const APP_MANIFESTS: [&str; 2] = ["app/src-tauri/Cargo.toml", "mobile/src-tauri/Cargo.toml"];
const APP_DIR: &str = "app";
/// The lock files the check reads: each app binary's own Cargo lock and the desktop app's npm lock.
/// The root `Cargo.lock` is not among them, because the root workspace leaves both app crates out.
pub const READ_LOCKFILES: [&str; 3] = [
    "app/src-tauri/Cargo.lock",
    "mobile/src-tauri/Cargo.lock",
    "app/pnpm-lock.yaml",
];
/// Hylla's own licence and NOTICE, and the licence of Terax kept with the fork.
const HYLLA_FILES: [&str; 2] = ["LICENSE", "NOTICE"];
const TERAX_LICENSE: &str = "app/LICENSE";

/// One file of a package's licence texts, by the id of its stored body.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextRef {
    /// The file's path in the package, or the SPDX id when `standard`.
    pub file: String,
    pub id: String,
    /// The standard text of a licence the package names but ships no text of.
    pub standard: bool,
    /// A file at the package's root naming who wrote it or holds its copyright (`AUTHORS`,
    /// `CONTRIBUTORS`, `COPYRIGHT`): the page points there instead of saying nobody is named.
    pub attribution: bool,
}

impl TextRef {
    fn own(file: String, id: String) -> Self {
        Self {
            file,
            id,
            standard: false,
            attribution: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    pub name: String,
    pub version: String,
    pub license: String,
    pub url: Option<String>,
    /// Its own licence texts, then its attribution files, then the standard text of each licence
    /// it names but ships no text of, then its notices.
    pub texts: Vec<TextRef>,
    /// The authors its manifest declares, shown beside a standard text, since that text does not
    /// name this package's holder. Empty when every text is its own.
    pub authors: Vec<String>,
}

impl Entry {
    fn has_standard(&self) -> bool {
        self.texts.iter().any(|t| t.standard)
    }
}

/// Every text body, stored once under an id taken from its content.
#[derive(Debug, Default)]
pub struct Texts {
    bodies: BTreeMap<String, String>,
}

impl Texts {
    /// Stores `raw` and returns its id. Line endings and trailing whitespace are not part of a
    /// licence, so copies differing only there are one text.
    pub fn add(&mut self, raw: &str) -> Result<String> {
        let body = normalise(raw);
        let id = format!("{:016x}", fnv1a(body.as_bytes()));
        match self.bodies.get(&id) {
            Some(prev) if *prev != body => bail!("two different licence texts share the id {id}"),
            Some(_) => {}
            None => {
                self.bodies.insert(id.clone(), body);
            }
        }
        Ok(id)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.bodies.len()
    }
}

fn normalise(raw: &str) -> String {
    let text = raw
        .strip_prefix('\u{feff}')
        .unwrap_or(raw)
        .replace("\r\n", "\n");
    let mut lines: Vec<&str> = text.split('\n').map(str::trim_end).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// FNV-1a, 64-bit: stable across toolchains and hosts, so ids in the committed file never churn.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The standard text of each licence a package may name, by SPDX id.
#[derive(Debug, Default)]
pub struct Standard {
    ids: BTreeMap<String, String>,
    runs: BTreeMap<String, HashSet<String>>,
    /// Text id to the blanks that text keeps as published, for the page to name beside it.
    placeholders: BTreeMap<String, Vec<String>>,
}

impl Standard {
    pub fn load(dir: &Path, texts: &mut Texts) -> Result<Self> {
        let (mut ids, mut runs) = (BTreeMap::new(), BTreeMap::new());
        let mut placeholders = BTreeMap::new();
        for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
            let path = entry?.path();
            let Some(spdx) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".txt"))
            else {
                continue;
            };
            let body = read_text(&path)?;
            let kept = kept_blanks(spdx, &body)?;
            let id = texts.add(&body)?;
            if !kept.is_empty() {
                placeholders.insert(id.clone(), kept);
            }
            runs.insert(spdx.to_owned(), word_runs(&body));
            ids.insert(spdx.to_owned(), id);
        }
        if ids.is_empty() {
            bail!("{} holds no standard licence texts", dir.display());
        }
        Ok(Self {
            ids,
            runs,
            placeholders,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Angled {
    /// A blank the licence leaves for its licensor to fill in.
    Blank,
    Link,
}

/// Every `<...>` a standard text may show, by SPDX id. A blank stays as published, because the
/// standard text is what a package with no text of its own is under, and filling it in would put
/// words in the licence that its licensor never wrote; the page says so beside it, so it never
/// reads as a gap we left. Any span not listed here stops the run: it may be a blank nobody has
/// read.
const ANGLED: [(&str, &str, Angled); 2] = [
    // Clause 3 names who may not be used to endorse the software through a blank for the
    // licensor's name; SPDX publishes it unfilled.
    (
        "NCSA",
        "<Name of Development Group, Name of Institution>",
        Angled::Blank,
    ),
    ("Unlicense", "<http://unlicense.org/>", Angled::Link),
];

/// The blanks `body`, the standard text of `spdx`, keeps as published. Fails on any `<...>`
/// [`ANGLED`] does not declare for that licence, and on a declared one the text no longer holds,
/// so the page never names a blank that is not there.
fn kept_blanks(spdx: &str, body: &str) -> Result<Vec<String>> {
    let declared: Vec<(&str, Angled)> = ANGLED
        .iter()
        .filter(|(id, ..)| *id == spdx)
        .map(|&(_, span, kind)| (span, kind))
        .collect();
    let mut seen = BTreeSet::new();
    for (at, _) in body.match_indices('<') {
        let rest = &body[at..];
        let span = match rest.find('>') {
            Some(end) => &rest[..=end],
            None => rest.lines().next().unwrap_or(rest),
        };
        if !declared.iter().any(|(d, _)| *d == span) {
            bail!(
                "the standard {spdx} text shows {span:?}, which is not declared for it; if it is \
                 part of the published licence, add it to `ANGLED` in xtask/src/licences.rs with \
                 why it stays"
            );
        }
        seen.insert(span);
    }
    if let Some((gone, _)) = declared.iter().find(|(d, _)| !seen.contains(d)) {
        bail!(
            "the standard {spdx} text no longer shows the declared {gone:?}; remove it from \
             `ANGLED` in xtask/src/licences.rs"
        );
    }
    Ok(declared
        .into_iter()
        .filter(|(_, kind)| *kind == Angled::Blank)
        .map(|(span, _)| span.to_owned())
        .collect())
}

/// Whether a file's word runs hold a licence whose standard text has the runs `want`.
fn holds(file: &HashSet<String>, want: &HashSet<String>) -> bool {
    let found = want.iter().filter(|r| file.contains(*r)).count();
    found as f64 >= HELD * want.len() as f64
}

/// Words per run when comparing a file with a standard text. Runs rather than single words, so
/// two licences built from the same vocabulary still differ; short enough that a changed holder
/// name or a reworded clause costs only the runs that cross it.
const RUN: usize = 5;

/// The share of a standard text's word runs a file must hold to be that licence's text. Measured
/// on the shipped graph: a file holding a licence scores 0.82 or more (its own holder line and
/// small rewordings cost the rest), and a file that only names a licence, or holds another it
/// names beside it, 0.56 or less. A text one clause short of another (BSD-2-Clause read as
/// BSD-3-Clause, MIT-0 as MIT) scores 0.81 to 0.84, inside the first band: word runs cannot tell
/// those apart.
const HELD: f64 = 0.8;

/// Every run of `RUN` consecutive words, lowercased with punctuation and line breaks dropped, so
/// rewrapping or restyling a licence does not change it. A text shorter than one run is one run.
fn word_runs(text: &str) -> HashSet<String> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.len() < RUN {
        return HashSet::from([words.join(" ")]);
    }
    words.windows(RUN).map(|w| w.join(" ")).collect()
}

fn read_text(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    String::from_utf8(bytes).with_context(|| format!("{} is not UTF-8 text", path.display()))
}

/// Windows-1252's 0x80..=0x9F; `None` where it defines no character.
const CP1252_HIGH: [Option<char>; 32] = [
    Some('€'),
    None,
    Some('‚'),
    Some('ƒ'),
    Some('„'),
    Some('…'),
    Some('†'),
    Some('‡'),
    Some('ˆ'),
    Some('‰'),
    Some('Š'),
    Some('‹'),
    Some('Œ'),
    None,
    Some('Ž'),
    None,
    None,
    Some('\u{2018}'),
    Some('\u{2019}'),
    Some('\u{201c}'),
    Some('\u{201d}'),
    Some('•'),
    Some('–'),
    Some('—'),
    Some('˜'),
    Some('™'),
    Some('š'),
    Some('›'),
    Some('œ'),
    None,
    Some('ž'),
    Some('Ÿ'),
];

/// A package's notice file as text. Older notices were saved from Windows editors (rav1e's
/// `PATENTS` has 1252 curly quotes), so text that is not UTF-8 is read as Windows-1252. A byte
/// that code page leaves undefined, or a control character no text file holds, means the file is
/// not text, and that fails loud rather than showing noise.
fn read_notice(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => e
            .as_bytes()
            .iter()
            .map(|&b| match b {
                0x80..=0x9f => CP1252_HIGH[usize::from(b - 0x80)],
                _ => Some(char::from(b)),
            })
            .collect::<Option<String>>()
            .with_context(|| {
                format!("{} is neither UTF-8 nor Windows-1252 text", path.display())
            })?,
    };
    if let Some(c) = text
        .chars()
        .find(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\u{c}'))
    {
        bail!(
            "{} holds the control character {c:?}, so it is not text",
            path.display()
        );
    }
    Ok(text)
}

/// The ways an SPDX expression can be met, each the set of licence ids (exceptions included) that
/// all apply together: `(A OR B) AND C` is `[{A, C}, {B, C}]`. The old `MIT/Apache-2.0` form still
/// appears in published crates, so `/` is `OR`.
pub fn spdx_choices(expression: &str) -> Result<Vec<BTreeSet<String>>> {
    let spaced = expression
        .replace('(', " ( ")
        .replace(')', " ) ")
        .replace('/', " OR ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    let mut at = 0;
    let choices = spdx_or(&tokens, &mut at)?;
    if at != tokens.len() || choices.is_empty() {
        bail!("cannot read the licence expression {expression:?}");
    }
    Ok(choices)
}

fn spdx_or(tokens: &[&str], at: &mut usize) -> Result<Vec<BTreeSet<String>>> {
    let mut out = spdx_and(tokens, at)?;
    while tokens.get(*at) == Some(&"OR") {
        *at += 1;
        out.extend(spdx_and(tokens, at)?);
    }
    Ok(out)
}

fn spdx_and(tokens: &[&str], at: &mut usize) -> Result<Vec<BTreeSet<String>>> {
    let mut out = spdx_term(tokens, at)?;
    while tokens.get(*at) == Some(&"AND") {
        *at += 1;
        let right = spdx_term(tokens, at)?;
        out = out
            .iter()
            .flat_map(|l| right.iter().map(move |r| l.union(r).cloned().collect()))
            .collect();
    }
    Ok(out)
}

fn spdx_term(tokens: &[&str], at: &mut usize) -> Result<Vec<BTreeSet<String>>> {
    match tokens.get(*at).copied() {
        Some("(") => {
            *at += 1;
            let inner = spdx_or(tokens, at)?;
            if tokens.get(*at) != Some(&")") {
                bail!("an unclosed bracket in a licence expression");
            }
            *at += 1;
            Ok(inner)
        }
        Some(id) if !matches!(id, ")" | "OR" | "AND" | "WITH") => {
            *at += 1;
            let mut ids = BTreeSet::from([id.trim_end_matches('+').to_owned()]);
            if tokens.get(*at) == Some(&"WITH") {
                let exception = tokens
                    .get(*at + 1)
                    .context("a licence expression ends after WITH")?;
                ids.insert((*exception).to_owned());
                *at += 2;
            }
            Ok(vec![ids])
        }
        other => bail!("a licence expression has {other:?} where a licence belongs"),
    }
}

/// Source code, never a notice: a file named `license.rs` or `third_party.h` is code.
fn is_code(lower: &str) -> bool {
    Path::new(lower)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| {
            matches!(
                e,
                "rs" | "js"
                    | "cjs"
                    | "mjs"
                    | "ts"
                    | "json"
                    | "map"
                    | "html"
                    | "css"
                    | "c"
                    | "h"
                    | "cc"
                    | "cpp"
                    | "hpp"
                    | "py"
                    | "go"
                    | "sh"
                    | "toml"
                    | "yml"
                    | "yaml"
            )
        })
}

/// Whether a file or folder name marks licence or attribution text.
fn is_licence_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let squashed: String = lower
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | '.' | ' '))
        .collect();
    let named = [
        "licen",
        "copying",
        "notice",
        "copyright",
        "unlicense",
        "patents",
    ]
    .iter()
    .any(|p| lower.starts_with(p))
        || squashed.contains("thirdparty");
    named && !is_code(&lower)
}

/// A folder whose every file is a licence text, whatever the files are called
/// (`LICENSE-THIRD-PARTY/fast-hex`, `LICENSES/MIT.txt`). A `third_party/` folder is not one: it
/// holds the vendored code itself.
fn is_licence_folder(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["licen", "notice", "copying"]
        .iter()
        .any(|p| lower.starts_with(p))
}

/// Whether a name at a package's root holds that package's own licence terms. A notice, copyright
/// summary, patents grant or third-party file names terms without granting them (cesu8's
/// `COPYRIGHT-RUST.txt` has neither the Apache nor the MIT text), so it never counts as one.
fn is_own_licence_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let squashed: String = lower
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | '.' | ' '))
        .collect();
    ["licen", "copying", "unlicense"]
        .iter()
        .any(|p| lower.starts_with(p))
        && !squashed.contains("thirdparty")
        && !is_code(&lower)
}

/// Whether a name at a package's root is its attribution: who wrote it or holds its copyright.
/// `CONTRIBUTING` is how to contribute, not who did, so it is not one.
fn is_attribution_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ATTRIBUTION.iter().any(|p| lower.starts_with(p)) && !is_code(&lower)
}

const ATTRIBUTION: [&str; 5] = [
    "authors",
    "contributors",
    "credits",
    "acknowledg",
    "copyright",
];

/// Whether an attribution file may hold the package's own licence text. A list of the people a
/// package names is its own statement, and r-efi's `AUTHORS` carries its whole MIT text there. A
/// copyright summary or credits file quotes other projects' licences (cesu8's
/// `COPYRIGHT-RUST.txt`), so it never stands in for the package's own.
fn attribution_may_hold_licence(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["authors", "contributors"]
        .iter()
        .any(|p| lower.starts_with(p))
}

/// A package's licence-related files: its own licence texts (a licence file at its root, or a
/// file in a licence folder there), its attribution files (root only), and the notices it ships
/// (root notices, and every licence text deeper in).
struct Found {
    own: BTreeSet<PathBuf>,
    attribution: BTreeSet<PathBuf>,
    carried: BTreeSet<PathBuf>,
}

/// Every licence text under `dir`, at any depth. Links are not followed, so the walk stays inside
/// the package.
fn licence_files(who: &str, dir: &Path) -> Result<Found> {
    let (mut own, mut carried) = (BTreeSet::new(), BTreeSet::new());
    let mut attribution = BTreeSet::new();
    // (folder, inside a licence folder, its files are the package's own)
    let mut stack = vec![(dir.to_path_buf(), false, true)];
    while let Some((d, in_licence_folder, own_folder)) = stack.pop() {
        let at_root = d == dir;
        for entry in std::fs::read_dir(&d)
            .with_context(|| format!("{who}: reading its package dir {}", d.display()))?
        {
            let entry = entry?;
            let kind = entry.file_type()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if kind.is_dir() {
                let licence_folder = in_licence_folder || is_licence_folder(&name);
                let own_licence_folder = if at_root {
                    licence_folder && is_own_licence_name(&name)
                } else {
                    own_folder && licence_folder
                };
                stack.push((entry.path(), licence_folder, own_licence_folder));
            } else if kind.is_file() && at_root && is_attribution_name(&name) {
                attribution.insert(entry.path());
            } else if kind.is_file()
                && (is_licence_name(&name)
                    || (in_licence_folder && !is_code(&name.to_ascii_lowercase())))
            {
                let is_own = if at_root {
                    is_own_licence_name(&name)
                } else {
                    own_folder && in_licence_folder
                };
                if is_own { &mut own } else { &mut carried }.insert(entry.path());
            }
        }
    }
    Ok(Found {
        own,
        attribution,
        carried,
    })
}

/// A package's own licence texts, then its attribution files, then the standard text of every
/// licence its SPDX `license` names that no own file holds, then the notices of code it carries.
/// The flag says whether any standard text was added.
pub fn package_texts(
    who: &str,
    dir: &Path,
    declared_file: Option<&Path>,
    license: &str,
    standard: &Standard,
    texts: &mut Texts,
) -> Result<(Vec<TextRef>, bool)> {
    texts_of(who, dir, declared_file, Some(license), standard, texts)
}

/// [`package_texts`], where `license` is `None` when the package names no SPDX licence and points
/// at a file instead (npm's `SEE LICENSE IN <file>`): that file is its terms.
fn texts_of(
    who: &str,
    dir: &Path,
    declared_file: Option<&Path>,
    license: Option<&str>,
    standard: &Standard,
    texts: &mut Texts,
) -> Result<(Vec<TextRef>, bool)> {
    let Found {
        mut own,
        mut attribution,
        carried,
    } = licence_files(who, dir)?;
    if let Some(declared) = declared_file {
        let declared = dir.join(declared);
        // The manifest says this file is the terms, whatever its name.
        attribution.remove(&declared);
        own.insert(declared);
    }
    let mut read = |path: &Path| -> Result<(TextRef, String)> {
        let file = path.strip_prefix(dir).unwrap_or(path).display().to_string();
        let body = read_notice(path).with_context(|| format!("{who}: its licence file"))?;
        Ok((TextRef::own(file, texts.add(&body)?), body))
    };
    let mut refs = Vec::new();
    let mut own_runs = Vec::new();
    for path in &own {
        let (r, body) = read(path)?;
        own_runs.push(word_runs(&body));
        refs.push(r);
    }
    for path in &attribution {
        let (mut r, body) = read(path)?;
        if attribution_may_hold_licence(&r.file) {
            own_runs.push(word_runs(&body));
        }
        r.attribution = true;
        refs.push(r);
    }
    let mut notices = Vec::new();
    for path in &carried {
        notices.push(read(path)?.0);
    }

    let named: BTreeSet<String> = match license {
        Some(expression) => spdx_choices(expression)
            .with_context(|| who.to_owned())?
            .into_iter()
            .flatten()
            .collect(),
        None => BTreeSet::new(),
    };
    let mut missing = BTreeSet::new();
    for spdx in &named {
        let held = match standard.runs.get(spdx) {
            Some(want) => own_runs.iter().any(|runs| holds(runs, want)),
            // With nothing to compare against, an own file is this licence's text only when the
            // package names nothing else it could be.
            None => named.len() == 1 && !own_runs.is_empty(),
        };
        if held {
            continue;
        }
        match standard.ids.get(spdx) {
            Some(id) => refs.push(TextRef {
                file: spdx.clone(),
                id: id.clone(),
                standard: true,
                attribution: false,
            }),
            None => {
                missing.insert(spdx.as_str());
            }
        }
    }
    if !missing.is_empty() {
        bail!(
            "{who} names {missing:?} but ships no text of it, and there is no standard text; add \
             {STANDARD_DIR}/<id>.txt from the SPDX licence list"
        );
    }
    let added = refs.iter().any(|r| r.standard);
    refs.extend(notices);
    Ok((refs, added))
}

/// `cargo xtask licences`: write both files.
pub fn generate(root: &Path) -> Result<()> {
    for (path, text) in render_from_tools(root)? {
        let out = root.join(path);
        std::fs::write(&out, &text).with_context(|| format!("writing {}", out.display()))?;
        println!("wrote {}", out.display());
    }
    Ok(())
}

/// `cargo xtask licences --check`: fail when a committed file is stale.
pub fn check(root: &Path) -> Result<()> {
    for (path, fresh) in render_from_tools(root)? {
        let out = root.join(path);
        let committed = match std::fs::read_to_string(&out) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                bail!("{path} is missing; run `cargo xtask licences` and commit it")
            }
            Err(e) => return Err(e).with_context(|| format!("reading {}", out.display())),
        };
        compare(path, &committed, &fresh)?;
        println!("{path} is current");
    }
    Ok(())
}

/// Equal, or an error naming the file, the first line that differs and the command that fixes it.
pub fn compare(path: &str, committed: &str, fresh: &str) -> Result<()> {
    if committed == fresh {
        return Ok(());
    }
    let line = committed
        .lines()
        .zip(fresh.lines())
        .position(|(a, b)| a != b)
        .unwrap_or_else(|| committed.lines().count().min(fresh.lines().count()));
    bail!(
        "{path} is stale (first difference at line {}); run `cargo xtask licences` and commit it",
        line + 1
    )
}

fn render_from_tools(root: &Path) -> Result<[(&'static str, String); 2]> {
    let mut texts = Texts::default();
    let standard = Standard::load(&root.join(STANDARD_DIR), &mut texts)?;
    let metas = APP_MANIFESTS
        .iter()
        .map(|manifest| {
            run_json(
                Command::new("cargo")
                    .args([
                        "metadata",
                        "--format-version",
                        "1",
                        "--locked",
                        "--manifest-path",
                    ])
                    .arg(root.join(manifest)),
                &format!("cargo metadata for {manifest}"),
            )
        })
        .collect::<Result<Vec<_>>>()?;
    let pnpm = |prod: bool| {
        let mut cmd = Command::new("pnpm");
        cmd.args(["licenses", "list", "--json"])
            .current_dir(root.join(APP_DIR));
        if prod {
            cmd.arg("--prod");
        }
        run_json(&mut cmd, "pnpm licenses list")
    };
    let app = root.join(APP_DIR);
    let css = css_imported_packages(&app.join("src"))?;
    let rust = rust_entries(&metas, &standard, &mut texts)?;
    stale_recorded_rust(&rust)?;
    let npm = npm_entries(
        &pnpm(true)?,
        &pnpm(false)?,
        &css,
        &app.join("node_modules"),
        &standard,
        &mut texts,
    )?;
    stale_undeclared(&npm)?;
    let vendored = vendored_entries(&VENDORED_NPM, root, &standard, &mut texts)?;
    let npm = with_vendored(npm, vendored)?;
    let hylla = HYLLA_FILES
        .iter()
        .map(|f| own_text(root, f, f, &mut texts))
        .collect::<Result<Vec<_>>>()?;
    let terax = vec![own_text(root, TERAX_LICENSE, "LICENSE", &mut texts)?];
    Ok([
        (OUTPUT, render(&rust, &npm)),
        (
            TEXTS_OUTPUT,
            render_texts(&texts, &standard, &hylla, &terax),
        ),
    ])
}

fn own_text(root: &Path, path: &str, file: &str, texts: &mut Texts) -> Result<TextRef> {
    Ok(TextRef::own(
        file.to_owned(),
        texts.add(&read_text(&root.join(path))?)?,
    ))
}

fn run_json(cmd: &mut Command, what: &str) -> Result<Value> {
    let out = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("spawning {what}"))?;
    if !out.status.success() {
        bail!("{what} exited with {}", out.status);
    }
    serde_json::from_slice(&out.stdout).with_context(|| format!("parsing {what} output as JSON"))
}

fn str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// The packages `meta`'s root reaches over normal edges, by id.
fn shipped<'a>(meta: &'a Value, out: &mut BTreeMap<&'a str, &'a Value>) -> Result<()> {
    let packages: BTreeMap<&str, &Value> = meta["packages"]
        .as_array()
        .context("cargo metadata has no packages array")?
        .iter()
        .filter_map(|p| Some((str_field(p, "id")?, p)))
        .collect();
    let resolve = &meta["resolve"];
    let root = str_field(resolve, "root").context("cargo metadata names no resolve root")?;
    let nodes: BTreeMap<&str, &Value> = resolve["nodes"]
        .as_array()
        .context("cargo metadata has no resolve nodes")?
        .iter()
        .filter_map(|n| Some((str_field(n, "id")?, n)))
        .collect();

    let mut seen: BTreeSet<&str> = BTreeSet::from([root]);
    let mut queue = VecDeque::from([root]);
    while let Some(id) = queue.pop_front() {
        let node = nodes
            .get(id)
            .with_context(|| format!("no resolve node for {id}"))?;
        for dep in node["deps"].as_array().into_iter().flatten() {
            let normal = dep["dep_kinds"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|k| k["kind"].is_null());
            let Some(pkg) = str_field(dep, "pkg") else {
                continue;
            };
            if normal && seen.insert(pkg) {
                queue.push_back(pkg);
            }
        }
    }
    for id in seen {
        let pkg = packages
            .get(id)
            .with_context(|| format!("no package entry for {id}"))?;
        out.insert(id, pkg);
    }
    Ok(())
}

/// Every package any of the apps' roots reaches over normal edges, less our own, with its texts.
/// A package both apps ship has one id in both graphs, so it is listed once.
pub fn rust_entries(metas: &[Value], standard: &Standard, texts: &mut Texts) -> Result<Vec<Entry>> {
    let mut reached = BTreeMap::new();
    for meta in metas {
        shipped(meta, &mut reached)?;
    }

    let mut out = BTreeSet::new();
    for pkg in reached.into_values() {
        let Some(source) = str_field(pkg, "source") else {
            continue;
        };
        if url_org(source) == Some(OWNED_ORG) {
            continue;
        }
        let name = str_field(pkg, "name").context("a package with no name")?;
        let version = str_field(pkg, "version").context("a package with no version")?;
        let who = format!("{name} {version}");
        let license = match recorded_rust_licence(name, version) {
            Some(spdx) => spdx,
            None => str_field(pkg, "license").with_context(|| {
                format!("{who} declares no SPDX `license`; the page cannot state its terms")
            })?,
        };
        let manifest = str_field(pkg, "manifest_path")
            .with_context(|| format!("{who} has no manifest path"))?;
        let dir = Path::new(manifest)
            .parent()
            .with_context(|| format!("{who}: its manifest path has no parent"))?;
        let (refs, standard_text) = package_texts(
            &who,
            dir,
            str_field(pkg, "license_file").map(Path::new),
            license,
            standard,
            texts,
        )?;
        out.insert(Entry {
            name: name.to_owned(),
            version: version.to_owned(),
            license: license.to_owned(),
            url: str_field(pkg, "repository")
                .or_else(|| str_field(pkg, "homepage"))
                .map(str::to_owned),
            texts: refs,
            authors: if standard_text {
                pkg["authors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            } else {
                Vec::new()
            },
        });
    }
    Ok(out.into_iter().collect())
}

/// An npm person, `"Name <email>"` or `{name, email}`, written the way Cargo writes authors.
fn npm_person(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Object(_) => {
            let name = str_field(v, "name")?;
            Some(match str_field(v, "email") {
                Some(email) => format!("{name} <{email}>"),
                None => name.to_owned(),
            })
        }
        _ => None,
    }
}

/// The people an npm manifest declares: its `author`, or failing that its `contributors`.
fn npm_authors(manifest: &Value) -> Vec<String> {
    if let Some(author) = npm_person(&manifest["author"]) {
        return vec![author];
    }
    manifest["contributors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(npm_person)
        .collect()
}

/// The file an npm manifest points at with `"license": "SEE LICENSE IN <file>"`.
fn npm_declared_file(manifest: &Value) -> Option<&str> {
    let license = str_field(manifest, "license")?;
    let prefix = "SEE LICENSE IN ";
    license
        .get(..prefix.len())
        .filter(|p| p.eq_ignore_ascii_case(prefix))
        .map(|_| license[prefix.len()..].trim())
        .filter(|f| !f.is_empty())
}

/// The npm package a bare CSS specifier names: `pkg`, `pkg/file.css`, `@scope/pkg/file.css`.
fn package_of(spec: &str) -> &str {
    let mut cut = spec.match_indices('/').map(|(i, _)| i);
    let end = if spec.starts_with('@') {
        cut.nth(1)
    } else {
        cut.next()
    };
    &spec[..end.unwrap_or(spec.len())]
}

/// The packages a CSS file pulls in by a bare `@import` or `@plugin`. Relative and URL imports are
/// the app's own files.
pub fn css_imports(css: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in css.lines() {
        let line = line.trim_start();
        let Some(rest) = line
            .strip_prefix("@import")
            .or_else(|| line.strip_prefix("@plugin"))
        else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            continue;
        };
        let Some(spec) = rest[1..].split(quote).next() else {
            continue;
        };
        if spec.is_empty() || spec.starts_with(['.', '/']) || spec.contains("://") {
            continue;
        }
        out.insert(package_of(spec).to_owned());
    }
    out
}

/// Every package the CSS under `dir` imports.
pub fn css_imported_packages(dir: &Path) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).with_context(|| format!("reading {}", d.display()))? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "css") {
                out.extend(css_imports(&read_text(&path)?));
            }
        }
    }
    Ok(out)
}

fn npm_items(listing: &Value) -> Result<Vec<(&str, &Value)>> {
    let groups = listing
        .as_object()
        .context("pnpm licenses output is not an object keyed by licence")?;
    let mut out = Vec::new();
    for (group, items) in groups {
        for item in items
            .as_array()
            .with_context(|| format!("pnpm licence group {group} is not a list"))?
        {
            out.push((group.as_str(), item));
        }
    }
    Ok(out)
}

/// npm packages whose manifest names no licence: `(name, version, SPDX id, where it was read)`.
/// Each licence is the one the package's own shipped licence file grants, read at that version.
///
/// pnpm guesses such a licence from a file it looks up by upper-case names. A case-insensitive
/// disk (macOS) finds khroma's `license` that way and a case-sensitive one (Linux) does not, so
/// its guess, and the page with it, would differ by host. Whether a package belongs here is
/// decided by its manifest instead, which reads the same everywhere.
const UNDECLARED_NPM: [(&str, &str, &str, &str); 1] = [(
    "khroma",
    "2.1.0",
    "MIT",
    "https://github.com/fabiospampinato/khroma/blob/v2.1.0/license",
)];

/// Rust crates whose manifest `license` is not an SPDX expression: `(name, version, SPDX
/// expression, where it was read)`. Each expression is the licence the crate's own shipped files
/// grant, read at that version; it stands in for the manifest's text.
const UNREADABLE_RUST: [(&str, &str, &str, &str); 1] = [(
    // WHY: the manifest writes "MIT or Apache-2.0", which is not SPDX, and the package ships the
    // Apache-2.0 text only.
    "tree-sitter-astro-next",
    "0.1.1",
    "Apache-2.0",
    "https://static.crates.io/crates/tree-sitter-astro-next/0.1.1/download",
)];

/// The licence [`UNREADABLE_RUST`] records for this crate and version, if any.
fn recorded_rust_licence(name: &str, version: &str) -> Option<&'static str> {
    UNREADABLE_RUST
        .iter()
        .find(|(n, v, ..)| *n == name && *v == version)
        .map(|(.., spdx, _)| *spdx)
}

/// An [`UNREADABLE_RUST`] row no app ships fails the run: a licence read for one version must be
/// read again before it stands for another.
fn stale_recorded_rust(rust: &[Entry]) -> Result<()> {
    match UNREADABLE_RUST
        .iter()
        .find(|(n, v, ..)| !rust.iter().any(|e| e.name == *n && e.version == *v))
    {
        Some((name, version, ..)) => bail!(
            "UNREADABLE_RUST records {name} {version}, which no app ships any more; remove the \
             row, and read the licence files of any version that replaced it"
        ),
        None => Ok(()),
    }
}

/// Whether an npm manifest names its licence, in the current `license` form or the old
/// `licenses` list.
fn manifest_names_licence(manifest: &Value) -> bool {
    str_field(manifest, "license").is_some()
        || manifest.get("license").is_some_and(Value::is_object)
        || manifest["licenses"]
            .as_array()
            .is_some_and(|l| !l.is_empty())
}

/// The licence [`UNDECLARED_NPM`] records for a package whose manifest names none.
fn undeclared_npm_licence(name: &str, version: &str) -> Result<&'static str> {
    UNDECLARED_NPM
        .iter()
        .find(|(n, v, ..)| *n == name && *v == version)
        .map(|(.., spdx, _)| *spdx)
        .with_context(|| {
            format!(
                "npm package {name} {version} declares no licence in its package.json; read the \
                 licence file it ships and record it in UNDECLARED_NPM with where it was read"
            )
        })
}

/// An [`UNDECLARED_NPM`] row the app no longer ships fails the run: a licence read for one
/// version must be read again before it stands for another.
fn stale_undeclared(npm: &[Entry]) -> Result<()> {
    match UNDECLARED_NPM
        .iter()
        .find(|(n, v, ..)| !npm.iter().any(|e| e.name == *n && e.version == *v))
    {
        Some((name, version, ..)) => bail!(
            "UNDECLARED_NPM records {name} {version}, which the app no longer ships; remove the \
             row, and read the licence file of any version that replaced it"
        ),
        None => Ok(()),
    }
}

/// npm code the app keeps a copy of instead of installing it. Neither pnpm nor a bare CSS import
/// names such a package, and the copy still ships, so its licence entry comes from here.
struct Vendored {
    name: &'static str,
    version: &'static str,
    /// The SPDX licence the package's manifest names.
    license: &'static str,
    /// The package's homepage, as pnpm reported it while the package was installed.
    url: &'static str,
    /// The copied code, from the workspace root.
    code: &'static str,
    /// The package's licence file, kept verbatim beside the copy, from the workspace root.
    licence: &'static str,
    /// That licence file's name in the package.
    licence_file: &'static str,
}

/// Every npm package the app vendors. `app/VENDORED_FROM.md` says where each copy came from.
const VENDORED_NPM: [Vendored; 1] = [Vendored {
    name: "shadcn",
    version: "4.11.0",
    license: "MIT",
    url: "https://github.com/shadcn-ui/ui#readme",
    code: "app/src/styles/shadcn-tailwind.css",
    licence: "app/src/styles/shadcn-tailwind.LICENSE.md",
    licence_file: "LICENSE.md",
}];

/// The entry each vendored package owes the page, its licence file as its one text. A row whose
/// copy is gone fails, so it cannot outlive the code it covers; so does a missing licence file,
/// and one that does not hold every licence the row names.
fn vendored_entries(
    vendored: &[Vendored],
    root: &Path,
    standard: &Standard,
    texts: &mut Texts,
) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    for v in vendored {
        let who = format!("VENDORED_NPM's {} {}", v.name, v.version);
        let code = root.join(v.code);
        if !code.is_file() {
            bail!(
                "{who} covers {}, which is missing; remove the row if the copy is gone",
                code.display()
            );
        }
        let path = root.join(v.licence);
        let body = read_text(&path)
            .with_context(|| format!("{who}: its licence file {}", path.display()))?;
        let runs = word_runs(&body);
        for spdx in spdx_choices(v.license)
            .with_context(|| who.clone())?
            .into_iter()
            .flatten()
        {
            let want = standard.runs.get(&spdx).with_context(|| {
                format!(
                    "{who} names {spdx}, which has no standard text to check {} against",
                    path.display()
                )
            })?;
            if !holds(&runs, want) {
                bail!(
                    "{who}: {} does not hold the {spdx} licence the row names",
                    path.display()
                );
            }
        }
        out.push(Entry {
            name: v.name.to_owned(),
            version: v.version.to_owned(),
            license: v.license.to_owned(),
            url: Some(v.url.to_owned()),
            texts: vec![TextRef::own(v.licence_file.to_owned(), texts.add(&body)?)],
            authors: Vec::new(),
        });
    }
    Ok(out)
}

/// The npm list with the vendored entries, sorted as [`npm_entries`] sorts. A vendored package the
/// app also installs fails: one of the two is a leftover, and the page would name it twice.
fn with_vendored(npm: Vec<Entry>, vendored: Vec<Entry>) -> Result<Vec<Entry>> {
    if let Some(v) = vendored
        .iter()
        .find(|v| npm.iter().any(|e| e.name == v.name))
    {
        bail!(
            "VENDORED_NPM records {}, which the app also installs; drop the copy and its row, or \
             the dependency",
            v.name
        );
    }
    let mut all: Vec<Entry> = npm.into_iter().chain(vendored).collect();
    all.sort();
    Ok(all)
}

/// One entry for an installed package at `path`, whose own `package.json` gives its version.
fn npm_entry(
    group: &str,
    item: &Value,
    path: &Path,
    standard: &Standard,
    texts: &mut Texts,
) -> Result<Entry> {
    let name = str_field(item, "name").context("an npm package with no name")?;
    let manifest: Value = serde_json::from_str(&read_text(&path.join("package.json"))?)
        .with_context(|| format!("npm package {name}: parsing its package.json"))?;
    let version = str_field(&manifest, "version")
        .with_context(|| format!("npm package {name} at {} has no version", path.display()))?;
    let license = if manifest_names_licence(&manifest) {
        str_field(item, "license").unwrap_or(group)
    } else {
        undeclared_npm_licence(name, version)?
    };
    if license.eq_ignore_ascii_case("unknown") {
        bail!("npm package {name} declares no licence; the page cannot state its terms");
    }
    let who = format!("{name} {version}");
    let declared = npm_declared_file(&manifest);
    let (refs, standard_text) = texts_of(
        &who,
        path,
        declared.map(Path::new),
        // `SEE LICENSE IN <file>` names no SPDX licence: the file it points at is the terms.
        if declared.is_some() {
            None
        } else {
            Some(license)
        },
        standard,
        texts,
    )?;
    Ok(Entry {
        name: name.to_owned(),
        version: version.to_owned(),
        license: license.to_owned(),
        url: str_field(item, "homepage").map(str::to_owned),
        texts: refs,
        authors: if standard_text {
            npm_authors(&manifest)
        } else {
            Vec::new()
        },
    })
}

fn item_paths<'a>(name: &str, item: &'a Value) -> Result<Vec<&'a str>> {
    let paths: Vec<&str> = item["paths"]
        .as_array()
        .with_context(|| format!("npm package {name} lists no install paths"))?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if paths.is_empty() {
        bail!("npm package {name} lists no install paths");
    }
    Ok(paths)
}

/// One entry per installed version of every production package, and of every package the app's
/// CSS imports (`css`, resolved from `node_modules`) whatever its manifest calls it.
pub fn npm_entries(
    prod: &Value,
    all: &Value,
    css: &BTreeSet<String>,
    node_modules: &Path,
    standard: &Standard,
    texts: &mut Texts,
) -> Result<Vec<Entry>> {
    let mut out = BTreeSet::new();
    let mut listed = BTreeSet::new();
    for (group, item) in npm_items(prod)? {
        let name = str_field(item, "name").context("an npm package with no name")?;
        listed.insert(name.to_owned());
        let paths = item_paths(name, item)?;
        let mut versions = BTreeSet::new();
        for path in paths {
            let entry = npm_entry(group, item, Path::new(path), standard, texts)?;
            versions.insert(entry.version.clone());
            out.insert(entry);
        }
        let declared: BTreeSet<String> = item["versions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        if declared != versions {
            bail!(
                "npm package {name}: pnpm lists versions {declared:?} but its install paths hold \
                 {versions:?}"
            );
        }
    }
    let everything = npm_items(all)?;
    for name in css.difference(&listed) {
        let installed = node_modules.join(name);
        let want = installed.canonicalize().with_context(|| {
            format!(
                "the app's CSS imports {name}, but {} is not installed",
                installed.display()
            )
        })?;
        let mut found = None;
        for (group, item) in &everything {
            if str_field(item, "name") != Some(name.as_str()) {
                continue;
            }
            for path in item_paths(name, item)? {
                if Path::new(path).canonicalize().ok().as_deref() == Some(want.as_path()) {
                    found = Some(npm_entry(group, item, &want, standard, texts)?);
                }
            }
        }
        out.insert(found.with_context(|| {
            format!("the app's CSS imports {name}, but pnpm lists no licence for it")
        })?);
    }
    Ok(out.into_iter().collect())
}

fn text_refs(refs: &[TextRef]) -> Value {
    Value::Array(
        refs.iter()
            .map(|r| {
                let mut v = json!({"file": r.file, "id": r.id});
                if r.standard {
                    v["standard"] = json!(true);
                }
                if r.attribution {
                    v["attribution"] = json!(true);
                }
                v
            })
            .collect(),
    )
}

/// One package per line, so a dependency bump shows up in review as the lines it changed.
pub fn render(rust: &[Entry], npm: &[Entry]) -> String {
    fn list(entries: &[Entry]) -> String {
        entries
            .iter()
            .map(|e| {
                let mut v = json!({"name": e.name, "version": e.version, "license": e.license});
                if let Some(url) = &e.url {
                    v["url"] = json!(url);
                }
                v["texts"] = text_refs(&e.texts);
                if e.has_standard() {
                    v["authors"] = json!(e.authors);
                }
                format!("    {v}")
            })
            .collect::<Vec<_>>()
            .join(",\n")
    }
    format!(
        "{{\n  \"rust\": [\n{}\n  ],\n  \"npm\": [\n{}\n  ]\n}}\n",
        list(rust),
        list(npm)
    )
}

/// One text per line, keyed by id, with the standard texts and our own named for the page.
pub fn render_texts(
    texts: &Texts,
    standard: &Standard,
    hylla: &[TextRef],
    terax: &[TextRef],
) -> String {
    let bodies = texts
        .bodies
        .iter()
        .map(|(id, body)| format!("    {}: {}", json!(id), json!(body)))
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "{{\n  \"standard\": {},\n  \"placeholders\": {},\n  \"hylla\": {},\n  \"terax\": {},\n  \"texts\": {{\n{bodies}\n  }}\n}}\n",
        json!(standard.ids),
        json!(standard.placeholders),
        text_refs(hylla),
        text_refs(terax),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stand-ins for two licences' terms, long enough to compare by word runs.
    macro_rules! mit_terms {
        () => {
            "Permission is hereby granted, free of charge, to any person obtaining a copy of this \
             software, to deal in the Software without restriction.\n"
        };
    }
    macro_rules! apache_terms {
        () => {
            "TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION. Licensor grants You a \
             perpetual, worldwide, royalty-free copyright license to reproduce the Work.\n"
        };
    }
    /// A package's own licence files: a holder line over the terms, as real ones are.
    const MIT_BODY: &str = concat!("Copyright (c) 2020 Someone\n\n", mit_terms!());
    const APACHE_BODY: &str = concat!("Copyright 2020 Someone\n\n", apache_terms!());

    /// A standard-text dir holding MIT and Apache-2.0, and the store it filled.
    fn standard() -> (tempfile::TempDir, Standard, Texts) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("MIT.txt"),
            concat!("MIT License\n\n", mit_terms!()),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("Apache-2.0.txt"),
            concat!("Apache License\n\n", apache_terms!()),
        )
        .unwrap();
        let mut texts = Texts::default();
        let standard = Standard::load(dir.path(), &mut texts).unwrap();
        (dir, standard, texts)
    }

    /// A package dir holding `files`.
    fn package(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in files {
            std::fs::write(dir.path().join(name), body).unwrap();
        }
        dir
    }

    fn pkg(id: &str, source: Option<&str>, license: Option<&str>, dir: &Path) -> Value {
        let (name, version) = id.split_once(' ').unwrap();
        json!({
            "id": id, "name": name, "version": version, "source": source,
            "license": license, "repository": format!("https://example.test/{name}"),
            "manifest_path": dir.join("Cargo.toml"),
            "authors": [format!("{name} Author <{name}@example.test>")],
        })
    }

    fn dep(pkg: &str, kind: Option<&str>) -> Value {
        json!({"pkg": pkg, "dep_kinds": [{"kind": kind, "target": null}]})
    }

    const REG: Option<&str> = Some("registry+https://github.com/rust-lang/crates.io-index");

    /// The app, one normal dep with its own normal dep, one build dep, one dev dep, a path crate
    /// of ours and a git crate from our organisation. Every crate shares one package dir.
    fn graph(transitive_license: Option<&str>, dir: &Path) -> Value {
        json!({
            "packages": [
                pkg("app 0.0.1", None, Some("Apache-2.0"), dir),
                pkg("serde 1.0.0", REG, Some("MIT OR Apache-2.0"), dir),
                pkg("itoa 1.0.0", REG, transitive_license, dir),
                pkg("cc 1.0.0", REG, Some("MIT"), dir),
                pkg("proptest 1.0.0", REG, Some("MIT"), dir),
                pkg("hylla-model 0.0.1", None, Some("Apache-2.0"), dir),
                pkg("bage 0.11.0", Some("git+https://github.com/hylla-io/bage?tag=v0.11.0#af1d"), None, dir),
            ],
            "resolve": {
                "root": "app 0.0.1",
                "nodes": [
                    {"id": "app 0.0.1", "deps": [
                        dep("serde 1.0.0", None),
                        dep("cc 1.0.0", Some("build")),
                        dep("proptest 1.0.0", Some("dev")),
                        dep("hylla-model 0.0.1", None),
                        dep("bage 0.11.0", None),
                    ]},
                    {"id": "serde 1.0.0", "deps": [dep("itoa 1.0.0", None)]},
                    {"id": "itoa 1.0.0", "deps": []},
                    {"id": "cc 1.0.0", "deps": []},
                    {"id": "proptest 1.0.0", "deps": []},
                    {"id": "hylla-model 0.0.1", "deps": []},
                    {"id": "bage 0.11.0", "deps": []},
                ],
            },
        })
    }

    fn rust(g: &Value) -> Result<Vec<Entry>> {
        let (_d, standard, mut texts) = standard();
        rust_entries(std::slice::from_ref(g), &standard, &mut texts)
    }

    #[test]
    fn the_rust_list_is_what_ships_less_our_own() {
        let dir = package(&[("LICENSE-MIT", MIT_BODY)]);
        let names: Vec<String> = rust(&graph(Some("MIT"), dir.path()))
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["itoa", "serde"]);
    }

    /// The phone app, shaped like `mobile/src-tauri`: serde, which the desktop ships too, and a
    /// crate only the phone links.
    fn phone_graph(dir: &Path) -> Value {
        json!({
            "packages": [
                pkg("hylla-mobile 0.0.1", None, Some("Apache-2.0"), dir),
                pkg("serde 1.0.0", REG, Some("MIT OR Apache-2.0"), dir),
                pkg("tauri-plugin-barcode-scanner 2.4.6", REG, Some("MIT"), dir),
            ],
            "resolve": {
                "root": "hylla-mobile 0.0.1",
                "nodes": [
                    {"id": "hylla-mobile 0.0.1", "deps": [
                        dep("serde 1.0.0", None),
                        dep("tauri-plugin-barcode-scanner 2.4.6", None),
                    ]},
                    {"id": "serde 1.0.0", "deps": []},
                    {"id": "tauri-plugin-barcode-scanner 2.4.6", "deps": []},
                ],
            },
        })
    }

    /// One page ships in both apps, so it names every crate either binary links, each once, and a
    /// committed list that leaves out a phone-only crate fails `--check`.
    #[test]
    fn a_crate_only_the_phone_ships_is_listed_once_and_its_absence_fails_the_check() {
        let dir = package(&[("LICENSE-MIT", MIT_BODY), ("LICENSE-APACHE", APACHE_BODY)]);
        let (_d, standard, mut texts) = standard();
        let desktop = graph(Some("MIT"), dir.path());
        let phone = phone_graph(dir.path());
        let both = rust_entries(&[desktop.clone(), phone], &standard, &mut texts).unwrap();
        let names: Vec<&str> = both.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["itoa", "serde", "tauri-plugin-barcode-scanner"]);

        let desktop_only = rust_entries(&[desktop], &standard, &mut texts).unwrap();
        let err = format!(
            "{:#}",
            compare(OUTPUT, &render(&desktop_only, &[]), &render(&both, &[])).unwrap_err()
        );
        assert!(err.contains(OUTPUT), "{err}");
    }

    /// Every Tauri app in the repository is a shipped binary whose crates the page must name.
    #[test]
    fn every_tauri_app_in_the_repository_is_walked() {
        let root = Path::new(crate::test_package_dir()).parent().unwrap();
        let mut found = BTreeSet::new();
        for entry in std::fs::read_dir(root).unwrap() {
            let dir = entry.unwrap().path();
            if dir.join("src-tauri/Cargo.toml").is_file() {
                let name = dir.file_name().unwrap().to_str().unwrap();
                found.insert(format!("{name}/src-tauri/Cargo.toml"));
            }
        }
        let walked: BTreeSet<String> = APP_MANIFESTS.iter().map(|m| (*m).to_owned()).collect();
        assert_eq!(walked, found);
    }

    #[test]
    fn a_shipped_crate_with_no_licence_fails_loud_naming_it() {
        let dir = package(&[("LICENSE-MIT", MIT_BODY)]);
        let err = format!("{:#}", rust(&graph(None, dir.path())).unwrap_err());
        assert!(err.contains("itoa 1.0.0"), "{err}");
    }

    #[test]
    fn a_dependency_reached_only_through_a_dev_edge_is_not_listed() {
        let dir = package(&[("LICENSE-MIT", MIT_BODY)]);
        let mut g = graph(Some("MIT"), dir.path());
        g["resolve"]["nodes"][0]["deps"][0] = dep("serde 1.0.0", Some("dev"));
        assert!(rust(&g).unwrap().is_empty());
    }

    #[test]
    fn a_package_carries_its_own_licence_and_notice_texts() {
        let (_d, standard, mut texts) = standard();
        let dir = package(&[
            ("LICENSE-MIT", MIT_BODY),
            ("NOTICE", "Includes work by Someone.\n"),
            ("license.rs", "fn main() {}\n"),
            ("README.md", "not a licence\n"),
        ]);
        let (refs, is_standard) =
            package_texts("x 1.0.0", dir.path(), None, "MIT", &standard, &mut texts).unwrap();
        assert!(!is_standard);
        let files: Vec<&str> = refs.iter().map(|r| r.file.as_str()).collect();
        assert_eq!(files, ["LICENSE-MIT", "NOTICE"]);
        assert_eq!(texts.bodies[&refs[1].id], "Includes work by Someone.\n");
    }

    /// Code a package took from someone else keeps that author's notice, and the package ships it
    /// under names the root-prefix rule misses: faster-hex's `LICENSE-THIRD-PARTY/` directory,
    /// vscode-jsonrpc's `thirdpartynotices.txt`, security-framework's `THIRD_PARTY`.
    #[test]
    fn a_package_s_third_party_notices_ship_with_it() {
        let (_d, standard, mut texts) = standard();
        let dir = package(&[
            ("LICENSE", MIT_BODY),
            (
                "thirdpartynotices.txt",
                "NOTICES AND INFORMATION\nfrom vscode\n",
            ),
            ("THIRD_PARTY", "Adapted from Apple Inc.\n"),
        ]);
        std::fs::create_dir(dir.path().join("LICENSE-THIRD-PARTY")).unwrap();
        std::fs::write(
            dir.path().join("LICENSE-THIRD-PARTY/fast-hex"),
            "Copyright (c) 2017 Zach Bjornson\n",
        )
        .unwrap();
        let (refs, _) =
            package_texts("x 1.0.0", dir.path(), None, "MIT", &standard, &mut texts).unwrap();
        let shipped: Vec<&str> = refs.iter().map(|r| texts.bodies[&r.id].as_str()).collect();
        for notice in [
            "NOTICES AND INFORMATION\nfrom vscode\n",
            "Adapted from Apple Inc.\n",
            "Copyright (c) 2017 Zach Bjornson\n",
        ] {
            assert!(
                shipped.contains(&notice),
                "{notice:?} not shipped: {refs:?}"
            );
        }
    }

    /// ring compiles in fiat-crypto, whose licence sits beside that code and nowhere in ring's own
    /// LICENSE files; the vendored source next to it is not a notice.
    #[test]
    fn a_licence_file_deep_in_the_package_ships_and_the_code_beside_it_does_not() {
        let (_d, standard, mut texts) = standard();
        let dir = package(&[("LICENSE", MIT_BODY)]);
        let fiat = dir.path().join("third_party/fiat");
        std::fs::create_dir_all(&fiat).unwrap();
        std::fs::write(fiat.join("LICENSE"), "Copyright the fiat-crypto authors\n").unwrap();
        std::fs::write(fiat.join("curve25519_64.h"), "/* code */\n").unwrap();
        std::fs::write(fiat.join("third_party.h"), "/* code */\n").unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/license.rs"), "fn f() {}\n").unwrap();
        let (refs, is_standard) = package_texts(
            "ring 0.17.14",
            dir.path(),
            None,
            "MIT",
            &standard,
            &mut texts,
        )
        .unwrap();
        assert!(!is_standard);
        let files: Vec<&str> = refs.iter().map(|r| r.file.as_str()).collect();
        assert_eq!(files, ["LICENSE", "third_party/fiat/LICENSE"]);
    }

    /// @ai-sdk/provider-utils ships no licence of its own, only the licence of code it vendored
    /// deep in `src/`. That notice is not the package's licence, so the standard text still shows,
    /// and the notice with it.
    #[test]
    fn a_carried_notice_never_stands_in_for_the_package_s_own_licence() {
        let (_d, standard, mut texts) = standard();
        let dir = package(&[("README.md", "hi\n")]);
        let vendored = dir.path().join("src/zod3");
        std::fs::create_dir_all(&vendored).unwrap();
        std::fs::write(vendored.join("LICENSE"), "ISC, the zod authors\n").unwrap();
        let (refs, is_standard) = package_texts(
            "@ai-sdk/provider-utils 4.0.52",
            dir.path(),
            None,
            "Apache-2.0",
            &standard,
            &mut texts,
        )
        .unwrap();
        assert!(is_standard);
        let files: Vec<&str> = refs.iter().map(|r| r.file.as_str()).collect();
        assert_eq!(files, ["Apache-2.0", "src/zod3/LICENSE"]);
    }

    /// cesu8 1.1.0 ships only `COPYRIGHT-RUST.txt` at its root: a notice that names "Apache 2.0
    /// and MIT terms" and quotes third-party licences, but holds neither licence's text. An Apache
    /// crate may ship only a `NOTICE`. A notice at the root is no more the package's licence than
    /// one deep inside it, so the standard texts of what it names must still ship beside it.
    #[test]
    fn a_root_notice_alone_never_stands_in_for_the_package_s_own_licence() {
        let (_d, standard, mut texts) = standard();
        for (notice, license) in [
            ("COPYRIGHT-RUST.txt", "Apache-2.0/MIT"),
            ("NOTICE", "Apache-2.0"),
            ("PATENTS", "MIT"),
            ("ThirdPartyNotices.txt", "MIT"),
        ] {
            let dir = package(&[(notice, "Dual-licensed; see LICENSE-MIT.\n")]);
            let (refs, _) = package_texts(
                "cesu8 1.1.0",
                dir.path(),
                None,
                license,
                &standard,
                &mut texts,
            )
            .unwrap();
            let ids: Vec<&str> = refs.iter().map(|r| r.id.as_str()).collect();
            let files: Vec<&str> = refs.iter().map(|r| r.file.as_str()).collect();
            for spdx in spdx_choices(license).unwrap().into_iter().flatten() {
                assert!(
                    ids.contains(&standard.ids[&spdx].as_str()),
                    "{notice}: the {spdx} text is not shipped, only {files:?}"
                );
            }
            assert!(files.contains(&notice), "{notice}: {files:?}");
        }
    }

    /// A folder of other people's licences (faster-hex's `LICENSE-THIRD-PARTY/`) or of notices is
    /// no more the package's licence than a single notice file, even at the root; a `LICENSES/`
    /// folder is.
    #[test]
    fn a_root_folder_of_third_party_licences_or_notices_never_stands_in() {
        let (_d, standard, mut texts) = standard();
        for folder in ["LICENSE-THIRD-PARTY", "NOTICES", "licenses_third_party"] {
            let dir = package(&[]);
            std::fs::create_dir(dir.path().join(folder)).unwrap();
            std::fs::write(dir.path().join(folder).join("fast-hex"), "Zach Bjornson\n").unwrap();
            let (refs, is_standard) =
                package_texts("x 1.0.0", dir.path(), None, "MIT", &standard, &mut texts).unwrap();
            let files: Vec<&str> = refs.iter().map(|r| r.file.as_str()).collect();
            assert!(is_standard, "{folder}: {files:?}");
            assert_eq!(files, ["MIT", &format!("{folder}/fast-hex")], "{folder}");
        }

        let dir = package(&[]);
        std::fs::create_dir(dir.path().join("LICENSES")).unwrap();
        std::fs::write(dir.path().join("LICENSES/MIT.txt"), MIT_BODY).unwrap();
        let (refs, is_standard) =
            package_texts("x 1.0.0", dir.path(), None, "MIT", &standard, &mut texts).unwrap();
        assert!(!is_standard);
        assert_eq!(refs[0].file, "LICENSES/MIT.txt");
    }

    /// A link out of the package would ship some other directory's texts as this package's.
    #[cfg(unix)]
    #[test]
    fn links_out_of_the_package_are_not_followed() {
        let (_d, standard, mut texts) = standard();
        let outside = package(&[("LICENSE", "someone else's licence\n")]);
        let dir = package(&[("LICENSE", MIT_BODY)]);
        std::os::unix::fs::symlink(outside.path(), dir.path().join("vendor")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("LICENSE"), dir.path().join("NOTICE"))
            .unwrap();
        let (refs, _) =
            package_texts("x 1.0.0", dir.path(), None, "MIT", &standard, &mut texts).unwrap();
        let files: Vec<&str> = refs.iter().map(|r| r.file.as_str()).collect();
        assert_eq!(files, ["LICENSE"]);
    }

    /// libfuzzer-sys 0.4.13 is `(MIT OR Apache-2.0) AND NCSA` and ships only `LICENSE-APACHE` and
    /// `LICENSE-MIT`: the NCSA text is nowhere in the package. Its own files meet one half of the
    /// AND, never the other, so the page would name NCSA with no NCSA text beside it. With no
    /// standard NCSA text to add, nothing honest can be shown and the run must stop naming it.
    #[test]
    fn a_licence_the_package_s_own_files_leave_out_is_shown_or_refused() {
        let (_d, standard, mut texts) = standard();
        let dir = package(&[
            ("LICENSE-APACHE", "Apache License\nVersion 2.0\n"),
            ("LICENSE-MIT", MIT_BODY),
        ]);
        match package_texts(
            "libfuzzer-sys 0.4.13",
            dir.path(),
            None,
            "(MIT OR Apache-2.0) AND NCSA",
            &standard,
            &mut texts,
        ) {
            Err(e) => {
                let err = format!("{e:#}");
                assert!(
                    err.contains("libfuzzer-sys") && err.contains("NCSA"),
                    "{err}"
                );
            }
            Ok((refs, _)) => {
                let files: Vec<&str> = refs.iter().map(|r| r.file.as_str()).collect();
                panic!("NCSA is named but no NCSA text ships, only {files:?}");
            }
        }
    }

    /// rav1e's `PATENTS` quotes its terms with Windows-1252 bytes; a binary that happens to be
    /// named like a notice must stop the run instead of showing noise.
    #[test]
    fn a_windows_1252_notice_is_read_as_text_and_a_binary_one_fails_loud() {
        let (_d, standard, mut texts) = standard();
        let dir = package(&[("LICENSE", MIT_BODY)]);
        std::fs::write(dir.path().join("PATENTS"), b"\x93Affiliate\x94 means\n").unwrap();
        let (refs, _) = package_texts(
            "rav1e 0.8.1",
            dir.path(),
            None,
            "MIT",
            &standard,
            &mut texts,
        )
        .unwrap();
        assert_eq!(
            texts.bodies[&refs[1].id],
            "\u{201c}Affiliate\u{201d} means\n"
        );

        for bytes in [&b"\x00\x01PNG"[..], &b"\x81 undefined in 1252"[..]] {
            let bad = package(&[("LICENSE", MIT_BODY)]);
            std::fs::write(bad.path().join("NOTICE"), bytes).unwrap();
            let err = format!(
                "{:#}",
                package_texts("x 1.0.0", bad.path(), None, "MIT", &standard, &mut texts)
                    .unwrap_err()
            );
            assert!(err.contains("x 1.0.0") && err.contains("NOTICE"), "{err}");
        }
    }

    #[test]
    fn a_text_shared_by_many_packages_is_stored_once() {
        let (_d, standard, mut texts) = standard();
        let before = texts.len();
        let a = package(&[("LICENSE", MIT_BODY)]);
        // The same licence with Windows line endings and trailing spaces is the same text.
        let crlf = MIT_BODY.replace('\n', "  \r\n");
        let b = package(&[("LICENSE.md", &crlf)]);
        let (ra, _) = package_texts("a 1", a.path(), None, "MIT", &standard, &mut texts).unwrap();
        let (rb, _) = package_texts("b 1", b.path(), None, "MIT", &standard, &mut texts).unwrap();
        assert_eq!(ra[0].id, rb[0].id);
        assert_eq!(texts.len(), before + 1);
    }

    #[test]
    fn a_package_with_no_licence_file_gets_the_standard_text_of_each_licence_it_names() {
        let (_d, standard, mut texts) = standard();
        let dir = package(&[("README.md", "hi\n")]);
        let (refs, is_standard) = package_texts(
            "x 1.0.0",
            dir.path(),
            None,
            "MIT/Apache-2.0",
            &standard,
            &mut texts,
        )
        .unwrap();
        assert!(is_standard);
        let files: Vec<&str> = refs.iter().map(|r| r.file.as_str()).collect();
        assert_eq!(files, ["Apache-2.0", "MIT"]);
        assert_eq!(refs[1].id, standard.ids["MIT"]);
    }

    #[test]
    fn a_licence_with_no_file_and_no_standard_text_fails_loud_naming_both() {
        let (_d, standard, mut texts) = standard();
        let dir = package(&[]);
        let err = package_texts(
            "x 1.0.0",
            dir.path(),
            None,
            "MIT AND BSD-2-Clause",
            &standard,
            &mut texts,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("x 1.0.0") && err.contains("BSD-2-Clause"),
            "{err}"
        );
    }

    #[test]
    fn a_declared_licence_file_outside_the_root_is_read() {
        let (_d, standard, mut texts) = standard();
        let dir = package(&[]);
        std::fs::create_dir(dir.path().join("legal")).unwrap();
        std::fs::write(dir.path().join("legal/TERMS"), "Custom terms.\n").unwrap();
        let (refs, is_standard) = package_texts(
            "x 1.0.0",
            dir.path(),
            Some(Path::new("legal/TERMS")),
            "LicenseRef-Custom",
            &standard,
            &mut texts,
        )
        .unwrap();
        assert!(!is_standard);
        assert_eq!(refs[0].file, "legal/TERMS");
    }

    /// No licence file names a holder, so the page names the authors the manifest declares, and
    /// only there: a package with its own file speaks for itself.
    #[test]
    fn a_crate_with_no_licence_file_names_its_declared_authors() {
        let bare = package(&[("README.md", "hi\n")]);
        let got = rust(&graph(Some("MIT"), bare.path())).unwrap();
        assert!(got.iter().all(Entry::has_standard));
        assert_eq!(got[0].authors, ["itoa Author <itoa@example.test>"]);
        let rendered: Value = serde_json::from_str(&render(&got, &[])).unwrap();
        assert_eq!(
            rendered["rust"][0]["authors"],
            json!(["itoa Author <itoa@example.test>"])
        );
        assert_eq!(rendered["rust"][0]["texts"][0]["standard"], json!(true));

        // serde names MIT and Apache-2.0, so it speaks for itself only with both texts.
        let own = package(&[("LICENSE-MIT", MIT_BODY), ("LICENSE-APACHE", APACHE_BODY)]);
        let got = rust(&graph(Some("MIT"), own.path())).unwrap();
        assert!(
            got.iter()
                .all(|e| !e.has_standard() && e.authors.is_empty())
        );
        let rendered: Value = serde_json::from_str(&render(&got, &[])).unwrap();
        assert!(rendered["rust"][0].get("authors").is_none());
        assert!(rendered["rust"][1]["texts"][0].get("standard").is_none());

        let half = package(&[("LICENSE-MIT", MIT_BODY)]);
        let got = rust(&graph(Some("MIT"), half.path())).unwrap();
        let serde = got.iter().find(|e| e.name == "serde").unwrap();
        assert_eq!(serde.authors, ["serde Author <serde@example.test>"]);
    }

    #[test]
    fn an_npm_package_with_no_licence_file_names_its_declared_authors() {
        let (_d, standard, mut texts) = standard();
        let nm = tempfile::tempdir().unwrap();
        let mut entries = Vec::new();
        for (name, people) in [
            ("a", json!({"author": "Kenny Wong <k@example.test>"})),
            (
                "b",
                json!({"author": {"name": "Wilson Page", "email": "w@example.test"}}),
            ),
            (
                "c",
                json!({"contributors": [{"name": "One"}, "Two <two@example.test>"]}),
            ),
            ("d", json!({})),
        ] {
            let dir = nm.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let mut manifest = json!({"name": name, "version": "1.0.0", "license": "MIT"});
            manifest
                .as_object_mut()
                .unwrap()
                .extend(people.as_object().unwrap().clone());
            std::fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
            let item = json!({"name": name, "license": "MIT"});
            entries.push(npm_entry("MIT", &item, &dir, &standard, &mut texts).unwrap());
        }
        let authors: Vec<Vec<String>> = entries.into_iter().map(|e| e.authors).collect();
        assert_eq!(
            authors,
            [
                vec!["Kenny Wong <k@example.test>".to_owned()],
                vec!["Wilson Page <w@example.test>".to_owned()],
                vec!["One".to_owned(), "Two <two@example.test>".to_owned()],
                vec![],
            ]
        );
    }

    /// npm's form of a declared licence file: `"license": "SEE LICENSE IN <file>"`.
    #[test]
    fn an_npm_package_s_declared_licence_file_is_read() {
        let (_d, standard, mut texts) = standard();
        let nm = tempfile::tempdir().unwrap();
        let dir = nm.path().join("x");
        std::fs::create_dir_all(dir.join("legal")).unwrap();
        std::fs::write(
            dir.join("package.json"),
            json!({"name": "x", "version": "1.0.0", "license": "SEE LICENSE IN legal/EULA.txt"})
                .to_string(),
        )
        .unwrap();
        std::fs::write(dir.join("legal/EULA.txt"), "Custom terms.\n").unwrap();
        let item = json!({"name": "x", "license": "SEE LICENSE IN legal/EULA.txt"});
        let entry = npm_entry("MIT", &item, &dir, &standard, &mut texts).unwrap();
        assert!(!entry.has_standard());
        let files: Vec<&str> = entry.texts.iter().map(|r| r.file.as_str()).collect();
        assert_eq!(files, ["legal/EULA.txt"]);
    }

    fn choices(expression: &str) -> Vec<Vec<String>> {
        spdx_choices(expression)
            .unwrap()
            .into_iter()
            .map(|c| c.into_iter().collect())
            .collect()
    }

    #[test]
    fn spdx_choices_reads_every_form_published_packages_use() {
        assert_eq!(choices("MIT/Apache-2.0"), [["MIT"], ["Apache-2.0"]]);
        assert_eq!(
            choices("(MIT OR Apache-2.0) AND Unicode-3.0"),
            [["MIT", "Unicode-3.0"], ["Apache-2.0", "Unicode-3.0"]]
        );
        assert_eq!(
            choices("Apache-2.0 WITH LLVM-exception OR MIT"),
            vec![vec!["Apache-2.0", "LLVM-exception"], vec!["MIT"]]
        );
        assert_eq!(choices("GPL-2.0+"), [["GPL-2.0"]]);
        for broken in ["", "MIT OR", "(MIT", "MIT AND AND Zlib"] {
            assert!(spdx_choices(broken).is_err(), "{broken:?}");
        }
    }

    /// Every licence an `OR` offers is shown, not only the ones a text is to hand for: a choice
    /// the page cannot show is a licence named with no text beside it.
    #[test]
    fn every_licence_an_or_offers_is_shown_or_the_run_stops_naming_it() {
        let (d, _, _) = standard();
        std::fs::write(
            d.path().join("LGPL-2.1-or-later.txt"),
            "GNU LESSER GENERAL PUBLIC LICENSE\n",
        )
        .unwrap();
        let mut texts = Texts::default();
        let with_lgpl = Standard::load(d.path(), &mut texts).unwrap();
        let dir = package(&[]);
        let expression = "MIT OR Apache-2.0 OR LGPL-2.1-or-later";
        let (refs, _) = package_texts(
            "r-efi 5.3.0",
            dir.path(),
            None,
            expression,
            &with_lgpl,
            &mut texts,
        )
        .unwrap();
        let files: Vec<&str> = refs.iter().map(|r| r.file.as_str()).collect();
        assert_eq!(files, ["Apache-2.0", "LGPL-2.1-or-later", "MIT"]);
        assert!(refs.iter().all(|r| r.standard));

        let (_d, standard, mut texts) = standard();
        let err = format!(
            "{:#}",
            package_texts(
                "r-efi 5.3.0",
                dir.path(),
                None,
                expression,
                &standard,
                &mut texts
            )
            .unwrap_err()
        );
        assert!(
            err.contains("r-efi 5.3.0") && err.contains("LGPL-2.1-or-later"),
            "{err}"
        );
    }

    fn files_of(refs: &[TextRef]) -> Vec<(&str, bool)> {
        refs.iter().map(|r| (r.file.as_str(), r.standard)).collect()
    }

    /// Most `MIT OR Apache-2.0` crates ship a file for each; one that ships only `LICENSE-MIT`
    /// still names Apache-2.0, and an `AND` needs every half. Neither gets its missing half from
    /// the file it does ship.
    #[test]
    fn a_licence_no_own_file_holds_gets_its_standard_text_beside_the_own_ones() {
        let (_d, standard, mut texts) = standard();
        for expression in ["MIT OR Apache-2.0", "MIT AND Apache-2.0", "Apache-2.0/MIT"] {
            let dir = package(&[("LICENSE-MIT", MIT_BODY), ("NOTICE", "n\n")]);
            let (refs, added) = package_texts(
                "shlex 2.0.1",
                dir.path(),
                None,
                expression,
                &standard,
                &mut texts,
            )
            .unwrap();
            assert!(added, "{expression}");
            assert_eq!(
                files_of(&refs),
                [
                    ("LICENSE-MIT", false),
                    ("Apache-2.0", true),
                    ("NOTICE", false)
                ],
                "{expression}"
            );
            assert_eq!(refs[1].id, standard.ids["Apache-2.0"]);
        }

        let both = package(&[("LICENSE-MIT", MIT_BODY), ("LICENSE-APACHE", APACHE_BODY)]);
        let (refs, added) = package_texts(
            "serde 1.0.0",
            both.path(),
            None,
            "MIT OR Apache-2.0",
            &standard,
            &mut texts,
        )
        .unwrap();
        assert!(!added);
        assert_eq!(
            files_of(&refs),
            [("LICENSE-APACHE", false), ("LICENSE-MIT", false)]
        );
    }

    /// Which licence a file holds is read from its words, never its name: fiat-crypto's and the
    /// `ai` package's Apache files hold only the "Licensed under the Apache License" notice, and
    /// siphasher's `COPYING` only says which licences apply.
    #[test]
    fn what_a_file_holds_is_read_from_its_words_not_its_name() {
        let (_d, standard, mut texts) = standard();
        let pointer = "Copyright 2023 Vercel, Inc.\n\nLicensed under the Apache License, Version \
                       2.0 (the \"License\"); you may not use this file except in compliance \
                       with the License.\n";
        for (file, license) in [
            ("LICENSE-APACHE", "Apache-2.0"),
            ("LICENSE", "Apache-2.0"),
            ("COPYING", "MIT/Apache-2.0"),
        ] {
            let dir = package(&[(file, pointer)]);
            let (refs, added) =
                package_texts("x 1.0.0", dir.path(), None, license, &standard, &mut texts).unwrap();
            assert!(added, "{file}");
            let shown: Vec<(&str, bool)> = files_of(&refs);
            assert_eq!(shown[0], (file, false), "{file}: {shown:?}");
            for spdx in spdx_choices(license).unwrap().into_iter().flatten() {
                assert!(
                    shown.contains(&(spdx.as_str(), true)),
                    "{file}: {spdx} {shown:?}"
                );
            }
        }
    }

    /// The same, on the committed standard texts and files shaped like the ones crates ship:
    /// rewrapped, with a holder line, and several licences in one file.
    #[test]
    fn real_licence_files_are_read_for_every_licence_they_hold_and_no_other() {
        let dir = Path::new(crate::test_package_dir()).join("licence-texts");
        let mut texts = Texts::default();
        let standard = Standard::load(&dir, &mut texts).unwrap();
        let bodies: BTreeMap<String, String> = standard
            .ids
            .iter()
            .map(|(spdx, id)| (spdx.clone(), texts.bodies[id].clone()))
            .collect();
        // A licence as a package ships it: its holder, then the words wrapped at 70 columns.
        let shipped = |spdx: &str| {
            let mut out = String::from("Copyright (c) 2019 The Authors\n\n");
            let mut line = 0;
            for word in bodies[spdx].split_whitespace() {
                if line + word.len() > 70 {
                    out.push('\n');
                    line = 0;
                }
                out.push_str(word);
                out.push(' ');
                line += word.len() + 1;
            }
            out
        };

        let dir = package(&[
            ("LICENSE-APACHE", &shipped("Apache-2.0")),
            ("LICENSE-MIT", &shipped("MIT")),
            ("LICENSE-WHATWG", &shipped("BSD-3-Clause")),
        ]);
        let (refs, added) = package_texts(
            "encoding_rs 0.8.35",
            dir.path(),
            None,
            "(Apache-2.0 OR MIT) AND BSD-3-Clause",
            &standard,
            &mut texts,
        )
        .unwrap();
        assert!(!added, "{:?}", files_of(&refs));

        // libfuzzer-sys: the MIT and Apache files do not hold the NCSA text the AND requires.
        let dir = package(&[
            ("LICENSE-APACHE", &shipped("Apache-2.0")),
            ("LICENSE-MIT", &shipped("MIT")),
        ]);
        let (refs, _) = package_texts(
            "libfuzzer-sys 0.4.13",
            dir.path(),
            None,
            "(MIT OR Apache-2.0) AND NCSA",
            &standard,
            &mut texts,
        )
        .unwrap();
        assert_eq!(
            files_of(&refs),
            [
                ("LICENSE-APACHE", false),
                ("LICENSE-MIT", false),
                ("NCSA", true)
            ]
        );

        // aws-lc-rs: one LICENSE holding the ISC and Apache texts meets both.
        let both = format!("{}\n\n{}", shipped("ISC"), shipped("Apache-2.0"));
        let dir = package(&[("LICENSE", &both)]);
        let (refs, added) = package_texts(
            "aws-lc-rs 1.18.1",
            dir.path(),
            None,
            "ISC AND (Apache-2.0 OR ISC)",
            &standard,
            &mut texts,
        )
        .unwrap();
        assert!(!added, "{:?}", files_of(&refs));

        // A file holding only one licence never meets another the expression offers.
        for (file, held, offered) in [
            ("LICENSE", "MIT", "Apache-2.0"),
            ("LICENSE", "Apache-2.0", "MIT"),
            ("LICENSE-BSD", "BSD-3-Clause", "MIT"),
            ("UNLICENSE", "Unlicense", "MIT"),
            ("LICENSE-ZLIB", "Zlib", "MIT"),
            ("LICENSE-ISC", "ISC", "MIT"),
            ("LICENSE-CC0", "CC0-1.0", "MIT-0"),
            ("LICENSE-BOOST", "BSL-1.0", "Apache-2.0"),
            ("LICENSE", "MPL-2.0", "Apache-2.0"),
            ("LICENSE", "AFL-2.1", "BSD-3-Clause"),
            ("LICENSE", "NCSA", "MIT"),
        ] {
            let dir = package(&[(file, &shipped(held))]);
            let (refs, _) = package_texts(
                "x 1.0.0",
                dir.path(),
                None,
                &format!("{held} OR {offered}"),
                &standard,
                &mut texts,
            )
            .unwrap();
            assert_eq!(
                files_of(&refs),
                [(file, false), (offered, true)],
                "{held} OR {offered}"
            );
        }
    }

    /// r-efi 5.3.0 ships no LICENSE file. Its `AUTHORS` holds its copyright holders, the whole MIT
    /// text and the Apache and LGPL notices, so it ships as the package's own attribution, meets
    /// MIT, and leaves only Apache-2.0 and LGPL-2.1-or-later to the standard texts.
    #[test]
    fn a_root_authors_file_ships_as_attribution_and_its_licence_text_counts() {
        let dir = Path::new(crate::test_package_dir()).join("licence-texts");
        let mut texts = Texts::default();
        let standard = Standard::load(&dir, &mut texts).unwrap();
        let mit_terms: String = texts.bodies[&standard.ids["MIT"]]
            .lines()
            .skip_while(|l| !l.starts_with("Permission"))
            .map(|l| format!("        {l}\n"))
            .collect();
        let authors = format!(
            "LICENSE:\n        This project is triple-licensed under the MIT License, the \
             Apache\n        License, Version 2.0, and the GNU Lesser General Public \
             License,\n        Version 2.1+.\n\nAUTHORS-MIT:\n{mit_terms}\nAUTHORS-ASL:\n        \
             Licensed under the Apache License, Version 2.0 (the \"License\");\n        you may \
             not use this file except in compliance with the License.\n\nAUTHORS-LGPL:\n        \
             This program is free software; you can redistribute it and/or modify it\n        \
             under the terms of the GNU Lesser General Public License.\n\nCOPYRIGHT: (ordered \
             alphabetically)\n        Copyright (C) 2017-2023 Red Hat, Inc.\n        Copyright \
             (C) 2019-2023 Microsoft Corporation\n        Copyright (C) 2022-2023 David \
             Rheinsberg\n\nAUTHORS: (ordered alphabetically)\n        David Rheinsberg \
             <david@readahead.eu>\n        Tom Gundersen <teg@jklm.no>\n"
        );
        let expression = "MIT OR Apache-2.0 OR LGPL-2.1-or-later";
        let shipped = |files: &[(&str, &str)], texts: &mut Texts| {
            let pkg = package(files);
            let (refs, added) = package_texts(
                "r-efi 5.3.0",
                pkg.path(),
                None,
                expression,
                &standard,
                texts,
            )
            .unwrap();
            let shown: Vec<(String, bool, bool)> = refs
                .iter()
                .map(|r| (r.file.clone(), r.standard, r.attribution))
                .collect();
            (refs, added, shown)
        };
        let row =
            |f: &str, standard: bool, attribution: bool| (f.to_owned(), standard, attribution);

        for name in ["AUTHORS", "authors.md", "Contributors.txt"] {
            let (refs, added, shown) =
                shipped(&[(name, &authors), ("Makefile", "all:\n")], &mut texts);
            assert!(added, "{name}");
            assert_eq!(
                shown,
                [
                    row(name, false, true),
                    row("Apache-2.0", true, false),
                    row("LGPL-2.1-or-later", true, false)
                ],
                "{name}"
            );
            assert!(texts.bodies[&refs[0].id].contains("Copyright (C) 2017-2023 Red Hat, Inc."));
            let rendered: Value = serde_json::from_str(&render(
                &[Entry {
                    name: "r-efi".into(),
                    version: "5.3.0".into(),
                    license: expression.into(),
                    url: None,
                    texts: refs,
                    authors: Vec::new(),
                }],
                &[],
            ))
            .unwrap();
            assert_eq!(rendered["rust"][0]["texts"][0]["attribution"], json!(true));
            assert!(rendered["rust"][0]["texts"][1].get("attribution").is_none());
        }

        // A list of names meets no licence: every standard text still ships beside it.
        let (_, _, shown) = shipped(&[("AUTHORS", "David Rheinsberg\n")], &mut texts);
        assert_eq!(
            shown,
            [
                row("AUTHORS", false, true),
                row("Apache-2.0", true, false),
                row("LGPL-2.1-or-later", true, false),
                row("MIT", true, false)
            ]
        );

        // A copyright summary ships as attribution but never stands in for the licence, even when
        // it quotes the words.
        let (_, _, shown) = shipped(&[("COPYRIGHT", &authors)], &mut texts);
        assert_eq!(shown[0], row("COPYRIGHT", false, true));
        assert!(shown.contains(&row("MIT", true, false)), "{shown:?}");

        // Only the root: a vendored project's AUTHORS is not this package's attribution, and how
        // to contribute is not who did.
        let pkg = package(&[("CONTRIBUTING.md", "Send a pull request.\n")]);
        std::fs::create_dir_all(pkg.path().join("vendor/x")).unwrap();
        std::fs::write(pkg.path().join("vendor/x/AUTHORS"), &authors).unwrap();
        let (refs, _) = package_texts(
            "r-efi 5.3.0",
            pkg.path(),
            None,
            expression,
            &standard,
            &mut texts,
        )
        .unwrap();
        assert!(refs.iter().all(|r| r.standard), "{:?}", files_of(&refs));
    }

    #[test]
    fn css_imports_names_the_packages_not_the_app_files() {
        let css = "@import \"tailwindcss\";\n@import 'tw-animate-css';\n\
                   @import \"shadcn/tailwind.css\";\n@import \"@fontsource/inter/400.css\";\n\
                   @import \"./fonts.css\";\n@import url(\"https://x.test/a.css\");\n\
                   @plugin \"@tailwindcss/typography\";\n@source \"../../node_modules/x/y.js\";\n";
        let got: Vec<String> = css_imports(css).into_iter().collect();
        assert_eq!(
            got,
            [
                "@fontsource/inter",
                "@tailwindcss/typography",
                "shadcn",
                "tailwindcss",
                "tw-animate-css"
            ]
        );
    }

    /// An installed npm package: `node_modules/<name>` with a package.json naming the MIT licence
    /// [`listing`] reports for it, and `files`.
    fn installed(nm: &Path, name: &str, version: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = nm.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            json!({"name": name, "version": version, "license": "MIT"}).to_string(),
        )
        .unwrap();
        for (f, body) in files {
            std::fs::write(dir.join(f), body).unwrap();
        }
        dir.canonicalize().unwrap()
    }

    fn listing(items: &[(&str, &str, &Path)]) -> Value {
        let mut out = serde_json::Map::new();
        for (name, version, path) in items {
            out.entry("MIT")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .unwrap()
                .push(json!({
                    "name": name, "versions": [version], "paths": [path],
                    "license": "MIT", "homepage": format!("https://{name}.test"),
                }));
        }
        Value::Object(out)
    }

    #[test]
    fn a_dev_package_the_css_imports_is_listed_and_other_dev_packages_are_not() {
        let (_d, standard, mut texts) = standard();
        let nm = tempfile::tempdir().unwrap();
        let react = installed(nm.path(), "react", "19.0.0", &[("LICENSE", MIT_BODY)]);
        let tw = installed(nm.path(), "tailwindcss", "4.1.0", &[("LICENSE", MIT_BODY)]);
        let vite = installed(nm.path(), "vite", "7.0.0", &[("LICENSE.md", MIT_BODY)]);
        let prod = listing(&[("react", "19.0.0", &react)]);
        let all = listing(&[
            ("react", "19.0.0", &react),
            ("tailwindcss", "4.1.0", &tw),
            ("vite", "7.0.0", &vite),
        ]);
        let css = BTreeSet::from(["tailwindcss".to_owned()]);
        let got = npm_entries(&prod, &all, &css, nm.path(), &standard, &mut texts).unwrap();
        let names: Vec<&str> = got.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["react", "tailwindcss"]);
        assert_eq!(got[1].version, "4.1.0");
    }

    #[test]
    fn a_css_import_pnpm_cannot_account_for_fails_loud() {
        let (_d, standard, mut texts) = standard();
        let nm = tempfile::tempdir().unwrap();
        let css = BTreeSet::from(["tw-animate-css".to_owned()]);
        let empty = json!({});
        let err = npm_entries(&empty, &empty, &css, nm.path(), &standard, &mut texts)
            .unwrap_err()
            .to_string();
        assert!(err.contains("tw-animate-css"), "{err}");
    }

    #[test]
    fn every_installed_npm_version_is_its_own_entry() {
        let (_d, standard, mut texts) = standard();
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let v19 = installed(a.path(), "react", "19.0.0", &[("LICENSE", MIT_BODY)]);
        let v18 = installed(b.path(), "react", "18.3.1", &[("LICENSE", MIT_BODY)]);
        let prod = json!({"MIT": [{
            "name": "react", "versions": ["19.0.0", "18.3.1"], "paths": [v19, v18],
            "license": "MIT", "homepage": "https://react.dev",
        }]});
        let got = npm_entries(
            &prod,
            &prod,
            &BTreeSet::new(),
            a.path(),
            &standard,
            &mut texts,
        )
        .unwrap();
        let versions: Vec<&str> = got.iter().map(|e| e.version.as_str()).collect();
        assert_eq!(versions, ["18.3.1", "19.0.0"]);
        assert!(got.iter().all(|e| e.license == "MIT" && !e.has_standard()));
    }

    /// A package whose manifest names no licence, shipping a lower-case `license` file: pnpm
    /// reports it unknown on a case-sensitive disk and guesses it on a case-insensitive one. The
    /// entry is the recorded licence either way, with the package's own file as its text.
    #[test]
    fn a_manifest_naming_no_licence_takes_the_recorded_one_whatever_pnpm_guessed() {
        let (_d, standard, mut texts) = standard();
        let nm = tempfile::tempdir().unwrap();
        let dir = nm.path().join("khroma");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            json!({"name": "khroma", "version": "2.1.0"}).to_string(),
        )
        .unwrap();
        std::fs::write(dir.join("license"), MIT_BODY).unwrap();
        for guessed in ["Unknown", "MIT"] {
            let item = json!({"name": "khroma", "license": guessed});
            let e = npm_entry(guessed, &item, &dir, &standard, &mut texts).unwrap();
            assert_eq!(e.license, "MIT", "pnpm said {guessed}");
            assert_eq!(
                e.texts.iter().map(|t| t.file.as_str()).collect::<Vec<_>>(),
                ["license"],
                "pnpm said {guessed}"
            );
        }
    }

    /// No record, no guess: an unread licence never reaches the page.
    #[test]
    fn a_manifest_naming_no_licence_with_no_record_fails_naming_the_table() {
        let (_d, standard, mut texts) = standard();
        let nm = tempfile::tempdir().unwrap();
        let dir = installed(nm.path(), "nameless", "1.0.0", &[("LICENSE", MIT_BODY)]);
        std::fs::write(
            dir.join("package.json"),
            json!({"name": "nameless", "version": "1.0.0"}).to_string(),
        )
        .unwrap();
        let item = json!({"name": "nameless", "license": "MIT"});
        let err = npm_entry("MIT", &item, &dir, &standard, &mut texts)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("nameless 1.0.0") && err.contains("UNDECLARED_NPM"),
            "{err}"
        );
    }

    /// The app with one normal dependency `id` that declares `license`.
    fn one_crate_graph(id: &str, license: &str, dir: &Path) -> Value {
        json!({
            "packages": [
                pkg("app 0.0.1", None, Some("Apache-2.0"), dir),
                pkg(id, REG, Some(license), dir),
            ],
            "resolve": {
                "root": "app 0.0.1",
                "nodes": [
                    {"id": "app 0.0.1", "deps": [dep(id, None)]},
                    {"id": id, "deps": []},
                ],
            },
        })
    }

    /// A recorded licence stands only for its own crate and version, and a record the apps no
    /// longer ship fails, as the npm table's does.
    #[test]
    fn a_recorded_rust_licence_holds_for_its_crate_and_version_only() {
        let dir = package(&[("LICENSE", APACHE_BODY)]);
        // (case, crate id, its manifest licence, the licence listed or a word the error holds)
        let cases: [(&str, &str, &str, Result<&str, &str>); 4] = [
            (
                "the recorded crate and version",
                "tree-sitter-astro-next 0.1.1",
                "MIT or Apache-2.0",
                Ok("Apache-2.0"),
            ),
            (
                "the same text for another crate",
                "tree-sitter-other 0.1.1",
                "MIT or Apache-2.0",
                Err("cannot read the licence expression"),
            ),
            (
                "the same text for another version",
                "tree-sitter-astro-next 0.1.2",
                "MIT or Apache-2.0",
                Err("cannot read the licence expression"),
            ),
            (
                "a record whose crate is gone",
                "serde 1.0.0",
                "MIT OR Apache-2.0",
                Err("UNREADABLE_RUST records tree-sitter-astro-next 0.1.1"),
            ),
        ];
        for (case, id, license, want) in cases {
            let got = rust(&one_crate_graph(id, license, dir.path())).and_then(|rust| {
                stale_recorded_rust(&rust)?;
                Ok(rust)
            });
            match (got, want) {
                (Ok(rust), Ok(listed)) => {
                    assert_eq!(rust.len(), 1, "{case}");
                    assert_eq!(rust[0].license, listed, "{case}");
                }
                (Err(e), Err(word)) => {
                    let e = format!("{e:#}");
                    assert!(e.contains(word), "{case}: {e}");
                }
                (got, want) => panic!("{case}: got {:?}, want {want:?}", got.map(|r| r.len())),
            }
        }
    }

    /// A record whose version the app stopped shipping fails: it was read for that version only.
    #[test]
    fn a_record_for_a_version_the_app_no_longer_ships_fails() {
        let entry = |version: &str| Entry {
            name: "khroma".to_owned(),
            version: version.to_owned(),
            license: "MIT".to_owned(),
            url: None,
            texts: vec![],
            authors: vec![],
        };
        stale_undeclared(&[entry("2.1.0")]).unwrap();
        let err = stale_undeclared(&[entry("2.2.0")]).unwrap_err().to_string();
        assert!(err.contains("khroma 2.1.0"), "{err}");
    }

    /// The real vendored shadcn row, read from the repository, renders the line the committed
    /// page list holds, so dropping the package from the install does not drop its licence.
    #[test]
    fn the_vendored_shadcn_entry_is_the_one_the_page_lists() {
        let root = Path::new(crate::test_package_dir()).parent().unwrap();
        let mut texts = Texts::default();
        let standard = Standard::load(&root.join(STANDARD_DIR), &mut texts).unwrap();
        let got = vendored_entries(&VENDORED_NPM, root, &standard, &mut texts).unwrap();
        assert_eq!(got.len(), 1);
        let e = &got[0];
        assert_eq!(
            (e.name.as_str(), e.version.as_str(), e.license.as_str()),
            ("shadcn", "4.11.0", "MIT")
        );
        assert_eq!(
            e.url.as_deref(),
            Some("https://github.com/shadcn-ui/ui#readme")
        );
        assert_eq!(files_of(&e.texts), [("LICENSE.md", false)]);
        assert!(e.authors.is_empty());

        let rendered = render(&[], &got);
        let line = rendered.lines().find(|l| l.contains("\"shadcn\"")).unwrap();
        let committed = std::fs::read_to_string(root.join(OUTPUT)).unwrap();
        assert!(
            committed.lines().any(|l| l.trim_end_matches(',') == line),
            "{OUTPUT} does not hold {line}"
        );
    }

    /// A vendored row for a temporary root, its copy and licence file at the given paths.
    fn vendored(code: &'static str, licence: &'static str) -> Vendored {
        Vendored {
            name: "copied",
            version: "1.0.0",
            license: "MIT",
            url: "https://copied.test",
            code,
            licence,
            licence_file: "LICENSE",
        }
    }

    #[test]
    fn a_vendored_row_with_no_licence_file_or_no_copy_fails_naming_the_file() {
        let (_d, standard, mut texts) = standard();
        let root = package(&[("copied.css", "a {}\n"), ("COPIED-LICENSE", MIT_BODY)]);
        let ok = vendored_entries(
            &[vendored("copied.css", "COPIED-LICENSE")],
            root.path(),
            &standard,
            &mut texts,
        )
        .unwrap();
        assert_eq!(files_of(&ok[0].texts), [("LICENSE", false)]);

        let err = vendored_entries(
            &[vendored("copied.css", "GONE-LICENSE")],
            root.path(),
            &standard,
            &mut texts,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("GONE-LICENSE") && err.contains("VENDORED_NPM") && err.contains("copied"),
            "{err}"
        );

        let err = vendored_entries(
            &[vendored("gone.css", "COPIED-LICENSE")],
            root.path(),
            &standard,
            &mut texts,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("gone.css"), "{err}");
    }

    #[test]
    fn a_vendored_licence_file_that_does_not_hold_its_licence_fails() {
        let (_d, standard, mut texts) = standard();
        let root = package(&[("copied.css", "a {}\n"), ("COPIED-LICENSE", APACHE_BODY)]);
        let err = vendored_entries(
            &[vendored("copied.css", "COPIED-LICENSE")],
            root.path(),
            &standard,
            &mut texts,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("COPIED-LICENSE") && err.contains("MIT"),
            "{err}"
        );
    }

    #[test]
    fn a_vendored_package_the_app_also_installs_is_refused() {
        let entry = |name: &str, version: &str| Entry {
            name: name.to_owned(),
            version: version.to_owned(),
            license: "MIT".to_owned(),
            url: None,
            texts: vec![],
            authors: vec![],
        };
        let merged = with_vendored(
            vec![entry("react", "19.0.0"), entry("tailwindcss", "4.1.0")],
            vec![entry("shadcn", "4.11.0")],
        )
        .unwrap();
        let names: Vec<&str> = merged.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["react", "shadcn", "tailwindcss"]);

        let err = with_vendored(
            vec![entry("shadcn", "4.12.0")],
            vec![entry("shadcn", "4.11.0")],
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("shadcn") && err.contains("VENDORED_NPM"),
            "{err}"
        );
    }

    #[test]
    fn an_npm_package_with_no_licence_fails_loud_naming_it() {
        let (_d, standard, mut texts) = standard();
        let a = tempfile::tempdir().unwrap();
        let p = installed(a.path(), "react", "19.0.0", &[]);
        let prod = json!({"Unknown": [{"name": "react", "versions": ["19.0.0"], "paths": [p]}]});
        let err = format!(
            "{:#}",
            npm_entries(
                &prod,
                &prod,
                &BTreeSet::new(),
                a.path(),
                &standard,
                &mut texts
            )
            .unwrap_err()
        );
        assert!(err.contains("react"), "{err}");
    }

    #[test]
    fn the_files_are_valid_json_with_one_package_and_one_text_per_line() {
        let dir = package(&[("LICENSE-MIT", MIT_BODY), ("NOTICE", "n\n")]);
        let (_d, standard, mut texts) = standard();
        let rust = rust_entries(&[graph(Some("MIT"), dir.path())], &standard, &mut texts).unwrap();
        let text = render(&rust, &[]);
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed["rust"].as_array().unwrap().len(), 2);
        assert_eq!(parsed["rust"][0]["texts"].as_array().unwrap().len(), 2);
        assert_eq!(text.lines().filter(|l| l.contains("\"name\"")).count(), 2);

        let own = [TextRef::own("NOTICE".into(), texts.add("n\n").unwrap())];
        let rendered = render_texts(&texts, &standard, &own, &own);
        let parsed: Value = serde_json::from_str(&rendered).unwrap();
        let bodies = parsed["texts"].as_object().unwrap();
        assert_eq!(bodies.len(), texts.len());
        assert_eq!(
            rendered.lines().filter(|l| l.starts_with("    \"")).count(),
            texts.len()
        );
        // Every id a package or the page names resolves to a stored body.
        for r in rust.iter().flat_map(|e| &e.texts) {
            assert!(bodies.contains_key(&r.id), "{r:?}");
        }
        assert!(bodies.contains_key(parsed["standard"]["MIT"].as_str().unwrap()));
        assert!(bodies.contains_key(parsed["hylla"][0]["id"].as_str().unwrap()));
    }

    #[test]
    fn a_stale_file_fails_naming_it_and_the_fix_and_a_current_one_passes() {
        compare(OUTPUT, "a\nb\n", "a\nb\n").unwrap();
        let err = format!(
            "{:#}",
            compare(TEXTS_OUTPUT, "a\nb\n", "a\nc\n").unwrap_err()
        );
        assert!(err.contains("line 2"), "{err}");
        assert!(err.contains(TEXTS_OUTPUT), "{err}");
        assert!(err.contains("cargo xtask licences"), "{err}");
        assert!(compare(OUTPUT, "a\n", "a\nb\n").is_err());
    }

    /// The committed standard texts are the SPDX list's, so a package that ships no file still
    /// gets the real terms of its licence.
    #[test]
    fn the_committed_standard_texts_are_the_licences_they_are_named_for() {
        let dir = Path::new(crate::test_package_dir()).join("licence-texts");
        let mut texts = Texts::default();
        let standard = Standard::load(&dir, &mut texts).unwrap();
        let first_line = |id: &str| {
            texts.bodies[&standard.ids[id]]
                .lines()
                .next()
                .unwrap()
                .to_owned()
        };
        assert_eq!(first_line("MIT"), "MIT License");
        assert_eq!(first_line("Apache-2.0"), "Apache License");
        assert_eq!(first_line("MPL-2.0"), "Mozilla Public License Version 2.0");
        assert_eq!(
            first_line("BSL-1.0"),
            "Boost Software License - Version 1.0 - August 17th, 2003"
        );
        assert_eq!(first_line("Zlib"), "zlib License");
        assert!(texts.bodies[&standard.ids["BSD-3-Clause"]].contains("Neither the name"));
        assert_eq!(first_line("ISC"), "ISC License:");
        assert_eq!(first_line("Unicode-3.0"), "UNICODE LICENSE V3");
        assert_eq!(
            first_line("Unlicense"),
            "This is free and unencumbered software released into the public domain."
        );
        assert_eq!(
            first_line("LLVM-exception"),
            "---- LLVM Exceptions to the Apache 2.0 License ----"
        );
        assert_eq!(first_line("CC0-1.0"), "Creative Commons Legal Code");
        assert_eq!(first_line("MIT-0"), "MIT No Attribution");
        assert_eq!(
            first_line("LGPL-2.1-or-later"),
            "GNU LESSER GENERAL PUBLIC LICENSE"
        );
        assert_eq!(
            first_line("CDLA-Permissive-2.0"),
            "Community Data License Agreement - Permissive - Version 2.0"
        );
        assert_eq!(first_line("OFL-1.1"), "SIL OPEN FONT LICENSE");
        assert_eq!(
            first_line("NCSA"),
            "University of Illinois/NCSA Open Source License"
        );
        assert_eq!(first_line("AFL-2.1"), "The Academic Free License");
        assert!(first_line("0BSD").starts_with("Permission to use, copy, modify, and/or"));
        for bsd in ["BSD-1-Clause", "BSD-2-Clause"] {
            assert!(
                first_line(bsd).starts_with("Redistribution and use"),
                "{bsd}"
            );
        }
    }

    /// Headings that open a licence's how-to-apply section: instructions for an author putting
    /// the licence on their own work, with a sample notice for them to fill in.
    const HOW_TO_APPLY: [&str; 3] = [
        "APPENDIX: How to apply the Apache License to your work.",
        "How to Apply These Terms to Your New Libraries",
        "Exhibit A - Source Code Form License Notice",
    ];

    /// A holder line still to be filled in: the year and the holder are placeholders. A holder
    /// line may open with the word or with the sign alone.
    fn is_template_holder(line: &str) -> bool {
        let line = line.trim();
        let lower = line.to_ascii_lowercase();
        let year = lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == "year" || w == "yyyy");
        let holder = ["copyright", "(c)", "©"]
            .iter()
            .any(|p| lower.starts_with(p));
        (holder && (line.contains('<') || line.contains('[') || year))
            || (lower.starts_with("developed by") && line.contains('<'))
    }

    /// A line naming a holder: `Copyright`, then a sign, a year or a blank; or the sign alone,
    /// then a year or a blank. A list item (Apache's `(c) You must retain`) or a heading
    /// (Unicode's `COPYRIGHT AND PERMISSION NOTICE`) is not one.
    fn is_holder_line(line: &str) -> bool {
        let lower = line.trim().to_lowercase();
        let dated = |rest: &str| {
            rest.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '<' | '['))
                || rest.starts_with("year")
                || rest.starts_with("yyyy")
        };
        match lower.strip_prefix("copyright").map(str::trim_start) {
            Some(rest) => dated(rest) || rest.starts_with("(c)") || rest.starts_with('©'),
            None => ["(c)", "©"].iter().any(|p| {
                lower
                    .strip_prefix(p)
                    .map(str::trim_start)
                    .is_some_and(dated)
            }),
        }
    }

    /// The licence documents' own copyright lines. They stay: they name who wrote the licence,
    /// not a package's holder, so they cannot read as a blank or as someone else's claim.
    const DOCUMENT_COPYRIGHT: [(&str, &str); 2] = [
        (
            "LGPL-2.1-or-later",
            "Copyright (C) 1991, 1999 Free Software Foundation, Inc.",
        ),
        ("Unicode-3.0", "Copyright © 1991-2023 Unicode, Inc."),
    ];

    #[test]
    fn holder_line_detector_fires_on_every_holder_and_on_no_clause() {
        for line in [
            "Copyright (c) 2004-2010 by Internet Systems Consortium, Inc. (\"ISC\")",
            "Copyright (c) 1995-2003 by Internet Software Consortium",
            "Copyright (c) <year> <copyright holders>",
            "Copyright [yyyy] [name of copyright owner]",
            "     Copyright (C) year  name of author",
            "Copyright 2020 Someone",
            "Copyright © 1991-2023 Unicode, Inc.",
            "(c) 2019 The Tauri Programme",
            "© <year> <owner>",
        ] {
            assert!(is_holder_line(line), "{line:?}");
        }
        for line in [
            "COPYRIGHT AND PERMISSION NOTICE",
            "     (c) You must retain, in the Source form of any Derivative Works",
            "(c) under Patent Claims infringed by Covered Software in the absence of",
            "copyright notice and this permission notice appear in all copies.",
            "Developed by: <Name of Development Group> <Name of Institution>",
        ] {
            assert!(!is_holder_line(line), "{line:?}");
        }
    }

    /// A standard text holding `body`, alone in its dir, as SPDX id `spdx`.
    fn load_one(spdx: &str, body: &str) -> Result<(Standard, Texts)> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(format!("{spdx}.txt")), body).unwrap();
        let mut texts = Texts::default();
        let standard = Standard::load(dir.path(), &mut texts)?;
        Ok((standard, texts))
    }

    const NCSA_BLANK: &str = "<Name of Development Group, Name of Institution>";

    /// Every `<...>` a standard text shows, how-to-apply sections included, is one the generator
    /// declares, and the page is told which of them are blanks the licence keeps as published.
    #[test]
    fn every_angle_span_a_standard_text_shows_is_declared_and_its_blanks_reach_the_page() {
        let dir = Path::new(crate::test_package_dir()).join("licence-texts");
        let mut texts = Texts::default();
        let standard = Standard::load(&dir, &mut texts).unwrap();
        let ncsa = standard.ids["NCSA"].clone();
        assert_eq!(
            standard.placeholders,
            BTreeMap::from([(ncsa.clone(), vec![NCSA_BLANK.to_owned()])]),
        );
        let page: Value = serde_json::from_str(&render_texts(&texts, &standard, &[], &[])).unwrap();
        assert_eq!(page["placeholders"][&ncsa], json!([NCSA_BLANK]));

        for (spdx, body, named) in [
            // A blank no one declared, in the terms or in a how-to-apply section.
            (
                "MIT",
                "Neither the names of <Name of Licensor> may be used.\n",
                "<Name of Licensor>",
            ),
            (
                "LGPL-2.1-or-later",
                "Terms.\n\nHow to Apply: put <program name> here.\n",
                "<program name>",
            ),
            // A declared blank, in a licence it was not declared for.
            (
                "MIT",
                "Neither the names of <Name of Development Group, Name of Institution> may.\n",
                NCSA_BLANK,
            ),
            // An opening bracket with no close is not waved through.
            (
                "MIT",
                "Terms < and nothing closes it\n",
                "< and nothing closes it",
            ),
            // A declared blank the text no longer holds: the page would name a blank not there.
            ("NCSA", "Terms with no blank in them.\n", NCSA_BLANK),
        ] {
            let err = format!("{:#}", load_one(spdx, body).unwrap_err());
            assert!(err.contains(spdx) && err.contains(named), "{err}");
        }

        // A declared link is shown and is no blank.
        let (link, _) = load_one("Unlicense", "Refer to <http://unlicense.org/>\n").unwrap();
        assert!(link.placeholders.is_empty());
    }

    /// The detector fires on every holder line the standard texts leave out, and on none of the
    /// licence documents' own copyright lines, which they keep.
    #[test]
    fn template_holder_detector_fires_on_the_lines_left_out() {
        for line in [
            "Copyright (c) <year> <copyright holders>",
            "Copyright (C) YEAR by AUTHOR EMAIL",
            "Copyright (c) <year> <owner>. All rights reserved.",
            "Copyright <YEAR> <COPYRIGHT HOLDER>",
            "Copyright (c) <Year> <Owner Organization Name>. All rights reserved.",
            "Developed by: <Name of Development Group> <Name of Institution>",
            "Copyright [yyyy] [name of copyright owner]",
            "     Copyright (C) year  name of author",
            "(C) <year> <copyright holders>",
            "(c) [yyyy] [name of copyright owner]",
            "© <year> <owner>",
        ] {
            assert!(is_template_holder(line), "{line:?}");
        }
        for line in [
            "Copyright (C) 1991, 1999 Free Software Foundation, Inc.",
            "Copyright © 1991-2023 Unicode, Inc.",
            "COPYRIGHT AND PERMISSION NOTICE",
            "(c) 2019 The Tauri Programme",
            "© 1991-2023 Unicode, Inc.",
        ] {
            assert!(!is_template_holder(line), "{line:?}");
        }
    }

    /// The page names a package's declared authors and attribution files where a holder goes, so
    /// no standard text may carry a holder line of its own above its how-to-apply section: a
    /// placeholder reads as our bug, and a filled one (both of ISC's) names someone who is not
    /// the package's holder. Only the licence documents' own copyright lines stay. A how-to-apply
    /// section is part of the published licence, so it stays whole, sample notice and all.
    #[test]
    fn standard_texts_leave_out_holder_lines_and_keep_how_to_apply_whole() {
        let dir = Path::new(crate::test_package_dir()).join("licence-texts");
        let mut texts = Texts::default();
        let standard = Standard::load(&dir, &mut texts).unwrap();
        let body = |spdx: &str| texts.bodies[&standard.ids[spdx]].as_str();
        for spdx in standard.ids.keys() {
            let terms = body(spdx)
                .lines()
                .take_while(|l| !HOW_TO_APPLY.contains(&l.trim()));
            for line in terms {
                assert!(!is_template_holder(line), "{spdx}: {line:?}");
                if is_holder_line(line) {
                    assert!(
                        DOCUMENT_COPYRIGHT.contains(&(spdx.as_str(), line.trim())),
                        "{spdx} keeps a holder line: {line:?}"
                    );
                }
            }
        }
        let sample = |spdx: &str, heading: &str, notice: &str| {
            let (_, section) = body(spdx)
                .split_once(heading)
                .unwrap_or_else(|| panic!("{spdx} lost its how-to-apply section"));
            assert!(section.contains(notice), "{spdx} lost its sample notice");
        };
        sample(
            "Apache-2.0",
            HOW_TO_APPLY[0],
            "Copyright [yyyy] [name of copyright owner]",
        );
        sample(
            "LGPL-2.1-or-later",
            HOW_TO_APPLY[1],
            "Copyright (C) year  name of author",
        );
        sample(
            "MPL-2.0",
            HOW_TO_APPLY[2],
            "This Source Code Form is subject to the terms of the Mozilla Public",
        );
    }
}
