//! `cargo xtask constitution <check|seal|install|hook> [--root <dir>]`: the contributor
//! constitutions and skills from one tracked document, `constitutions/hylla.json`, into the files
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
//!   hook, and a stamp of every digest. While it writes, a pending record names what it owns, so
//!   a cut-off install can be run again and finished.
//! - `hook` is the SessionStart hook: it gives the session the role file `XTASK_ROLE` names, or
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
use std::fs;
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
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
/// so the next install knows what it may replace or remove.
const PENDING: &str = ".claude/constitution/install-pending.json";
const HOOK_BIN: &str = ".claude/constitution/bin/constitution-hook";
/// The variable naming the session's role, set in the launch line. Never under the product's
/// prefix: every process the session starts inherits it, and the product reads that prefix as
/// configuration.
const ROLE_ENV: &str = "XTASK_ROLE";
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

/// What an install in progress owns: every checkout-relative path the stamp before it named and
/// every path it writes. It is written before the old stamp goes and removed after the new stamp
/// is written.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Pending {
    files: BTreeSet<String>,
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
    let path = root.join(STAMP);
    match fs::read_to_string(&path) {
        Ok(text) => Ok(Some(
            serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Refuses a stamp or pending record that names a path no install writes: it is not trusted to
/// say what to remove.
fn trusted<'a>(record: &str, mut paths: impl Iterator<Item = &'a String>) -> Result<()> {
    if let Some(odd) = paths.find(|p| !installable(p)) {
        bail!(
            "{record} names {odd:?}, which no install writes; nothing written. Remove it by hand only after checking it"
        );
    }
    Ok(())
}

/// The record a cut-off install left, or None when no install was cut off. A record that cannot
/// be read is an error, never "no pending".
fn read_pending(root: &Path) -> Result<Option<Pending>> {
    let path = root.join(PENDING);
    match fs::read_to_string(&path) {
        Ok(text) => Ok(Some(
            serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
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

/// The temporary copy `write_file` makes beside `path`.
fn tmp_beside(path: &Path) -> PathBuf {
    path.with_extension("tmp-install")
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
    let old = read_stamp(root)?;
    let pending = read_pending(root)?;
    let stamped = old.iter().flat_map(|s| s.files.keys());
    let unfinished = pending.iter().flat_map(|p| p.files.iter());
    trusted(STAMP, stamped.clone())?;
    trusted(PENDING, unfinished.clone())?;
    // A cut-off install owned what its pending record names, as well as what the stamp names.
    let owned: BTreeSet<&str> = stamped.chain(unfinished).map(String::as_str).collect();
    let removals: Vec<&str> = owned
        .iter()
        .copied()
        .filter(|p| !files.contains_key(*p))
        .collect();
    let exe = std::env::current_exe().context("finding this binary")?;
    let exe_bytes = fs::read(&exe).with_context(|| format!("reading {}", exe.display()))?;

    // AGENTS.md is not in this list: git tracks it on purpose, and the install writes only its
    // marked lines.
    let mut refusals = Vec::new();
    for rel in files
        .keys()
        .map(String::as_str)
        .chain([STAMP, PENDING, HOOK_BIN])
    {
        let target = root.join(rel);
        if !ignored(root, rel)? {
            refusals.push(format!(
                "{rel} is not ignored by git: generated rules never enter the tree"
            ));
        }
        let ours = owned.contains(rel) || [STAMP, PENDING, HOOK_BIN].contains(&rel);
        if target.exists() && !ours {
            refusals.push(format!(
                "{rel} exists and the last install did not write it"
            ));
        }
    }
    if !refusals.is_empty() {
        bail!(
            "constitution install refused; nothing written:\n  {}",
            refusals.join("\n  ")
        );
    }

    let targets: BTreeSet<&str> = files
        .keys()
        .map(String::as_str)
        .chain(removals.iter().copied())
        .chain([STAMP, PENDING, HOOK_BIN, AGENTS_FILE])
        .collect();
    let before = target_state(root, &targets)?;
    // AGENTS.md is read from the snapshot the acceptance check compares against.
    let agents_old = match before.get(AGENTS_FILE) {
        Some(Some(bytes)) => String::from_utf8(bytes.clone()).map_err(|_| {
            anyhow::anyhow!(
                "constitution install refused; nothing written:\n  {AGENTS_FILE} is not UTF-8 text"
            )
        })?,
        _ => bail!(
            "constitution install refused; nothing written:\n  {AGENTS_FILE} is missing: the shared \
             rules go between its marker lines"
        ),
    };
    let agents_new = agents_section::splice(&agents_old, &shared_md_light(doc)).map_err(|why| {
        anyhow::anyhow!("constitution install refused; nothing written:\n  {AGENTS_FILE}: {why}")
    })?;
    let agents_changed = agents_new != agents_old;
    let origin = if board.is_some() {
        BOARD_INSTALL
    } else {
        PLAIN_INSTALL
    };
    println!("constitution install will write, in {}:", root.display());
    if let Some(p) = &pending {
        println!(
            "  finish the install that was cut off ({} files it owned)",
            p.files.len()
        );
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
    // A cut-off install leaves no usable stamp, only this record of what it owned, so the next
    // install may replace and remove those files.
    let record = Pending {
        files: owned
            .iter()
            .copied()
            .chain(files.keys().map(String::as_str))
            .map(str::to_owned)
            .collect(),
    };
    write_file(
        &root.join(PENDING),
        (serde_json::to_string_pretty(&record)? + "\n").as_bytes(),
    )?;
    if old.is_some() {
        fs::remove_file(root.join(STAMP)).context("invalidating prior stamp")?;
    }
    let mut stamp = Stamp {
        document_digest: doc.digest.clone(),
        files: BTreeMap::new(),
        hook_digest: sha256(&exe_bytes),
        board,
    };
    for (rel, bytes) in files {
        write_file(&root.join(rel), bytes)?;
        stamp.files.insert(rel.clone(), sha256(bytes));
    }
    // The stamp names what a later install may remove; AGENTS.md is never removed.
    if agents_changed {
        // The half-written copy lies in the ignored install folder: beside AGENTS.md it would be
        // an untracked file in the tree if the install were cut off.
        write_file_through(
            &root.join(AGENTS_FILE),
            &root.join(AGENTS_TMP),
            agents_new.as_bytes(),
        )?;
    } else {
        // A cut-off install can leave its copy behind; this install does not write over it.
        remove_if_present(&root.join(AGENTS_TMP))?;
    }
    for rel in &removals {
        let path = root.join(rel);
        remove_if_present(&path)?;
        remove_if_present(&tmp_beside(&path))?;
        if let Some(dir) = path
            .parent()
            .filter(|d| d.starts_with(root.join(SKILLS_DIR)))
        {
            // A skill folder the install made holds only its SKILL.md; anything else keeps it.
            let _ = fs::remove_dir(dir);
        }
    }
    write_file(&root.join(HOOK_BIN), &exe_bytes)?;
    set_executable(&root.join(HOOK_BIN))?;
    verify_generation(root, files, &stamp.hook_digest)?;
    agents_current(root, doc, origin)?;
    revalidate()?;
    verify_generation(root, files, &stamp.hook_digest)?;
    agents_current(root, doc, origin)?;
    write_file(
        &root.join(STAMP),
        (serde_json::to_string_pretty(&stamp)? + "\n").as_bytes(),
    )?;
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

fn target_state(
    root: &Path,
    targets: &BTreeSet<&str>,
) -> Result<BTreeMap<String, Option<Vec<u8>>>> {
    let mut state = BTreeMap::new();
    for rel in targets {
        let path = root.join(rel);
        let mut current = path.as_path();
        while current != root {
            match fs::symlink_metadata(current) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    bail!("symlink target refused: {}", current.display())
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).context("inspecting install target"),
            }
            current = current.parent().context("target outside root")?;
        }
        let bytes = match fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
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

fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    write_file_through(path, &tmp_beside(path), bytes)
}

/// Writes the bytes to the temporary path, then moves that file onto the target, so a reader
/// never sees half a file.
fn write_file_through(path: &Path, tmp: &Path, bytes: &[u8]) -> Result<()> {
    for dir in [path, tmp].map(|p| p.parent().context("a target has a parent")) {
        let dir = dir?;
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    fs::write(tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(tmp, path).with_context(|| format!("placing {}", path.display()))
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
    let (context, warning) = match hook_context() {
        Ok(text) => (text, None),
        Err(why) => (
            format!(
                "{NOT_LOADED} for this session: {why:#}. This session holds neither its role's rules \
                 nor proof that the shared rules are current. Tell the developer, and do no role duty \
                 until it is fixed."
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

fn hook_context() -> Result<String> {
    let root = std::env::var_os(PROJECT_ENV)
        .map(PathBuf::from)
        .with_context(|| format!("{PROJECT_ENV} is not set, so the project is unknown"))?;
    let role = std::env::var(ROLE_ENV)
        .ok()
        .filter(|r| !r.is_empty())
        .with_context(|| {
            format!("{ROLE_ENV} is not set in the launch line; no role is ever assumed")
        })?;
    let installed = read_stamp(&root)?;
    if let Some(stamp) = &installed
        && let Some(board) = &stamp.board
    {
        return board_hook_context(&root, &role, stamp, board);
    }
    let doc = valid(&root)?;
    if !doc.roles.contains(&role) {
        bail!(
            "{ROLE_ENV}={role:?} is not a role {DOCUMENT} declares ({})",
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
        bail!("{ROLE_ENV}={role:?} is not a role the board declares");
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
            source: "DL-1".into(),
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
        let legacy = r#"{"name":"build","title":"B","trigger":"Use it.","index":"I","requires":["shared"],"rules":[{"id":"b-a","title":"T b-a","body":"B b-a","source":"DL-1"}]}"#;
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
            "---\nname: build\ndescription: Use it.\n---\n\n# B\n\nI\n\nRequires: shared.\n\n## T b-a (rule b-a)\n\nB b-a\n\nSource: DL-1\n"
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
        // shared 24, listing 16, orch context 126, builder context 83.
        // The notice has two characters, plus two separator newlines.
        assert_eq!(shared_md_light(&d), "# S\n\nI\n\n## T s-a\n\nB s-a\n");
        assert_eq!(
            costs_with_notice(&d, Some("鷺é")),
            vec![
                RoleCost {
                    role: "orch".into(),
                    role_chars: 49,
                    context_chars: 126,
                    hook_char_margin: 74,
                    tokens: 42,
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
        assert_eq!(without_listing[0].tokens, 38);
        assert_eq!(without_listing[1].tokens, 27);
        d.budget.hook_char_cap = 125;
        let margins = costs_with_notice(&d, Some("鷺é"));
        assert_eq!(margins[0].hook_char_margin, -1);
        assert_eq!(margins[1].hook_char_margin, 42);
    }

    #[test]
    fn notice_token_budget_admits_exact_cap_and_names_one_token_over() {
        let mut d = doc();
        d.budget.max_tokens = 42;
        assert!(over_budget_with_notice(&d, Some("鷺é")).is_empty());
        d.budget.max_tokens = 41;
        assert_eq!(
            over_budget_with_notice(&d, Some("鷺é")),
            vec![
                "role \"orch\" starts at ~42 tokens, over its budget of 41 (the lower of 41 and 0.15 of 200000)"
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
        fs::write(dir.path().join(PENDING), r#"{"files":[],"extra":1}"#).unwrap();
        let error = format!("{:#}", read_pending(dir.path()).unwrap_err());
        assert!(error.contains(PENDING), "{error}");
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
