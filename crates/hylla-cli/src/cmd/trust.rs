//! `hylla trust {list,add,revoke}` + the CLI-side trust GATE (WAVE2 T3,
//! DL-1/DL-12).
//!
//! Two surfaces, one canonicalize rule:
//! - The `trust` subcommand is a thin `--json`-able CRUD shell over the T1
//!   [`SettingsDb`] trust API ([`SettingsDb::trust_list`]/`trust_set`/
//!   `trust_revoke`) so a human (or a scripting harness) can inspect + edit the
//!   persisted trust store the GDD/edit tools gate on.
//! - [`ensure_trusted`] is the gate a GDD/edit command entry calls BEFORE it
//!   dispatches: `fs::canonicalize`-first (DL-12 — collapses the symlink escape
//!   the lexical trust table cannot, see [`crate::cmd::trust::canonicalize_for_trust`])
//!   then [`SettingsDb::trust_check`]. An [`TrustDecision::Unknown`] repo with a
//!   real TTY prompts the VS-Code-style consent; a headless run (`--json` or no
//!   TTY) NEVER auto-trusts — it returns a machine-readable [`TrustRefusal`]
//!   (`trust_required`) the caller renders + exits nonzero on. `Denied` (or a
//!   `No` at the prompt) refuses and points at `hylla trust`.
//!
//! Why a [`TrustPrompter`] seam: `ensure_trusted` takes an optional prompter
//! (`None` = non-interactive → typed refusal). The one prompter,
//! [`TerminalPrompter`], is generic over its streams, so tests type the
//! person's answer into the real prompt and lock the persist vs no-persist
//! behaviors of `yes-always`/`once` without a TTY.

use std::io::{BufRead, Write};

use anyhow::Context;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_config::PathProvenance;
use hylla_settings::{SettingsDb, TrustDecision, TrustKind, TrustedPath};
use serde::Serialize;

use crate::cmd::common;

/// The `trust` subcommand tree.
#[derive(Debug, clap::Args)]
pub struct TrustArgs {
    /// Which trust action to run.
    #[command(subcommand)]
    pub action: TrustAction,
}

/// `hylla trust` actions — thin projections of the T1 trust API.
#[derive(Debug, clap::Subcommand)]
pub enum TrustAction {
    /// Lists every recorded trust decision (drained; `--limit` reports truncation).
    List {
        /// Cap the number of rows returned; omit to drain the full table.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Records a trust decision for a path (default: a trusted repo).
    Add {
        /// The path to record a decision for (canonicalized before storage).
        path: Utf8PathBuf,
        /// Store as a plain `dir` rather than a VCS `repo` (coverage-identical).
        #[arg(long)]
        dir: bool,
        /// Record a `denied` decision instead of `trusted` (carve a hole).
        #[arg(long)]
        deny: bool,
    },
    /// Removes the decision recorded for a path (matched on its canonical form).
    Revoke {
        /// The path whose decision to remove.
        path: Utf8PathBuf,
    },
    /// Clears crash-stale first-write reserves (sol r3 finding 1). Run ONLY when
    /// no GDD/serve process is live: it asserts no live holder exists, so it must
    /// never race one (the boot auto-reap was removed for exactly that reason).
    /// Non-durable stale pins unbind (re-TOFU-able); durable pins keep their
    /// binding.
    Repair,
}

/// One listed trust row, flattened to serializable primitives (the settings
/// [`TrustKind`]/[`TrustDecision`] enums carry no `serde` derive, so they are
/// mapped to their stable on-disk tokens here).
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct TrustEntry {
    /// Canonical-absolute stored path.
    pub path: String,
    /// `dir` | `repo`. Named `path_kind` (not `kind`) so it never collides with
    /// the outer [`crate::report::Report`] envelope's `kind` tag when a row is
    /// serialized under `--json` — one flat `kind` key per object (F1).
    pub path_kind: &'static str,
    /// `trusted` | `denied`.
    pub decision: &'static str,
    /// The artifact this root is bound to, or `null` when unbound (sol r4
    /// finding 2). Surfaced so a stale/mis-bound row is diagnosable via
    /// `hylla trust list` — the repair-op contract needs the binding visible.
    pub artifact_id: Option<String>,
    /// Count of in-flight first-write reservations pinning this root. `0` in
    /// steady state; `> 0` after a crash = a STALE reserve (`trust repair`
    /// clears non-durable ones). Exposed so operators can SEE the stale pin
    /// before repairing (sol r4 finding 2).
    pub reserve_refs: i64,
    /// `true` once any leg DURABLY wrote under this root — the permanent pin
    /// that survives release + repair. Exposed alongside `reserve_refs` so a
    /// durable pin is distinguishable from a stale in-flight ref (sol r4
    /// finding 2).
    pub bound_durable: bool,
    /// When the decision was recorded, as a Unix timestamp (seconds, UTC) —
    /// avoids pulling a date-format dep into the bin edge while staying
    /// machine-stable.
    pub decided_at_unix: i64,
}

/// `hylla trust`'s typed result, tagged by `action` so `--json` is
/// self-describing.
#[derive(Debug, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum TrustReport {
    /// `trust list` — the recorded decisions + whether an explicit limit
    /// truncated the drain (SPEC §1.1.22).
    List {
        /// The listed rows (deepest-prefix semantics are a query concern; this
        /// is the raw stored set, path-ordered).
        entries: Vec<TrustEntry>,
        /// True iff an explicit `--limit` cut the result short.
        truncated: bool,
    },
    /// `trust add` — the canonical path + decision actually persisted.
    Added {
        /// Canonical-absolute path the decision was stored under.
        path: String,
        /// `dir` | `repo`. MUST be `path_kind`, not `kind`: this variant is
        /// flattened into the internally-tagged [`crate::report::Report`]
        /// envelope (`tag = "kind"`), so a field literally named `kind` would
        /// emit a DUPLICATE `"kind"` JSON key under `--json` (F1). One tag wins.
        path_kind: &'static str,
        /// `trusted` | `denied`.
        decision: &'static str,
    },
    /// `trust revoke` — the canonical path + whether a row existed to remove.
    Revoked {
        /// Canonical-absolute path targeted.
        path: String,
        /// True iff a stored decision was removed.
        removed: bool,
    },
    /// `trust repair` — how many crash-stale reserve rows were cleared (`0` =
    /// nothing stale).
    Repaired {
        /// Count of `reserve_refs > 0` rows cleared.
        reaped: u64,
    },
}

/// A user's answer to the trust prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustChoice {
    /// Persist a trusted-repo decision, then proceed.
    YesAlways,
    /// Proceed for THIS process only — never touch the store.
    Once,
    /// Refuse.
    No,
}

/// The interactive-consent seam (A4/DL-12): `None` where no person can be
/// asked, [`TerminalPrompter`] where one can.
pub trait TrustPrompter {
    /// Asks the human whether they trust `path`. IO failure is a hard error
    /// (never silently coerced to a grant — fail-loud).
    fn prompt(&self, path: &str) -> anyhow::Result<TrustChoice>;
}

/// The production prompter: writes the question to `output` and reads one
/// answer line from `input`. Empty / any unrecognized answer = the safe
/// default `No`. Generic over its streams because the person at the terminal
/// is the boundary: a test types their answer, and everything on this side of
/// it is the code a terminal runs.
pub struct TerminalPrompter<R, W> {
    input: std::sync::Mutex<R>,
    output: std::sync::Mutex<W>,
}

/// The prompter over this process's terminal: STDERR for the question (stdout
/// stays clean for `--json`/protocol streams), STDIN for the answer.
pub type StdinPrompter = TerminalPrompter<std::io::StdinLock<'static>, std::io::Stderr>;

impl<R, W> TerminalPrompter<R, W> {
    /// A prompter asking on `output` and reading the answer from `input`.
    pub fn new(input: R, output: W) -> Self {
        Self {
            input: std::sync::Mutex::new(input),
            output: std::sync::Mutex::new(output),
        }
    }

    /// The streams back, for a caller that reads what was asked.
    pub fn into_parts(self) -> (R, W) {
        (
            self.input
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            self.output
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}

impl StdinPrompter {
    /// The prompter for this process's own terminal.
    pub fn stdio() -> Self {
        Self::new(std::io::stdin().lock(), std::io::stderr())
    }
}

impl<R: BufRead, W: Write> TrustPrompter for TerminalPrompter<R, W> {
    fn prompt(&self, path: &str) -> anyhow::Result<TrustChoice> {
        let mut out = self
            .output
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        write!(
            out,
            "Do you trust the authors of {path}? [y]es-always / [o]nce / [N]o: "
        )
        .context("write trust prompt")?;
        out.flush().context("flush trust prompt")?;
        let mut line = String::new();
        self.input
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .read_line(&mut line)
            .context("read trust answer")?;
        Ok(parse_choice(&line))
    }
}

/// Parses a raw answer line into a [`TrustChoice`]; anything but an explicit
/// yes/once is `No` (default-deny).
fn parse_choice(line: &str) -> TrustChoice {
    match line.trim().to_ascii_lowercase().as_str() {
        "y" | "yes" | "yes-always" => TrustChoice::YesAlways,
        "o" | "once" => TrustChoice::Once,
        _ => TrustChoice::No,
    }
}

/// The refusal a GDD/edit entry emits (machine-readable, exit-nonzero) when the
/// trust gate declines. Serializable so `--json` callers get a stable
/// `trust_required` / `trust_denied` envelope — NEVER an auto-trust.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct TrustRefusal {
    /// Stable reason tag: `trust_required` (no recorded consent, headless) or
    /// `trust_denied` (a stored `Denied`, or a `No` at the prompt).
    pub reason: &'static str,
    /// The canonicalized repo root that failed the gate.
    pub path: String,
    /// How to grant consent out-of-band.
    pub hint: String,
}

impl TrustRefusal {
    /// Unknown trust + no interactive channel: consent is required but cannot
    /// be asked for here.
    fn required(path: String) -> Self {
        Self {
            reason: "trust_required",
            hint: format!("run `hylla trust add {path}` to grant consent"),
            path,
        }
    }

    /// An explicit `Denied` (or a `No` at the prompt): refuse and point at the
    /// store.
    fn denied(path: String) -> Self {
        Self {
            reason: "trust_denied",
            hint: format!("`hylla trust add {path}` to override, or revoke the denial"),
            path,
        }
    }
}

/// Why a granted gate said yes — informational (the caller proceeds regardless).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustGrant {
    /// A stored ancestor already trusted the path.
    AlreadyTrusted,
    /// The human chose `yes-always`; a trusted-repo row was persisted.
    Persisted,
    /// The human chose `once`; nothing was stored (this process only).
    Once,
}

/// Outcome of [`ensure_trusted`]: proceed ([`TrustGrant`]) or refuse
/// ([`TrustRefusal`], exit-nonzero + machine-readable).
#[derive(Debug)]
pub enum TrustGateOutcome {
    /// Trust granted — dispatch the GDD/edit command.
    Granted(TrustGrant),
    /// Trust refused — render the refusal and exit nonzero. NEVER proceed.
    Refused(TrustRefusal),
}

/// The DL-12 trust gate: canonicalize `repo_root` (resolving symlinks + `..`,
/// closing the escape the lexical store cannot), then [`SettingsDb::trust_check`].
///
/// # Intended consumer (not dead code)
/// This is delivered SUBSTRATE, deliberately ahead of its first caller. It is
/// the gate a future CLI edit command (or any trust-gated local op) calls
/// BEFORE touching a repo; the GDD/edit surface currently lives MCP-side (gated
/// by its own trust check, T2) and the CLI has no `edit`/GDD subcommand yet, so
/// the only wired trust surface today is `hylla trust {list,add,revoke}`
/// ([`run`]). Keep this primitive: it is the exact gate that wiring will call,
/// and [`StdinPrompter`] is its production interactive channel.
///
/// `prompter = Some` iff the caller has a real interactive channel (a TTY AND
/// not `--json`); `None` forces the headless path where an `Unknown` becomes a
/// typed `trust_required` refusal rather than a prompt — a Hylla-spawned agent
/// can NEVER self-grant (fail-closed). `yes-always` persists a trusted-repo
/// row; `once` grants for this process WITHOUT a row; `No`/`Denied` refuse.
///
/// # Errors
/// Canonicalize IO failures (unresolvable / non-UTF-8 path), settings-store
/// failures, or a prompter IO failure — all fail LOUD; refusal is a value, not
/// an error, so it survives serialization.
pub async fn ensure_trusted(
    db: &SettingsDb,
    repo_root: &Utf8Path,
    prompter: Option<&dyn TrustPrompter>,
) -> anyhow::Result<TrustGateOutcome> {
    let canonical = canonicalize_for_trust(repo_root)?;
    let decision = db
        .trust_check(&canonical)
        .await
        .with_context(|| format!("trust_check {canonical}"))?;
    let outcome = match decision {
        TrustDecision::Trusted => TrustGateOutcome::Granted(TrustGrant::AlreadyTrusted),
        TrustDecision::Denied => TrustGateOutcome::Refused(TrustRefusal::denied(canonical.into())),
        TrustDecision::Unknown => match prompter {
            // Headless: consent required, cannot be asked — never auto-trust.
            None => TrustGateOutcome::Refused(TrustRefusal::required(canonical.into())),
            Some(p) => match p.prompt(canonical.as_str())? {
                TrustChoice::YesAlways => {
                    db.trust_set(&canonical, TrustKind::Repo, TrustDecision::Trusted)
                        .await
                        .with_context(|| format!("persist trust for {canonical}"))?;
                    TrustGateOutcome::Granted(TrustGrant::Persisted)
                }
                TrustChoice::Once => TrustGateOutcome::Granted(TrustGrant::Once),
                TrustChoice::No => {
                    TrustGateOutcome::Refused(TrustRefusal::denied(canonical.into()))
                }
            },
        },
    };
    Ok(outcome)
}

/// Canonicalizes `path` to its real on-disk form (resolving symlinks + `..`)
/// for the DL-12 trust check. A not-yet-existing leaf anchors on its existing
/// PARENT (whose symlinks — the escape vector — are still resolved) with the
/// final component re-attached. Any other IO failure, or a non-UTF-8 result, is
/// a LOUD error: an unresolvable path is never checked against its raw
/// (potentially symlinked) form.
pub fn canonicalize_for_trust(path: &Utf8Path) -> anyhow::Result<Utf8PathBuf> {
    let raw = path.as_std_path();
    let real = match std::fs::canonicalize(raw) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let parent = raw
                .parent()
                .with_context(|| format!("no parent to anchor the trust check on for {path}"))?;
            let file = raw
                .file_name()
                .with_context(|| format!("path has no final component: {path}"))?;
            std::fs::canonicalize(parent)
                .with_context(|| format!("canonicalize parent of {path}"))?
                .join(file)
        }
        Err(e) => return Err(anyhow::Error::new(e).context(format!("canonicalize {path}"))),
    };
    Utf8PathBuf::from_path_buf(real)
        .map_err(|bad| anyhow::anyhow!("canonical path is not valid UTF-8: {}", bad.display()))
}

/// On-disk `kind` token for a listed row.
fn kind_str(kind: TrustKind) -> &'static str {
    match kind {
        TrustKind::Dir => "dir",
        TrustKind::Repo => "repo",
    }
}

/// On-disk `decision` token for a listed row (`Unknown` never appears in a
/// stored row).
fn decision_str(decision: TrustDecision) -> &'static str {
    match decision {
        TrustDecision::Trusted => "trusted",
        TrustDecision::Denied => "denied",
        TrustDecision::Unknown => "unknown",
    }
}

/// Flattens a stored [`TrustedPath`] into the serializable [`TrustEntry`].
fn to_entry(tp: TrustedPath) -> TrustEntry {
    TrustEntry {
        path: tp.path.into_string(),
        path_kind: kind_str(tp.kind),
        decision: decision_str(tp.decision),
        artifact_id: tp.artifact_id,
        reserve_refs: tp.reserve_refs,
        bound_durable: tp.bound_durable,
        decided_at_unix: tp.decided_at.unix_timestamp(),
    }
}

/// Runs a `trust` action against the `settings.db` resolved from `config_path`.
pub async fn run(config_path: Option<&Utf8Path>, args: TrustArgs) -> anyhow::Result<TrustReport> {
    let dirs = common::resolve_dirs(config_path)?;
    let settings = &dirs.settings_db;
    // First run on a fresh (or `HYLLA_DATA_DIR`-overridden) data root: the
    // settings.db parent may not exist yet, and SQLite would otherwise surface a
    // raw, contextless "unable to open database file" (F3). Create the parent BEFORE opening so a
    // first-run `hylla trust` is clean; a creation failure is a LOUD typed error
    // with the path, never a swallowed default. The in-memory sentinel
    // ([`PathProvenance::Memory`]) has no on-disk parent to create.
    if settings.provenance != PathProvenance::Memory
        && let Some(parent) = settings.path.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create settings.db parent directory {parent}"))?;
    }
    let db = common::open_settings_at(&common::build_cascade(config_path)?, &settings.path).await?;
    dispatch(&db, args.action).await
}

/// Dispatches a parsed action against an already-open store (the testable
/// core — tests drive this with an in-memory `SettingsDb`).
async fn dispatch(db: &SettingsDb, action: TrustAction) -> anyhow::Result<TrustReport> {
    match action {
        TrustAction::List { limit } => {
            let listing = db.trust_list(limit).await.context("trust_list")?;
            Ok(TrustReport::List {
                entries: listing.items.into_iter().map(to_entry).collect(),
                truncated: listing.truncated,
            })
        }
        TrustAction::Add { path, dir, deny } => {
            let canonical = canonicalize_for_trust(&path)?;
            let kind = if dir { TrustKind::Dir } else { TrustKind::Repo };
            let decision = if deny {
                TrustDecision::Denied
            } else {
                TrustDecision::Trusted
            };
            db.trust_set(&canonical, kind, decision)
                .await
                .with_context(|| format!("trust_set {canonical}"))?;
            Ok(TrustReport::Added {
                path: canonical.into(),
                path_kind: kind_str(kind),
                decision: decision_str(decision),
            })
        }
        TrustAction::Revoke { path } => {
            // Revoke matches on the LIVE canonical form. If the on-disk symlink
            // topology shifted since the row was stored (so today's canonical
            // path differs from the stored one), the match simply misses and
            // `removed = false` is reported honestly — fail-SAFE: revoke never
            // deletes the wrong row, and a stale row is surfaced (not silently
            // dropped) via the truthful `removed` flag (F4).
            let canonical = canonicalize_for_trust(&path)?;
            let removed = db
                .trust_revoke(&canonical)
                .await
                .with_context(|| format!("trust_revoke {canonical}"))?;
            Ok(TrustReport::Revoked {
                path: canonical.into(),
                removed,
            })
        }
        TrustAction::Repair => {
            let reaped = db
                .trust_repair_stale_reserves()
                .await
                .context("trust_repair_stale_reserves")?;
            Ok(TrustReport::Repaired { reaped })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The production prompt with `answer` typed at it, as a person would.
    fn typed(answer: &'static str) -> TerminalPrompter<&'static [u8], Vec<u8>> {
        TerminalPrompter::new(answer.as_bytes(), Vec::new())
    }

    /// What the prompt wrote to the person: empty when it never asked.
    fn shown(prompter: TerminalPrompter<&'static [u8], Vec<u8>>) -> String {
        String::from_utf8(prompter.into_parts().1).expect("the prompt is utf-8")
    }

    /// The question names the path it asks about and reads the typed line; a
    /// line it does not recognise is the safe `No`.
    #[test]
    fn the_terminal_prompt_names_the_path_and_reads_the_typed_answer() {
        let mut seen = Vec::new();
        for (answer, want) in [
            ("yes\n", TrustChoice::YesAlways),
            ("o\n", TrustChoice::Once),
            ("sure\n", TrustChoice::No),
            ("", TrustChoice::No),
        ] {
            let prompter = typed(answer);
            let got = prompter.prompt("/repos/acme").expect("prompt");
            seen.push((got == want, shown(prompter).contains("/repos/acme")));
        }
        assert_eq!(seen, [(true, true); 4]);
    }

    /// A real canonicalized tempdir path — the gate canonicalizes, so fixtures
    /// must be real directories.
    fn real_dir() -> (tempfile::TempDir, Utf8PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let real = std::fs::canonicalize(dir.path()).expect("canonicalize");
        let p = Utf8PathBuf::from_path_buf(real).expect("utf8");
        (dir, p)
    }

    /// Answer-line parsing: only explicit yes/once grant; empty + garbage = No.
    #[test]
    fn parse_choice_defaults_to_no() {
        assert_eq!(parse_choice("y\n"), TrustChoice::YesAlways);
        assert_eq!(parse_choice(" YES "), TrustChoice::YesAlways);
        assert_eq!(parse_choice("o"), TrustChoice::Once);
        assert_eq!(parse_choice("once\n"), TrustChoice::Once);
        assert_eq!(parse_choice(""), TrustChoice::No);
        assert_eq!(parse_choice("maybe"), TrustChoice::No);
    }

    /// Non-interactive (`prompter = None`) on an Unknown path NEVER prompts and
    /// NEVER auto-trusts: it returns a machine-readable `trust_required` refusal
    /// and writes NO row.
    #[tokio::test]
    async fn non_interactive_unknown_refuses_trust_required_without_persisting() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let (_g, path) = real_dir();

        let outcome = ensure_trusted(&db, &path, None).await.expect("gate");
        match outcome {
            TrustGateOutcome::Refused(r) => {
                assert_eq!(r.reason, "trust_required");
                assert_eq!(r.path, path.as_str());
                assert!(r.hint.contains("hylla trust add"));
            }
            other => panic!("expected Refused, got {other:?}"),
        }
        // No row was written — the store stays empty.
        assert!(db.trust_list(None).await.expect("list").items.is_empty());
    }

    /// `yes-always` persists a trusted-repo row, so a SECOND gate on the same
    /// path is silently granted WITHOUT consulting the prompter.
    #[tokio::test]
    async fn yes_always_persists_and_second_run_is_silent() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let (_g, path) = real_dir();

        let person = typed("y\n");
        let first = ensure_trusted(&db, &path, Some(&person))
            .await
            .expect("gate1");
        assert!(matches!(
            first,
            TrustGateOutcome::Granted(TrustGrant::Persisted)
        ));
        assert!(
            shown(person).contains(path.as_str()),
            "first run must prompt"
        );

        // Second run: a person who would answer no; the stored row must
        // satisfy the gate before anyone is asked.
        let person = typed("n\n");
        let second = ensure_trusted(&db, &path, Some(&person))
            .await
            .expect("gate2");
        assert!(matches!(
            second,
            TrustGateOutcome::Granted(TrustGrant::AlreadyTrusted)
        ));
        assert_eq!(
            shown(person),
            "",
            "second run must NOT prompt (row persisted)"
        );
    }

    /// `once` grants for this process but writes NO row: a second gate is back
    /// to Unknown (headless → refused).
    #[tokio::test]
    async fn once_does_not_persist() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let (_g, path) = real_dir();

        let out = ensure_trusted(&db, &path, Some(&typed("once\n")))
            .await
            .expect("gate");
        assert!(matches!(out, TrustGateOutcome::Granted(TrustGrant::Once)));
        // Nothing stored → a later headless gate refuses.
        assert!(db.trust_list(None).await.expect("list").items.is_empty());
        let later = ensure_trusted(&db, &path, None).await.expect("gate2");
        assert!(matches!(later, TrustGateOutcome::Refused(_)));
    }

    /// A stored `Denied` refuses with `trust_denied`, prompter or not.
    #[tokio::test]
    async fn denied_refuses_trust_denied() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let (_g, path) = real_dir();
        db.trust_set(&path, TrustKind::Repo, TrustDecision::Denied)
            .await
            .expect("deny");

        let person = typed("y\n");
        let out = ensure_trusted(&db, &path, Some(&person))
            .await
            .expect("gate");
        match out {
            TrustGateOutcome::Refused(r) => assert_eq!(r.reason, "trust_denied"),
            other => panic!("expected Refused, got {other:?}"),
        }
        // A Denied row must short-circuit BEFORE the prompt.
        assert_eq!(shown(person), "", "Denied must not reach the prompter");
    }

    /// A `No` at the prompt refuses (trust_denied) and persists nothing.
    #[tokio::test]
    async fn prompt_no_refuses_without_persisting() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let (_g, path) = real_dir();
        let person = typed("n\n");
        let out = ensure_trusted(&db, &path, Some(&person))
            .await
            .expect("gate");
        assert!(matches!(out, TrustGateOutcome::Refused(_)));
        assert!(
            shown(person).contains(path.as_str()),
            "the person was asked"
        );
        assert!(db.trust_list(None).await.expect("list").items.is_empty());
    }

    /// `trust add` → `list` → `revoke` round-trips through the real store; the
    /// stored path is the canonical form.
    #[tokio::test]
    async fn add_list_revoke_round_trip() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let (_g, path) = real_dir();

        let added = dispatch(
            &db,
            TrustAction::Add {
                path: path.clone(),
                dir: false,
                deny: false,
            },
        )
        .await
        .expect("add");
        match added {
            TrustReport::Added {
                path: p,
                path_kind,
                decision,
            } => {
                assert_eq!(p, path.as_str());
                assert_eq!(path_kind, "repo");
                assert_eq!(decision, "trusted");
            }
            other => panic!("expected Added, got {other:?}"),
        }

        let listed = dispatch(&db, TrustAction::List { limit: None })
            .await
            .expect("list");
        match listed {
            TrustReport::List { entries, truncated } => {
                assert!(!truncated);
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0].path, path.as_str());
                assert_eq!(entries[0].path_kind, "repo");
                assert_eq!(entries[0].decision, "trusted");
                // sol r4 finding 2: a freshly-added row is unbound + no reserves.
                assert_eq!(entries[0].artifact_id, None);
                assert_eq!(entries[0].reserve_refs, 0);
                assert!(!entries[0].bound_durable);
            }
            other => panic!("expected List, got {other:?}"),
        }

        let revoked = dispatch(&db, TrustAction::Revoke { path: path.clone() })
            .await
            .expect("revoke");
        assert!(matches!(
            revoked,
            TrustReport::Revoked { removed: true, .. }
        ));
        // Second revoke: nothing left to remove.
        let again = dispatch(&db, TrustAction::Revoke { path })
            .await
            .expect("revoke2");
        assert!(matches!(again, TrustReport::Revoked { removed: false, .. }));
    }

    /// `trust add --dir --deny` stores the dir/denied variant verbatim.
    #[tokio::test]
    async fn add_dir_deny_variant() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let (_g, path) = real_dir();
        let out = dispatch(
            &db,
            TrustAction::Add {
                path,
                dir: true,
                deny: true,
            },
        )
        .await
        .expect("add");
        match out {
            TrustReport::Added {
                path_kind,
                decision,
                ..
            } => {
                assert_eq!(path_kind, "dir");
                assert_eq!(decision, "denied");
            }
            other => panic!("expected Added, got {other:?}"),
        }
    }

    /// F3: `hylla trust add` against a data root that does NOT yet exist (fresh
    /// install / `HYLLA_DATA_DIR` pointed at a missing dir) creates the
    /// settings.db parent and succeeds — no raw SQLite "unable to open database file".
    ///
    /// nextest runs each test in its OWN process, so mutating the process-global
    /// `HYLLA_DATA_DIR` here cannot race a sibling test.
    #[tokio::test]
    async fn nonexistent_data_dir_is_created_then_trust_add_succeeds() {
        let base = tempfile::tempdir().expect("tempdir");
        let missing = base.path().join("does-not-exist-yet");
        assert!(!missing.exists(), "precondition: data root absent");
        // SAFETY: process-isolated under nextest (see doc above).
        unsafe { std::env::set_var("HYLLA_DATA_DIR", &missing) };

        // A real, canonicalizable target for the trust decision itself.
        let target = tempfile::tempdir().expect("target");
        let target_path =
            Utf8PathBuf::from_path_buf(target.path().to_path_buf()).expect("utf8 target");

        let report = run(
            None,
            TrustArgs {
                action: TrustAction::Add {
                    path: target_path,
                    dir: false,
                    deny: false,
                },
            },
        )
        .await
        .expect("trust add on a fresh (missing) data root");

        unsafe { std::env::remove_var("HYLLA_DATA_DIR") };

        assert!(matches!(report, TrustReport::Added { .. }));
        assert!(missing.exists(), "settings.db data root was created");
    }

    /// `trust repair` clears a crash-stale reserve through the CLI surface and
    /// reports the cleared count (sol r3 finding 1: the boot auto-reap was removed
    /// so this is the ONLY way to clear a stale ref).
    #[tokio::test]
    async fn repair_clears_stale_reserve_and_reports_count() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/repo", TrustKind::Repo, TrustDecision::Trusted)
            .await
            .expect("set");
        // Acquire a first-write reserve and NEVER settle/release it — the exact
        // crash-stale state (`reserve_refs > 0`) the repair clears.
        db.trust_acquire_first_write("/repo", "art-A")
            .await
            .expect("acquire");

        let out = dispatch(&db, TrustAction::Repair).await.expect("repair");
        assert!(
            matches!(out, TrustReport::Repaired { reaped: 1 }),
            "one stale-ref row cleared, got {out:?}"
        );
        // A second repair is a clean no-op (nothing stale left).
        let again = dispatch(&db, TrustAction::Repair).await.expect("repair2");
        assert!(matches!(again, TrustReport::Repaired { reaped: 0 }));
    }

    /// sol r4 finding 2: a stale/bound reserve row is DIAGNOSABLE via
    /// `trust list` — `artifact_id`, `reserve_refs`, `bound_durable` all surface
    /// (human line + `--json`), so an operator can see WHY a root is pinned before
    /// running `trust repair`.
    #[tokio::test]
    async fn list_surfaces_reserve_binding_for_repair_diagnosis() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/repo", TrustKind::Repo, TrustDecision::Trusted)
            .await
            .expect("set");
        // Crash-stale: acquired, never settled/released → reserve_refs = 1, bound.
        db.trust_acquire_first_write("/repo", "art-A")
            .await
            .expect("acquire");

        let listed = dispatch(&db, TrustAction::List { limit: None })
            .await
            .expect("list");
        let entry = match listed {
            TrustReport::List { entries, .. } => {
                assert_eq!(entries.len(), 1);
                entries.into_iter().next().unwrap()
            }
            other => panic!("expected List, got {other:?}"),
        };
        assert_eq!(entry.artifact_id.as_deref(), Some("art-A"));
        assert_eq!(entry.reserve_refs, 1);
        assert!(!entry.bound_durable, "in-flight reserve, not yet durable");

        // The fields survive serde (`--json`) verbatim.
        let v = serde_json::to_value(&entry).unwrap();
        assert_eq!(v["artifact_id"], "art-A");
        assert_eq!(v["reserve_refs"], 1);
        assert_eq!(v["bound_durable"], false);
    }

    /// `--json` shapes are stable envelopes a scripting harness can rely on.
    #[test]
    fn refusal_json_shape_is_machine_readable() {
        let r = TrustRefusal::required("/w/proj".to_string());
        let v: serde_json::Value = serde_json::to_value(&r).unwrap();
        assert_eq!(v["reason"], "trust_required");
        assert_eq!(v["path"], "/w/proj");
        assert!(v["hint"].as_str().unwrap().contains("hylla trust add"));
    }
}
