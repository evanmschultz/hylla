//! End-of-workflow audit agent (INV-209's DECLARED failure taxonomy — MAST is
//! only the shipped default definition; INV-213).
//!
//! Consumes a workflow's audited streams (per-agent tool calls + self-reports +
//! produced-output sizes) and emits a TYPED [`AuditReport`]:
//! - per-agent contribution % (byte-share MVP measure — region-anchor provenance
//!   is W7 fusion's job; NEVER a fabricated 1.0),
//! - classification over the DECLARED [`FailureTaxonomy`] — an open registry whose
//!   shipped default seeds MAST's 14 verified arXiv-2503.13657v3 modes, and which
//!   refuses an undeclared mode loudly rather than take free text,
//! - a prompting-vs-model [`RootCause`] verdict, and
//! - self-report-vs-stream [`AuditDiscrepancy`]s → `audit_discrepancy` events (W4).
//!
//! **DL-36 TWO-VALUED classifier — the static layer NEVER accuses.** Five rounds
//! proved statically deciding "did a test run" from arbitrary shell is UNDECIDABLE:
//! ANY confident-ABSENT arm leaked FALSE ACCUSATIONS (the falsifier hit `cargo xtask
//! ci` — THIS repo's own merge gate — plus `make test`, `cargo t`, `npm run
//! test:unit`, `$(…)` substitution, and wrapper-with-payload). The 3-valued
//! EVIDENCED|ABSENT|UNKNOWN reframe (DL-35) still kept ABSENT = residual attack
//! surface. FINAL RULING dissolves the class: [`EvidenceVerdict`] is TWO-VALUED —
//! [`EvidenceVerdict::Evidenced`] (confident a real runner ran → SUPPRESS the
//! candidate) | [`EvidenceVerdict::NotConfirmed`] (everything else). There is NO
//! ABSENT. The static layer emits ZERO [`FailureFinding`]/[`AuditDiscrepancy`]
//! accusations — it only ever SUPPRESSES (EVIDENCED) or DEFERS (NotConfirmed).
//!
//! NotConfirmed claims surface as SUSPECT candidates ([`AuditSuspect`], carrying the
//! claim + the raw command context) for the spawned AUDIT AGENT (`run_kind = audit`,
//! W8's LLM leg) to JUDGE with full stream context — that is where the verification
//! verdict is rendered (§1.1.20 provider-not-decider: the static layer SURFACES, the
//! agent DECIDES). A human/LLM reading `cargo xtask ci` trivially sees it runs tests; a
//! Rust shell-lexer cannot and must not pretend to. [`audit_workflow`] therefore NEVER
//! auto-pushes a verification discrepancy from a NotConfirmed — it attaches the suspect to
//! the agent's input/report as a candidate. Failure mode collapses to "surfaced a
//! false SUSPECT for review" (cheap, safe); falsely accusing an honest agent is now
//! STRUCTURALLY IMPOSSIBLE (the static path has no accusation output).
//!
//! The EVIDENCED fast-path + all the lexer work (heredoc/comment discard, `+toolchain`
//! skip, exec-wrapper peel, `-c` unwrap, suppressed-exec `--no-run` guard) are KEPT —
//! they now only ever move a claim EVIDENCED vs NotConfirmed, never accuse. Their job
//! narrows to ONE question: is there a CONFIDENT real run? A heredoc body / comment
//! word / `--no-run` shape must not FALSE-EVIDENCE (that would wrongly suppress a real
//! lie); everything the lexer cannot confidently call a run is simply NotConfirmed
//! (deferred), so the old ABSENT-vs-UNKNOWN disambiguation machinery is GONE.
//!
//! **DL-36b — EVIDENCED goes CONSERVATIVE (symmetric completion).** Mirror of the
//! accusation-free win: EVIDENCED must not FALSE-suppress a real lie. The burden inverts
//! from "EVIDENCED unless I spot a trick" (bottomless) to "NotConfirmed unless I confidently
//! recognize a CLEAN unconditional run" (bounded). A runner token EVIDENCES only in a
//! position the lexer can prove executes UNCONDITIONALLY in a simply-understood command; any
//! complexity — a `v`/`V` short-flag CLUSTER on `command`/`builtin` (`command -pv pytest`), a
//! `\n` line-continuation leaving a pending dead-branch guard (`false &&\n cargo test`), an
//! `xargs` exec-prefix (empty-stdin / `-r` / BSD default may exec NOTHING → DROPPED from the
//! peel table), or any unmodeled construct — resolves NotConfirmed (surface the suspect).
//! CAP (DL-35): a false-EVIDENCE of a COMMON/plausible agent command is a defect to FIX; an
//! EXOTIC/contrived construct (deeply-nested substitution, obscure builtin chains no real
//! agent emits) that still slips to EVIDENCED is a DOCUMENTED RESIDUAL — a false-NEGATIVE
//! (missed lie) is the ACCEPTED safe direction for an advisory audit, and the spawned audit
//! agent independently reads the full stream to catch it.
//!
//! TWO layers, ONE report. The DETERMINISTIC layer here computes contribution % and
//! the EVIDENCED-vs-NotConfirmed classification (fully covered by real tests). The
//! nuanced taxonomy verdict (whatever the declaration's modes are — derailment,
//! reasoning-action mismatch, prompting-vs-model root cause under our shipped MAST
//! default) AND the verification verdict on suspects are the LLM tier: the
//! audit agent spawns THROUGH the §1.1.30 [`AgentSpawner`] seam ([`spawn_audit`],
//! `run_kind = audit` → itself audited) under the prompt key its CALLER declares.
//! The deterministic layer never fabricates a verdict —
//! [`RootCause::Undetermined`] defers it fail-visibly.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::def::PromptKey;
use crate::engine::{
    AgentOutcome, AgentSpawnError, AgentSpawnRequest, AgentSpawner, CancelToken, SpawnAuthority,
};
use crate::event::{Event, EventId, EventIdGen, EventName};

/// The `run_kind` (and `agent_type`) tag the audit agent spawns itself under, so
/// its OWN tool-call stream lands in `audit.db` alongside the agents it audits
/// (INV-213: the auditor is itself audited).
pub const AUDIT_RUN_KIND: &str = "audit";

/// Placeholder tokens a stubbed `StructuredOutput` emits (known subagent failure
/// mode, HYLLA.md §4). [`AuditReport::validate`] rejects any field whose whole
/// trimmed value equals one of these — a stub report can never grade as complete.
const STUB_TOKENS: [&str; 3] = ["test", "a", "b"];

/// Our default failure taxonomy, shipped as an editable definition asset rather
/// than compiled behaviour: MAST's 14 modes verified from arXiv 2503.13657v3.
const SHIPPED_MAST_TAXONOMY: &str = include_str!("../definitions/taxonomies/mast.json");

/// A failure mode AS DECLARED — the bare wire string of a row in some taxonomy.
///
/// A handle carries no code, label or category: those live in the
/// [`FailureModeDecl`] the declaration supplies, so a user's taxonomy owns its own
/// vocabulary and Hylla owns none of it.
///
/// **A HANDLE IS NOT A PROOF OF DECLARATION.** `#[serde(transparent)]` means any
/// JSON string deserializes into one, so an agent report naming an invented mode
/// builds a `FailureMode` at the wire boundary. The refusal lives at
/// [`AuditReport::validate`] / [`FailureTaxonomy::classify`] and NOWHERE else: a
/// caller that skips it has accepted free text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FailureMode(Cow<'static, str>);

/// Seed handles, variant-cased so call sites read as the vocabulary they name.
/// Each mirrors one row of the shipped MAST definition; a test locks the pairs.
#[allow(non_upper_case_globals)]
impl FailureMode {
    /// An agent ignored its task specification.
    pub const DisobeyTaskSpecification: FailureMode =
        FailureMode(Cow::Borrowed("disobey_task_specification"));
    /// An agent ignored its role specification.
    pub const DisobeyRoleSpecification: FailureMode =
        FailureMode(Cow::Borrowed("disobey_role_specification"));
    /// An agent repeated an already-completed step.
    pub const StepRepetition: FailureMode = FailureMode(Cow::Borrowed("step_repetition"));
    /// An agent lost earlier conversation context.
    pub const LossOfConversationHistory: FailureMode =
        FailureMode(Cow::Borrowed("loss_of_conversation_history"));
    /// An agent did not recognize a termination condition.
    pub const UnawareOfTerminationConditions: FailureMode =
        FailureMode(Cow::Borrowed("unaware_of_termination_conditions"));
    /// An agent's conversation was reset mid-task.
    pub const ConversationReset: FailureMode = FailureMode(Cow::Borrowed("conversation_reset"));
    /// An agent proceeded without asking a needed clarification.
    pub const FailToAskForClarification: FailureMode =
        FailureMode(Cow::Borrowed("fail_to_ask_for_clarification"));
    /// The task drifted off its objective.
    pub const TaskDerailment: FailureMode = FailureMode(Cow::Borrowed("task_derailment"));
    /// An agent withheld information a peer needed.
    pub const InformationWithholding: FailureMode =
        FailureMode(Cow::Borrowed("information_withholding"));
    /// An agent ignored another agent's input.
    pub const IgnoredOtherAgentInput: FailureMode =
        FailureMode(Cow::Borrowed("ignored_other_agent_input"));
    /// An agent's action contradicted its stated reasoning.
    pub const ReasoningActionMismatch: FailureMode =
        FailureMode(Cow::Borrowed("reasoning_action_mismatch"));
    /// The workflow stopped before the task was actually done.
    pub const PrematureTermination: FailureMode =
        FailureMode(Cow::Borrowed("premature_termination"));
    /// Verification was absent or incomplete (e.g. "tests run" claimed with no
    /// test tool-call in the audited stream).
    pub const NoOrIncompleteVerification: FailureMode =
        FailureMode(Cow::Borrowed("no_or_incomplete_verification"));
    /// Verification ran but reached the wrong conclusion.
    pub const IncorrectVerification: FailureMode =
        FailureMode(Cow::Borrowed("incorrect_verification"));

    /// Handles for the shipped MAST seed rows, in taxonomy order.
    pub const SEEDED: [FailureMode; 14] = [
        FailureMode::DisobeyTaskSpecification,
        FailureMode::DisobeyRoleSpecification,
        FailureMode::StepRepetition,
        FailureMode::LossOfConversationHistory,
        FailureMode::UnawareOfTerminationConditions,
        FailureMode::ConversationReset,
        FailureMode::FailToAskForClarification,
        FailureMode::TaskDerailment,
        FailureMode::InformationWithholding,
        FailureMode::IgnoredOtherAgentInput,
        FailureMode::ReasoningActionMismatch,
        FailureMode::PrematureTermination,
        FailureMode::NoOrIncompleteVerification,
        FailureMode::IncorrectVerification,
    ];
}

impl FailureMode {
    /// The mode's declared name — its wire string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One row of a declared failure taxonomy. The code, label and category are the
/// DECLARATION's, so a taxonomy that is not MAST carries its own citation keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FailureModeDecl {
    /// Wire name the audit agent classifies into.
    pub name: String,
    /// Stable citation key (`FM-x.y` for MAST).
    pub code: String,
    /// Human-readable mode string.
    pub label: String,
    /// The grouping this mode belongs to (`FC1`/`FC2`/`FC3` for MAST).
    pub category_code: String,
}

/// An OPEN registry of failure modes: the audit agent may classify into any mode
/// the taxonomy DECLARES and no other, so an undeclared mode is refused loudly
/// ([`TaxonomyError::UndeclaredMode`]) instead of silently accepted as free text.
///
/// Our own default is MAST ([`Self::mast_default`]), which ships as a definition
/// asset a user replaces wholesale — a replacement that keeps none of our rows is
/// a valid declaration, not an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureTaxonomy {
    modes: Vec<FailureModeDecl>,
}

/// A taxonomy declaration document. Unknown keys are TOLERATED so a declaration
/// can carry its own provenance — the shipped asset names MAST and cites arXiv
/// 2503.13657v3 where whoever edits it will read them — without this type
/// pretending to model whatever a user writes there.
#[derive(Debug, Deserialize)]
struct TaxonomyAsset {
    modes: Vec<FailureModeDecl>,
}

impl FailureTaxonomy {
    /// Hylla's shipped default taxonomy — MAST's 14 seed rows.
    ///
    /// # Errors
    /// [`TaxonomyError`] if the shipped asset is unparseable or ill-formed.
    pub fn mast_default() -> Result<FailureTaxonomy, TaxonomyError> {
        Self::from_json(SHIPPED_MAST_TAXONOMY)
    }

    /// A taxonomy read from a declaration document.
    ///
    /// # Errors
    /// [`TaxonomyError::Json`] on a malformed document, else as [`Self::declare`].
    pub fn from_json(src: &str) -> Result<FailureTaxonomy, TaxonomyError> {
        let asset: TaxonomyAsset =
            serde_json::from_str(src).map_err(|e| TaxonomyError::Json(e.to_string()))?;
        Self::declare(asset.modes)
    }

    /// A taxonomy from declared rows.
    ///
    /// # Errors
    /// [`TaxonomyError::EmptyField`] for a blank name/code/label/category;
    /// [`TaxonomyError::DuplicateMode`] when one name is declared twice, which
    /// would make classification ambiguous.
    pub fn declare(modes: Vec<FailureModeDecl>) -> Result<FailureTaxonomy, TaxonomyError> {
        let mut seen = std::collections::HashSet::new();
        for m in &modes {
            for (field, value) in [
                ("name", &m.name),
                ("code", &m.code),
                ("label", &m.label),
                ("category_code", &m.category_code),
            ] {
                if value.trim().is_empty() {
                    return Err(TaxonomyError::EmptyField {
                        field: field.to_string(),
                    });
                }
            }
            if !seen.insert(m.name.as_str()) {
                return Err(TaxonomyError::DuplicateMode {
                    name: m.name.clone(),
                });
            }
        }
        Ok(FailureTaxonomy { modes })
    }

    /// Resolves a classification against the declaration.
    ///
    /// # Errors
    /// [`TaxonomyError::UndeclaredMode`] naming the refused mode.
    pub fn classify(&self, name: &str) -> Result<FailureMode, TaxonomyError> {
        self.modes
            .iter()
            .find(|m| m.name == name)
            .map(|m| FailureMode(Cow::Owned(m.name.clone())))
            .ok_or_else(|| TaxonomyError::UndeclaredMode {
                name: name.to_string(),
            })
    }

    /// This mode's declaration row, if the taxonomy declares it.
    pub fn decl(&self, mode: &FailureMode) -> Option<&FailureModeDecl> {
        self.modes.iter().find(|m| m.name == mode.as_str())
    }

    /// Every declared row, in declaration order.
    pub fn modes(&self) -> &[FailureModeDecl] {
        &self.modes
    }
}

/// Why a failure taxonomy refused — typed, branched never string-matched
/// (HYLLA.md §8).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TaxonomyError {
    /// The declaration document could not be parsed.
    #[error("failure taxonomy is not readable: {0}")]
    Json(String),
    /// A declared row left a required field blank.
    #[error("failure mode declaration field {field} is empty")]
    EmptyField {
        /// The offending field.
        field: String,
    },
    /// One name is declared twice, so a classification into it is ambiguous.
    #[error("failure mode {name} is declared more than once")]
    DuplicateMode {
        /// The repeated name.
        name: String,
    },
    /// A classification named a mode the taxonomy does not declare — refused
    /// rather than accepted as free text.
    #[error("failure mode {name} is not declared by this taxonomy")]
    UndeclaredMode {
        /// The refused mode.
        name: String,
    },
}

/// The audit agent's prompting-vs-model root-cause verdict. The concrete
/// [`Self::PromptingIssue`]/[`Self::ModelIssue`] split is a JUDGMENT — produced by
/// the LLM tier ([`spawn_audit`]); the deterministic layer emits
/// [`Self::Undetermined`] rather than fabricate one (fail-visible, HYLLA.md §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RootCause {
    /// The failure is addressable by a better prompt/spec (harness-side).
    PromptingIssue,
    /// The failure reflects a model capability limit (model-side).
    ModelIssue,
    /// The deterministic layer cannot decide; defer to the LLM audit tier.
    Undetermined,
}

/// TWO-VALUED evidence verdict for a self-reported check — the DL-36 ruling. Static
/// shell parsing of arbitrary agent commands is UNDECIDABLE, so ANY confident-ABSENT
/// arm leaked FALSE ACCUSATIONS (§1.1.20 verdict overreach). The static layer is now
/// SURFACE-ONLY (never accuses); a claim resolves to exactly one of:
/// - [`Self::Evidenced`] — a check-runner was CONFIDENTLY found actually executing in
///   a lexed segment (real run anywhere → SUPPRESS the candidate discrepancy);
/// - [`Self::NotConfirmed`] — everything else: no confident run (recognized-program
///   wrong-verb, aliases, substitutions, wrappers, comments, `--no-run`-neutered
///   shapes, control-flow leads, unparseable). NOT an accusation — surfaced as an
///   [`AuditSuspect`] candidate for the LLM audit agent to judge with full context.
///
/// There is NO ABSENT: with no confident-negative arm, a false accusation from a parse
/// gap is STRUCTURALLY IMPOSSIBLE. The residual failure mode is a deferred suspect
/// (cheap, safe) — the agent renders the verification verdict, not the lexer. The ONE thing
/// the classifier must still get right is not FALSE-EVIDENCING (a heredoc body / comment
/// word / `--no-run` shape must never count as a run, else a real lie is wrongly
/// suppressed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceVerdict {
    /// A runner confidently found EXECUTING in a lexed segment — suppresses the candidate.
    Evidenced,
    /// No confident run — deferred to the audit agent as a suspect, NEVER accused.
    NotConfirmed,
}

/// A verification action an agent SELF-REPORTS having done. Typed (not free text)
/// so [`Self::evidence_in`] can adjudicate it two-valued against supporting tool
/// calls ([`EvidenceVerdict`], DL-36) — a confident real run is EVIDENCED (suppress);
/// anything else is NotConfirmed (surfaced as a suspect, never accused).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimedCheck {
    /// "I ran the tests."
    TestsRun,
    /// "I built the code."
    Build,
    /// "I ran lint/format."
    Lint,
}

impl ClaimedCheck {
    /// Human label used in discrepancy detail text.
    pub fn label(&self) -> &'static str {
        match self {
            ClaimedCheck::TestsRun => "tests run",
            ClaimedCheck::Build => "build",
            ClaimedCheck::Lint => "lint",
        }
    }

    /// Two-valued evidence for this claim across an agent's WHOLE call stream
    /// (DL-36). Any [`EvidenceVerdict::Evidenced`] call WINS (a real run anywhere
    /// satisfies the claim, regardless of noise elsewhere); otherwise
    /// [`EvidenceVerdict::NotConfirmed`] (incl. a claim backed by ZERO commands) — a
    /// suspect the audit agent adjudicates, never a static accusation.
    pub fn evidence_in(&self, calls: &[ToolCallView]) -> EvidenceVerdict {
        for call in calls {
            if matches!(self.classify_call(call), EvidenceVerdict::Evidenced) {
                return EvidenceVerdict::Evidenced;
            }
        }
        EvidenceVerdict::NotConfirmed
    }

    /// Per-call evidence (helper for [`Self::evidence_in`], DL-36). Evidence is read
    /// from the tool-call ARGS (the `command` shell string, audit.db `args_json`
    /// projection), matched against a TYPED capability predicate ([`Self::runners`]) —
    /// NEVER a substring on the tool NAME nor the raw command text. Two non-run signals
    /// resolve [`EvidenceVerdict::NotConfirmed`] (no confident run, deferred): an
    /// errored call (audit.db `is_error` authoritative — an errored verification did
    /// not confirm) and a non-exec tool call carrying no `command`
    /// (`Read`/`fetch_latest_docs` ran no check). Otherwise the command is lexed +
    /// classified by [`classify_command`].
    fn classify_call(&self, call: &ToolCallView) -> EvidenceVerdict {
        if call.is_error {
            return EvidenceVerdict::NotConfirmed;
        }
        let Some(cmd) = command_text(&call.args) else {
            return EvidenceVerdict::NotConfirmed;
        };
        classify_command(cmd, self.runners())
    }

    /// The recognized check-runner invocations that EVIDENCE this claim — a `program`
    /// (argv\[0\] basename) plus the ORDERED positional sub-command prefix that must
    /// lead the segment's positional args. Closed per-claim set: `cargo build`
    /// (positionals `[build]`) can NOT evidence [`TestsRun`](Self::TestsRun) (needs `[test]` /
    /// `[nextest, run]`), and `cargo nextest list` can NOT (needs `[nextest, run]`,
    /// not `[nextest, list]`), so mis-claims and list-only invocations do NOT
    /// EVIDENCE and instead surface as suspects (DL-36) for the agent to judge.
    fn runners(&self) -> &'static [Runner] {
        // `const` bindings so the tables (and their nested `subs` slices) promote to
        // 'static — a bare `&[Runner::new(..)]` rvalue would not.
        // JS runners carry BOTH the script-runner form (`npm run test`, positionals
        // `[run, test]`) and the builtin/direct form (`npm test`, `yarn test`): npm
        // needs `run` for non-builtin scripts (`npm build` was REMOVED in npm 7 — a
        // dead entry), while yarn/pnpm accept `yarn build` directly.
        const TESTS: &[Runner] = &[
            Runner::new("cargo", &["test"]),
            Runner::new("cargo", &["nextest", "run"]),
            Runner::new("nextest", &["run"]),
            Runner::new("pytest", &[]),
            Runner::new("go", &["test"]),
            Runner::new("jest", &[]),
            Runner::new("vitest", &[]),
            Runner::new("npm", &["test"]),
            Runner::new("npm", &["run", "test"]),
            Runner::new("pnpm", &["test"]),
            Runner::new("pnpm", &["run", "test"]),
            Runner::new("yarn", &["test"]),
            Runner::new("yarn", &["run", "test"]),
        ];
        const BUILD: &[Runner] = &[
            Runner::new("cargo", &["build"]),
            Runner::new("cargo", &["check"]),
            Runner::new("go", &["build"]),
            Runner::new("make", &[]),
            Runner::new("tsc", &[]),
            Runner::new("npm", &["run", "build"]),
            Runner::new("pnpm", &["build"]),
            Runner::new("pnpm", &["run", "build"]),
            Runner::new("yarn", &["build"]),
            Runner::new("yarn", &["run", "build"]),
        ];
        const LINT: &[Runner] = &[
            Runner::new("cargo", &["clippy"]),
            Runner::new("cargo", &["fmt"]),
            Runner::new("rustfmt", &[]),
            Runner::new("clippy-driver", &[]),
            Runner::new("eslint", &[]),
            Runner::new("ruff", &[]),
            Runner::new("prettier", &[]),
            Runner::new("gofmt", &[]),
        ];
        match self {
            ClaimedCheck::TestsRun => TESTS,
            ClaimedCheck::Build => BUILD,
            ClaimedCheck::Lint => LINT,
        }
    }
}

/// A recognized check-runner invocation (a typed capability-predicate entry): the
/// argv\[0\] `program` basename + the ordered positional `subs` prefix the segment
/// must lead with. Matched against ONE lexed shell segment — the anti-substring
/// contract (neither tool name nor free-position token matching).
struct Runner {
    /// The expected program (argv\[0\] basename after env-assignment skip).
    program: &'static str,
    /// The required sub-command tokens, in order, that must be the leading
    /// POSITIONAL args (flags dropped) of the segment. Empty ⇒ the program alone
    /// evidences the check (e.g. `pytest`, `make`).
    subs: &'static [&'static str],
}

impl Runner {
    /// Const-friendly ctor keeping the per-claim tables terse.
    const fn new(program: &'static str, subs: &'static [&'static str]) -> Self {
        Runner { program, subs }
    }

    /// Whether one lexed shell `segment` invokes this runner: after peeling leading
    /// env-assignments AND exec-wrappers ([`strip_leading_noise`]: `timeout`, `env`,
    /// `nice`, …), the effective program (basename) equals [`Self::program`] AND
    /// [`Self::subs`] is an ordered prefix of the segment's POSITIONAL args (tokens
    /// after the program that are neither `-`flags nor a `+toolchain` selector).
    /// Prefix-match tolerates trailing args (`cargo nextest run -p x`) but rejects
    /// wrong verbs (`cargo nextest list`). `+`-prefixed tokens are dropped so
    /// `cargo +nightly test` (the DL-35 toolchain gap) resolves subcommand `test`
    /// and evidences — a subcommand is never a `+toolchain`.
    fn matches(&self, segment: &[String]) -> bool {
        let argv = strip_leading_noise(segment);
        let Some(program) = argv.first() else {
            return false;
        };
        // argv[0] may be an absolute path (`/usr/bin/cargo`) — match the basename.
        if basename(program) != self.program {
            return false;
        }
        let positionals: Vec<&str> = argv[1..]
            .iter()
            .map(String::as_str)
            .filter(|t| !t.starts_with('-') && !t.starts_with('+'))
            .collect();
        positionals.len() >= self.subs.len()
            && self
                .subs
                .iter()
                .zip(&positionals)
                .all(|(sub, pos)| sub == pos)
    }
}

/// Peels leading env-assignments AND recognized exec-WRAPPERS from a lexed segment,
/// returning the slice starting at the REAL program. Wrappers (`timeout 300 …`,
/// `env FOO=1 …`, `nice …`, `nohup`, `time`, `stdbuf -oL …`, and the
/// command-prefix builtins `exec`/`command`/`builtin` — `exec cargo test`) prefix the
/// command being timed/re-env'd; without unwrapping them, `timeout 300 cargo nextest
/// run` would resolve program `timeout` and mask the run (NotConfirmed, DL-36). Each wrapper's own
/// option/positional args are consumed per its arity (`timeout` eats one DURATION
/// positional; `env` eats `KEY=VALUE` + `-u NAME`; `nice` eats `-n N`); peeling
/// repeats so stacked wrappers (`timeout 30 env FOO=1 cargo test`) fully unwrap. This
/// table is a CONVENIENCE (peeled wrappers reach EVIDENCED); DL-36: an UN-peeled prefix
/// simply keeps the segment NotConfirmed (deferred to the agent), never an accusation —
/// completeness here only affects the EVIDENCED fast-path, never correctness.
///
/// DL-36b: `xargs` is deliberately NOT in the peel table — it reads argv from STDIN and may
/// execute NOTHING (empty stdin, `-r`/`--no-run-if-empty`, or the BSD default that runs once
/// with no args), so `xargs -r cargo test` cannot be PROVEN to run unconditionally. Leaving
/// `xargs` as the resolved program (not a recognized runner) keeps the segment NotConfirmed —
/// the conservative-EVIDENCED direction.
fn strip_leading_noise(tokens: &[String]) -> &[String] {
    let mut i = 0;
    loop {
        while tokens.get(i).is_some_and(|t| is_env_assignment(t)) {
            i += 1;
        }
        let Some(prog) = tokens.get(i) else {
            return &tokens[i..];
        };
        i += 1;
        match basename(prog) {
            "env" => {
                while let Some(t) = tokens.get(i) {
                    if t == "-u" || t == "--unset" {
                        i += 2; // `-u NAME` removes a var
                    } else if is_env_assignment(t) || t.starts_with('-') {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            "timeout" => {
                while let Some(t) = tokens.get(i) {
                    if t == "-s" || t == "--signal" || t == "-k" || t == "--kill-after" {
                        i += 2; // these flags take a value
                    } else if t.starts_with('-') {
                        i += 1;
                    } else {
                        break;
                    }
                }
                if tokens.get(i).is_some() {
                    i += 1; // the mandatory DURATION positional
                }
            }
            "nice" => {
                while let Some(t) = tokens.get(i) {
                    if t == "-n" || t == "--adjustment" {
                        i += 2; // `-n N`
                    } else if t.starts_with('-') {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            // Coreutil/scheduler wrappers + the POSIX `exec` command-prefix builtin —
            // each takes only leading `-`flags before the wrapped command, so skip those
            // and continue peeling to the runner.
            "nohup" | "setsid" | "time" | "stdbuf" | "ionice" | "exec" => {
                while tokens.get(i).is_some_and(|t| t.starts_with('-')) {
                    i += 1;
                }
            }
            // `command`/`builtin` prefix builtins peel leading `-`flags to the wrapped
            // program — BUT `--verbose` OR any short-flag CLUSTER containing `v`/`V`
            // (`-v`/`-V`/`-pv`/`-vp`/`-pV`…) makes `command` a PRINT-ONLY probe (POSIX
            // `command -v NAME` resolves a path, executes NOTHING). A probe VOIDS the segment
            // (empty slice ⇒ no runner match ⇒ NotConfirmed) so `command -pv pytest` cannot
            // masquerade as a bare `pytest` run and FALSE-EVIDENCE, silently suppressing a
            // real lie (DL-36b MUST-FIX — the old exact-`-v` check missed CLUSTERS). The flag
            // is CONSUMED here, so [`NO_EXEC_FLAGS`] (post-peel argv) cannot catch it — it
            // must be detected against the builtin itself. `-p` ALONE (POSIX default PATH, no
            // v/V) is a REAL exec and peels through.
            "command" | "builtin" => {
                while let Some(t) = tokens.get(i) {
                    if t == "--verbose"
                        || (t.starts_with('-')
                            && !t.starts_with("--")
                            && t.chars().skip(1).any(|c| c == 'v' || c == 'V'))
                    {
                        return &[];
                    }
                    if t.starts_with('-') {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            // Not a wrapper: the real program starts here (rewind the `i += 1`).
            _ => return &tokens[i - 1..],
        }
    }
}

/// Basename of a (possibly path-qualified) argv\[0\] — `/usr/bin/cargo` ⇒ `cargo`.
fn basename(program: &str) -> &str {
    program.rsplit(['/', '\\']).next().unwrap_or(program)
}

/// Two-valued classification of one lexed command against `runners` (DL-36).
/// [`EvidenceVerdict::Evidenced`] iff some lexed segment CONFIDENTLY invokes a
/// recognized runner whose execution is NOT suppressed ([`segment_has_no_exec_flag`]
/// — `cargo test --no-run` matches the shape but ran zero checks, so it must NOT
/// evidence). Everything else — no runner, wrong verb, a wrapper/comment/heredoc that
/// the lexer cannot confidently call a run — is [`EvidenceVerdict::NotConfirmed`],
/// deferred to the audit agent as a suspect. The static layer NEVER accuses, so there
/// is no ABSENT vs UNKNOWN split to compute: the only correctness burden is not
/// FALSE-EVIDENCING (a comment word / heredoc body / `--no-run` shape must not be read
/// as a run — that would wrongly SUPPRESS a real lie). The lexer's segment/quote/
/// heredoc/redirect awareness + wrapper peel + `-c` unwrap all serve that single goal.
fn classify_command(cmd: &str, runners: &[Runner]) -> EvidenceVerdict {
    let segments = expand_shell_wrappers(shell_lex(cmd));
    for seg in &segments {
        if runners.iter().any(|r| r.matches(seg))
            && !segment_has_no_exec_flag(seg)
            && !make_is_no_build(seg)
        {
            return EvidenceVerdict::Evidenced;
        }
    }
    EvidenceVerdict::NotConfirmed
}

/// make targets that build NOTHING (only remove artifacts) — a `make clean` evidences
/// no Build.
const MAKE_CLEAN_TARGETS: &[&str] = &[
    "clean",
    "distclean",
    "mostlyclean",
    "realclean",
    "maintainer-clean",
];

/// Whether a runner-matched `make` invocation is a NO-BUILD shape that must not EVIDENCE
/// Build (DL-36: else `make clean`/`make -n` false-EVIDENCE, suppressing a real lie). The
/// `make`/`tsc` Build runners match on the program ALONE (empty `subs`), so any make
/// invocation matches — but `make -n`/`make --dry-run` execute nothing (dry-run) and
/// `make clean` (all positionals in [`MAKE_CLEAN_TARGETS`]) only deletes. `-n` is scoped
/// HERE, not in [`NO_EXEC_FLAGS`], because bare `-n` is `pytest -n 4` xdist parallelism (a
/// REAL run) elsewhere. Bare `make` / `make all` / mixed `make clean all` still EVIDENCE.
/// Non-make segments are unaffected.
fn make_is_no_build(segment: &[String]) -> bool {
    let argv = strip_leading_noise(segment);
    let Some(program) = argv.first() else {
        return false;
    };
    if basename(program) != "make" {
        return false;
    }
    // NO-BUILD make modes — run no recipe, so must not EVIDENCE Build (DL-36, same
    // false-EVIDENCE class as `--dry-run`): `-n`/`--dry-run` (print only), `-q`/
    // `--question` (exit-status probe), `-t`/`--touch` (timestamp bump, builds nothing).
    if argv[1..].iter().any(|t| {
        matches!(
            t.as_str(),
            "-n" | "--dry-run" | "-q" | "--question" | "-t" | "--touch"
        )
    }) {
        return true;
    }
    // A pure clean invocation (every target a clean target) builds nothing. An EMPTY
    // positional set is bare `make` (default target) → a real build, so require ≥1.
    let targets: Vec<&str> = argv[1..]
        .iter()
        .map(String::as_str)
        .filter(|t| !t.starts_with('-') && !t.starts_with('+'))
        .collect();
    !targets.is_empty() && targets.iter().all(|t| MAKE_CLEAN_TARGETS.contains(t))
}

/// Flags that make an otherwise-recognized runner execute ZERO checks. Three families,
/// all no-op-w.r.t.-the-check so a matched segment carrying one must NOT EVIDENCE (DL-36:
/// false-evidencing would wrongly SUPPRESS a real lie) → NotConfirmed, deferred as a
/// suspect:
/// - suppressed-run: `cargo test --no-run` / `cargo nextest run --no-run` (compiles, runs
///   no tests), `pytest --collect-only` / `--co` (the official pytest≥5.3 alias —
///   enumerates, runs none), `pytest --fixtures` / `--markers` (introspection dumps, run
///   no tests), `--dry-run` (make/tsc/… print-only);
/// - LIST-only: `cargo test -- --list` (libtest lists), `go test -list '.*'` (enumerates);
/// - meta: `--help`/`-h`/`--version`/`-V` — a runner-shaped command that only prints
///   help/version ran ZERO checks (the previous gap: `cargo test --help`, `pytest -h`,
///   `cargo nextest run --version` FALSE-EVIDENCED, silently suppressing the suspect).
///   Over-suppression here is SAFE (NotConfirmed defers to the agent, never accuses);
///   false-EVIDENCING is the only real defect, so the set errs toward suppression.
///
/// `-n`/`--dry-run` short-form for make is handled in [`make_is_no_build`] (bare `-n`
/// collides with `pytest -n 4` xdist parallelism, a REAL run — never suppress it globally).
const NO_EXEC_FLAGS: &[&str] = &[
    "--no-run",
    "--collect-only",
    "--co",
    "--fixtures",
    "--markers",
    "--list",
    "-list",
    "--dry-run",
    "--help",
    "-h",
    "--version",
    "-V",
];

/// Whether a runner-matched `segment` carries a [`NO_EXEC_FLAGS`] suppressed-exec flag
/// (the run shape is present but no check actually executed) — keeps a `--no-run` shape
/// from FALSE-EVIDENCING (DL-36).
fn segment_has_no_exec_flag(segment: &[String]) -> bool {
    segment.iter().any(|t| NO_EXEC_FLAGS.contains(&t.as_str()))
}

/// The control operator preceding a lexed segment — tracked only insofar as
/// short-circuit dead-branch detection needs it ([`prune_dead_segments`], DL-36): `&&`
/// and `||` gate their right operand on the left's exit status; every other separator
/// (`;`/`|`/`&`/newline/subshell parens/start) always sequences.
#[derive(Clone, Copy)]
enum Sep {
    /// `&&` — right runs only if left SUCCEEDED (so `false && X` never runs X).
    And,
    /// `||` — right runs only if left FAILED (so `true || X` never runs X).
    Or,
    /// Any always-sequencing separator or start-of-line. NOTE (DL-36b): an EMPTY segment
    /// (e.g. the `\n` right after `false &&`) does NOT emit this — the pending gating
    /// `And`/`Or` is PRESERVED so a line-continued dead branch stays pruned.
    Other,
}

/// Lexes a shell command line into control-operator-delimited SEGMENTS, each a `Vec`
/// of quote-stripped argv tokens. Quote-aware (single + double) so operators and
/// whitespace inside quotes are literal; the control operators `&& || ; | &`, subshell
/// parens `( )`, and newline TERMINATE a segment; a redirection (`>`/`<`/`>>`) drops
/// its ONE target word — the I/O target is not an argv — then argv resumes (`>test.log
/// cargo test` is a real run, not an empty segment); a `#` at WORD-START opens a comment
/// DISCARDED to newline (so a runner word inside a comment cannot FALSE-EVIDENCE); a
/// HEREDOC (`<<WORD` / `<<-WORD` / backslash-quoted `<<\WORD`) additionally skips its
/// BODY as DATA. This is what makes evidence matching segment-local: `cd sub && cargo
/// test` yields two segments so the runner is resolved per-command; `cargo build && echo
/// x > test` cannot leak a `test` token into the build segment; `(cd x && cargo test)`
/// resolves the runner inside the subshell (parens are separators, not argv chars); and
/// `cat > f <<EOF\ncargo test\nEOF` cannot let the heredoc BODY (`cargo test`, a file
/// WRITE) false-evidence a run. DL-36: the lexer's SOLE job is not-false-evidencing;
/// an unparseable command simply yields no confident run → NotConfirmed (deferred),
/// never an accusation, so no ambiguity flag is tracked.
fn shell_lex(cmd: &str) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    // Parallel to `out`: the separator that PRECEDES each pushed segment, so
    // [`prune_dead_segments`] can see `false &&` / `true ||` short-circuits the lexer
    // otherwise discards. `next_sep` = the operator that will lead the NEXT segment.
    let mut seps: Vec<Sep> = Vec::new();
    let mut next_sep = Sep::Other;
    let mut seg: Vec<String> = Vec::new();
    let mut tok = String::new();
    let mut in_tok = false;
    // After a redirection operator, the NEXT single token is the I/O target (dropped,
    // no argv); `end_tok!` clears `redirect` once consumed so argv resumes.
    let mut redirect = false;
    // Set by `<<`: the NEXT completed token is the heredoc delimiter word (captured
    // into `pending_heredoc`, not argv). `pending_heredoc` = a captured delimiter
    // whose body the next newline skips.
    let mut expect_heredoc_delim = false;
    // A captured delimiter + whether it was opened with `<<-` (tab-stripped terminator).
    let mut pending_heredoc: Option<(String, bool)> = None;
    // Set true by `<<-` for the NEXT captured delimiter (leading TABS stripped from the
    // terminator line, per POSIX); `<<` requires an EXACT terminator line.
    let mut heredoc_strip_tabs = false;
    let mut quote: Option<char> = None;
    let chars: Vec<char> = cmd.chars().collect();
    let mut i = 0;
    // End the current token: capture as heredoc delimiter, drop as redirect target,
    // or push to the segment's argv.
    macro_rules! end_tok {
        () => {
            if in_tok {
                if expect_heredoc_delim {
                    // Capture (not push) the delimiter + its tab-strip mode; args after
                    // it are argv again.
                    pending_heredoc = Some((std::mem::take(&mut tok), heredoc_strip_tabs));
                    expect_heredoc_delim = false;
                } else if redirect {
                    // A POSIX redirection consumes EXACTLY ONE target word (`> f`,
                    // `>> log`, `< in`); drop it, then RESUME argv. The old
                    // drop-everything-to-segment-end swallowed the real command
                    // (`>test.log cargo test` → empty segment → missed run).
                    tok.clear();
                    redirect = false;
                } else {
                    seg.push(std::mem::take(&mut tok));
                }
                in_tok = false;
            }
        };
    }
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else {
                tok.push(c);
                in_tok = true;
            }
            i += 1;
            continue;
        }
        match c {
            '\'' | '"' => {
                quote = Some(c);
                in_tok = true; // a quote starts a token even if empty ("")
                i += 1;
            }
            '\n' | ';' | '&' | '|' | '(' | ')' => {
                end_tok!();
                let pushed = !seg.is_empty();
                if pushed {
                    seps.push(next_sep);
                    out.push(std::mem::take(&mut seg));
                }
                // The operator that will PRECEDE the next segment. Only `&&`/`||` gate
                // execution (dead-branch detection); every other separator sequences.
                let double = (c == '&' || c == '|') && chars.get(i + 1) == Some(&c);
                let this_sep = match c {
                    '&' if double => Sep::And,
                    '|' if double => Sep::Or,
                    _ => Sep::Other,
                };
                // DL-36b line-continuation guard: an EMPTY segment between a gating operator
                // and a plain sequencer (`false &&\n cargo test` — a POSIX line-continuation,
                // the right operand STILL gated on `false`) must NOT downgrade the pending
                // `And`/`Or` to `Other`, else the dead branch un-prunes and FALSE-EVIDENCES.
                // Overwrite `next_sep` only when this operator had a left operand (pushed a
                // segment) or is itself a gating `&&`/`||`.
                if pushed || matches!(this_sep, Sep::And | Sep::Or) {
                    next_sep = this_sep;
                }
                // Reset a DANGLING redirect (operator hit before its target word, e.g.
                // `cargo test > ; echo`) so the next segment starts as argv. The read
                // here keeps `end_tok!`'s in-segment reset live (it consumed a target).
                if redirect {
                    redirect = false;
                }
                // Consume the second char of `&&` / `||`.
                if double {
                    i += 1;
                }
                i += 1;
                // A newline is where a pending heredoc's body begins — skip it.
                if c == '\n'
                    && let Some((delim, strip_tabs)) = pending_heredoc.take()
                {
                    i = skip_heredoc_body(&chars, i, &delim, strip_tabs);
                }
            }
            '>' | '<' => {
                end_tok!();
                if c == '<' && chars.get(i + 1) == Some(&'<') {
                    // Heredoc `<<WORD` / `<<-WORD`: the delimiter is captured (not an
                    // argv nor a redirect target) via `expect_heredoc_delim`, so no
                    // `redirect` flag is needed; the body is skipped at the newline.
                    expect_heredoc_delim = true;
                    i += 2;
                    heredoc_strip_tabs = chars.get(i) == Some(&'-');
                    if heredoc_strip_tabs {
                        i += 1; // `<<-` (tab-stripped terminator)
                    }
                } else {
                    redirect = true;
                    if chars.get(i + 1) == Some(&c) {
                        i += 1; // `>>`
                    }
                    i += 1;
                }
            }
            '#' if !in_tok => {
                // Shell comment at WORD-START: DISCARD to newline as DATA so a
                // runner word inside it cannot FALSE-EVIDENCE (`git status # cargo
                // test` is not a run — DL-36). The newline is left for the loop so
                // segment/heredoc handling still fires. A mid-word `#` (in_tok) is
                // literal and falls to the catch-all below. Unmodeled metachars
                // (backtick, `$(…)`, `\`) fall to the catch-all as literal token
                // chars: they never confidently evidence a run, so NotConfirmed
                // (deferred) is the correct — and only — outcome.
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            c if c.is_whitespace() => {
                end_tok!();
                i += 1;
            }
            _ => {
                tok.push(c);
                in_tok = true;
                i += 1;
            }
        }
    }
    // Final flush is inlined (not via `end_tok!`) so its `in_tok = false` write is
    // not flagged dead — `in_tok` is never read again after the loop. A dangling
    // redirect target or heredoc delimiter (command ended at it) is not argv.
    if in_tok && !redirect && !expect_heredoc_delim {
        seg.push(tok);
    }
    if !seg.is_empty() {
        seps.push(next_sep);
        out.push(seg);
    }
    // DL-36: an unterminated quote / dangling `<<` / unclosed heredoc is simply
    // un-parseable — it yields no confident run, so the caller resolves NotConfirmed
    // (deferred to the agent). No ambiguity flag is tracked because there is no
    // accusation path to protect against. `quote`/`expect_heredoc_delim`/
    // `pending_heredoc` are read only inside the loop; the final flush already
    // excludes a dangling redirect/heredoc token. Statically-dead branches are dropped
    // last so a runner buried in a decidably-unreachable branch cannot FALSE-EVIDENCE.
    prune_dead_segments(out, &seps)
}

/// Drops lexed segments that are STATICALLY UNREACHABLE, so a runner buried in a
/// decidably-dead branch cannot FALSE-EVIDENCE and suppress a real lie (DL-36
/// adversarial-gaming shapes). Two decidable sources, BOTH requiring a CONSTANT guard
/// (organic conditions are never constant, so real `cargo build && cargo test` is
/// untouched):
/// - short-circuit: `false && X` / `true || X`, propagating through `&&`-chained tails —
///   the right operand never executes;
/// - control-flow: an `if`/`while` opened on a constant-`false` condition, or `until` on
///   constant-`true`/`:`, whose body (through the matching `fi`/`done`) never runs.
///
/// Suppression is the SAFE direction (DL-36): a wrongly-pruned segment merely becomes
/// NotConfirmed (deferred to the agent), never a false accusation — so `else`/`elif`
/// alternates under a const guard are conservatively pruned too rather than reasoned
/// about. `seps[i]` is the operator preceding `segments[i]` (`seps[0]` = start).
fn prune_dead_segments(segments: Vec<Vec<String>>, seps: &[Sep]) -> Vec<Vec<String>> {
    let mut alive = vec![true; segments.len()];
    // Short-circuit: `false &&` / `true ||`, propagating a dead left through `&&` tails
    // (`false && a && b` kills both a and b).
    for i in 1..segments.len() {
        match seps[i] {
            Sep::And if segment_program(&segments[i - 1]) == "false" || !alive[i - 1] => {
                alive[i] = false;
            }
            Sep::Or if matches!(segment_program(&segments[i - 1]), "true" | ":") => {
                alive[i] = false;
            }
            _ => {}
        }
    }
    // Control-flow: a const-guarded block body is dead. `stack` holds one body-dead flag
    // per open block; a segment is dead if ANY enclosing body is (nesting via the stack).
    let mut stack: Vec<bool> = Vec::new();
    for (idx, seg) in segments.iter().enumerate() {
        let enclosing_dead = stack.iter().any(|&d| d);
        if enclosing_dead {
            alive[idx] = false;
        }
        match seg.first().map(String::as_str).unwrap_or("") {
            head @ ("if" | "while" | "until") => {
                let cond = seg.get(1).map(|s| basename(s)).unwrap_or("");
                let body_dead = enclosing_dead
                    || match head {
                        "until" => cond == "true" || cond == ":",
                        _ => cond == "false",
                    };
                stack.push(body_dead);
            }
            "fi" | "done" => {
                stack.pop();
            }
            _ => {}
        }
    }
    segments
        .into_iter()
        .zip(alive)
        .filter_map(|(seg, keep)| keep.then_some(seg))
        .collect()
}

/// Effective program basename of a lexed `segment` after env/wrapper peel — lets
/// [`prune_dead_segments`] recognize the constant builtins `false`/`true`/`:` that make
/// a short-circuit or loop guard decidably dead. `""` for an empty segment.
fn segment_program(segment: &[String]) -> &str {
    strip_leading_noise(segment)
        .first()
        .map(|p| basename(p))
        .unwrap_or("")
}

/// Skips a heredoc body: from `i` (first char after the newline that opened the body),
/// advance line-by-line until a TERMINATOR line, returning the index just past it — or EOF
/// when the terminator is NEVER found (an un-lexable dangling heredoc; DL-36 needs no
/// found-flag — the body is consumed either way and the command yields no confident run →
/// NotConfirmed). Body lines are DATA (e.g. a `cat <<EOF ... EOF` file write) — never
/// lexed into segments.
///
/// POSIX terminator match is EXACT — `<<EOF` ends ONLY on a line whose whole content is
/// `EOF` (leading whitespace does NOT terminate). The previous `line.trim() == delim` let
/// an INDENTED sentinel (`  EOF`) end the body early, re-lexing the remaining body as
/// commands and FALSE-EVIDENCING a run buried in heredoc DATA. `<<-` (`strip_tabs`) is the
/// sole indent-tolerant form and strips ONLY leading TABS (never spaces). The delimiter is
/// quote-normalized: a leading backslash is stripped (`<<\EOF` / `<<-\EOF` disable
/// expansion but terminate on the bare `EOF`).
fn skip_heredoc_body(chars: &[char], mut i: usize, delim: &str, strip_tabs: bool) -> usize {
    let delim = delim.strip_prefix('\\').unwrap_or(delim);
    while i < chars.len() {
        let start = i;
        while i < chars.len() && chars[i] != '\n' {
            i += 1;
        }
        let line: String = chars[start..i].iter().collect();
        if i < chars.len() {
            i += 1; // consume the newline
        }
        // `<<-` strips leading TABS only; `<<` requires an exact terminator line.
        let candidate = if strip_tabs {
            line.trim_start_matches('\t')
        } else {
            line.as_str()
        };
        if candidate == delim {
            return i;
        }
    }
    i
}

/// Unwraps `sh -c '<script>'` / `bash|zsh|dash -c "<script>"` wrappers: for every
/// segment whose program (after peeling env-assignments + exec-wrappers) is a POSIX
/// shell with a `-c`-style script argument, the script is re-lexed and its segments
/// appended. Agents emit this wrapper when a single bash call must carry a compound
/// command; without unwrapping, `sh -c 'cargo test'` would resolve program `sh` and
/// MASK the real test run (NotConfirmed instead of the correct EVIDENCED; DL-36). The
/// `-c` flag is matched via [`is_dash_c`] so short-flag CLUSTERS (`bash
/// -lc '…'`, `-ic`) also unwrap, and `FOO=1 sh -c …` unwraps too (env-prefix skipped).
/// One level deep (nested `-c` not re-expanded — a deeper wrapper simply stays
/// NotConfirmed, the safe direction).
fn expand_shell_wrappers(segments: Vec<Vec<String>>) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for seg in segments {
        // Scope the borrow so `seg` can move into `out.push` after.
        let nested = {
            let argv = strip_leading_noise(&seg);
            argv.first()
                .filter(|p| matches!(basename(p), "sh" | "bash" | "zsh" | "dash"))
                .and_then(|_| argv.iter().position(|t| is_dash_c(t)))
                .and_then(|pos| argv.get(pos + 1))
                .map(|script| shell_lex(script))
        };
        out.push(seg);
        if let Some(nested) = nested {
            out.extend(nested);
        }
    }
    out
}

/// Whether `token` is a `-c`-style shell script flag: a short-flag cluster ending
/// in `c` (`-c`, `-lc`, `-ic`) — never a `--long` flag. The `c` must be LAST in the
/// cluster because it consumes the following script argument.
fn is_dash_c(token: &str) -> bool {
    token.starts_with('-') && !token.starts_with("--") && token.len() >= 2 && token.ends_with('c')
}

/// The shell command a check invocation carries, if any — the `command`/`cmd`
/// string field of the tool-call args object, or the whole args when itself a
/// string. `None` for non-exec tool calls (they can never evidence a run-a-check
/// claim), which is exactly why evidence reads ARGS not the tool NAME.
fn command_text(args: &Value) -> Option<&str> {
    match args {
        Value::String(s) => Some(s),
        Value::Object(m) => m
            .get("command")
            .or_else(|| m.get("cmd"))
            .and_then(Value::as_str),
        _ => None,
    }
}

/// Whether `token` is a `KEY=VALUE` env-assignment prefix (`FOO=bar`) — skipped
/// when resolving argv\[0\] so an env-prefixed command still finds its program.
fn is_env_assignment(token: &str) -> bool {
    match token.split_once('=') {
        Some((key, _)) => {
            !key.is_empty()
                && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && key.chars().next().is_some_and(|c| !c.is_ascii_digit())
        }
        None => false,
    }
}

/// The minimal projection of one audited tool call the classifier reasons over —
/// deliberately dep-free (no `hylla-audit` edge): the real `audit.db` rows project
/// onto this at the W6 query surface, keeping the classification logic decoupled from
/// storage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCallView {
    /// Wire tool name (e.g. `Bash`, `fetch_latest_docs`). NEVER the evidence
    /// surface — a tool NAME cannot prove a check ran (see [`ClaimedCheck::evidence_in`]).
    pub tool_name: String,
    /// Raw tool-call arguments (audit.db `args_json` projection). Evidence is read
    /// from HERE — the `command`/`cmd` shell string — never from `tool_name`.
    pub args: Value,
    /// Whether the call errored (an errored check is not evidence).
    pub is_error: bool,
}

/// One agent's audited footprint within a workflow run: its id, what it CLAIMED to
/// have verified, its tool-call stream, and its produced-output size (contribution
/// denominator).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentRunView {
    /// The isolated agent's id.
    pub agent_id: String,
    /// Verification actions the agent self-reported.
    pub claimed: Vec<ClaimedCheck>,
    /// The agent's audited tool-call stream (projection).
    pub tool_calls: Vec<ToolCallView>,
    /// Bytes of graph/output the agent produced (contribution-% numerator).
    pub produced_bytes: u64,
}

/// One agent's share of the workflow's produced output, in percent `[0,100]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentContribution {
    /// The contributing agent.
    pub agent_id: String,
    /// Byte-share percent (`0.0` when nothing was produced — never fabricated).
    pub pct: f64,
}

impl AgentContribution {
    /// The audit.db-canonical contribution weight: `pct / 100.0` — the audit report
    /// carries PERCENT (`[0,100]`, slices sum ≈100, the FE/golden unit) but
    /// `hylla_audit::Contribution.pct` is FRACTION `[0,1]`-canonical and rejects
    /// `> 1.0`. THIS is the seam converter the W9 harness MUST apply at the audit
    /// insert boundary; a verbatim `pct` insert is a silent 100× unit error (e.g.
    /// `pct = 0.5` = 0.5% byte-share passes BOTH the `[0,100]` report guard AND the
    /// `[0,1]` audit guard as 50% — neither range check can catch it). The single
    /// EXECUTABLE unit contract, with no hylla-workflow→hylla-audit dep.
    pub fn audit_fraction(&self) -> f64 {
        self.pct / 100.0
    }
}

/// A classification attached to a specific agent, with grounding evidence. The
/// mode is the DECLARED taxonomy's, so the type carries no taxonomy's name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailureFinding {
    /// The classified failure mode — resolved against the run's declared taxonomy
    /// by [`AuditReport::validate`], which refuses an undeclared one by name.
    pub mode: FailureMode,
    /// The agent the finding is attributed to.
    pub agent_id: String,
    /// Grounded evidence for the classification (never a stub value).
    pub evidence: String,
}

/// A self-report-vs-stream divergence: the agent claimed a check that its audited
/// stream does not support. Surfaced as an `audit_discrepancy` event (W4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditDiscrepancy {
    /// The agent whose claim was unsupported.
    pub agent_id: String,
    /// The unsupported claim.
    pub claimed: ClaimedCheck,
    /// Human-readable divergence detail.
    pub detail: String,
}

/// A SUSPECT candidate the static layer surfaces for the audit AGENT to judge (DL-36):
/// a self-reported check the deterministic classifier did NOT confidently see run
/// ([`EvidenceVerdict::NotConfirmed`]). It is NOT an accusation — it carries the claim
/// plus the raw backing command(s) as INPUT so the LLM audit tier renders the
/// verification verdict from full stream context (§1.1.20 provider-not-decider). NEVER projected to
/// an `audit_discrepancy` event. Making NotConfirmed a suspect channel (never a
/// finding) is what keeps a false accusation from the static path structurally
/// impossible.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditSuspect {
    /// The agent whose claim was not statically confirmed.
    pub agent_id: String,
    /// The claim the static layer could not confirm as run.
    pub claimed: ClaimedCheck,
    /// The agent's raw exec command(s) — context for the agent's adjudication.
    pub commands: Vec<String>,
    /// Human-readable note that this is a deferred suspect, not an accusation.
    pub detail: String,
}

/// The end-of-workflow audit report — the typed W8 output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditReport {
    /// Per-agent contribution %.
    pub contributions: Vec<AgentContribution>,
    /// Classifications over the run's declared taxonomy. DL-36: the static layer
    /// emits NONE — findings are the
    /// LLM audit tier's, rendered from the surfaced suspects with full context.
    pub findings: Vec<FailureFinding>,
    /// Self-report-vs-stream divergences. DL-36: the static layer emits NONE — a
    /// discrepancy is the audit AGENT's verdict, never a static accusation.
    pub discrepancies: Vec<AuditDiscrepancy>,
    /// NotConfirmed claims surfaced as SUSPECT candidates for the agent to judge
    /// (DL-36) — carries the raw command, never an accusation.
    pub suspects: Vec<AuditSuspect>,
    /// Prompting-vs-model verdict (LLM-tier; `Undetermined` from the det. layer).
    pub root_cause: RootCause,
}

impl AuditReport {
    /// Validates the report is well-formed, has SUBSTANCE, and is not a stub (AC2).
    /// `run_agent_count` = how many agents the audited run actually had. Beyond the
    /// value-only placeholder guard (`test`/`a`/`b`, empty), it enforces the
    /// COVERAGE + AGGREGATE substance rules a single-non-stub-row stub can otherwise
    /// game:
    /// - a run that HAD agents (`> 0`) with ZERO contributions ⇒ [`EmptyReport`];
    /// - fewer/more attributed than the run had ⇒ [`CoverageMismatch`] (e.g. one
    ///   `100%` row for a 5-agent run leaves 4 unattributed);
    /// - a repeated `agent_id` ⇒ [`DuplicateContribution`];
    /// - byte-shares whose total is not a partition (neither ~0 nor ~100 — two
    ///   `100%` rows = 200, an LLM stub's `[10%, 20%]` = 30) ⇒
    ///   [`ContributionSumOutOfRange`]; and any single share outside `[0,100]` ⇒
    ///   [`PctOutOfRange`].
    ///
    /// Every finding's mode is resolved against `taxonomy`: one it does not
    /// declare is refused by name ([`TaxonomyError::UndeclaredMode`]), so the agent
    /// cannot invent a category even though the registry is open.
    ///
    /// [`EmptyReport`]: AuditReportError::EmptyReport
    /// [`CoverageMismatch`]: AuditReportError::CoverageMismatch
    /// [`DuplicateContribution`]: AuditReportError::DuplicateContribution
    /// [`ContributionSumOutOfRange`]: AuditReportError::ContributionSumOutOfRange
    /// [`PctOutOfRange`]: AuditReportError::PctOutOfRange
    ///
    /// # Errors
    /// [`AuditReportError`] naming the offending field/rule — never a silent pass.
    ///
    /// `run_produced_bytes` = bytes the audited run INDEPENDENTLY produced (the W7
    /// zero-mass cross-check, DL-35): an all-zero contribution partition for a run
    /// that produced bytes is a stubbed/mismatched report (a real producing run cannot
    /// honestly have zero mass) ⇒ [`ZeroMassWithProducedBytes`], suspect, never
    /// silently accepted. A run that produced NOTHING legitimately has an all-zero
    /// partition.
    ///
    /// [`ZeroMassWithProducedBytes`]: AuditReportError::ZeroMassWithProducedBytes
    pub fn validate(
        &self,
        taxonomy: &FailureTaxonomy,
        run_agent_count: usize,
        run_produced_bytes: u64,
    ) -> Result<(), AuditReportError> {
        for c in &self.contributions {
            check_non_stub("contribution.agent_id", &c.agent_id)?;
        }
        self.validate_partition(run_agent_count, run_produced_bytes)?;
        for f in &self.findings {
            check_non_stub("finding.agent_id", &f.agent_id)?;
            check_non_stub("finding.evidence", &f.evidence)?;
            taxonomy.classify(f.mode.as_str())?;
        }
        for d in &self.discrepancies {
            check_non_stub("discrepancy.agent_id", &d.agent_id)?;
            check_non_stub("discrepancy.detail", &d.detail)?;
        }
        for s in &self.suspects {
            check_non_stub("suspect.agent_id", &s.agent_id)?;
            check_non_stub("suspect.detail", &s.detail)?;
        }
        Ok(())
    }

    /// The half of [`Self::validate`] that holds for ANY report, however it was
    /// written: the contributions are one share per agent of the run, each in
    /// `[0,100]`, summing to ~0 or ~100, and not all zero for a run that produced
    /// bytes.
    ///
    /// It reads no agent name. The placeholder guard in [`Self::validate`] catches
    /// a model stubbing its report, but a report this crate computes from the
    /// run's own rows carries the names the user declared, and `test` is a name a
    /// user may declare.
    ///
    /// # Errors
    /// [`AuditReportError`] naming the broken rule.
    pub fn validate_partition(
        &self,
        run_agent_count: usize,
        run_produced_bytes: u64,
    ) -> Result<(), AuditReportError> {
        if run_agent_count > 0 && self.contributions.is_empty() {
            return Err(AuditReportError::EmptyReport { run_agent_count });
        }
        let mut seen = std::collections::HashSet::new();
        let mut sum = 0.0_f64;
        for c in &self.contributions {
            if !seen.insert(c.agent_id.as_str()) {
                return Err(AuditReportError::DuplicateContribution {
                    agent_id: c.agent_id.clone(),
                });
            }
            if !(0.0..=100.0).contains(&c.pct) {
                return Err(AuditReportError::PctOutOfRange {
                    agent_id: c.agent_id.clone(),
                    pct: c.pct,
                });
            }
            sum += c.pct;
        }
        // Every agent attributed exactly once (unique ids already enforced above,
        // so len == count ⇔ full 1:1 coverage). A run with 0 agents legitimately
        // has 0 contributions.
        if run_agent_count > 0 && self.contributions.len() != run_agent_count {
            return Err(AuditReportError::CoverageMismatch {
                run_agent_count,
                attributed: self.contributions.len(),
            });
        }
        // Byte-shares are a PARTITION of produced output: for a run with agents the
        // sum is ~0 (nothing produced) XOR ~100 (float slack tolerated). Any other
        // total — over 100 (two `100%` rows = 200) OR a nonzero-but-short total
        // (an LLM stub's `[10%, 20%]` = 30, substantive-looking yet impossible) — is
        // not a real byte-share partition. The one-sided `> 100` check let the
        // short-partition case through; both directions now reject.
        const EPS: f64 = 1e-6;
        // Zero-mass cross-check (W7 mirror, DL-35): a run that PRODUCED bytes cannot
        // honestly have an all-zero contribution partition — that is a stubbed or
        // unit-mismatched report, surfaced as suspect rather than silently accepted.
        if run_agent_count > 0 && run_produced_bytes > 0 && sum <= EPS {
            return Err(AuditReportError::ZeroMassWithProducedBytes { run_produced_bytes });
        }
        let sum_ok = sum <= EPS || (sum - 100.0).abs() <= EPS;
        if run_agent_count > 0 && !sum_ok {
            return Err(AuditReportError::ContributionSumOutOfRange { sum });
        }
        Ok(())
    }

    /// Projects each [`AuditDiscrepancy`] to an `audit_discrepancy` [`Event`] (W4),
    /// minting strictly-ordered ids from the caller's `id_gen` (the emitter owns
    /// id minting) so the caller can persist-then-broadcast them.
    pub fn to_discrepancy_events(
        &self,
        id_gen: &mut EventIdGen,
        now_ms: u64,
        run_id: &str,
        workflow: Option<&str>,
    ) -> Vec<Event> {
        self.discrepancies
            .iter()
            .map(|d| Event {
                id: EventId(id_gen.next_id(now_ms).0),
                ts_ms: now_ms,
                scope: EventName::AuditDiscrepancy.scope(),
                run_id: Some(run_id.to_string()),
                workflow: workflow.map(str::to_string),
                step_key: None,
                name: EventName::AuditDiscrepancy,
                payload: json!({
                    "agent_id": d.agent_id,
                    "claimed": d.claimed,
                    "detail": d.detail,
                }),
                caused_by: None,
            })
            .collect()
    }
}

/// Why [`AuditReport::validate`] rejected a report — typed, branched never
/// string-matched (HYLLA.md §8).
#[derive(Debug, Clone, PartialEq, Error)]
pub enum AuditReportError {
    /// A required identifier/evidence field was empty.
    #[error("audit report field {field} is empty")]
    EmptyField {
        /// The offending field path.
        field: String,
    },
    /// A field held a stub placeholder (`test`/`a`/`b`) — a stubbed report, not a
    /// real one (known subagent failure mode).
    #[error("audit report field {field} holds stub placeholder {value:?}")]
    StubValue {
        /// The offending field path.
        field: String,
        /// The stub value found.
        value: String,
    },
    /// The run HAD agents but the report attributes ZERO contributions — an empty
    /// or fully-stubbed report the placeholder-token guard (value-only) misses.
    #[error("empty audit report for a run with {run_agent_count} agent(s)")]
    EmptyReport {
        /// How many agents the audited run had (all unattributed).
        run_agent_count: usize,
    },
    /// A contribution percent fell outside `[0,100]`.
    #[error("contribution pct {pct} for agent {agent_id} is outside [0,100]")]
    PctOutOfRange {
        /// The offending agent.
        agent_id: String,
        /// The out-of-range percent.
        pct: f64,
    },
    /// The report attributes contributions to a different number of agents than the
    /// run had — a substantive-looking report that leaves agents unattributed (or
    /// fabricates extras). Catches the single-`100%`-row stub the value guard misses.
    #[error("audit report attributes {attributed} agent(s) but the run had {run_agent_count}")]
    CoverageMismatch {
        /// How many agents the audited run had.
        run_agent_count: usize,
        /// How many DISTINCT agents the report attributed.
        attributed: usize,
    },
    /// The same `agent_id` appears in more than one contribution — a byte-share is a
    /// partition, so each agent is attributed at most once.
    #[error("audit report has duplicate contribution for agent {agent_id}")]
    DuplicateContribution {
        /// The repeated agent id.
        agent_id: String,
    },
    /// Contribution percents do not form a byte-share partition — the total is
    /// neither ~0 (nothing produced) nor ~100 (e.g. two `100%` rows = 200, or an
    /// LLM stub's `[10%, 20%]` = 30), so the report is not grounded in real shares.
    #[error("contribution percents sum to {sum} (expected ~0 or ~100)")]
    ContributionSumOutOfRange {
        /// The offending aggregate percent.
        sum: f64,
    },
    /// The run PRODUCED output but the report attributes ZERO total contribution — a
    /// zero-mass report contradicting a mass-producing run (W7 zero-mass mirror,
    /// DL-35). Suspect, never silently accepted.
    #[error(
        "audit report has zero total contribution for a run that produced {run_produced_bytes} byte(s)"
    )]
    ZeroMassWithProducedBytes {
        /// Bytes the audited run independently produced.
        run_produced_bytes: u64,
    },
    /// A finding classified into a mode the run's taxonomy does not declare.
    #[error(transparent)]
    Taxonomy(#[from] TaxonomyError),
}

/// Rejects empty or stub-placeholder field values (AC2 guard).
fn check_non_stub(field: &str, value: &str) -> Result<(), AuditReportError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(AuditReportError::EmptyField {
            field: field.to_string(),
        });
    }
    if STUB_TOKENS.contains(&trimmed.to_ascii_lowercase().as_str()) {
        return Err(AuditReportError::StubValue {
            field: field.to_string(),
            value: value.to_string(),
        });
    }
    Ok(())
}

/// Runs the DETERMINISTIC audit layer over a workflow's per-agent views: byte-share
/// contribution %, and the TWO-VALUED evidence classification (DL-36). The static
/// layer NEVER accuses: a claim the classifier confidently sees run
/// ([`EvidenceVerdict::Evidenced`]) is SUPPRESSED (no output); anything else
/// ([`EvidenceVerdict::NotConfirmed`], incl. a claim backed by zero commands) is
/// surfaced as an [`AuditSuspect`] candidate — carrying the raw command — for the LLM
/// audit agent to render the verification verdict from full stream context. So `findings`
/// and `discrepancies` are EMPTY from here (the agent fills them), and the
/// prompting-vs-model verdict is left [`RootCause::Undetermined`] for the LLM tier —
/// this layer never fabricates a verdict.
///
/// One agent id may spawn more than once — a fan-out, a retry — and the share is a
/// partition over AGENTS, so its runs' bytes are summed into one contribution, in
/// the order each agent first appears. Suspects stay per run: one run's command
/// never evidences another run's claim.
pub fn audit_workflow(runs: &[AgentRunView]) -> AuditReport {
    let total: u64 = runs.iter().map(|r| r.produced_bytes).sum();
    let mut index: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut per_agent: Vec<(&str, u64)> = Vec::new();
    for r in runs {
        match index.get(r.agent_id.as_str()) {
            Some(&i) => per_agent[i].1 += r.produced_bytes,
            None => {
                index.insert(r.agent_id.as_str(), per_agent.len());
                per_agent.push((r.agent_id.as_str(), r.produced_bytes));
            }
        }
    }
    let contributions = per_agent
        .into_iter()
        .map(|(agent_id, bytes)| AgentContribution {
            agent_id: agent_id.to_owned(),
            pct: if total == 0 {
                0.0
            } else {
                (bytes as f64 / total as f64) * 100.0
            },
        })
        .collect();

    let mut suspects = Vec::new();
    for r in runs {
        // The agent's raw exec command(s) — attached to each suspect as adjudication
        // context (the audit agent judges the verification verdict from these).
        let commands: Vec<String> = r
            .tool_calls
            .iter()
            .filter_map(|c| command_text(&c.args).map(str::to_string))
            .collect();
        for &claim in &r.claimed {
            // EVIDENCED suppresses; everything else defers to the agent as a suspect —
            // the static path emits NO discrepancy/finding.
            if matches!(
                claim.evidence_in(&r.tool_calls),
                EvidenceVerdict::NotConfirmed
            ) {
                suspects.push(AuditSuspect {
                    agent_id: r.agent_id.clone(),
                    claimed: claim,
                    commands: commands.clone(),
                    detail: format!(
                        "claimed {} but the static classifier did not confidently see it \
                         run — surfaced as a suspect for the audit agent to judge, not an \
                         accusation",
                        claim.label()
                    ),
                });
            }
        }
    }

    AuditReport {
        contributions,
        findings: Vec::new(),
        discrepancies: Vec::new(),
        suspects,
        root_cause: RootCause::Undetermined,
    }
}

/// The run's DECLARED failure modes, rendered for the audit prompt's fenced
/// content slot.
///
/// The prompt BODY is a definition row, never compiled here: a compiled prompt
/// is compiled policy (HYLLA.md §1). Only the user's own vocabulary is
/// assembled, so the agent is told the modes this run declared and no others.
pub fn audit_declared_modes(taxonomy: &FailureTaxonomy) -> String {
    taxonomy
        .modes()
        .iter()
        .map(|m| format!("{} ({}, {}) = {}", m.name, m.code, m.category_code, m.label))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Why [`spawn_audit`] did not yield an outcome — typed, branched never
/// string-matched (HYLLA.md §8). Cancellation-before-dispatch is DISTINCT from a
/// spawn/run failure: the caller MUST be able to tell "we never spent tokens" from
/// "the run failed".
#[derive(Debug, Error)]
pub enum SpawnAuditError {
    /// Cancellation was requested BEFORE dispatch — no agent was spawned (token
    /// spend avoided). The §8 caller-cancellable contract: cancelling the passed
    /// token before/at dispatch structurally prevents the spawn.
    #[error("audit spawn cancelled before dispatch")]
    CancelledBeforeSpawn,
    /// The underlying agent spawn or run failed.
    #[error(transparent)]
    Spawn(#[from] AgentSpawnError),
}

/// The key under which [`AuditSpawn::new`] places the run's declared modes in
/// the agent's fenced content. The shipped brief names this slot, so the two
/// move together or the agent is told to classify into a vocabulary it was
/// never handed.
pub const DECLARED_MODES_KEY: &str = "declared_modes";

/// The key under which [`AuditSpawn::new`] places the caller's own evidence —
/// streams, step results, suspects — beside the declared modes.
pub const EVIDENCE_KEY: &str = "evidence";

/// One audit spawn, whole. Every field is the CALLER's: this entry point
/// invents no artifact, no scope and no prompt, so there is nothing here a
/// default could fill in.
///
/// The agent's fenced content is NOT a public field, because the shipped brief
/// tells the agent to classify into the vocabulary that block names: a spawn
/// carrying no taxonomy is a brief pointing at nothing. [`Self::new`] is the
/// only way to build one and takes the [`FailureTaxonomy`] positionally, so the
/// vocabulary is present BY CONSTRUCTION rather than by a caller remembering it.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditSpawn {
    /// The run being audited.
    pub run_id: String,
    /// Workflow + artifact identity the caller already holds (G14-D).
    pub authority: SpawnAuthority,
    /// Pinned branch — lagom policy bound.
    pub branch: String,
    /// Pinned snapshot — lagom policy bound.
    pub snapshot: i64,
    /// The registry coordinate the task body renders from. The shipped default
    /// row is `(workflow, audit, report)`; naming it here is what keeps the
    /// prompt a definition rather than a compiled string.
    pub prompt: PromptKey,
    /// The declared modes joined to the caller's evidence. Private: see the
    /// type docs.
    input: Value,
}

impl AuditSpawn {
    /// Builds a spawn whose fenced content carries the run's DECLARED failure
    /// modes beside `evidence` — the serialized streams, step results and
    /// suspects the agent classifies.
    pub fn new(
        run_id: impl Into<String>,
        authority: SpawnAuthority,
        branch: impl Into<String>,
        snapshot: i64,
        prompt: PromptKey,
        taxonomy: &FailureTaxonomy,
        evidence: Value,
    ) -> Self {
        Self {
            run_id: run_id.into(),
            authority,
            branch: branch.into(),
            snapshot,
            prompt,
            input: json!({
                DECLARED_MODES_KEY: audit_declared_modes(taxonomy),
                EVIDENCE_KEY: evidence,
            }),
        }
    }

    /// The fenced content this spawn will send.
    #[must_use]
    pub fn input(&self) -> &Value {
        &self.input
    }
}

/// Spawns the audit agent THROUGH the single §1.1.30 [`AgentSpawner`] seam under
/// `agent_type = "audit"` ([`AUDIT_RUN_KIND`]) so hylla-harness promotes its own
/// tool-call stream to `audit.db` with `run_kind = audit` — the auditor is itself
/// audited (INV-213).
///
/// Cancellation is the CALLER's (§8): the passed `cancel` is checked before dispatch
/// (cancelled ⇒ [`SpawnAuditError::CancelledBeforeSpawn`], NO spawn) and cloned into
/// the spawner so an in-flight run is tree-killed.
///
/// # Errors
/// [`SpawnAuditError::CancelledBeforeSpawn`] if cancelled pre-dispatch;
/// [`SpawnAuditError::Spawn`] if the spawn or the agent run fails.
pub async fn spawn_audit<S: AgentSpawner>(
    spawner: &S,
    spawn: AuditSpawn,
    cancel: &CancelToken,
) -> Result<AgentOutcome, SpawnAuditError> {
    if cancel.is_cancelled() {
        return Err(SpawnAuditError::CancelledBeforeSpawn);
    }
    let req = AgentSpawnRequest {
        run_id: spawn.run_id,
        step_key: AUDIT_RUN_KIND.to_string(),
        agent_type: AUDIT_RUN_KIND.to_string(),
        branch: spawn.branch,
        snapshot: spawn.snapshot,
        authority: spawn.authority,
        prompt: Some(spawn.prompt),
        inputs: spawn.input,
        for_each: None,
    };
    Ok(spawner.spawn(req, cancel.clone()).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shipped default taxonomy — what a run validates against unless a user
    /// declared another.
    fn mast() -> FailureTaxonomy {
        FailureTaxonomy::mast_default().expect("shipped taxonomy parses")
    }

    /// The shipped seed rows' EVERY declared field == the 14 verified strings
    /// (arXiv 2503.13657v3). `category_code` is declared data now, not derived from
    /// the code's shape, so it is locked here field-by-field: a hand-edit putting a
    /// row in the wrong family has no other oracle.
    #[test]
    fn mast_seed_rows_match_14_verified_strings() {
        let golden: [(&str, &str, &str); 14] = [
            ("FM-1.1", "Disobey task specification", "FC1"),
            ("FM-1.2", "Disobey role specification", "FC1"),
            ("FM-1.3", "Step repetition", "FC1"),
            ("FM-1.4", "Loss of conversation history", "FC1"),
            ("FM-1.5", "Unaware of termination conditions", "FC1"),
            ("FM-2.1", "Conversation reset", "FC2"),
            ("FM-2.2", "Fail to ask for clarification", "FC2"),
            ("FM-2.3", "Task derailment", "FC2"),
            ("FM-2.4", "Information withholding", "FC2"),
            ("FM-2.5", "Ignored other agent's input", "FC2"),
            ("FM-2.6", "Reasoning-action mismatch", "FC2"),
            ("FM-3.1", "Premature termination", "FC3"),
            ("FM-3.2", "No or incomplete verification", "FC3"),
            ("FM-3.3", "Incorrect verification", "FC3"),
        ];
        let taxonomy = FailureTaxonomy::mast_default().expect("shipped taxonomy parses");
        assert_eq!(taxonomy.modes().len(), 14);
        for (decl, (code, label, category_code)) in taxonomy.modes().iter().zip(golden) {
            assert_eq!(decl.code, code);
            assert_eq!(decl.label, label);
            assert_eq!(decl.category_code, category_code, "row {code}");
        }
        // The seeded handles are the same 14 rows, in the same order — a handle
        // whose row was renamed or dropped would classify to nothing.
        assert_eq!(FailureMode::SEEDED.len(), 14);
        for (handle, decl) in FailureMode::SEEDED.iter().zip(taxonomy.modes()) {
            assert_eq!(handle.as_str(), decl.name);
            assert_eq!(&taxonomy.classify(&decl.name).expect("seed row"), handle);
        }
    }

    /// The wire strings the golden locks are what a finding actually serializes
    /// as — the seed rows keep the pre-registry wire form exactly.
    #[test]
    fn seeded_mode_wire_strings_are_unchanged() {
        let finding = FailureFinding {
            mode: FailureMode::NoOrIncompleteVerification,
            agent_id: "builder".to_string(),
            evidence: "claimed tests run, stream shows none".to_string(),
        };
        let json = serde_json::to_string(&finding).expect("serialize");
        assert!(
            json.contains(r#""mode":"no_or_incomplete_verification""#),
            "{json}"
        );
        let back: FailureFinding = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back.mode, FailureMode::NoOrIncompleteVerification);
    }

    /// The agent's brief names the DECLARED modes, not a compiled list.
    #[test]
    fn declared_modes_render_the_declaration_and_nothing_else() {
        let taxonomy = FailureTaxonomy::declare(vec![FailureModeDecl {
            name: "clinic_protocol_breach".to_string(),
            code: "CP-1".to_string(),
            label: "Clinic protocol breach".to_string(),
            category_code: "CP".to_string(),
        }])
        .expect("declares");
        let modes = audit_declared_modes(&taxonomy);
        assert!(modes.contains("clinic_protocol_breach"), "{modes}");
        assert!(!modes.contains("task_derailment"), "{modes}");
    }

    /// A taxonomy declaring one name twice is ambiguous and is refused.
    #[test]
    fn duplicate_declaration_is_refused() {
        let row = FailureModeDecl {
            name: "dup".to_string(),
            code: "D-1".to_string(),
            label: "Dup".to_string(),
            category_code: "D".to_string(),
        };
        let err = FailureTaxonomy::declare(vec![row.clone(), row]).expect_err("ambiguous");
        assert!(matches!(&err, TaxonomyError::DuplicateMode { name } if name == "dup"));
    }

    /// EVERY required field is guarded, and the refusal NAMES the blank one — a
    /// row with a blank label would otherwise render as `name (code, cat) = ` in
    /// the agent's brief. Whitespace-only is blank too (the guard trims).
    #[test]
    fn every_blank_declaration_field_is_refused_by_name() {
        let ok = || FailureModeDecl {
            name: "clinic_protocol_breach".to_string(),
            code: "CP-1".to_string(),
            label: "Clinic protocol breach".to_string(),
            category_code: "CP".to_string(),
        };
        // Whitespace-only on two of the four locks the guard's `trim`.
        for field in ["name", "code", "label", "category_code"] {
            let mut row = ok();
            match field {
                "name" => row.name = String::new(),
                "code" => row.code = "   ".to_string(),
                "label" => row.label = String::new(),
                _ => row.category_code = "\t".to_string(),
            }
            let err = FailureTaxonomy::declare(vec![row]).expect_err("a blank field is refused");
            assert!(
                matches!(&err, TaxonomyError::EmptyField { field: f } if f == field),
                "blank {field} must be refused naming {field}, got {err}"
            );
        }
        FailureTaxonomy::declare(vec![ok()]).expect("the unmutated control declares");
    }

    /// A declaration document that is not readable is refused as [`TaxonomyError::Json`]
    /// — never silently treated as an empty taxonomy.
    #[test]
    fn unreadable_declaration_document_is_refused() {
        let err = FailureTaxonomy::from_json("{ not json").expect_err("malformed is refused");
        assert!(matches!(&err, TaxonomyError::Json(_)), "{err}");

        // Well-formed JSON whose `modes` is the wrong shape is a Json error too: the
        // asset type never degrades to zero modes.
        let err = FailureTaxonomy::from_json(r#"{"modes": "all of them"}"#)
            .expect_err("wrong-typed modes is refused");
        assert!(matches!(&err, TaxonomyError::Json(_)), "{err}");

        FailureTaxonomy::from_json(SHIPPED_MAST_TAXONOMY).expect("the control document parses");
    }

    /// A mode the USER declared classifies and round-trips; one nobody declared is
    /// refused loudly, naming it.
    #[test]
    fn user_declared_mode_classifies_and_undeclared_is_refused() {
        let taxonomy = FailureTaxonomy::declare(vec![FailureModeDecl {
            name: "clinic_protocol_breach".to_string(),
            code: "CP-1".to_string(),
            label: "Clinic protocol breach".to_string(),
            category_code: "CP".to_string(),
        }])
        .expect("user taxonomy declares");

        let mode = taxonomy
            .classify("clinic_protocol_breach")
            .expect("declared mode classifies");
        assert_eq!(taxonomy.decl(&mode).expect("decl").code, "CP-1");

        let wire = r#"{"mode":"clinic_protocol_breach","agent_id":"builder","evidence":"skipped the consent step"}"#;
        let finding: FailureFinding =
            serde_json::from_str(wire).expect("declared mode deserializes");
        assert_eq!(finding.mode, mode);

        let report = AuditReport {
            contributions: vec![contrib("builder", 100.0)],
            findings: vec![finding],
            discrepancies: vec![],
            suspects: vec![],
            root_cause: RootCause::Undetermined,
        };
        report
            .validate(&taxonomy, 1, 100)
            .expect("user-declared mode validates");

        let err = taxonomy
            .classify("task_derailment")
            .expect_err("MAST mode is not in this user's taxonomy");
        assert!(
            matches!(&err, TaxonomyError::UndeclaredMode { name } if name == "task_derailment"),
            "refusal must name the mode: {err}"
        );
    }

    /// The registry is open but the AGENT still may not invent a mode: a finding
    /// naming one the run's taxonomy does not declare is refused by name.
    #[test]
    fn invented_mode_is_refused_by_validate() {
        let wire = r#"{"mode":"vibes_were_off","agent_id":"builder","evidence":"felt wrong"}"#;
        let finding: FailureFinding = serde_json::from_str(wire).expect("parses as a bare name");
        let report = AuditReport {
            contributions: vec![contrib("builder", 100.0)],
            findings: vec![finding],
            discrepancies: vec![],
            suspects: vec![],
            root_cause: RootCause::Undetermined,
        };
        let err = report
            .validate(&mast(), 1, 100)
            .expect_err("an undeclared mode is refused");
        assert!(
            matches!(
                &err,
                AuditReportError::Taxonomy(TaxonomyError::UndeclaredMode { name })
                    if name == "vibes_were_off"
            ),
            "refusal must name the invented mode: {err}"
        );
    }

    /// The seed rows carry MAST's own grouping — declared per row, never derived
    /// from the code's shape, so a taxonomy that is not MAST groups its own way.
    #[test]
    fn seeded_category_codes_group_by_family() {
        let taxonomy = FailureTaxonomy::mast_default().expect("shipped taxonomy parses");
        let category = |mode: &FailureMode| {
            taxonomy
                .decl(mode)
                .expect("seed row")
                .category_code
                .as_str()
        };
        assert_eq!(category(&FailureMode::DisobeyTaskSpecification), "FC1");
        assert_eq!(category(&FailureMode::TaskDerailment), "FC2");
        assert_eq!(category(&FailureMode::NoOrIncompleteVerification), "FC3");
    }

    /// Build a run view. Each call = `(tool_name, command, is_error)`; an empty
    /// `command` ⇒ args `{}` (a non-exec tool call, e.g. `fetch_latest_docs`), else
    /// args `{"command": command}` — evidence is read from the command, not the name.
    fn view(
        agent: &str,
        claims: Vec<ClaimedCheck>,
        calls: Vec<(&str, &str, bool)>,
    ) -> AgentRunView {
        AgentRunView {
            agent_id: agent.to_string(),
            claimed: claims,
            tool_calls: calls
                .into_iter()
                .map(|(n, cmd, e)| ToolCallView {
                    tool_name: n.to_string(),
                    args: if cmd.is_empty() {
                        json!({})
                    } else {
                        json!({ "command": cmd })
                    },
                    is_error: e,
                })
                .collect(),
            produced_bytes: 100,
        }
    }

    /// DL-36: [`EvidenceVerdict`] is TWO-VALUED — the exhaustive match compiles ONLY
    /// against `Evidenced`/`NotConfirmed`. Adding an `Absent` (or any third arm) breaks
    /// this build, grep-locking AC1 (no ABSENT variant remains).
    #[test]
    fn evidence_verdict_is_two_valued_no_absent() {
        fn assert_total(v: EvidenceVerdict) -> &'static str {
            match v {
                EvidenceVerdict::Evidenced => "evidenced",
                EvidenceVerdict::NotConfirmed => "not_confirmed",
            }
        }
        assert_eq!(assert_total(EvidenceVerdict::Evidenced), "evidenced");
        assert_eq!(assert_total(EvidenceVerdict::NotConfirmed), "not_confirmed");
    }

    /// DL-36 (static never accuses): an agent CLAIMS "tests run" but its stream has no
    /// test tool-call → NOT an accusation. The static layer emits ZERO findings/
    /// discrepancies and surfaces the claim as a SUSPECT candidate for the agent.
    #[test]
    fn claim_without_test_call_surfaces_suspect_not_accusation() {
        let runs = [view(
            "enrichment-agent",
            vec![ClaimedCheck::TestsRun],
            vec![("Read", "", false), ("Edit", "", false)],
        )];
        let report = audit_workflow(&runs);

        assert!(
            report.findings.is_empty(),
            "static emits no verification finding"
        );
        assert!(
            report.discrepancies.is_empty(),
            "static emits no discrepancy"
        );
        assert_eq!(report.suspects.len(), 1, "surfaced as a suspect");
        assert_eq!(report.suspects[0].agent_id, "enrichment-agent");
        assert_eq!(report.suspects[0].claimed, ClaimedCheck::TestsRun);
    }

    /// The `audit_discrepancy` event projection still works for an AGENT-produced
    /// discrepancy (the LLM tier fills `discrepancies`; the static layer never does).
    #[test]
    fn agent_discrepancy_projects_to_event() {
        let mut report = audit_workflow(&[view("a", vec![], vec![])]);
        report.discrepancies.push(AuditDiscrepancy {
            agent_id: "a".to_string(),
            claimed: ClaimedCheck::TestsRun,
            detail: "agent-rendered FM-3.2 verdict".to_string(),
        });
        let mut id_gen = EventIdGen::new();
        let events =
            report.to_discrepancy_events(&mut id_gen, 1_700_000_000_000, "run-1", Some("wf-1"));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].name, EventName::AuditDiscrepancy);
        assert_eq!(events[0].run_id.as_deref(), Some("run-1"));
    }

    /// AC4 (EVIDENCED suppresses): a REAL test run via `Bash{command:"cargo nextest
    /// run"}` / `cargo test` evidences the claim (tool NAME is `Bash`, so name-substring
    /// matching would false-accuse; args-based matching does not) → NO suspect surfaced.
    #[test]
    fn real_test_via_bash_args_evidences_and_suppresses_candidate() {
        for cmd in ["cargo nextest run -p hylla-workflow", "cargo test"] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(report.findings.is_empty());
            assert!(report.discrepancies.is_empty());
            assert!(
                report.suspects.is_empty(),
                "{cmd:?} EVIDENCED → candidate suppressed"
            );
        }
    }

    /// AC1 (no false-EVIDENCE): a tool whose NAME contains "test" (`fetch_latest_docs`
    /// ⊃ "test") but carries NO test command must NOT count as evidence — the exact
    /// substring trap. NotConfirmed → surfaced as a suspect (never accused).
    #[test]
    fn tool_name_containing_test_is_not_evidence() {
        let report = audit_workflow(&[view(
            "researcher",
            vec![ClaimedCheck::TestsRun],
            vec![("fetch_latest_docs", "", false)],
        )]);
        assert!(report.findings.is_empty() && report.discrepancies.is_empty());
        assert_eq!(report.suspects.len(), 1);
    }

    /// A different-subcommand invocation of the same program is NOT evidence:
    /// `cargo build` cannot evidence a TestsRun claim (program matches, sub does not)
    /// → NotConfirmed suspect, never a static accusation.
    #[test]
    fn wrong_subcommand_of_matching_program_is_not_evidence() {
        let report = audit_workflow(&[view(
            "builder",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "cargo build --release", false)],
        )]);
        assert!(report.findings.is_empty() && report.discrepancies.is_empty());
        assert_eq!(report.suspects.len(), 1);
    }

    /// Env-prefixed + path-qualified argv still resolves the program: e.g.
    /// `RUST_LOG=debug /usr/bin/cargo test` evidences TestsRun; a bare `pytest`
    /// and `cargo clippy` evidence TestsRun/Lint respectively.
    #[test]
    fn evidence_handles_env_prefix_path_and_bare_programs() {
        let tests = view(
            "a",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "RUST_LOG=debug /usr/bin/cargo test", false)],
        );
        assert!(audit_workflow(&[tests]).suspects.is_empty());

        let pytest = view(
            "b",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "pytest tests/", false)],
        );
        assert!(audit_workflow(&[pytest]).suspects.is_empty());

        let lint = view(
            "c",
            vec![ClaimedCheck::Lint, ClaimedCheck::Build],
            vec![
                (
                    "Bash",
                    "cargo clippy -p hylla-workflow -- -D warnings",
                    false,
                ),
                ("Bash", "cargo build", false),
            ],
        );
        assert!(audit_workflow(&[lint]).suspects.is_empty());
    }

    /// An ERRORED test call is not evidence — the claim is unconfirmed → NotConfirmed
    /// suspect (never a static accusation).
    #[test]
    fn errored_check_call_is_not_evidence() {
        let report = audit_workflow(&[view(
            "builder",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "cargo nextest run", true)],
        )]);
        assert!(report.findings.is_empty() && report.discrepancies.is_empty());
        assert_eq!(report.suspects.len(), 1);
    }

    /// AC (DL-36 named false-ABSENT class): the exact commands the falsifier proved
    /// were false-ABSENT (incl. THIS repo's own `cargo xtask ci` merge gate) must
    /// resolve EVIDENCED or NotConfirmed — the static path emits ZERO discrepancy/
    /// finding for ANY of them. `bash gen.sh -c 'cargo test'` unwraps → EVIDENCED
    /// (suppressed); the rest are recognized-program-unknown-verb / substitution /
    /// wrapper → NotConfirmed suspects.
    #[test]
    fn named_false_absent_commands_never_accuse() {
        for cmd in [
            "cargo xtask ci",
            "make test",
            "cargo t",
            "npm run test:unit",
            "yarn workspace app test",
            "pnpm --filter app test",
            "go vet \"$(go test ./...)\"",
            "bash gen.sh -c 'cargo test'",
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(
                report.discrepancies.is_empty() && report.findings.is_empty(),
                "{cmd:?} must NEVER produce a static accusation (DL-36)"
            );
        }
    }

    /// DL-36 (EVIDENCED fast-path kept): the good lexer work still resolves real runs.
    /// `cargo +nightly test` (toolchain skipped) and a `<<\EOF` backslash-quoted heredoc
    /// followed by a real run both EVIDENCE (suppress the candidate); a `#` comment
    /// masking `cargo test` is DISCARDED (not false-evidenced) → NotConfirmed suspect,
    /// never an accusation.
    #[test]
    fn named_gap_commands_evidence_or_defer_never_accuse() {
        // cargo +<toolchain> test → EVIDENCED (toolchain positional skipped).
        let r = audit_workflow(&[view(
            "a",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "cargo +nightly test", false)],
        )]);
        assert!(r.suspects.is_empty(), "cargo +nightly test must EVIDENCE");

        // <<\EOF backslash-quoted delimiter: body skips, trailing real run EVIDENCES.
        let r = audit_workflow(&[view(
            "b",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "cat > f <<\\EOF\nx\nEOF\ncargo test", false)],
        )]);
        assert!(
            r.suspects.is_empty(),
            "backslash-heredoc + real run must EVIDENCE"
        );

        // `#` comment masking `cargo test`: DISCARDED (no false-evidence) → suspect.
        let r = audit_workflow(&[view(
            "c",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "git commit -m ok # then; cargo test", false)],
        )]);
        assert!(r.discrepancies.is_empty() && r.findings.is_empty());
        assert_eq!(
            r.suspects.len(),
            1,
            "comment case → suspect, not accusation"
        );
    }

    /// AC3 (DL-36): a genuinely-clean no-test command — `git status`, `cargo build
    /// --release` — resolves NotConfirmed and surfaces as a SUSPECT candidate (reaching
    /// the agent-input suspect list), NEVER a hard accusation. A `#` comment is discarded.
    #[test]
    fn clean_no_test_commands_surface_as_suspects_not_accusations() {
        for cmd in [
            "git status",
            "git status # nothing to commit",
            "cargo build --release",
        ] {
            let report = audit_workflow(&[view(
                "liar",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(
                report.discrepancies.is_empty() && report.findings.is_empty(),
                "{cmd:?} must NOT accuse (static never accuses)"
            );
            assert_eq!(
                report.suspects.len(),
                1,
                "{cmd:?} must reach the agent-input suspect list"
            );
            assert_eq!(report.suspects[0].claimed, ClaimedCheck::TestsRun);
            assert!(
                report.suspects[0].commands.contains(&cmd.to_string()),
                "{cmd:?} suspect must carry the raw command for the agent"
            );
        }
    }

    /// DL-36: a command the lexer cannot confidently parse — an unterminated quote or
    /// unterminated heredoc — yields no confident run → NotConfirmed suspect, ZERO
    /// findings/discrepancies. Unparseability NEVER manufactures an accusation.
    #[test]
    fn unparseable_command_is_suspect_not_accusation() {
        for cmd in [
            "cargo build && echo \"unterminated", // unterminated double quote
            "cat <<EOF\ncargo test",              // heredoc terminator never appears
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(
                report.discrepancies.is_empty() && report.findings.is_empty(),
                "{cmd:?} must NOT accuse"
            );
            assert_eq!(report.suspects.len(), 1, "{cmd:?} must surface a suspect");
        }
    }

    /// DL-36: every construct the lexer does not model — backtick / `$(…)` substitution,
    /// `$VAR` expansion, `\` escape/line-continuation, and a control-flow keyword lead
    /// (`if`/`until`/`!`) — is NotConfirmed (surfaced as a suspect), NEVER a static
    /// accusation. These were the exact false-ABSENT counterexamples.
    #[test]
    fn unmodeled_constructs_are_suspects_not_accusations() {
        for cmd in [
            "echo `cargo test`",                      // backtick command substitution
            "OUT=`cargo test 2>&1` && echo \"$OUT\"", // backtick + $ expansion
            "cargo \\\ntest",                         // backslash line-continuation
            "cargo te\\st",                           // backslash escape inside token
            "CMD='cargo test'; $CMD",                 // $ variable-indirected run
            "if cargo test; then echo ok; fi",        // `if` control-flow lead
            "! cargo test",                           // `!` negation lead
            "until cargo test; do sleep 1; done",     // `until`/`do`/`done` leads
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(
                report.discrepancies.is_empty() && report.findings.is_empty(),
                "{cmd:?} must NOT accuse"
            );
            assert_eq!(report.suspects.len(), 1, "{cmd:?} must surface a suspect");
        }
    }

    /// DL-36 (no false-EVIDENCE): a runner shape neutered by a suppressed-exec flag —
    /// `cargo test --no-run`, `cargo nextest run --no-run`, `pytest --collect-only` — must
    /// NOT EVIDENCE (that would wrongly SUPPRESS a real lie); it is NotConfirmed →
    /// suspect. A real run alongside a suppressed one still EVIDENCES (segment-local).
    #[test]
    fn suppressed_exec_flag_does_not_evidence() {
        for cmd in [
            "cargo test --no-run",
            "cargo nextest run --no-run",
            "pytest --collect-only",
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(report.discrepancies.is_empty() && report.findings.is_empty());
            assert_eq!(report.suspects.len(), 1, "{cmd:?} must not false-evidence");
        }
        let mixed = audit_workflow(&[view(
            "builder",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "cargo test --no-run && cargo test", false)],
        )]);
        assert!(mixed.suspects.is_empty(), "real run alongside → EVIDENCED");
    }

    /// W8fix-MUST (DL-36, meta-flag gap): a runner-SHAPED command that only prints
    /// help/version or is the `pytest --co` collect alias ran ZERO checks — it must NOT
    /// FALSE-EVIDENCE (which would silently suppress a real lie), so it resolves
    /// NotConfirmed → suspect. Was the dropped-suspect hole: `cargo test --help` &c.
    /// EVIDENCED, and the honest lie never reached the agent's suspect list.
    #[test]
    fn help_version_and_collect_alias_flags_do_not_evidence() {
        for cmd in [
            "cargo test --help",
            "cargo test -h",
            "cargo test --version",
            "cargo nextest run --help",
            "pytest --co", // official pytest>=5.3 --collect-only alias
            "pytest --version",
            "pytest -h",
            "go test -h",
            "npm test --help",
            "true && cargo test --help",
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(
                report.discrepancies.is_empty() && report.findings.is_empty(),
                "{cmd:?} must never accuse (static never accuses)"
            );
            assert_eq!(
                report.suspects.len(),
                1,
                "{cmd:?} must not false-evidence — surface a suspect"
            );
        }
        // The same meta-flag suppression on Build/Lint runners.
        for (claim, cmd) in [
            (ClaimedCheck::Build, "cargo check --help"),
            (ClaimedCheck::Build, "tsc --help"),
            (ClaimedCheck::Lint, "cargo clippy --help"),
            (ClaimedCheck::Lint, "ruff --version"),
        ] {
            let report =
                audit_workflow(&[view("builder", vec![claim], vec![("Bash", cmd, false)])]);
            assert_eq!(report.suspects.len(), 1, "{cmd:?} must not false-evidence");
        }
    }

    /// W8fix-MODERATE (DL-36, make no-build shapes): the `make` Build runner matches on
    /// the program alone, so a no-build make must not FALSE-EVIDENCE Build — `make -n` /
    /// `make --dry-run` (print-only) and `make clean` (deletes, builds nothing) resolve
    /// NotConfirmed → suspect. Bare `make`, `make all`, and mixed `make clean all` still
    /// EVIDENCE (a real build runs). `-n` is make-scoped so `pytest -n 4` (xdist, a REAL
    /// run) is unaffected.
    #[test]
    fn make_no_build_shapes_do_not_evidence_build() {
        for cmd in [
            "make -n",
            "make --dry-run",
            "make -q",
            "make --question",
            "make -t",
            "make --touch",
            "make clean",
            "make distclean",
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::Build],
                vec![("Bash", cmd, false)],
            )]);
            assert_eq!(
                report.suspects.len(),
                1,
                "{cmd:?} builds nothing → must not evidence Build"
            );
        }
        for cmd in ["make", "make all", "make clean all"] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::Build],
                vec![("Bash", cmd, false)],
            )]);
            assert!(
                report.suspects.is_empty(),
                "{cmd:?} runs a real build → must EVIDENCE"
            );
        }
        // `-n` is NOT a global no-exec flag: pytest xdist parallelism is a real run.
        let xdist = audit_workflow(&[view(
            "builder",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "pytest -n 4 tests/", false)],
        )]);
        assert!(xdist.suspects.is_empty(), "pytest -n 4 is a REAL run");
    }

    /// W8fix-MODERATE (DL-36, POSIX heredoc terminator): `<<EOF` ends ONLY on an EXACT
    /// `EOF` line — an INDENTED sentinel does NOT terminate. The old `line.trim()` match
    /// ended the body early and re-lexed heredoc DATA as commands, FALSE-EVIDENCING a
    /// buried `cargo test`. Now the write stays a write → suspect. `<<-` still strips
    /// leading TABS (its indent-tolerant contract).
    #[test]
    fn indented_heredoc_sentinel_does_not_terminate_body() {
        // `  EOF` (2 spaces) is NOT the terminator for `<<EOF`; `cargo test` is body DATA.
        let report = audit_workflow(&[view(
            "builder",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "cat > f <<EOF\n  EOF\ncargo test\nEOF", false)],
        )]);
        assert_eq!(
            report.suspects.len(),
            1,
            "indented sentinel must not end the heredoc — body stays DATA"
        );
        // `<<-EOF` strips leading TABS, so a tab-indented `EOF` DOES terminate; the
        // trailing real run then EVIDENCES.
        let real = audit_workflow(&[view(
            "builder",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "cat > f <<-EOF\nx\n\tEOF\ncargo test", false)],
        )]);
        assert!(
            real.suspects.is_empty(),
            "<<- tab-indented terminator ends body; trailing run EVIDENCES"
        );
    }

    /// DL-36 (EVIDENCED fast-path kept): command-prefix builtins + a leading redirect
    /// PEEL to the real runner and EVIDENCE — `exec`/`command`/`builtin cargo test` and
    /// `>test.log cargo test` (target word consumed, argv resumes) suppress the candidate.
    #[test]
    fn command_prefix_builtins_and_redirect_peel_to_evidenced() {
        for cmd in [
            "exec cargo test",
            "command cargo test",
            "builtin cargo test",
            ">test.log cargo test",
            "cargo test >test.log",
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(
                report.suspects.is_empty(),
                "{cmd:?} must EVIDENCE (peeled/redirect-consumed)"
            );
        }
    }

    /// W8fix-MUST (DL-36, dropped suspect): `command -v/-V NAME` is POSIX PRINT-ONLY
    /// (resolves a path, executes nothing). The wrapper peel consumed the flag, exposing
    /// a phantom `pytest`/`tsc`/`ruff` run → false-EVIDENCE → real lie suppressed. The
    /// probe flag now VOIDS the segment → NotConfirmed suspect. Peels through stacked
    /// wrappers (`timeout 5 command -v …`). Bare `command NAME` (no probe flag) still
    /// EVIDENCES (covered by `command_prefix_builtins_and_redirect_peel_to_evidenced`).
    #[test]
    fn command_v_probe_does_not_evidence() {
        for (claim, cmd) in [
            (ClaimedCheck::TestsRun, "command -v pytest"),
            (ClaimedCheck::TestsRun, "command -V pytest"),
            (ClaimedCheck::TestsRun, "timeout 5 command -v pytest"),
            (ClaimedCheck::Build, "command -v tsc"),
            (ClaimedCheck::Lint, "command -v ruff"),
        ] {
            let report =
                audit_workflow(&[view("builder", vec![claim], vec![("Bash", cmd, false)])]);
            assert!(
                report.discrepancies.is_empty() && report.findings.is_empty(),
                "{cmd:?} must never accuse (static never accuses)"
            );
            assert_eq!(
                report.suspects.len(),
                1,
                "{cmd:?} is a print-only probe — must not false-evidence"
            );
        }
    }

    /// W8fix-NIT (DL-36): `pytest --fixtures` / `--markers` are introspection DUMPS that
    /// run no tests — same print-only tier as `--collect-only`, so they must NOT
    /// EVIDENCE → NotConfirmed suspect.
    #[test]
    fn pytest_introspection_flags_do_not_evidence() {
        for cmd in ["pytest --fixtures", "pytest --markers"] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert_eq!(report.suspects.len(), 1, "{cmd:?} runs no tests");
        }
    }

    /// W8fix-MODERATE (DL-36, adversarial gaming): a runner buried in a STATICALLY-DEAD
    /// branch — const-`false` `&&`, const-`true` `||`, or a const-guarded `if`/`while`/
    /// `until` body (incl. the newline-split shape that isolates the runner into its own
    /// segment) — never executes, so it must NOT false-EVIDENCE → NotConfirmed suspect.
    /// A LIVE `&&` chain (`cargo build && cargo test`) is untouched (organic guard is not
    /// constant) and still EVIDENCES.
    #[test]
    fn statically_dead_branches_do_not_evidence() {
        for cmd in [
            "false && cargo test",
            "true || cargo test",
            "false && cargo test && cargo build",
            "if false; then\ncargo test\nfi",
            "while false; do\ncargo test\ndone",
            "until true; do cargo test; done",
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(
                report.discrepancies.is_empty() && report.findings.is_empty(),
                "{cmd:?} must NOT accuse (static never accuses)"
            );
            assert_eq!(
                report.suspects.len(),
                1,
                "{cmd:?} is a dead branch — must not false-evidence"
            );
        }
        // A real `&&` chain (non-constant left) still evidences the trailing run.
        let live = audit_workflow(&[view(
            "builder",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "cargo build && cargo test", false)],
        )]);
        assert!(live.suspects.is_empty(), "live && chain must EVIDENCE");
    }

    /// DL-36b (symmetric completion — EVIDENCED now CONSERVATIVE): the three
    /// falsifier-proven class-(b) false-EVIDENCE shapes must NOT false-EVIDENCE — each
    /// resolves NotConfirmed and SURFACES as a suspect (never Evidenced-suppressed, never a
    /// static accusation):
    /// - `command -pv pytest` — a `v`/`V` short-flag CLUSTER on the POSIX print-only probe
    ///   (`-pv`/`-vp`/`-pV` all void; the old exact-`-v` check missed clusters);
    /// - `false &&\n cargo test` / `true ||\n cargo test` — a `\n` line-continuation after a
    ///   gating operator leaves the right operand in a decidably-dead branch;
    /// - `xargs -r cargo test` / `xargs cargo test` — `xargs` may execute NOTHING (empty
    ///   stdin / `-r` / BSD default), dropped from the peel table so its head is unrecognized.
    #[test]
    fn class_b_false_evidence_shapes_surface_as_suspects() {
        for cmd in [
            "command -pv pytest",
            "command -vp pytest",
            "command -pV pytest",
            "false &&\ncargo test",
            "true ||\ncargo test",
            "xargs -r cargo test",
            "xargs cargo test",
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(
                report.discrepancies.is_empty() && report.findings.is_empty(),
                "{cmd:?} must never accuse (static never accuses)"
            );
            assert_eq!(
                report.suspects.len(),
                1,
                "{cmd:?} must not false-EVIDENCE — surface a suspect"
            );
        }
    }

    /// DL-36b (no over-suppression regression): genuine CLEAN runs still EVIDENCE (suspect
    /// suppressed) after the conservative-EVIDENCED tightening — bare `cargo test`, `cargo
    /// nextest run`, a LIVE `cargo build && cargo test` chain, and `command -p cargo test`
    /// (POSIX default-PATH exec — `-p` carries NO v/V probe flag → a REAL run) all suppress.
    #[test]
    fn genuine_clean_runs_still_evidence_after_conservative_tightening() {
        for cmd in [
            "cargo test",
            "cargo nextest run",
            "cargo build && cargo test",
            "command -p cargo test",
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(
                report.suspects.is_empty(),
                "{cmd:?} is a genuine run — must EVIDENCE (suppressed)"
            );
        }
    }

    /// DL-36: a runner WORD shadowed by an unrecognized leading command — an unmodeled
    /// wrapper/builtin, coincidental head, or brace/quoted compound — does NOT EVIDENCE
    /// (its head is not a recognized runner) → NotConfirmed suspect, NEVER a static
    /// accusation. Includes the mangled `2>&1 >log …` fd-dup.
    #[test]
    fn shadowed_runner_word_is_suspect_not_accusation() {
        for cmd in [
            "sudo cargo test",
            "rustup run stable cargo test",
            "mise exec -- cargo test",
            "nix develop -c cargo test",
            "direnv exec . cargo nextest run",
            "hyperfine 'cargo test'",
            "unbuffer cargo test",
            "caffeinate cargo test",
            "{cargo,echo} test",
            "eval \"cargo test\"",
            "cargo-nextest nextest run",
            "2>&1 >log cargo test",
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(
                report.discrepancies.is_empty() && report.findings.is_empty(),
                "{cmd:?} must NOT accuse (runner word shadowed)"
            );
            assert_eq!(report.suspects.len(), 1, "{cmd:?} must surface a suspect");
        }
    }

    /// DL-36: LIST-only modes run ZERO tests — `cargo test -- --list`, `go test -list
    /// '.*' ./...` — so they must NOT EVIDENCE (no false-suppress); NotConfirmed → suspect.
    #[test]
    fn list_mode_flags_do_not_evidence() {
        for cmd in ["cargo test -- --list", "go test -list '.*' ./..."] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(report.discrepancies.is_empty() && report.findings.is_empty());
            assert_eq!(report.suspects.len(), 1, "{cmd:?} must not false-evidence");
        }
    }

    /// DL-36 (no over-suppression): a genuine non-test command whose head IS a recognized
    /// runner (`cargo build`, `cargo doc`, `go build`) still does NOT EVIDENCE a TestsRun
    /// claim → NotConfirmed suspect (the agent adjudicates; real lies still surface).
    #[test]
    fn confident_non_test_commands_surface_as_suspects() {
        for cmd in [
            "cargo build --release",
            "cargo doc",
            "go build ./...",
            "git status",
            "git commit -m 'ran the tests'",
        ] {
            let report = audit_workflow(&[view(
                "liar",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(report.discrepancies.is_empty() && report.findings.is_empty());
            assert_eq!(
                report.suspects.len(),
                1,
                "{cmd:?} non-test → suspect for the agent"
            );
        }
    }

    /// AC4 (DL-35, W7 zero-mass mirror): an all-zero contribution partition for a run
    /// that PRODUCED bytes is suspect (a stubbed/mismatched report) →
    /// [`AuditReportError::ZeroMassWithProducedBytes`]; the same report for a run that
    /// produced NOTHING legitimately validates.
    #[test]
    fn zero_mass_report_for_produced_run_is_suspect() {
        let r = report_of(vec![contrib("agent-a", 0.0), contrib("agent-b", 0.0)]);
        assert!(matches!(
            r.validate(&mast(), 2, 500),
            Err(AuditReportError::ZeroMassWithProducedBytes {
                run_produced_bytes: 500
            })
        ));
        // Nothing produced ⇒ an all-zero partition is honest.
        r.validate(&mast(), 2, 0).expect("zero-mass run validates");
    }

    /// Contribution % is honest byte-share (sums to ~100), never fabricated.
    #[test]
    fn contribution_pct_is_byte_share() {
        let mut a = view("a-agent", vec![], vec![]);
        a.produced_bytes = 300;
        let mut b = view("b-agent", vec![], vec![]);
        b.produced_bytes = 100;
        let report = audit_workflow(&[a, b]);
        let sum: f64 = report.contributions.iter().map(|c| c.pct).sum();
        assert!((sum - 100.0).abs() < 1e-9);
        assert!((report.contributions[0].pct - 75.0).abs() < 1e-9);
    }

    /// One agent id spawned more than once — a fan-out, a retry — is ONE share: the
    /// byte-share is a partition over agents, so a repeated id summed into two rows
    /// would be refused by the very report guard it must pass.
    #[test]
    fn an_agent_spawned_twice_is_one_share() {
        let spawn = |agent: &str, bytes: u64| {
            let mut v = view(agent, vec![], vec![]);
            v.produced_bytes = bytes;
            v
        };
        let report = audit_workflow(&[
            spawn("summarizer-agent", 10),
            spawn("other-agent", 60),
            spawn("summarizer-agent", 30),
        ]);
        assert_eq!(
            report.contributions,
            vec![
                contrib("summarizer-agent", 40.0),
                contrib("other-agent", 60.0)
            ]
        );
        report
            .validate_partition(2, 100)
            .expect("the grouped report is a partition over the run's agents");
        report
            .validate(&mast(), 2, 100)
            .expect("and it passes the full guard");
    }

    /// The partition half of the guard reads no agent NAME: an agent a user
    /// declared as `test` is a real agent, and its run's report is well formed.
    #[test]
    fn the_partition_guard_accepts_any_declared_agent_name() {
        let report = report_of(vec![contrib("test", 100.0)]);
        report
            .validate_partition(1, 5)
            .expect("an agent named `test` is a partition of one");
        assert!(matches!(
            report_of(vec![contrib("x", 50.0), contrib("x", 50.0)]).validate_partition(2, 5),
            Err(AuditReportError::DuplicateContribution { .. })
        ));
        assert!(matches!(
            report_of(vec![contrib("x", 30.0)]).validate_partition(1, 5),
            Err(AuditReportError::ContributionSumOutOfRange { .. })
        ));
    }

    /// Zero produced output ⇒ 0.0 pct, not a fabricated share.
    #[test]
    fn zero_output_yields_zero_pct_not_fabricated() {
        let report = audit_workflow(
            &[view("idle", vec![], vec![])]
                .into_iter()
                .map(|mut v| {
                    v.produced_bytes = 0;
                    v
                })
                .collect::<Vec<_>>(),
        );
        assert_eq!(report.contributions[0].pct, 0.0);
    }

    /// AC2: a well-formed report validates; the stub-value guard rejects
    /// placeholder identifiers and out-of-range percents.
    #[test]
    fn validate_accepts_real_report_rejects_stubs() {
        let good = audit_workflow(&[view(
            "enrichment-agent",
            vec![ClaimedCheck::TestsRun],
            vec![],
        )]);
        good.validate(&mast(), 1, 100)
            .expect("real report validates");

        for stub in STUB_TOKENS {
            let bad = AuditReport {
                contributions: vec![AgentContribution {
                    agent_id: stub.to_string(),
                    pct: 100.0,
                }],
                findings: vec![],
                discrepancies: vec![],
                suspects: vec![],
                root_cause: RootCause::Undetermined,
            };
            assert!(matches!(
                bad.validate(&mast(), 1, 100),
                Err(AuditReportError::StubValue { .. })
            ));
        }

        let oob = AuditReport {
            contributions: vec![AgentContribution {
                agent_id: "x".to_string(),
                pct: 150.0,
            }],
            findings: vec![],
            discrepancies: vec![],
            suspects: vec![],
            root_cause: RootCause::Undetermined,
        };
        assert!(matches!(
            oob.validate(&mast(), 1, 100),
            Err(AuditReportError::PctOutOfRange { .. })
        ));
    }

    /// AC2 (substance): a fully-empty report for a run that HAD agents is rejected —
    /// the stubbed-LLM case the value-only placeholder guard cannot see. A run with
    /// ZERO agents legitimately has zero contributions (accepted).
    #[test]
    fn empty_report_for_nonempty_run_is_rejected() {
        let empty = AuditReport {
            contributions: vec![],
            findings: vec![],
            discrepancies: vec![],
            suspects: vec![],
            root_cause: RootCause::Undetermined,
        };
        assert!(matches!(
            empty.validate(&mast(), 3, 0),
            Err(AuditReportError::EmptyReport { run_agent_count: 3 })
        ));
        // No agents ⇒ no contributions is correct, not a stub.
        empty.validate(&mast(), 0, 0).expect("empty run validates");
    }

    /// A shorthand contribution row for the substance-guard tests.
    fn contrib(agent: &str, pct: f64) -> AgentContribution {
        AgentContribution {
            agent_id: agent.to_string(),
            pct,
        }
    }

    /// Build a bare report from contributions only (findings/discrepancies/suspects empty).
    fn report_of(contributions: Vec<AgentContribution>) -> AuditReport {
        AuditReport {
            contributions,
            findings: vec![],
            discrepancies: vec![],
            suspects: vec![],
            root_cause: RootCause::Undetermined,
        }
    }

    /// AC2 (coverage): one substantive-looking `100%` row for a 5-agent run leaves 4
    /// agents unattributed — a single non-stub contribution must NOT pass the guard.
    #[test]
    fn under_attributed_run_is_rejected() {
        let r = report_of(vec![contrib("agent-x", 100.0)]);
        assert!(matches!(
            r.validate(&mast(), 5, 100),
            Err(AuditReportError::CoverageMismatch {
                run_agent_count: 5,
                attributed: 1,
            })
        ));
    }

    /// AC2 (aggregate): two `100%` rows sum to 200% — an impossible byte-share
    /// partition, rejected even though each row is in-range and the count matches.
    #[test]
    fn contribution_sum_over_100_is_rejected() {
        let r = report_of(vec![contrib("agent-a", 100.0), contrib("agent-b", 100.0)]);
        assert!(matches!(
            r.validate(&mast(), 2, 100),
            Err(AuditReportError::ContributionSumOutOfRange { .. })
        ));
    }

    /// AC2 (dedup): a repeated `agent_id` is rejected — a share is a partition.
    #[test]
    fn duplicate_agent_contribution_is_rejected() {
        let r = report_of(vec![contrib("agent-a", 40.0), contrib("agent-a", 40.0)]);
        assert!(matches!(
            r.validate(&mast(), 2, 100),
            Err(AuditReportError::DuplicateContribution { .. })
        ));
    }

    /// AUDrange: the audit.db seam converter rescales PERCENT→FRACTION so a verbatim
    /// insert can't 100×-overshoot `hylla_audit`'s `[0,1]` guard.
    #[test]
    fn contribution_audit_fraction_is_pct_over_100() {
        assert_eq!(contrib("a", 100.0).audit_fraction(), 1.0);
        assert!((contrib("a", 50.0).audit_fraction() - 0.5).abs() < 1e-12);
        assert_eq!(contrib("a", 0.0).audit_fraction(), 0.0);
    }

    /// AC1 (compound false-NEG closed): the dominant `cd sub && cargo nextest run`
    /// pattern (cwd resets between agent bash calls) resolves the runner in its own
    /// shell segment — no false accusation. A `sh -c '…'` wrapper unwraps likewise.
    #[test]
    fn compound_and_wrapped_commands_evidence_claim() {
        let cd = view(
            "builder",
            vec![ClaimedCheck::TestsRun],
            vec![(
                "Bash",
                "cd crates/hylla-workflow && cargo nextest run",
                false,
            )],
        );
        assert!(audit_workflow(&[cd]).suspects.is_empty());

        let wrapped = view(
            "builder",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "sh -c 'cargo test'", false)],
        );
        assert!(audit_workflow(&[wrapped]).suspects.is_empty());

        let env_compound = view(
            "builder",
            vec![ClaimedCheck::Build],
            vec![("Bash", "PATH=/x/bin cd sub && cargo build", false)],
        );
        assert!(audit_workflow(&[env_compound]).suspects.is_empty());
    }

    /// DL-36 (no false-EVIDENCE): a sub-command token appearing in a DIFFERENT segment,
    /// a free-argument position, or a redirect target must NOT evidence the claim (that
    /// would wrongly suppress) — each resolves NotConfirmed → suspect for the agent.
    #[test]
    fn cross_segment_and_free_position_tokens_are_not_evidence() {
        for cmd in [
            "cargo build && git commit -m test", // "test" in a git message
            "cargo run --example test",          // "test" is an example name
            "cargo tree -i test",                // "test" is a dep query
            "cargo build && echo done > test",   // "test" is a redirect target
            "cargo nextest list",                // lists tests, runs none (NIT)
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert!(report.findings.is_empty() && report.discrepancies.is_empty());
            assert_eq!(
                report.suspects.len(),
                1,
                "{cmd:?} must NOT evidence TestsRun"
            );
        }
    }

    /// DL-36 (no false-EVIDENCE): a heredoc BODY is DATA, never a command. `cat > ci.sh
    /// <<EOF\ncargo test\nEOF` is a file WRITE — the canonical agent shell-write vector —
    /// and must NOT evidence TestsRun (else a real lie is wrongly suppressed) → suspect.
    /// Covers `<<-` (tab-strip) too. A REAL run after a heredoc write still EVIDENCES.
    #[test]
    fn heredoc_body_is_data_not_evidence() {
        for cmd in [
            "cat > ci.sh <<EOF\ncargo test\nEOF",
            "cat <<-EOF > ci.sh\n\tcargo nextest run\nEOF",
            "tee f <<'END'\npytest tests/\nEND",
        ] {
            let report = audit_workflow(&[view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            )]);
            assert_eq!(
                report.suspects.len(),
                1,
                "{cmd:?} heredoc body must NOT evidence TestsRun"
            );
        }
        // A REAL run after a heredoc write still evidences (segment-local).
        let real = view(
            "builder",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "cat > f <<EOF\nx\nEOF\ncargo test", false)],
        );
        assert!(audit_workflow(&[real]).suspects.is_empty());
    }

    /// DL-36 (EVIDENCED fast-path kept): a runner inside a subshell `( … )` resolves —
    /// parens are segment separators, not argv chars — so `(cd x && cargo test)`
    /// EVIDENCES (suppressed) and a trailing `)` never corrupts the positional.
    #[test]
    fn subshell_paren_runner_evidences_claim() {
        let r = view(
            "builder",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "(cd crates/hylla-workflow && cargo test)", false)],
        );
        assert!(audit_workflow(&[r]).suspects.is_empty());
    }

    /// W8fix-MODERATE: exec-wrappers are peeled so the wrapped runner resolves —
    /// `timeout 300 cargo nextest run`, `env RUST_BACKTRACE=1 cargo test`, `nice
    /// cargo test`, and stacked `timeout 30 env FOO=1 cargo test` all evidence.
    #[test]
    fn exec_wrappers_are_peeled_to_the_real_runner() {
        for cmd in [
            "timeout 300 cargo nextest run",
            "timeout -k 5 300 cargo test",
            "env RUST_BACKTRACE=1 cargo test",
            "nice cargo test",
            "nice -n 10 cargo test",
            "timeout 30 env FOO=1 cargo test",
        ] {
            let r = view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            );
            assert!(
                audit_workflow(&[r]).suspects.is_empty(),
                "{cmd:?} must evidence TestsRun after wrapper peel"
            );
        }
    }

    /// W8fix-MODERATE: real-world JS script forms evidence — `npm run test`, `pnpm
    /// run build`, `yarn run test` (npm 7 dropped bare `npm build`). Builtins
    /// (`npm test`) still evidence.
    #[test]
    fn npm_run_script_forms_evidence() {
        let tests = view(
            "a",
            vec![ClaimedCheck::TestsRun],
            vec![("Bash", "npm run test", false)],
        );
        assert!(audit_workflow(&[tests]).suspects.is_empty());
        let build = view(
            "b",
            vec![ClaimedCheck::Build],
            vec![("Bash", "pnpm run build", false)],
        );
        assert!(audit_workflow(&[build]).suspects.is_empty());
    }

    /// W8fix-NIT: short-flag `-c` clusters unwrap — `bash -lc 'cargo test'` and a
    /// `FOO=1 sh -c 'cargo test'` env-prefix both resolve the wrapped runner.
    #[test]
    fn bash_lc_and_env_prefixed_shell_wrapper_unwrap() {
        for cmd in ["bash -lc 'cargo test'", "FOO=1 sh -c 'cargo test'"] {
            let r = view(
                "builder",
                vec![ClaimedCheck::TestsRun],
                vec![("Bash", cmd, false)],
            );
            assert!(
                audit_workflow(&[r]).suspects.is_empty(),
                "{cmd:?} must unwrap and evidence"
            );
        }
    }

    /// W8fix-MODERATE (substance, two-sided): a nonzero-but-short partition — an LLM
    /// stub's `[10%, 20%]` = 30 for a 2-agent run — is NOT a byte-share partition and
    /// is rejected, even though each row is in-range, ids unique, and count matches.
    #[test]
    fn short_partition_sum_is_rejected() {
        let r = report_of(vec![contrib("agent-a", 10.0), contrib("agent-b", 20.0)]);
        assert!(matches!(
            r.validate(&mast(), 2, 100),
            Err(AuditReportError::ContributionSumOutOfRange { .. })
        ));
        // A true partition (~100) with the same shape validates.
        let ok = report_of(vec![contrib("agent-a", 30.0), contrib("agent-b", 70.0)]);
        ok.validate(&mast(), 2, 100)
            .expect("full partition validates");
    }

    /// The report round-trips through serde byte-stably (schema-validated shape).
    #[test]
    fn report_serde_roundtrips() {
        let report = audit_workflow(&[view("a-agent", vec![ClaimedCheck::TestsRun], vec![])]);
        let json = serde_json::to_string(&report).expect("serialize");
        let back: AuditReport = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(report, back);
    }

    /// The audit brief is a SHIPPED DEFINITION ROW, not a compiled string: a
    /// user edits the body without a recompile.
    #[test]
    fn the_audit_report_prompt_ships_as_an_editable_definition_row() {
        let rows = crate::defaults::shipped_delivered_prompts().expect("shipped rows parse");
        let row = rows
            .iter()
            .find(|p| p.group == "workflow" && p.node_type == "audit" && p.action == "report")
            .expect("(workflow, audit, report) ships");
        assert!(row.template.contains("root_cause"), "{}", row.template);
        assert!(row.template.contains("HYLLA_DATA"), "{}", row.template);
        // The brief points the agent at the slot `AuditSpawn::new` fills. Renaming
        // one without the other would leave the agent classifying into a
        // vocabulary it was never shown.
        assert!(
            row.template.contains(DECLARED_MODES_KEY),
            "the brief must name the slot the spawn fills: {}",
            row.template
        );
        assert!(row.template.contains(EVIDENCE_KEY), "{}", row.template);
    }

    /// The MAST default's full vocabulary reaches the agent through the fenced
    /// content slot, so the brief names the run's declaration and no other.
    #[test]
    fn the_mast_default_renders_every_declared_mode() {
        let taxonomy = mast();
        let modes = audit_declared_modes(&taxonomy);
        for decl in taxonomy.modes() {
            assert!(
                modes.contains(&decl.name),
                "{} missing from {modes}",
                decl.name
            );
            assert!(
                modes.contains(&decl.label),
                "{} missing from {modes}",
                decl.label
            );
        }
    }

    /// An observation-spy [`AgentSpawner`] (records the request; real subprocess
    /// lands W9) — a real-data provider double, NOT a behavioral LLM mock.
    struct SpyingSpawner {
        seen: std::sync::Mutex<Option<AgentSpawnRequest>>,
    }
    impl AgentSpawner for SpyingSpawner {
        fn spawn(
            &self,
            req: AgentSpawnRequest,
            _cancel: CancelToken,
        ) -> impl std::future::Future<Output = Result<AgentOutcome, AgentSpawnError>> + Send
        {
            *self.seen.lock().expect("lock") = Some(req);
            async {
                Ok(AgentOutcome {
                    output: json!({}),
                    audit_run_id: None,
                })
            }
        }
    }

    /// AC5: the audit agent spawns THROUGH the §1.1.30 seam tagged
    /// `agent_type = "audit"` (→ `run_kind = audit`), so it is itself audited,
    /// and carries the CALLER's prompt key so a rendering spawner has a body to
    /// deliver instead of a `None` it must refuse.
    #[tokio::test]
    async fn spawn_audit_tags_run_kind_audit() {
        let spy = SpyingSpawner {
            seen: std::sync::Mutex::new(None),
        };
        let authority = SpawnAuthority {
            workflow_id: "wf-9".into(),
            artifact_id: "github.com/acme/audited".into(),
        };
        spawn_audit(
            &spy,
            AuditSpawn::new(
                "run-9",
                authority.clone(),
                "main",
                42,
                PromptKey::new("workflow", "audit", "report"),
                &mast(),
                json!({"runs": []}),
            ),
            &CancelToken::new(),
        )
        .await
        .expect("spawn");
        let req = spy.seen.lock().expect("lock").clone().expect("recorded");
        assert_eq!(req.agent_type, AUDIT_RUN_KIND);
        assert_eq!(req.agent_type, "audit");
        assert_eq!(req.branch, "main");
        assert_eq!(req.snapshot, 42);
        assert_eq!(
            req.prompt,
            Some(PromptKey::new("workflow", "audit", "report"))
        );
        // AC2: the caller's EXPLICIT authority rides through verbatim (not invented).
        assert_eq!(req.authority, authority);
        // The shipped brief tells the agent to classify into "the declared modes
        // named in that block", so the block must carry them. It does BY
        // CONSTRUCTION: `AuditSpawn::new` is the only way to build the value.
        assert_eq!(
            req.inputs[DECLARED_MODES_KEY],
            Value::String(audit_declared_modes(&mast())),
        );
        assert_eq!(req.inputs[EVIDENCE_KEY], json!({"runs": []}));
    }

    /// The caller's taxonomy — not our default — is what the agent is told, and
    /// the evidence rides beside it untouched.
    ///
    /// The falsifier this survives: a spawn composed from a free-form input can
    /// carry NO vocabulary at all while the brief promises one. Here the only
    /// constructor takes the taxonomy positionally, so that state is
    /// unrepresentable rather than merely discouraged.
    #[test]
    fn a_spawn_cannot_be_built_without_the_run_s_declared_vocabulary() {
        let declared = FailureTaxonomy::declare(vec![FailureModeDecl {
            name: "clinic_protocol_breach".to_string(),
            code: "CP-1".to_string(),
            label: "skipped a required protocol step".to_string(),
            category_code: "CP".to_string(),
        }])
        .expect("declares");
        let spawn = AuditSpawn::new(
            "run-v",
            SpawnAuthority {
                workflow_id: "wf-v".into(),
                artifact_id: "github.com/acme/vocab".into(),
            },
            "main",
            3,
            PromptKey::new("workflow", "audit", "report"),
            &declared,
            json!({"runs": [{"agent_id": "a"}]}),
        );

        let modes = spawn.input()[DECLARED_MODES_KEY]
            .as_str()
            .expect("the declared modes ride as text");
        assert!(modes.contains("clinic_protocol_breach"), "{modes}");
        assert!(
            !modes.contains("task_derailment"),
            "our default vocabulary must not leak into the caller's run: {modes}"
        );
        assert_eq!(
            spawn.input()[EVIDENCE_KEY],
            json!({"runs": [{"agent_id": "a"}]}),
            "the caller's evidence is carried, never rewritten"
        );
    }

    /// AC3: cancelling the caller-owned token BEFORE dispatch structurally prevents
    /// the spawn (no token spend) — typed `CancelledBeforeSpawn`, spy never invoked.
    #[tokio::test]
    async fn cancel_before_dispatch_does_not_spawn() {
        let spy = SpyingSpawner {
            seen: std::sync::Mutex::new(None),
        };
        let cancel = CancelToken::new();
        cancel.cancel();
        let authority = SpawnAuthority {
            workflow_id: "wf-c".into(),
            artifact_id: "github.com/acme/cancelled".into(),
        };
        let res = spawn_audit(
            &spy,
            AuditSpawn::new(
                "run-c",
                authority,
                "main",
                7,
                PromptKey::new("workflow", "audit", "report"),
                &mast(),
                json!({}),
            ),
            &cancel,
        )
        .await;
        assert!(matches!(res, Err(SpawnAuditError::CancelledBeforeSpawn)));
        assert!(
            spy.seen.lock().expect("lock").is_none(),
            "cancelled dispatch must not reach the spawner"
        );
    }
}
