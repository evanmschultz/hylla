//! `cargo xtask constitution <check|seal|install|hook> [--root <dir>]`: the contributor
//! constitutions and skills from one tracked document, `.hylla/constitutions.json`, into the files
//! Claude Code loads.
//!
//! - `check` refuses a document that does not parse exactly, whose digest is not its content's,
//!   whose names are not plain slugs, whose requirements name nothing, or whose role would start
//!   over its declared budget. It also refuses an AGENTS.md whose marked lines are not the
//!   document's shared rules.
//! - `seal` writes the content's digest into the document.
//! - `install` shows every file it would write or remove, and writes them only when the person
//!   answers `yes`: the shared rules into AGENTS.md between its two marker lines, one file per
//!   role that has a role constitution, one SKILL.md per skill, a copy of this binary for the
//!   hook, and a stamp of every digest. While it writes, a pending record names the digest of
//!   every file it owns and every temporary copy it writes through, so a cut-off install can be
//!   run again and finished. It replaces or removes a file only when an install wrote its bytes,
//!   or when the last finished install wrote that path and the list names the change before the
//!   question. It follows no link.
//! - `hook` loads the role named by `HYLLA_AGENT_TYPE` (`XTASK_ROLE` only when absent), or
//!   says loudly why it cannot. It never picks a role.
//!
//! WHY THE HOOK IS A COPY OF THIS BINARY: a hook running `cargo` would compile at every session
//! start. WHY AGENTS.md CARRIES THE SHARED RULES: a hook's `additionalContext` is capped (the
//! budget's `hook_char_cap`), a file Claude Code loads is not. The hook proves the marked lines
//! are the current rendering, because a stale section would load without a word.

mod agents_section;
mod board_export;
mod board_folder;
pub mod board_pipeline;
pub mod board_source;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub use hylla_agent_launch::constitution::{
    Budget, Constitution, DOCUMENT, Document, Rule, Skill, content_digest, document_defects,
    is_slug, role_md, sha256, skill_md,
};
use hylla_agent_launch::shared_md_light;
/// The file Claude Code loads at every start; the install writes the shared rules into it between
/// its marker lines. Git tracks it on purpose, so it is the one target the ignore rule spares.
const AGENTS_FILE: &str = "AGENTS.md";
/// The shared file an older install wrote. A stamp that names it is still trusted, so the next
/// install removes that checkout's copy.
const LEGACY_SHARED_FILE: &str = ".claude/constitution/shared.md";
/// Where the install writes AGENTS.md's new text before it moves it into place.
const AGENTS_TMP: &str = ".claude/constitution/AGENTS.tmp-install";
const ROLES_DIR: &str = ".claude/constitution/roles";
const SKILLS_DIR: &str = ".claude/skills";
const STAMP: &str = ".claude/constitution/stamp.json";
/// The record of an install in progress. A cut-off install leaves it in place of a usable stamp,
/// so the next install knows which bytes it may replace or remove.
const PENDING: &str = ".claude/constitution/install-pending.json";
const HOOK_BIN: &str = ".claude/constitution/bin/constitution-hook";
const LEGACY_ROLE_ENV: &str = "XTASK_ROLE";
/// Set by Claude Code for a hook: the project the session runs in.
const PROJECT_ENV: &str = "CLAUDE_PROJECT_DIR";
const NOT_LOADED: &str = "CONSTITUTION NOT LOADED";

/// What the install wrote, so the hook can prove it and the next install can replace it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Stamp {
    document_digest: String,
    /// Checkout-relative path to the SHA-256 of what was written there.
    files: BTreeMap<String, String>,
    hook_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    board: Option<BoardStamp>,
}

/// What an install in progress owns. It is written before the old stamp goes and removed after
/// the new stamp is written.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Pending {
    /// For each checkout-relative path, the SHA-256 of every byte string this chain of installs
    /// put or meant to put there: the digest the stamp before it named, every digest an earlier
    /// record held, and the digest of what it writes.
    files: BTreeMap<String, BTreeSet<String>>,
    /// Every checkout-relative temporary copy this chain of installs writes through. Only a copy
    /// named here may be replaced by the next install.
    copies: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct BoardStamp {
    transport: board_export::Declaration,
    source: String,
    approval: String,
    metadata: serde_json::Value,
}

pub fn run(args: &[String], default_root: impl FnOnce() -> Result<PathBuf>) -> Result<()> {
    if args.first().is_some_and(|arg| arg == "board-propose") {
        return board_export::run(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "board-export") {
        return board_export_document(&args[1..], default_root);
    }
    if args.first().is_some_and(|arg| arg == "board-install") {
        return board_install(&args[1..], default_root);
    }
    let (verb, root) = parse(args)?;
    if verb == "hook" {
        // The hook answers in JSON whatever happens; its root is the session's project.
        println!("{}", hook_answer());
        return Ok(());
    }
    let root = match root {
        Some(r) => r,
        None => default_root()?,
    };
    match verb.as_str() {
        "check" => check(&root),
        "seal" => seal(&root),
        "install" => install(&root, &mut std::io::stdin().lock()),
        _ => unreachable!("parse admits only known verbs"),
    }
}

const USAGE: &str = "usage: cargo xtask constitution <check|seal|install|hook> [--root <dir>]";

fn parse(args: &[String]) -> Result<(String, Option<PathBuf>)> {
    let (verb, rest) = args.split_first().with_context(|| USAGE.to_owned())?;
    if !matches!(verb.as_str(), "check" | "seal" | "install" | "hook") {
        bail!("unknown constitution verb {verb:?}\n{USAGE}");
    }
    match rest {
        [] => Ok((verb.clone(), None)),
        [flag, dir] if flag == "--root" && verb != "hook" => {
            Ok((verb.clone(), Some(PathBuf::from(dir))))
        }
        _ => bail!("unexpected arguments {rest:?}\n{USAGE}"),
    }
}

fn load(root: &Path) -> Result<Document> {
    let path = root.join(DOCUMENT);
    let text = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

/// Every defect of `doc`, each named; empty when it is valid.
fn defects(doc: &Document) -> Result<Vec<String>> {
    Ok(document_defects(doc, false)?)
}

fn valid(root: &Path) -> Result<Document> {
    let doc = load(root)?;
    let bad = defects(&doc)?;
    if !bad.is_empty() {
        bail!("{DOCUMENT} is refused:\n  {}", bad.join("\n  "));
    }
    Ok(doc)
}

/// A token figure from characters: an estimate, said as one. `/context` is the measurement.
fn tokens_estimate(chars: usize) -> u64 {
    chars.div_ceil(4) as u64
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct RoleCost {
    role: String,
    role_chars: usize,
    /// Everything the hook sends for the role, header included: what the hook cap applies to.
    context_chars: usize,
    hook_char_margin: i128,
    /// A character-based cold-start estimate, not a measured token count.
    tokens: u64,
}

#[derive(Debug, Serialize)]
pub struct CostReport {
    budget: Budget,
    token_cap: u64,
    roles: Vec<RoleCost>,
}

fn cost_report(doc: &Document) -> CostReport {
    cost_report_with_notice(doc, None)
}

fn cost_report_with_notice(doc: &Document, notice: Option<&str>) -> CostReport {
    CostReport {
        budget: doc.budget.clone(),
        token_cap: token_cap(&doc.budget),
        roles: costs_with_notice(doc, notice),
    }
}

/// What each role costs at cold start: the shared rules in AGENTS.md, its hook context, and the
/// skill listing.
fn costs(doc: &Document) -> Vec<RoleCost> {
    costs_with_notice(doc, None)
}

fn costs_with_notice(doc: &Document, notice: Option<&str>) -> Vec<RoleCost> {
    let shared = shared_md_light(doc).chars().count();
    let listing: usize = doc
        .skills
        .iter()
        .map(|s| s.name.chars().count() + s.trigger.chars().count() + 4)
        .sum();
    doc.roles
        .iter()
        .map(|role| {
            let file = role_md(doc, role);
            let role_chars = file.as_ref().map_or(0, |m| m.chars().count());
            let context_chars = role_context_with_notice(role, file.as_deref(), notice)
                .chars()
                .count();
            RoleCost {
                role: role.clone(),
                role_chars,
                context_chars,
                hook_char_margin: doc.budget.hook_char_cap as i128 - context_chars as i128,
                tokens: tokens_estimate(shared + context_chars + listing),
            }
        })
        .collect()
}

/// The token cap a role must start under: the lower of the declared figure and the declared share
/// of the compact window.
fn token_cap(b: &Budget) -> u64 {
    let share_cap = (b.compact_window as f64 * b.max_window_share).floor() as u64;
    b.max_tokens.min(share_cap)
}

/// Every role that would start over its budget or carry a role file over the hook cap, each named.
fn over_budget(doc: &Document) -> Vec<String> {
    over_budget_with_notice(doc, None)
}

fn over_budget_with_notice(doc: &Document, notice: Option<&str>) -> Vec<String> {
    let b = &doc.budget;
    let cap = token_cap(b);
    let mut over = Vec::new();
    for c in costs_with_notice(doc, notice) {
        if c.tokens > cap {
            over.push(format!(
                "role {:?} starts at ~{} tokens, over its budget of {cap} (the lower of {} and {} of {})",
                c.role, c.tokens, b.max_tokens, b.max_window_share, b.compact_window
            ));
        }
        if c.context_chars > b.hook_char_cap {
            over.push(format!(
                "role {:?}'s hook context is {} characters, over the hook cap of {}",
                c.role, c.context_chars, b.hook_char_cap
            ));
        }
    }
    over
}

/// A valid document whose every role fits its budget; the install takes nothing less.
fn within_budget(root: &Path) -> Result<Document> {
    let doc = valid(root)?;
    let over = over_budget(&doc);
    if !over.is_empty() {
        bail!("{DOCUMENT} is refused:\n  {}", over.join("\n  "));
    }
    Ok(doc)
}

pub(crate) fn check(root: &Path) -> Result<()> {
    let doc = valid(root)?;
    let b = &doc.budget;
    println!(
        "constitution check: {DOCUMENT} is valid; cold start per role (tokens are estimates, chars/4):"
    );
    for c in costs(&doc) {
        println!(
            "  {}: ~{} tokens (cap {}); role file {} chars, hook context {} chars (hook cap {})",
            c.role,
            c.tokens,
            token_cap(b),
            c.role_chars,
            c.context_chars,
            b.hook_char_cap
        );
    }
    // Claude Code's own default for the listing (setting `skillListingBudgetFraction`), shared
    // with every skill a session sees: reported only, since only the session knows the rest.
    let listing: usize = doc
        .skills
        .iter()
        .map(|s| s.name.chars().count() + s.trigger.chars().count())
        .sum();
    println!(
        "  skill listing: {} skills, {listing} chars of names and descriptions, of about {} chars \
         Claude Code reserves for every skill by default (skillListingBudgetFraction 0.01 of the \
         {}-token window, chars/4)",
        doc.skills.len(),
        b.compact_window / 100 * 4,
        b.compact_window
    );
    within_budget(root)?;
    agents_current(root, &doc, PLAIN_INSTALL)
}

/// Where a document came from and the install that writes it, for the words of a refusal.
#[derive(Clone, Copy)]
struct Origin {
    from: &'static str,
    install: &'static str,
}

const PLAIN_INSTALL: Origin = Origin {
    from: DOCUMENT,
    install: "cargo xtask constitution install",
};

const BOARD_INSTALL: Origin = Origin {
    from: "the approved board generation",
    install: "cargo xtask constitution board-install",
};

/// The text AGENTS.md must hold between its markers for `doc`.
fn shared_section(doc: &Document) -> Result<String> {
    agents_section::section(&shared_md_light(doc))
        .with_context(|| format!("{AGENTS_FILE} cannot hold the shared rules"))
}

/// Proves AGENTS.md holds the shared rules of `doc` between its marker lines.
fn agents_current(root: &Path, doc: &Document, origin: Origin) -> Result<()> {
    let Origin { from, install } = origin;
    let path = root.join(AGENTS_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!("{AGENTS_FILE} is missing, so the shared rules are not loaded: run `{install}`")
        }
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let found = agents_section::between(&text).with_context(|| {
        format!("{AGENTS_FILE}'s marker lines are refused: mend them, then run `{install}`")
    })?;
    if found != shared_section(doc)? {
        bail!("{AGENTS_FILE}: its marked lines differ from {from}: run `{install}`");
    }
    Ok(())
}

fn seal(root: &Path) -> Result<()> {
    let mut doc = load(root)?;
    doc.digest = content_digest(&doc)?;
    let path = root.join(DOCUMENT);
    fs::write(&path, serde_json::to_string_pretty(&doc)? + "\n")
        .with_context(|| format!("writing {}", path.display()))?;
    println!("constitution seal: {DOCUMENT} digest {}", doc.digest);
    Ok(())
}

/// Every file the install writes whole, checkout-relative, with its bytes. AGENTS.md is not one:
/// the install writes only its marked lines.
fn plan(doc: &Document) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    for role in &doc.roles {
        if let Some(md) = role_md(doc, role) {
            files.insert(format!("{ROLES_DIR}/{role}.md"), md.into_bytes());
        }
    }
    for s in &doc.skills {
        files.insert(
            format!("{SKILLS_DIR}/{}/SKILL.md", s.name),
            skill_md(s).into_bytes(),
        );
    }
    files
}

/// Whether `rel` is a path an install writes: a role file or a skill's SKILL.md, each with
/// plain-slug names, or the legacy shared file. A stamp or a pending record naming anything else
/// is not trusted to say what to remove; AGENTS.md is never removed, so it is never trusted from
/// either.
fn installable(rel: &str) -> bool {
    // An older install's stamp names the legacy shared file. Trusting it lets this install remove
    // that copy.
    if rel == LEGACY_SHARED_FILE {
        return true;
    }
    if let Some(role) = rel
        .strip_prefix(&format!("{ROLES_DIR}/"))
        .and_then(|r| r.strip_suffix(".md"))
    {
        return is_slug(role);
    }
    rel.strip_prefix(&format!("{SKILLS_DIR}/"))
        .and_then(|r| r.strip_suffix("/SKILL.md"))
        .is_some_and(is_slug)
}

fn read_stamp(root: &Path) -> Result<Option<Stamp>> {
    read_record(root, STAMP)
}

/// The stamp or pending record at `rel`, or None when there is none. It is never read through a
/// link: the install makes none.
fn read_record<T: DeserializeOwned>(root: &Path, rel: &str) -> Result<Option<T>> {
    let path = root.join(rel);
    match found(root, rel)? {
        Found::Absent => Ok(None),
        Found::File(bytes) => Ok(Some(
            serde_json::from_slice(&bytes)
                .with_context(|| format!("parsing {}", path.display()))?,
        )),
        Found::Link(link) => bail!(
            "{} is a link, which no install makes; it is left as it is",
            link.display()
        ),
        Found::Other => bail!("reading {}: it is not a plain file", path.display()),
    }
}

/// Refuses a stamp or pending record that names a path `admits` refuses: it is not trusted to say
/// what to replace or remove.
fn trusted<'a>(
    record: &str,
    mut paths: impl Iterator<Item = &'a String>,
    admits: impl Fn(&str) -> bool,
) -> Result<()> {
    if let Some(odd) = paths.find(|p| !admits(p)) {
        bail!(
            "{record} names {odd:?}, which no install writes; nothing written. Remove it by hand only after checking it"
        );
    }
    Ok(())
}

/// The record a cut-off install left, or None when no install was cut off. A record that cannot
/// be read is an error, never "no pending".
fn read_pending(root: &Path) -> Result<Option<Pending>> {
    read_record(root, PENDING)
}

/// Removes the file at `path`. A file already gone counts as removed: a stamp or a pending
/// record can name a file the person or a cut-off install already removed.
fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("removing {}", path.display())),
    }
}

/// Consent for the final path and for its leftover copy is independent.
fn remove_obsolete(path: &Path, accepted: &Found, approved_copy: Option<PathBuf>) -> Result<()> {
    if matches!(accepted, Found::File(_)) {
        remove_if_present(path)?;
    }
    if let Some(copy) = approved_copy {
        remove_if_present(&copy)?;
    }
    Ok(())
}

/// The checkout-relative temporary copy the install writes beside `rel` before it moves it into
/// place.
fn tmp_beside(rel: &str) -> String {
    Path::new(rel)
        .with_extension("tmp-install")
        .to_string_lossy()
        .into_owned()
}

/// Whether `rel` is a temporary copy an install writes through: AGENTS.md's, the one beside the
/// stamp, the record or the hook binary, or the one beside a path an install writes.
fn copy_path(rel: &str) -> bool {
    rel == AGENTS_TMP
        || [STAMP, PENDING, HOOK_BIN]
            .iter()
            .any(|own| tmp_beside(own) == rel)
        || rel
            .strip_suffix(".tmp-install")
            .is_some_and(|stem| installable(&format!("{stem}.md")))
}

/// Whether git ignores `rel` in `root`. A tracked or unignored target would put generated rules in
/// the tree; git's own answer decides, never a pattern guessed here. A tracked path is never
/// reported ignored, so a tracked target is refused too.
fn ignored(root: &Path, rel: &str) -> Result<bool> {
    let out = Command::new("git")
        .args(["check-ignore", "-q", rel])
        .current_dir(root)
        .output()
        .context("running git check-ignore")?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!(
            "git check-ignore {rel} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
}

fn board_export_document(
    args: &[String],
    default_root: impl FnOnce() -> Result<PathBuf>,
) -> Result<()> {
    let mut options = BTreeMap::new();
    for pair in args.chunks(2) {
        if pair.len() != 2
            || !matches!(
                pair[0].as_str(),
                "--root" | "--mcp" | "--source" | "--approval"
            )
            || options.insert(pair[0].as_str(), pair[1].as_str()).is_some()
        {
            bail!(
                "usage: constitution board-export --mcp declaration --source key --approval entry [--root dir]"
            );
        }
    }
    let transport = board_export::Declaration::read(Path::new(
        options.get("--mcp").context("--mcp required")?,
    ))?;
    let source = *options.get("--source").context("--source required")?;
    let approval = *options.get("--approval").context("--approval required")?;
    let root = match options.get("--root") {
        Some(root) => PathBuf::from(*root),
        None => default_root()?,
    };
    let root = fs::canonicalize(root).context("resolving export root")?;
    let mut reader = transport.connect().context("current board read failed")?;
    let prepared = board_pipeline::prepare(&mut reader, source, approval)
        .map_err(|e| anyhow::anyhow!("board export refused: {e:?}"))?;
    export_approved(&root, &prepared, &mut reader, |from, to| {
        fs::rename(from, to)
    })?;
    println!("constitution board-export: wrote {DOCUMENT}");
    Ok(())
}

fn export_approved(
    root: &Path,
    prepared: &board_pipeline::ApprovedPrepared,
    reader: &mut impl board_pipeline::BoardRead,
    publish: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<()> {
    use std::io::Write;

    let bytes = serde_json::to_string_pretty(&prepared.document)? + "\n";
    let targets = BTreeSet::from([DOCUMENT]);
    let before = target_state(root, &targets)?;
    let target = root.join(DOCUMENT);
    let staging = target.with_extension("tmp-export");
    fs::create_dir_all(target.parent().context("export target has no parent")?)?;
    // Exclusive staging preserves another export's work and refuses a planted symlink.
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)
        .with_context(|| format!("creating {}", staging.display()))?;
    let result = (|| -> Result<()> {
        file.write_all(bytes.as_bytes())
            .context("writing export staging file")?;
        file.sync_all().context("syncing export staging file")?;
        prepared
            .revalidate(reader)
            .map_err(|e| anyhow::anyhow!("source/approval drift or read failure: {e:?}"))?;
        if target_state(root, &targets)? != before {
            bail!("export target changed before publication");
        }
        publish(&staging, &target).context("publishing approved board document")?;
        Ok(())
    })();
    drop(file);
    if let Err(error) = result {
        fs::remove_file(&staging).with_context(|| {
            format!(
                "export failed: {error:#}; cleanup failed for {}",
                staging.display()
            )
        })?;
        return Err(error);
    }
    Ok(())
}

fn board_install(args: &[String], default_root: impl FnOnce() -> Result<PathBuf>) -> Result<()> {
    let mut options = BTreeMap::new();
    for pair in args.chunks(2) {
        if pair.len() != 2
            || !matches!(
                pair[0].as_str(),
                "--root" | "--mcp" | "--source" | "--approval"
            )
            || options.insert(pair[0].as_str(), pair[1].as_str()).is_some()
        {
            bail!(
                "usage: constitution board-install --mcp declaration --source key --approval entry [--root dir]"
            );
        }
    }
    let transport = board_export::Declaration::read(Path::new(
        options.get("--mcp").context("--mcp required")?,
    ))?;
    let source = *options.get("--source").context("--source required")?;
    let approval = *options.get("--approval").context("--approval required")?;
    let root = match options.get("--root") {
        Some(r) => PathBuf::from(*r),
        None => default_root()?,
    };
    let root = fs::canonicalize(root).context("resolving install root")?;
    let mut reader = transport.connect().context("current board read failed")?;
    let prepared = board_pipeline::prepare(&mut reader, source, approval).map_err(|e| match e {
        board_pipeline::PipelineError::Approval(detail) => {
            anyhow::anyhow!("board installation approval refused: {detail}")
        }
        other => anyhow::anyhow!("board installation refused: {other:?}"),
    })?;
    install_approved(
        &root,
        &mut std::io::stdin().lock(),
        transport,
        source,
        approval,
        &prepared,
        &mut reader,
    )
}

fn install_approved(
    root: &Path,
    answer: &mut impl BufRead,
    transport: board_export::Declaration,
    source: &str,
    approval: &str,
    prepared: &board_pipeline::ApprovedPrepared,
    reader: &mut impl board_pipeline::BoardRead,
) -> Result<()> {
    let provenance = BoardStamp {
        transport,
        source: source.into(),
        approval: approval.into(),
        metadata: prepared.metadata(),
    };
    install_generation(
        root,
        answer,
        &prepared.document,
        prepared.files(),
        Some(provenance),
        || {
            prepared
                .revalidate(reader)
                .map_err(|e| anyhow::anyhow!("source/approval drift or read failure: {e:?}"))
        },
    )
}

fn install(root: &Path, answer: &mut impl BufRead) -> Result<()> {
    let doc = within_budget(root)?;
    let files = plan(&doc);
    install_generation(root, answer, &doc, &files, None, || {
        if within_budget(root)? != doc {
            bail!("document changed during install");
        }
        Ok(())
    })
}

fn install_generation(
    root: &Path,
    answer: &mut impl BufRead,
    doc: &Document,
    files: &BTreeMap<String, Vec<u8>>,
    board: Option<BoardStamp>,
    mut revalidate: impl FnMut() -> Result<()>,
) -> Result<()> {
    let notice = board.as_ref().and_then(|b| b.transport.notice.as_deref());
    let over = over_budget_with_notice(doc, notice);
    if !over.is_empty() {
        bail!(
            "constitution install refused; nothing written:\n  {}",
            over.join("\n  ")
        );
    }
    if notice.is_some() {
        println!(
            "constitution transport cost: {}",
            serde_json::to_string(&cost_report_with_notice(doc, notice))?
        );
    }
    let origin = if board.is_some() {
        BOARD_INSTALL
    } else {
        PLAIN_INSTALL
    };
    let old = read_stamp(root)?;
    let pending = read_pending(root)?;
    trusted(STAMP, old.iter().flat_map(|s| s.files.keys()), installable)?;
    trusted(PENDING, pending.iter().flat_map(|p| p.files.keys()), |p| {
        p == HOOK_BIN || installable(p)
    })?;
    trusted(
        PENDING,
        pending.iter().flat_map(|p| p.copies.iter()),
        copy_path,
    )?;
    // The digests this chain of installs put or meant to put at each path: the old stamp's, a
    // cut-off install's record's, and this plan's.
    let mut known: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (rel, digest) in old.iter().flat_map(|s| &s.files) {
        known.entry(rel.clone()).or_default().insert(digest.clone());
    }
    for (rel, digests) in pending.iter().flat_map(|p| &p.files) {
        known
            .entry(rel.clone())
            .or_default()
            .extend(digests.iter().cloned());
    }
    for (rel, bytes) in files {
        known.entry(rel.clone()).or_default().insert(sha256(bytes));
    }
    // Every copy this install writes through. The copies a cut-off install's record named stay
    // named, so a later install may still replace one this install is cut off before removing.
    let mut through: BTreeSet<String> = pending
        .iter()
        .flat_map(|p| p.copies.iter().cloned())
        .collect();
    through.extend(files.keys().map(|rel| tmp_beside(rel)));
    through.extend([
        tmp_beside(STAMP),
        tmp_beside(PENDING),
        tmp_beside(HOOK_BIN),
        AGENTS_TMP.to_owned(),
    ]);
    let exe = std::env::current_exe().context("finding this binary")?;
    let exe_bytes = fs::read(&exe).with_context(|| format!("reading {}", exe.display()))?;
    let mut hook_digests = known.remove(HOOK_BIN).unwrap_or_default();
    hook_digests.extend(old.iter().map(|s| s.hook_digest.clone()));
    hook_digests.insert(sha256(&exe_bytes));
    let removals: Vec<String> = known
        .keys()
        .filter(|p| !files.contains_key(*p))
        .cloned()
        .collect();
    // Every temporary path this install may write or remove. A removal writes nothing through
    // its copy.
    let copy_paths: BTreeSet<String> = files
        .keys()
        .chain(&removals)
        .map(|rel| tmp_beside(rel))
        .chain([tmp_beside(STAMP), tmp_beside(PENDING), tmp_beside(HOOK_BIN)])
        .collect();
    let targets: BTreeSet<&str> = files
        .keys()
        .chain(&copy_paths)
        .chain(&removals)
        .map(String::as_str)
        .chain([STAMP, PENDING, HOOK_BIN, AGENTS_FILE, AGENTS_TMP])
        .collect();
    // One read of every path: each is judged on the bytes the acceptance check compares.
    let seen: BTreeMap<&str, Found> = targets
        .iter()
        .map(|rel| Ok((*rel, found(root, rel)?)))
        .collect::<Result<_>>()?;

    // AGENTS.md is not in this list: git tracks it on purpose, and the install writes only its
    // marked lines.
    let mut refusals = Vec::new();
    for rel in files
        .keys()
        .chain(&copy_paths)
        .map(String::as_str)
        .chain([STAMP, PENDING, HOOK_BIN, AGENTS_TMP])
    {
        if !ignored(root, rel)? {
            refusals.push(format!(
                "{rel} is not ignored by git: generated rules never enter the tree"
            ));
        }
    }
    let stamped = |rel: &str| old.as_ref().is_some_and(|s| s.files.contains_key(rel));
    let recorded = |rel: &str| pending.as_ref().is_some_and(|p| p.files.contains_key(rel));
    // Paths the last finished install wrote and a person changed since: the list names each
    // before the question, and the yes covers them.
    let mut changed = Vec::new();
    for rel in files.keys().chain(&removals).map(String::as_str) {
        match target_at(rel, &seen[rel], &known[rel], stamped(rel), recorded(rel)) {
            TargetAt::Free => {}
            TargetAt::Changed => changed.push(rel),
            TargetAt::Refused(why) => refusals.push(why.to_string()),
        }
    }
    match target_at(
        HOOK_BIN,
        &seen[HOOK_BIN],
        &hook_digests,
        old.is_some(),
        recorded(HOOK_BIN),
    ) {
        TargetAt::Free => {}
        TargetAt::Changed => changed.push(HOOK_BIN),
        TargetAt::Refused(why) => refusals.push(why.to_string()),
    }
    known.insert(HOOK_BIN.to_owned(), hook_digests);
    // The record holds the digest of each change the yes covers, so an install cut off before it
    // replaced that file still finishes once the stamp is gone.
    for rel in &changed {
        if let Found::File(bytes) = &seen[*rel] {
            known
                .entry((*rel).to_owned())
                .or_default()
                .insert(sha256(bytes));
        }
    }
    let record = Pending {
        files: known,
        copies: through,
    };
    // Both are serialized now, so a cut-off copy of either can be judged before the question.
    let record_bytes = (serde_json::to_string_pretty(&record)? + "\n").into_bytes();
    let stamp = Stamp {
        document_digest: doc.digest.clone(),
        files: files
            .iter()
            .map(|(rel, bytes)| (rel.clone(), sha256(bytes)))
            .collect(),
        hook_digest: sha256(&exe_bytes),
        board,
    };
    let stamp_bytes = (serde_json::to_string_pretty(&stamp)? + "\n").into_bytes();
    // Every temporary copy but AGENTS.md's, with the bytes this install writes through it.
    let mut copies: BTreeMap<String, &[u8]> = BTreeMap::new();
    for (rel, bytes) in files {
        copies.insert(tmp_beside(rel), bytes.as_slice());
    }
    for rel in &removals {
        copies.insert(tmp_beside(rel), &[]);
    }
    copies.insert(tmp_beside(STAMP), stamp_bytes.as_slice());
    copies.insert(tmp_beside(PENDING), record_bytes.as_slice());
    copies.insert(tmp_beside(HOOK_BIN), exe_bytes.as_slice());
    // The bookkeeping files have already been parsed and trusted.
    for rel in [STAMP, PENDING] {
        refusals.extend(not_a_file(rel, &seen[rel]).map(|u| u.to_string()));
    }
    // AGENTS.md's new text comes from its current bytes. When they cannot be used, the reason is
    // given after the refusals.
    let agents = match &seen[AGENTS_FILE] {
        Found::File(bytes) => String::from_utf8(bytes.clone()).map_err(|_| {
            anyhow::anyhow!(
                "constitution install refused; nothing written:\n  {AGENTS_FILE} is not UTF-8 text"
            )
        }),
        _ => Err(anyhow::anyhow!(
            "constitution install refused; nothing written:\n  {AGENTS_FILE} is missing: the shared \
             rules go between its marker lines"
        )),
    }
    .and_then(|old| {
        let new = agents_section::splice(&old, &shared_md_light(doc)).map_err(|why| {
            anyhow::anyhow!(
                "constitution install refused; nothing written:\n  {AGENTS_FILE}: {why}"
            )
        })?;
        Ok((old, new))
    });
    // The record is the proof that an install was cut off and wrote through a copy; the prefix
    // rule only shows that replacing that copy loses nothing. AGENTS.md's copy is judged against
    // its new text; when AGENTS.md is kept nothing is written there, so only an empty copy goes.
    // A replaceable copy is removed just before its exclusive create.
    let named = |rel: &str| pending.as_ref().map(|p| p.copies.contains(rel));
    let agents_planned = agents
        .as_ref()
        .ok()
        .map(|(old, new)| if old == new { &b""[..] } else { new.as_bytes() });
    let judged = copies
        .iter()
        .map(|(rel, planned)| (rel.as_str(), Some(*planned)))
        .chain([(AGENTS_TMP, agents_planned)]);
    let mut leftovers = BTreeSet::new();
    for (rel, planned) in judged {
        match copy_at(rel, &seen[rel], named(rel), planned) {
            CopyAt::Nothing => {}
            CopyAt::Replaceable => {
                leftovers.insert(rel.to_owned());
            }
            CopyAt::Refused(why) => refusals.push(why.to_string()),
        }
    }
    if !refusals.is_empty() {
        bail!(
            "constitution install refused; nothing written:\n  {}",
            refusals.join("\n  ")
        );
    }

    let before = state_of(root, &seen)?;
    let (agents_old, agents_new) = agents?;
    let agents_changed = agents_new != agents_old;
    println!("constitution install will write, in {}:", root.display());
    if let Some(p) = &pending {
        println!(
            "  finish the install that was cut off ({} files it owned)",
            p.files.len()
        );
    }
    for rel in &changed {
        let fate = if *rel == HOOK_BIN || files.contains_key(*rel) {
            "replaced"
        } else {
            "removed"
        };
        println!("  changed since the last install: will be {fate}: {rel}");
    }
    for (rel, bytes) in files {
        println!(
            "  write {rel} ({} bytes, ~{} tokens)",
            bytes.len(),
            tokens_estimate(String::from_utf8_lossy(bytes).chars().count())
        );
    }
    if agents_changed {
        let chars = shared_section(doc)?.chars().count();
        println!(
            "  write {AGENTS_FILE} between its marker lines ({chars} chars, ~{} tokens)",
            tokens_estimate(chars)
        );
    } else {
        println!("  keep  {AGENTS_FILE} (its marked lines already match)");
    }
    for rel in &removals {
        println!("  remove {rel} (an earlier install wrote it; this install does not)");
    }
    println!(
        "  copy  {} -> {HOOK_BIN} ({} bytes)",
        exe.display(),
        exe_bytes.len()
    );
    println!("  write {STAMP}");
    println!(
        "Run this install once in every checkout: a hook from an older install does not read AGENTS.md."
    );
    println!("Type yes to write them:");
    let mut line = String::new();
    answer.read_line(&mut line).context("reading the answer")?;
    if line.trim_end_matches(['\n', '\r']) != "yes" {
        bail!("constitution install not accepted; nothing written");
    }

    revalidate()?;
    if read_stamp(root)? != old
        || read_pending(root)? != pending
        || target_state(root, &targets)? != before
    {
        bail!("install ownership or targets changed during acceptance; nothing written");
    }
    for rel in targets.iter().filter(|rel| **rel != AGENTS_FILE) {
        if !ignored(root, rel)? {
            bail!("{rel} is not ignored; nothing written");
        }
    }
    let put = |rel: &str, tmp: &str, bytes: &[u8]| -> Result<()> {
        if leftovers.contains(tmp) {
            remove_if_present(&root.join(tmp))?;
        }
        // The old stamp, if any, is invalidated before the final stamp is published.
        let expect_absent = rel == STAMP || matches!(seen[rel], Found::Absent);
        write_file_through(&root.join(rel), &root.join(tmp), bytes, expect_absent)
    };
    // A cut-off install leaves no usable stamp, only this record of the bytes it owns, so the
    // next install may replace and remove exactly those.
    put(
        PENDING,
        tmp_beside(PENDING).as_str(),
        record_bytes.as_slice(),
    )?;
    if old.is_some() {
        fs::remove_file(root.join(STAMP)).context("invalidating prior stamp")?;
    }
    for (rel, bytes) in files {
        put(rel.as_str(), tmp_beside(rel).as_str(), bytes.as_slice())?;
    }
    // The stamp names what a later install may remove; AGENTS.md is never removed.
    if agents_changed {
        // The half-written copy lies in the ignored install folder: beside AGENTS.md it would be
        // an untracked file in the tree if the install were cut off.
        put(AGENTS_FILE, AGENTS_TMP, agents_new.as_bytes())?;
    } else if leftovers.contains(AGENTS_TMP) {
        remove_if_present(&root.join(AGENTS_TMP))?;
    }
    for rel in &removals {
        let path = root.join(rel);
        let tmp = tmp_beside(rel);
        remove_obsolete(
            &path,
            &seen[rel.as_str()],
            leftovers.contains(&tmp).then(|| root.join(tmp)),
        )?;
        if let Some(dir) = path
            .parent()
            .filter(|d| d.starts_with(root.join(SKILLS_DIR)))
        {
            // A skill folder the install made holds only its SKILL.md; anything else keeps it.
            let _ = fs::remove_dir(dir);
        }
    }
    put(
        HOOK_BIN,
        tmp_beside(HOOK_BIN).as_str(),
        exe_bytes.as_slice(),
    )?;
    set_executable(&root.join(HOOK_BIN))?;
    verify_generation(root, files, &stamp.hook_digest)?;
    agents_current(root, doc, origin)?;
    revalidate()?;
    verify_generation(root, files, &stamp.hook_digest)?;
    agents_current(root, doc, origin)?;
    put(STAMP, tmp_beside(STAMP).as_str(), stamp_bytes.as_slice())?;
    remove_if_present(&root.join(PENDING))?;
    println!(
        "constitution install: wrote {} files, removed {}, {} {AGENTS_FILE}'s marked lines, \
         stamped {STAMP}",
        files.len() + 1,
        removals.len(),
        if agents_changed { "wrote" } else { "kept" }
    );
    Ok(())
}

/// What lies at a checkout-relative path, found without following a link at it or above it.
#[derive(Debug, PartialEq)]
enum Found {
    Absent,
    File(Vec<u8>),
    /// The link, at the path or at the folder above it nearest to it.
    Link(PathBuf),
    /// Something other than a plain file, such as a folder.
    Other,
}

fn found(root: &Path, rel: &str) -> Result<Found> {
    let path = root.join(rel);
    let mut leaf = None;
    let mut current = path.as_path();
    while current != root {
        match fs::symlink_metadata(current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Ok(Found::Link(current.to_owned()));
            }
            Ok(meta) => {
                if current == path.as_path() {
                    leaf = Some(meta);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("inspecting install target"),
        }
        current = current.parent().context("target outside root")?;
    }
    match leaf {
        None => Ok(Found::Absent),
        Some(meta) if meta.is_file() => fs::read(&path)
            .map(Found::File)
            .with_context(|| format!("reading {}", path.display())),
        Some(_) => Ok(Found::Other),
    }
}

/// Why the install leaves a path as it is and refuses before it asks.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Refusal {
    /// A link at the path or above it: the install makes none and follows none.
    Link(String),
    /// Something other than a plain file, such as a folder.
    NotAFile(String),
    /// A file at a planned path that neither the stamp nor a cut-off install's record names.
    NotWritten(String),
    /// A file at a path only a cut-off install's record names, whose digest neither that record
    /// nor the plan holds. No finished install vouches for the path.
    Unknown(String),
    /// What lies at a temporary path, when the install may not replace it.
    Copy(String, CopyFault),
}

/// Why a temporary copy is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CopyFault {
    /// There is no record, so nothing names the copy.
    NoRecord,
    /// The cut-off install's record does not name the copy.
    NotNamed,
    /// The record names it, but it is not the start of what this install writes there.
    NotPrefix,
    Link,
    NotAFile,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Link(rel) => write!(
                f,
                "{rel} is a link or lies under one; the install follows no link, so it is left as it is"
            ),
            Refusal::NotAFile(rel) => write!(f, "{rel} is not a plain file; it is left as it is"),
            Refusal::NotWritten(rel) => write!(
                f,
                "{rel} exists and the last install did not write it; it is left as it is"
            ),
            Refusal::Unknown(rel) => {
                write!(f, "{rel} holds bytes no install wrote; it is left as it is")
            }
            Refusal::Copy(rel, fault) => {
                let why = match fault {
                    CopyFault::NoRecord => "is a temporary copy, and no install record names it",
                    CopyFault::NotNamed => {
                        "is a temporary copy the cut-off install's record does not name"
                    }
                    CopyFault::NotPrefix => "holds bytes this install would not write there",
                    CopyFault::Link => "is a link or lies under one; the install follows no link",
                    CopyFault::NotAFile => "is not a plain file",
                };
                write!(
                    f,
                    "{rel} {why}, so it is left as it is.\n  A person may remove it and run the install again."
                )
            }
        }
    }
}

/// What the install may do with what lies at a path it writes or removes.
#[derive(Debug, PartialEq)]
enum TargetAt {
    /// Nothing is there, or a file whose digest is one this chain of installs put or meant to put
    /// there.
    Free,
    /// A file the last finished install wrote and a person changed since. The list names it
    /// before the question.
    Changed,
    Refused(Refusal),
}

/// `known` holds the digests this chain of installs put or meant to put at `rel`; `stamped` and
/// `recorded` say whether the stamp and a cut-off install's record name it.
fn target_at(
    rel: &str,
    at: &Found,
    known: &BTreeSet<String>,
    stamped: bool,
    recorded: bool,
) -> TargetAt {
    match at {
        Found::Absent => TargetAt::Free,
        Found::Link(_) => TargetAt::Refused(Refusal::Link(rel.to_owned())),
        Found::Other => TargetAt::Refused(Refusal::NotAFile(rel.to_owned())),
        Found::File(_) if !stamped && !recorded => {
            TargetAt::Refused(Refusal::NotWritten(rel.to_owned()))
        }
        Found::File(bytes) if known.contains(&sha256(bytes)) => TargetAt::Free,
        Found::File(_) if stamped => TargetAt::Changed,
        Found::File(_) => TargetAt::Refused(Refusal::Unknown(rel.to_owned())),
    }
}

/// Why the install may not write at `rel` whatever a file there holds: a link or a non-file.
fn not_a_file(rel: &str, at: &Found) -> Option<Refusal> {
    match at {
        Found::Absent | Found::File(_) => None,
        Found::Link(_) => Some(Refusal::Link(rel.to_owned())),
        Found::Other => Some(Refusal::NotAFile(rel.to_owned())),
    }
}

/// What lies at a temporary path the install writes through.
#[derive(Debug, PartialEq)]
enum CopyAt {
    Nothing,
    /// A copy the cut-off install's record names, holding the start of what this install writes
    /// there: replacing it loses nothing.
    Replaceable,
    Refused(Refusal),
}

/// `named` is None when there is no record, else whether the record names `rel`. `planned` is
/// None when this install's bytes there are unknown: it then refuses for another reason, so the
/// copy is judged no further.
fn copy_at(rel: &str, at: &Found, named: Option<bool>, planned: Option<&[u8]>) -> CopyAt {
    let refused = |fault| CopyAt::Refused(Refusal::Copy(rel.to_owned(), fault));
    match (at, named) {
        (Found::Absent, _) => CopyAt::Nothing,
        (Found::Link(_), _) => refused(CopyFault::Link),
        (Found::Other, _) => refused(CopyFault::NotAFile),
        (Found::File(_), None) => refused(CopyFault::NoRecord),
        (Found::File(_), Some(false)) => refused(CopyFault::NotNamed),
        (Found::File(bytes), Some(true)) => match planned {
            Some(planned) if is_start_of(bytes, planned) => CopyAt::Replaceable,
            Some(_) => refused(CopyFault::NotPrefix),
            None => CopyAt::Nothing,
        },
    }
}

/// Whether `found` is the start of `planned`, or all of it. A copy cut off while it was written
/// holds such bytes, so replacing it loses nothing.
fn is_start_of(found: &[u8], planned: &[u8]) -> bool {
    planned.starts_with(found)
}

fn target_state(
    root: &Path,
    targets: &BTreeSet<&str>,
) -> Result<BTreeMap<String, Option<Vec<u8>>>> {
    let seen: BTreeMap<&str, Found> = targets
        .iter()
        .map(|rel| Ok((*rel, found(root, rel)?)))
        .collect::<Result<_>>()?;
    state_of(root, &seen)
}

/// The bytes at each path, or an error at the first link or non-file.
fn state_of(
    root: &Path,
    seen: &BTreeMap<&str, Found>,
) -> Result<BTreeMap<String, Option<Vec<u8>>>> {
    let mut state = BTreeMap::new();
    for (rel, at) in seen {
        let bytes = match at {
            Found::Absent => None,
            Found::File(bytes) => Some(bytes.clone()),
            Found::Link(link) => bail!("symlink target refused: {}", link.display()),
            Found::Other => bail!(
                "reading {}: it is not a plain file",
                root.join(rel).display()
            ),
        };
        state.insert((*rel).to_owned(), bytes);
    }
    Ok(state)
}

fn verify_generation(
    root: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    hook_digest: &str,
) -> Result<()> {
    let targets = files.keys().map(String::as_str).chain([HOOK_BIN]).collect();
    let state = target_state(root, &targets)?;
    for (rel, bytes) in files {
        if state.get(rel).and_then(Option::as_ref) != Some(bytes) {
            bail!("artifact drift: {rel} is missing or was changed");
        }
    }
    if state
        .get(HOOK_BIN)
        .and_then(Option::as_ref)
        .map(|b| sha256(b))
        .as_deref()
        != Some(hook_digest)
    {
        bail!("hook binary differs from the stamped binary");
    }
    Ok(())
}

/// Writes the bytes to a new file at `tmp`, then moves it onto `path`, so a reader never sees
/// half a file. The copy is created exclusively: a file or link already at `tmp` stops the write
/// and is left as it is. A failed write removes the copy this call made.
fn write_file_through(path: &Path, tmp: &Path, bytes: &[u8], expect_absent: bool) -> Result<()> {
    use std::io::Write;

    for dir in [path, tmp].map(|p| p.parent().context("a target has a parent")) {
        let dir = dir?;
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)
        .with_context(|| format!("creating {}", tmp.display()))?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let placed = written
        .with_context(|| format!("writing {}", tmp.display()))
        .and_then(|()| {
            if expect_absent {
                // Linking publishes the complete file only if the name is still free.
                fs::hard_link(tmp, path)
                    .with_context(|| format!("publishing {} without replacement", path.display()))
            } else {
                fs::rename(tmp, path).with_context(|| format!("placing {}", path.display()))
            }
        });
    if let Err(error) = placed {
        if let Err(cleanup) = fs::remove_file(tmp) {
            return Err(error.context(format!("and removing {} failed: {cleanup}", tmp.display())));
        }
        return Err(error);
    }
    if expect_absent {
        fs::remove_file(tmp)
            .with_context(|| format!("removing {} after publication", tmp.display()))?;
    }
    Ok(())
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .with_context(|| format!("making {} executable", path.display()))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> Result<()> {
    Ok(())
}

/// The SessionStart hook's whole answer, as JSON. Loaded: the role file as `additionalContext`.
/// Not loaded: the reason, both to the person (`systemMessage`) and to the session.
fn hook_answer() -> serde_json::Value {
    let mut input = String::new();
    // The input names the event's source; nothing here depends on it, so a read failure is not one.
    let _ = std::io::stdin().read_to_string(&mut input);
    let (selector, value) = match std::env::var_os("HYLLA_AGENT_TYPE") {
        Some(value) => ("agent type (HYLLA_AGENT_TYPE)", Some(value)),
        None => (LEGACY_ROLE_ENV, std::env::var_os(LEGACY_ROLE_ENV)),
    };
    let report = match value.as_deref().and_then(std::ffi::OsStr::to_str) {
        _ if std::env::var_os(PROJECT_ENV).is_none_or(|p| p.is_empty()) => {
            "Tell the person in this terminal only."
        }
        Some("orch") => {
            "Call hylla_board_next. Use the card of your own standing duty row. If you have no standing duty row, use the newest card you wrote on. Read the card first. If you already reported this failure there, do not report it again. Otherwise tell the other orchs on the board. If only the developer can fix it, reuse your open Q card for this failure; open a new Q card only if none exists. Report the failure in your terminal in one line that ends your turn."
        }
        Some("builder" | "verifier" | "researcher" | "planner" | "valv") => {
            "You may still look up your ticket and send this one report. Call hylla_board_next. Use the assignment’s card_id for the card and owner for the recipient. If there is no assignment, use the card and orch named in your launch message. If you cannot find either, report the failure in your terminal. Otherwise: Read the card first. If you already reported this failure there, do not report it again. If not, write one comment to your managing orch on that card: ‘Constitution not loaded in <checkout>: <reason>.’"
        }
        _ => "Tell the person in this terminal only.",
    };
    let (context, warning) = match hook_context(selector, value) {
        Ok(text) => (
            text,
            (selector == LEGACY_ROLE_ENV).then(|| {
                format!("Role loaded from legacy {LEGACY_ROLE_ENV}; set HYLLA_AGENT_TYPE instead.")
            }),
        ),
        Err(why) => (
            format!(
                "{NOT_LOADED}: {why:#}. Do no role duty until the constitution loads. {report}"
            ),
            Some(format!("{NOT_LOADED}: {why:#}")),
        ),
    };
    let mut answer = serde_json::json!({
        "hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": context}
    });
    if let Some(w) = warning {
        answer["systemMessage"] = serde_json::Value::String(w);
    }
    answer
}

fn hook_context(selector: &str, value: Option<std::ffi::OsString>) -> Result<String> {
    let root = std::env::var_os(PROJECT_ENV)
        .map(PathBuf::from)
        .with_context(|| format!("{PROJECT_ENV} is not set, so the project is unknown"))?;
    let role = value
        .with_context(|| {
            format!(
                "neither HYLLA_AGENT_TYPE nor {LEGACY_ROLE_ENV} is set; no role is ever assumed"
            )
        })?
        .into_string()
        .map_err(|_| anyhow::anyhow!("{selector} is not valid Unicode"))?;
    if role.is_empty() {
        bail!("{selector} is empty");
    }
    let installed = read_stamp(&root)?;
    if let Some(stamp) = &installed
        && let Some(board) = &stamp.board
    {
        return board_hook_context(&root, selector, &role, stamp, board);
    }
    let doc = valid(&root)?;
    if !doc.roles.contains(&role) {
        bail!(
            "{selector}={role:?} is not a role {DOCUMENT} declares ({})",
            doc.roles.join(", ")
        );
    }
    let stamp = read_stamp(&root)?.with_context(|| {
        format!("no install: run `cargo xtask constitution install` ({STAMP} is missing)")
    })?;
    if stamp.document_digest != doc.digest {
        bail!("the install is older than {DOCUMENT}: run `cargo xtask constitution install`");
    }
    let exe = std::env::current_exe().context("finding the hook binary")?;
    let mine = sha256(&fs::read(&exe).with_context(|| format!("reading {}", exe.display()))?);
    if mine != stamp.hook_digest {
        bail!(
            "the hook binary {} is not the one the install stamped",
            exe.display()
        );
    }
    for (rel, want) in &stamp.files {
        let got = fs::read(root.join(rel)).map(|b| sha256(&b)).ok();
        if got.as_deref() != Some(want.as_str()) {
            bail!(
                "{rel} is missing or was changed since the install: run `cargo xtask constitution install`"
            );
        }
    }
    agents_current(&root, &doc, PLAIN_INSTALL)?;
    let rel = format!("{ROLES_DIR}/{role}.md");
    if !stamp.files.contains_key(&rel) {
        return Ok(role_context(&role, None));
    }
    // Within the hook cap: the install refused any role whose context is over it, and the stamp
    // just proved this one is the file the install wrote.
    let text = fs::read_to_string(root.join(&rel)).with_context(|| format!("reading {rel}"))?;
    Ok(role_context(&role, Some(&text)))
}

fn board_hook_context(
    root: &Path,
    selector: &str,
    role: &str,
    stamp: &Stamp,
    board: &BoardStamp,
) -> Result<String> {
    let mut reader = board
        .transport
        .connect()
        .context("current board read failed")?;
    let prepared =
        board_pipeline::prepare(&mut reader, &board.source, &board.approval).map_err(|e| {
            anyhow::anyhow!("current board source/approval drift or read failure: {e:?}")
        })?;
    if prepared.metadata() != board.metadata || prepared.document.digest != stamp.document_digest {
        bail!(
            "source/approval drift: installed board pins or metadata differ from current authorized reads"
        );
    }
    let expected: BTreeMap<_, _> = prepared
        .files()
        .iter()
        .map(|(p, b)| (p.clone(), sha256(b)))
        .collect();
    if expected != stamp.files {
        bail!("artifact membership or hashes differ from required board generation");
    }
    if !prepared.document.roles.iter().any(|r| r == role) {
        bail!("{selector}={role:?} is not a role the board declares");
    }
    verify_generation(root, prepared.files(), &stamp.hook_digest)?;
    let exe = std::env::current_exe()?;
    if sha256(&fs::read(exe)?) != stamp.hook_digest {
        bail!("hook binary is not the stamped binary");
    }
    prepared.revalidate(&mut reader).map_err(|e| {
        anyhow::anyhow!("current board source/approval drift or read failure: {e:?}")
    })?;
    verify_generation(root, prepared.files(), &stamp.hook_digest)?;
    agents_current(root, &prepared.document, BOARD_INSTALL)?;
    let notice = board.transport.notice.as_deref();
    let over = over_budget_with_notice(&prepared.document, notice);
    if !over.is_empty() {
        bail!("board hook refused:\n  {}", over.join("\n  "));
    }
    let rel = format!("{ROLES_DIR}/{role}.md");
    let text = prepared
        .files()
        .get(&rel)
        .map(|b| std::str::from_utf8(b))
        .transpose()?;
    Ok(role_context_with_notice(role, text, notice))
}

fn role_context_with_notice(role: &str, role_file: Option<&str>, notice: Option<&str>) -> String {
    let mut context = role_context(role, role_file);
    if let Some(notice) = notice {
        context.push_str("\n\n");
        context.push_str(notice);
    }
    context
}

/// What the hook sends for `role`: a header, then its role file when it has one. The budget
/// measures this same text, since Claude Code's cap applies to everything the hook sends.
fn role_context(role: &str, role_file: Option<&str>) -> String {
    match role_file {
        None => format!(
            "Role {role}: the shared rules in {AGENTS_FILE} are this role's whole constitution."
        ),
        Some(text) => format!(
            "Role {role}: its constitution follows; the shared rules are in {AGENTS_FILE}.\n\n{text}"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str) -> Rule {
        Rule {
            id: id.into(),
            title: format!("T {id}"),
            body: format!("B {id}"),
            source: "test".into(),
        }
    }

    fn doc() -> Document {
        let mut d = Document {
            format: hylla_agent_launch::constitution::FORMAT,
            digest: String::new(),
            budget: Budget {
                max_tokens: 70_000,
                max_window_share: 0.15,
                compact_window: 200_000,
                hook_char_cap: 10_000,
                skill_description_cap: 1_536,
            },
            roles: vec!["orch".into(), "builder".into()],
            constitutions: vec![
                Constitution {
                    id: "shared".into(),
                    title: "S".into(),
                    shared: true,
                    roles: vec![],
                    index: "I".into(),
                    rules: vec![rule("s-a")],
                },
                Constitution {
                    id: "orch".into(),
                    title: "O".into(),
                    shared: false,
                    roles: vec!["orch".into()],
                    index: "I".into(),
                    rules: vec![rule("o-a")],
                },
            ],
            skills: vec![Skill {
                name: "build".into(),
                title: "B".into(),
                trigger: "Use it.".into(),
                disable_model_invocation: false,
                index: "I".into(),
                requires: vec!["shared".into()],
                roles: vec![],
                rules: vec![rule("b-a")],
            }],
        };
        d.digest = content_digest(&d).unwrap();
        d
    }

    #[test]
    fn a_sealed_document_has_no_defect() {
        assert_eq!(defects(&doc()).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn shared_rule_references_require_identical_bytes_and_distinct_artifacts() {
        let mut d = doc();
        d.skills[0].rules[0] = d.constitutions[0].rules[0].clone();
        d.digest = content_digest(&d).unwrap();
        assert!(
            defects(&d)
                .unwrap()
                .iter()
                .any(|m| m.contains("used twice"))
        );
        assert!(document_defects(&d, true).unwrap().is_empty());
        let mut repeated = d.clone();
        let duplicate = repeated.skills[0].rules[0].clone();
        repeated.skills[0].rules.push(duplicate);
        repeated.digest = content_digest(&repeated).unwrap();
        assert!(
            document_defects(&repeated, true)
                .unwrap()
                .iter()
                .any(|m| m.contains("used twice"))
        );
        for field in ["title", "body", "source"] {
            let mut changed = d.clone();
            let rule = &mut changed.skills[0].rules[0];
            match field {
                "title" => rule.title.push('!'),
                "body" => rule.body.push('!'),
                "source" => rule.source.push('!'),
                _ => unreachable!(),
            }
            changed.digest = content_digest(&changed).unwrap();
            assert!(
                document_defects(&changed, true)
                    .unwrap()
                    .iter()
                    .any(|m| m.contains("used twice")),
                "accepted changed {field}"
            );
        }
    }

    #[test]
    fn absent_and_false_invocation_flags_preserve_serialized_bytes_and_digest() {
        let legacy = r#"{"name":"build","title":"B","trigger":"Use it.","index":"I","requires":["shared"],"rules":[{"id":"b-a","title":"T b-a","body":"B b-a","source":"test"}]}"#;
        let absent: Skill = serde_json::from_str(legacy).unwrap();
        assert!(!absent.disable_model_invocation);
        assert_eq!(serde_json::to_string(&absent).unwrap(), legacy);
        let explicit = legacy.replacen(
            "\"index\":",
            "\"disable_model_invocation\":false,\"index\":",
            1,
        );
        let explicit: Skill = serde_json::from_str(&explicit).unwrap();
        assert_eq!(serde_json::to_string(&explicit).unwrap(), legacy);
        let mut d = doc();
        let digest = d.digest.clone();
        d.skills[0] = absent;
        assert_eq!(content_digest(&d).unwrap(), digest);
        d.skills[0] = explicit;
        assert_eq!(content_digest(&d).unwrap(), digest);
        assert_eq!(
            skill_md(&d.skills[0]),
            "---\nname: build\ndescription: Use it.\n---\n\n# B\n\nI\n\nRequires: shared.\n\n## T b-a (rule b-a)\n\nB b-a\n"
        );
        d.skills[0].disable_model_invocation = true;
        assert_ne!(content_digest(&d).unwrap(), digest);
        assert!(skill_md(&d.skills[0]).starts_with(
            "---\nname: build\ndescription: Use it.\ndisable-model-invocation: true\n---\n"
        ));
    }

    #[test]
    fn the_digest_covers_every_rule_body() {
        let mut d = doc();
        d.skills[0].rules[0].body.push('!');
        assert!(defects(&d).unwrap().iter().any(|m| m.contains("digest")));
    }

    /// One change that should make a valid document invalid.
    type Change = Box<dyn Fn(&mut Document)>;

    #[test]
    fn each_structural_defect_is_named() {
        let cases: Vec<(&str, Change)> = vec![
            ("format", Box::new(|d| d.format = 2)),
            (
                "exactly one constitution must be shared",
                Box::new(|d| d.constitutions[1].shared = true),
            ),
            (
                "names roles",
                Box::new(|d| d.constitutions[0].roles = vec!["orch".into()]),
            ),
            (
                "neither shared nor",
                Box::new(|d| d.constitutions[1].roles.clear()),
            ),
            (
                "undeclared role",
                Box::new(|d| d.constitutions[1].roles = vec!["ghost".into()]),
            ),
            (
                "used twice",
                Box::new(|d| d.skills[0].rules[0].id = "s-a".into()),
            ),
            ("holds no rule", Box::new(|d| d.skills[0].rules.clear())),
            (
                "requires itself",
                Box::new(|d| d.skills[0].requires = vec!["build".into()]),
            ),
            (
                "names nothing",
                Box::new(|d| d.skills[0].requires = vec!["ghost".into()]),
            ),
            ("plain slug", Box::new(|d| d.roles[1] = "Builder".into())),
            (
                "spans lines",
                Box::new(|d| d.skills[0].trigger = "a\nb".into()),
            ),
            (
                "over the listing",
                Box::new(|d| d.budget.skill_description_cap = 3),
            ),
            ("listed twice", Box::new(|d| d.roles.push("orch".into()))),
            ("(0, 1]", Box::new(|d| d.budget.max_window_share = 1.5)),
            ("above zero", Box::new(|d| d.budget.hook_char_cap = 0)),
            ("above zero", Box::new(|d| d.budget.max_tokens = 0)),
            ("above zero", Box::new(|d| d.budget.compact_window = 0)),
            (
                "above zero",
                Box::new(|d| d.budget.skill_description_cap = 0),
            ),
            ("(0, 1]", Box::new(|d| d.budget.max_window_share = 0.0)),
            (
                "empty title, body or source",
                Box::new(|d| d.constitutions[0].rules[0].title = String::new()),
            ),
            (
                "empty title, body or source",
                Box::new(|d| d.constitutions[0].rules[0].body = " ".into()),
            ),
            (
                "empty title or index",
                Box::new(|d| d.constitutions[1].title = String::new()),
            ),
            (
                "empty title or index",
                Box::new(|d| d.constitutions[1].index = " ".into()),
            ),
            (
                "empty title, index or trigger",
                Box::new(|d| d.skills[0].title = String::new()),
            ),
            (
                "empty title, index or trigger",
                Box::new(|d| d.skills[0].index = " ".into()),
            ),
            (
                "empty title, index or trigger",
                Box::new(|d| d.skills[0].trigger = " ".into()),
            ),
            (
                "empty title, body or source",
                Box::new(|d| d.constitutions[0].rules[0].source = " ".into()),
            ),
        ];
        for (needle, change) in cases {
            let mut d = doc();
            change(&mut d);
            d.digest = content_digest(&d).unwrap();
            let found = defects(&d).unwrap();
            assert!(
                found.iter().any(|m| m.contains(needle)),
                "{needle}: {found:?}"
            );
        }
    }

    #[test]
    fn a_trigger_exactly_at_the_listing_cap_is_admitted() {
        let mut d = doc();
        d.budget.skill_description_cap = d.skills[0].trigger.chars().count();
        d.digest = content_digest(&d).unwrap();
        assert_eq!(defects(&d).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_role_costs_exactly_its_shared_role_and_listing_characters() {
        let d = doc();
        let listing = "build".len() + "Use it.".len() + 4;
        let shared = shared_md_light(&d).chars().count();
        let file = role_md(&d, "orch").unwrap();
        let orch = role_context("orch", Some(&file)).chars().count();
        let builder = role_context("builder", None).chars().count();
        let c = costs(&d);
        let get = |r: &str| c.iter().find(|c| c.role == r).unwrap();
        assert_eq!(get("orch").tokens, tokens_estimate(shared + orch + listing));
        assert_eq!(
            get("builder").tokens,
            tokens_estimate(shared + builder + listing)
        );
        assert_eq!(get("orch").role_chars, file.chars().count());
        assert_eq!(get("orch").context_chars, orch);
        assert_eq!(get("builder").context_chars, builder);
    }

    #[test]
    fn notice_costs_match_independent_character_and_token_totals() {
        let mut d = doc();
        d.budget.hook_char_cap = 200;
        // These literal totals keep the oracle independent of the cost arithmetic:
        // shared 24, listing 16, orch context 112, builder context 83.
        // The notice has two characters, plus two separator newlines.
        assert_eq!(shared_md_light(&d), "# S\n\nI\n\n## T s-a\n\nB s-a\n");
        assert_eq!(
            costs_with_notice(&d, Some("鷺é")),
            vec![
                RoleCost {
                    role: "orch".into(),
                    role_chars: 35,
                    context_chars: 112,
                    hook_char_margin: 88,
                    tokens: 38,
                },
                RoleCost {
                    role: "builder".into(),
                    role_chars: 0,
                    context_chars: 83,
                    hook_char_margin: 117,
                    tokens: 31,
                },
            ]
        );
        // Removing the 16-character listing removes exactly four estimated tokens.
        d.skills.clear();
        let without_listing = costs_with_notice(&d, Some("鷺é"));
        assert_eq!(without_listing[0].tokens, 34);
        assert_eq!(without_listing[1].tokens, 27);
        d.budget.hook_char_cap = 111;
        let margins = costs_with_notice(&d, Some("鷺é"));
        assert_eq!(margins[0].hook_char_margin, -1);
        assert_eq!(margins[1].hook_char_margin, 28);
    }

    #[test]
    fn notice_token_budget_admits_exact_cap_and_names_one_token_over() {
        let mut d = doc();
        d.budget.max_tokens = 38;
        assert!(over_budget_with_notice(&d, Some("鷺é")).is_empty());
        d.budget.max_tokens = 37;
        assert_eq!(
            over_budget_with_notice(&d, Some("鷺é")),
            vec![
                "role \"orch\" starts at ~38 tokens, over its budget of 37 (the lower of 37 and 0.15 of 200000)"
            ]
        );
    }

    #[test]
    fn cost_report_uses_renderer_costs_and_declared_caps() {
        let mut d = doc();
        d.budget.hook_char_cap = 12345;
        let report = cost_report(&d);
        assert_eq!(report.roles, costs(&d));
        assert_eq!(report.budget, d.budget);
        assert_eq!(report.token_cap, token_cap(&d.budget));
        for role in &report.roles {
            assert_eq!(role.hook_char_margin, 12345 - role.context_chars as i128);
        }
        let wire = serde_json::to_value(&report).unwrap();
        assert_eq!(wire["budget"]["hook_char_cap"], 12345);
        assert_eq!(wire["roles"].as_array().unwrap().len(), d.roles.len());
    }

    /// The budget's every edge: a role exactly at a cap fits, one token or character more does not.
    #[test]
    fn the_budget_admits_a_role_exactly_at_each_cap_and_refuses_one_over() {
        let base = doc();
        let tokens = costs(&base).iter().map(|c| c.tokens).max().unwrap();
        let chars = role_context("orch", role_md(&base, "orch").as_deref())
            .chars()
            .count();
        let over = |change: &dyn Fn(&mut Document)| {
            let mut d = base.clone();
            change(&mut d);
            over_budget(&d)
        };
        assert!(over(&|d| d.budget.max_tokens = tokens).is_empty());
        assert!(over(&|d| d.budget.max_tokens = tokens - 1)[0].contains("over its budget"));
        // The window share binds: half of twice the cost is the cost.
        let share = |window: u64| {
            move |d: &mut Document| {
                d.budget.max_tokens = u64::MAX;
                d.budget.max_window_share = 0.5;
                d.budget.compact_window = window;
            }
        };
        assert!(over(&share(2 * tokens)).is_empty());
        assert!(over(&share(2 * tokens - 2))[0].contains("over its budget"));
        assert!(over(&|d| d.budget.hook_char_cap = chars).is_empty());
        let hook = over(&|d| d.budget.hook_char_cap = chars - 1);
        assert!(
            hook.len() == 1 && hook[0].contains("over the hook cap"),
            "{hook:?}"
        );
    }

    /// The hook sends a header line before the role file, and Claude Code caps what it sends: a
    /// cap that fits the role file alone does not fit what arrives.
    #[test]
    fn the_hook_cap_counts_the_header_the_hook_sends_with_the_role_file() {
        let mut d = doc();
        d.budget.hook_char_cap = role_md(&d, "orch").unwrap().chars().count();
        let over = over_budget(&d);
        assert!(
            over.iter()
                .any(|o| o.contains("\"orch\"") && o.contains("over the hook cap")),
            "{over:?}"
        );
    }

    #[test]
    fn a_stamp_that_cannot_be_read_is_an_error_never_no_install() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            read_stamp(dir.path()).unwrap().is_none(),
            "absent is no install"
        );
        fs::create_dir_all(dir.path().join(STAMP)).unwrap();
        assert!(
            read_stamp(dir.path()).is_err(),
            "a stamp path that is a folder is not 'no install'"
        );
    }

    #[test]
    fn a_removal_of_a_missing_file_is_done_and_other_failures_are_errors() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("gone.md");
        remove_if_present(&gone).unwrap();
        fs::write(&gone, "x").unwrap();
        remove_if_present(&gone).unwrap();
        assert!(!gone.exists());
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        assert!(
            remove_if_present(&folder).is_err(),
            "a removal that fails for another reason is not done"
        );
        assert!(folder.is_dir());
    }

    #[test]
    fn a_pending_record_that_cannot_be_read_is_an_error_never_no_pending() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_pending(dir.path()).unwrap().is_none());
        fs::create_dir_all(dir.path().join(PENDING).parent().unwrap()).unwrap();
        // The second is a set of paths with no digests, a shape no release wrote. The third has
        // no copies: the older shape, which cannot say which copies it wrote.
        for record in [
            r#"{"files":{},"copies":[],"extra":1}"#,
            r#"{"files":[".claude/skills/build/SKILL.md"],"copies":[]}"#,
            r#"{"files":{".claude/skills/build/SKILL.md":[]}}"#,
        ] {
            fs::write(dir.path().join(PENDING), record).unwrap();
            let error = format!("{:#}", read_pending(dir.path()).unwrap_err());
            assert!(error.contains(PENDING), "{record}: {error}");
        }
    }

    #[test]
    fn a_leftover_copy_loses_nothing_only_when_it_starts_what_is_written() {
        assert!(is_start_of(b"", b""), "empty, nothing written");
        assert!(is_start_of(b"", b"abc"), "empty");
        assert!(is_start_of(b"ab", b"abc"), "cut off");
        assert!(is_start_of(b"abc", b"abc"), "equal");
        assert!(!is_start_of(b"abcd", b"abc"), "longer");
        assert!(!is_start_of(b"abd", b"abc"), "differs at the last byte");
        assert!(!is_start_of(b"x", b""), "bytes where nothing is written");
    }

    /// The record is the ownership; the prefix only shows nothing unknown is lost.
    #[test]
    fn a_copy_is_replaceable_only_when_the_record_names_it_and_it_starts_the_plan() {
        let file = |b: &[u8]| Found::File(b.to_vec());
        let fault = |f| CopyAt::Refused(Refusal::Copy("c".into(), f));
        let planned = Some(&b"abc"[..]);
        assert_eq!(copy_at("c", &Found::Absent, None, planned), CopyAt::Nothing);
        assert_eq!(
            copy_at("c", &file(b""), None, planned),
            fault(CopyFault::NoRecord)
        );
        assert_eq!(
            copy_at("c", &file(b"ab"), Some(false), planned),
            fault(CopyFault::NotNamed)
        );
        assert_eq!(
            copy_at("c", &file(b"ab"), Some(true), planned),
            CopyAt::Replaceable
        );
        assert_eq!(
            copy_at("c", &file(b"x"), Some(true), planned),
            fault(CopyFault::NotPrefix)
        );
        for named in [None, Some(true)] {
            assert_eq!(
                copy_at("c", &Found::Link(PathBuf::from("c")), named, planned),
                fault(CopyFault::Link)
            );
        }
        let refusal = Refusal::Copy("c".into(), CopyFault::NoRecord).to_string();
        assert!(
            refusal.ends_with("\n  A person may remove it and run the install again."),
            "{refusal}"
        );
    }

    #[test]
    fn a_stamped_path_with_unknown_bytes_is_changed_and_a_recorded_only_one_is_refused() {
        let known = BTreeSet::from([sha256(b"a")]);
        let file = |b: &[u8]| Found::File(b.to_vec());
        assert_eq!(
            target_at("p", &file(b"a"), &known, true, false),
            TargetAt::Free
        );
        assert_eq!(
            target_at("p", &file(b"x"), &known, true, true),
            TargetAt::Changed
        );
        assert_eq!(
            target_at("p", &file(b"x"), &known, false, true),
            TargetAt::Refused(Refusal::Unknown("p".into()))
        );
        assert_eq!(
            target_at("p", &file(b"a"), &known, false, false),
            TargetAt::Refused(Refusal::NotWritten("p".into()))
        );
        assert_eq!(
            target_at("p", &Found::Link(PathBuf::from("p")), &known, true, false),
            TargetAt::Refused(Refusal::Link("p".into()))
        );
    }

    #[test]
    fn only_copies_an_install_writes_through_are_trusted_from_a_record() {
        for good in [
            AGENTS_TMP,
            ".claude/constitution/stamp.tmp-install",
            ".claude/constitution/install-pending.tmp-install",
            ".claude/constitution/bin/constitution-hook.tmp-install",
            ".claude/constitution/roles/orch.tmp-install",
            ".claude/skills/build/SKILL.tmp-install",
            ".claude/constitution/shared.tmp-install",
        ] {
            assert!(copy_path(good), "{good}");
        }
        for bad in [
            AGENTS_FILE,
            ".claude/constitution/roles/orch.md",
            "../x.tmp-install",
            ".claude/skills/build/other.tmp-install",
            ".claude/settings.tmp-install",
        ] {
            assert!(!copy_path(bad), "{bad}");
        }
    }

    #[test]
    fn obsolete_file_created_after_acceptance_survives_copy_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("obsolete.md");
        let copy = path.with_extension("tmp-install");
        fs::write(&copy, b"").unwrap();
        let accepted = found(dir.path(), "obsolete.md").unwrap();
        assert_eq!(accepted, Found::Absent);
        fs::write(&path, b"late arrival").unwrap();
        remove_obsolete(&path, &accepted, Some(copy.clone())).unwrap();
        assert_eq!(fs::read(path).unwrap(), b"late arrival");
        assert!(!copy.exists());
    }

    #[test]
    fn a_write_refuses_a_file_already_at_its_copy_and_leaves_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        let tmp = dir.path().join("a.tmp-install");
        fs::write(&tmp, "someone's bytes").unwrap();
        assert!(write_file_through(&path, &tmp, b"new", false).is_err());
        assert_eq!(fs::read(&tmp).unwrap(), b"someone's bytes");
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_write_refuses_a_link_at_its_copy_and_follows_none() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside.txt");
        fs::write(&outside, "kept").unwrap();
        let path = dir.path().join("a.md");
        let tmp = dir.path().join("a.tmp-install");
        std::os::unix::fs::symlink(&outside, &tmp).unwrap();
        assert!(write_file_through(&path, &tmp, b"new", false).is_err());
        assert!(fs::symlink_metadata(&tmp).unwrap().file_type().is_symlink());
        assert_eq!(fs::read(&outside).unwrap(), b"kept");
        assert!(!path.exists());
        // A link to nothing is refused too, and makes no file where it points.
        fs::remove_file(&outside).unwrap();
        assert!(write_file_through(&path, &tmp, b"new", false).is_err());
        assert!(fs::symlink_metadata(&tmp).unwrap().file_type().is_symlink());
        assert!(!outside.exists());
    }

    #[test]
    fn a_failed_write_removes_the_copy_it_made() {
        let dir = tempfile::tempdir().unwrap();
        // A folder that holds a file cannot be replaced by a file, so the move fails.
        let path = dir.path().join("a.md");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("inside"), "x").unwrap();
        let tmp = dir.path().join("a.tmp-install");
        assert!(write_file_through(&path, &tmp, b"new", false).is_err());
        assert!(fs::symlink_metadata(&tmp).is_err(), "the copy is gone");
        assert!(path.join("inside").is_file());
    }

    #[test]
    fn slugs_admit_only_lowercase_digits_and_inner_dashes() {
        for good in ["a", "build", "orch-git", "x1"] {
            assert!(is_slug(good), "{good}");
        }
        for bad in ["", "-a", "A", "a_b", "../x", "a/b", "a.b", "é"] {
            assert!(!is_slug(bad), "{bad}");
        }
    }

    #[test]
    fn a_role_file_holds_only_that_roles_constitutions() {
        let d = doc();
        let orch = role_md(&d, "orch").unwrap();
        assert!(orch.contains("o-a") && !orch.contains("s-a"));
        assert_eq!(role_md(&d, "builder"), None);
        let shared = shared_md_light(&d);
        assert!(
            shared.contains("T s-a") && !shared.contains("o-a"),
            "{shared}"
        );
        assert!(
            !shared.contains("(rule ") && !shared.contains("Source:"),
            "{shared}"
        );
    }

    #[test]
    fn a_skill_file_opens_with_its_listing_frontmatter() {
        let md = skill_md(&doc().skills[0]);
        assert!(
            md.starts_with("---\nname: build\ndescription: Use it.\n---\n"),
            "{md}"
        );
        assert!(
            md.contains("Requires: shared.") && md.contains("(rule b-a)"),
            "{md}"
        );
        assert!(!md.contains("Source:"), "{md}");
    }

    #[test]
    fn the_cost_of_a_role_counts_shared_role_and_listing() {
        let d = doc();
        let c = costs(&d);
        let orch = c.iter().find(|c| c.role == "orch").unwrap();
        let builder = c.iter().find(|c| c.role == "builder").unwrap();
        assert!(orch.tokens > builder.tokens && builder.tokens > 0);
        assert_eq!(builder.role_chars, 0);
        assert_eq!(tokens_estimate(0), 0);
        assert_eq!(tokens_estimate(1), 1);
        assert_eq!(tokens_estimate(8), 2);
    }

    #[test]
    fn only_paths_an_install_writes_are_trusted_from_a_stamp() {
        for good in [
            LEGACY_SHARED_FILE,
            ".claude/constitution/roles/orch.md",
            ".claude/skills/build/SKILL.md",
        ] {
            assert!(installable(good), "{good}");
        }
        for bad in [
            "../outside.md",
            ".claude/skills/../../x/SKILL.md",
            ".claude/constitution/roles/../shared.md",
            ".claude/skills/build/other.md",
            ".claude/settings.json",
            STAMP,
            PENDING,
            HOOK_BIN,
            AGENTS_FILE,
            AGENTS_TMP,
        ] {
            assert!(!installable(bad), "{bad}");
        }
    }

    #[test]
    fn parse_admits_only_the_four_verbs_and_root() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(parse(&s(&["check"])).is_ok());
        assert_eq!(
            parse(&s(&["install", "--root", "/r"])).unwrap().1,
            Some(PathBuf::from("/r"))
        );
        assert!(parse(&s(&[])).is_err());
        assert!(parse(&s(&["delete"])).is_err());
        assert!(
            parse(&s(&["hook", "--root", "/r"])).is_err(),
            "the hook's root is the session's"
        );
        assert!(parse(&s(&["check", "--force"])).is_err());
    }
}
